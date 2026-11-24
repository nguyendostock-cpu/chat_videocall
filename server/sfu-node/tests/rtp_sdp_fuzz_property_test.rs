//! Deterministic seeded fuzzing & property-based tests for `rtp_parser.rs` & `sdp_metadata.rs`
//! (`SEC-G2-L03`, `ADR-010`, `<= 360` lines, `0` panics on malformed/truncated byte streams).

use chat_sfu_node::router::{
    MAX_SDP_BYTES, RFC8285_ONE_BYTE_PROFILE, RFC8285_TWO_BYTE_PROFILE_PREFIX, RtpExtensionMapping,
    SdpMediaKind, parse_rtp_fixed_header, parse_rtp_packet_metadata, parse_sdp_metadata,
};

/// Deterministic 64-bit `SplitMix64` PRNG so every fuzz run is 100% reproducible in CI.
struct SeededRng {
    state: u64,
}

impl SeededRng {
    const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    const fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_usize(&mut self, upper_exclusive: usize) -> usize {
        if upper_exclusive == 0 {
            return 0;
        }
        usize::try_from(self.next_u64() % (upper_exclusive as u64)).unwrap_or(0)
    }

    fn fill_bytes(&mut self, buf: &mut [u8]) {
        for chunk in buf.chunks_mut(8) {
            let word = self.next_u64().to_le_bytes();
            for (dst, src) in chunk.iter_mut().zip(word.iter()) {
                *dst = *src;
            }
        }
    }
}

#[test]
fn rtp_parser_fuzz_random_and_mutated_packets_never_panic() {
    // Arrange
    let mut rng = SeededRng::new(0x5EC0_6203_CAFE_BABE);
    let mappings = [
        RtpExtensionMapping::default(),
        RtpExtensionMapping {
            audio_level_ext_id: Some(14),
            svc_ext_id: Some(1),
        },
        RtpExtensionMapping {
            audio_level_ext_id: None,
            svc_ext_id: None,
        },
    ];

    // Act & Assert: 4,000 random byte buffers of lengths 0..=256 (including all small sizes)
    for iter in 0..4_000_usize {
        let len = if iter < 64 { iter } else { rng.next_usize(257) };
        let mut buf = vec![0_u8; len];
        rng.fill_bytes(&mut buf);

        // Bias half the corpus toward RTP v2 + extension bit to exercise deep extension loops
        if iter % 2 == 0 && !buf.is_empty() {
            buf[0] = (2 << 6) | (buf[0] & 0x3F);
            if iter % 4 == 0 {
                buf[0] |= 0x10; // Set X (extension) bit
            }
        }

        let mapping = mappings[iter % mappings.len()];
        let _ = parse_rtp_fixed_header(&buf);
        if let Ok(meta) = parse_rtp_packet_metadata(&buf, mapping) {
            // Property invariants: header + payload always equals packet length; layers clamped 0..=2
            assert_eq!(meta.fixed.version, 2);
            assert_eq!(
                meta.total_header_len_bytes + meta.payload_len_bytes,
                buf.len()
            );
            assert_eq!(meta.csrcs.len(), usize::from(meta.fixed.csrc_count));
            if let Some(svc) = meta.svc_descriptor {
                assert!(svc.layers.spatial <= 2);
                assert!(svc.layers.temporal <= 2);
            }
            if let Some(audio) = meta.audio_level {
                assert!(audio.audio_level_dbov <= 127);
            }
        }
    }
}

#[test]
fn rtp_parser_handles_every_truncation_prefix_of_valid_one_byte_and_two_byte_ext_packets() {
    // Arrange: valid one-byte (0xBEDE) and two-byte (0x1000) RTP packets with CSRC + extensions
    let mut one_byte_pkt = vec![
        0x91, 0xE0, 0x00, 0x0A, 0x00, 0x00, 0xBB, 0x80, 0x11, 0x22, 0x33, 0x44, 0xAA, 0xBB, 0xCC,
        0xDD,
    ];
    one_byte_pkt.extend_from_slice(&RFC8285_ONE_BYTE_PROFILE.to_be_bytes());
    one_byte_pkt.extend_from_slice(&2_u16.to_be_bytes());
    one_byte_pkt.extend_from_slice(&[0x10, 0x99, 0x22, 0xE2, 0x02, 0x7F, 0x00, 0x00]);
    one_byte_pkt.extend_from_slice(b"encrypted-srtp-payload");

    let mut two_byte_pkt = vec![
        0x90, 0x60, 0x01, 0x02, 0x00, 0x01, 0x00, 0x00, 0x55, 0x66, 0x77, 0x88,
    ];
    two_byte_pkt.extend_from_slice(&RFC8285_TWO_BYTE_PROFILE_PREFIX.to_be_bytes());
    two_byte_pkt.extend_from_slice(&2_u16.to_be_bytes());
    two_byte_pkt.extend_from_slice(&[0x01, 0x01, 0xA5, 0x02, 0x03, 0xE1, 0x01, 0x09]);
    two_byte_pkt.extend_from_slice(b"opaque");

    let mapping = RtpExtensionMapping::default();

    // Act & Assert: every truncated prefix before full header returns Err without panic
    for pkt in [&one_byte_pkt, &two_byte_pkt] {
        let full = parse_rtp_packet_metadata(pkt, mapping).expect("full packet valid");
        for cut in 0..full.total_header_len_bytes {
            assert!(
                parse_rtp_packet_metadata(&pkt[..cut], mapping).is_err(),
                "truncated prefix len={cut} must return Err"
            );
        }
        // Any cut inside or after payload remains valid and preserves exact byte accounting
        for cut in full.total_header_len_bytes..=pkt.len() {
            let parsed = parse_rtp_packet_metadata(&pkt[..cut], mapping).expect("header intact");
            assert_eq!(parsed.payload_len_bytes, cut - full.total_header_len_bytes);
        }
    }
}

#[test]
fn sdp_metadata_parser_extracts_non_pii_routing_metadata() {
    // Arrange
    let valid_sdp = concat!(
        "v=0\r\n",
        "o=- 4611731400430051336 2 IN IP4 203.0.113.55\r\n",
        "s=-\r\n",
        "c=IN IP4 203.0.113.55\r\n",
        "t=0 0\r\n",
        "m=audio 9 UDP/TLS/RTP/SAVPF 111\r\n",
        "a=mid:0\r\n",
        "a=extmap:1 urn:ietf:params:rtp-hdrext:ssrc-audio-level\r\n",
        "a=ssrc:1001 cname:secret\r\n",
        "a=candidate:1 1 UDP 2122252543 198.51.100.42 54321 typ host\r\n",
        "m=video 9 UDP/TLS/RTP/SAVPF 96\r\n",
        "a=mid:1\r\n",
        "a=extmap:2 http://www.webrtc.org/experiments/rtp-hdrext/abs-send-time\r\n",
        "a=rid:q send\r\n",
        "a=rid:h send\r\n",
        "a=ssrc:2002 cname:secret\r\n",
    );

    // Act
    let parsed = parse_sdp_metadata(valid_sdp.as_bytes()).unwrap();
    let serialized = serde_json::to_string(&parsed).unwrap();

    // Assert: Zero-PII & accurate metadata
    assert_eq!(parsed.version, 0);
    assert_eq!(parsed.media_sections.len(), 2);
    assert_eq!(parsed.media_sections[0].kind, SdpMediaKind::Audio);
    assert_eq!(parsed.media_sections[0].ssrcs, vec![1001]);
    assert_eq!(parsed.media_sections[1].kind, SdpMediaKind::Video);
    assert_eq!(parsed.media_sections[1].rids, vec!["q", "h"]);
    assert!(!serialized.contains("203.0.113.55"));
    assert!(!serialized.contains("198.51.100.42"));
}

#[test]
fn sdp_metadata_parser_fuzz_random_and_adversarial_inputs_never_panic() {
    // Arrange
    let mut rng = SeededRng::new(0x5D90_F022_1337_0042);
    let oversized = vec![b'a'; MAX_SDP_BYTES + 1];
    assert!(parse_sdp_metadata(&oversized).is_err());
    assert!(parse_sdp_metadata(b"").is_err());

    let line_templates = [
        "v=0\r\n",
        "v=99\n",
        "m=video 9 RTP/SAVPF 96\n",
        "m=audio 9 RTP/SAVPF 111\r\n",
        "m=bogus 0\n",
        "a=mid:screen\n",
        "a=ssrc:4294967295 cname:x\n",
        "a=ssrc:notanumber\n",
        "a=extmap:0 invalid\n",
        "a=extmap:1/sendonly urn:test\n",
        "a=rid:high send\n",
        "garbage-without-equals\n",
        "=\n",
    ];

    // Act & Assert: 2,000 random malformed/UTF-8/mutated SDP inputs
    for iter in 0..2_000_usize {
        if iter % 2 == 0 {
            let len = rng.next_usize(384);
            let mut raw = vec![0_u8; len];
            rng.fill_bytes(&mut raw);
            let _ = parse_sdp_metadata(&raw);
        } else {
            let line_count = rng.next_usize(32);
            let mut sdp = String::new();
            for _ in 0..line_count {
                let tpl = line_templates[rng.next_usize(line_templates.len())];
                sdp.push_str(tpl);
            }
            let _ = parse_sdp_metadata(sdp.as_bytes());
        }
    }
}
