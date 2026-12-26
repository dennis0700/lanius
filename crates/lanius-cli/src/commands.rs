//! Implementations of `lanius-cli`'s subcommands.
//!
//! Each subcommand lives in its own submodule and exposes a single `run`
//! entry point, re-exported here under the subcommand's name so `main` can
//! call e.g. [`serve()`] / [`replay()`] / [`probe()`] / [`usage()`] / [`models()`] / [`update()`]
//! without reaching into the submodules directly. `events` is shared,
//! private plumbing used by both `replay` and `probe` to drain and
//! summarize a decoded [`lanius_core::upstream::KiroEvent`] stream.

mod events;
mod models;
mod probe;
mod replay;
mod serve;
mod update;
mod usage;

pub(crate) use models::run as models;
pub(crate) use probe::run as probe;
pub(crate) use replay::run as replay;
pub(crate) use serve::run as serve;
pub(crate) use update::run as update;
pub(crate) use usage::run as usage;
