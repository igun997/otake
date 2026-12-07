//! The in-memory picture of a workspace: its entries, every note's parsed links
//! and tags, and the link resolver. Rebuilt on every change (cheap: only
//! changed notes are re-read), so readers always see one consistent snapshot.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;

use crate::kind::Kind;
use crate::markdown::{ParsedNote, RawLink};
use crate::paths;
use crate::workspace::Entry;

#[derive(Debug, Clone, Serialize)]
pub struct Link {
    pub target: String,
    pub display: Option<String>,
    pub embed: bool,
    pub line: usize,
    pub resolved: Option<String>,
    pub kind: Option<Kind>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Backlink {
    pub path: String,
    pub title: String,
    pub line: usize,
    pub context: String,
    pub embed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct GraphNode {
    pub id: String,
    pub title: String,
    pub kind: Kind,
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Hash)]
pub struct GraphEdge {
    pub source: String,
    pub target: String,
    pub embed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Graph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

#[derive(Debug, Default)]
pub struct LinkIndex {
    entries: Vec<Entry>,
    by_path: HashMap<String, usize>,
    /// Lowercased file name, and for notes also the name without `.md`.
    by_name: HashMap<String, Vec<usize>>,
    notes: HashMap<String, ParsedNote>,
    /// Target path to `(source note, index into its links)`.
    incoming: HashMap<String, Vec<(String, usize)>>,
}

impl LinkIndex {
    /// `entries` sorted by path; `notes` holds one parsed note per note entry.
    pub fn new(entries: Vec<Entry>, notes: HashMap<String, ParsedNote>) -> LinkIndex {
        let mut by_path = HashMap::with_capacity(entries.len());
        let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, entry) in entries.iter().enumerate() {
            by_path.insert(entry.path.clone(), i);
            if entry.kind == Kind::Folder {
                continue;
            }
            let name = entry.name.to_lowercase();
            if entry.kind == Kind::Note {
                by_name
                    .entry(paths::stem(&name).to_string())
                    .or_default()
                    .push(i);
            }
            by_name.entry(name).or_default().push(i);
        }
        let mut index = LinkIndex {
            entries,
            by_path,
            by_name,
            notes,
            incoming: HashMap::new(),
        };
        let mut incoming: HashMap<String, Vec<(String, usize)>> = HashMap::new();
        for (source, note) in &index.notes {
            for (i, link) in note.links.iter().enumerate() {
                if let Some(target) = index.resolve(source, &link.path) {
                    incoming
                        .entry(target.path.clone())
                        .or_default()
                        .push((source.clone(), i));
                }
            }
        }
        for sources in incoming.values_mut() {
            sources.sort();
        }
        index.incoming = incoming;
        index
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn entry(&self, path: &str) -> Option<&Entry> {
        self.by_path.get(path).map(|i| &self.entries[*i])
    }

    pub fn note(&self, path: &str) -> Option<&ParsedNote> {
        self.notes.get(path)
    }

    pub fn into_notes(self) -> HashMap<String, ParsedNote> {
        self.notes
    }

    /// Whether a file with this name (or, for a note, this name without
    /// `.md`) exists anywhere in the workspace.
    pub fn name_taken(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        self.by_name.contains_key(paths::strip_md(&name)) || self.by_name.contains_key(&name)
    }

    fn file(&self, path: &str) -> Option<&Entry> {
        self.entry(path).filter(|e| e.kind != Kind::Folder)
    }

    /// Resolve the file part of a link written in the note `from`.
    pub fn resolve(&self, from: &str, target: &str) -> Option<&Entry> {
        let target = target.trim().trim_start_matches("./");
        if target.is_empty() {
            return None;
        }
        let dir = paths::parent(from);
        let rooted = target.trim_start_matches('/');
        let mut candidates = vec![rooted.to_string(), format!("{rooted}.md")];
        if !target.starts_with('/') {
            if let Some(local) = join_relative(dir, target) {
                candidates.push(format!("{local}.md"));
                candidates.push(local);
            }
        }
        if let Some(entry) = candidates.iter().find_map(|c| self.file(c)) {
            return Some(entry);
        }
        if target.contains('/') {
            return None;
        }
        let named = self.by_name.get(&target.to_lowercase())?;
        named
            .iter()
            .map(|i| &self.entries[*i])
            .min_by_key(|e| (paths::parent(&e.path) != dir, e.path.len(), e.path.as_str()))
    }

    /// The display title: front matter `title`, else the file name (without
    /// `.md` for notes).
    pub fn title(&self, path: &str) -> String {
        if let Some(title) = self.notes.get(path).and_then(|n| n.title.clone()) {
            return title;
        }
        if Kind::of(path) == Kind::Note {
            paths::stem(path).to_string()
        } else {
            paths::name(path).to_string()
        }
    }

    pub fn resolve_link(&self, from: &str, link: &RawLink) -> Link {
        let resolved = self.resolve(from, &link.path);
        Link {
            target: link.target.clone(),
            display: link.display.clone(),
            embed: link.embed,
            line: link.line,
            resolved: resolved.map(|e| e.path.clone()),
            kind: resolved.map(|e| e.kind),
        }
    }

    pub fn links_of(&self, path: &str) -> Vec<Link> {
        self.notes
            .get(path)
            .map(|n| n.links.iter().map(|l| self.resolve_link(path, l)).collect())
            .unwrap_or_default()
    }

    pub fn backlinks_of(&self, path: &str) -> Vec<Backlink> {
        let Some(sources) = self.incoming.get(path) else {
            return Vec::new();
        };
        sources
            .iter()
            .filter(|(source, _)| source != path)
            .filter_map(|(source, i)| {
                let link = self.notes.get(source)?.links.get(*i)?;
                Some(Backlink {
                    path: source.clone(),
                    title: self.title(source),
                    line: link.line,
                    context: link.context.clone(),
                    embed: link.embed,
                })
            })
            .collect()
    }

    /// Notes that link to or embed `path`, sorted, without duplicates.
    pub fn referrers(&self, path: &str) -> Vec<&str> {
        let mut out: Vec<&str> = self
            .incoming
            .get(path)
            .into_iter()
            .flatten()
            .map(|(source, _)| source.as_str())
            .filter(|source| *source != path)
            .collect();
        out.dedup();
        out
    }

    /// Paths this note's links resolve to.
    pub fn targets_of(&self, path: &str) -> HashSet<String> {
        self.notes
            .get(path)
            .into_iter()
            .flat_map(|n| n.links.iter())
            .filter_map(|l| self.resolve(path, &l.path).map(|e| e.path.clone()))
            .collect()
    }

    /// Tags with the number of notes carrying them, most used first.
    pub fn tags(&self) -> Vec<(String, usize)> {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for note in self.notes.values() {
            for tag in &note.tags {
                *counts.entry(tag).or_default() += 1;
            }
        }
        let mut tags: Vec<(String, usize)> = counts
            .into_iter()
            .map(|(t, c)| (t.to_string(), c))
            .collect();
        tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        tags
    }

    /// Notes tagged `name` or a nested tag below it, sorted by path.
    pub fn notes_with_tag(&self, name: &str) -> Vec<&str> {
        let name = name.trim_start_matches('#').to_lowercase();
        let nested = format!("{name}/");
        let mut out: Vec<&str> = self
            .notes
            .iter()
            .filter(|(_, note)| {
                note.tags.iter().any(|t| {
                    let t = t.to_lowercase();
                    t == name || t.starts_with(&nested)
                })
            })
            .map(|(path, _)| path.as_str())
            .collect();
        out.sort_unstable();
        out
    }

    /// Every note, plus each attachment and each missing note something links to.
    pub fn graph(&self) -> Graph {
        let mut nodes: BTreeMap<String, GraphNode> = BTreeMap::new();
        let mut edges: HashSet<GraphEdge> = HashSet::new();
        for path in self.notes.keys() {
            nodes.insert(
                path.clone(),
                GraphNode {
                    id: path.clone(),
                    title: self.title(path),
                    kind: Kind::Note,
                    exists: true,
                },
            );
        }
        for (source, note) in &self.notes {
            for link in &note.links {
                let target = match self.resolve(source, &link.path) {
                    Some(entry) => {
                        nodes
                            .entry(entry.path.clone())
                            .or_insert_with(|| GraphNode {
                                id: entry.path.clone(),
                                title: self.title(&entry.path),
                                kind: entry.kind,
                                exists: true,
                            });
                        entry.path.clone()
                    }
                    None => {
                        let name = paths::strip_md(paths::name(&link.path)).to_string();
                        let id = format!("?{}", name.to_lowercase());
                        nodes.entry(id.clone()).or_insert_with(|| GraphNode {
                            id: id.clone(),
                            title: name,
                            kind: Kind::of(&link.path).max_note(),
                            exists: false,
                        });
                        id
                    }
                };
                if target != *source {
                    edges.insert(GraphEdge {
                        source: source.clone(),
                        target,
                        embed: link.embed,
                    });
                }
            }
        }
        let mut edges: Vec<GraphEdge> = edges.into_iter().collect();
        edges.sort_by(|a, b| (&a.source, &a.target, a.embed).cmp(&(&b.source, &b.target, b.embed)));
        Graph {
            nodes: nodes.into_values().collect(),
            edges,
        }
    }
}

impl Kind {
    /// A link without a known extension points at a note.
    fn max_note(self) -> Kind {
        if self == Kind::Other {
            Kind::Note
        } else {
            self
        }
    }
}

/// `dir` + a relative `target` that may climb with `..`; `None` when it
/// would leave the workspace.
fn join_relative(dir: &str, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::parse;

    fn index(files: &[(&str, &str)]) -> LinkIndex {
        let mut entries: Vec<Entry> = files
            .iter()
            .map(|(path, _)| Entry {
                path: path.to_string(),
                name: paths::name(path).to_string(),
                kind: Kind::of(path),
                size: 0,
                mtime: 0,
                ino: 0,
            })
            .collect();
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        let notes = files
            .iter()
            .filter(|(p, _)| Kind::of(p) == Kind::Note)
            .map(|(p, c)| (p.to_string(), parse(c)))
            .collect();
        LinkIndex::new(entries, notes)
    }

    #[test]
    fn resolves_by_path_then_name_preferring_same_folder() {
        let ix = index(&[
            ("a/Note.md", ""),
            ("b/Note.md", ""),
            ("b/Other.md", ""),
            ("img/Pic.PNG", ""),
            ("Root.md", ""),
        ]);
        assert_eq!(ix.resolve("b/Other.md", "Note").unwrap().path, "b/Note.md");
        assert_eq!(ix.resolve("Root.md", "note").unwrap().path, "a/Note.md");
        assert_eq!(ix.resolve("Root.md", "a/Note").unwrap().path, "a/Note.md");
        assert_eq!(
            ix.resolve("Root.md", "pic.png").unwrap().path,
            "img/Pic.PNG"
        );
        assert_eq!(
            ix.resolve("b/Other.md", "../img/Pic.PNG").unwrap().path,
            "img/Pic.PNG"
        );
        assert!(ix.resolve("Root.md", "missing").is_none());
        assert!(ix.resolve("Root.md", "x/Note").is_none());
        assert!(ix.resolve("Root.md", "../../etc").is_none());
    }

    #[test]
    fn backlinks_referrers_and_graph() {
        let ix = index(&[
            ("A.md", "link [[B]] and ![[pic.png]] and [[Ghost]]"),
            ("B.md", "back [[A|the a]] self [[B]]"),
            ("pic.png", ""),
            ("unused.pdf", ""),
        ]);
        let back = ix.backlinks_of("B.md");
        assert_eq!(back.len(), 1);
        assert_eq!((back[0].path.as_str(), back[0].line), ("A.md", 1));
        assert_eq!(ix.referrers("pic.png"), ["A.md"]);
        let graph = ix.graph();
        let ids: Vec<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["?ghost", "A.md", "B.md", "pic.png"]);
        assert!(!graph.nodes[0].exists);
        assert_eq!(graph.edges.len(), 4);
    }

    #[test]
    fn tags_count_notes_and_nest() {
        let ix = index(&[
            ("A.md", "#work #work/otake"),
            ("B.md", "#work"),
            ("C.md", "#Home"),
        ]);
        assert_eq!(ix.tags()[0], ("work".to_string(), 2));
        assert_eq!(ix.notes_with_tag("work"), ["A.md", "B.md"]);
        assert_eq!(ix.notes_with_tag("#home"), ["C.md"]);
    }
}
