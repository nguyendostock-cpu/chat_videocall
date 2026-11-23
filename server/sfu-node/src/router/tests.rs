use crate::backend::{SfuError, SfuLayerSelection};

use super::{
    RFC8285_ONE_BYTE_PROFILE, RtpExtensionMapping, UdpPortRange, parse_rtp_fixed_header,
    parse_rtp_packet_metadata,
};

fn build_rtp_packet_with_ext(
    csrcs: &[u32],
    profile: u16,
    ext_body_padded: &[u8],
    payload: &[u8],
) -> Vec<u8> {
    assert_eq!(ext_body_padded.len() % 4, 0);
    let cc = u8::try_from(csrcs.len()).expect("csrc <= 15");
    let mut pkt = Vec::new();
    pkt.push(0x90 | (cc & 0x0F)); // V=2, P=0, X=1, CC
    pkt.push(0xE0); // M=1, PT=96
    pkt.extend_from_slice(&42_u16.to_be_bytes());
    pkt.extend_from_slice(&90_000_u32.to_be_bytes());
    pkt.extend_from_slice(&0xCAFE_BABE_u32.to_be_bytes());
    for csrc in csrcs {
        pkt.extend_from_slice(&csrc.to_be_bytes());
    }
    pkt.extend_from_slice(&profile.to_be_bytes());
    let words = u16::try_from(ext_body_padded.len() / 4).expect("words fit u16");
    pkt.extend_from_slice(&words.to_be_bytes());
    pkt.extend_from_slice(ext_body_padded);
    pkt.extend_from_slice(payload);
    pkt
}

#[test]
fn parser_extracts_csrc_rfc8285_one_byte_audio_level_and_svc_descriptor() {
    // Arrange: ID=1 (len=1) -> audio level (V=1, dbov=18 => 0x92), ID=2 (len=3) -> SVC (spatial=2, temporal=1, keyframe)
    let ext_body = [
        0x10, 0x92, // ID=1, L=0 (1 byte), V=1 | 18 dBov
        0x00, // 1 byte padding
        0x22, 0xE1, 0x02, 0x4D, // ID=2, L=2 (3 bytes), S|E|I|TID=1, LID=2, TL0=0x4D
        0x00, // padding to 8 bytes (2 words)
    ];
    let srtp_payload = [0xAA_u8, 0xBB, 0xCC, 0xDD];
    let packet = build_rtp_packet_with_ext(
        &[0x1111_2222, 0x3333_4444],
        RFC8285_ONE_BYTE_PROFILE,
        &ext_body,
        &srtp_payload,
    );

    // Act
    let meta = parse_rtp_packet_metadata(&packet, RtpExtensionMapping::default())
        .expect("parse valid rtp with one-byte extensions");

    // Assert
    assert_eq!(meta.fixed.csrc_count, 2);
    assert_eq!(meta.csrcs, vec![0x1111_2222, 0x3333_4444]);
    assert_eq!(meta.extension_profile, Some(RFC8285_ONE_BYTE_PROFILE));
    let audio = meta.audio_level.expect("audio level present");
    assert!(audio.voice_activity);
    assert_eq!(audio.audio_level_dbov, 18);
    let svc = meta.svc_descriptor.expect("svc descriptor present");
    assert_eq!(svc.layers, SfuLayerSelection::clamped(2, 1));
    assert!(svc.is_keyframe);
    assert!(svc.start_of_frame);
    assert!(svc.end_of_frame);
    assert_eq!(svc.tl0_pic_idx, Some(0x4D));
    assert_eq!(meta.payload_len_bytes, srtp_payload.len());
    assert_eq!(&packet[meta.total_header_len_bytes..], &srtp_payload);
}

#[test]
fn parser_supports_rfc8285_two_byte_extensions_and_skips_unknown_profiles() {
    // Arrange two-byte header (profile 0x1000)
    let ext_body = [
        0x00, // padding
        0x01, 0x01, 0x2A, // ID=1, len=1, V=0, dbov=42
        0x02, 0x02, 0x82, 0x05, // ID=2, len=2, TID=2, LID=5 -> clamped spatial=2, temporal=2
    ];
    let pkt_two_byte = build_rtp_packet_with_ext(&[], 0x1000, &ext_body, &[0xDE, 0xAD]);

    // Act
    let meta = parse_rtp_packet_metadata(&pkt_two_byte, RtpExtensionMapping::default())
        .expect("parse valid rtp with two-byte extensions");

    // Assert
    let audio = meta.audio_level.expect("audio level present");
    assert!(!audio.voice_activity);
    assert_eq!(audio.audio_level_dbov, 42);
    let svc = meta.svc_descriptor.expect("svc descriptor present");
    assert_eq!(svc.layers, SfuLayerSelection::clamped(2, 2));
    assert_eq!(meta.payload_len_bytes, 2);

    // Unknown extension profile must still compute exact header boundary
    let pkt_unknown = build_rtp_packet_with_ext(&[], 0x9999, &[1, 2, 3, 4], &[0x01, 0x02, 0x03]);
    let unknown_meta = parse_rtp_packet_metadata(&pkt_unknown, RtpExtensionMapping::default())
        .expect("skip unknown");
    assert!(unknown_meta.audio_level.is_none());
    assert!(unknown_meta.svc_descriptor.is_none());
    assert_eq!(unknown_meta.payload_len_bytes, 3);
}

#[test]
fn parser_rejects_malformed_and_truncated_rtp_packets() {
    // Wrong RTP version (V=1)
    let bad_ver = [0x40_u8; 12];
    assert!(matches!(
        parse_rtp_fixed_header(&bad_ver),
        Err(SfuError::InvalidInput { .. })
    ));

    // Truncated CSRC list (CC=3 -> needs 24 bytes, only 16 provided)
    let mut trunc_csrc = vec![0x83_u8, 0x60];
    trunc_csrc.extend_from_slice(&[0_u8; 14]);
    assert!(matches!(
        parse_rtp_fixed_header(&trunc_csrc),
        Err(SfuError::InvalidInput { .. })
    ));

    // Truncated extension body (declares 4 words = 16 bytes, only 4 provided)
    let mut trunc_ext = vec![0x90_u8, 0x60, 0, 1, 0, 0, 0, 1, 0, 0, 0, 2];
    trunc_ext.extend_from_slice(&RFC8285_ONE_BYTE_PROFILE.to_be_bytes());
    trunc_ext.extend_from_slice(&4_u16.to_be_bytes());
    trunc_ext.extend_from_slice(&[0_u8; 4]);
    assert!(matches!(
        parse_rtp_packet_metadata(&trunc_ext, RtpExtensionMapping::default()),
        Err(SfuError::InvalidInput { .. })
    ));
}

#[test]
fn udp_port_range_rejects_inverted_bounds_and_supports_ephemeral() {
    assert!(UdpPortRange::new(49_999, 40_000).is_err());
    let prod = UdpPortRange::new(40_000, 49_999).expect("valid range");
    assert_eq!(prod.len(), 10_000);
    assert!(!prod.is_empty());

    let eph = UdpPortRange::ephemeral();
    assert_eq!(eph.min_port, 0);
    assert_eq!(eph.max_port, 0);
    assert_eq!(eph.len(), 1);
}
