//! Shrink a raw screen capture into a thumbnail.
//!
//! grim's own `-s` costs about 250 ms of CPU per capture whatever the size asked for, against
//! about 15 ms for the capture itself (measured 2026-11-04, 2560x1440: a game stuttered). So
//! Linux takes the capture unscaled as PPM and averages it down here.

use crate::error::{Error, Result};

const JPEG_QUALITY: u8 = 75;

/// A binary PPM (P6, 8 bits per channel) as a JPEG at most `max_width` wide.
pub fn ppm_to_jpeg(ppm: &[u8], max_width: u32) -> Result<Vec<u8>> {
    let (width, height, rgb) = parse_ppm(ppm)?;
    let (out_w, out_h, small) = shrink(rgb, width, height, max_width);
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY)
        .encode(&small, out_w, out_h, image::ExtendedColorType::Rgb8)
        .map_err(|e| Error::internal(format!("thumbnail: {e}")))?;
    Ok(jpeg)
}

fn parse_ppm(ppm: &[u8]) -> Result<(u32, u32, &[u8])> {
    let bad = || Error::not_found("The capture isn't a whole PPM image");
    let mut at = 0;
    let mut token = || -> Option<&[u8]> {
        loop {
            match ppm.get(at)? {
                b'#' => at += ppm[at..].iter().position(|&b| b == b'\n')? + 1,
                b if b.is_ascii_whitespace() => at += 1,
                _ => break,
            }
        }
        let start = at;
        while !ppm.get(at)?.is_ascii_whitespace() {
            at += 1;
        }
        Some(&ppm[start..at])
    };
    let number = |t: Option<&[u8]>| -> Option<u32> { std::str::from_utf8(t?).ok()?.parse().ok() };
    if token() != Some(b"P6".as_slice()) {
        return Err(bad());
    }
    let width = number(token()).filter(|w| *w > 0).ok_or_else(bad)?;
    let height = number(token()).filter(|h| *h > 0).ok_or_else(bad)?;
    if number(token()) != Some(255) {
        return Err(bad());
    }
    // One whitespace byte ends the header; the pixels start right after it
    let rgb = ppm.get(at + 1..).ok_or_else(bad)?;
    let need = (width as u64)
        .checked_mul(height as u64)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(bad)?;
    if (rgb.len() as u64) < need {
        return Err(bad());
    }
    Ok((width, height, &rgb[..need as usize]))
}

/// Average whole blocks of pixels: the smallest whole factor that fits `max_width`. Rows are
/// read in order, so this stays cache friendly on a full frame.
fn shrink(rgb: &[u8], width: u32, height: u32, max_width: u32) -> (u32, u32, Vec<u8>) {
    let factor = width.div_ceil(max_width.max(1)).max(1);
    if factor == 1 {
        return (width, height, rgb.to_vec());
    }
    let (out_w, out_h) = (width / factor, (height / factor).max(1));
    let (w, f) = (width as usize, factor as usize);
    let divisor = (f * f.min(height as usize)) as u32;
    let mut out = Vec::with_capacity(out_w as usize * out_h as usize * 3);
    let mut sums = vec![0u32; out_w as usize * 3];
    for block in rgb
        .chunks_exact(w * 3 * f.min(height as usize))
        .take(out_h as usize)
    {
        sums.fill(0);
        for row in block.chunks_exact(w * 3) {
            for (x, px) in row
                .as_chunks::<3>()
                .0
                .iter()
                .take(out_w as usize * f)
                .enumerate()
            {
                let s = &mut sums[x / f * 3..x / f * 3 + 3];
                s[0] += u32::from(px[0]);
                s[1] += u32::from(px[1]);
                s[2] += u32::from(px[2]);
            }
        }
        out.extend(sums.iter().map(|s| (s / divisor) as u8));
    }
    (out_w, out_h, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ppm(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        for y in 0..h {
            for x in 0..w {
                out.extend(f(x, y));
            }
        }
        out
    }

    #[test]
    fn a_full_frame_becomes_a_jpeg_within_the_width() {
        let jpeg = ppm_to_jpeg(&ppm(2560, 1440, |x, _| [(x % 256) as u8, 0, 0]), 480).unwrap();
        let img = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).unwrap();
        assert_eq!((img.width(), img.height()), (426, 240));
    }

    #[test]
    fn blocks_are_averaged() {
        let (w, h, out) = shrink(
            &[0, 0, 0, 100, 100, 100, 200, 200, 200, 100, 100, 100],
            2,
            2,
            1,
        );
        assert_eq!((w, h), (1, 1));
        assert_eq!(out, vec![100, 100, 100]);
    }

    #[test]
    fn a_small_frame_is_kept_as_it_is() {
        let (w, h, out) = shrink(&[1, 2, 3], 1, 1, 480);
        assert_eq!((w, h, out), (1, 1, vec![1, 2, 3]));
    }

    #[test]
    fn a_wide_thin_frame_keeps_a_row() {
        let rgb = vec![50u8; 3000 * 2 * 3];
        let (w, h, out) = shrink(&rgb, 3000, 2, 480);
        assert_eq!((w, h), (428, 1));
        assert_eq!(out.len(), 428 * 3);
        assert!(out.iter().all(|&b| b == 50));
    }

    #[test]
    fn what_isnt_a_whole_ppm_is_refused() {
        for bad in [
            &b"P5\n1 1\n255\nabc"[..],
            b"P6\n2 2\n255\nabc",
            b"P6\n0 2\n255\n",
            b"P6\n1 1\n65535\nabcdef",
            b"",
        ] {
            assert!(ppm_to_jpeg(bad, 480).is_err());
        }
    }

    /// By hand, with a real capture: `grim -t ppm f.ppm; PV_PPM=f.ppm cargo test --release -p
    /// pyrovision-host-core shrink_timing -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn shrink_timing() {
        let ppm = std::fs::read(std::env::var("PV_PPM").unwrap()).unwrap();
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let jpeg = ppm_to_jpeg(&ppm, 480).unwrap();
            println!("{:?}, {} bytes", t.elapsed(), jpeg.len());
        }
    }

    #[test]
    fn a_comment_in_the_header_is_skipped() {
        let jpeg = ppm_to_jpeg(b"P6\n# grim\n1 1\n255\nabc", 480).unwrap();
        assert!(jpeg.starts_with(&[0xFF, 0xD8]));
    }
}
