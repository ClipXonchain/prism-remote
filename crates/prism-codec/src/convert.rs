//! RGBA/BGRA → I420 (YUV 4:2:0) conversion with optional downscaling.
//!
//! Uses BT.709 limited-range coefficients in 8.8 fixed point, which matches the
//! VUI the encoder writes, so colours decode correctly in every browser engine.
//! Work is split into horizontal bands processed in parallel.

/// A planar I420 image with tightly packed planes.
#[derive(Debug, Clone, Default)]
pub struct I420 {
    pub width: usize,
    pub height: usize,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

impl I420 {
    pub fn resize(&mut self, width: usize, height: usize) {
        assert!(width % 2 == 0 && height % 2 == 0, "I420 dimensions must be even");
        if self.width != width || self.height != height {
            self.width = width;
            self.height = height;
            self.y = vec![0; width * height];
            self.u = vec![128; width * height / 4];
            self.v = vec![128; width * height / 4];
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelOrder {
    Rgba,
    Bgra,
}

/// Describes a packed 32-bit source image.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    pub data: &'a [u8],
    pub width: usize,
    pub height: usize,
    /// Bytes per row (≥ width * 4).
    pub stride: usize,
    pub order: PixelOrder,
}

/// Picks output dimensions that fit inside `max_width`×`max_height`, keep the
/// aspect ratio and are even (H.264 4:2:0 needs even sizes).
pub fn fit_dimensions(width: usize, height: usize, max_width: usize, max_height: usize) -> (usize, usize) {
    let mut w = width as f64;
    let mut h = height as f64;
    if max_width > 0 && w > max_width as f64 {
        h *= max_width as f64 / w;
        w = max_width as f64;
    }
    if max_height > 0 && h > max_height as f64 {
        w *= max_height as f64 / h;
        h = max_height as f64;
    }
    let even = |v: f64| ((v.round() as usize).max(2)) & !1;
    (even(w), even(h))
}

#[inline(always)]
fn luma(r: i32, g: i32, b: i32) -> u8 {
    (((47 * r + 157 * g + 16 * b + 128) >> 8) + 16) as u8
}

#[inline(always)]
fn chroma(r: i32, g: i32, b: i32) -> (u8, u8) {
    let u = ((-26 * r - 87 * g + 112 * b + 128) >> 8) + 128;
    let v = ((112 * r - 102 * g - 10 * b + 128) >> 8) + 128;
    (u.clamp(0, 255) as u8, v.clamp(0, 255) as u8)
}

/// Converts (and if needed scales) `src` into `dst`, whose size must already
/// be set with [`I420::resize`].
pub fn to_i420(src: &Source<'_>, dst: &mut I420) {
    assert!(src.stride >= src.width * 4);
    assert!(src.data.len() >= src.stride * (src.height - 1) + src.width * 4);
    let dw = dst.width;
    let dh = dst.height;

    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 8);
    // Bands are a multiple of 2 rows so each band owns whole chroma rows.
    let band_rows = (dh.div_ceil(threads) + 1) & !1;

    let y_chunks = dst.y.chunks_mut(band_rows * dw);
    let u_chunks = dst.u.chunks_mut(band_rows / 2 * dw / 2);
    let v_chunks = dst.v.chunks_mut(band_rows / 2 * dw / 2);

    std::thread::scope(|scope| {
        for (band, ((y, u), v)) in y_chunks.zip(u_chunks).zip(v_chunks).enumerate() {
            let row0 = band * band_rows;
            let src = *src;
            scope.spawn(move || convert_band(&src, dw, dh, row0, y, u, v));
        }
    });
}

fn convert_band(src: &Source<'_>, dw: usize, dh: usize, row0: usize, y: &mut [u8], u: &mut [u8], v: &mut [u8]) {
    let (ri, bi) = match src.order {
        PixelOrder::Rgba => (0usize, 2usize),
        PixelOrder::Bgra => (2, 0),
    };
    let scaled = src.width != dw || src.height != dh;
    // 16.16 fixed-point step through the source.
    let step_x = ((src.width as u64) << 16) / dw as u64;
    let step_y = ((src.height as u64) << 16) / dh as u64;
    let sx_max = src.width - 1;
    let sy_max = src.height - 1;
    let data = src.data;
    let stride = src.stride;

    // Fetch one output pixel as RGB, averaging a 2×2 source block when downscaling.
    let fetch = |ox: usize, oy: usize| -> (i32, i32, i32) {
        if !scaled {
            let p = oy * stride + ox * 4;
            return (data[p + ri] as i32, data[p + 1] as i32, data[p + bi] as i32);
        }
        let sx = (((ox as u64 * step_x) >> 16) as usize).min(sx_max);
        let sy = (((oy as u64 * step_y) >> 16) as usize).min(sy_max);
        let sx1 = (sx + 1).min(sx_max);
        let sy1 = (sy + 1).min(sy_max);
        let p00 = sy * stride + sx * 4;
        let p01 = sy * stride + sx1 * 4;
        let p10 = sy1 * stride + sx * 4;
        let p11 = sy1 * stride + sx1 * 4;
        let avg = |c: usize| {
            (data[p00 + c] as i32 + data[p01 + c] as i32 + data[p10 + c] as i32 + data[p11 + c] as i32 + 2) >> 2
        };
        (avg(ri), avg(1), avg(bi))
    };

    let rows = y.len() / dw;
    let cw = dw / 2;
    let mut r = 0;
    while r < rows {
        let oy = row0 + r;
        if oy >= dh {
            break;
        }
        let (ya, yb) = y[r * dw..(r + 2) * dw].split_at_mut(dw);
        let crow = r / 2;
        let uline = &mut u[crow * cw..(crow + 1) * cw];
        let vline = &mut v[crow * cw..(crow + 1) * cw];
        for cx in 0..cw {
            let ox = cx * 2;
            let (r0, g0, b0) = fetch(ox, oy);
            let (r1, g1, b1) = fetch(ox + 1, oy);
            let (r2, g2, b2) = fetch(ox, oy + 1);
            let (r3, g3, b3) = fetch(ox + 1, oy + 1);
            ya[ox] = luma(r0, g0, b0);
            ya[ox + 1] = luma(r1, g1, b1);
            yb[ox] = luma(r2, g2, b2);
            yb[ox + 1] = luma(r3, g3, b3);
            let (uu, vv) = chroma((r0 + r1 + r2 + r3 + 2) >> 2, (g0 + g1 + g2 + g3 + 2) >> 2, (b0 + b1 + b2 + b3 + 2) >> 2);
            uline[cx] = uu;
            vline[cx] = vv;
        }
        r += 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_aspect_and_even() {
        assert_eq!(fit_dimensions(3840, 2160, 1920, 0), (1920, 1080));
        assert_eq!(fit_dimensions(2880, 1800, 1920, 0), (1920, 1200));
        assert_eq!(fit_dimensions(1365, 767, 0, 0), (1364, 766));
    }

    #[test]
    fn white_and_black() {
        let (w, h) = (8usize, 6usize);
        let mut px = vec![255u8; w * h * 4];
        for p in px.chunks_mut(4).take(w * h / 2) {
            p[0] = 0;
            p[1] = 0;
            p[2] = 0;
        }
        let src = Source { data: &px, width: w, height: h, stride: w * 4, order: PixelOrder::Rgba };
        let mut out = I420::default();
        out.resize(w, h);
        to_i420(&src, &mut out);
        assert_eq!(out.y[0], 16);
        assert_eq!(*out.y.last().unwrap(), 235);
        assert!(out.u.iter().all(|&c| (127..=129).contains(&c)));
    }

    #[test]
    fn downscale_runs() {
        let px = vec![100u8; 1920 * 1080 * 4];
        let src = Source { data: &px, width: 1920, height: 1080, stride: 1920 * 4, order: PixelOrder::Bgra };
        let mut out = I420::default();
        let (w, h) = fit_dimensions(1920, 1080, 1280, 0);
        out.resize(w, h);
        to_i420(&src, &mut out);
        assert_eq!(out.y.len(), 1280 * 720);
    }
}
