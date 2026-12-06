//! Client for an OpenAI-compatible API: multimodal chat completions and
//! audio transcriptions. Works with any server that speaks that protocol.

use std::time::Duration;

use base64::Engine;
use serde_json::{json, Value};

use crate::{Error, Result};

/// One piece of a user message.
#[derive(Debug, Clone)]
pub enum Part {
    Text(String),
    /// Sent as an `image_url` data URL.
    Image {
        mime: String,
        data: Vec<u8>,
    },
    /// Sent as `input_audio`; `format` is `mp3` or `wav`.
    Audio {
        format: String,
        data: Vec<u8>,
    },
    /// Sent as a `video_url` data URL (not every server accepts it).
    Video {
        mime: String,
        data: Vec<u8>,
    },
}

#[derive(Debug, Clone)]
pub struct LlmClient {
    http: reqwest::Client,
    base_url: String,
    api_key: String,
}

/// How often a chat completion is sent before a transient failure counts.
const CHAT_ATTEMPTS: u32 = 3;

/// A failed request, and whether sending it again may succeed.
struct Failure {
    transient: bool,
    error: Error,
}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Error {
        failure.error
    }
}

fn b64(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

impl Part {
    fn to_json(&self) -> Value {
        match self {
            Part::Text(text) => json!({"type": "text", "text": text}),
            Part::Image { mime, data } => json!({
                "type": "image_url",
                "image_url": {"url": format!("data:{mime};base64,{}", b64(data))},
            }),
            Part::Audio { format, data } => json!({
                "type": "input_audio",
                "input_audio": {"data": b64(data), "format": format},
            }),
            Part::Video { mime, data } => json!({
                "type": "video_url",
                "video_url": {"url": format!("data:{mime};base64,{}", b64(data))},
            }),
        }
    }
}

impl LlmClient {
    pub fn new(base_url: &str, api_key: &str) -> Result<LlmClient> {
        let base_url = base_url.trim().trim_end_matches('/');
        if !base_url.starts_with("http://") && !base_url.starts_with("https://") {
            return Err(Error::invalid(
                "the model base URL must start with http:// or https://",
            ));
        }
        // No total limit: an answer is read as it is generated, and a long
        // one may take minutes. The limit is on silence.
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(300))
            .build()
            .map_err(|e| Error::internal(e.to_string()))?;
        Ok(LlmClient {
            http,
            base_url: base_url.to_string(),
            api_key: api_key.trim().to_string(),
        })
    }

    fn request(&self, path: &str) -> reqwest::RequestBuilder {
        let request = self.http.post(format!("{}{path}", self.base_url));
        if self.api_key.is_empty() {
            request
        } else {
            request.bearer_auth(&self.api_key)
        }
    }

    /// Send, and hand back the response once its status says success.
    async fn open(request: reqwest::RequestBuilder) -> Result<reqwest::Response, Failure> {
        // A request that never connected can be sent again; one that timed
        // out already cost its full wait.
        let response = request.send().await.map_err(|e| Failure {
            transient: e.is_connect(),
            error: Error::unavailable(format!("model request failed: {e}")),
        })?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let text = response.text().await.unwrap_or_default();
        Err(Failure {
            // Overload and gateway errors (Cloudflare's 52x included) pass.
            transient: matches!(
                status.as_u16(),
                429 | 500 | 502 | 503 | 504 | 520..=524 | 529
            ),
            error: Error::unavailable(format!("model answered {status}: {}", api_error(&text))),
        })
    }

    async fn body(response: reqwest::Response) -> Result<Value, Failure> {
        let text = response.text().await.map_err(|e| Failure {
            transient: false,
            error: Error::unavailable(format!("model answer could not be read: {e}")),
        })?;
        serde_json::from_str(&text).map_err(|_| Failure {
            transient: false,
            error: Error::unavailable(format!("model answer is not JSON: {}", excerpt(&text))),
        })
    }

    /// The text of a chat completion. It was asked for as a stream, because
    /// a gateway in front of the model gives up on a connection that stays
    /// silent while a long answer is written; a server that answers in one
    /// piece anyway is read as before.
    async fn chat_text(mut response: reqwest::Response) -> Result<String, Failure> {
        let streamed = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("text/event-stream"));
        if !streamed {
            let answer = Self::body(response).await?;
            return Ok(message_text(&answer["choices"][0]["message"]["content"]));
        }
        let mut text = String::new();
        let mut pending: Vec<u8> = Vec::new();
        loop {
            let chunk = response.chunk().await.map_err(|e| Failure {
                transient: true,
                error: Error::unavailable(format!("the model's answer broke off: {e}")),
            })?;
            let Some(chunk) = chunk else {
                return Ok(text);
            };
            pending.extend_from_slice(&chunk);
            while let Some(end) = pending.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = pending.drain(..=end).collect();
                match stream_line(&String::from_utf8_lossy(&line)) {
                    StreamLine::Text(piece) => text.push_str(&piece),
                    StreamLine::Done => return Ok(text),
                    StreamLine::Error(message) => {
                        return Err(Failure {
                            transient: true,
                            error: Error::unavailable(format!(
                                "model answered an error: {message}"
                            )),
                        })
                    }
                    StreamLine::Other => {}
                }
            }
        }
    }

    /// One chat completion; returns the assistant's text. Transient failures
    /// (gateway errors, an answer that breaks off or has no text) are tried
    /// again.
    pub async fn chat(&self, model: &str, system: &str, parts: &[Part]) -> Result<String> {
        if model.trim().is_empty() {
            return Err(Error::invalid("no model is configured"));
        }
        let content: Vec<Value> = parts.iter().map(Part::to_json).collect();
        let body = json!({
            "model": model,
            "stream": true,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": content},
            ],
        });
        let mut attempt = 1;
        loop {
            let answer = match Self::open(self.request("/chat/completions").json(&body)).await {
                Ok(response) => Self::chat_text(response).await,
                Err(failure) => Err(failure),
            };
            let failure = match answer {
                Ok(text) if !text.trim().is_empty() => return Ok(text.trim().to_string()),
                // Seen with routed models: a turn that ends in a tool call
                // or in nothing. The next attempt usually answers.
                Ok(_) => Failure {
                    transient: true,
                    error: Error::unavailable("the model returned no text"),
                },
                Err(failure) => failure,
            };
            if !failure.transient || attempt == CHAT_ATTEMPTS {
                return Err(failure.error);
            }
            tracing::warn!(
                "model request failed (attempt {attempt} of {CHAT_ATTEMPTS}): {}",
                failure.error
            );
            tokio::time::sleep(Duration::from_secs(2 * u64::from(attempt))).await;
            attempt += 1;
        }
    }

    /// `POST /audio/transcriptions`; returns the transcript.
    pub async fn transcribe(
        &self,
        model: &str,
        file_name: &str,
        mime: &str,
        data: Vec<u8>,
        language: &str,
    ) -> Result<String> {
        if model.trim().is_empty() {
            return Err(Error::invalid("no transcription model is configured"));
        }
        let file = reqwest::multipart::Part::bytes(data)
            .file_name(file_name.to_string())
            .mime_str(mime)
            .map_err(|e| Error::internal(e.to_string()))?;
        let mut form = reqwest::multipart::Form::new()
            .part("file", file)
            .text("model", model.to_string())
            .text("response_format", "json");
        // The endpoint takes ISO-639-1 codes only; anything longer is left to the model.
        if language.len() == 2 {
            form = form.text("language", language.to_ascii_lowercase());
        }
        let request = self.request("/audio/transcriptions").multipart(form);
        let answer = Self::body(Self::open(request).await?).await?;
        let text = answer["text"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string();
        if text.is_empty() {
            return Err(Error::unavailable("the transcription is empty"));
        }
        Ok(text)
    }
}

/// One line of a streamed chat completion.
#[derive(Debug, PartialEq)]
enum StreamLine {
    Text(String),
    Done,
    Error(String),
    /// A comment, an event name, a keep-alive, a chunk without text.
    Other,
}

fn stream_line(line: &str) -> StreamLine {
    let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else {
        return StreamLine::Other;
    };
    if data == "[DONE]" {
        return StreamLine::Done;
    }
    let Ok(chunk) = serde_json::from_str::<Value>(data) else {
        return StreamLine::Other;
    };
    if !chunk["error"].is_null() {
        return StreamLine::Error(api_error(data));
    }
    match message_text(&chunk["choices"][0]["delta"]["content"]) {
        text if text.is_empty() => StreamLine::Other,
        text => StreamLine::Text(text),
    }
}

/// `content` is a string, or a list of parts whose text is joined.
fn message_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

fn excerpt(text: &str) -> String {
    let text = text.trim();
    let mut end = text.len().min(300);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// The message of an OpenAI-style error body, else the start of the body.
fn api_error(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v["error"]["message"]
                .as_str()
                .or_else(|| v["error"].as_str())
                .or_else(|| v["message"].as_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| excerpt(body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_use_openai_shapes() {
        let image = Part::Image {
            mime: "image/png".into(),
            data: vec![1, 2, 3],
        }
        .to_json();
        assert_eq!(image["image_url"]["url"], "data:image/png;base64,AQID");
        let audio = Part::Audio {
            format: "mp3".into(),
            data: vec![1, 2, 3],
        }
        .to_json();
        assert_eq!(
            audio["input_audio"],
            json!({"data": "AQID", "format": "mp3"})
        );
    }

    #[test]
    fn reads_string_and_part_list_answers() {
        assert_eq!(message_text(&json!("hi")), "hi");
        assert_eq!(
            message_text(&json!([{"type": "text", "text": "a"}, {"type": "text", "text": "b"}])),
            "ab"
        );
        assert_eq!(api_error(r#"{"error":{"message":"bad key"}}"#), "bad key");
        assert_eq!(api_error("plain"), "plain");
    }

    #[test]
    fn reads_the_lines_of_a_streamed_answer() {
        let text = r#"data: {"choices":[{"delta":{"content":"Hal"}}]}"#;
        assert_eq!(stream_line(text), StreamLine::Text("Hal".into()));
        assert_eq!(stream_line("data: [DONE]\r\n"), StreamLine::Done);
        // Role-only first chunk, keep-alive comment, blank separator.
        assert_eq!(
            stream_line(r#"data: {"choices":[{"delta":{"role":"assistant"}}]}"#),
            StreamLine::Other
        );
        assert_eq!(stream_line(": keep-alive"), StreamLine::Other);
        assert_eq!(stream_line(""), StreamLine::Other);
        assert_eq!(
            stream_line(r#"data: {"error":{"message":"overloaded"}}"#),
            StreamLine::Error("overloaded".into())
        );
    }
}
