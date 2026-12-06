//! What the AI panel shows, as plain data: the labels and states the web
//! panel derives from a file's meta, the generated text split into its
//! summary and its timed transcript, and the shares of the speakers. Nothing
//! here touches the screen, so the rules are tested on their own.

use crate::api::{Kind, Speaker};
use crate::media::format::format_clock;
use crate::ui::Tone;

/// What the file was processed as, in the words of `AiPanel.svelte`.
pub fn mode_label(kind: Kind, mode: &str) -> &'static str {
    match mode {
        "advanced" => match kind {
            Kind::Audio => "Transcribed, and summarised when a model is set",
            Kind::Video => "Key frames to the model, audio transcribed",
            _ => "Advanced (multimodal AI)",
        },
        "text" => "Text extraction",
        "reference" => "Reference only",
        _ => "",
    }
}

/// The word that shows the state of the AI work on a file.
pub fn status_label(status: &str, progress: Option<u8>) -> String {
    match status {
        "reference" => "Reference only".into(),
        "queued" => "Queued".into(),
        "processing" => match progress {
            Some(percent) => format!("Processing {percent}%"),
            None => "Processing".into(),
        },
        "done" => "Done".into(),
        "failed" => "Failed".into(),
        _ => String::new(),
    }
}

pub fn status_tone(status: &str) -> Tone {
    match status {
        "done" => Tone::Ok,
        "failed" => Tone::Danger,
        "queued" => Tone::Warn,
        "processing" => Tone::Accent,
        _ => Tone::Neutral,
    }
}

/// Whether the work is waiting for the model or running, so the button waits.
pub fn is_busy(status: &str) -> bool {
    matches!(status, "queued" | "processing")
}

pub fn process_label(status: &str) -> &'static str {
    match status {
        "done" | "failed" => "Process again",
        _ => "Process with AI",
    }
}

/// The transcription progress of `path`: the server reports one file at a
/// time, so it only applies when that file is this one.
pub fn progress_for(path: &str, processing: Option<&str>, progress: Option<u8>) -> Option<u8> {
    (processing == Some(path)).then_some(progress).flatten()
}

/// "Creating minutes…", or the step the server is on while it writes them.
pub fn minutes_label(step: &str) -> String {
    if step.is_empty() {
        "Creating minutes…".into()
    } else {
        step.into()
    }
}

/// "Jan 5, 2026, 7:29 AM": the time a file was processed, in local time.
pub fn format_processed(millis: i64) -> String {
    chrono::DateTime::from_timestamp_millis(millis)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%b %-d, %Y, %-I:%M %p")
                .to_string()
        })
        .unwrap_or_default()
}

/// The name a speaker has, or "Speaker N" for a voice nobody named yet.
pub fn speaker_label(speaker: &Speaker) -> String {
    let name = speaker.name.trim();
    if name.is_empty() {
        let number = speaker
            .id
            .strip_prefix(|c| c == 'S' || c == 's')
            .unwrap_or(&speaker.id);
        format!("Speaker {number}")
    } else {
        name.to_owned()
    }
}

/// The share of the talk time, in percent.
pub fn share_of(seconds: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        seconds as f64 / total as f64 * 100.0
    }
}

/// One paragraph of the transcript. `start` is where it begins in the
/// recording; a paragraph without a time stamp is not seekable.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub start: Option<f64>,
    pub speaker: Option<String>,
    pub text: String,
}

/// The generated text, cut where its transcript is: what comes before it
/// (the summary), the transcript paragraphs, and what comes after it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Generated {
    pub head: String,
    pub transcript: Option<Vec<Line>>,
    pub tail: String,
}

const TRANSCRIPT_HEADING: &str = "## Transcript";

/// Cuts `text` at its `## Transcript` section. `speakers` are the labels
/// the speakers have in the text, so that "Name: " opens a paragraph only
/// when it names one of them.
pub fn split(text: &str, speakers: &[String]) -> Generated {
    let lines: Vec<&str> = text.lines().collect();
    let Some(start) = lines
        .iter()
        .position(|line| line.trim() == TRANSCRIPT_HEADING)
    else {
        return Generated {
            head: text.to_owned(),
            ..Generated::default()
        };
    };
    let end = lines[start + 1..]
        .iter()
        .position(|line| line.starts_with("## "))
        .map_or(lines.len(), |offset| start + 1 + offset);
    let body = lines[start + 1..end]
        .split(|line| line.trim().is_empty())
        .filter(|paragraph| !paragraph.is_empty())
        .map(|paragraph| {
            let joined = paragraph
                .iter()
                .map(|line| line.trim())
                .collect::<Vec<_>>()
                .join(" ");
            line_of(&joined, speakers)
        })
        .collect();
    Generated {
        head: lines[..start].join("\n"),
        transcript: Some(body),
        tail: lines[end..].join("\n"),
    }
}

/// One transcript paragraph: `[hh:mm:ss] Name: words`, or words alone.
fn line_of(paragraph: &str, speakers: &[String]) -> Line {
    let stamped = paragraph
        .strip_prefix('[')
        .and_then(|rest| rest.split_once("] "))
        .and_then(|(stamp, text)| Some((parse_clock(stamp)?, text)));
    let Some((start, text)) = stamped else {
        return Line {
            start: None,
            speaker: None,
            text: paragraph.to_owned(),
        };
    };
    let named = speakers.iter().find_map(|name| {
        text.strip_prefix(name.as_str())
            .and_then(|rest| rest.strip_prefix(": "))
            .map(|rest| (name.clone(), rest))
    });
    match named {
        Some((speaker, rest)) => Line {
            start: Some(start),
            speaker: Some(speaker),
            text: rest.to_owned(),
        },
        None => Line {
            start: Some(start),
            speaker: None,
            text: text.to_owned(),
        },
    }
}

/// Seconds from `m:ss`, `mm:ss` or `h:mm:ss`, as the transcript writes them.
pub fn parse_clock(stamp: &str) -> Option<f64> {
    let parts: Vec<u64> = stamp
        .split(':')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    match parts[..] {
        [minutes, seconds] => Some((minutes * 60 + seconds) as f64),
        [hours, minutes, seconds] => Some((hours * 3600 + minutes * 60 + seconds) as f64),
        _ => None,
    }
}

/// The paragraph that plays at `position`: the last one that has begun.
pub fn active_line(lines: &[Line], position: f64) -> Option<usize> {
    lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| line.start.map(|start| (index, start)))
        .take_while(|(_, start)| *start <= position)
        .last()
        .map(|(index, _)| index)
}

/// The time a transcript paragraph starts, as the panel prints it.
pub fn stamp_label(start: f64) -> String {
    format_clock(start)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speaker(id: &str, name: &str, seconds: u64) -> Speaker {
        Speaker {
            id: id.into(),
            name: name.into(),
            seconds,
        }
    }

    fn stamped(start: Option<f64>) -> Line {
        Line {
            start,
            speaker: None,
            text: String::new(),
        }
    }

    #[test]
    fn active_line_is_the_last_paragraph_that_has_begun() {
        let lines = [
            stamped(Some(0.0)),
            stamped(None),
            stamped(Some(10.0)),
            stamped(Some(25.0)),
        ];
        assert_eq!(active_line(&lines, 0.0), Some(0));
        assert_eq!(active_line(&lines, 9.9), Some(0));
        assert_eq!(active_line(&lines, 10.0), Some(2));
        assert_eq!(active_line(&lines, 24.0), Some(2));
        assert_eq!(active_line(&lines, 500.0), Some(3));
    }

    #[test]
    fn active_line_is_none_before_the_first_paragraph() {
        let lines = [stamped(Some(5.0))];
        assert_eq!(active_line(&lines, 4.0), None);
        assert_eq!(active_line(&[], 4.0), None);
        assert_eq!(active_line(&[stamped(None)], 4.0), None);
    }

    #[test]
    fn clocks_are_read_from_minutes_and_hours() {
        assert_eq!(parse_clock("00:01:02"), Some(62.0));
        assert_eq!(parse_clock("1:02:03"), Some(3723.0));
        assert_eq!(parse_clock("12:05"), Some(725.0));
        assert_eq!(parse_clock("soon"), None);
        assert_eq!(parse_clock("1:x"), None);
    }

    #[test]
    fn time_stamps_print_as_the_player_prints_them() {
        assert_eq!(stamp_label(0.0), "0:00");
        assert_eq!(stamp_label(62.4), "1:02");
        assert_eq!(stamp_label(3723.0), "1:02:03");
    }

    #[test]
    fn transcript_is_cut_out_of_the_generated_text() {
        let text = "Summary of the call.\n\n## Keywords\nlaunch, price\n\n## Transcript\n\n\
                    [00:00:01] Speaker 1: Hello there.\n\n\
                    [00:00:15] Ana: Hi, how are you?\n\n\
                    ## Other\nAfter it.";
        let speakers = vec!["Speaker 1".to_owned(), "Ana".to_owned()];
        let split = split(text, &speakers);
        assert_eq!(
            split.head,
            "Summary of the call.\n\n## Keywords\nlaunch, price\n"
        );
        assert_eq!(split.tail, "## Other\nAfter it.");
        assert_eq!(
            split.transcript,
            Some(vec![
                Line {
                    start: Some(1.0),
                    speaker: Some("Speaker 1".into()),
                    text: "Hello there.".into(),
                },
                Line {
                    start: Some(15.0),
                    speaker: Some("Ana".into()),
                    text: "Hi, how are you?".into(),
                },
            ])
        );
    }

    #[test]
    fn a_colon_only_opens_a_speaker_when_it_names_one() {
        let text = "## Transcript\n\n[00:00:03] Note: the price is fixed.";
        let split = split(text, &["Speaker 1".to_owned()]);
        let lines = split.transcript.expect("a transcript");
        assert_eq!(lines[0].speaker, None);
        assert_eq!(lines[0].text, "Note: the price is fixed.");
    }

    #[test]
    fn text_without_a_transcript_is_all_head() {
        let split = split("A photo of a bridge.", &[]);
        assert_eq!(split.head, "A photo of a bridge.");
        assert_eq!(split.transcript, None);
        assert!(split.tail.is_empty());
    }

    #[test]
    fn a_paragraph_without_a_stamp_is_kept_but_not_seekable() {
        let split = split("## Transcript\n\nNone", &[]);
        assert_eq!(
            split.transcript,
            Some(vec![Line {
                start: None,
                speaker: None,
                text: "None".into(),
            }])
        );
    }

    #[test]
    fn status_words_follow_the_state_and_the_progress() {
        assert_eq!(status_label("processing", Some(40)), "Processing 40%");
        assert_eq!(status_label("processing", None), "Processing");
        assert_eq!(status_label("reference", None), "Reference only");
        assert!(is_busy("queued"));
        assert!(is_busy("processing"));
        assert!(!is_busy("done"));
        assert_eq!(process_label("failed"), "Process again");
        assert_eq!(process_label("reference"), "Process with AI");
    }

    #[test]
    fn progress_only_applies_to_the_file_being_processed() {
        assert_eq!(progress_for("a.mp3", Some("a.mp3"), Some(40)), Some(40));
        assert_eq!(progress_for("a.mp3", Some("b.mp3"), Some(40)), None);
        assert_eq!(progress_for("a.mp3", None, None), None);
    }

    #[test]
    fn modes_read_as_the_web_reads_them() {
        assert_eq!(
            mode_label(Kind::Audio, "advanced"),
            "Transcribed, and summarised when a model is set"
        );
        assert_eq!(
            mode_label(Kind::Image, "advanced"),
            "Advanced (multimodal AI)"
        );
        assert_eq!(mode_label(Kind::Pdf, "text"), "Text extraction");
        assert_eq!(mode_label(Kind::Audio, "reference"), "Reference only");
    }

    #[test]
    fn speakers_are_named_or_numbered_and_share_the_talk() {
        assert_eq!(speaker_label(&speaker("S2", "", 10)), "Speaker 2");
        assert_eq!(speaker_label(&speaker("S1", "  Ana ", 10)), "Ana");
        assert_eq!(share_of(25, 100), 25.0);
        assert_eq!(share_of(5, 0), 0.0);
    }
}
