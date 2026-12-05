//! The web UI, compiled into the binary from `web/dist`.

use axum::http::{header, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};

#[derive(rust_embed::RustEmbed)]
#[folder = "../../web/dist"]
#[allow_missing = true]
struct Ui;

const INDEX: &str = "index.html";
/// The page only talks to its own origin. Notes may show images from the web;
/// inline styles come from the UI framework and the editor.
const CSP: &str = "default-src 'self'; img-src 'self' data: blob: https: http:; media-src 'self' blob: https:; \
style-src 'self' 'unsafe-inline'; frame-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'";
const NOT_BUILT: &str = "Otake is running, but this binary was built without the web UI.\n\
Build it (cd web && bun install && bun run build) and compile Otake again.\n\
The HTTP API under /api works regardless: see docs/api.md.\n";

fn file(path: &str) -> Option<Response> {
    let asset = Ui::get(path)?;
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let cache = if path.starts_with("assets/") {
        // Vite puts a content hash in these names.
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let mut response = (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_str(mime.as_ref()).ok()?,
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static(cache)),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
            (
                header::REFERRER_POLICY,
                HeaderValue::from_static("no-referrer"),
            ),
        ],
        asset.data.into_owned(),
    )
        .into_response();
    if path == INDEX {
        response.headers_mut().insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(CSP),
        );
    }
    Some(response)
}

/// The asset at `uri`, else the app shell (client-side routes), else a note
/// that the UI was not built in.
pub fn serve(uri: &Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path.starts_with("api/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    file(path)
        .or_else(|| file(INDEX))
        .unwrap_or_else(|| (StatusCode::OK, NOT_BUILT).into_response())
}
