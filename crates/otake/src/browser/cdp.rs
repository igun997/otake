//! A connection to a browser that speaks the Chrome DevTools Protocol: calls with their
//! answers, and the events the browser sends between them.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use otake_core::{Error, Result};
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

/// How long one call may take before the browser is taken for stuck.
const CALL_TIMEOUT: Duration = Duration::from_secs(45);

/// Something the browser said without being asked.
#[derive(Debug)]
pub struct Event {
    pub method: String,
    pub params: Value,
    /// The page it is about, when it is about one.
    pub session: Option<String>,
}

type Answer = std::result::Result<Value, String>;
type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Answer>>>>;

pub struct Cdp {
    out: mpsc::UnboundedSender<String>,
    pending: Pending,
    next: AtomicU64,
    events: broadcast::Sender<Arc<Event>>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Drop for Cdp {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

impl Cdp {
    /// Connects to the browser at `url` (`ws://127.0.0.1:port/devtools/browser/...`).
    pub async fn connect(url: &str) -> Result<Cdp> {
        let (socket, _) = tokio_tungstenite::connect_async(url)
            .await
            .map_err(|e| Error::Unavailable(format!("the browser did not answer: {e}")))?;
        let (mut write, mut read) = socket.split();
        let (out, mut outgoing) = mpsc::unbounded_channel::<String>();
        let pending: Pending = Arc::default();
        let (events, _) = broadcast::channel(256);

        let writer = tokio::spawn(async move {
            while let Some(text) = outgoing.recv().await {
                if write.send(Message::text(text)).await.is_err() {
                    break;
                }
            }
        });
        let (answers, heard) = (pending.clone(), events.clone());
        let reader = tokio::spawn(async move {
            while let Some(Ok(message)) = read.next().await {
                let Message::Text(text) = message else {
                    continue;
                };
                let Ok(value) = serde_json::from_str::<Value>(text.as_str()) else {
                    continue;
                };
                match value.get("id").and_then(Value::as_u64) {
                    Some(id) => {
                        let waiting = answers
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .remove(&id);
                        if let Some(waiting) = waiting {
                            let answer = match value.get("error") {
                                Some(error) => Err(error["message"]
                                    .as_str()
                                    .unwrap_or("the browser refused the call")
                                    .to_owned()),
                                None => Ok(value.get("result").cloned().unwrap_or(Value::Null)),
                            };
                            let _ = waiting.send(answer);
                        }
                    }
                    None => {
                        let _ = heard.send(Arc::new(Event {
                            method: value["method"].as_str().unwrap_or_default().to_owned(),
                            params: value.get("params").cloned().unwrap_or(Value::Null),
                            session: value["sessionId"].as_str().map(str::to_owned),
                        }));
                    }
                }
            }
            // The browser is gone: whoever waits for an answer hears so now.
            answers
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clear();
        });
        Ok(Cdp {
            out,
            pending,
            next: AtomicU64::new(1),
            events,
            tasks: vec![writer, reader],
        })
    }

    /// Calls `method`, for the page `session` names when one is given.
    pub async fn call(&self, method: &str, params: Value, session: Option<&str>) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut message = json!({"id": id, "method": method, "params": params});
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        let (answer, waiting) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, answer);
        let gone = || Error::Unavailable("the browser stopped".into());
        self.out.send(message.to_string()).map_err(|_| gone())?;
        match tokio::time::timeout(CALL_TIMEOUT, waiting).await {
            Ok(Ok(Ok(result))) => Ok(result),
            Ok(Ok(Err(message))) => Err(Error::Invalid(message)),
            Ok(Err(_)) => Err(gone()),
            Err(_) => {
                self.pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&id);
                Err(Error::Unavailable(format!(
                    "the browser did not answer {method} in {} seconds",
                    CALL_TIMEOUT.as_secs()
                )))
            }
        }
    }

    /// What the browser says from now on.
    pub fn events(&self) -> broadcast::Receiver<Arc<Event>> {
        self.events.subscribe()
    }
}
