//! The queue as a fold over the log's facts: [`Queue::after`] takes the queue so far and one
//! [`Placed`] fact and gives the queue after it. It reads no file and starts nothing; replaying
//! the log is folding every fact into [`Queue::default`] and calling [`Queue::finish`].

use std::collections::{BTreeMap, BTreeSet};

use super::events::{
    Answered, ClaimSeen, Closed, Discussed, Fact, Listed, Placed, Reopened, StatusChange, Step,
    Steps, Waiting, WorkEvent,
};
use super::{dependencies, Claim, Key, Status, Talk, Usage, WorkItem};

/// The queue as the facts so far leave it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Queue {
    pub items: BTreeMap<Key, WorkItem>,
    /// Follow-ups whose last close came from `follow-ups = off`, not from GitHub.
    pub hidden: BTreeSet<Key>,
    /// The items a sync recorded a `work.waiting` for: it judged their dependencies.
    pub judged: BTreeSet<Key>,
}

impl Queue {
    /// The queue after `fact`.
    pub fn after(mut self, fact: &Placed) -> Queue {
        let key = |number: u64| (fact.repo.clone(), number);
        match &fact.fact {
            Fact::Work(WorkEvent::Imported(listed)) => {
                let item = imported(&fact.repo, listed);
                self.items.insert(key(item.number), item);
            }
            Fact::Work(WorkEvent::Changed(listed)) => {
                self.changed(key(listed.issue.number), listed)
            }
            Fact::Work(WorkEvent::Closed(closed)) => self.closed(key(closed.number), closed),
            Fact::Work(WorkEvent::Reopened(reopened)) => {
                self.reopened(key(reopened.number), reopened);
            }
            Fact::Work(WorkEvent::Status(change)) => self.status(key(change.number), change),
            Fact::Work(WorkEvent::Answered(answered)) => {
                self.answered(key(answered.number), answered);
            }
            Fact::Work(WorkEvent::Waiting(waiting)) => self.waiting(key(waiting.number), waiting),
            Fact::Work(WorkEvent::Claim(seen)) => self.claim(key(seen.number), seen),
            Fact::Work(WorkEvent::Discussed(talk)) => {
                self.discussed(key(talk.number), talk);
                self.spent(key(talk.number), fact.seq, &talk.talked.steps);
            }
            Fact::Spent(spent) => self.spent(key(spent.number), fact.seq, &spent.steps),
            // No state is derived from these.
            Fact::Work(WorkEvent::Synced(_) | WorkEvent::Checkout(_) | WorkEvent::Drafted(_)) => {}
        }
        self
    }

    /// The queue with what the log never recorded filled in: an item no sync has judged yet
    /// (imported before Jono read dependencies) waits on every dependency its body names, so a
    /// claim before the next sync can't start it too early.
    pub fn finish(mut self) -> Queue {
        for (key, item) in &mut self.items {
            if !self.judged.contains(key) {
                item.waiting_on = dependencies(item.number, &item.body);
            }
        }
        self
    }

    fn changed(&mut self, key: Key, listed: &Listed) {
        if let Some(item) = self.items.get_mut(&key) {
            item.title.clone_from(&listed.issue.title);
            item.body.clone_from(&listed.issue.body);
            item.url.clone_from(&listed.issue.url);
            item.priority = listed.issue.priority;
        }
    }

    fn closed(&mut self, key: Key, closed: &Closed) {
        let Some(item) = self.items.get_mut(&key) else {
            return;
        };
        item.open = false;
        if closed.follow_ups_off {
            self.hidden.insert(key);
        } else {
            self.hidden.remove(&key);
        }
    }

    fn reopened(&mut self, key: Key, reopened: &Reopened) {
        let Some(item) = self.items.get_mut(&key) else {
            return;
        };
        item.open = true;
        // A landed issue opened again (say after a revert) needs work again, but not a
        // follow-up that only comes back because follow-ups are on again.
        let back_from_rules = self.hidden.remove(&key) && !reopened.reopened_on_github;
        if item.status == Status::Landed && !back_from_rules {
            item.status = Status::Queued;
            item.note = None;
            item.brief = None;
            item.talk.clear();
        }
    }

    fn status(&mut self, key: Key, change: &StatusChange) {
        if let Some(item) = self.items.get_mut(&key) {
            item.status = change.status;
            item.note.clone_from(&change.note);
            item.brief.clone_from(&change.brief);
            // A talk belongs to the escalation it was about.
            item.talk.clear();
        }
    }

    fn answered(&mut self, key: Key, answered: &Answered) {
        if let Some(item) = self.items.get_mut(&key) {
            item.answers.push(answered.answer.clone());
        }
    }

    fn waiting(&mut self, key: Key, waiting: &Waiting) {
        if let Some(item) = self.items.get_mut(&key) {
            item.waiting_on.clone_from(&waiting.on);
            item.waiting_on_person.clone_from(&waiting.person);
        }
        self.judged.insert(key);
    }

    fn claim(&mut self, key: Key, seen: &ClaimSeen) {
        if let Some(item) = self.items.get_mut(&key) {
            item.claim = seen.factory.clone().map(|factory| Claim {
                factory,
                stale_after: seen.stale_after.clone(),
            });
        }
    }

    /// A reply joins the item's talk; a failed message, or one Paja can't read, joins none.
    fn discussed(&mut self, key: Key, talk: &Discussed) {
        let talked = &talk.talked;
        let (Some(item), false, Some(reply)) =
            (self.items.get_mut(&key), talked.failed, &talked.reply)
        else {
            return;
        };
        item.talk.push(Talk {
            said: talked.said.clone(),
            reply: reply.reply.clone(),
            answer: reply.answer.clone(),
            cost_usd: talked
                .steps
                .0
                .iter()
                .filter_map(|s| s.cost_usd())
                .reduce(|a, b| a + b),
        });
    }

    /// What the agent steps of event `seq` spent, added to the item's usage. Usage is
    /// informational: a step that can't be read counts as one whose usage is unknown, and the
    /// event is named in `unreadable_events`.
    fn spent(&mut self, key: Key, seq: u64, steps: &Steps) {
        let (Some(item), false) = (self.items.get_mut(&key), steps.0.is_empty()) else {
            return;
        };
        let usage = item.usage.get_or_insert_with(Usage::default);
        for step in &steps.0 {
            match step {
                Step::Read(step) => usage.add(step),
                Step::Unreadable { .. } => {
                    usage.steps += 1;
                    usage.unknown_steps += 1;
                    if usage.unreadable_events.last() != Some(&seq) {
                        usage.unreadable_events.push(seq);
                    }
                }
            }
        }
    }
}

/// A newly imported item: open and queued, with nothing else known yet.
fn imported(repo: &str, listed: &Listed) -> WorkItem {
    let issue = listed.issue.clone();
    WorkItem {
        repo: repo.to_string(),
        number: issue.number,
        title: issue.title,
        body: issue.body,
        url: issue.url,
        open: true,
        status: Status::Queued,
        note: None,
        usage: None,
        answers: Vec::new(),
        waiting_on: Vec::new(),
        waiting_on_person: Vec::new(),
        priority: issue.priority,
        claim: None,
        brief: None,
        talk: Vec::new(),
    }
}

#[cfg(test)]
mod tests;
