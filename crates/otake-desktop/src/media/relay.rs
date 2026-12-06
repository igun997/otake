//! The loopback relay that feeds ffmpeg the bytes of a file.
//!
//! ffmpeg reads a file over HTTP from this process, on 127.0.0.1, at an
//! address whose last part is a random key that stands for one file while its
//! decoder runs. The relay asks the API for the file with the bearer token and
//! passes byte ranges through, so seeking stays a range request. The token
//! never reaches ffmpeg's command line. The key does, where other users of this
//! computer can read it with `ps`; it opens that one file on loopback, and only
//! until the decoder that was given it is gone.

use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::fs::File;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::thread;

use reqwest::header::HeaderMap;
use tokio::runtime::Builder;

use crate::api::Api;

/// The most a request's head may take: a request for a file is a few lines.
const MAX_HEAD: u64 = 8 * 1024;

#[derive(Clone)]
struct Route {
    api: Api,
    workspace: String,
    path: String,
}

type Routes = Arc<Mutex<HashMap<String, Route>>>;

/// The relay of this process: the port it listens on and the files it serves.
struct Relay {
    port: u16,
    routes: Routes,
}

static RELAY: LazyLock<Result<Relay, String>> = LazyLock::new(start);

/// A file that ffmpeg can read through the relay, for as long as it lives.
pub struct Lease {
    key: String,
    url: String,
    routes: Routes,
}

impl Lease {
    pub fn url(&self) -> &str {
        &self.url
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        locked(&self.routes).remove(&self.key);
    }
}

/// Serve the file `path` of `workspace` through the relay until the lease is dropped.
pub fn lease(api: &Api, workspace: &str, path: &str) -> Result<Lease, String> {
    let relay = match &*RELAY {
        Ok(relay) => relay,
        Err(reason) => return Err(reason.clone()),
    };
    let key = secret();
    locked(&relay.routes).insert(
        key.clone(),
        Route {
            api: api.clone(),
            workspace: workspace.to_owned(),
            path: path.to_owned(),
        },
    );
    Ok(Lease {
        url: format!("http://127.0.0.1:{}/{key}", relay.port),
        key,
        routes: relay.routes.clone(),
    })
}

fn locked(routes: &Routes) -> MutexGuard<'_, HashMap<String, Route>> {
    routes.lock().unwrap_or_else(PoisonError::into_inner)
}

fn start() -> Result<Relay, String> {
    let fail = |e: io::Error| format!("The media relay could not start: {e}");
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(fail)?;
    let port = listener.local_addr().map_err(fail)?.port();
    let routes = Routes::default();
    let serving = routes.clone();
    thread::Builder::new()
        .name("media-relay".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let routes = serving.clone();
                // A connection that gets no thread is dropped; ffmpeg asks again.
                let _ = thread::Builder::new()
                    .name("media-relay-connection".into())
                    .spawn(move || serve(stream, &routes));
            }
        })
        .map_err(fail)?;
    Ok(Relay { port, routes })
}

/// A random key of 128 bits. The operating system's random source is read
/// when there is one; the hash seeds of the standard library, which are
/// random per process, stand in otherwise.
fn secret() -> String {
    let mut bytes = [0u8; 16];
    let random = File::open("/dev/urandom").and_then(|mut file| file.read_exact(&mut bytes));
    if random.is_err() {
        for chunk in bytes.chunks_mut(8) {
            let word = RandomState::new().build_hasher().finish().to_le_bytes();
            chunk.copy_from_slice(&word[..chunk.len()]);
        }
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The request line and the header ffmpeg's byte-range reads need.
struct Head {
    method: String,
    key: String,
    range: Option<String>,
}

fn serve(stream: TcpStream, routes: &Routes) {
    let Ok(reading) = stream.try_clone() else {
        return;
    };
    let mut writer = stream;
    if let Ok(head) = read_head(&mut BufReader::new(reading.take(MAX_HEAD))) {
        // A client that goes away mid-file is ffmpeg ending its read; nothing to report.
        let _ = respond(&head, routes, &mut writer);
    }
    let _ = writer.shutdown(Shutdown::Both);
}

fn read_head(reader: &mut impl BufRead) -> io::Result<Head> {
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut words = line.split_whitespace();
    let method = words.next().unwrap_or_default().to_owned();
    let target = words.next().unwrap_or_default().trim_start_matches('/');
    let key = target.split('?').next().unwrap_or_default().to_owned();
    let mut range = None;
    loop {
        let mut field = String::new();
        if reader.read_line(&mut field)? == 0 || field.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = field.split_once(':') {
            if name.trim().eq_ignore_ascii_case("range") {
                range = Some(value.trim().to_owned());
            }
        }
    }
    Ok(Head { method, key, range })
}

fn respond(head: &Head, routes: &Routes, out: &mut TcpStream) -> io::Result<()> {
    let Some(route) = locked(routes).get(&head.key).cloned() else {
        return status(out, 404, "Not Found");
    };
    if head.method != "GET" && head.method != "HEAD" {
        return status(out, 405, "Method Not Allowed");
    }
    // The connection has a runtime of its own: the API's requests run on the
    // app's runtime, and the body is read here as it arrives.
    Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let Ok(mut response) = route
                .api
                .file_response(&route.workspace, &route.path, head.range.clone())
                .await
            else {
                return status(out, 502, "Bad Gateway");
            };
            let code = response.status();
            write_head(
                out,
                code.as_u16(),
                code.canonical_reason().unwrap_or(""),
                response.headers(),
            )?;
            if head.method == "GET" {
                while let Some(chunk) = response.chunk().await.map_err(io::Error::other)? {
                    out.write_all(&chunk)?;
                }
            }
            Ok(())
        })
}

fn status(out: &mut impl Write, code: u16, reason: &str) -> io::Result<()> {
    write!(
        out,
        "HTTP/1.1 {code} {reason}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    )
}

/// The status line and the headers a player reads: the length, the range and
/// the type of the file, as the API sent them.
fn write_head(
    out: &mut impl Write,
    code: u16,
    reason: &str,
    headers: &HeaderMap,
) -> io::Result<()> {
    write!(
        out,
        "HTTP/1.1 {code} {reason}\r\nConnection: close\r\nAccept-Ranges: bytes\r\n"
    )?;
    for (name, shown) in [
        ("content-length", "Content-Length"),
        ("content-range", "Content-Range"),
        ("content-type", "Content-Type"),
    ] {
        if let Some(value) = headers.get(name) {
            out.write_all(shown.as_bytes())?;
            out.write_all(b": ")?;
            out.write_all(value.as_bytes())?;
            out.write_all(b"\r\n")?;
        }
    }
    out.write_all(b"\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_head_gives_its_method_key_and_range() {
        let text = "GET /abc123?x=1 HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=10-\r\n\r\n";
        let head = read_head(&mut text.as_bytes()).unwrap();
        assert_eq!(head.method, "GET");
        assert_eq!(head.key, "abc123");
        assert_eq!(head.range.as_deref(), Some("bytes=10-"));
    }

    #[test]
    fn keys_are_random_and_long_enough_to_guess_not() {
        let (first, second) = (secret(), secret());
        assert_eq!(first.len(), 32);
        assert_ne!(first, second);
    }
}
