//! `paja huolto status`, as the record replays it: each axis's open problems, with when each was
//! found and the unanswered proposal citing it, and the axis's last measures. Pure: no process,
//! file or clock.

use serde::Serialize;

use super::{Measured, Problem, Record, Standing};

/// How many of an axis's last measures `paja huolto status` shows.
pub(super) const MEASURES_SHOWN: usize = 20;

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

impl Record {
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
}
