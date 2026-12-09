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

use serde::Deserialize;

const HEARD_MIN_CHARS: usize = 3;
const HEARD_MAX_CHARS: usize = 40;
const MEANT_MAX_CHARS: usize = 60;
const MAX_CORRECTIONS: usize = 80;
/// How many corrections the note for the reader spells out.
const NOTED: usize = 30;
/// A sentence shorter than this is not judged: "Oke." is said all the time.
const NOISE_MIN_CHARS: usize = 12;
const NOISE_MAX_CHARS: usize = 240;
/// The model may take out this share of a transcript at most.
const NOISE_MAX_PERCENT: usize = 3;

pub const SYSTEM: &str =
    "You proofread transcripts made by speech recognition. You answer with JSON only.";

/// A misspelling and the spelling that was meant.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Correction {
    #[serde(default)]
    pub heard: String,
    #[serde(default)]
    pub meant: String,
}

/// What the model is asked. `people` and `shown` are spellings read off the
/// recording itself (names on screen, what was shared); `excerpt` is the
/// transcript, or stretches of it when `cut_note` says so.
pub fn prompt(
    name: &str,
    people: &[String],
    shown: &[String],
    cut_note: &str,
    excerpt: &str,
) -> String {
    let mut known = String::new();
    if !people.is_empty() || !shown.is_empty() {
        known.push_str("Spellings to go by, read off the recording's own screen:\n");
        if !people.is_empty() {
            known.push_str(&format!("- People: {}\n", people.join(", ")));
        }
        if !shown.is_empty() {
            known.push_str(&format!("- Shared on screen: {}\n", shown.join("; ")));
        }
        known.push('\n');
    }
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

/// The corrections in the model's answer that can be made safely: a word of
/// some length for a spelling of one line, none twice.
pub fn parse(answer: &str) -> Vec<Correction> {
    let listed = read(answer).spellings;
    let plain = |text: &str| !text.contains(['{', '}', '[', ']', '\n', '\r']);
    let mut kept: Vec<Correction> = Vec::new();
    for correction in listed {
        let (heard, meant) = (correction.heard.trim(), correction.meant.trim());
        let heard_chars = heard.chars().count();
        if !(HEARD_MIN_CHARS..=HEARD_MAX_CHARS).contains(&heard_chars)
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

/// `text` with every correction made, and how often each was: whole words
/// only, whatever their case, the longest misspelling first, and never
/// inside a `{{S1}}` speaker placeholder. What a correction put in is not
/// corrected again.
pub fn apply(text: &str, corrections: &[Correction]) -> (String, Vec<usize>) {
    let mut longest_first: Vec<usize> = (0..corrections.len()).collect();
    longest_first.sort_by_key(|&index| std::cmp::Reverse(corrections[index].heard.len()));
    let boundary = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());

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
}
