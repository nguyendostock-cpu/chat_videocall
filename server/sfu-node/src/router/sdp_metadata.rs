//! Bounded Zero-PII SDP media metadata parser (`SEC-G2-L03`, `ADR-010`).
//!
//! Extracts only non-PII routing metadata (`m=`, `a=mid:`, `a=ssrc:`, `a=extmap:`, `a=rid:`)
//! while deliberately ignoring `o=`, `c=`, and `a=candidate:` lines so personal IP addresses
//! never enter parsed SFU metadata structs or logs.

use serde::{Deserialize, Serialize};

use crate::backend::SfuError;

/// Maximum SDP byte size accepted by the metadata parser (`64 KiB`, `SEC-G2-M01`).
pub const MAX_SDP_BYTES: usize = 64 * 1024;
/// Maximum number of SDP lines processed to prevent line-splitting CPU `DoS`.
pub const MAX_SDP_LINES: usize = 512;
/// Maximum number of `m=` media sections accepted per SDP payload.
pub const MAX_SDP_MEDIA_SECTIONS: usize = 16;
const MAX_SSRCS_PER_SECTION: usize = 16;
const MAX_EXTMAPS_PER_SECTION: usize = 32;
const MAX_RIDS_PER_SECTION: usize = 8;

/// Media type parsed from an SDP `m=` line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SdpMediaKind {
    Audio,
    Video,
    Application,
}

/// Parsed RFC 8285 `a=extmap:<id> <uri>` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SdpExtmapEntry {
    pub id: u8,
    pub uri: String,
}

/// Non-PII routing metadata extracted for a single `m=` section in an SDP offer/answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SdpMediaSection {
    pub kind: SdpMediaKind,
    pub mid: Option<String>,
    pub ssrcs: Vec<u32>,
    pub extmaps: Vec<SdpExtmapEntry>,
    pub rids: Vec<String>,
}

/// Non-PII summary extracted from a raw SDP payload (zero IP addresses or ICE candidates).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SdpMetadataView {
    pub version: u8,
    pub media_sections: Vec<SdpMediaSection>,
}

/// Parses bounded non-PII SDP media metadata from raw bytes without panicking on malformed input.
pub fn parse_sdp_metadata(raw: &[u8]) -> Result<SdpMetadataView, SfuError> {
    if raw.is_empty() {
        return Err(sdp_err("SDP payload must not be empty"));
    }
    if raw.len() > MAX_SDP_BYTES {
        return Err(sdp_err("SDP payload exceeds 64 KiB limit"));
    }
    let text = std::str::from_utf8(raw).map_err(|_| sdp_err("SDP payload must be valid UTF-8"))?;

    let mut version: Option<u8> = None;
    let mut sections: Vec<SdpMediaSection> = Vec::new();

    for (line_idx, raw_line) in text.split('\n').enumerate() {
        if line_idx >= MAX_SDP_LINES {
            return Err(sdp_err("SDP payload exceeds maximum line count"));
        }
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.is_empty() {
            continue;
        }
        let Some((key, value)) = parse_sdp_line_pair(line) else {
            return Err(sdp_err("malformed SDP line missing '<type>=' prefix"));
        };
        apply_sdp_line(key, value, &mut version, &mut sections)?;
    }

    let Some(ver) = version else {
        return Err(sdp_err("SDP payload missing required v=0 header"));
    };
    Ok(SdpMetadataView {
        version: ver,
        media_sections: sections,
    })
}

fn parse_sdp_line_pair(line: &str) -> Option<(u8, &str)> {
    let bytes = line.as_bytes();
    let key = *bytes.first()?;
    if bytes.get(1) != Some(&b'=') || !key.is_ascii_alphabetic() {
        return None;
    }
    let value = line.get(2..)?;
    Some((key, value))
}

fn apply_sdp_line(
    key: u8,
    value: &str,
    version: &mut Option<u8>,
    sections: &mut Vec<SdpMediaSection>,
) -> Result<(), SfuError> {
    match key {
        b'v' => {
            let parsed: u8 = value
                .trim()
                .parse()
                .map_err(|_| sdp_err("invalid SDP v= version"))?;
            if parsed != 0 {
                return Err(sdp_err("unsupported SDP version (expected v=0)"));
            }
            *version = Some(parsed);
        }
        b'm' => {
            if sections.len() >= MAX_SDP_MEDIA_SECTIONS {
                return Err(sdp_err("SDP exceeds maximum media section count"));
            }
            let kind = parse_media_kind(value)?;
            sections.push(SdpMediaSection {
                kind,
                mid: None,
                ssrcs: Vec::new(),
                extmaps: Vec::new(),
                rids: Vec::new(),
            });
        }
        b'a' => {
            if let Some(section) = sections.last_mut() {
                parse_attribute_into(value, section);
            }
        }
        // Deliberately ignore o=, c=, s=, t=, b=, etc. to enforce Zero-PII (no IP extraction).
        _ => {}
    }
    Ok(())
}

fn parse_media_kind(value: &str) -> Result<SdpMediaKind, SfuError> {
    let token = value
        .split_ascii_whitespace()
        .next()
        .ok_or_else(|| sdp_err("empty SDP m= line"))?;
    match token {
        "audio" => Ok(SdpMediaKind::Audio),
        "video" => Ok(SdpMediaKind::Video),
        "application" => Ok(SdpMediaKind::Application),
        _ => Err(sdp_err("unsupported SDP media kind")),
    }
}

fn parse_attribute_into(value: &str, section: &mut SdpMediaSection) {
    if let Some(mid) = value.strip_prefix("mid:") {
        let trimmed = mid.trim();
        if !trimmed.is_empty() && trimmed.len() <= 64 {
            section.mid = Some(trimmed.to_owned());
        }
        return;
    }
    if let Some(rest) = value.strip_prefix("ssrc:") {
        if let Some(ssrc_token) = rest.split_ascii_whitespace().next()
            && let Ok(ssrc) = ssrc_token.parse::<u32>()
            && section.ssrcs.len() < MAX_SSRCS_PER_SECTION
            && !section.ssrcs.contains(&ssrc)
        {
            section.ssrcs.push(ssrc);
        }
        return;
    }
    if let Some(rest) = value.strip_prefix("extmap:") {
        parse_extmap_attr(rest, section);
        return;
    }
    if let Some(rest) = value.strip_prefix("rid:")
        && let Some(rid) = rest.split_ascii_whitespace().next()
        && !rid.is_empty()
        && rid.len() <= 32
        && section.rids.len() < MAX_RIDS_PER_SECTION
        && !section.rids.iter().any(|existing| existing == rid)
    {
        section.rids.push(rid.to_owned());
    }
}

fn parse_extmap_attr(rest: &str, section: &mut SdpMediaSection) {
    if section.extmaps.len() >= MAX_EXTMAPS_PER_SECTION {
        return;
    }
    let mut parts = rest.split_ascii_whitespace();
    let Some(id_part) = parts.next() else {
        return;
    };
    let Some(uri_part) = parts.next() else {
        return;
    };
    let id_token = id_part.split('/').next().unwrap_or(id_part);
    let Ok(id) = id_token.parse::<u8>() else {
        return;
    };
    if id == 0 || uri_part.len() > 128 {
        return;
    }
    if !section.extmaps.iter().any(|e| e.id == id) {
        section.extmaps.push(SdpExtmapEntry {
            id,
            uri: uri_part.to_owned(),
        });
    }
}

fn sdp_err(msg: &str) -> SfuError {
    SfuError::InvalidInput {
        message: msg.to_owned(),
    }
}
