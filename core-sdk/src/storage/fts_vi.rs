//! Custom `FTS5` Vietnamese tokenizer (`vi_norm`, `đ/Đ -> d`) and query sanitizer (`WP-04`).
//!
//! This is the ONLY module in the entire repository permitted to contain `unsafe` code
//! (`coding-standards.md` §3.1, `ADR-002`, `gate-2-critique.md` §4 Trade-off 2).

use std::ffi::{c_char, c_int, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;

use rusqlite::{Connection, ffi};
use unicode_normalization::UnicodeNormalization;

use crate::storage::StorageError;

/// Canonical `FTS5` tokenizer name registered on every `SQLite` connection.
pub const VI_NORM_TOKENIZER_NAME: &str = "vi_norm";

/// Maximum number of sanitized query terms allowed in a single `FTS5 MATCH` expression.
const MAX_FTS5_QUERY_TERMS: usize = 32;

/// Opaque tokenizer instance allocated per `FTS5` virtual table / query context.
struct ViNormTokenizer {
    _marker: u8,
}

type Fts5TokenCallback = unsafe extern "C" fn(
    p_ctx: *mut c_void,
    tflags: c_int,
    p_token: *const c_char,
    n_token: c_int,
    i_start: c_int,
    i_end: c_int,
) -> c_int;

/// Normalizes an arbitrary string using the exact `vi_norm` folding rules (utility for tests/callers).
#[must_use]
pub fn normalize_vi_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    normalize_token_into(input, &mut out);
    out
}

/// Sanitizes an untrusted user search query into a safe `FTS5 MATCH` expression (`MED-G2-04`).
///
/// - Splits alphanumeric tokens (Vietnamese-aware), drops bare uppercase `FTS5` boolean keywords
///   (`AND`, `OR`, `NOT`, `NEAR`), normalizes via `vi_norm`, and quotes every token as `"term"*`.
/// - Returns `None` when no valid tokens remain (e.g. `""`, `"   "`, `"*** --- ???"`), signaling
///   callers to return `Ok(vec![])` immediately without executing `FTS5 MATCH`.
#[must_use]
pub fn sanitize_fts5_query(input: &str) -> Option<String> {
    let mut terms: Vec<String> = Vec::new();
    let mut buf = String::new();

    let _ = for_each_token_span::<(), _>(input.as_bytes(), |raw_token, _start, _end| {
        if terms.len() >= MAX_FTS5_QUERY_TERMS {
            return Ok(());
        }
        if matches!(raw_token, "AND" | "OR" | "NOT" | "NEAR") {
            return Ok(());
        }
        normalize_token_into(raw_token, &mut buf);
        if !buf.is_empty() {
            let mut quoted = String::with_capacity(buf.len() + 3);
            quoted.push('"');
            quoted.push_str(&buf);
            quoted.push('"');
            quoted.push('*');
            terms.push(quoted);
        }
        Ok(())
    });

    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" "))
    }
}

/// Registers the custom `vi_norm` `FTS5` tokenizer on the given `SQLite` connection.
///
/// Must be called on every opened connection (both Single-Writer and each `SqliteReadOnlyPool`
/// connection) before executing DDL or queries touching `fts_messages`.
#[allow(unsafe_code)]
pub fn register_vi_norm_tokenizer(conn: &Connection) -> Result<(), StorageError> {
    // SAFETY:
    // 1. `conn.handle()` returns a valid, open `*mut ffi::sqlite3` handle owned by `conn` for the
    //    duration of this synchronous call.
    // 2. `lookup_fts5_api` follows the official SQLite FTS5 API contract and finalizes its
    //    statement on every exit path.
    // 3. `xCreateTokenizer` copies the three function pointers out of `fts5_tokenizer` by value.
    unsafe {
        let api_ptr = lookup_fts5_api(conn.handle())?;
        let Some(create_tokenizer) = (*api_ptr).xCreateTokenizer else {
            return Err(StorageError::TokenizerInit(
                "fts5_api.xCreateTokenizer is null".to_owned(),
            ));
        };

        let mut tokenizer = ffi::fts5_tokenizer {
            xCreate: Some(vi_norm_x_create),
            xDelete: Some(vi_norm_x_delete),
            xTokenize: Some(vi_norm_x_tokenize),
        };

        let reg_rc = create_tokenizer(
            api_ptr,
            c"vi_norm".as_ptr(),
            ptr::null_mut(),
            &raw mut tokenizer,
            None,
        );
        if reg_rc != ffi::SQLITE_OK {
            return Err(StorageError::TokenizerInit(format!(
                "xCreateTokenizer(vi_norm) failed: rc={reg_rc}"
            )));
        }
    }

    Ok(())
}

/// Retrieves the `fts5_api` function-table pointer from an open `SQLite` connection handle.
#[allow(unsafe_code)]
unsafe fn lookup_fts5_api(db: *mut ffi::sqlite3) -> Result<*mut ffi::fts5_api, StorageError> {
    let sql = c"SELECT fts5(?1)";
    let mut stmt: *mut ffi::sqlite3_stmt = ptr::null_mut();

    // SAFETY: `db` is an open sqlite3 handle; `stmt` is unconditionally finalized on all paths.
    unsafe {
        let prep_rc = ffi::sqlite3_prepare_v2(db, sql.as_ptr(), -1, &raw mut stmt, ptr::null_mut());
        if prep_rc != ffi::SQLITE_OK || stmt.is_null() {
            if !stmt.is_null() {
                ffi::sqlite3_finalize(stmt);
            }
            return Err(StorageError::TokenizerInit(format!(
                "failed to prepare SELECT fts5(?1): rc={prep_rc}"
            )));
        }

        let mut api_ptr: *mut ffi::fts5_api = ptr::null_mut();
        let bind_rc = ffi::sqlite3_bind_pointer(
            stmt,
            1,
            (&raw mut api_ptr).cast::<c_void>(),
            c"fts5_api_ptr".as_ptr(),
            None,
        );
        if bind_rc != ffi::SQLITE_OK {
            ffi::sqlite3_finalize(stmt);
            return Err(StorageError::TokenizerInit(format!(
                "sqlite3_bind_pointer(fts5_api_ptr) failed: rc={bind_rc}"
            )));
        }

        let step_rc = ffi::sqlite3_step(stmt);
        let fin_rc = ffi::sqlite3_finalize(stmt);
        if step_rc != ffi::SQLITE_ROW || fin_rc != ffi::SQLITE_OK || api_ptr.is_null() {
            return Err(StorageError::TokenizerInit(format!(
                "failed to obtain fts5_api pointer: step_rc={step_rc}, fin_rc={fin_rc}"
            )));
        }

        Ok(api_ptr)
    }
}

/// Returns `true` if `ch` is a combining diacritical mark stripped during Vietnamese folding.
#[inline]
const fn is_combining_mark(ch: char) -> bool {
    matches!(
        ch,
        '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}'
    )
}

/// Normalizes a single Vietnamese/Unicode token into `out`:
/// - Applies `NFD` decomposition and strips combining diacritical marks (`U+0300..=U+036F`).
/// - Explicitly maps `'đ'` (`U+0111`) and `'Đ'` (`U+0110`) to `'d'`.
/// - Converts remaining characters to lowercase.
fn normalize_token_into(raw: &str, out: &mut String) {
    out.clear();
    for ch in raw.nfd() {
        if is_combining_mark(ch) {
            continue;
        }
        match ch {
            'đ' | 'Đ' => out.push('d'),
            other => {
                for lower in other.to_lowercase() {
                    out.push(lower);
                }
            }
        }
    }
}

/// Iterates alphanumeric tokens (preserving trailing combining marks for already-decomposed `NFD`
/// input) with exact `(start_byte, end_byte)` offsets relative to `raw_bytes`.
fn for_each_token_span<E, F>(raw_bytes: &[u8], mut on_token: F) -> Result<(), E>
where
    F: FnMut(&str, usize, usize) -> Result<(), E>,
{
    let mut chunk_offset: usize = 0;

    for chunk in raw_bytes.utf8_chunks() {
        let valid = chunk.valid();
        let mut token_start: Option<usize> = None;

        for (rel_idx, ch) in valid.char_indices() {
            let is_word_char =
                ch.is_alphanumeric() || (token_start.is_some() && is_combining_mark(ch));
            if is_word_char {
                token_start.get_or_insert(rel_idx);
            } else if let Some(start) = token_start.take()
                && let Some(slice) = valid.get(start..rel_idx)
            {
                on_token(slice, chunk_offset + start, chunk_offset + rel_idx)?;
            }
        }

        if let Some(start) = token_start
            && let Some(slice) = valid.get(start..valid.len())
        {
            on_token(slice, chunk_offset + start, chunk_offset + valid.len())?;
        }

        chunk_offset = chunk_offset
            .saturating_add(valid.len())
            .saturating_add(chunk.invalid().len());
    }

    Ok(())
}

/// `FTS5` `xCreate` callback: allocates an opaque `ViNormTokenizer` handle owned by `SQLite`.
#[allow(unsafe_code)]
unsafe extern "C" fn vi_norm_x_create(
    _ctx: *mut c_void,
    _az_arg: *mut *const c_char,
    _n_arg: c_int,
    pp_out: *mut *mut ffi::Fts5Tokenizer,
) -> c_int {
    // SAFETY:
    // 1. We verify `pp_out` is non-null before writing to it.
    // 2. Ownership of the heap-allocated `ViNormTokenizer` is transferred to SQLite and freed
    //    exactly once in `vi_norm_x_delete`.
    // 3. `catch_unwind` prevents any Rust panic from unwinding across the C FFI boundary.
    let result = catch_unwind(AssertUnwindSafe(|| {
        if pp_out.is_null() {
            return ffi::SQLITE_ERROR;
        }
        let instance = Box::new(ViNormTokenizer { _marker: 0 });
        let raw = Box::into_raw(instance).cast::<ffi::Fts5Tokenizer>();
        // SAFETY: `pp_out` was verified non-null above and is a valid out-pointer from SQLite.
        unsafe {
            *pp_out = raw;
        }
        ffi::SQLITE_OK
    }));

    result.unwrap_or(ffi::SQLITE_ERROR)
}

/// `FTS5` `xDelete` callback: frees the `ViNormTokenizer` allocated in `vi_norm_x_create`.
#[allow(unsafe_code)]
unsafe extern "C" fn vi_norm_x_delete(p_tokenizer: *mut ffi::Fts5Tokenizer) {
    // SAFETY:
    // 1. SQLite guarantees `p_tokenizer` is either null or the exact pointer returned by
    //    `vi_norm_x_create`, and calls `xDelete` at most once per instance.
    // 2. Reconstructing `Box<ViNormTokenizer>` reclaims the allocation cleanly with zero leaks.
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !p_tokenizer.is_null() {
            // SAFETY: Non-null pointer originally produced by `Box::into_raw` in `vi_norm_x_create`.
            let boxed = unsafe { Box::from_raw(p_tokenizer.cast::<ViNormTokenizer>()) };
            drop(boxed);
        }
    }));
}

/// `FTS5` `xTokenize` callback: normalizes Vietnamese text while preserving original UTF-8 byte
/// offsets `[iStart, iEnd]` for accurate `snippet()` / `highlight()` extraction.
#[allow(unsafe_code)]
unsafe extern "C" fn vi_norm_x_tokenize(
    _p_tokenizer: *mut ffi::Fts5Tokenizer,
    p_ctx: *mut c_void,
    _flags: c_int,
    p_text: *const c_char,
    n_text: c_int,
    x_token: Option<Fts5TokenCallback>,
) -> c_int {
    // SAFETY:
    // 1. Pointer arguments are validated for null and non-positive lengths before creating any
    //    Rust slice (`n_text <= 0 || p_text.is_null()` returns `SQLITE_OK` immediately).
    // 2. `raw_bytes` borrows `p_text[..byte_len]` strictly within this synchronous callback frame.
    // 3. `catch_unwind` guarantees no Rust panic can ever unwind across C FFI.
    let result = catch_unwind(AssertUnwindSafe(|| {
        let Some(token_cb) = x_token else {
            return ffi::SQLITE_ERROR;
        };
        if p_text.is_null() || n_text <= 0 {
            return ffi::SQLITE_OK;
        }
        let Ok(byte_len) = usize::try_from(n_text) else {
            return ffi::SQLITE_OK;
        };

        // SAFETY: `p_text` is non-null and SQLite guarantees `byte_len` readable bytes.
        let raw_bytes = unsafe { std::slice::from_raw_parts(p_text.cast::<u8>(), byte_len) };
        let mut norm_buf = String::with_capacity(64);

        let token_res = for_each_token_span(raw_bytes, |raw_token, start_byte, end_byte| {
            normalize_token_into(raw_token, &mut norm_buf);
            if norm_buf.is_empty() {
                return Ok(());
            }
            // SAFETY: `token_cb` and `p_ctx` come from SQLite and `norm_buf` outlives the call.
            unsafe { emit_fts5_token(token_cb, p_ctx, &norm_buf, start_byte, end_byte) }
        });

        match token_res {
            Ok(()) => ffi::SQLITE_OK,
            Err(rc) => rc,
        }
    }));

    result.unwrap_or(ffi::SQLITE_ERROR)
}

/// Emits a single normalized token with original UTF-8 byte offsets to `SQLite`'s `xToken`.
#[allow(unsafe_code)]
unsafe fn emit_fts5_token(
    token_cb: Fts5TokenCallback,
    p_ctx: *mut c_void,
    norm_token: &str,
    start_byte: usize,
    end_byte: usize,
) -> Result<(), c_int> {
    let Ok(norm_len) = c_int::try_from(norm_token.len()) else {
        return Err(ffi::SQLITE_ERROR);
    };
    let Ok(i_start) = c_int::try_from(start_byte) else {
        return Err(ffi::SQLITE_ERROR);
    };
    let Ok(i_end) = c_int::try_from(end_byte) else {
        return Err(ffi::SQLITE_ERROR);
    };

    // SAFETY: `token_cb` is the SQLite-provided callback; `norm_token` is valid for `norm_len`
    // bytes during this synchronous call; `i_start..i_end` are exact offsets in `p_text[..n_text]`.
    let rc = unsafe {
        token_cb(
            p_ctx,
            0,
            norm_token.as_ptr().cast::<c_char>(),
            norm_len,
            i_start,
            i_end,
        )
    };
    if rc == ffi::SQLITE_OK {
        Ok(())
    } else {
        Err(rc)
    }
}

#[cfg(test)]
#[path = "fts_vi_tests.rs"]
mod tests;
