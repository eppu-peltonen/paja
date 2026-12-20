//! A reviewer's verdict, recorded twice: as a `run.reviewed` event in the log, and as Leima keeps
//! a verdict, in the git directory the item's worktree shares with the repository
//! ([`leima::review::record`]), so `leima status` and `leima land` judge a change the factory
//! built as they judge one a person's harness reviewed. Mestari started the reviewer read-only
//! under its own hook, so it records the verdict itself (no ticket), as [`Recorder::Mestari`].

use anyhow::Result;
use leima::review::{Recorder, Said};
use leima::ticket::Harness;

use super::{progress, Review, Scene};
use crate::run::{ReviewVerdict, RunEvent, StepUsage};

/// What the reviewer of a round's review read, and the session that read it.
pub(super) struct Read<'a> {
    /// The commit the checks passed at, which the reviewer judged.
    pub(super) checked: &'a str,
    pub(super) used: &'a StepUsage,
}

/// Record reviewer `reviewer`'s `review` of round `round` as soon as it is in, so someone
/// following the run sees which reviews of the round are still out. The event is the run's own record and
/// must be kept; Leima's copy is for landing through Leima, so a failure to keep it is said and
/// the round goes on.
pub(super) fn record_reviewed(
    scene: &Scene,
    (round, reviewer): (u32, u32),
    review: &Review,
    read: &Read,
) -> Result<()> {
    let reviewed = crate::run::Reviewed {
        repo: Some(scene.item.repo.clone()),
        number: scene.item.number,
        round,
        reviewer: Some(reviewer),
        verdict: review.verdict.clone(),
    };
    RunEvent::Reviewed(reviewed).record(scene.home)?;
    let (Some(said), Some(session)) = (said(review), read.used.session_id.clone()) else {
        return Ok(());
    };
    let verdict = leima::review::Verdict {
        commit: read.checked.to_string(),
        session,
        harness: Harness::ClaudeCode,
        maker: Harness::ClaudeCode.maker(),
        said,
        at: crate::events::now_ms() / 1000,
        by: Recorder::Mestari,
    };
    let kept = leima::git::common_dir(&scene.env.path)
        .and_then(|common| leima::review::record(&common, &verdict));
    if let Err(err) = kept {
        progress(&format!(
            "reviewer {reviewer}'s verdict was not kept for `leima status` ({err:#}); `paja run` \
             goes on, and `leima land` will ask for a review of this commit"
        ));
    }
    Ok(())
}

/// What a review says of the commit, as Leima keeps it: an approval, or the changes it asks
/// for. A question for the person (or a word outside the schema) is no verdict on the commit.
fn said(review: &Review) -> Option<Said> {
    match &review.verdict {
        ReviewVerdict::Land => Some(Said::Approve),
        ReviewVerdict::Changes => {
            let what = if review.comments.trim().is_empty() {
                review.summary.clone()
            } else {
                review.comments.clone()
            };
            Some(Said::Changes { what })
        }
        ReviewVerdict::Escalate | ReviewVerdict::Unknown(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use leima::review::Said;

    use super::said;
    use crate::mestari::Review;
    use crate::run::ReviewVerdict;

    fn review(verdict: ReviewVerdict, comments: &str) -> Review {
        Review {
            verdict,
            summary: "It drops a line.".into(),
            comments: comments.into(),
            question: String::new(),
            follow_ups: Vec::new(),
            problems: Vec::new(),
        }
    }

    #[test]
    fn a_review_is_kept_as_an_approval_or_the_changes_it_asks_for() {
        assert_eq!(said(&review(ReviewVerdict::Land, "")), Some(Said::Approve));
        let changes = said(&review(ReviewVerdict::Changes, "Keep the last line."));
        assert_eq!(
            changes,
            Some(Said::Changes {
                what: "Keep the last line.".into()
            })
        );
        let bare = said(&review(ReviewVerdict::Changes, " "));
        assert_eq!(
            bare,
            Some(Said::Changes {
                what: "It drops a line.".into()
            })
        );
        assert_eq!(said(&review(ReviewVerdict::Escalate, "")), None);
    }
}
