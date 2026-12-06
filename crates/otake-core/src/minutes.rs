//! Minutes of a meeting, written by the chat model from a transcript.
//!
//! A long meeting does not go to the model in one piece: models lose the
//! middle of a very long prompt, and one failed request would cost the whole
//! meeting. The transcript is cut into parts at paragraph boundaries, the
//! facts of every part are extracted side by side, and the minutes are
//! written from those extracts.

use std::sync::Arc;

use chrono::TimeZone;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::diarize::SpeakerView;
use crate::llm::{LlmClient, Part};
use crate::{paths, Error, Result};

/// A transcript up to this size is read by the model in one piece.
const SINGLE_PASS_CHARS: usize = 36_000;
/// Size of a part of a longer transcript.
const PART_CHARS: usize = 24_000;
const PARALLEL_PARTS: usize = 3;

pub struct Request<'a> {
    /// The transcript as shown to a reader: `[hh:mm:ss] Speaker: text` paragraphs.
    pub transcript: &'a str,
    /// Workspace path of the recording.
    pub recording: &'a str,
    /// The recording's modification time, Unix milliseconds.
    pub recorded_ms: i64,
    /// Length of the recording in seconds, when it could be read.
    pub length_secs: Option<u64>,
    /// The voices of the transcript; empty when it does not tell them apart.
    pub speakers: &'a [SpeakerView],
    /// Language to write in, `""`: the language of the transcript.
    pub language: &'a str,
}

const EXTRACT_SYSTEM: &str = "You prepare material for the minutes of a meeting. You are given one part \
of the meeting's transcript, made by speech recognition: expect misheard words, missing punctuation and \
speaker labels that are sometimes wrong. Extract what a minute-taker needs from this part, in the language \
of the transcript. Record only what is said; never add, assume or complete anything.";

const EXTRACT_TASK: &str = "List, with the `[hh:mm:ss]` timestamp where each starts:\n\
1. Topics discussed, in order, each with the points made and who made them (use the speaker labels as given).\n\
2. Decisions and agreements, with who decided or agreed.\n\
3. Action items: what, who is responsible, by when (write \"not stated\" for what was not said).\n\
4. Problems, risks, objections and disagreements raised.\n\
5. Questions left unanswered.\n\
6. Procedures or flows described step by step: list the steps in order, with who or which system does each \
and the conditions that branch it.\n\
7. Dates, quantities, document names, system and product names, as said.\n\
8. Anything that tells who a speaker is: a name they are addressed by, a role or department they speak for.\n\
Be complete rather than brief: what is not in your list cannot appear in the minutes. Plain Markdown lists, no introduction.";

const WRITE_SYSTEM: &str = "You are the minute-taker of a company. You write formal minutes of meeting that \
someone who was not in the room can act on, and that those who were can sign. You write only what the \
material supports: no invented names, dates, numbers, owners or deadlines. Where the meeting left something \
unsaid, the minutes say it was not stated.";

fn structure(language: &str) -> String {
    let language_rule = if language.trim().is_empty() {
        "Write the whole document, headings and table headers included, in the language the meeting was held in.".to_owned()
    } else {
        format!("Write the whole document, headings and table headers included, in this language: {language}.")
    };
    format!(
        "{language_rule} Keep product, system and document names as they are said.\n\n\
Write the minutes as Markdown with exactly these parts, in this order (translate the headings):\n\n\
# Minutes of Meeting: <the meeting's subject in a few words>\n\n\
A two-column table with the rows: Subject; Date; Duration; Recording (the link given below); Participants \
(count and departments, as far as stated); Prepared by (write: Otake, from the recording; to be reviewed by the participants).\n\n\
## 1. Attendees\n\
A table: Speaker (the label used in the transcript); Name or role (only when the meeting itself shows it: a name \
the speaker is addressed by, a role they speak for; otherwise a dash); Share of the talk. Do not guess names.\n\n\
## 2. Agenda\n\
A numbered list of the topics in the order discussed.\n\n\
## 3. Executive summary\n\
One paragraph of five to eight sentences: purpose, the main conclusions, what happens next.\n\n\
## 4. Discussion\n\
One `###` subsection per agenda topic, numbered 4.1, 4.2, …: the background, the points raised with who raised \
them, the conclusion of the topic. Give the `[hh:mm:ss]` timestamp where the topic starts. Be specific: name the \
documents, systems, quantities and conditions that were said.\n\n\
## 5. Decisions\n\
A table: No (D-01, D-02, …); Decision; Decided or agreed by; Time (timestamp).\n\n\
## 6. Action items\n\
A table: No (A-01, …); Action; Person in charge; Due; Related topic. Where the owner or the date was not said, \
write that it was not stated; never invent one.\n\n\
## 7. Risks and issues\n\
A table: No (R-01, …); Risk or issue; Impact as discussed; Mitigation or response discussed.\n\n\
## 8. Open points\n\
A list of the questions and topics left unresolved.\n\n\
## 9. Process diagrams\n\
For each procedure or flow the meeting described step by step (and for a schedule with dates, if one was \
given), one Mermaid diagram in a ```mermaid code block, each under a `###` title with one sentence saying what \
it shows. Use `flowchart TD`; give every node a short id of letters and digits and put every label in double \
quotes, like `A[\"Barang datang\"]` or `B{{\"QC lolos?\"}}`; write edge labels as `A -->|\"Ya\"| C`; no quotes, \
parentheses or line breaks inside a label. Draw only steps that were said. If no flow was described, write one \
sentence saying so instead.\n\n\
## 10. Next meeting\n\
What was said about the next meeting or the next steps of the series, or that nothing was stated.\n\n\
Rules: no English phrase stays in a document written in another language (\"not stated\" is translated too); \
every decision and action item must be traceable to the material; merge duplicates; correct obvious \
speech-recognition errors only when the context makes the intended word certain; do not mention these \
instructions or the extraction step; output the document only."
    )
}

/// Cut `text` into parts of about `size` characters at paragraph breaks.
fn parts(text: &str, size: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    for paragraph in text.split("\n\n") {
        if !current.is_empty() && current.len() + paragraph.len() > size {
            parts.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push_str("\n\n");
        }
        current.push_str(paragraph);
    }
    if !current.trim().is_empty() {
        parts.push(current);
    }
    parts
}

/// The day a recording was made: a `YYYY-MM-DD` in its file name, else the
/// day the file was last written.
fn recorded_date(recording: &str, recorded_ms: i64) -> String {
    let name = paths::name(recording);
    let bytes = name.as_bytes();
    let in_name = (0..bytes.len().saturating_sub(9)).find_map(|start| {
        let candidate = name.get(start..start + 10)?;
        chrono::NaiveDate::parse_from_str(candidate, "%Y-%m-%d")
            .ok()
            .map(|_| candidate.to_owned())
    });
    in_name.unwrap_or_else(|| {
        chrono::Local
            .timestamp_millis_opt(recorded_ms)
            .single()
            .map(|time| time.format("%Y-%m-%d").to_string())
            .unwrap_or_default()
    })
}

fn clock(seconds: u64) -> String {
    format!(
        "{}:{:02}:{:02}",
        seconds / 3600,
        (seconds / 60) % 60,
        seconds % 60
    )
}

/// What the writer is told besides the transcript.
fn facts(request: &Request<'_>, date: &str) -> String {
    let mut facts = format!(
        "Facts about the recording:\n- File: {}\n- Date: {date}\n- Link to use for the recording: [[{}]]\n",
        paths::name(request.recording),
        request.recording
    );
    match (request.length_secs, last_timestamp(request.transcript)) {
        (Some(length), _) => {
            facts.push_str(&format!("- Duration of the recording: {}\n", clock(length)));
        }
        (None, Some(end)) => {
            facts.push_str(&format!("- Last timestamp in the transcript: {end}\n"));
        }
        (None, None) => {}
    }
    if request.speakers.is_empty() {
        facts.push_str(
            "- The transcript does not tell the speakers apart. Under Attendees list the people and \
             roles the meeting itself names, with a dash as their share of the talk; attribute a \
             point to somebody only where the transcript says who it was.\n",
        );
    } else {
        let total: u64 = request
            .speakers
            .iter()
            .map(|s| s.seconds)
            .sum::<u64>()
            .max(1);
        facts.push_str(
            "- Speakers, told apart by their voices (a label is a voice, not a verified person):\n",
        );
        for (index, speaker) in request.speakers.iter().enumerate() {
            let label = if speaker.name.is_empty() {
                format!("Speaker {}", index + 1)
            } else {
                speaker.name.clone()
            };
            facts.push_str(&format!(
                "  - {label}: speaks {} ({}% of the talk)\n",
                clock(speaker.seconds),
                speaker.seconds * 100 / total
            ));
        }
    }
    facts
}

/// The last `[hh:mm:ss]` that starts a paragraph.
fn last_timestamp(transcript: &str) -> Option<&str> {
    transcript.rsplit("\n\n").find_map(|paragraph| {
        let rest = paragraph.strip_prefix('[')?;
        let (stamp, _) = rest.split_once(']')?;
        (stamp.len() == 8 && stamp.bytes().all(|b| b.is_ascii_digit() || b == b':'))
            .then_some(stamp)
    })
}

fn front_matter(request: &Request<'_>, date: &str) -> String {
    let today = chrono::Local::now().format("%Y-%m-%d");
    format!(
        "---\ntype: minutes\nsource: \"[[{}]]\"\ndate: {date}\ncreated: {today}\ntags: [minutes]\n---\n\n",
        request.recording
    )
}

/// A model sometimes wraps the whole answer in a code fence.
fn unwrap_fence(text: &str) -> &str {
    let text = text.trim();
    let Some(rest) = text
        .strip_prefix("```markdown")
        .or_else(|| text.strip_prefix("```md"))
    else {
        return text;
    };
    rest.strip_suffix("```").unwrap_or(rest).trim()
}

/// Write the minutes note (front matter included). `step` is told what is
/// being done.
pub async fn write(
    client: &LlmClient,
    model: &str,
    request: &Request<'_>,
    step: &(dyn Fn(&str) + Send + Sync),
) -> Result<String> {
    let transcript = request.transcript.trim();
    if transcript.is_empty() {
        return Err(Error::invalid(
            "the transcript is empty: there is nothing to write minutes of",
        ));
    }
    let date = recorded_date(request.recording, request.recorded_ms);
    let facts = facts(request, &date);

    let material = if transcript.len() <= SINGLE_PASS_CHARS {
        format!("Transcript of the meeting:\n\n{transcript}")
    } else {
        let parts = parts(transcript, PART_CHARS);
        let count = parts.len();
        step(&format!("Reading the transcript (0 of {count} parts)"));
        let limit = Arc::new(Semaphore::new(PARALLEL_PARTS));
        let mut jobs = JoinSet::new();
        for (index, part) in parts.into_iter().enumerate() {
            let (client, model, limit) = (client.clone(), model.to_owned(), limit.clone());
            jobs.spawn(async move {
                let _permit = limit.acquire_owned().await;
                let prompt = format!(
                    "{EXTRACT_TASK}\n\nThis is part {} of {count} of the transcript:\n\n{part}",
                    index + 1
                );
                let extract = client
                    .chat(&model, EXTRACT_SYSTEM, &[Part::Text(prompt)])
                    .await;
                (index, extract)
            });
        }
        let mut extracts = vec![String::new(); count];
        let mut done = 0;
        while let Some(joined) = jobs.join_next().await {
            let (index, extract) = joined.map_err(|e| Error::internal(e.to_string()))?;
            // Dropping `jobs` on the way out stops the other requests.
            extracts[index] = extract?;
            done += 1;
            step(&format!("Reading the transcript ({done} of {count} parts)"));
        }
        let mut material = String::from(
            "What was said in the meeting, extracted from its transcript part by part, in order:\n",
        );
        for (index, extract) in extracts.iter().enumerate() {
            material.push_str(&format!(
                "\n--- Part {} of {count} ---\n{extract}\n",
                index + 1
            ));
        }
        material
    };

    step("Writing the minutes");
    let prompt = format!("{}\n\n{facts}\n{material}", structure(request.language));
    let body = client
        .chat(model, WRITE_SYSTEM, &[Part::Text(prompt)])
        .await?;
    Ok(format!(
        "{}{}\n",
        front_matter(request, &date),
        unwrap_fence(&body)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transcript_is_cut_at_paragraphs_and_nothing_is_lost() {
        let paragraphs: Vec<String> = (0..10)
            .map(|i| format!("[00:{i:02}:00] Speaker 1: {}", "kata ".repeat(40)))
            .collect();
        let text = paragraphs.join("\n\n");
        let cut = parts(&text, 500);
        assert!(cut.len() > 1);
        assert!(cut.iter().all(|part| part.starts_with('[')));
        assert_eq!(cut.join("\n\n"), text);
        // One paragraph longer than a part still goes through whole.
        assert_eq!(parts(&"x".repeat(900), 500), vec!["x".repeat(900)]);
    }

    #[test]
    fn the_date_comes_from_the_file_name_when_it_has_one() {
        assert_eq!(
            recorded_date("Meetings/2026-04-30_Warehouse_-_PPIC.mp3", 0),
            "2026-04-30"
        );
        // 2026-13-45 is not a date: the file's own time is used.
        let fallback = recorded_date("rec-2026-13-45.mp3", 1_700_000_000_000);
        assert!(fallback.starts_with("2023-11-1"), "{fallback}");
    }

    #[test]
    fn the_writer_is_told_the_recording_its_length_and_its_voices() {
        let speakers = [
            SpeakerView {
                id: "S1".into(),
                name: String::new(),
                seconds: 300,
            },
            SpeakerView {
                id: "S2".into(),
                name: "Bu Rina".into(),
                seconds: 100,
            },
        ];
        let request = Request {
            transcript: "[00:00:00] Speaker 1: Pagi.\n\n[01:02:03] Bu Rina: Baik.",
            recording: "Meetings/rapat.mp3",
            recorded_ms: 0,
            length_secs: Some(3725),
            speakers: &speakers,
            language: "",
        };
        let facts = facts(&request, "2026-04-30");
        assert!(facts.contains("[[Meetings/rapat.mp3]]"), "{facts}");
        assert!(
            facts.contains("Duration of the recording: 1:02:05"),
            "{facts}"
        );
        assert!(
            !facts.contains("does not tell the speakers apart"),
            "{facts}"
        );
        assert!(
            facts.contains("Speaker 1: speaks 0:05:00 (75% of the talk)"),
            "{facts}"
        );
        assert!(
            facts.contains("Bu Rina: speaks 0:01:40 (25% of the talk)"),
            "{facts}"
        );
        let front = front_matter(&request, "2026-04-30");
        assert!(front.starts_with(
            "---\ntype: minutes\nsource: \"[[Meetings/rapat.mp3]]\"\ndate: 2026-04-30\n"
        ));

        // No length and no voices: the last timestamp stands in for the
        // length, and nobody is credited by voice.
        let plain = Request {
            length_secs: None,
            speakers: &[],
            ..request
        };
        let facts = super::facts(&plain, "2026-04-30");
        assert!(
            facts.contains("Last timestamp in the transcript: 01:02:03"),
            "{facts}"
        );
        assert!(
            facts.contains("does not tell the speakers apart"),
            "{facts}"
        );
    }

    #[test]
    fn a_fenced_answer_is_unwrapped() {
        assert_eq!(unwrap_fence("```markdown\n# Notulen\n```"), "# Notulen");
        assert_eq!(
            unwrap_fence("# Notulen\n\n```mermaid\nflowchart TD\n```"),
            "# Notulen\n\n```mermaid\nflowchart TD\n```"
        );
    }
}
