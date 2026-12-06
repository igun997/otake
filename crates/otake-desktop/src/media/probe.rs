//! What ffprobe says about a file: its length, its picture and whether it
//! has sound. Runs on a background thread; the answer is plain data.

use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

use super::source::Source;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoStream {
    /// The size the picture is shown at: rotated when the file says so.
    pub width: u32,
    pub height: u32,
    /// Frames a second, as the file declares them. Zero when it does not.
    pub fps: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Probe {
    /// Seconds, when the file says.
    pub duration: Option<f64>,
    /// The first picture that is not a cover image.
    pub video: Option<VideoStream>,
    pub audio: bool,
}

/// Ask ffprobe about the file behind `source`.
pub fn probe(ffprobe: &Path, source: &Source) -> Result<Probe, String> {
    let output = Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-nostdin",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .args(["-headers", &source.headers()])
        .arg("-i")
        .arg(source.url())
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("ffprobe could not run: {e}"))?;
    if !output.status.success() {
        return Err("ffprobe could not read this file".into());
    }
    let json: Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("ffprobe answered something unexpected: {e}"))?;
    Ok(parse(&json))
}

/// The probe of ffprobe's JSON answer.
pub fn parse(json: &Value) -> Probe {
    let streams = json["streams"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let video = streams
        .iter()
        .find(|s| s["codec_type"] == "video" && !is_cover(s))
        .map(|s| {
            let (mut width, mut height) = (dim(&s["width"]), dim(&s["height"]));
            if quarter_turn(rotation(s)) {
                std::mem::swap(&mut width, &mut height);
            }
            VideoStream {
                width,
                height,
                fps: frame_rate(s["avg_frame_rate"].as_str())
                    .or_else(|| frame_rate(s["r_frame_rate"].as_str()))
                    .unwrap_or(0.0),
            }
        });
    Probe {
        duration: json["format"]["duration"]
            .as_str()
            .and_then(|text| text.parse::<f64>().ok())
            .filter(|seconds| seconds.is_finite() && *seconds >= 0.0),
        video,
        audio: streams.iter().any(|s| s["codec_type"] == "audio"),
    }
}

/// A picture that is only the cover of an audio file.
fn is_cover(stream: &Value) -> bool {
    stream["disposition"]["attached_pic"].as_i64() == Some(1)
}

fn dim(value: &Value) -> u32 {
    value.as_u64().unwrap_or(0).min(u64::from(u32::MAX)) as u32
}

/// The clockwise rotation the file asks for, in degrees.
fn rotation(stream: &Value) -> i64 {
    let from_side_data = stream["side_data_list"]
        .as_array()
        .and_then(|list| list.iter().find_map(|item| item["rotation"].as_i64()));
    let from_tags = stream["tags"]["rotate"]
        .as_str()
        .and_then(|text| text.parse::<i64>().ok());
    from_side_data.or(from_tags).unwrap_or(0)
}

fn quarter_turn(degrees: i64) -> bool {
    degrees.rem_euclid(180) == 90
}

/// `30000/1001` or `25`: frames a second, or `None` when it is not known.
fn frame_rate(text: Option<&str>) -> Option<f64> {
    let text = text?;
    let rate = match text.split_once('/') {
        Some((num, den)) => {
            let (num, den): (f64, f64) = (num.parse().ok()?, den.parse().ok()?);
            if den == 0.0 {
                return None;
            }
            num / den
        }
        None => text.parse().ok()?,
    };
    (rate.is_finite() && rate > 0.0).then_some(rate)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_video_file_has_its_picture_and_its_sound() {
        let probe = parse(&json!({
            "format": {"duration": "61.5"},
            "streams": [
                {"codec_type": "video", "width": 1920, "height": 1080, "avg_frame_rate": "30000/1001"},
                {"codec_type": "audio"},
            ],
        }));
        assert_eq!(probe.duration, Some(61.5));
        assert!(probe.audio);
        let video = probe.video.unwrap();
        assert_eq!((video.width, video.height), (1920, 1080));
        assert!((video.fps - 29.97).abs() < 0.01);
    }

    #[test]
    fn a_cover_image_is_not_a_picture() {
        let probe = parse(&json!({
            "format": {"duration": "200"},
            "streams": [
                {"codec_type": "audio"},
                {"codec_type": "video", "width": 500, "height": 500,
                 "disposition": {"attached_pic": 1}},
            ],
        }));
        assert!(probe.video.is_none());
        assert!(probe.audio);
    }

    #[test]
    fn a_rotated_picture_swaps_its_sides() {
        let probe = parse(&json!({
            "streams": [{
                "codec_type": "video", "width": 1920, "height": 1080, "r_frame_rate": "25/1",
                "side_data_list": [{"rotation": -90}],
            }],
        }));
        let video = probe.video.unwrap();
        assert_eq!((video.width, video.height), (1080, 1920));
        assert_eq!(video.fps, 25.0);
    }

    #[test]
    fn a_file_without_a_length_or_a_rate_still_probes() {
        let probe = parse(&json!({
            "format": {"duration": "N/A"},
            "streams": [{"codec_type": "video", "width": 2, "height": 2, "avg_frame_rate": "0/0"}],
        }));
        assert_eq!(probe.duration, None);
        assert_eq!(probe.video.unwrap().fps, 0.0);
    }
}
