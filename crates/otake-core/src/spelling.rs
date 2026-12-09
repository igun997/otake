//! Names and terms speech recognition misspelled, found by the chat model.
//!
//! Whisper spells what it does not know by ear: a company becomes three
//! companies, a colleague's name a word that sounds like it. The chat model
//! is asked which words of a transcript are such misspellings and what was
//! meant. It only names them: the corrections are made here, word for word,
//! so that nothing else of the transcript changes and every correction can
//! be listed for the reader.

use serde::Deserialize;

const HEARD_MIN_CHARS: usize = 3;
const HEARD_MAX_CHARS: usize = 40;
const MEANT_MAX_CHARS: usize = 60;
const MAX_CORRECTIONS: usize = 80;
/// How many corrections the note for the reader spells out.
const NOTED: usize = 30;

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
Speech recognition spells names and terms it does not know by ear, and often the same one in several ways.\n\n\
{known}List the words or short phrases of the transcript that are such misspellings of a person's name, a \
company, a product, a system or a technical term, each with the spelling that was meant. List one only when \
you are sure what was meant: it is spelled in the list above, it is a known product or company, or the \
transcript itself spells it right elsewhere. Leave ordinary words, grammar and style alone, and do not \
translate.\n\n\
Answer with a JSON array like [{{\"heard\": \"epicore\", \"meant\": \"Epicor\"}}] and nothing else; [] \
when there is nothing to correct.\n\nTranscript:\n{excerpt}"
    )
}

/// The corrections in the model's answer that can be made safely: a word of
/// some length for a spelling of one line, none twice.
pub fn parse(answer: &str) -> Vec<Correction> {
    let Some(json) = answer
        .find('[')
        .zip(answer.rfind(']'))
        .and_then(|(from, to)| answer.get(from..=to))
    else {
        return Vec::new();
    };
    let listed: Vec<Correction> = serde_json::from_str(json).unwrap_or_default();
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
