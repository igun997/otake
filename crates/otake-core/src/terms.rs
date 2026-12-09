//! The terms of a workspace: names, products and abbreviations as they are
//! spelled, each with the ways speech recognition has misheard it.
//!
//! A person confirms a term once, when reviewing a transcript. From then on
//! whisper is told the term before it listens, the chat model checks
//! spellings against it, and the ways it was misheard are corrected in
//! every later transcript without asking anybody.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::spelling::Correction;
use crate::{Error, Result};

const MAX_TERMS: usize = 400;
const TERM_MAX_CHARS: usize = 60;
const HEARD_PER_TERM: usize = 20;
/// Whisper reads at most about 200 tokens before it listens.
const PROMPT_MAX_CHARS: usize = 600;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Term {
    /// The spelling.
    pub term: String,
    /// Ways it has been misheard; each is replaced by `term`.
    #[serde(default)]
    pub heard: Vec<String>,
}

fn spelled(word: &str, what: &str) -> Result<String> {
    let word = word.split_whitespace().collect::<Vec<_>>().join(" ");
    if word.chars().count() > TERM_MAX_CHARS {
        return Err(Error::invalid(format!(
            "{what} is at most {TERM_MAX_CHARS} characters"
        )));
    }
    if word.contains(['{', '}', '[', ']']) {
        return Err(Error::invalid(format!(
            "{what} cannot contain braces or brackets"
        )));
    }
    Ok(word)
}

/// `terms` as they are stored: trimmed, empty ones dropped, a term given
/// twice merged, and no way of mishearing that is the term itself.
pub fn tidy(terms: Vec<Term>) -> Result<Vec<Term>> {
    let mut tidy: Vec<Term> = Vec::new();
    for given in terms {
        let term = spelled(&given.term, "a term")?;
        if term.is_empty() {
            continue;
        }
        let at = match tidy.iter().position(|known| known.term == term) {
            Some(at) => at,
            None => {
                tidy.push(Term {
                    term,
                    heard: Vec::new(),
                });
                tidy.len() - 1
            }
        };
        for heard in given.heard {
            let heard = spelled(&heard, "a misspelling")?;
            let known = &mut tidy[at];
            if !heard.is_empty()
                && heard != known.term
                && !known
                    .heard
                    .iter()
                    .any(|other| other.eq_ignore_ascii_case(&heard))
                && known.heard.len() < HEARD_PER_TERM
            {
                known.heard.push(heard);
            }
        }
    }
    if tidy.len() > MAX_TERMS {
        return Err(Error::invalid(format!(
            "a workspace keeps at most {MAX_TERMS} terms"
        )));
    }
    Ok(tidy)
}

/// The terms kept in `file`; none when there is no such file.
pub fn load(file: &Path) -> Vec<Term> {
    std::fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn save(file: &Path, terms: &[Term]) -> Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(terms).map_err(|e| Error::internal(e.to_string()))?;
    std::fs::write(&tmp, bytes)?;
    Ok(std::fs::rename(&tmp, file)?)
}

/// Every way a term was misheard, as a correction to make.
pub fn corrections(terms: &[Term]) -> Vec<Correction> {
    terms
        .iter()
        .flat_map(|term| {
            term.heard.iter().map(|heard| Correction {
                heard: heard.clone(),
                meant: term.term.clone(),
            })
        })
        .collect()
}

/// Keep that `heard` was a way of mishearing `meant`.
pub fn remember(terms: &mut Vec<Term>, heard: &str, meant: &str) {
    let at = match terms.iter().position(|known| known.term == meant) {
        Some(at) => at,
        None => {
            terms.push(Term {
                term: meant.to_owned(),
                heard: Vec::new(),
            });
            terms.len() - 1
        }
    };
    let known = &mut terms[at];
    if heard != meant
        && !known
            .heard
            .iter()
            .any(|other| other.eq_ignore_ascii_case(heard))
    {
        known.heard.push(heard.to_owned());
    }
}

/// What whisper is told before it listens: the spellings it should know,
/// the terms of the workspace first, then the `people` of the recording.
pub fn prompt(terms: &[Term], people: &[String]) -> String {
    let mut prompt = String::new();
    let words = terms.iter().map(|term| term.term.as_str());
    for word in words.chain(people.iter().map(String::as_str)) {
        if prompt.len() + word.len() + 2 > PROMPT_MAX_CHARS {
            break;
        }
        if !prompt.is_empty() {
            prompt.push_str(", ");
        }
        prompt.push_str(word);
    }
    if !prompt.is_empty() {
        prompt.push('.');
    }
    prompt
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term(spelling: &str, heard: &[&str]) -> Term {
        Term {
            term: spelling.into(),
            heard: heard.iter().map(|heard| (*heard).to_owned()).collect(),
        }
    }

    #[test]
    fn terms_are_stored_once_with_every_way_they_were_misheard() {
        let tidy = tidy(vec![
            term(
                "  Epicor ",
                &["epicore", "Epic  Core", "Epicor", "EPICORE", ""],
            ),
            term("", &["nothing"]),
            term("MOM", &[]),
            term("Epicor", &["etikor"]),
        ])
        .unwrap();
        assert_eq!(
            tidy,
            [
                term("Epicor", &["epicore", "Epic Core", "etikor"]),
                term("MOM", &[])
            ]
        );
        assert!(super::tidy(vec![term("{{S1}}", &[])]).is_err());
        assert!(super::tidy(vec![term(&"x".repeat(61), &[])]).is_err());

        let listed = corrections(&tidy);
        assert_eq!(listed.len(), 3);
        assert_eq!(
            (listed[1].heard.as_str(), listed[1].meant.as_str()),
            ("Epic Core", "Epicor")
        );
    }

    #[test]
    fn a_confirmed_correction_is_remembered_under_its_term() {
        let mut terms = vec![term("MOM", &["MUM"])];
        remember(&mut terms, "mum", "MOM");
        remember(&mut terms, "M&M", "MOM");
        remember(&mut terms, "DPR", "BPR");
        remember(&mut terms, "BPR", "BPR");
        assert_eq!(terms, [term("MOM", &["MUM", "M&M"]), term("BPR", &["DPR"])]);
    }

    #[test]
    fn whisper_is_told_the_terms_and_the_people_as_far_as_it_reads() {
        let terms = [term("Epicor", &["epicore"]), term("MOM", &[])];
        assert_eq!(
            prompt(&terms, &["Deni Akbar".to_owned()]),
            "Epicor, MOM, Deni Akbar."
        );
        assert_eq!(prompt(&[], &[]), "");
        let many: Vec<Term> = (0..200)
            .map(|n| term(&format!("Term{n:03}"), &[]))
            .collect();
        let long = prompt(&many, &[]);
        assert!(long.len() <= PROMPT_MAX_CHARS + 1, "{}", long.len());
        assert!(long.starts_with("Term000, Term001") && long.ends_with('.'));
    }
}
