//! Opus DTX/FEC/RED audio profile and VP9/H.264 adaptive video policy (`US-018`, `US-019`).

/// Opus mono channel count (`US-018`).
pub const OPUS_CHANNELS_MONO: u8 = 1;
/// Opus packetization duration in milliseconds (`20 ms`, `US-018`).
pub const OPUS_PTIME_MS: u16 = 20;
/// Minimum normal speech target bitrate (`16 kbps`, `US-018`).
pub const OPUS_SPEECH_MIN_KBPS: u32 = 16;
/// Default balanced speech target bitrate (`24 kbps`, `US-018`).
pub const OPUS_SPEECH_DEFAULT_KBPS: u32 = 24;
/// Maximum normal speech target bitrate (`32 kbps`, `US-018`).
pub const OPUS_SPEECH_MAX_KBPS: u32 = 32;
/// Maximum silence bitrate under DTX (`< 2 kbps`, `US-018`).
pub const OPUS_SILENCE_MAX_KBPS: u32 = 1;
/// Minimum Audio-First fallback Opus bitrate (`12 kbps`, `US-019`).
pub const OPUS_FALLBACK_MIN_KBPS: u32 = 12;
/// Maximum Audio-First fallback Opus bitrate (`16 kbps`, `US-019`).
pub const OPUS_FALLBACK_MAX_KBPS: u32 = 16;
/// Packet loss threshold above which `RED` redundancy is enabled (`> 3.0%`, `US-018`).
pub const OPUS_RED_ENABLE_LOSS_PCT: f32 = 3.0;

/// Minimum adaptive video height (`360p`, `US-019`).
pub const VIDEO_MIN_HEIGHT_PX: u32 = 360;
/// Maximum adaptive video height (`720p`, `US-019`).
pub const VIDEO_MAX_HEIGHT_PX: u32 = 720;
/// Minimum adaptive video frame rate (`24 fps`, `US-019`).
pub const VIDEO_MIN_FPS: u32 = 24;
/// Maximum adaptive video frame rate (`30 fps`, `US-019`).
pub const VIDEO_MAX_FPS: u32 = 30;
/// Minimum adaptive video bitrate (`250 kbps`, `US-019`).
pub const VIDEO_MIN_BITRATE_KBPS: u32 = 250;
/// Maximum adaptive video bitrate (`900 kbps`, `US-019`).
pub const VIDEO_MAX_BITRATE_KBPS: u32 = 900;

/// Ordered video codec preferences (`VP9` primary, `H264` HW fallback).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VideoCodec {
    Vp9,
    H264,
}

impl VideoCodec {
    /// Canonical SDP RTP payload name.
    #[must_use]
    pub const fn sdp_name(self) -> &'static str {
        match self {
            Self::Vp9 => "VP9",
            Self::H264 => "H264",
        }
    }
}

/// Opus Mono 20 ms voice profile with DTX, In-Band FEC, and conditional RED (`US-018`, `US-019`).
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpusAudioProfile {
    pub channels: u8,
    pub ptime_ms: u16,
    pub dtx: bool,
    pub inband_fec: bool,
    pub red_enabled: bool,
    pub target_speech_bitrate_kbps: u32,
    pub max_silence_bitrate_kbps: u32,
    pub audio_first_fallback: bool,
}

impl Default for OpusAudioProfile {
    fn default() -> Self {
        Self {
            channels: OPUS_CHANNELS_MONO,
            ptime_ms: OPUS_PTIME_MS,
            dtx: true,
            inband_fec: true,
            red_enabled: false,
            target_speech_bitrate_kbps: OPUS_SPEECH_DEFAULT_KBPS,
            max_silence_bitrate_kbps: OPUS_SILENCE_MAX_KBPS,
            audio_first_fallback: false,
        }
    }
}

impl OpusAudioProfile {
    /// Computes the Opus profile for the current packet loss percentage and fallback mode.
    ///
    /// - Normal mode: `16..=32 kbps` speech, `< 2 kbps` silence (`dtx=true`), `inband_fec=true`,
    ///   and `red_enabled = packet_loss_pct > 3.0`.
    /// - Audio-First fallback mode (`US-019`): `12..=16 kbps`, `dtx=true`, `inband_fec=true`,
    ///   and `red_enabled = true`.
    #[must_use]
    pub fn for_network(packet_loss_pct: f32, audio_first_fallback: bool) -> Self {
        let loss = packet_loss_pct.max(0.0);
        if audio_first_fallback {
            let bitrate = if loss > 15.0 {
                OPUS_FALLBACK_MIN_KBPS
            } else if loss > 8.0 {
                14
            } else {
                OPUS_FALLBACK_MAX_KBPS
            };
            return Self {
                channels: OPUS_CHANNELS_MONO,
                ptime_ms: OPUS_PTIME_MS,
                dtx: true,
                inband_fec: true,
                red_enabled: true,
                target_speech_bitrate_kbps: bitrate,
                max_silence_bitrate_kbps: OPUS_SILENCE_MAX_KBPS,
                audio_first_fallback: true,
            };
        }

        let red_enabled = loss > OPUS_RED_ENABLE_LOSS_PCT;
        let bitrate = if loss > OPUS_RED_ENABLE_LOSS_PCT {
            OPUS_SPEECH_MIN_KBPS
        } else if loss > 1.0 {
            OPUS_SPEECH_DEFAULT_KBPS
        } else {
            OPUS_SPEECH_MAX_KBPS
        };
        Self {
            channels: OPUS_CHANNELS_MONO,
            ptime_ms: OPUS_PTIME_MS,
            dtx: true,
            inband_fec: true,
            red_enabled,
            target_speech_bitrate_kbps: bitrate,
            max_silence_bitrate_kbps: OPUS_SILENCE_MAX_KBPS,
            audio_first_fallback: false,
        }
    }

    /// Renders canonical SDP `a=fmtp` parameters for `opus/48000/2` configured in Mono 20 ms mode.
    #[must_use]
    pub fn to_sdp_fmtp(&self) -> String {
        let dtx_flag = u8::from(self.dtx);
        let fec_flag = u8::from(self.inband_fec);
        let max_bps = self.target_speech_bitrate_kbps.saturating_mul(1_000);
        format!(
            "minptime=10;ptime={};useinbandfec={fec_flag};usedtx={dtx_flag};stereo=0;sprop-stereo=0;maxaveragebitrate={max_bps}",
            self.ptime_ms
        )
    }
}

/// Adaptive 1-1 P2P video codec & bitrate profile (`VP9` primary + `H264` HW fallback).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoMediaProfile {
    pub preferred_codecs: [VideoCodec; 2],
    pub target_height_px: u32,
    pub target_fps: u32,
    pub target_bitrate_kbps: u32,
    pub min_height_px: u32,
    pub max_height_px: u32,
    pub min_fps: u32,
    pub max_fps: u32,
    pub min_bitrate_kbps: u32,
    pub max_bitrate_kbps: u32,
}

impl Default for VideoMediaProfile {
    fn default() -> Self {
        Self::for_bandwidth(650, true)
    }
}

impl VideoMediaProfile {
    /// Selects resolution, fps, bitrate, and codec preference within `360p..=720p @ 24..=30fps`,
    /// `250..=900 kbps` (`US-019`).
    #[must_use]
    pub fn for_bandwidth(bandwidth_kbps: u32, prefer_vp9: bool) -> Self {
        let preferred_codecs = if prefer_vp9 {
            [VideoCodec::Vp9, VideoCodec::H264]
        } else {
            [VideoCodec::H264, VideoCodec::Vp9]
        };
        let target_bitrate_kbps =
            bandwidth_kbps.clamp(VIDEO_MIN_BITRATE_KBPS, VIDEO_MAX_BITRATE_KBPS);
        let (target_height_px, target_fps) = if target_bitrate_kbps >= 650 {
            (VIDEO_MAX_HEIGHT_PX, VIDEO_MAX_FPS)
        } else if target_bitrate_kbps >= 420 {
            (480, 28)
        } else {
            (VIDEO_MIN_HEIGHT_PX, VIDEO_MIN_FPS)
        };
        Self {
            preferred_codecs,
            target_height_px,
            target_fps,
            target_bitrate_kbps,
            min_height_px: VIDEO_MIN_HEIGHT_PX,
            max_height_px: VIDEO_MAX_HEIGHT_PX,
            min_fps: VIDEO_MIN_FPS,
            max_fps: VIDEO_MAX_FPS,
            min_bitrate_kbps: VIDEO_MIN_BITRATE_KBPS,
            max_bitrate_kbps: VIDEO_MAX_BITRATE_KBPS,
        }
    }
}

/// Combined audio + optional video media profile applied to the WebRTC Media Plane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallMediaProfile {
    pub audio: OpusAudioProfile,
    pub video: Option<VideoMediaProfile>,
}

impl CallMediaProfile {
    /// Builds the combined audio/video profile for a call based on network metrics and fallback state.
    #[must_use]
    pub fn evaluate(
        video_requested: bool,
        bandwidth_kbps: u32,
        packet_loss_pct: f32,
        audio_first_fallback: bool,
        prefer_vp9: bool,
    ) -> Self {
        let audio = OpusAudioProfile::for_network(packet_loss_pct, audio_first_fallback);
        let video = if video_requested && !audio_first_fallback {
            Some(VideoMediaProfile::for_bandwidth(bandwidth_kbps, prefer_vp9))
        } else {
            None
        };
        Self { audio, video }
    }
}
