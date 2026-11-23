//! Environment variable lookup and parsing primitives for `chat-common` config structs.

use std::str::FromStr;

use crate::error::AppError;

/// Reads a trimmed, non-empty process environment variable.
#[must_use]
pub fn optional_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// Reads a required variable via `lookup`, returning `AppError::InvalidInput` if missing.
pub fn required_lookup<F>(lookup: &F, name: &str) -> Result<String, AppError>
where
    F: Fn(&str) -> Option<String>,
{
    lookup(name).ok_or_else(|| AppError::InvalidInput {
        message: format!("missing required environment variable {name}"),
    })
}

/// Parses a single optional variable via `lookup`, returning `default` when absent.
pub fn parse_lookup<T, F>(lookup: &F, name: &str, default: T) -> Result<T, AppError>
where
    T: FromStr,
    F: Fn(&str) -> Option<String>,
{
    parse_first_lookup(lookup, &[name], default)
}

/// Parses the first present variable in `names` via `lookup`, returning `default` if none exist.
pub fn parse_first_lookup<T, F>(lookup: &F, names: &[&str], default: T) -> Result<T, AppError>
where
    T: FromStr,
    F: Fn(&str) -> Option<String>,
{
    for &name in names {
        if let Some(raw) = lookup(name) {
            return raw.parse::<T>().map_err(|_| AppError::InvalidInput {
                message: format!("invalid value in {name}"),
            });
        }
    }
    Ok(default)
}

/// Parses a boolean variable via `lookup` (`1/true/yes/on` vs `0/false/no/off`).
#[must_use]
pub fn parse_bool_lookup<F>(lookup: &F, name: &str, default: bool) -> bool
where
    F: Fn(&str) -> Option<String>,
{
    let Some(raw) = lookup(name) else {
        return default;
    };
    match raw.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => true,
        "0" | "false" | "no" | "off" => false,
        _ => default,
    }
}

pub(crate) fn first_lookup<F>(lookup: &F, names: &[&str]) -> Option<String>
where
    F: Fn(&str) -> Option<String>,
{
    for &name in names {
        if let Some(value) = lookup(name) {
            return Some(value);
        }
    }
    None
}
