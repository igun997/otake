//! What the recording of a video call shows: who is speaking, and what is
//! being shared.
//!
//! A meeting app writes the name of whoever speaks on their tile, and the
//! recording keeps it. Reading the name is surer than telling voices apart:
//! voices in one room, or over a poor line, run together, and a voice never
//! says whose it is.
//!
//! One pass of ffmpeg over the key frames keeps every frame that differs from
//! the frame kept before it (another speaker's tile, another slide) and lays
//! them out nine to a sheet. A vision model reads each sheet: the name on
//! the speaker's tile, and what is shared. Nine frames a sheet keep a name
//! legible and cost one request instead of nine.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::diarize::Turn;
use crate::llm::{LlmClient, Part};
use crate::whisper::Segment;
use crate::{Error, Result};

/// Frames on one sheet: three rows of three.
const PER_SHEET: usize = 9;
/// Frames are at least this far apart, and further in a recording of more
/// than an hour and a half, so that it is never read in more than about
/// `MAX_FRAMES` frames. Meeting apps write a key frame every four seconds:
/// a wider spacing than that would skip every other one, and with it the
/// speakers of short turns.
const MIN_SPACING_SECS: f64 = 2.0;
const MAX_FRAMES: f64 = 2700.0;
const PARALLEL_SHEETS: usize = 4;
/// A tile changes about this long after its speaker started: the app waits to
/// be sure, and a change shows at the next key frame only.
const TILE_LAG_MS: u64 = 1500;
/// The video names its speakers when a name is on screen for at least this
/// share of it.
const NAMED_PERCENT: u64 = 60;
/// A voice says who speaks once it was heard for this long, this much of
/// it under one name.
const VOICE_MIN_MS: u64 = 5_000;
const VOICE_NAMED_PERCENT: u64 = 75;
/// The name a voice points to must be on screen at some moment from this
/// long before a sentence to this long after it: a tile comes up to five
/// seconds late, and somebody who never gets the tile was not heard long.
const TILE_BEFORE_MS: u64 = 2_500;
const TILE_AFTER_MS: u64 = 3_500;
const TILE_SEEN_MS: u64 = 300;
const NAME_MAX_CHARS: usize = 60;
/// Spellings of a name this close are one name misread.
const SAME_NAME_EDITS: usize = 2;
/// A screen shown for less than this was scrolled past.
const SCREEN_MIN_MS: u64 = 8_000;
/// The most screens the writer of the minutes is told about.
const MAX_SCREENS: usize = 60;

const SYSTEM: &str = "You read frames of recorded video calls. You report only what is visible \
and answer with JSON only.";

/// One frame of the recording as the model read it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shot {
    pub at_ms: u64,
    /// The name on the tile of whoever speaks, `""` when none is shown.
    pub speaker: String,
    /// What is shared on screen, in a few words; `""` when nothing is.
    pub screen: String,
}

/// Who speaks when, by the names on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Named {
    /// `speaker` is an index into `names`.
    pub turns: Vec<Turn>,
    /// In the order the names first appear.
    pub names: Vec<String>,
}

/// Something shared on screen for a while.
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub from_ms: u64,
    pub to_ms: u64,
    /// A key frame that shows it.
    pub at_ms: u64,
    pub what: String,
}

fn sheet_prompt(frames: usize) -> String {
    let cells = if frames == PER_SHEET {
        "All nine cells hold a frame.".to_owned()
    } else {
        format!("Only the first {frames} cells hold a frame; the rest are black.")
    };
    format!(
        "The image is a grid of frames from the recording of a video call: three columns and three rows, \
read left to right, top to bottom. {cells} For each frame, say who is speaking and what is shared:\n\
- \"speaker\": the name written on the tile of the participant shown as speaking (the only tile, or the \
highlighted one). Copy it as written. \"\" when no name is visible.\n\
- \"screen\": when the frame shows a shared screen or document, what it is in a few words (for example \
\"spreadsheet of test cases\", \"slide: project timeline\", \"folder list in Google Drive\"). \"\" when \
nothing is shared.\n\
Answer with a JSON array of exactly {frames} objects in frame order and nothing else."
    )
}

#[derive(Deserialize)]
struct Read {
    #[serde(default)]
    speaker: Option<String>,
    #[serde(default)]
    screen: Option<String>,
}

/// One line of text without the characters a speaker placeholder is made of.
fn tidy(text: Option<String>, max_chars: usize) -> String {
    let text = text.unwrap_or_default();
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c == '{' || c == '}')
        .filter(|word| !word.is_empty())
        .collect();
    let joined = words.join(" ");
    if !joined.chars().any(char::is_alphanumeric) {
        return String::new();
    }
    joined.chars().take(max_chars).collect()
}

/// The model's answer for one sheet: `(speaker, screen)` per frame. `None`
/// when it is not the list that was asked for.
fn parse_sheet(answer: &str, frames: usize) -> Option<Vec<(String, String)>> {
    let json = answer.get(answer.find('[')?..=answer.rfind(']')?)?;
    let read: Vec<Read> = serde_json::from_str(json).ok()?;
    // A frame too few and every frame after it would be read as another.
    if read.len() < frames {
        return None;
    }
    Some(
        read.into_iter()
            .take(frames)
            .map(|frame| (tidy(frame.speaker, NAME_MAX_CHARS), tidy(frame.screen, 120)))
            .collect(),
    )
}

/// The times, in milliseconds, of the frames `metadata=mode=print` listed.
fn parse_times(listing: &str) -> Vec<u64> {
    listing
        .lines()
        .filter_map(|line| {
            let seconds: f64 = line
                .split_once("pts_time:")?
                .1
                .split_whitespace()
                .next()?
                .parse()
                .ok()?;
            (seconds >= 0.0).then_some((seconds * 1000.0) as u64)
        })
        .collect()
}

/// Lay the frames worth reading out on sheets in `dir` (`sheet-0001.jpg`, …)
/// and return their times, in order.
async fn sheets(video: &Path, length_secs: f64, dir: &Path) -> Result<Vec<u64>> {
    let spacing = (length_secs / MAX_FRAMES).max(MIN_SPACING_SECS);
    // Key frames only: a pass over hours of video takes seconds. A frame is
    // kept when more than a two-hundredth of it changed since the frame kept
    // before: a tile does that, a mouse pointer does not. The key frames kept
    // are renumbered so that the sheets come out one after the other whatever
    // the distance between them.
    let filter = format!(
        "select=isnan(prev_selected_t)+gte(t-prev_selected_t\\,{spacing:.2}),\
scale=640:360:force_original_aspect_ratio=decrease,pad=640:360:-1:-1,\
mpdecimate=hi=16320:lo=512:frac=0.005,\
metadata=mode=add:key=shot:value=1,metadata=mode=print:file=times.txt,\
setpts=N/FRAME_RATE/TB,tile=3x3"
    );
    let video = std::path::absolute(video)?;
    crate::media::run(
        Command::new("ffmpeg")
            .current_dir(dir)
            .args(["-v", "error", "-y", "-skip_frame", "nokey", "-i"])
            .arg(&video)
            .args(["-an", "-vf", &filter, "-q:v", "4", "sheet-%04d.jpg"]),
    )
    .await?;
    let listing = tokio::fs::read_to_string(dir.join("times.txt"))
        .await
        .unwrap_or_default();
    Ok(parse_times(&listing))
}

/// Read who speaks and what is shared through the whole of `video`.
/// `progress` receives 0 to 100. Fails when the model cannot read pictures.
pub async fn watch(
    video: &Path,
    length_secs: f64,
    chat: &LlmClient,
    model: &str,
    progress: &(dyn Fn(u8) + Send + Sync),
) -> Result<Vec<Shot>> {
    let scratch = tempfile::Builder::new().prefix("otake-call-").tempdir()?;
    let times = sheets(video, length_secs, scratch.path()).await?;
    if times.is_empty() {
        return Err(Error::invalid("no frame could be read from the video"));
    }
    let count = times.len().div_ceil(PER_SHEET);
    let limit = Arc::new(Semaphore::new(PARALLEL_SHEETS));
    let mut jobs = JoinSet::new();
    for sheet in 0..count {
        let frames = PER_SHEET.min(times.len() - sheet * PER_SHEET);
        let file = scratch.path().join(format!("sheet-{:04}.jpg", sheet + 1));
        let (chat, model, limit) = (chat.clone(), model.to_owned(), limit.clone());
        jobs.spawn(async move {
            let _permit = limit.acquire_owned().await;
            let read = async {
                let data = tokio::fs::read(&file).await?;
                let parts = [
                    Part::Text(sheet_prompt(frames)),
                    Part::Image {
                        mime: "image/jpeg".into(),
                        data,
                    },
                ];
                let answer = chat.chat(&model, SYSTEM, &parts).await?;
                parse_sheet(&answer, frames).ok_or_else(|| {
                    Error::internal("the model did not list the frames of a sheet as asked")
                })
            };
            (sheet, read.await)
        });
    }
    let mut read: Vec<Option<Vec<(String, String)>>> = vec![None; count];
    let mut failed = 0;
    let mut last_error = None;
    let mut done = 0;
    while let Some(joined) = jobs.join_next().await {
        let (sheet, outcome) = joined.map_err(|e| Error::internal(e.to_string()))?;
        match outcome {
            Ok(frames) => read[sheet] = Some(frames),
            Err(e) => {
                failed += 1;
                last_error = Some(e);
            }
        }
        done += 1;
        progress((done * 100 / count) as u8);
    }
    // A model that cannot see fails every sheet; a hiccup fails one, and its
    // frames are then frames nothing is known of.
    if let Some(e) = last_error {
        if failed * 3 > count {
            return Err(e);
        }
        tracing::warn!("{failed} of {count} sheets of the video were not read: {e}");
    }
    let mut shots: Vec<Shot> = times
        .iter()
        .enumerate()
        .map(|(index, at_ms)| {
            let (speaker, screen) = read[index / PER_SHEET]
                .as_ref()
                .map(|frames| frames[index % PER_SHEET].clone())
                .unwrap_or_default();
            Shot {
                at_ms: *at_ms,
                speaker,
                screen,
            }
        })
        .collect();
    unify_names(&mut shots);
    Ok(shots)
}

/// How many single-character edits turn `a` into `b`.
fn edits(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let substituted = diagonal + usize::from(x != y);
            diagonal = row[j + 1];
            row[j + 1] = substituted.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}

/// One spelling per name: a name read with a letter wrong now and then
/// takes the spelling it was read with most often.
fn unify_names(shots: &mut [Shot]) {
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for shot in shots.iter().filter(|shot| !shot.speaker.is_empty()) {
        *seen.entry(&shot.speaker).or_default() += 1;
    }
    let mut spellings: Vec<(&str, usize)> = seen.into_iter().collect();
    spellings.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let mut kept: Vec<(String, String)> = Vec::new();
    let mut renamed: BTreeMap<String, String> = BTreeMap::new();
    for (spelling, _) in spellings {
        let lower = spelling.to_lowercase();
        let same = kept.iter().find(|(known, _)| {
            *known == lower
                || (lower.chars().count() > 2 * SAME_NAME_EDITS + 1
                    && edits(known, &lower) <= SAME_NAME_EDITS)
        });
        match same {
            Some((_, name)) => {
                renamed.insert(spelling.to_owned(), name.clone());
            }
            None => kept.push((lower, spelling.to_owned())),
        }
    }
    for shot in shots.iter_mut() {
        if let Some(name) = renamed.get(&shot.speaker) {
            shot.speaker = name.clone();
        }
    }
}

/// Who speaks when by the names on screen, or `None` when the video does
/// not name its speakers for most of its length.
pub fn speakers(shots: &[Shot], length_ms: u64) -> Option<Named> {
    let mut names: Vec<String> = Vec::new();
    let mut turns: Vec<Turn> = Vec::new();
    let mut named_ms = 0;
    for (index, shot) in shots.iter().enumerate() {
        let until = shots
            .get(index + 1)
            .map_or(length_ms.max(shot.at_ms), |next| next.at_ms);
        if shot.speaker.is_empty() {
            continue;
        }
        named_ms += until.saturating_sub(shot.at_ms);
        let known = names.iter().position(|name| *name == shot.speaker);
        let speaker = known.unwrap_or_else(|| {
            names.push(shot.speaker.clone());
            names.len() - 1
        }) as u32;
        let start_ms = if index == 0 {
            0
        } else {
            shot.at_ms.saturating_sub(TILE_LAG_MS)
        };
        // The last tile stays to the end of the recording.
        let end_ms = if index + 1 == shots.len() {
            until
        } else {
            until.saturating_sub(TILE_LAG_MS)
        }
        .max(start_ms + 1);
        match turns.last_mut() {
            Some(last) if last.speaker == speaker && last.end_ms >= start_ms => {
                last.end_ms = end_ms;
            }
            _ => turns.push(Turn {
                start_ms,
                end_ms,
                speaker,
            }),
        }
    }
    (named_ms * 100 >= length_ms.max(1) * NAMED_PERCENT).then_some(Named { turns, names })
}

/// How long each speaker of `turns` (sorted by start) is on between `from`
/// and `to`.
fn shares(turns: &[Turn], from: u64, to: u64) -> BTreeMap<u32, u64> {
    let mut shares = BTreeMap::new();
    let upto = turns.partition_point(|turn| turn.start_ms < to);
    for turn in &turns[..upto] {
        let shared = turn.end_ms.min(to).saturating_sub(turn.start_ms.max(from));
        if shared > 0 {
            *shares.entry(turn.speaker).or_default() += shared;
        }
    }
    shares
}

fn most(shares: &BTreeMap<u32, u64>) -> Option<(u32, u64)> {
    shares
        .iter()
        .max_by_key(|(_, shared)| **shared)
        .map(|(speaker, shared)| (*speaker, *shared))
}

/// Who says each sentence of a transcript, from the names on screen and the
/// voices heard together: one turn per segment, `speaker` an index into
/// the names of `named`.
///
/// A tile shows who has been speaking, up to five seconds late, so by the
/// tiles alone the first sentence of a turn goes to whoever spoke before
/// it, and a short answer to whoever asked. A voice has no such delay but
/// no name. So every voice (see [`crate::diarize::fine_turns_of`]) is given
/// the name that is on screen while it is heard, and a sentence in a voice
/// that has a name goes to that name when its tile shows up around the
/// sentence. Any other sentence goes by the tiles.
pub fn by_sentence(named: &Named, segments: &[Segment], voices: &[Turn]) -> Vec<Turn> {
    let mut heard_as: BTreeMap<u32, BTreeMap<u32, u64>> = BTreeMap::new();
    for voice in voices {
        let under = heard_as.entry(voice.speaker).or_default();
        for (name, shared) in shares(&named.turns, voice.start_ms, voice.end_ms) {
            *under.entry(name).or_default() += shared;
        }
    }
    let name_of_voice = |voice: u32| {
        let under = heard_as.get(&voice)?;
        let total: u64 = under.values().sum();
        let (name, shared) = most(under)?;
        (total >= VOICE_MIN_MS && shared * 100 >= total * VOICE_NAMED_PERCENT).then_some(name)
    };
    segments
        .iter()
        .filter(|segment| !segment.text.trim().is_empty())
        .filter_map(|segment| {
            let (start_ms, end_ms) = (segment.start_ms, segment.end_ms.max(segment.start_ms + 1));
            let by_voice = most(&shares(voices, start_ms, end_ms))
                .and_then(|(voice, _)| name_of_voice(voice))
                .filter(|name| {
                    let around = shares(
                        &named.turns,
                        start_ms.saturating_sub(TILE_BEFORE_MS),
                        end_ms + TILE_AFTER_MS,
                    );
                    around.get(name).copied().unwrap_or(0) >= TILE_SEEN_MS
                });
            let speaker = match by_voice {
                Some(name) => name,
                None => most(&shares(&named.turns, start_ms, end_ms))?.0,
            };
            Some(Turn {
                start_ms,
                end_ms,
                speaker,
            })
        })
        .collect()
}

/// What was shared on screen, in order: frames in a row that show the same
/// thing are one screen. At most [`MAX_SCREENS`], the ones shown longest.
pub fn screens(shots: &[Shot], length_ms: u64) -> Vec<Screen> {
    let mut screens: Vec<Screen> = Vec::new();
    // First and last shot of the run being read.
    let mut run: Option<(usize, usize)> = None;
    let close = |run: (usize, usize), screens: &mut Vec<Screen>| {
        let (first, last) = run;
        let to_ms = shots
            .get(last + 1)
            .map_or(length_ms.max(shots[last].at_ms), |next| next.at_ms);
        if to_ms.saturating_sub(shots[first].at_ms) >= SCREEN_MIN_MS {
            screens.push(Screen {
                from_ms: shots[first].at_ms,
                to_ms,
                // The middle of the run: what is shared has settled, and it
                // has not been scrolled away yet.
                at_ms: shots[(first + last) / 2].at_ms,
                what: shots[first].screen.clone(),
            });
        }
    };
    for (index, shot) in shots.iter().enumerate() {
        let continues = run.is_some_and(|(first, _)| {
            !shot.screen.is_empty() && shots[first].screen.eq_ignore_ascii_case(&shot.screen)
        });
        if continues {
            run = run.map(|(first, _)| (first, index));
            continue;
        }
        if let Some(open) = run.take() {
            close(open, &mut screens);
        }
        if !shot.screen.is_empty() {
            run = Some((index, index));
        }
    }
    if let Some(open) = run {
        close(open, &mut screens);
    }
    if screens.len() > MAX_SCREENS {
        let mut lengths: Vec<u64> = screens.iter().map(|s| s.to_ms - s.from_ms).collect();
        lengths.sort_unstable_by(|a, b| b.cmp(a));
        let shortest_kept = lengths[MAX_SCREENS - 1];
        let mut room = MAX_SCREENS;
        screens.retain(|screen| {
            let keep = room > 0 && screen.to_ms - screen.from_ms >= shortest_kept;
            room -= usize::from(keep);
            keep
        });
    }
    screens
}

/// The shots kept from an earlier look at the same video.
pub async fn kept(file: &Path) -> Option<Vec<Shot>> {
    let bytes = tokio::fs::read(file).await.ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Keep `shots` so that the video is not read twice.
pub async fn keep(file: &Path, shots: &[Shot]) -> Result<()> {
    if let Some(dir) = file.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let bytes = serde_json::to_vec(shots).map_err(|e| Error::internal(e.to_string()))?;
    Ok(tokio::fs::write(file, bytes).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(at_s: u64, speaker: &str, screen: &str) -> Shot {
        Shot {
            at_ms: at_s * 1000,
            speaker: speaker.into(),
            screen: screen.into(),
        }
    }

    #[test]
    fn a_sheet_is_read_from_the_json_in_the_answer() {
        let answer = "```json\n[{\"speaker\":\" Deni  Akbar \",\"screen\":\"\"},\n\
                      {\"speaker\":null,\"screen\":\"slide: {timeline}\"},{\"speaker\":\"-\"}]\n```";
        assert_eq!(
            parse_sheet(answer, 3).unwrap(),
            vec![
                ("Deni Akbar".to_owned(), String::new()),
                (String::new(), "slide: timeline".to_owned()),
                (String::new(), String::new()),
            ]
        );
        // The black cells of a last sheet may be listed too; a missing frame
        // would shift every frame after it.
        assert_eq!(parse_sheet(answer, 2).unwrap().len(), 2);
        assert!(parse_sheet(answer, 4).is_none());
        assert!(parse_sheet("I cannot see images.", 1).is_none());
    }

    #[test]
    fn frame_times_are_read_from_the_listing() {
        let listing = "frame:0    pts:0       pts_time:0\nshot=1\n\
                       frame:1    pts:49152   pts_time:4\nshot=1\n\
                       frame:2    pts:332288  pts_time:27.041667\nshot=1\n";
        assert_eq!(parse_times(listing), vec![0, 4000, 27041]);
    }

    #[test]
    fn a_misread_name_takes_its_usual_spelling() {
        let mut shots = vec![
            shot(0, "Muhammad fatkhul munir", ""),
            shot(4, "Muhammad fathul munir", ""),
            shot(8, "Muhammad fatkhul munir", ""),
            shot(12, "muhammad Fatkhul Munir", ""),
            shot(16, "Ana", ""),
            shot(20, "Ani", ""),
        ];
        unify_names(&mut shots);
        let names: Vec<&str> = shots.iter().map(|shot| shot.speaker.as_str()).collect();
        assert_eq!(
            names,
            [
                "Muhammad fatkhul munir",
                "Muhammad fatkhul munir",
                "Muhammad fatkhul munir",
                "Muhammad fatkhul munir",
                // Short names a letter apart are two people.
                "Ana",
                "Ani",
            ]
        );
    }

    #[test]
    fn names_on_screen_become_turns_a_little_ahead_of_the_tile() {
        let shots = [
            shot(0, "Panji", ""),
            shot(4, "Room", ""),
            shot(8, "Panji", ""),
            shot(12, "Panji", "slide"),
            shot(27, "Indra", "slide"),
        ];
        let named = speakers(&shots, 60_000).unwrap();
        assert_eq!(named.names, ["Panji", "Room", "Indra"]);
        let turns: Vec<(u64, u64, u32)> = named
            .turns
            .iter()
            .map(|turn| (turn.start_ms, turn.end_ms, turn.speaker))
            .collect();
        assert_eq!(
            turns,
            [
                (0, 2500, 0),
                (2500, 6500, 1),
                (6500, 25_500, 0),
                (25_500, 60_000, 2),
            ]
        );
    }

    #[test]
    fn a_video_that_seldom_shows_a_name_does_not_name_its_speakers() {
        let shots = [shot(0, "", ""), shot(30, "Panji", ""), shot(40, "", "")];
        assert!(speakers(&shots, 100_000).is_none());
        assert!(speakers(&[], 100_000).is_none());
    }

    #[test]
    fn a_voice_with_a_name_takes_its_sentences_from_whoever_holds_the_tile() {
        let turn = |start_s: u64, end_s: u64, speaker: u32| Turn {
            start_ms: start_s * 1000,
            end_ms: end_s * 1000,
            speaker,
        };
        let said = |start_s: u64, end_s: u64, text: &str| Segment {
            start_ms: start_s * 1000,
            end_ms: end_s * 1000,
            text: text.into(),
            confidence: None,
        };
        // Indra asks at 0:12, and his tile comes six seconds late.
        let named = Named {
            turns: vec![turn(0, 18, 0), turn(18, 60, 1)],
            names: vec!["Panji".into(), "Indra".into()],
        };
        let voices = [
            turn(0, 12, 7),
            turn(12, 16, 8),
            turn(16, 18, 7),
            turn(18, 40, 8),
            turn(40, 43, 7),
            turn(43, 50, 8),
            turn(50, 52, 9),
            turn(55, 60, 8),
        ];
        let segments = [
            said(0, 12, "Kita mulai dari jadwal."),
            said(12, 16, "Boleh saya tanya dulu?"),
            said(16, 18, "Silakan."),
            // Panji is heard, but his tile does not come back: it stays Indra's.
            said(40, 43, "Iya, betul."),
            // A voice heard for two seconds names nobody.
            said(50, 52, "Oke."),
            said(53, 54, "   "),
        ];
        let speakers: Vec<u32> = by_sentence(&named, &segments, &voices)
            .iter()
            .map(|turn| turn.speaker)
            .collect();
        assert_eq!(speakers, [0, 1, 0, 1, 1]);
        // Without voices every sentence goes by the tiles.
        let by_tiles: Vec<u32> = by_sentence(&named, &segments, &[])
            .iter()
            .map(|turn| turn.speaker)
            .collect();
        assert_eq!(by_tiles, [0, 0, 0, 1, 1]);
    }

    #[test]
    fn frames_in_a_row_showing_the_same_thing_are_one_screen() {
        let shots = [
            shot(0, "Panji", ""),
            shot(10, "Panji", "Folder list"),
            shot(20, "Indra", "folder list"),
            shot(40, "Indra", "Spreadsheet"),
            // Scrolled past in four seconds.
            shot(70, "Indra", "Login page"),
            shot(74, "Indra", "Spreadsheet"),
            shot(90, "Indra", ""),
        ];
        let all = screens(&shots, 100_000);
        let found: Vec<(u64, u64, u64, &str)> = all
            .iter()
            .map(|s| {
                (
                    s.from_ms / 1000,
                    s.to_ms / 1000,
                    s.at_ms / 1000,
                    s.what.as_str(),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                (10, 40, 10, "Folder list"),
                (40, 70, 40, "Spreadsheet"),
                (74, 90, 74, "Spreadsheet"),
            ]
        );
    }
}
