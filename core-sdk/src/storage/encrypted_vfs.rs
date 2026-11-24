//! Phase 4 Pure-Rust Encrypting `SQLite` VFS Shim (`ChaCha20` + `HKDF-SHA256` + `.keymeta` AEAD).
//!
//! Pre-wired contract stub locked in `WP-32` (`ADR-010`, `database-design.md` §2.1);
//! full C-FFI VFS shim (`<= 320` lines) and `encrypted_vfs_tests.rs` owned by `WP-33`.

/// Registered `SQLite` VFS name for transparent 4096-byte page/WAL encryption (`ADR-010`).
pub const ENCRYPTED_VFS_NAME: &str = "chat_chacha20_vfs";

/// Mandatory `SQLite` page size in bytes when using [`ENCRYPTED_VFS_NAME`].
pub const ENCRYPTED_VFS_PAGE_SIZE: usize = 4096;

/// 8-byte magic header for the AEAD-authenticated `.keymeta` sidecar file.
pub const KEYMETA_MAGIC: [u8; 8] = *b"CHDBV1\0\0";

/// Current `.keymeta` sidecar format version.
pub const KEYMETA_VERSION: u32 = 1;

/// Sidecar filename suffix stored beside the encrypted `SQLite` database.
pub const KEYMETA_EXTENSION: &str = "keymeta";
