//! RFC 3550, RFC 8285 (one-byte/two-byte), RFC 6464 Audio-Level, and SVC descriptor parser.

use crate::backend::{SfuError, SfuLayerSelection};

use super::{
    RFC8285_ONE_BYTE_PROFILE, RFC8285_TWO_BYTE_PROFILE_MASK, RFC8285_TWO_BYTE_PROFILE_PREFIX,
    RTP_FIXED_HEADER_MIN_BYTES, RTP_VERSION_2, RtpAudioLevelExtension, RtpExtensionMapping,
    RtpMetadataView, RtpPacketHeaderView, SvcHeaderDescriptor,
};

type ParsedExtensions = (Option<RtpAudioLevelExtension>, Option<SvcHeaderDescriptor>);

/// Parses the 12-byte RFC 3550 fixed RTP header without decrypting or copying payload bytes.
pub fn parse_rtp_fixed_header(packet: &[u8]) -> Result<RtpPacketHeaderView, SfuError> {
    let Some(&[b0, b1, seq0, seq1, ts0, ts1, ts2, ts3, s0, s1, s2, s3]) =
        packet.first_chunk::<RTP_FIXED_HEADER_MIN_BYTES>()
    else {
        return Err(SfuError::InvalidInput {
            message: "RTP packet shorter than 12 bytes".to_owned(),
        });
    };
    let version = b0 >> 6;
    if version != RTP_VERSION_2 {
        return Err(SfuError::InvalidInput {
            message: format!("unsupported RTP version {version}"),
        });
    }
    let csrc_count = b0 & 0x0F;
    let header_len_bytes = RTP_FIXED_HEADER_MIN_BYTES + usize::from(csrc_count) * 4;
    if packet.len() < header_len_bytes {
        return Err(SfuError::InvalidInput {
            message: "RTP packet truncated inside CSRC list".to_owned(),
        });
    }
    Ok(RtpPacketHeaderView {
        version,
        padding: (b0 & 0x20) != 0,
        extension: (b0 & 0x10) != 0,
        csrc_count,
        marker: (b1 & 0x80) != 0,
        payload_type: b1 & 0x7F,
        sequence_number: u16::from_be_bytes([seq0, seq1]),
        timestamp: u32::from_be_bytes([ts0, ts1, ts2, ts3]),
        ssrc: u32::from_be_bytes([s0, s1, s2, s3]),
        header_len_bytes,
    })
}

/// Parses RFC 3550 fixed + CSRC + extension headers and RFC 8285/6464/SVC metadata.
///
/// The encrypted SRTP payload after `total_header_len_bytes` is never inspected or decrypted.
pub fn parse_rtp_packet_metadata(
    packet: &[u8],
    mapping: RtpExtensionMapping,
) -> Result<RtpMetadataView, SfuError> {
    let fixed = parse_rtp_fixed_header(packet)?;
    let csrcs = parse_csrc_list(packet, fixed.header_len_bytes)?;

    let mut extension_profile = None;
    let mut audio_level = None;
    let mut svc_descriptor = None;
    let mut total_header_len_bytes = fixed.header_len_bytes;

    if fixed.extension {
        let (profile, ext_body, ext_end) = slice_extension_header(packet, fixed.header_len_bytes)?;
        extension_profile = Some(profile);
        total_header_len_bytes = ext_end;
        (audio_level, svc_descriptor) = parse_extension_elements(profile, ext_body, mapping)?;
    }

    let payload_len_bytes = packet.len().saturating_sub(total_header_len_bytes);
    Ok(RtpMetadataView {
        fixed,
        csrcs,
        extension_profile,
        audio_level,
        svc_descriptor,
        total_header_len_bytes,
        payload_len_bytes,
    })
}

fn parse_csrc_list(packet: &[u8], csrc_end: usize) -> Result<Vec<u32>, SfuError> {
    if csrc_end == RTP_FIXED_HEADER_MIN_BYTES {
        return Ok(Vec::new());
    }
    let Some(csrc_slice) = packet.get(RTP_FIXED_HEADER_MIN_BYTES..csrc_end) else {
        return Err(SfuError::InvalidInput {
            message: "RTP packet truncated inside CSRC list".to_owned(),
        });
    };
    let mut csrcs = Vec::with_capacity(csrc_slice.len() / 4);
    for chunk in csrc_slice.chunks_exact(4) {
        if let Some(&[b0, b1, b2, b3]) = chunk.first_chunk::<4>() {
            csrcs.push(u32::from_be_bytes([b0, b1, b2, b3]));
        }
    }
    Ok(csrcs)
}

fn slice_extension_header(
    packet: &[u8],
    ext_offset: usize,
) -> Result<(u16, &[u8], usize), SfuError> {
    let ext_body_start = ext_offset
        .checked_add(4)
        .ok_or_else(|| SfuError::InvalidInput {
            message: "RTP extension header offset overflow".to_owned(),
        })?;
    let Some(header_bytes) = packet.get(ext_offset..ext_body_start) else {
        return Err(SfuError::InvalidInput {
            message: "RTP packet truncated inside RFC 3550 extension header".to_owned(),
        });
    };
    let Some(&[p0, p1, l0, l1]) = header_bytes.first_chunk::<4>() else {
        return Err(SfuError::InvalidInput {
            message: "RTP extension header shorter than 4 bytes".to_owned(),
        });
    };
    let profile = u16::from_be_bytes([p0, p1]);
    let word_count = usize::from(u16::from_be_bytes([l0, l1]));
    let ext_body_len = word_count
        .checked_mul(4)
        .ok_or_else(|| SfuError::InvalidInput {
            message: "RTP extension length overflow".to_owned(),
        })?;
    let ext_end =
        ext_body_start
            .checked_add(ext_body_len)
            .ok_or_else(|| SfuError::InvalidInput {
                message: "RTP extension end offset overflow".to_owned(),
            })?;
    let Some(ext_body) = packet.get(ext_body_start..ext_end) else {
        return Err(SfuError::InvalidInput {
            message: "RTP packet truncated inside RFC 3550 extension body".to_owned(),
        });
    };
    Ok((profile, ext_body, ext_end))
}

fn parse_extension_elements(
    profile: u16,
    ext_body: &[u8],
    mapping: RtpExtensionMapping,
) -> Result<ParsedExtensions, SfuError> {
    if profile == RFC8285_ONE_BYTE_PROFILE {
        return parse_rfc8285_one_byte(ext_body, mapping);
    }
    if (profile & RFC8285_TWO_BYTE_PROFILE_MASK) == RFC8285_TWO_BYTE_PROFILE_PREFIX {
        return parse_rfc8285_two_byte(ext_body, mapping);
    }
    Ok((None, None))
}

fn parse_rfc8285_one_byte(
    ext_body: &[u8],
    mapping: RtpExtensionMapping,
) -> Result<ParsedExtensions, SfuError> {
    let mut cursor = 0_usize;
    let mut out: ParsedExtensions = (None, None);
    while let Some(&tag) = ext_body.get(cursor) {
        if tag == 0 {
            cursor += 1;
            continue;
        }
        let id = tag >> 4;
        if id == 15 {
            break;
        }
        let data_len = usize::from(tag & 0x0F) + 1;
        let data_start = cursor + 1;
        let Some(data_end) = data_start.checked_add(data_len) else {
            return Err(truncated_ext_err());
        };
        let Some(data) = ext_body.get(data_start..data_end) else {
            return Err(truncated_ext_err());
        };
        apply_extension_element(id, data, mapping, &mut out)?;
        cursor = data_end;
    }
    Ok(out)
}

fn parse_rfc8285_two_byte(
    ext_body: &[u8],
    mapping: RtpExtensionMapping,
) -> Result<ParsedExtensions, SfuError> {
    let mut cursor = 0_usize;
    let mut out: ParsedExtensions = (None, None);
    while let Some(&id) = ext_body.get(cursor) {
        if id == 0 {
            cursor += 1;
            continue;
        }
        let Some(&len_byte) = ext_body.get(cursor + 1) else {
            return Err(truncated_ext_err());
        };
        let data_start = cursor + 2;
        let Some(data_end) = data_start.checked_add(usize::from(len_byte)) else {
            return Err(truncated_ext_err());
        };
        let Some(data) = ext_body.get(data_start..data_end) else {
            return Err(truncated_ext_err());
        };
        apply_extension_element(id, data, mapping, &mut out)?;
        cursor = data_end;
    }
    Ok(out)
}

fn apply_extension_element(
    id: u8,
    data: &[u8],
    mapping: RtpExtensionMapping,
    out: &mut ParsedExtensions,
) -> Result<(), SfuError> {
    if mapping.audio_level_ext_id == Some(id) {
        out.0 = Some(decode_audio_level(data)?);
    } else if mapping.svc_ext_id == Some(id) {
        out.1 = Some(decode_svc_descriptor(data)?);
    }
    Ok(())
}

fn decode_audio_level(data: &[u8]) -> Result<RtpAudioLevelExtension, SfuError> {
    let Some(&b0) = data.first() else {
        return Err(SfuError::InvalidInput {
            message: "RFC 6464 audio-level extension payload must be >= 1 byte".to_owned(),
        });
    };
    Ok(RtpAudioLevelExtension {
        voice_activity: (b0 & 0x80) != 0,
        audio_level_dbov: b0 & 0x7F,
    })
}

fn decode_svc_descriptor(data: &[u8]) -> Result<SvcHeaderDescriptor, SfuError> {
    let Some(&b0) = data.first() else {
        return Err(SfuError::InvalidInput {
            message: "SVC header extension payload must be >= 1 byte".to_owned(),
        });
    };
    let temporal_raw = b0 & 0x07;
    let spatial_raw = data.get(1).copied().map_or(0, |lid| lid & 0x07);
    Ok(SvcHeaderDescriptor {
        layers: SfuLayerSelection::clamped(spatial_raw, temporal_raw),
        is_keyframe: (b0 & 0x20) != 0,
        start_of_frame: (b0 & 0x80) != 0,
        end_of_frame: (b0 & 0x40) != 0,
        tl0_pic_idx: data.get(2).copied(),
    })
}

fn truncated_ext_err() -> SfuError {
    SfuError::InvalidInput {
        message: "RTP packet truncated inside RFC 8285 extension element".to_owned(),
    }
}
