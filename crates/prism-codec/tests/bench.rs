//! Rough per-frame cost of the host pipeline. Run with:
//! `cargo test --release -p prism-codec --test bench -- --ignored --nocapture`
use std::time::Instant;

use prism_codec::*;

#[test]
#[ignore]
fn pipeline_cost_1080p() {
    let (sw, sh) = (2560usize, 1440usize);
    let mut rgba = vec![0u8; sw * sh * 4];
    let (dw, dh) = fit_dimensions(sw, sh, 1920, 1200);
    let mut img = I420::default();
    img.resize(dw, dh);
    let mut enc = OpenH264Encoder::new(EncoderSettings {
        width: dw as u32,
        height: dh as u32,
        fps: 60,
        bitrate_bps: suggested_bitrate(dw as u32, dh as u32, 60, 0.08),
        fast: true,
    })
    .unwrap();
    let (mut t_conv, mut t_enc, mut bytes) = (0f64, 0f64, 0usize);
    let n = 120;
    for f in 0..n {
        // Simulate a moving window: a band of changing pixels.
        for y in (f * 7 % sh)..((f * 7 % sh) + 200).min(sh) {
            for x in 0..sw {
                let p = (y * sw + x) * 4;
                rgba[p] = (x + f) as u8;
                rgba[p + 1] = (y * 3) as u8;
                rgba[p + 2] = f as u8;
            }
        }
        let t = Instant::now();
        to_i420(&Source { data: &rgba, width: sw, height: sh, stride: sw * 4, order: PixelOrder::Rgba }, &mut img);
        t_conv += t.elapsed().as_secs_f64();
        let t = Instant::now();
        if let Some(e) = enc.encode(&img, f == 0).unwrap() {
            bytes += e.data.len();
        }
        t_enc += t.elapsed().as_secs_f64();
    }
    println!(
        "{sw}x{sh} -> {dw}x{dh}: convert {:.2} ms, encode {:.2} ms per frame, {:.1} KB/frame",
        t_conv * 1000.0 / n as f64,
        t_enc * 1000.0 / n as f64,
        bytes as f64 / n as f64 / 1024.0
    );
}
