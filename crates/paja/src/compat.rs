//! The names Paja used before a pool's lanes became workers and a home's runner became its
//! factory. Logs written by older releases still carry them, and Paja Desk builds, agents and
//! scripts built on older output still read them, so they live on here, in one place:
//!
//! - [`upgrade`] reads an old event kind or payload key as today's name, so an older log
//!   replays the same. The log itself is never rewritten.
//! - [`with_old_keys`] puts each old JSON key beside its new one in what a command prints, for
//!   one release; a later release drops it (see the CHANGELOG).

use serde_json::Value;

use crate::events::Event;

/// Event kinds older releases wrote, each with the kind replay reads it as. Kept as long as
/// such logs exist: the old spelling of `pool.workers`, `pool.worker` and `factory.created`.
const OLD_KINDS: &[(&str, &str)] = &[
    ("pool.lanes", "pool.workers"),
    ("pool.lane", "pool.worker"),
    ("runner.created", "factory.created"),
];

/// Payload keys older releases wrote, by the event kind (today's name) that carries them, with
/// the key replay reads each as. Kept as long as such logs exist.
const OLD_EVENT_KEYS: &[(&str, &str, &str)] = &[
    ("pool.workers", "lanes", "workers"),
    ("pool.started", "lanes", "workers"),
    ("pool.worker", "lane", "worker"),
    ("pool.admitted", "lane", "worker"),
    ("pool.drift", "lane", "worker"),
    ("work.claim", "runner", "factory"),
];

/// Output keys with the old key that older output used for the same value. For one release
/// both are printed, so what reads the old one keeps working; then the old ones go.
const OLD_OUTPUT_KEYS: &[(&str, &str)] = &[
    ("workers", "lanes"),
    ("worker", "lane"),
    ("factory", "runner"),
];

/// Read `event` under today's names: an old kind becomes its new one, and an old payload key
/// its new one unless the event carries that already.
pub fn upgrade(event: &mut Event) {
    if let Some((_, new)) = OLD_KINDS.iter().find(|(old, _)| *old == event.kind) {
        event.kind = (*new).to_string();
    }
    let Some(data) = event.data.as_object_mut() else {
        return;
    };
    for (kind, old, new) in OLD_EVENT_KEYS {
        if *kind == event.kind && !data.contains_key(*new) {
            if let Some(value) = data.remove(*old) {
                data.insert((*new).to_string(), value);
            }
        }
    }
}

/// `value` with each new key that had an old name doubled under that old name, at any depth,
/// unless the old name is there already.
pub fn with_old_keys(mut value: Value) -> Value {
    add_old_keys(&mut value);
    value
}

fn add_old_keys(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(add_old_keys),
        Value::Object(map) => {
            map.values_mut().for_each(add_old_keys);
            for (new, old) in OLD_OUTPUT_KEYS {
                if map.contains_key(*old) {
                    continue;
                }
                if let Some(v) = map.get(*new).cloned() {
                    map.insert((*old).to_string(), v);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(kind: &str, data: Value) -> Event {
        Event {
            v: 1,
            seq: 1,
            ts_ms: 0,
            kind: kind.into(),
            data,
        }
    }

    #[test]
    fn old_kinds_and_keys_read_as_new_ones() {
        let mut count = event("pool.lanes", json!({"repo": "a/b", "lanes": 3}));
        upgrade(&mut count);
        assert_eq!(
            count,
            event("pool.workers", json!({"repo": "a/b", "workers": 3}))
        );

        let mut change = event("pool.lane", json!({"lane": 2, "number": 7}));
        upgrade(&mut change);
        assert_eq!(
            change,
            event("pool.worker", json!({"worker": 2, "number": 7}))
        );

        let mut id = event("runner.created", json!({"id": "ab12"}));
        upgrade(&mut id);
        assert_eq!(id, event("factory.created", json!({"id": "ab12"})));

        let mut claim = event("work.claim", json!({"number": 7, "runner": "ab12"}));
        upgrade(&mut claim);
        assert_eq!(claim.data, json!({"number": 7, "factory": "ab12"}));

        // Today's events, and keys of other kinds, are left as they are.
        let new = event("pool.worker", json!({"worker": 1, "lane": 9}));
        let mut same = new.clone();
        upgrade(&mut same);
        assert_eq!(same, new);
        let other = event("run.step", json!({"lane": 1}));
        let mut same = other.clone();
        upgrade(&mut same);
        assert_eq!(same, other);
    }

    #[test]
    fn output_carries_the_old_keys_beside_the_new() {
        let out = with_old_keys(json!({
            "workers": 2,
            "items": [{"worker": 1, "claim": {"factory": "ab12"}}],
            "lane": "kept",
        }));
        assert_eq!(
            out,
            json!({
                "workers": 2, "lanes": 2,
                "items": [{"worker": 1, "lane": 1, "claim": {"factory": "ab12", "runner": "ab12"}}],
                "lane": "kept",
            })
        );
    }
}
