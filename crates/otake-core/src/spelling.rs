//! What the chat model finds wrong in a transcript: names and terms that
//! speech recognition misspelled, and sentences it made up.
//!
//! Whisper spells what it does not know by ear: a company becomes three
//! companies, a colleague's name a word that sounds like it. And from people
//! talking far from the microphone it makes sentences nobody said. The chat
//! model is asked which words are such misspellings and what was meant, and
//! which sentences make no sense where they stand. It only names them: the
//! changes are made here, word for word and sentence for sentence, so that
//! nothing else of the transcript changes and every change can be listed
//! for the reader.

use serde::{Deserialize, Serialize};

const HEARD_MIN_CHARS: usize = 3;
const HEARD_MAX_CHARS: usize = 40;
const MEANT_MAX_CHARS: usize = 60;
const MAX_CORRECTIONS: usize = 80;
/// How many corrections the note for the reader spells out.
const NOTED: usize = 30;
/// How much of the transcript around a word the second reading is shown,
/// on each side, and in how many places.
const PASSAGE_CHARS: usize = 70;
const PASSAGES: usize = 3;
/// The most spellings left for a person to check.
const MAX_SUGGESTIONS: usize = 60;
/// A sentence shorter than this is not judged: "Oke." is said all the time.
const NOISE_MIN_CHARS: usize = 12;
const NOISE_MAX_CHARS: usize = 240;
/// The model may take out this share of a transcript at most.
const NOISE_MAX_PERCENT: usize = 3;

pub const SYSTEM: &str =
    "You proofread transcripts made by speech recognition. You answer with JSON only.";

/// A misspelling and the spelling that was meant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Correction {
    #[serde(default)]
    pub heard: String,
    #[serde(default)]
    pub meant: String,
}

/// A spelling the model proposed but was not sure of, for a person to
/// accept, change or dismiss.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    pub heard: String,
    pub meant: String,
    /// How often the word as heard is in the transcript.
    pub count: usize,
    /// A passage it is in.
    pub context: String,
}

/// The spellings a transcript can be checked against.
#[derive(Debug, Clone, Copy, Default)]
pub struct Known<'a> {
    /// Names the recording showed on screen.
    pub people: &'a [String],
    /// What the recording shared on screen.
    pub shown: &'a [String],
    /// The terms of the workspace, as a person spelled them.
    pub terms: &'a [String],
}

impl Known<'_> {
    fn listed(&self) -> String {
        let mut known = String::new();
        if self.people.is_empty() && self.shown.is_empty() && self.terms.is_empty() {
            return known;
        }
        known.push_str("Spellings to go by:\n");
        if !self.terms.is_empty() {
            known.push_str(&format!(
                "- Terms a person confirmed for this workspace: {}\n",
                self.terms.join(", ")
            ));
        }
        if !self.people.is_empty() {
            known.push_str(&format!(
                "- People, as the recording names them on screen: {}\n",
                self.people.join(", ")
            ));
        }
        if !self.shown.is_empty() {
            known.push_str(&format!(
                "- Shared on screen in the recording: {}\n",
                self.shown.join("; ")
            ));
        }
        known.push('\n');
        known
    }
}

/// What the model is asked on the first reading. `excerpt` is the
/// transcript, or stretches of it when `cut_note` says so.
pub fn prompt(name: &str, known: Known<'_>, cut_note: &str, excerpt: &str) -> String {
    let known = known.listed();
    format!(
        "This is the transcript of a recording (file name: {name}), made by speech recognition.{cut_note} \
Speech recognition spells names and terms it does not know by ear, and often the same one in several ways. \
From background noise, and from people talking far from the microphone, it makes up sentences nobody said.\n\n\
{known}1. \"spellings\": the words or short phrases of the transcript that are misspellings of a person's \
name, a company, a product, a system or a technical term, each with the spelling that was meant. List one \
only when you are sure what was meant: it is spelled in the list above, it is a known product or company, or \
the transcript itself spells it right elsewhere. Leave ordinary words, grammar and style alone, and do not \
translate.\n\
2. \"noise\": the sentences speech recognition made up from murmur: a string of words that does not make a \
meaningful statement, or that says something absurd for this meeting. Nobody talks like that. Copy each \
exactly as it is written, one sentence per entry. Keep sentences that are only clumsy, informal or cut \
short.\n\n\
Answer with one JSON object and nothing else, like \
{{\"spellings\": [{{\"heard\": \"epicore\", \"meant\": \"Epicor\"}}], \"noise\": [\"Panak Yesus.\"]}}; \
both lists may be empty.\n\nTranscript:\n{excerpt}"
    )
}

#[derive(Deserialize, Default)]
struct Answer {
    #[serde(default)]
    spellings: Vec<Correction>,
    #[serde(default)]
    noise: Vec<String>,
}

/// The model's answer, whether it is the object asked for or only a list of
/// spellings.
fn read(answer: &str) -> Answer {
    let between = |open: char, close: char| {
        answer
            .find(open)
            .zip(answer.rfind(close))
            .and_then(|(from, to)| answer.get(from..=to))
    };
    let object: Answer = between('{', '}')
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default();
    if !object.spellings.is_empty() || !object.noise.is_empty() {
        return object;
    }
    Answer {
        spellings: between('[', ']')
            .and_then(|json| serde_json::from_str(json).ok())
            .unwrap_or_default(),
        noise: Vec::new(),
    }
}

/// The sentences the model calls made up that are safe to take out: whole
/// sentences of some length, without a time or a speaker in them.
pub fn parse_noise(answer: &str) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for sentence in read(answer).noise {
        let sentence = sentence.trim();
        let chars = sentence.chars().count();
        if (NOISE_MIN_CHARS..=NOISE_MAX_CHARS).contains(&chars)
            && !sentence.contains(['{', '}', '[', ']', '\n', '\r'])
            && !kept.iter().any(|known| known == sentence)
        {
            kept.push(sentence.to_owned());
        }
    }
    kept
}

/// `text` without the `sentences`, where they stand in it word for word,
/// and how many were taken out. A paragraph left with nothing but its time
/// and speaker goes too. Never more than a few percent of the text.
pub fn without(text: &str, sentences: &[String]) -> (String, usize) {
    let allowance = text.len() * NOISE_MAX_PERCENT / 100;
    let mut taken_bytes = 0;
    let mut taken = 0;
    let mut out = text.to_owned();
    for sentence in sentences {
        let times = out.matches(sentence.as_str()).count();
        if times == 0 || taken_bytes + times * sentence.len() > allowance {
            continue;
        }
        out = out.replace(sentence.as_str(), "");
        taken_bytes += times * sentence.len();
        taken += times;
    }
    if taken == 0 {
        return (out, 0);
    }
    let paragraphs: Vec<String> = out
        .split("\n\n")
        .filter_map(|paragraph| {
            let words: Vec<&str> = paragraph
                .split(' ')
                .filter(|word| !word.is_empty())
                .collect();
            let tidy = words.join(" ");
            // What a paragraph says comes after `[hh:mm:ss]` and `{{S1}}:`.
            let said = tidy
                .strip_prefix('[')
                .and_then(|rest| rest.split_once(']'))
                .map_or(tidy.as_str(), |(_, rest)| rest.trim_start());
            let said = match said
                .strip_prefix("{{")
                .and_then(|rest| rest.split_once("}}:"))
            {
                Some((_, rest)) => rest,
                None => said,
            };
            let empty = tidy.starts_with('[') && !said.chars().any(char::is_alphanumeric);
            (!empty).then_some(tidy)
        })
        .collect();
    (paragraphs.join("\n\n"), taken)
}

/// What the reader is told was taken out as made up; empty when nothing was.
pub fn noise_note(taken: usize, by: &str) -> String {
    match taken {
        0 => String::new(),
        1 => format!(
            "\n\n> Left out as noise by {by}: 1 sentence that made no sense where it stood."
        ),
        many => format!(
            "\n\n> Left out as noise by {by}: {many} sentences that made no sense where they stood."
        ),
    }
}

/// The corrections in the model's answer that can be made safely.
pub fn parse(answer: &str) -> Vec<Correction> {
    checked(read(answer).spellings, HEARD_MIN_CHARS)
}

/// The corrections a person asks for that can be made: as [`parse`], but
/// a person may correct a word of two letters.
pub fn by_hand(listed: Vec<Correction>) -> Vec<Correction> {
    checked(listed, 2)
}

/// Of `listed`, the corrections that can be made safely: a word of
/// `min_chars` or more for a spelling of one line, none twice.
fn checked(listed: Vec<Correction>, min_chars: usize) -> Vec<Correction> {
    let plain = |text: &str| !text.contains(['{', '}', '[', ']', '\n', '\r']);
    let mut kept: Vec<Correction> = Vec::new();
    for correction in listed {
        let (heard, meant) = (correction.heard.trim(), correction.meant.trim());
        let heard_chars = heard.chars().count();
        if !(min_chars..=HEARD_MAX_CHARS).contains(&heard_chars)
            || meant.is_empty()
            || meant.chars().count() > MEANT_MAX_CHARS
            || heard == meant
            || !heard.chars().any(char::is_alphabetic)
            || !plain(heard)
            || !plain(meant)
            || kept
                .iter()
                .any(|known| known.heard.eq_ignore_ascii_case(heard))
        {
            continue;
        }
        kept.push(Correction {
            heard: heard.to_owned(),
            meant: meant.to_owned(),
        });
        if kept.len() == MAX_CORRECTIONS {
            break;
        }
    }
    kept
}

fn boundary(c: Option<char>) -> bool {
    c.is_none_or(|c| !c.is_alphanumeric())
}

/// Where `word` stands in `text` as a whole word, whatever its case, and
/// not inside a `{{S1}}` speaker placeholder.
fn places(text: &str, word: &str) -> Vec<usize> {
    let mut places = Vec::new();
    let mut previous: Option<char> = None;
    for (at, next) in text.char_indices() {
        if boundary(previous)
            && !text[..at].ends_with("{{")
            && text.get(at..at + word.len()).is_some_and(|found| {
                found.eq_ignore_ascii_case(word) && boundary(text[at + word.len()..].chars().next())
            })
        {
            places.push(at);
        }
        previous = Some(next);
    }
    places
}

/// A proposed correction with what the transcript says about it.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub correction: Correction,
    /// How often the word as heard is in the transcript.
    pub heard: usize,
    /// How often the transcript already has the spelling proposed.
    pub meant: usize,
    /// Passages the word as heard is in.
    pub passages: Vec<String>,
}

impl Candidate {
    pub fn suggestion(&self) -> Suggestion {
        Suggestion {
            heard: self.correction.heard.clone(),
            meant: self.correction.meant.clone(),
            count: self.heard,
            context: self.passages.first().cloned().unwrap_or_default(),
        }
    }
}

/// The corrections that would change `text`, each with how the word is used
/// in it.
pub fn candidates(text: &str, corrections: &[Correction]) -> Vec<Candidate> {
    corrections
        .iter()
        .filter_map(|correction| {
            let Correction { heard, meant } = correction;
            let wrong: Vec<usize> = places(text, heard)
                .into_iter()
                .filter(|&at| text[at..at + heard.len()] != **meant)
                .collect();
            if wrong.is_empty() {
                return None;
            }
            let already = places(text, meant)
                .into_iter()
                .filter(|&at| text[at..at + meant.len()] == **meant)
                .count();
            let passages = wrong
                .iter()
                .take(PASSAGES)
                .map(|&at| {
                    let mut from = at.saturating_sub(PASSAGE_CHARS);
                    while !text.is_char_boundary(from) {
                        from += 1;
                    }
                    let mut to = (at + heard.len() + PASSAGE_CHARS).min(text.len());
                    while !text.is_char_boundary(to) {
                        to -= 1;
                    }
                    let words: Vec<&str> = text[from..to].split_whitespace().collect();
                    format!("…{}…", words.join(" "))
                })
                .collect();
            Some(Candidate {
                correction: correction.clone(),
                heard: wrong.len(),
                meant: already,
                passages,
            })
        })
        .take(MAX_SUGGESTIONS)
        .collect()
}

/// What a second reading decided about a proposed correction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    /// Certainly a misspelling of what was proposed: corrected.
    Typo,
    /// A real word or term, used as meant: left alone.
    Term,
    /// Neither is certain: left for a person.
    Unsure,
}

/// What the model is asked on the second reading: each correction of the
/// first, with the passages it would change.
pub fn check_prompt(name: &str, known: Known<'_>, candidates: &[Candidate]) -> String {
    let mut listed = String::new();
    for (index, candidate) in candidates.iter().enumerate() {
        listed.push_str(&format!(
            "{}. heard \"{}\" ({} times), proposed \"{}\" (the transcript has it {} times)\n",
            index + 1,
            candidate.correction.heard,
            candidate.heard,
            candidate.correction.meant,
            candidate.meant
        ));
        for passage in &candidate.passages {
            listed.push_str(&format!("   - {passage}\n"));
        }
    }
    format!(
        "A first reading of a speech-recognition transcript (file name: {name}) proposed the corrections \
below. Check each against how the word is used in the passages given. A wrong correction is worse than \
none: abbreviations and names of a company's own things are easy to take for misspellings.\n\n\
Give each a verdict:\n\
- \"typo\": the word as heard is certainly a misspelling, and the spelling proposed is certainly what was \
said. This takes evidence: the proposed spelling is among the spellings to go by, or the transcript itself \
uses it for the same thing, or it is a known product, company or term and the passages are about it.\n\
- \"term\": the word as heard is a real word, name or term used as meant; the correction would be wrong.\n\
- \"unsure\": anything else. A person will look at these.\n\n\
{}Corrections proposed:\n{listed}\n\
Answer with a JSON array of {} objects in the order above and nothing else, like \
[{{\"heard\": \"MUM\", \"verdict\": \"typo\"}}].",
        known.listed(),
        candidates.len()
    )
}

#[derive(Deserialize)]
struct Judged {
    #[serde(default)]
    heard: String,
    #[serde(default)]
    verdict: String,
}

/// The verdicts in the model's answer, one per candidate. A candidate the
/// answer does not judge, or judges in other words, is unsure.
pub fn parse_verdicts(answer: &str, candidates: &[Candidate]) -> Vec<Verdict> {
    let judged: Vec<Judged> = answer
        .find('[')
        .zip(answer.rfind(']'))
        .and_then(|(from, to)| answer.get(from..=to))
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default();
    let in_order = judged.len() == candidates.len();
    candidates
        .iter()
        .enumerate()
        .map(|(index, candidate)| {
            let heard = &candidate.correction.heard;
            let found = match judged.get(index) {
                Some(at_index) if in_order && at_index.heard.trim().eq_ignore_ascii_case(heard) => {
                    Some(at_index)
                }
                _ => judged
                    .iter()
                    .find(|judged| judged.heard.trim().eq_ignore_ascii_case(heard)),
            };
            match found.map(|judged| judged.verdict.trim().to_ascii_lowercase()) {
                Some(verdict) if verdict == "typo" => Verdict::Typo,
                Some(verdict) if verdict == "term" => Verdict::Term,
                _ => Verdict::Unsure,
            }
        })
        .collect()
}

/// What the reader is told is left to check; empty when nothing is.
pub fn review_note(left: usize) -> String {
    match left {
        0 => String::new(),
        1 => "\n\n> To be checked by a person: 1 spelling the model was not sure of.".to_owned(),
        many => {
            format!("\n\n> To be checked by a person: {many} spellings the model was not sure of.")
        }
    }
}

/// `text` with every correction made, and how often each was: whole words
/// only, whatever their case, the longest misspelling first, and never
/// inside a `{{S1}}` speaker placeholder. What a correction put in is not
/// corrected again.
pub fn apply(text: &str, corrections: &[Correction]) -> (String, Vec<usize>) {
    let mut longest_first: Vec<usize> = (0..corrections.len()).collect();
    longest_first.sort_by_key(|&index| std::cmp::Reverse(corrections[index].heard.len()));

    let mut out = String::with_capacity(text.len());
    let mut made = vec![0; corrections.len()];
    let mut at = 0;
    let mut previous: Option<char> = None;
    while let Some(next) = text[at..].chars().next() {
        if boundary(previous) && !text[..at].ends_with("{{") {
            let hit = longest_first.iter().copied().find(|&index| {
                let heard = &corrections[index].heard;
                text.get(at..at + heard.len()).is_some_and(|word| {
                    word.eq_ignore_ascii_case(heard)
                        && boundary(text[at + heard.len()..].chars().next())
                })
            });
            if let Some(index) = hit {
                let Correction { heard, meant } = &corrections[index];
                let word = &text[at..at + heard.len()];
                if word != meant {
                    made[index] += 1;
                }
                out.push_str(meant);
                previous = word.chars().last();
                at += heard.len();
                continue;
            }
        }
        out.push(next);
        previous = Some(next);
        at += next.len_utf8();
    }
    (out, made)
}

/// What the reader is told was corrected, most frequent first; empty when
/// nothing was.
pub fn note(corrections: &[Correction], made: &[usize], by: &str) -> String {
    let mut done: Vec<(&Correction, usize)> = corrections
        .iter()
        .zip(made.iter().copied())
        .filter(|(_, times)| *times > 0)
        .collect();
    if done.is_empty() {
        return String::new();
    }
    done.sort_by_key(|(_, times)| std::cmp::Reverse(*times));
    let listed: Vec<String> = done
        .iter()
        .take(NOTED)
        .map(|(correction, times)| format!("{} → {} ({times})", correction.heard, correction.meant))
        .collect();
    let more = match done.len().saturating_sub(NOTED) {
        0 => String::new(),
        rest => format!(", and {rest} more"),
    };
    format!(
        "\n\n> Spellings corrected by {by}: {}{more}.",
        listed.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn correction(heard: &str, meant: &str) -> Correction {
        Correction {
            heard: heard.into(),
            meant: meant.into(),
        }
    }

    #[test]
    fn only_corrections_that_are_safe_to_make_are_taken_from_the_answer() {
        let answer = r#"Here you go:
[{"heard":"epicore","meant":"Epicor"},{"heard":" Prismatek ","meant":"Prismatech"},
 {"heard":"EPICORE","meant":"Epicor ERP"},{"heard":"di","meant":"Di"},{"heard":"2026","meant":"2025"},
 {"heard":"Epicor","meant":"Epicor"},{"heard":"S12","meant":"{{S1}}"},{"heard":"kampul","meant":""}]"#;
        assert_eq!(
            parse(answer),
            [
                correction("epicore", "Epicor"),
                correction("Prismatek", "Prismatech")
            ]
        );
        assert!(parse("There is nothing to correct.").is_empty());
        assert!(parse("[]").is_empty());
    }

    #[test]
    fn made_up_sentences_are_taken_out_where_they_stand_word_for_word() {
        let answer = r#"{"spellings":[{"heard":"epicore","meant":"Epicor"}],
            "noise":["Maksudnya yang dilanjutnya yang seksual.","Oke.","Sama Patul suaranya.",
                     "[00:00:09] Boleh dimulai.","Ini tidak ada di transkrip."]}"#;
        assert_eq!(parse(answer), [correction("epicore", "Epicor")]);
        let noise = parse_noise(answer);
        // Too short to judge, or with a time in it: not taken.
        assert_eq!(
            noise,
            [
                "Maksudnya yang dilanjutnya yang seksual.",
                "Sama Patul suaranya.",
                "Ini tidak ada di transkrip."
            ]
        );
        // Forty paragraphs of talk around the two that go: the model may
        // take out a few percent of a transcript, not more.
        let talk =
            "[00:10:00] {{S2}}: Kita lanjut ke agenda berikutnya, yaitu jadwal pelatihan pengguna.";
        let text = format!(
            "[00:00:09] {{{{S2}}}}: Boleh dimulai. Maksudnya yang dilanjutnya yang seksual. Oke.\n\n\
             [00:01:40] {{{{S1}}}}: Sama Patul suaranya.\n\n{}",
            vec![talk; 40].join("\n\n")
        );
        let (clean, taken) = without(&text, &noise);
        assert_eq!(taken, 2);
        assert!(
            clean.starts_with("[00:00:09] {{S2}}: Boleh dimulai. Oke.\n\n[00:10:00] {{S2}}: Kita")
        );
        assert_eq!(clean.matches("[00:10:00]").count(), 40);
        assert_eq!(
            noise_note(taken, "a model"),
            "\n\n> Left out as noise by a model: 2 sentences that made no sense where they stood."
        );

        // A short transcript the model calls noise for the most part stays.
        let short = "[00:00:09] Boleh dimulai. Sama Patul suaranya.";
        assert_eq!(without(short, &noise), (short.to_owned(), 0));
    }

    #[test]
    fn corrections_are_made_to_whole_words_and_counted() {
        let corrections = [
            correction("epicore", "Epicor"),
            correction("epi core", "Epicor"),
            correction("prismatek", "Prismatech"),
            correction("S10", "Sepuluh"),
            correction("epicor", "Epicor"),
        ];
        let text = "[00:00:04] {{S10}}: Epicore dan epi core di Prismatek, bukan Prismateknya. \
                    epicor sudah benar: Epicor. Kode S10.";
        let (fixed, made) = apply(text, &corrections);
        assert_eq!(
            fixed,
            "[00:00:04] {{S10}}: Epicor dan Epicor di Prismatech, bukan Prismateknya. \
             Epicor sudah benar: Epicor. Kode Sepuluh."
        );
        // A word already spelled as meant is not a correction.
        assert_eq!(made, [1, 1, 1, 1, 1]);
        assert_eq!(
            note(&corrections[..3], &[4, 0, 9], "a model"),
            "\n\n> Spellings corrected by a model: prismatek → Prismatech (9), epicore → Epicor (4)."
        );
        assert_eq!(note(&corrections, &[0; 5], "a model"), "");
    }

    #[test]
    fn a_proposed_correction_is_checked_with_how_the_transcript_uses_the_word() {
        let text = "[00:01:10] {{S1}}: Kita review MUM kemarin, isi mum itu action item. \
                    MOM yang lama sudah benar. Mumpung ingat, BPR juga.";
        let proposed = [
            correction("MUM", "MOM"),
            correction("DPR", "BPR"),
            correction("bpr", "BPR"),
        ];
        let candidates = candidates(text, &proposed);
        // DPR is not in the text, and BPR is already spelled as meant.
        assert_eq!(candidates.len(), 1);
        let mum = &candidates[0];
        assert_eq!((mum.heard, mum.meant), (2, 1));
        assert_eq!(mum.passages.len(), 2);
        assert!(mum.passages[0].starts_with("…[00:01:10]"));
        assert!(mum.passages[0].contains("review MUM kemarin"));
        let suggestion = mum.suggestion();
        assert_eq!(
            (
                suggestion.heard.as_str(),
                suggestion.meant.as_str(),
                suggestion.count
            ),
            ("MUM", "MOM", 2)
        );
    }

    #[test]
    fn only_a_clear_verdict_corrects_and_everything_else_is_left_to_a_person() {
        let text = "MUM dan DPR di Kinetic, lalu Etikor.";
        let candidates = candidates(
            text,
            &[
                correction("MUM", "MOM"),
                correction("DPR", "BPR"),
                correction("Kinetic", "Kinetik"),
                correction("Etikor", "Epicor"),
            ],
        );
        let answer = "```json\n[{\"heard\":\"MUM\",\"verdict\":\"Typo\"},{\"heard\":\"dpr\",\"verdict\":\"unsure\"},\
                      {\"heard\":\"Kinetic\",\"verdict\":\"term\"},{\"heard\":\"Etikor\",\"verdict\":\"probably\"}]\n```";
        assert_eq!(
            parse_verdicts(answer, &candidates),
            [
                Verdict::Typo,
                Verdict::Unsure,
                Verdict::Term,
                Verdict::Unsure
            ]
        );
        // An answer that skips candidates is matched by the word, not by its place.
        assert_eq!(
            parse_verdicts(r#"[{"heard":"Kinetic","verdict":"typo"}]"#, &candidates),
            [
                Verdict::Unsure,
                Verdict::Unsure,
                Verdict::Typo,
                Verdict::Unsure
            ]
        );
        assert_eq!(
            parse_verdicts("I cannot tell.", &candidates),
            [Verdict::Unsure; 4]
        );
    }
}
