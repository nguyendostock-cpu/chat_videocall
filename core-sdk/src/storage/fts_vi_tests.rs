//! Unit tests for the custom Vietnamese `FTS5` tokenizer (`vi_norm`) and query sanitizer.

use rusqlite::{Connection, params};
use unicode_normalization::UnicodeNormalization;

use super::{normalize_vi_text, register_vi_norm_tokenizer, sanitize_fts5_query};

fn open_memory_fts_db() -> Connection {
    let conn = Connection::open_in_memory().expect("open in-memory sqlite");
    register_vi_norm_tokenizer(&conn).expect("register vi_norm");
    conn.execute_batch("CREATE VIRTUAL TABLE docs USING fts5(body, tokenize='vi_norm');")
        .expect("create fts5 table");
    conn
}

fn query_doc_count(conn: &Connection, sanitized_query: &str) -> i64 {
    conn.query_row(
        "SELECT COUNT(*) FROM docs WHERE docs MATCH ?1",
        params![sanitized_query],
        |row| row.get(0),
    )
    .expect("query doc count")
}

fn query_doc_snippet(conn: &Connection, sanitized_query: &str) -> String {
    conn.query_row(
        "SELECT snippet(docs, 0, '<b>', '</b>', '…', 12) FROM docs WHERE docs MATCH ?1",
        params![sanitized_query],
        |row| row.get(0),
    )
    .expect("query doc snippet")
}

#[test]
fn normalize_vi_text_folds_diacritics_and_d_stroke_both_cases() {
    // Arrange
    let input = "đồng bộ dữ liệu ĐỒNG HỒ Tiếng Việt";

    // Act
    let normalized = normalize_vi_text(input);

    // Assert
    assert_eq!(normalized, "dong bo du lieu dong ho tieng viet");
}

#[test]
fn sanitize_fts5_query_strips_operators_and_returns_none_when_empty() {
    // Arrange & Act & Assert
    assert_eq!(sanitize_fts5_query(""), None);
    assert_eq!(sanitize_fts5_query("   \t\n  "), None);
    assert_eq!(sanitize_fts5_query("*** --- ??? \"\" ^ ()"), None);
    assert_eq!(sanitize_fts5_query("OR AND NOT NEAR"), None);
    assert_eq!(
        sanitize_fts5_query("dong bo"),
        Some("\"dong\"* \"bo\"*".to_owned())
    );
    assert_eq!(
        sanitize_fts5_query("\"dong\"* OR -bo"),
        Some("\"dong\"* \"bo\"*".to_owned())
    );
    assert_eq!(
        sanitize_fts5_query("ĐỒNG HỒ"),
        Some("\"dong\"* \"ho\"*".to_owned())
    );
}

#[test]
fn fts5_vi_norm_matches_d_stroke_and_preserves_original_snippet_offsets() {
    // Arrange
    let conn = open_memory_fts_db();
    conn.execute(
        "INSERT INTO docs(body) VALUES (?1)",
        params!["đồng bộ dữ liệu ĐỒNG HỒ"],
    )
    .expect("insert document");

    // Act
    let q1 = sanitize_fts5_query("dong bo").expect("non-empty query");
    let q2 = sanitize_fts5_query("dong ho").expect("non-empty query");
    let q3 = sanitize_fts5_query("\"dong\"* OR -ho").expect("non-empty query");
    let snippet1 = query_doc_snippet(&conn, &q1);
    let snippet2 = query_doc_snippet(&conn, &q2);
    let count3 = query_doc_count(&conn, &q3);

    // Assert
    assert!(
        snippet1.contains("<b>đồng</b>") && snippet1.contains("<b>bộ</b>"),
        "unexpected snippet1: {snippet1}"
    );
    assert!(
        snippet2.contains("<b>ĐỒNG</b>") && snippet2.contains("<b>HỒ</b>"),
        "unexpected snippet2: {snippet2}"
    );
    assert_eq!(count3, 1);
}

#[test]
fn fts5_vi_norm_handles_nfd_input_empty_emoji_zwj_nul_and_16kib_vietnamese() {
    // Arrange
    let conn = open_memory_fts_db();
    let nfd_vietnamese: String = "đồng hồ báo thức".nfd().collect();
    let emoji_zwj = "👨‍👩‍👧‍👦🚀 đồng_bộ 🔥👩🏽‍💻";
    let with_nul = "đồng\0bộ\0dữ liệu";
    let unit = "Đồng bộ dữ liệu tiếng Việt có dấu đầy đủ 12345. ";
    let mut large_16k = String::with_capacity(16_384);
    while large_16k.len() + unit.len() <= 16_384 {
        large_16k.push_str(unit);
    }

    // Act
    for body in [
        "",
        nfd_vietnamese.as_str(),
        emoji_zwj,
        with_nul,
        large_16k.as_str(),
    ] {
        conn.execute("INSERT INTO docs(body) VALUES (?1)", params![body])
            .expect("insert doc");
    }
    let nfd_hits = query_doc_count(&conn, &sanitize_fts5_query("dong ho bao thuc").expect("q"));
    let total_dong_hits = query_doc_count(&conn, &sanitize_fts5_query("dong").expect("q"));

    // Assert
    assert_eq!(nfd_hits, 1);
    assert_eq!(total_dong_hits, 4);
}
