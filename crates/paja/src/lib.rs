//! Paja core. See `docs/glossary.md` for what each part is.

// Tests start programs directly, while the core makes them with `platform::command`
// (clippy.toml); and the function budgets (Cargo.toml, clippy.toml) hold the core's code, not
// its tests.
#![cfg_attr(
    test,
    allow(
        clippy::disallowed_methods,
        clippy::too_many_lines,
        clippy::cognitive_complexity
    )
)]

pub mod ahjo;
mod comment;
pub mod describe;
mod design;
pub mod events;
pub mod forge;
mod gh;
pub mod home;
pub mod init;
pub mod jono;
pub mod kaava;
pub mod mcp;
pub mod mestari;
pub mod posti;
mod redact;
pub mod run;
pub mod sandbox;
pub mod settings;
pub mod structure;
pub mod usage;

// Portti (the deny-list hook) and the platform layer live in Leima, below every module here;
// the core and Paja Desk name them as `crate::hook`, `paja::hook` and `paja::platform`.
pub use leima::{hook, platform};
