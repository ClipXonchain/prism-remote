//! Video pipeline pieces for the host: colour conversion and H.264 encoding.
//!
//! The encoder is tuned for interactive remote desktop rather than recording:
//! no B-frames (baseline profile), screen-content mode, frame skipping under
//! rate pressure and on-demand IDR frames for fast recovery and late joiners.
//!
//! The software path uses Cisco's OpenH264 (BSD-licensed, built from source),
//! which works identically on Windows and macOS. Hardware encoders can be added
//! behind the same [`VideoEncoder`] trait.

pub mod convert;

use std::time::Instant;

use anyhow::{Context, Result};
use openh264::encoder::{
    BitRate, Complexity, Encoder, EncoderConfig, FrameRate, FrameType, IntraFramePeriod, Profile, QpRange,
    RateControlMode, SpsPpsStrategy, UsageType, VuiConfig,
};
use openh264::formats::YUVSlices;
use openh264::OpenH264API;

pub use convert::{fit_dimensions, to_i420, I420, PixelOrder, Source};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EncoderSettings {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_bps: u32,
    /// Favour encode speed over compression efficiency.
    pub fast: bool,
}

#[derive(Debug, Clone)]
pub struct EncodedFrame {
    /// H.264 Annex-B byte stream (start codes included). Keyframes carry SPS/PPS.
    pub data: Vec<u8>,
    pub keyframe: bool,
    pub encode_ms: f32,
}

pub trait VideoEncoder: Send {
    /// Encodes one frame. Returns `None` when the encoder chose to skip it.
    fn encode(&mut self, frame: &I420, force_keyframe: bool) -> Result<Option<EncodedFrame>>;
    fn settings(&self) -> EncoderSettings;
    fn name(&self) -> &'static str;
}

pub struct OpenH264Encoder {
    inner: Encoder,
    settings: EncoderSettings,
}

impl OpenH264Encoder {
    pub fn new(settings: EncoderSettings) -> Result<Self> {
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 4) as u16;
        let config = EncoderConfig::new()
            .usage_type(UsageType::ScreenContentRealTime)
            .profile(Profile::Baseline)
            .rate_control_mode(RateControlMode::Bitrate)
            .bitrate(BitRate::from_bps(settings.bitrate_bps))
            .max_frame_rate(FrameRate::from_hz(settings.fps as f32))
            .skip_frames(true)
            .complexity(if settings.fast { Complexity::Low } else { Complexity::Medium })
            .qp(QpRange::new(12, 42))
            .sps_pps_strategy(SpsPpsStrategy::ConstantId)
            // Long GOP: QUIC is reliable, keyframes are requested on demand.
            .intra_frame_period(IntraFramePeriod::from_num_frames(settings.fps.max(1) * 20))
            .scene_change_detect(true)
            // AQ and background detection are unsupported in screen-content mode.
            .adaptive_quantization(false)
            .background_detection(false)
            .num_threads(threads)
            .vui(VuiConfig::bt709());
        let inner = Encoder::with_api_config(OpenH264API::from_source(), config).context("creating OpenH264 encoder")?;
        Ok(Self { inner, settings })
    }
}

impl VideoEncoder for OpenH264Encoder {
    fn encode(&mut self, frame: &I420, force_keyframe: bool) -> Result<Option<EncodedFrame>> {
        let started = Instant::now();
        if force_keyframe {
            self.inner.force_intra_frame();
        }
        let (w, h) = (frame.width, frame.height);
        let src = YUVSlices::new((&frame.y, &frame.u, &frame.v), (w, h), (w, w / 2, w / 2));
        let bitstream = self.inner.encode(&src).context("encoding frame")?;
        let frame_type = bitstream.frame_type();
        if matches!(frame_type, FrameType::Skip | FrameType::Invalid) {
            return Ok(None);
        }
        let data = bitstream.to_vec();
        if data.is_empty() {
            return Ok(None);
        }
        Ok(Some(EncodedFrame {
            data,
            keyframe: matches!(frame_type, FrameType::IDR | FrameType::I),
            encode_ms: started.elapsed().as_secs_f32() * 1000.0,
        }))
    }

    fn settings(&self) -> EncoderSettings {
        self.settings
    }

    fn name(&self) -> &'static str {
        "OpenH264 (software)"
    }
}

/// Bitrate heuristic for screen content: bits per pixel per frame, clamped.
pub fn suggested_bitrate(width: u32, height: u32, fps: u32, bpp: f32) -> u32 {
    let raw = width as f32 * height as f32 * fps as f32 * bpp;
    raw.clamp(1_500_000.0, 40_000_000.0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_keyframe_with_sps() {
        let (w, h) = (320usize, 240usize);
        let mut img = I420::default();
        img.resize(w, h);
        for (i, p) in img.y.iter_mut().enumerate() {
            *p = (i % 251) as u8;
        }
        let mut enc = OpenH264Encoder::new(EncoderSettings { width: w as u32, height: h as u32, fps: 30, bitrate_bps: 2_000_000, fast: true }).unwrap();
        let f = enc.encode(&img, true).unwrap().expect("first frame must not be skipped");
        assert!(f.keyframe);
        // Annex-B start code followed by an SPS NAL (type 7).
        let sps = f.data.windows(5).any(|w| w[..4] == [0, 0, 0, 1] && w[4] & 0x1f == 7);
        assert!(sps, "keyframe should carry SPS");
    }
}
