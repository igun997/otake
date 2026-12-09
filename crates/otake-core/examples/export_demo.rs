//! Writes a meeting note as a Word file and a PDF, and lists which Mermaid
//! diagram types are drawn as pictures.
//!
//! Usage: `cargo run -p otake-core --example export_demo -- <out-dir> [note.md]`

use std::fs;
use std::path::{Path, PathBuf};

use otake_core::diagram;
use otake_core::export::{read_note, write_pdf, write_word, Assets, Picture};

const NOTE: &str = r#"---
title: Weekly sync, 6 December
date: 2026-12-06
attendees: [Ana, "[[Bo Wijaya|Bo]]", Citra]
related: ["[[Returns policy]]", "[[Order to delivery|Delivery process]]"]
status: "[[Approved]]"
---
Agenda and minutes of the weekly sync. The decisions are in the table; open tasks are at the end.

## Decisions

| Decision | Owner | Due |
|:---------|:------|----:|
| Ship the returns form | Ana | 12 Dec |
| Move the warehouse count to Monday | Bo | 15 Dec |

## Approval flow

A refund request goes through this flow:

```mermaid
flowchart TD
  A[Request] --> B{Within 30 days?}
  B -->|"yes"| C[Approve]
  B -->|no| D[Reject]
  C --> E[Refund]
```

## Call sequence

```mermaid
sequenceDiagram
  participant C as Customer
  participant S as Shop
  C->>S: Asks for a refund
  S-->>C: Refund confirmed
```

## Timeline

```mermaid
gantt
  title Release plan
  dateFormat YYYY-MM-DD
  Design :a1, 2026-12-07, 5d
  Build :a2, after a1, 10d
  Release :milestone, after a2, 0d
```

## Unfinished diagram

This one has a broken edge, so it keeps its source:

```mermaid
flowchart LR
  A -->
```

## Tasks

- [x] Confirm the return window with legal
- [ ] Draft the returns form
- [ ] Book the warehouse count

![Warehouse photo](photo.png)

The next sync is on Monday.
"#;

/// One small diagram per Mermaid type, and a broken one and a nonsense one.
const TYPES: &[(&str, &str)] = &[
    ("flowchart", "flowchart LR\n  A[Order] --> B[Deliver]"),
    ("sequenceDiagram", "sequenceDiagram\n  Ana->>Bo: Hello\n  Bo-->>Ana: Hi"),
    (
        "gantt",
        "gantt\n  title Plan\n  dateFormat YYYY-MM-DD\n  Design :a1, 2026-01-01, 5d",
    ),
    ("classDiagram", "classDiagram\n  class Order\n  Order --> Item"),
    ("stateDiagram-v2", "stateDiagram-v2\n  [*] --> Open\n  Open --> Closed"),
    ("erDiagram", "erDiagram\n  CUSTOMER ||--o{ ORDER : places"),
    ("pie", "pie title Spend\n  \"Rent\" : 40\n  \"Food\" : 60"),
    ("journey", "journey\n  title Day\n  section Morning\n  Wake up: 3: Me"),
    ("gitGraph", "gitGraph\n  commit\n  branch dev\n  commit"),
    ("mindmap", "mindmap\n  root((Plan))\n    Goals"),
    ("timeline", "timeline\n  title History\n  2024 : Start"),
    (
        "quadrantChart",
        "quadrantChart\n  title Reach\n  x-axis Low --> High\n  y-axis Low --> High\n  Item: [0.3, 0.6]",
    ),
    ("xychart-beta", "xychart-beta\n  x-axis [jan, feb]\n  bar [5, 6]"),
    (
        "requirementDiagram",
        "requirementDiagram\n  requirement r1 {\n    id: 1\n    text: t\n  }",
    ),
    ("sankey-beta", "sankey-beta\n  A,B,5"),
    ("C4Context", "C4Context\n  Person(p, \"User\")"),
    ("block-beta", "block-beta\n  columns 2\n  a b"),
    ("kanban", "kanban\n  Todo\n    t1[Task]"),
    ("broken flowchart", "flowchart LR\n  A -->"),
    ("nonsense", "not a diagram at all"),
];

/// The one picture of the demo note: a small gradient, as a PNG.
struct DemoAssets {
    photo: Vec<u8>,
}

impl Assets for DemoAssets {
    fn picture(&self, src: &str) -> Option<Picture> {
        (src == "photo.png")
            .then(|| Picture::from_bytes(self.photo.clone()))
            .flatten()
    }
}

/// The pictures of a note on disk, found relative to the note's folder.
struct FolderAssets {
    root: PathBuf,
}

impl Assets for FolderAssets {
    fn picture(&self, src: &str) -> Option<Picture> {
        Picture::from_bytes(fs::read(self.root.join(src)).ok()?)
    }
}

fn photo() -> Vec<u8> {
    let image = image::RgbImage::from_fn(320, 180, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 160])
    });
    let mut bytes = Vec::new();
    image
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .expect("a PNG");
    bytes
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().expect("usage: export_demo <out-dir> [note.md]"));
    fs::create_dir_all(&out).expect("the output folder");
    let (source, title, assets): (String, String, Box<dyn Assets>) = match args.next() {
        Some(path) => {
            let path = PathBuf::from(path);
            let source = fs::read_to_string(&path).expect("the note");
            let title = path.file_stem().map_or_else(
                || "Note".to_string(),
                |stem| stem.to_string_lossy().into_owned(),
            );
            let root = path.parent().unwrap_or(Path::new("")).to_path_buf();
            (source, title, Box::new(FolderAssets { root }))
        }
        None => (
            NOTE.to_string(),
            "Weekly sync".to_string(),
            Box::new(DemoAssets { photo: photo() }),
        ),
    };
    let doc = read_note(&source, &title, assets.as_ref());
    fs::write(
        out.join("meeting-minutes.docx"),
        write_word(&doc).expect("a Word file"),
    )
    .expect("the Word file");
    fs::write(
        out.join("meeting-minutes.pdf"),
        write_pdf(&doc).expect("a PDF"),
    )
    .expect("the PDF");
    for (name, source) in TYPES {
        match diagram::render_png(source) {
            Ok(png) => println!(
                "{name}: drawn, {}x{} px, scale {:.2}",
                png.width, png.height, png.scale
            ),
            Err(error) => println!("{name}: not drawn: {error}"),
        }
    }
}
