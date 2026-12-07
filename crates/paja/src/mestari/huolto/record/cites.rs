//! What Huolto's proposals cite, replayed from the log: each proposal a run filed as an issue
//! with the ids of the problems it answers (each of a `huolto.ran`'s `proposals` carries its
//! [`Cites`]), and how the person answered it. A proposal they closed with no work label is
//! declined, recorded as `huolto.declined` (`{repo, axis, number, ids}`); one whose item landed
//! (`run.landed`) leaves its problems for the axis's next run to check. Pure: no process, file
//! or clock.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::EV_HUOLTO_RAN;
use crate::events::Event;
use crate::run::{RunEvent, EV_LANDED};

/// The person closed a proposal's issue without the work label: `{repo, axis, number, ids}`.
const EV_DECLINED: &str = "huolto.declined";

/// What a proposal cites, as each of a `huolto.ran`'s `proposals` carries it: the number of the
/// issue it was filed as, when this run filed it, and the ids of the problems it answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::mestari) struct Cites {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::mestari) number: Option<u64>,
    #[serde(default)]
    pub(in crate::mestari) problems: Vec<String>,
}

/// A filed proposal the person hasn't answered yet: its issue's number and the ids it cites.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::mestari) struct Pending {
    pub(in crate::mestari) number: u64,
    pub(in crate::mestari) ids: Vec<String>,
}

/// How the person answered a proposal of `axis` that cites `ids`.
pub(super) enum Answered {
    Declined {
        axis: String,
        ids: Vec<String>,
    },
    /// Its item landed.
    Landed {
        axis: String,
        ids: Vec<String>,
    },
}

#[derive(Deserialize)]
struct Ran {
    repo: String,
    axis: Option<String>,
    #[serde(default)]
    proposals: Vec<Cites>,
}

#[derive(Deserialize)]
struct Declined {
    repo: String,
    axis: String,
    number: u64,
    ids: Vec<String>,
}

/// One repository's filed proposals the person hasn't answered, each with its axis.
#[derive(Debug, Default)]
pub(super) struct Filed {
    pending: Vec<(String, Pending)>,
}

impl Filed {
    /// Take in `event` of `repo`'s log; how a proposal was answered, when it says.
    pub(super) fn apply(&mut self, repo: &str, event: &Event) -> Option<Answered> {
        match event.kind.as_str() {
            EV_HUOLTO_RAN => {
                let ran = Ran::deserialize(&event.data).ok()?;
                let axis = ran.axis.filter(|_| ran.repo == repo)?;
                for cites in ran.proposals {
                    if let (Some(number), false) = (cites.number, cites.problems.is_empty()) {
                        let ids = cites.problems;
                        self.pending.push((axis.clone(), Pending { number, ids }));
                    }
                }
                None
            }
            EV_DECLINED => {
                let declined = Declined::deserialize(&event.data).ok()?;
                if declined.repo != repo {
                    return None;
                }
                self.take(declined.number);
                Some(Answered::Declined {
                    axis: declined.axis,
                    ids: declined.ids,
                })
            }
            EV_LANDED => {
                let Some(RunEvent::Landed(landed)) = RunEvent::read(event) else {
                    return None;
                };
                if landed.repo.as_deref() != Some(repo) {
                    return None;
                }
                let (axis, pending) = self.take(landed.number)?;
                Some(Answered::Landed {
                    axis,
                    ids: pending.ids,
                })
            }
            _ => None,
        }
    }

    /// The proposal filed as issue `number`, no longer pending.
    fn take(&mut self, number: u64) -> Option<(String, Pending)> {
        let at = self.pending.iter().position(|(_, p)| p.number == number)?;
        Some(self.pending.remove(at))
    }

    /// The proposals of `axis` the person hasn't answered, oldest first.
    pub(super) fn pending(&self, axis: &str) -> Vec<&Pending> {
        self.pending
            .iter()
            .filter(|(a, _)| a == axis)
            .map(|(_, p)| p)
            .collect()
    }
}

/// The `huolto.declined` event of `repo`'s proposal of `axis`, `declined`.
pub(in crate::mestari) fn declined(
    repo: &str,
    axis: &str,
    declined: &Pending,
) -> (&'static str, Value) {
    let data = json!({"repo": repo, "axis": axis, "number": declined.number, "ids": declined.ids});
    (EV_DECLINED, data)
}
