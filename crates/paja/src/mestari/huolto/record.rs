//! The record of the problems Huolto's runs find, kept in the event log, and the rules a run
//! updates it by. Pure: events in, each axis's problems and measures out; no process, file or
//! clock.
//!
//! A run's look lists every problem it finds, one entry per problem and place. Its compare step
//! says which entries are the same as a recorded problem and which open problems it checked are
//! gone; [`decide`] (`compared.rs`) holds that answer to the record, and [`written`] turns what it decided into
//! events: `huolto.found` (`{repo, axis, id, class, locus, summary, rule, base}`, the id minted
//! here), `huolto.seen` (`{repo, axis, id, base, regressed}`) and `huolto.gone` (`{repo, axis,
//! id, base}`). The person closes a problem by hand with `huolto.closed` (`{repo, axis, id,
//! note}`); a later `huolto.seen` reopens it. Each run's `huolto.ran` carries its [`Tally`] and
//! its proposals, each with what it cites (`cites.rs`). A problem cited by a declined proposal
//! isn't proposed again; one whose proposal's item landed is checked by the axis's next run,
//! which is due at once, and recorded regressed when it is still there.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::events::Event;

pub(in crate::mestari) mod cites;
pub(in crate::mestari) mod compared;
use cites::{Answered, Filed, Pending};
pub(in crate::mestari) use compared::{decide, Compared};

/// An axis ran: `{repo, axis, base, proposals: [{kind, title, problems, number, issue: {state,
/// url | error}}], model, steps}` and the run's [`Tally`] (with `too_big` when the look found
/// the axis too big to cover, and `refused` when Paja refused any proposal), or, when it gave no
/// usable answer, `{repo, axis, base, failed: true, model, steps}`. Runs from before proposals
/// carry `findings` instead. Read for when the axis is next due, its measures and its proposals.
pub const EV_HUOLTO_RAN: &str = "huolto.ran";
/// A problem a run found that the record didn't have.
const EV_FOUND: &str = "huolto.found";
/// An open or closed problem a run found again, or checked and found still there; `regressed`
/// when a proposal citing it landed since the axis's last run.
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
    /// Still there after a change that should have fixed it landed; shown first.
    pub regressed: bool,
}

/// Where a recorded problem stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    Open,
    /// Closed by the person; a run that finds it again reopens it.
    Closed,
    Gone,
}

/// Where a recorded problem stands with the proposals that cite it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cited {
    /// No answered proposal holds it back: it may be proposed.
    Free,
    /// A proposal citing it was declined: never proposed again.
    Declined,
    /// A proposal citing it landed, in the event numbered so; the axis's next run checks it.
    FixLanded(u64),
}

/// A recorded problem with its axis and where it stands.
#[derive(Debug)]
struct Entry {
    axis: String,
    problem: Problem,
    /// When it was first found.
    found_ms: u64,
    standing: Standing,
    cited: Cited,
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

/// An open problem as `paja huolto status` shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OpenProblem {
    #[serde(flatten)]
    pub problem: Problem,
    /// When it was first found.
    pub found_ms: u64,
    /// The `Huolto:` issue of a proposal the person hasn't answered yet that cites it.
    pub issue: Option<u64>,
}

/// One axis's open problems, regressed ones first, and its last measures, newest last.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AxisRecord {
    pub axis: String,
    pub open: Vec<OpenProblem>,
    pub measures: Vec<Measured>,
}

/// `paja huolto status`: each axis the default branch declares, then each other one the log has
/// a record of, in the order it first appears.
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
    /// Each problem, in the order found.
    problems: Vec<Entry>,
    /// Each run's measure, oldest first, with its axis.
    measures: Vec<(String, Measured)>,
    /// The axes in the order they first appear.
    axes: Vec<String>,
    /// The filed proposals the person hasn't answered.
    filed: Filed,
}

/// The fields a problem's events share.
#[derive(Deserialize)]
struct Of {
    repo: String,
    axis: String,
    id: String,
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    regressed: bool,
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
                    regressed: false,
                };
                self.note_axis(&found.of.axis);
                self.problems.push(Entry {
                    axis: found.of.axis,
                    problem,
                    found_ms: event.ts_ms,
                    standing: Standing::Open,
                    cited: Cited::Free,
                });
            }
            EV_SEEN | EV_GONE | EV_CLOSED => self.mark(event),
            EV_HUOLTO_RAN => self.ran(event),
            _ => {}
        }
        if let Some(answered) = self.filed.apply(&self.repo, event) {
            self.answered(answered, event.seq);
        }
    }

    /// The problem `id` of `axis`.
    fn entry(&mut self, axis: &str, id: &str) -> Option<&mut Entry> {
        let mut entries = self.problems.iter_mut();
        entries.find(|e| e.axis == axis && e.problem.id == id)
    }

    /// A problem seen again, gone or closed.
    fn mark(&mut self, event: &Event) {
        let Ok(of) = Of::deserialize(&event.data) else {
            return;
        };
        if of.repo != self.repo {
            return;
        }
        let Some(entry) = self.entry(&of.axis, &of.id) else {
            return;
        };
        entry.standing = match event.kind.as_str() {
            EV_SEEN => Standing::Open,
            EV_GONE => Standing::Gone,
            _ => Standing::Closed,
        };
        match event.kind.as_str() {
            EV_SEEN if of.regressed => {
                entry.problem.regressed = true;
                entry.cited = Cited::Free;
            }
            EV_GONE => {
                entry.problem.regressed = false;
                entry.cited = Cited::Free;
            }
            _ => {}
        }
        if let (Some(base), true) = (of.base, event.kind == EV_SEEN) {
            entry.problem.seen = base;
        }
    }

    /// The problems a proposal the person `answered` cites, marked declined or, by the event
    /// numbered `seq`, with their fix landed.
    fn answered(&mut self, answered: Answered, seq: u64) {
        let (axis, ids, cited) = match answered {
            Answered::Declined { axis, ids } => (axis, ids, Cited::Declined),
            Answered::Landed { axis, ids } => (axis, ids, Cited::FixLanded(seq)),
        };
        for id in &ids {
            if let Some(entry) = self.entry(&axis, id) {
                entry.cited = cited;
            }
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
        // This run was the check a landed fix was owed: what it saw or found gone is applied
        // already, since `huolto.seen` and `huolto.gone` come before `huolto.ran`.
        for entry in self.problems.iter_mut().filter(|e| e.axis == axis) {
            if matches!(entry.cited, Cited::FixLanded(seq) if seq < event.seq) {
                entry.cited = Cited::Free;
            }
        }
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

    /// The entries of `axis` that stand as `standing`, regressed ones first, else in the order
    /// found.
    fn of(&self, axis: &str, standing: Standing) -> Vec<&Entry> {
        let mut of: Vec<&Entry> = self
            .problems
            .iter()
            .filter(|e| e.axis == axis && e.standing == standing)
            .collect();
        of.sort_by_key(|e| !e.problem.regressed);
        of
    }

    /// The open problems of `axis`, regressed ones first, else in the order found.
    pub(in crate::mestari) fn open(&self, axis: &str) -> Vec<&Problem> {
        let open = self.of(axis, Standing::Open).into_iter();
        open.map(|e| &e.problem).collect()
    }

    /// The open problems of `axis` a proposal may cite: none whose proposal was declined or
    /// whose fix landed and isn't checked yet, nor any of `cited`, the ids open issues cite.
    pub(in crate::mestari) fn proposable(
        &self,
        axis: &str,
        cited: &HashSet<String>,
    ) -> Vec<&Problem> {
        let open = self.of(axis, Standing::Open).into_iter();
        open.filter(|e| e.cited == Cited::Free && !cited.contains(&e.problem.id))
            .map(|e| &e.problem)
            .collect()
    }

    /// The open problems of `axis` a landed change should have fixed, which its next run checks.
    pub(in crate::mestari) fn fixed(&self, axis: &str) -> Vec<&Problem> {
        let open = self.of(axis, Standing::Open).into_iter();
        open.filter(|e| matches!(e.cited, Cited::FixLanded(_)))
            .map(|e| &e.problem)
            .collect()
    }

    /// Whether a change citing a problem of `axis` landed after the event numbered `since`.
    pub(in crate::mestari) fn fix_landed_after(&self, axis: &str, since: u64) -> bool {
        let mut entries = self.problems.iter().filter(|e| e.axis == axis);
        entries.any(|e| matches!(e.cited, Cited::FixLanded(seq) if seq > since))
    }

    /// The proposals of `axis` filed as issues the person hasn't answered, oldest first.
    pub(in crate::mestari) fn pending(&self, axis: &str) -> Vec<&Pending> {
        self.filed.pending(axis)
    }

    /// The problems of `axis` the person closed by hand.
    pub(in crate::mestari) fn closed(&self, axis: &str) -> Vec<&Problem> {
        let closed = self.of(axis, Standing::Closed).into_iter();
        closed.map(|e| &e.problem).collect()
    }

    /// Each axis's open problems and last measures: only `axis` when one is given, else each
    /// of `declared` (the default branch's axes) and then every other axis with a record. An
    /// axis the log has no record of has none.
    pub(in crate::mestari) fn status(
        &self,
        axis: Option<&str>,
        declared: &[String],
    ) -> HuoltoStatus {
        let mut axes: Vec<&str> = match axis {
            Some(axis) => vec![axis],
            None => declared.iter().map(String::as_str).collect(),
        };
        if axis.is_none() {
            let recorded = self.axes.iter().filter(|a| !declared.contains(a));
            axes.extend(recorded.map(String::as_str));
        }
        HuoltoStatus {
            repo: self.repo.clone(),
            axes: axes
                .into_iter()
                .map(|axis| self.axis_record(axis))
                .collect(),
        }
    }

    /// `axis`'s open problems, each with the pending proposal citing it, and its last measures.
    fn axis_record(&self, axis: &str) -> AxisRecord {
        let measures: Vec<Measured> = self
            .measures
            .iter()
            .filter(|(a, _)| a == axis)
            .map(|(_, m)| m.clone())
            .collect();
        let skip = measures.len().saturating_sub(MEASURES_SHOWN);
        let pending = self.pending(axis);
        let open = self.of(axis, Standing::Open).into_iter().map(|e| {
            let citing = pending.iter().find(|p| p.ids.contains(&e.problem.id));
            OpenProblem {
                problem: e.problem.clone(),
                found_ms: e.found_ms,
                issue: citing.map(|p| p.number),
            }
        });
        AxisRecord {
            axis: axis.to_string(),
            open: open.collect(),
            measures: measures.into_iter().skip(skip).collect(),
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
        let Some(Entry { axis, standing, .. }) = self.problems.iter().find(|e| e.problem.id == id)
        else {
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
        self.problems.iter().filter(|e| e.axis == axis).count() + 1
    }
}

/// Where a run's events go: its repository, axis and the default branch's commit it read.
pub(in crate::mestari) struct At<'a> {
    pub(in crate::mestari) repo: &'a str,
    pub(in crate::mestari) axis: &'a str,
    pub(in crate::mestari) base: &'a str,
}

/// The events that record what a run `decided`, in order, each new problem given the next id
/// of the axis in `record`. A problem seen again after a change citing it landed is regressed.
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
    let fixed: HashSet<&str> = record.fixed(axis).iter().map(|p| p.id.as_str()).collect();
    let seen = decided.seen.iter().map(|id| {
        let regressed = fixed.contains(id.as_str());
        let data =
            json!({"repo": repo, "axis": axis, "id": id, "base": base, "regressed": regressed});
        (EV_SEEN, data)
    });
    let gone = decided.gone.iter().map(|id| {
        (
            EV_GONE,
            json!({"repo": repo, "axis": axis, "id": id, "base": base}),
        )
    });
    found.chain(seen).chain(gone).collect()
}

#[cfg(test)]
mod tests;
