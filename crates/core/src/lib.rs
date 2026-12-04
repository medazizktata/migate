//! migate's core: the parts that know no database, host or migrator.
//!
//! Everything here is a pure function over data; I/O lives in adapter crates (see
//! `docs/research/architecture.md`, sections 0 and 3).

pub mod contract;
pub mod diff;
pub mod emptied;
pub mod engine;
pub mod finding;
pub mod hash;
pub mod history;
pub mod index;
pub mod ledger;
pub mod lock;
pub mod measured;
pub mod order;
pub mod partition;
pub mod privilege;
pub mod rebuild;
pub mod replication;
pub mod rewrite;
pub mod rows;
pub mod rules;
pub mod schema;
pub mod sequence;
pub mod transaction;
pub mod unmodelled;
pub mod wal;

pub use finding::{Finding, Severity};
