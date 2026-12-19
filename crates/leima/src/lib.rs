//! Leima: what holds a repository's standard, for any agent harness to call. Its first part is
//! Portti, the deny-list hook that judges each tool call during a session. See
//! `docs/glossary.md` for what each part is.
//!
//! Leima names nothing in Paja; Paja's core depends on it.

// Tests start programs directly; the code makes them with `platform::command` (clippy.toml).
#![cfg_attr(test, allow(clippy::disallowed_methods))]
// The function budgets (Cargo.toml, clippy.toml) hold the code, not its tests.
#![cfg_attr(test, allow(clippy::too_many_lines, clippy::cognitive_complexity))]

pub mod hook;
pub mod platform;
