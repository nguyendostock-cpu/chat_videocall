//! Pure Functional Core for user search pattern sanitization (`US-005`).

/// Escapes SQL `LIKE` wildcard characters (`\`, `%`, `_`) and wraps as a case-folded substring pattern.
#[must_use]
pub fn build_like_search_pattern(raw_query: &str) -> String {
    let lower = raw_query.trim().to_ascii_lowercase();
    let mut escaped = String::with_capacity(lower.len().saturating_add(4));
    for ch in lower.chars() {
        match ch {
            '\\' | '%' | '_' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            other => escaped.push(other),
        }
    }
    format!("%{escaped}%")
}
