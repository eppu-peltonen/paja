//! The compare step's answer, and the rules Paja holds it to against the record before any of
//! it is written. Pure: the record and the answer in, what it decided or why it is refused out.

use std::collections::HashSet;

use serde::Deserialize;

use super::{Decided, Listed, Record};

/// The compare step's answer, as its schema (`compare.rs`) shapes it.
#[derive(Debug, Clone, Deserialize)]
pub(in crate::mestari) struct Compared {
    /// The listed entries that are a recorded problem.
    pub(in crate::mestari) same: Vec<Same>,
    /// The open problems no entry is, which it checked.
    pub(in crate::mestari) checked: Vec<Checked>,
}

/// A listed entry, by its number from 1, that is the recorded problem `id`.
#[derive(Debug, Clone, Deserialize)]
pub(in crate::mestari) struct Same {
    pub(in crate::mestari) entry: usize,
    pub(in crate::mestari) id: String,
}

/// An open problem the compare step checked, and what it found.
#[derive(Debug, Clone, Deserialize)]
pub(in crate::mestari) struct Checked {
    pub(in crate::mestari) id: String,
    pub(in crate::mestari) verdict: Verdict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(in crate::mestari) enum Verdict {
    Gone,
    StillThere,
}

/// Hold the compare step's answer to the record: every id it names is a problem of `axis` (an
/// entry may be the same as one the person closed; only an open one is checked), every entry it
/// names is on the `listed`, nothing is named twice, and every problem a landed change should
/// have fixed is matched or checked. What it decided, or why it is refused.
pub(in crate::mestari) fn decide(
    record: &Record,
    axis: &str,
    listed: &[Listed],
    compared: &Compared,
) -> Result<Decided, String> {
    let open: HashSet<&str> = record.open(axis).iter().map(|p| p.id.as_str()).collect();
    let closed: HashSet<&str> = record.closed(axis).iter().map(|p| p.id.as_str()).collect();
    let mut ids = HashSet::new();
    let mut entries = HashSet::new();
    let mut seen = Vec::new();
    for same in &compared.same {
        if same.entry == 0 || same.entry > listed.len() {
            return Err(format!(
                "entry {} is not on the list, whose entries are 1 to {}",
                same.entry,
                listed.len()
            ));
        }
        if !entries.insert(same.entry) {
            return Err(format!("entry {} is named twice", same.entry));
        }
        let id = same.id.as_str();
        if !open.contains(id) && !closed.contains(id) {
            return Err(format!(
                "`{id}` is no recorded problem of the `{axis}` axis"
            ));
        }
        if !ids.insert(id) {
            return Err(format!("`{id}` is named twice"));
        }
        seen.push(same.id.clone());
    }
    let mut gone = Vec::new();
    for checked in &compared.checked {
        let id = checked.id.as_str();
        if !open.contains(id) {
            return Err(format!("`{id}` is no open problem of the `{axis}` axis"));
        }
        if !ids.insert(id) {
            return Err(format!("`{id}` is named twice"));
        }
        match checked.verdict {
            Verdict::Gone => gone.push(checked.id.clone()),
            Verdict::StillThere => seen.push(checked.id.clone()),
        }
    }
    if let Some(id) = record
        .fixed(axis)
        .iter()
        .map(|p| p.id.as_str())
        .find(|id| !ids.contains(id))
    {
        return Err(format!(
            "`{id}` should have been fixed by a change that landed; check it at its place, or \
             name the entry that is the same as it"
        ));
    }
    let new = (1..=listed.len())
        .filter(|n| !entries.contains(n))
        .map(|n| listed[n - 1].clone())
        .collect();
    Ok(Decided { new, seen, gone })
}
