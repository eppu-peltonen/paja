//! Claim comments: how a factory words its claim on an issue, which comments count as claims,
//! and the rules every reader of a claim race goes by. No process, file or clock here: the
//! forge is asked only who can write, through [`Writers`].

use std::cell::RefCell;
use std::collections::BTreeMap;

use super::{format_utc, parse_utc, Claim, Labels, Race, CLAIM_SECS};
use crate::forge::{Comment, Forge, Thread as View};

/// The word a claim comment this release posts names its factory with. Releases from before
/// the factory had that name read only `runner`, so a home still on one would not see a
/// claim worded `factory` and could take an item another home holds. This release still posts
/// the old word; the next one sets this to [`CLAIM_WORDS`]' first, `factory` (see the
/// CHANGELOG). [`parse_claim_comment`] reads both.
pub(super) const CLAIM_WORD: &str = "runner";

/// Every word a claim comment may name its factory with: today's, then the old one, which
/// claims posted by older releases (and by this one, see [`CLAIM_WORD`]) use.
pub(super) const CLAIM_WORDS: [&str; 2] = ["factory", "runner"];

/// The text of a claim comment: `Claimed by <word> <id> at <UTC time>; stale after <time>`,
/// `<word>` the [`CLAIM_WORD`].
pub(super) fn claim_text(factory: &str, now: u64) -> String {
    format!(
        "Claimed by {CLAIM_WORD} {factory} at {}; stale after {}",
        format_utc(now),
        format_utc(now + CLAIM_SECS)
    )
}

/// A claim comment read back: the factory and the time it goes stale.
#[derive(Debug)]
pub(super) struct ClaimComment {
    pub(super) factory: String,
    pub(super) stale_after: String,
    /// The comment's id on GitHub, from its URL.
    pub(super) id: Option<u64>,
}

impl ClaimComment {
    pub(super) fn is_stale(&self, now: u64) -> bool {
        parse_utc(&self.stale_after).is_none_or(|t| t <= now)
    }
}

/// Read a comment's text as a claim, or None when it isn't one.
pub(super) fn parse_claim_comment(body: &str, url: &str) -> Option<ClaimComment> {
    let line = body.lines().next()?.trim();
    let rest = line.strip_prefix("Claimed by ")?;
    let rest = CLAIM_WORDS
        .iter()
        .find_map(|word| rest.strip_prefix(word)?.strip_prefix(' '))?;
    let (factory, rest) = rest.split_once(" at ")?;
    let (at, stale_after) = rest.split_once("; stale after ")?;
    parse_utc(at)?;
    parse_utc(stale_after)?;
    if factory.is_empty()
        || !factory
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return None;
    }
    Some(ClaimComment {
        factory: factory.to_string(),
        stale_after: stale_after.trim().to_string(),
        id: crate::forge::comment_id(url),
    })
}

/// What a comment is to the claim race.
#[derive(Debug)]
pub(super) enum Judged {
    /// Not a claim at all.
    NotAClaim,
    /// A claim that counts.
    Counts(ClaimComment),
    /// Worded as a claim, but its author can't write to the repository, or it has no author:
    /// anyone may comment on a public repository, so such a claim holds nothing.
    Ignored,
}

/// Whether `comment` is a claim that counts, given whether its author can write to the
/// repository (`author_writes`, asked of the forge for its author's login).
pub(super) fn judge(comment: &Comment, author_writes: bool) -> Judged {
    match parse_claim_comment(&comment.body, &comment.url) {
        None => Judged::NotAClaim,
        Some(claim) if author_writes && comment.author_login().is_some() => Judged::Counts(claim),
        Some(_) => Judged::Ignored,
    }
}

/// Who can write to the repository, asked of the forge once per login.
pub(super) struct Writers<'a> {
    forge: &'a dyn Forge,
    known: RefCell<BTreeMap<String, Option<bool>>>,
}

impl<'a> Writers<'a> {
    pub(super) fn of(forge: &'a dyn Forge) -> Self {
        Writers {
            forge,
            known: RefCell::new(BTreeMap::new()),
        }
    }

    /// Whether `comment`'s author can write: None when the forge couldn't say. A comment with
    /// no author is a no.
    fn author_writes(&self, comment: &Comment) -> Option<bool> {
        match comment.author_login() {
            Some(login) => self.can_write(login),
            None => Some(false),
        }
    }

    /// Whether the account `login` can write: None when the forge couldn't say.
    pub(super) fn can_write(&self, login: &str) -> Option<bool> {
        if let Some(known) = self.known.borrow().get(login) {
            return *known;
        }
        let answer = self.forge.can_write(login);
        self.known.borrow_mut().insert(login.to_string(), answer);
        answer
    }
}

/// An issue's claim comments: the ones that count, oldest first, and the URLs of those
/// [`judge`] ignored.
#[derive(Debug, Default)]
pub(super) struct Claims {
    pub(super) counted: Vec<ClaimComment>,
    pub(super) ignored: Vec<String>,
}

/// Read an issue's claim comments. Only a claim's author is asked about, once per login.
pub(super) fn claims(view: &View, writers: &Writers) -> Claims {
    let mut claims = Claims::default();
    for comment in &view.comments {
        if parse_claim_comment(&comment.body, &comment.url).is_none() {
            continue;
        }
        let writes = writers.author_writes(comment) == Some(true);
        match judge(comment, writes) {
            Judged::Counts(claim) => claims.counted.push(claim),
            Judged::Ignored => claims.ignored.push(comment.url.clone()),
            Judged::NotAClaim => {}
        }
    }
    claims
}

/// The claims a factory goes by when it renews or frees: those that count, and, of factory
/// `me`, the ones its own account wrote whose author the forge couldn't be asked about, oldest
/// first. A lookup that fails once must not hide a factory's claim from itself. Another
/// account's comment gets no such pass: the factory id is public, so anyone can word a claim
/// with it. With no `me` (this home never claimed) only those that count are left.
pub(super) fn claims_for(view: &View, writers: &Writers, me: Option<&str>) -> Vec<ClaimComment> {
    view.comments
        .iter()
        .filter_map(|comment| {
            let claim = parse_claim_comment(&comment.body, &comment.url)?;
            match writers.author_writes(comment) {
                None if comment.by_viewer && me == Some(claim.factory.as_str()) => Some(claim),
                answer => match judge(comment, answer == Some(true)) {
                    Judged::Counts(claim) => Some(claim),
                    Judged::Ignored | Judged::NotAClaim => None,
                },
            }
        })
        .collect()
}

/// Why a factory's own claim doesn't count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Uncounted {
    /// The forge said its author can't write, or it has no author.
    Refused,
    /// The forge's answer about its author couldn't be read.
    Unread,
}

/// Why the claim this factory just posted is among the ignored ones, so it can't win, when it
/// is: the comment `own`, or, when the forge gave no id and no claim of `me` counts, the latest
/// that names `me`.
pub(super) fn own_claim_ignored(
    view: &View,
    writers: &Writers,
    read: &Claims,
    me: &str,
    own: Option<u64>,
) -> Option<Uncounted> {
    if own.is_none() && read.counted.iter().any(|c| c.factory == me) {
        return None;
    }
    let posted = view.comments.iter().rev().find(|comment| {
        read.ignored.contains(&comment.url)
            && parse_claim_comment(&comment.body, &comment.url).is_some_and(|c| match own {
                Some(own) => c.id == Some(own),
                None => c.factory == me,
            })
    })?;
    Some(match writers.author_writes(posted) {
        None => Uncounted::Unread,
        Some(_) => Uncounted::Refused,
    })
}

/// Who holds an issue, from its labels and the claims that count, when the issue has the
/// claimed label: the factory in the first live claim comment, the one that won the race (a
/// loser whose comment couldn't be deleted is later), else in the latest claim comment. An
/// escalated or waiting item (it carries `needs_answer` or the waiting label) stays claimed
/// however old its claim is.
pub(super) fn holder(
    view: &View,
    labels: &Labels,
    claims: &[ClaimComment],
    now: u64,
) -> Option<Claim> {
    if !view.has_label(&labels.claimed()) {
        return None;
    }
    let escalated = labels.parked(view);
    let chosen = race_winner(claims, now).or(claims.last());
    Some(match chosen {
        Some(c) => held(c, escalated),
        None => Claim {
            factory: "unknown".into(),
            stale_after: None,
        },
    })
}

/// The claim that won the race for an issue: its first live claim comment. Every reader of a
/// race (the claim check, `holder`, freeing) goes by this one rule.
pub(super) fn race_winner(claims: &[ClaimComment], now: u64) -> Option<&ClaimComment> {
    claims.iter().find(|c| !c.is_stale(now))
}

/// The claim a comment records: its factory and stale time, with no stale time for an escalated
/// item, which waits on a person and so can't go stale.
fn held(c: &ClaimComment, escalated: bool) -> Claim {
    Claim {
        factory: c.factory.clone(),
        stale_after: (!escalated).then(|| c.stale_after.clone()),
    }
}

/// Read a race back: `own` is the id of the comment this factory just posted, when `gh` printed
/// it. The factory won only when its own live comment is still there and is the race's winner.
pub(super) fn race_result(claims: &[ClaimComment], me: &str, own: Option<u64>, now: u64) -> Race {
    if let Some(w) = race_winner(claims, now).filter(|w| w.factory != me) {
        return Race::LostTo(held(w, false));
    }
    let is_own = |c: &ClaimComment| match own {
        Some(own) => c.id == Some(own),
        None => c.factory == me,
    };
    if claims.iter().any(|c| is_own(c) && !c.is_stale(now)) {
        Race::Won
    } else {
        Race::Gone
    }
}

/// Whether another factory's live claim holds the claimed label, so taking back this factory's
/// claim leaves it on. With `own` (this factory's comment id) known, only a claim posted before
/// it counts: a later one lost the race to this factory's comment and is about to delete itself.
/// A claim whose id can't be read counts, which keeps the label.
pub(super) fn label_is_another_factories(
    claims: &[ClaimComment],
    me: &str,
    own: Option<u64>,
    now: u64,
) -> bool {
    claims.iter().any(|c| {
        c.factory != me && !c.is_stale(now) && own.is_none_or(|own| c.id.is_none_or(|id| id < own))
    })
}

/// What freeing does with an issue's live claim comments, oldest first: the ids to delete and
/// the claim that stays, if any, which keeps the item that factory's, label included. With `me`
/// None every claim goes. With `me`, this factory's own go, and so does every other factory's
/// posted after its first one: those lost the race (the first live claim wins), and one left
/// behind would win every later factory's race check while nobody builds the item. A claim
/// posted before this factory's first stays; the first of those (the race's winner) holds the
/// item.
pub(super) fn to_free(
    live: &[ClaimComment],
    me: Option<&str>,
    escalated: bool,
) -> (Vec<u64>, Option<Claim>) {
    let first_mine = match me {
        None => 0,
        Some(me) => live
            .iter()
            .position(|c| c.factory == me)
            .unwrap_or(live.len()),
    };
    let (ahead, rest) = live.split_at(first_mine);
    let delete = rest.iter().filter_map(|c| c.id).collect();
    // `live` holds live claims only, so the first ahead is the race's winner.
    let stays = ahead.first().map(|c| held(c, escalated));
    (delete, stays)
}

#[cfg(test)]
mod tests;
