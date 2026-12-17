//! The ORM's tests that need a database: associations and transactions, one
//! file each.
//!
//! The fixtures they build on are in [`testing`](super::testing).

mod associations;
mod dirty;
mod extras;
mod falsifiers;
mod lifecycle;
mod locking;
mod nested;
mod slice;
mod stage_one;
mod transactions;
