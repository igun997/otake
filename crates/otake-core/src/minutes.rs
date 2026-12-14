//! Minutes of a meeting, written by the chat model from a transcript.
//!
//! A long meeting does not go to the model in one piece: models lose the
//! middle of a very long prompt, and one failed request would cost the whole
//! meeting. The transcript is cut into parts at paragraph boundaries, the
//! facts of every part are extracted side by side, and the minutes are
//! written from those extracts.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use chrono::TimeZone;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::callvideo::Screen;
use crate::diarize::SpeakerView;
use crate::llm::{LlmClient, Part};
use crate::{paths, Error, Result};

/// A transcript up to this size is read by the model in one piece.
const SINGLE_PASS_CHARS: usize = 36_000;
/// Size of a part of a longer transcript.
const PART_CHARS: usize = 24_000;
const PARALLEL_PARTS: usize = 3;
/// A meeting gets a picture for about every this many minutes of it, within
/// these bounds: enough to show what was looked at, not an album.
const MINUTES_PER_SCREEN: u64 = 6;
const FEWEST_SCREENS: u64 = 3;
const MOST_SCREENS: u64 = 12;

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
    /// The speakers carry the names the recording showed on screen, not
    /// labels of voices.
    pub named_on_screen: bool,
    /// What a video recording shared on screen, in order; empty for audio.
    pub screens: &'a [Screen],
    /// Language to write in, `""`: the language of the transcript.
    pub language: &'a str,
    /// The text of earlier minutes in the format the company uses, which these follow.
    pub example: Option<&'a str>,
    /// Names, products and abbreviations of the workspace as they are spelled.
    pub terms: &'a [String],
}

/// Most terms the writer is told: the ones a workspace confirmed first.
const MOST_TERMS: usize = 150;

/// How much of an example is shown to the writer.
pub const EXAMPLE_CHARS: usize = 12_000;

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
6. Requirements: everything someone asks a system, a document or a process to do or to have (a field, a \
check, a report, a printout, an approval, a step done for many records at once, a link to another system), \
who asks, and what was answered: that it exists already, that it has to be built or changed, or nothing.\n\
7. Procedures or flows described step by step: list the steps in order, with who or which system does each \
and the conditions that branch it.\n\
8. Dates, quantities, document names, system and product names, as said.\n\
9. Anything that tells who a speaker is: a name they are addressed by, a role or department they speak for.\n\
Be complete rather than brief: what is not in your list cannot appear in the minutes. Plain Markdown lists, no introduction.";

const WRITE_SYSTEM: &str = "You are the minute-taker of a company. You write formal minutes of meeting that \
someone who was not in the room can act on, and that those who were can sign. You write only what the \
material supports: no invented names, dates, numbers, owners or deadlines. Where the meeting left something \
unsaid, the minutes say it was not stated.";

/// How a screen is marked in the minutes until its picture is put in.
fn marker(index: usize) -> String {
    format!("{{{{V{}}}}}", index + 1)
}

/// What the writer is asked to do with the screens of a video.
fn screens_rule(request: &Request<'_>) -> String {
    if request.screens.is_empty() {
        return String::new();
    }
    let wanted = request
        .length_secs
        .map_or(FEWEST_SCREENS, |secs| secs / 60 / MINUTES_PER_SCREEN)
        .clamp(FEWEST_SCREENS, MOST_SCREENS);
    format!(
        "Screens: the meeting was recorded as a video, and the list \"Shown on screen\" below says what was \
shared and when. Where a screen shows what a topic of the discussion is about (a document, a table, a diagram, a \
system screen that was discussed), put its marker, for example {}, on a line of its own right after the \
paragraph that discusses it, and on the next line one sentence in italics saying what the screen shows and \
why it matters there. Use only markers from the list, each at most once; pick the most telling screens, at \
most {wanted} in all, and none for a screen nobody talked about.\n\n",
        marker(2)
    )
}

/// Most process diagrams in one set of minutes: a reader looks at a few, not at an album.
const MOST_DIAGRAMS: usize = 8;

/// What Otake's own minutes hold, in order. `{DIAGRAMS}` stands for [`MOST_DIAGRAMS`].
const STANDARD_PARTS: &str = "# Minutes of Meeting: <the meeting's subject in a few words>\n\n\
A two-column table with the rows: Subject; Date; Duration; Recording (the link given below); Participants \
(count and departments, as far as stated); Prepared by (write: Otake, from the recording; to be reviewed by the participants).\n\n\
## 1. Attendees\n\
A table: Name (as the meeting says it: the name a person is addressed by or introduces themselves with); Role or \
department (as far as the meeting shows it); Speaker (the label of the voice in the transcript, when it is clear \
which voice the person is; otherwise a dash). One row for each person the meeting names. The voices nobody named \
go together in one last row that says how many they are. Do not guess names.\n\n\
## 2. Agenda\n\
A numbered list of the topics in the order discussed.\n\n\
## 3. Executive summary\n\
One paragraph of five to eight sentences: purpose, the main conclusions, what happens next.\n\n\
## 4. Discussion\n\
One `###` subsection per agenda topic, numbered 4.1, 4.2, …, with the `[hh:mm:ss]` timestamp where the topic \
starts: the background, how it is done today, what was agreed, the options still open with their status, and \
the conclusion of the topic. State what is the case and what was agreed; do not retell who said what, and \
name a person only where it matters who it was (a decision, a commitment, an objection). Be specific: name the \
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
## 9. Requirements\n\
A table: No (RQ-01, …); Requirement (what a system, a document or a process is asked to do or to have: a \
field, a check, a report, a printout, an approval, a step done for many records at once, a link to another \
system); Asked by; Answer in the meeting (that it exists already, that it has to be built or changed, or \
that it was not settled, with the word the meeting used for it, such as standard or custom); Related topic. \
One row for each requirement, also for one that came up only while a topic was discussed. A requirement \
the meeting decided on keeps its row under Decisions as well, and its answer here names that decision by \
its number. This table gathers them for a reader who goes through many minutes; the discussion still \
says what each is about. If \
nothing was asked for, write one sentence saying so instead.\n\n\
## 10. Process diagrams\n\
For the main procedures or flows the meeting described step by step (and for a schedule with dates, if one was \
given): at most {DIAGRAMS} diagrams, the ones a reader needs most, with the steps of one process in one diagram \
rather than a diagram per detail. One Mermaid diagram in a ```mermaid code block, each under a `###` title with one sentence saying what \
it shows. Use `flowchart TD`; give every node a short id of letters and digits and put every label in double \
quotes, like `A[\"Barang datang\"]` or `B{\"QC lolos?\"}`; write edge labels as `A -->|\"Ya\"| C`; no quotes, \
parentheses or line breaks inside a label. Draw only steps that were said. If no flow was described, write one \
sentence saying so instead.\n\n\
## 11. Next meeting\n\
What was said about the next meeting or the next steps of the series, or that nothing was stated.";

/// How the minutes end: the topics to look up in the workspace, which Otake replaces with
/// the documents it finds (see [`with_related`]).
fn related_rule() -> String {
    format!(
        "Last part of the document: a heading that says \"Related documents\" (translated, numbered and styled \
like the other parts), and under it one line for each main topic of the meeting, at most eight, each exactly \
`{FIND_OPEN}<the topic in four to eight words, as one would search for a document about it>{FIND_CLOSE}`. \
Nothing else under that heading: Otake replaces these lines with the documents of the workspace it finds."
    )
}

const FIND_OPEN: &str = "{{FIND: ";
const FIND_CLOSE: &str = "}}";

/// The parts of the document: Otake's own, or those of the minutes the company already writes,
/// kept as they are and enriched with what those lack.
fn parts_rule(request: &Request<'_>) -> String {
    let standard = STANDARD_PARTS.replace("{DIAGRAMS}", &MOST_DIAGRAMS.to_string());
    match request.example {
        None => format!(
            "Write the minutes as Markdown with exactly these parts, in this order (translate the headings):\n\n{standard}"
        ),
        Some(example) => format!(
            "Write the minutes in the format this company already uses. Below is one of its own minutes, as \
text (its pictures and layout are lost). It is another meeting: take its form, never its content.\n\n\
1. Keep every part of the example, in its order, with its title, its numbering style and its table columns, \
word for word as the example writes them, in the language the example writes them in. Write each part's title \
as a `##` heading and the document's title as the one `#` heading.\n\
2. The header keeps the rows of the example, in their order, filled from the facts given and from what the \
meeting says. Where the example has a time and only the duration is known, give the duration. Where the \
meeting does not say, write \"not stated\". After the example's rows add two: the recording (the link given \
below) and who prepared the minutes (write: Otake, from the recording; to be reviewed by the participants).\n\
3. Where the example lists the participants: one row for each person the meeting names as taking part in \
it or in the work it is about (someone addressed in the room, an approver, a person in charge), with the \
role, department or responsibility as far as the meeting shows it. Where it is not clear that such a person \
attends, the row says so. People named only in passing (a name on an example, a name on a screen), teams and \
companies are left out. A voice without a name gets a row of its own, under its label, only when the meeting \
shows its role (for example: the consultant who explains the system). All other voices without a name go \
together in exactly one last row that says how many they are. Do not guess names.\n\
4. Where the example has a table of topics: one row per topic in the order discussed, written the way the \
example writes its rows. The remarks state the outcome of the topic in two to four sentences and give the \
`[hh:mm:ss]` timestamp where it starts; the columns for a due date and a responsible person hold only what \
was said. Right under the table, one `###` subsection per row, titled with its number and topic, holds the \
substance under short labels: how it is done today; what was agreed for the new system; the options \
still open, each with its status; what the system has to do (fields, checks, reports, printouts, approvals); \
the examples and figures given. A label stands on a line of its own, without bold, and ends with a colon. \
Under it comes a list, one fact, step or condition to an item, each a whole sentence. A label is never \
written in bold at the head of an item. Leave out a label that has nothing under it. State what is the case and what \
was agreed, as the example does; do not retell who said what. Name a person only where it matters who it \
was: a decision, a commitment, an objection.\n\
5. Where the example has a to-do or action list: every action item of the meeting goes there, one row each.\n\
6. A part of the example that only lists attachments is left out: these minutes carry their diagrams and \
their related documents as parts of their own.\n\
7. Then add, as further parts numbered on in the example's own style and titled in the language of its \
titles, each of these that the example has nothing like, as the list below describes it: Executive summary \
(this one goes right after the header, unnumbered), Decisions, Risks and issues, Open points, Requirements, \
Process diagrams, Next meeting. A part of the list whose content the example already holds in a part of its own is \
not written again: its participants are the attendees, its topics are the agenda and the discussion, its \
to-do list is the action items. Nothing is said twice, and there is no second title.\n\n\
<example>\n{example}\n</example>\n\n\
The list the added parts come from, in Markdown (its numbers are its own; yours go on from the example's):\n\n{standard}"
        ),
    }
}

fn structure(request: &Request<'_>) -> String {
    let language = request.language;
    let screens_rule = screens_rule(request);
    let parts_rule = parts_rule(request);
    let related_rule = related_rule();
    // A company's own format keeps its own titles: only what is said under them is in the
    // language of the meeting.
    let what = if request.example.is_some() {
        "what the document says"
    } else {
        "the whole document, headings and table headers included,"
    };
    let language_rule = if language.trim().is_empty() {
        format!("Write {what} in the language the meeting was held in.")
    } else {
        format!("Write {what} in this language: {language}.")
    };
    format!(
        "{language_rule} Keep product, system and document names as they are said.\n\n\
{parts_rule}\n\n\
{related_rule}\n\n\
{screens_rule}Rules: what these instructions give in English is said in the language of the meeting (\"not stated\" is \
never left in English, in whole or in part, in a document of another language; a title the example itself \
writes in English stays); \
every decision and action item must be traceable to the material; merge duplicates; correct obvious \
speech-recognition errors only when the context makes the intended word certain; do not mention these \
instructions or the extraction step; output the document only.\n\n\
{writing}\
In minutes the reader is someone who was not in the meeting and has to act on what was said there. \
That reader needs all of it: these rules change how a sentence reads and never how much the minutes hold. \
Every topic of the material gets its row and its subsection, every decision, action item, risk, open \
point and requirement its row, every figure, name and timestamp its place. Do not merge topics to be brief. A part these \
instructions ask for as a table or as lists under labels keeps that form, and a company's own format keeps \
its titles as it writes them.",
        writing = crate::writing::RULES,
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
        facts.push_str(if request.named_on_screen {
            "- Speakers, by the names the meeting app showed on screen while they spoke (a name is an \
             account: one account in a meeting room may be several people, and the transcript then \
             says who is who):\n"
        } else {
            "- Speakers, told apart by their voices (a label is a voice, not a verified person):\n"
        });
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
    if !request.terms.is_empty() {
        let terms: Vec<&str> = request
            .terms
            .iter()
            .take(MOST_TERMS)
            .map(String::as_str)
            .collect();
        facts.push_str(&format!(
            "- Names, products and abbreviations this workspace uses, as they are spelled: {}. Speech \
             recognition mishears such words: where the transcript has a word that sounds like one of them \
             and the context fits, that one is meant, and is written as spelled here.\n",
            terms.join("; ")
        ));
    }
    if !request.screens.is_empty() {
        facts
            .push_str("- Shown on screen (read off the video; the times say from when to when):\n");
        for (index, screen) in request.screens.iter().enumerate() {
            facts.push_str(&format!(
                "  - {} [{} to {}]: {}\n",
                marker(index),
                clock(screen.from_ms / 1000),
                clock(screen.to_ms / 1000),
                screen.what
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

/// The level of a heading line: 2 for `## Title`.
fn heading_level(line: &str) -> Option<usize> {
    let level = line.bytes().take_while(|byte| *byte == b'#').count();
    ((1..=6).contains(&level) && line[level..].starts_with(' ')).then_some(level)
}

/// The minutes with one title and their parts right under it, at `##`.
///
/// A writer that is shown a company's own minutes sometimes takes that document's heading
/// levels over: a second `#` under the title, or parts that begin at `###`. The outline a
/// reader moves through then shows two documents, or no parts at all. Half of the minutes
/// written from one company's example came out that way.
fn leveled(text: &str) -> Cow<'_, str> {
    let mut titles = 0;
    let mut shallowest = None;
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if !fenced {
            match heading_level(line) {
                Some(1) => titles += 1,
                Some(level) => shallowest = Some(shallowest.map_or(level, |s: usize| s.min(level))),
                None => {}
            }
        }
    }
    let up = shallowest.map_or(0, |level| level - 2);
    if titles <= 1 && up == 0 {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + titles);
    let mut titled = false;
    let mut fenced = false;
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        let Some(level) = heading_level(line).filter(|_| !fenced) else {
            out.push_str(line);
            continue;
        };
        let to = match level {
            1 if titled => 2,
            1 => {
                titled = true;
                1
            }
            level => level - up,
        };
        out.extend(std::iter::repeat_n('#', to));
        out.push_str(&line[level..]);
    }
    Cow::Owned(out)
}

/// The screen a line of the minutes marks, when the line is a marker and
/// nothing else.
fn marked(line: &str) -> Option<usize> {
    let number = line.trim().strip_prefix("{{V")?.strip_suffix("}}")?;
    number.parse::<usize>().ok()?.checked_sub(1)
}

/// The screens the minutes ask a picture of, in the order asked, each once.
pub fn screens_asked(note: &str, screens: usize) -> Vec<usize> {
    let mut asked = Vec::new();
    for index in note.lines().filter_map(marked) {
        if index < screens && !asked.contains(&index) {
            asked.push(index);
        }
    }
    asked
}

/// The minutes with every marker replaced by its picture (`pictures` maps a
/// screen to the workspace path of its picture). A marker without a
/// picture goes, and its caption with it.
pub fn with_pictures(note: &str, pictures: &BTreeMap<usize, String>) -> String {
    let caption = |line: &str| {
        let line = line.trim();
        line.len() > 2
            && ((line.starts_with('*') && line.ends_with('*'))
                || (line.starts_with('_') && line.ends_with('_')))
    };
    let mut out = String::with_capacity(note.len());
    let mut placed = BTreeSet::new();
    // After a marker that got no picture: its caption is still to come.
    let mut orphaned = false;
    for line in note.lines() {
        if let Some(index) = marked(line) {
            match pictures.get(&index) {
                Some(path) if placed.insert(index) => {
                    out.push_str(&format!("![[{path}]]\n"));
                    orphaned = false;
                }
                _ => {
                    // The blank line before the marker went with it.
                    if out.ends_with("\n\n") {
                        out.pop();
                    }
                    orphaned = true;
                }
            }
            continue;
        }
        if orphaned {
            if line.trim().is_empty() {
                continue;
            }
            orphaned = false;
            if caption(line) {
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// What a line asks Otake to look up (`""` when it names nothing), when it is one of the
/// lines the writer ends with.
fn find_of(line: &str) -> Option<&str> {
    let line = line
        .trim()
        .trim_start_matches(['-', '*', ' '])
        .trim_matches('`');
    let topic = line
        .strip_prefix(FIND_OPEN.trim_end())?
        .strip_suffix(FIND_CLOSE)?;
    Some(topic.trim())
}

/// The topics the minutes ask Otake to find documents for, in order.
pub fn topics_asked(note: &str) -> Vec<String> {
    note.lines()
        .filter_map(find_of)
        .filter(|topic| !topic.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The minutes with the lines that ask for documents replaced by links to `related` (paths
/// of the workspace). When nothing was found, the lines go and their heading with them.
pub fn with_related(note: &str, related: &[String]) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut listed = false;
    // Shown by its name: a path of several folders is long to read.
    let links: Vec<String> = related
        .iter()
        .map(|path| format!("- [[{path}|{}]]", paths::name(path)))
        .collect();
    for line in note.lines() {
        if find_of(line).is_none() {
            out.push(line);
            continue;
        }
        if listed {
            continue;
        }
        listed = true;
        if links.is_empty() {
            // The heading above the lines, and the blank lines around it.
            while out.last().is_some_and(|last| last.trim().is_empty()) {
                out.pop();
            }
            if out.last().is_some_and(|last| last.starts_with('#')) {
                out.pop();
            }
            while out.last().is_some_and(|last| last.trim().is_empty()) {
                out.pop();
            }
        } else {
            out.extend(links.iter().map(String::as_str));
        }
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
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
    let prompt = format!("{}\n\n{facts}\n{material}", structure(request));
    let body = client
        .chat(model, WRITE_SYSTEM, &[Part::Text(prompt)])
        .await?;
    Ok(format!(
        "{}{}\n",
        front_matter(request, &date),
        leveled(unwrap_fence(&body))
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
            named_on_screen: false,
            screens: &[],
            language: "",
            example: None,
            terms: &[],
        };
        let facts = facts(&request, "2026-04-30");
        assert!(facts.contains("[[Meetings/rapat.mp3]]"), "{facts}");
        assert!(!facts.contains("as they are spelled"), "{facts}");
        let spelled = ["Vosen".to_owned(), "Epicor".to_owned()];
        let told = super::facts(
            &Request {
                terms: &spelled,
                ..request
            },
            "2026-04-30",
        );
        assert!(
            told.contains("as they are spelled: Vosen; Epicor."),
            "{told}"
        );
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
    fn the_minutes_have_one_title_and_their_parts_right_under_it() {
        // A second title under the first becomes a part.
        assert_eq!(
            leveled(
                "# Notulen\n\n# Informasi rapat\n\n| a | b |\n\n## 1. Peserta\n\n### 1.1 Gudang\n"
            ),
            "# Notulen\n\n## Informasi rapat\n\n| a | b |\n\n## 1. Peserta\n\n### 1.1 Gudang\n"
        );
        // Parts that begin two levels down come up, and what is under them with them.
        assert_eq!(
            leveled("# Notulen\n\n### Peserta\n\n#### Gudang\n\n### Keputusan\n"),
            "# Notulen\n\n## Peserta\n\n### Gudang\n\n## Keputusan\n"
        );
        // A line of a diagram or of code is not a heading, and a tag is not one either.
        let diagram =
            "# Notulen\n\n# Alur\n\n```mermaid\n# bukan judul\nflowchart TD\n```\n\n#gudang\n";
        assert_eq!(
            leveled(diagram),
            "# Notulen\n\n## Alur\n\n```mermaid\n# bukan judul\nflowchart TD\n```\n\n#gudang\n"
        );
        // Minutes that are in order are not written again.
        let fine = "# Notulen\n\n## 1. Peserta\n\n### 1.1 Gudang\n\n## 2. Keputusan\n";
        assert!(matches!(leveled(fine), Cow::Borrowed(text) if text == fine));
    }

    #[test]
    fn a_fenced_answer_is_unwrapped() {
        assert_eq!(unwrap_fence("```markdown\n# Notulen\n```"), "# Notulen");
        assert_eq!(
            unwrap_fence("# Notulen\n\n```mermaid\nflowchart TD\n```"),
            "# Notulen\n\n```mermaid\nflowchart TD\n```"
        );
    }

    #[test]
    fn the_writer_is_told_the_screens_and_their_markers_become_pictures() {
        let screens = [
            Screen {
                from_ms: 698_000,
                to_ms: 809_000,
                at_ms: 700_000,
                what: "folder list in Google Drive".into(),
            },
            Screen {
                from_ms: 900_000,
                to_ms: 960_000,
                at_ms: 930_000,
                what: "spreadsheet of test cases".into(),
            },
        ];
        let request = Request {
            transcript: "[00:00:00] Panji: Pagi.",
            recording: "Meetings/rapat.mp4",
            recorded_ms: 0,
            length_secs: Some(3600),
            speakers: &[],
            named_on_screen: false,
            screens: &screens,
            language: "",
            example: None,
            terms: &[],
        };
        let facts = facts(&request, "2026-04-30");
        assert!(
            facts.contains("{{V1}} [0:11:38 to 0:13:29]: folder list in Google Drive"),
            "{facts}"
        );
        let rules = structure(&request);
        assert!(rules.contains("at most 10 in all"), "{rules}");
        // Audio has no screens, and its writer is not told about any.
        let audio = Request {
            screens: &[],
            ..request
        };
        assert!(!structure(&audio).contains("Screens:"));

        let note = "### 4.1 Dokumen\n\nFolder proyek dibahas.\n\n{{V1}}\n*Daftar folder proyek.*\n\n\
                    {{V2}}\n\n*Tabel uji.*\n\nLanjut.\n\n{{V1}}\n\n{{V9}}\n*Tidak ada.*\n\nSelesai.\n";
        assert_eq!(screens_asked(note, screens.len()), [0, 1]);
        // The second screen's frame could not be taken.
        let pictures = BTreeMap::from([(0, "attachments/rapat/screen-00-11-40.jpg".to_owned())]);
        assert_eq!(
            with_pictures(note, &pictures),
            "### 4.1 Dokumen\n\nFolder proyek dibahas.\n\n\
             ![[attachments/rapat/screen-00-11-40.jpg]]\n*Daftar folder proyek.*\n\n\
             Lanjut.\n\nSelesai.\n"
        );
    }

    #[test]
    fn minutes_follow_the_example_of_the_company_and_add_what_it_lacks() {
        let own = Request {
            transcript: "[00:00:00] Speaker 1: Pagi.",
            recording: "Meetings/rapat.mp3",
            recorded_ms: 0,
            length_secs: None,
            speakers: &[],
            named_on_screen: false,
            screens: &[],
            language: "",
            example: None,
            terms: &[],
        };
        let rules = structure(&own);
        assert!(rules.contains("exactly these parts"), "{rules}");
        assert!(!rules.contains("<example>"), "{rules}");

        let followed = Request {
            example: Some("# I. GENERAL INFORMATION\n\n| Client | PT Vosen |"),
            ..own
        };
        let rules = structure(&followed);
        assert!(
            rules.contains("<example>\n# I. GENERAL INFORMATION"),
            "{rules}"
        );
        assert!(!rules.contains("exactly these parts"), "{rules}");
        // The parts Otake has are still on offer for what the example lacks.
        assert!(rules.contains("## 5. Decisions"), "{rules}");
        assert!(rules.contains("## 9. Requirements"), "{rules}");
        assert!(rules.contains("## 10. Process diagrams"), "{rules}");
    }

    #[test]
    fn the_topics_to_look_up_become_links_or_go_with_their_heading() {
        let note = "## 5. Keputusan\n\nAda.\n\n## 11. Dokumen terkait\n\n{{FIND: approval purchase order}}\n- `{{FIND: retur barang gagal QC}}`\n{{FIND: }}\n";
        assert_eq!(
            topics_asked(note),
            ["approval purchase order", "retur barang gagal QC"]
        );
        let found = [
            "FS/VOSC004- Print out PO.docx".to_owned(),
            "BPR/PR PO.pdf".to_owned(),
        ];
        assert_eq!(
            with_related(note, &found),
            "## 5. Keputusan\n\nAda.\n\n## 11. Dokumen terkait\n\n- [[FS/VOSC004- Print out PO.docx|VOSC004- Print out PO.docx]]\n- [[BPR/PR PO.pdf|PR PO.pdf]]\n"
        );
        // Nothing found: the part is not there at all.
        assert_eq!(
            with_related(
                "## 5. Keputusan\n\nAda.\n\n## 11. Dokumen terkait\n\n{{FIND: approval PO}}\n",
                &[]
            ),
            "## 5. Keputusan\n\nAda.\n"
        );
        // Minutes that ask for nothing stay as they are.
        assert_eq!(
            with_related("# Rapat\n\nIsi.\n", &found),
            "# Rapat\n\nIsi.\n"
        );
    }
}
