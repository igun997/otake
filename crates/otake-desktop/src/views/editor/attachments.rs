//! Files pasted or dropped into a note: stored in the attachments folder and
//! embedded where they landed.

/// The MIME type of a file by its extension, as a browser would give it.
pub fn mime_of(name: &str) -> &'static str {
    let extension = name
        .rsplit_once('.')
        .map_or("", |(_, ext)| ext)
        .to_ascii_lowercase();
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "ogg" | "oga" => "audio/ogg",
        "flac" => "audio/flac",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

/// What a pasted file leaves in the note: one `![[name]]` per file, a line each.
pub fn embeds(names: &[String]) -> String {
    names
        .iter()
        .map(|name| format!("![[{name}]]"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_typed_by_its_extension_whatever_its_case() {
        assert_eq!(mime_of("Photo.JPG"), "image/jpeg");
        assert_eq!(mime_of("clip.mp4"), "video/mp4");
        assert_eq!(mime_of("no-extension"), "application/octet-stream");
    }

    #[test]
    fn each_pasted_file_becomes_an_embed_on_its_own_line() {
        let names = ["a.png".to_owned(), "b.pdf".to_owned()];
        assert_eq!(embeds(&names), "![[a.png]]\n![[b.pdf]]");
    }
}
