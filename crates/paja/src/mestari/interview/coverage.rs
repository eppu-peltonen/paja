//! How a plan covers the person's spec: the spec's parts, found mechanically in its Markdown
//! (every heading `#` to `####` and the first cell of every table body row, fenced code skipped),
//! the check of the plan agent's `coverage` map against them, and every heading, which the plan's
//! items name the spec by. No file or process: the caller gives the spec's text and the plan.

use std::collections::BTreeSet;
use std::fmt;

use serde::Deserialize;

use super::plan::{Covered, Place, Plan};

/// The deepest heading that is a part: `####`.
const DEEPEST: usize = 4;

/// One part of the spec: a heading's text or a table row's first cell, and the heading it sits
/// under (for a heading, the one above it; none at the top).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub text: String,
    pub under: Option<String>,
}

/// Where the reading of the spec is.
#[derive(Clone, Copy)]
enum Block {
    /// Plain text, headings and lists.
    Text,
    /// Fenced code, opened by `count` of `fence` (a backtick or a tilde).
    Fenced { fence: char, count: usize },
    /// A table's header row was read; the next line is its delimiter row.
    TableHead,
    /// A table's body rows.
    TableBody,
}

/// What the reading of the spec finds, in its order.
enum Found {
    /// A heading, `#` to `######`.
    Heading { level: usize, text: String },
    /// A table body row's first cell, unless it is empty.
    Cell(String),
}

/// The parts of the spec `markdown`, in its order, each once.
pub fn parts(markdown: &str) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    let mut seen = BTreeSet::new();
    let mut headings: Vec<(usize, String)> = Vec::new();
    for found in read(markdown) {
        let (text, under) = match found {
            Found::Heading { level, .. } if level > DEEPEST => continue,
            Found::Heading { level, text } => {
                headings.retain(|(l, _)| *l < level);
                let under = headings.last().map(|(_, h)| h.clone());
                headings.push((level, text.clone()));
                (text, under)
            }
            Found::Cell(text) => (text, headings.last().map(|(_, h)| h.clone())),
        };
        if seen.insert(key(&text)) {
            parts.push(Part { text, under });
        }
    }
    parts
}

/// Every heading of the spec `markdown`, `#` to `######`, in its order, a repeated one each time
/// it appears.
pub fn headings(markdown: &str) -> Vec<String> {
    read(markdown)
        .into_iter()
        .filter_map(|found| match found {
            Found::Heading { text, .. } => Some(text),
            Found::Cell(_) => None,
        })
        .collect()
}

/// The headings and table cells of `markdown`, in its order, fenced code skipped.
fn read(markdown: &str) -> Vec<Found> {
    let lines: Vec<&str> = markdown.lines().collect();
    let mut found = Vec::new();
    let mut block = Block::Text;
    for (i, line) in lines.iter().enumerate() {
        let line = line.trim();
        block = match block {
            Block::Fenced { fence, count } if closes(line, fence, count) => Block::Text,
            Block::Fenced { .. } => block,
            Block::TableHead => Block::TableBody,
            Block::TableBody if line.contains('|') => {
                found.extend(first_cell(line).map(Found::Cell));
                Block::TableBody
            }
            Block::Text | Block::TableBody => {
                if let Some((fence, count)) = opens(line) {
                    Block::Fenced { fence, count }
                } else if let Some((level, text)) = heading(line) {
                    found.push(Found::Heading { level, text });
                    Block::Text
                } else if lines.get(i + 1).is_some_and(|next| delimits(line, next)) {
                    Block::TableHead
                } else {
                    Block::Text
                }
            }
        };
    }
    found
}

/// The fence `line` opens, if it opens one: three or more backticks or tildes.
fn opens(line: &str) -> Option<(char, usize)> {
    let fence = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let count = line.chars().take_while(|&c| c == fence).count();
    (count >= 3).then_some((fence, count))
}

/// Whether `line` closes a fence of `count` `fence`s.
fn closes(line: &str, fence: char, count: usize) -> bool {
    line.chars().all(|c| c == fence) && line.chars().count() >= count
}

/// The level and text of the heading `line` is, if it is one from `#` to `######`.
fn heading(line: &str) -> Option<(usize, String)> {
    let level = line.chars().take_while(|&c| c == '#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = &line[level..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let rest = rest.trim();
    // A closing run of `#`s goes when a space comes before it.
    let open = rest.trim_end_matches('#');
    let text = if open.is_empty() || open.ends_with([' ', '\t']) {
        open.trim()
    } else {
        rest
    };
    (!text.is_empty()).then(|| (level, text.to_string()))
}

/// The cells of a table row, its outer pipes left out.
fn cells(line: &str) -> Vec<&str> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').unwrap_or(line);
    line.split('|').map(str::trim).collect()
}

/// Whether `header` and the line `next` after it start a table: `next` is a delimiter row with as
/// many cells as `header`.
fn delimits(header: &str, next: &str) -> bool {
    let row = cells(next);
    header.contains('|')
        && row.len() == cells(header).len()
        && row
            .iter()
            .all(|c| c.contains('-') && c.chars().all(|ch| matches!(ch, '-' | ':')))
}

/// A body row's first cell, unless it is empty.
fn first_cell(line: &str) -> Option<String> {
    let cell = cells(line).first().copied().unwrap_or_default();
    (!cell.is_empty()).then(|| cell.to_string())
}

/// What a part or a heading is matched by: its words, lower case, with Markdown's emphasis and
/// code marks and a trailing colon left out.
pub fn key(text: &str) -> String {
    let plain: String = text.chars().filter(|c| !matches!(c, '*' | '`')).collect();
    let words = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    words.trim_end_matches(':').trim().to_lowercase()
}

/// One entry of the plan agent's `coverage` map, as it gives it.
#[derive(Debug, Clone, Deserialize)]
pub struct Entry {
    part: String,
    #[serde(rename = "where")]
    place: String,
}

/// A part of the spec the plan gives no place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gap {
    /// No entry of the map names it.
    Left(String),
    /// Its entry puts it somewhere that isn't there: an item the plan doesn't have, or a place
    /// Paja can't read.
    Nowhere { part: String, said: String },
}

impl Gap {
    pub fn part(&self) -> &str {
        match self {
            Gap::Left(part) | Gap::Nowhere { part, .. } => part,
        }
    }
}

impl fmt::Display for Gap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Gap::Left(part) => write!(f, "\"{part}\": no entry of `coverage` names it"),
            Gap::Nowhere { part, said } => write!(
                f,
                "\"{part}\": its entry puts it at \"{said}\", which is not an item of the plan, \
                 `out of scope` or `not built: ` and why"
            ),
        }
    }
}

/// `plan` with its `coverage` filled from the agent's `entries`, one per part of `parts` in their
/// order, and its `not_covered` naming the parts left without a place, which are returned too. A
/// part put out of scope that `out_of_scope` doesn't name yet is added to it.
pub fn cover(mut plan: Plan, parts: &[Part], entries: &[Entry]) -> (Plan, Vec<Gap>) {
    let mut coverage = Vec::new();
    let mut gaps = Vec::new();
    for part in parts {
        let key = key(&part.text);
        let named: Vec<&Entry> = entries
            .iter()
            .filter(|e| self::key(&e.part) == key)
            .collect();
        let place = named.iter().find_map(|e| {
            let place: Place = e.place.parse().ok()?;
            match place {
                Place::Item(at) if plan.item(at).is_none() => None,
                place => Some(place),
            }
        });
        match (place, named.first()) {
            (Some(place), _) => coverage.push(Covered {
                part: part.text.clone(),
                place,
            }),
            (None, None) => gaps.push(Gap::Left(part.text.clone())),
            (None, Some(entry)) => gaps.push(Gap::Nowhere {
                part: part.text.clone(),
                said: entry.place.trim().to_string(),
            }),
        }
    }
    for c in coverage.iter().filter(|c| c.place == Place::OutOfScope) {
        let key = key(&c.part);
        if !plan
            .out_of_scope
            .iter()
            .any(|o| self::key(o).contains(&key))
        {
            plan.out_of_scope.push(c.part.clone());
        }
    }
    plan.coverage = coverage;
    plan.not_covered = gaps.iter().map(|g| g.part().to_string()).collect();
    (plan, gaps)
}

#[cfg(test)]
mod tests;
