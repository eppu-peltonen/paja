//! The record of the problems Huolto's runs find, kept in the event log, and the rules a run
//! updates it by. Pure: events in, each axis's problems and measures out; no process, file or
//! clock.
//!
//! A run's look lists every problem it finds, one entry per problem and place. Its compare step
//! says which entries are the same as a recorded problem and which open problems it checked are
//! gone; [`decide`] holds that answer to the record, and [`written`] turns what it decided into
//! events: `huolto.found` (`{repo, axis, id, class, locus, summary, rule, base}`, the id minted
//! here), `huolto.seen` and `huolto.gone` (`{repo, axis, id, base}`). The person closes a problem
//! by hand with `huolto.closed` (`{repo, axis, id, note}`); a later `huolto.seen` reopens it.
//! Each run's `huolto.ran` carries its [`Tally`].

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::events::Event;

/// An axis ran: `{repo, axis, base, findings: [{rule, title, paths, issue: {state, url |
/// error}}], model, steps}` and the run's [`Tally`] (with `too_big` when the look found the
/// axis too big to cover), or, when it gave no usable answer, `{repo, axis, base, failed: true,
/// model, steps}`. Read for when the axis is next due and for its measures.
pub const EV_HUOLTO_RAN: &str = "huolto.ran";
/// A problem a run found that the record didn't have.
const EV_FOUND: &str = "huolto.found";
/// An open or closed problem a run found again, or checked and found still there.
const EV_SEEN: &str = "huolto.seen";
/// An open problem a run's compare step checked and found no longer true.
const EV_GONE: &str = "huolto.gone";
/// A problem the person closed by hand, with why.
const EV_CLOSED: &str = "huolto.closed";

/// The class of the one entry a look returns when the axis's paths are too big to cover.
pub(in crate::mestari) const TOO_BIG: &str = "too-big";
/// How many of an axis's last measures `paja huolto status` shows.
const MEASURES_SHOWN: usize = 20;

/// One problem at one place, as a look lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    /// What kind of problem it is.
    pub class: String,
    /// Where: a file and line, or a function's name.
    pub locus: String,
    pub summary: String,
    /// The rule of the axis's standard it breaks.
    pub rule: String,
}

/// What a look found.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::mestari) enum Looked {
    /// The axis's paths were too big to cover honestly; the look listed nothing, and why.
    TooBig { why: String },
    /// Every problem it found, one per place.
    Listed(Vec<Listed>),
}

impl Looked {
    /// A look's list: too big when it has a [`TOO_BIG`] entry, whatever else it lists.
    pub(in crate::mestari) fn of(listed: Vec<Listed>) -> Looked {
        match listed.iter().find(|l| l.class == TOO_BIG) {
            Some(too_big) => Looked::TooBig {
                why: too_big.summary.clone(),
            },
            None => Looked::Listed(listed),
        }
    }
}

/// A recorded problem.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Problem {
    /// Paja's id for it, `<axis>-<n>`.
    pub id: String,
    #[serde(flatten)]
    pub listed: Listed,
    /// The default branch's commit it was first found at, and last seen at.
    pub found: String,
    pub seen: String,
}

/// Where a recorded problem stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    Open,
    /// Closed by the person; a run that finds it again reopens it.
    Closed,
    Gone,
}

/// The numbers a run's `huolto.ran` carries: the axis's measure (the count of problems the look
/// listed, or what its `measure command` printed; none when the axis was too big to look at and
/// counts findings) and how many problems were new, seen again and gone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tally {
    pub measure: Option<f64>,
    pub new: usize,
    pub seen: usize,
    pub gone: usize,
}

/// One run's measure, as `paja huolto status` shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Measured {
    /// The default branch's commit the run read.
    pub base: String,
    pub ts_ms: u64,
    #[serde(flatten)]
    pub tally: Tally,
}

/// One axis's open problems and its last measures, newest last.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AxisRecord {
    pub axis: String,
    pub open: Vec<Problem>,
    pub measures: Vec<Measured>,
}

/// `paja huolto status`: each axis the log has a record of, in the order it first appears.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HuoltoStatus {
    pub repo: String,
    pub axes: Vec<AxisRecord>,
}

/// A problem the person closed by hand: the `huolto.closed` event's payload.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Closed {
    pub repo: String,
    pub axis: String,
    pub id: String,
    pub note: String,
}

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

/// What a run's compare step decided, held to the record.
#[derive(Debug, Clone, PartialEq, Default)]
pub(in crate::mestari) struct Decided {
    /// The entries no recorded problem is.
    pub(in crate::mestari) new: Vec<Listed>,
    /// The problems found again or still there.
    pub(in crate::mestari) seen: Vec<String>,
    pub(in crate::mestari) gone: Vec<String>,
}

impl Decided {
    /// Every entry of `listed` new: a run with nothing recorded to compare against.
    pub(in crate::mestari) fn all_new(listed: Vec<Listed>) -> Decided {
        Decided {
            new: listed,
            ..Decided::default()
        }
    }

    /// The run's [`Tally`], with its `measure`.
    pub(in crate::mestari) fn tally(&self, measure: Option<f64>) -> Tally {
        Tally {
            measure,
            new: self.new.len(),
            seen: self.seen.len(),
            gone: self.gone.len(),
        }
    }
}

/// One repository's record, replayed from the log.
#[derive(Debug, Default)]
pub(in crate::mestari) struct Record {
    repo: String,
    /// Each problem with its axis and standing, in the order found.
    problems: Vec<(String, Problem, Standing)>,
    /// Each run's measure, oldest first, with its axis.
    measures: Vec<(String, Measured)>,
    /// The axes in the order they first appear.
    axes: Vec<String>,
}

/// The fields a problem's events share.
#[derive(Deserialize)]
struct Of {
    repo: String,
    axis: String,
    id: String,
    #[serde(default)]
    base: Option<String>,
}

#[derive(Deserialize)]
struct Found {
    #[serde(flatten)]
    of: Of,
    #[serde(flatten)]
    listed: Listed,
}

#[derive(Deserialize)]
struct Ran {
    repo: String,
    axis: Option<String>,
    #[serde(default)]
    base: String,
    #[serde(default)]
    failed: bool,
    #[serde(default)]
    measure: Option<f64>,
    /// Missing on a run from before the record was kept.
    new: Option<usize>,
    #[serde(default)]
    seen: usize,
    #[serde(default)]
    gone: usize,
}

/// `repo`'s record in `events`.
pub(in crate::mestari) fn replay(events: &[Event], repo: &str) -> Record {
    let mut record = Record {
        repo: repo.to_string(),
        ..Record::default()
    };
    for event in events {
        record.apply(event);
    }
    record
}

impl Record {
    fn apply(&mut self, event: &Event) {
        match event.kind.as_str() {
            EV_FOUND => {
                let Ok(found) = Found::deserialize(&event.data) else {
                    return;
                };
                if found.of.repo != self.repo {
                    return;
                }
                let base = found.of.base.unwrap_or_default();
                let problem = Problem {
                    id: found.of.id,
                    listed: found.listed,
                    found: base.clone(),
                    seen: base,
                };
                self.note_axis(&found.of.axis);
                self.problems.push((found.of.axis, problem, Standing::Open));
            }
            EV_SEEN | EV_GONE | EV_CLOSED => self.mark(event),
            EV_HUOLTO_RAN => self.ran(event),
            _ => {}
        }
    }

    /// A problem seen again, gone or closed.
    fn mark(&mut self, event: &Event) {
        let Ok(of) = Of::deserialize(&event.data) else {
            return;
        };
        if of.repo != self.repo {
            return;
        }
        let found = self
            .problems
            .iter_mut()
            .find(|(axis, p, _)| *axis == of.axis && p.id == of.id);
        let Some((_, problem, standing)) = found else {
            return;
        };
        *standing = match event.kind.as_str() {
            EV_SEEN => Standing::Open,
            EV_GONE => Standing::Gone,
            _ => Standing::Closed,
        };
        if let (Some(base), true) = (of.base, event.kind == EV_SEEN) {
            problem.seen = base;
        }
    }

    /// A run's measure, when it is one of this repository's that finished with a tally.
    fn ran(&mut self, event: &Event) {
        let Ok(ran) = Ran::deserialize(&event.data) else {
            return;
        };
        let (Some(axis), Some(new), false) = (ran.axis, ran.new, ran.failed) else {
            return;
        };
        if ran.repo != self.repo {
            return;
        }
        self.note_axis(&axis);
        let tally = Tally {
            measure: ran.measure,
            new,
            seen: ran.seen,
            gone: ran.gone,
        };
        let measured = Measured {
            base: ran.base,
            ts_ms: event.ts_ms,
            tally,
        };
        self.measures.push((axis, measured));
    }

    fn note_axis(&mut self, axis: &str) {
        if !self.axes.iter().any(|a| a == axis) {
            self.axes.push(axis.to_string());
        }
    }

    /// The problems of `axis` that stand as `standing`, in the order found.
    fn of(&self, axis: &str, standing: Standing) -> Vec<&Problem> {
        self.problems
            .iter()
            .filter(|(a, _, s)| a == axis && *s == standing)
            .map(|(_, p, _)| p)
            .collect()
    }

    /// The open problems of `axis`, in the order found.
    pub(in crate::mestari) fn open(&self, axis: &str) -> Vec<&Problem> {
        self.of(axis, Standing::Open)
    }

    /// The problems of `axis` the person closed by hand.
    pub(in crate::mestari) fn closed(&self, axis: &str) -> Vec<&Problem> {
        self.of(axis, Standing::Closed)
    }

    /// Each axis's open problems and last measures; only `axis` when one is given, empty when
    /// the log has no record of it.
    pub(in crate::mestari) fn status(&self, axis: Option<&str>) -> HuoltoStatus {
        let axes: Vec<&str> = match axis {
            Some(axis) => vec![axis],
            None => self.axes.iter().map(String::as_str).collect(),
        };
        let axes = axes
            .into_iter()
            .map(|axis| {
                let measures: Vec<Measured> = self
                    .measures
                    .iter()
                    .filter(|(a, _)| a == axis)
                    .map(|(_, m)| m.clone())
                    .collect();
                let skip = measures.len().saturating_sub(MEASURES_SHOWN);
                AxisRecord {
                    axis: axis.to_string(),
                    open: self.open(axis).into_iter().cloned().collect(),
                    measures: measures.into_iter().skip(skip).collect(),
                }
            })
            .collect();
        HuoltoStatus {
            repo: self.repo.clone(),
            axes,
        }
    }

    /// The `huolto.closed` event that closes the open problem `id` with the person's `note`, or
    /// why it can't.
    pub(in crate::mestari) fn close(
        &self,
        id: &str,
        note: &str,
    ) -> Result<(&'static str, Closed), String> {
        let note = note.trim();
        if note.is_empty() {
            return Err(format!(
                "closing `{id}` needs a note saying why; run `paja huolto close {id} --note \
                 <why>`"
            ));
        }
        let repo = &self.repo;
        let Some((axis, _, standing)) = self.problems.iter().find(|(_, p, _)| p.id == id) else {
            return Err(format!(
                "{repo} has no Huolto problem `{id}`; `paja huolto status` lists the open ones"
            ));
        };
        let how = match standing {
            Standing::Open => None,
            Standing::Gone => Some("gone"),
            Standing::Closed => Some("closed"),
        };
        if let Some(how) = how {
            return Err(format!(
                "Huolto problem `{id}` of {repo} is {how} already; `paja huolto status` lists \
                 the open ones"
            ));
        }
        let closed = Closed {
            repo: repo.clone(),
            axis: axis.clone(),
            id: id.to_string(),
            note: note.to_string(),
        };
        Ok((EV_CLOSED, closed))
    }

    /// The number the next problem found along `axis` gets.
    fn next_number(&self, axis: &str) -> usize {
        self.problems.iter().filter(|(a, _, _)| a == axis).count() + 1
    }
}

/// Hold the compare step's answer to the record: every id it names is a problem of `axis` (an
/// entry may be the same as one the person closed; only an open one is checked), every entry it
/// names is on the `listed`, and nothing is named twice. What it decided, or why it is refused.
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
    let new = (1..=listed.len())
        .filter(|n| !entries.contains(n))
        .map(|n| listed[n - 1].clone())
        .collect();
    Ok(Decided { new, seen, gone })
}

/// Where a run's events go: its repository, axis and the default branch's commit it read.
pub(in crate::mestari) struct At<'a> {
    pub(in crate::mestari) repo: &'a str,
    pub(in crate::mestari) axis: &'a str,
    pub(in crate::mestari) base: &'a str,
}

/// The events that record what a run `decided`, in order, each new problem given the next id
/// of the axis in `record`.
pub(in crate::mestari) fn written(
    record: &Record,
    at: &At,
    decided: &Decided,
) -> Vec<(&'static str, Value)> {
    let At { repo, axis, base } = at;
    let first = record.next_number(axis);
    let found = decided.new.iter().enumerate().map(|(i, l)| {
        let id = format!("{axis}-{}", first + i);
        let data = json!({
            "repo": repo, "axis": axis, "id": id, "class": l.class, "locus": l.locus,
            "summary": l.summary, "rule": l.rule, "base": base,
        });
        (EV_FOUND, data)
    });
    let marked = |kind: &'static str, ids: &[String]| -> Vec<(&'static str, Value)> {
        ids.iter()
            .map(|id| {
                (
                    kind,
                    json!({"repo": repo, "axis": axis, "id": id, "base": base}),
                )
            })
            .collect()
    };
    found
        .chain(marked(EV_SEEN, &decided.seen))
        .chain(marked(EV_GONE, &decided.gone))
        .collect()
}

#[cfg(test)]
mod tests;
