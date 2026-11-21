//! Local-First `SQLite` storage engine (`WAL`, `SqliteReadOnlyPool`, FTS5 `vi_norm`).

pub mod factory;
pub mod fts_vi;
pub mod migrations;
pub mod reader;
pub mod writer;
