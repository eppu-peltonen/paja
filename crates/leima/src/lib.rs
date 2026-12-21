//! Leima: what holds a repository's standard, for any agent harness to call. Its first part is
//! Portti, the deny-list hook that judges each tool call during a session. See
//! `docs/glossary.md` for what each part is.
//!
//! Leima names nothing in Paja; Paja's core depends on it.

// Its tests, which moved here from Paja's core with the code, are held as the core's are (see
// `crates/paja/src/lib.rs`): they start programs directly, and the function budgets hold the
// code, not its tests.
#![cfg_attr(
    test,
    allow(
        clippy::disallowed_methods,
        clippy::too_many_lines,
        clippy::cognitive_complexity
    )
)]

pub mod check;
pub mod comment;
pub mod doctor;
pub mod forge;
pub mod gh;
pub mod git;
pub mod hook;
pub mod init;
pub mod kaava;
pub mod land;
pub mod platform;
pub mod redact;
pub mod review;
pub mod session;
pub mod stacks;
pub mod structure;
pub mod ticket;
