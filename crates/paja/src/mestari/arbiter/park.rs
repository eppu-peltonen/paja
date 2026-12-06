//! An escalation the arbiter answered but Mestari couldn't let the answer stand: the question
//! was technical (the arbiter could answer it), so it never goes to the person. The item waits
//! instead, with a note saying what stopped it, until a fix in Paja or someone queues it again.

use anyhow::Result;

use super::super::progress::progress;
use super::super::{clip, RunReport, Scene};
use super::Ruling;
use crate::ahjo;
use crate::jono::Status;
use crate::run::{Arbitrated, RulingVerdict};

/// The event for an answer Mestari overruled (`why`): the arbiter's answer, with no question,
/// since nobody was asked.
pub(super) fn overruled(base: Arbitrated, ruling: &Ruling, why: &str) -> Arbitrated {
    Arbitrated {
        verdict: RulingVerdict::Answer,
        answer: Some(clip(ruling.answer.trim())),
        reason: Some(clip(&ruling.reason)),
        overruled: Some(Some(why.to_string())),
        ..base
    }
}

/// Free the item's worktree and set it waiting, with [`note`] saying why. Nobody is asked: the
/// waiting label keeps factories off it, and `paja work set <n> queued` sends it on.
pub(super) fn wait(
    scene: &Scene,
    question: &str,
    ruling: &Ruling,
    why: &str,
    round: u32,
) -> Result<RunReport> {
    let Scene {
        home,
        repo,
        env,
        item,
        ..
    } = *scene;
    let note = note(item.number, question, ruling.answer.trim(), why);
    // The branch keeps the work; the worktree and its ports are freed, as for an escalation.
    let _ = ahjo::remove(home, &env.name, true);
    super::super::set_status(home, repo, item.number, Status::Waiting, Some(&note))?;
    super::super::publish::parked(home, repo, item);
    progress(&format!(
        "#{} waits: the arbiter answered a technical question, but {why}; nobody was asked, \
         and `paja work set {} queued` sends it on",
        item.number, item.number
    ));
    Ok(RunReport::Waiting {
        number: item.number,
        why: note,
        rounds: round,
    })
}

/// What the item waits for, for whoever reads the queue.
fn note(number: u64, question: &str, answer: &str, why: &str) -> String {
    format!(
        "Paja stopped on a technical question it couldn't settle on its own: the arbiter \
         answered it, but {why}. It isn't a product decision, so nobody was asked. Fix what \
         keeps the run stuck, then `paja work set {number} queued`.\n\nThe question: {}\n\nThe \
         arbiter's answer: {}",
        clip(question.trim()),
        clip(answer)
    )
}

#[cfg(test)]
mod tests {
    use super::note;

    #[test]
    fn the_note_says_why_and_how_to_go_on_without_asking_anyone() {
        let note = note(
            22,
            "Which router plugin?",
            "Pin it",
            "it already answered this once",
        );
        assert!(note.contains("it already answered this once"), "{note}");
        assert!(note.contains("nobody was asked"), "{note}");
        assert!(note.contains("paja work set 22 queued"), "{note}");
        assert!(
            note.contains("Which router plugin?") && note.contains("Pin it"),
            "{note}"
        );
    }
}
