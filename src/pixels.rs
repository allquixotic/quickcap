use anyhow::{Result, ensure};

/// Top-down packed BGRA pixels. Alpha is ignored for screen capture.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Frame {
    pub fn nv12(&self) -> Result<Vec<u8>> {
        nv12(self.width, self.height, &self.bgra)
    }
}

fn frame_size(width: u32, height: u32) -> Result<usize> {
    let pixels = u64::from(width) * u64::from(height);
    ensure!(
        width >= 2
            && height >= 2
            && width.is_multiple_of(2)
            && height.is_multiple_of(2)
            && pixels <= (isize::MAX / 4) as u64,
        "Invalid BGRA frame"
    );
    Ok(pixels as usize)
}

pub fn nv12(width: u32, height: u32, bgra: &[u8]) -> Result<Vec<u8>> {
    let size = frame_size(width, height)?;
    ensure!(bgra.len() == size * 4, "Invalid BGRA frame");
    let w = width as usize;
    let mut out = vec![0; size * 3 / 2];
    let (y, uv) = out.split_at_mut(size);
    for ((pair, luma), chroma) in bgra
        .chunks_exact(w * 8)
        .zip(y.chunks_exact_mut(w * 2))
        .zip(uv.chunks_exact_mut(w))
    {
        convert_pair(pair, luma, chroma);
    }
    Ok(out)
}

/// Two rows share a chroma row. Only changed pairs need conversion, even
/// when a pointer move or a blinking caret changes the frame every poll.
pub struct Nv12Cache {
    width: usize,
    previous: Vec<u8>,
    converted: Vec<u8>,
    initialized: bool,
}

impl Nv12Cache {
    pub fn new(width: u32, height: u32) -> Result<Self> {
        let size = frame_size(width, height)?;
        Ok(Self {
            width: width as usize,
            previous: vec![0; size * 4],
            converted: vec![0; size * 3 / 2],
            initialized: false,
        })
    }

    pub fn update(&mut self, bgra: &[u8]) -> Result<Option<Vec<u8>>> {
        ensure!(bgra.len() == self.previous.len(), "Invalid BGRA frame");
        let w = self.width;
        let (y, uv) = self.converted.split_at_mut(bgra.len() / 4);
        let mut changed = false;
        for (((pair, old), luma), chroma) in bgra
            .chunks_exact(w * 8)
            .zip(self.previous.chunks_exact_mut(w * 8))
            .zip(y.chunks_exact_mut(w * 2))
            .zip(uv.chunks_exact_mut(w))
        {
            if !self.initialized || pair != old {
                convert_pair(pair, luma, chroma);
                old.copy_from_slice(pair);
                changed = true;
            }
        }
        self.initialized = true;
        // The encoder may still be reading the previous snapshot.
        Ok(changed.then(|| self.converted.clone()))
    }
}

// Limited-range BT.601. The largest luma sum is 56,228 and the chroma
// dot products are within ±28,560. Narrow lanes allow LLVM to vectorize.
fn convert_pair(pair: &[u8], y: &mut [u8], uv: &mut [u8]) {
    for (&[b, g, r, _], value) in pair.as_chunks::<4>().0.iter().zip(y) {
        *value = ((66 * r as u16 + 129 * g as u16 + 25 * b as u16 + 128) >> 8) as u8 + 16;
    }
    let (top, bottom) = pair.split_at(pair.len() / 2);
    for ((a, b), out) in top
        .as_chunks::<8>()
        .0
        .iter()
        .zip(bottom.as_chunks::<8>().0)
        .zip(uv.as_chunks_mut::<2>().0)
    {
        let average =
            |c: usize| (a[c] as i16 + a[c + 4] as i16 + b[c] as i16 + b[c + 4] as i16) >> 2;
        let (b, g, r) = (average(0), average(1), average(2));
        out[0] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128) as u8;
        out[1] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nv12_limited_range_black_white_and_chroma() {
        let f = |value| {
            Frame {
                width: 2,
                height: 2,
                bgra: vec![value; 16],
            }
            .nv12()
            .unwrap()
        };
        assert_eq!(f(0), [16, 16, 16, 16, 128, 128]);
        assert_eq!(f(255), [235, 235, 235, 235, 128, 128]);
    }

    #[test]
    fn v22_incremental_nv12_matches_scalar_for_still_sparse_and_full_changes() {
        let mut seed = 1u32;
        for (w, h) in [(2, 2), (6, 8), (18, 10), (1920, 1080)] {
            let mut cache = Nv12Cache::new(w, h).unwrap();
            let mut bgra = vec![0; (w * h * 4) as usize];
            let check = |cache: &mut Nv12Cache, pixels: &[u8]| {
                let expected = reference(w, h, pixels);
                assert!(nv12(w, h, pixels).unwrap() == expected);
                assert!(cache.update(pixels).unwrap().unwrap() == expected);
                assert!(cache.update(pixels).unwrap().is_none());
            };
            check(&mut cache, &bgra);
            for byte in &mut bgra {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                *byte = (seed >> 24) as u8;
            }
            check(&mut cache, &bgra);
            bgra[0] ^= 255;
            let last = bgra.len() - 2;
            bgra[last] ^= 127;
            check(&mut cache, &bgra);
            bgra.fill(255);
            check(&mut cache, &bgra);
        }
    }

    #[test]
    fn v1_reject_invalid_nv12_dimensions_and_input_lengths() {
        for (w, h) in [(0, 2), (2, 1), (2, 3), (3, 2), (u32::MAX - 1, u32::MAX - 1)] {
            assert!(Nv12Cache::new(w, h).is_err());
        }
        let mut cache = Nv12Cache::new(2, 2).unwrap();
        assert!(cache.update(&[0; 15]).is_err());
        assert!(cache.update(&[0; 17]).is_err());
        assert!(cache.update(&[0; 16]).unwrap().is_some());
    }

    // Independent 32-bit reference using the original per-pixel equations.
    fn reference(width: u32, height: u32, bgra: &[u8]) -> Vec<u8> {
        let (w, h) = (width as usize, height as usize);
        let mut out = vec![0; w * h * 3 / 2];
        let (y, uv) = out.split_at_mut(w * h);
        y.chunks_mut(w).enumerate().for_each(|(row, line)| {
            for (x, value) in line.iter_mut().enumerate() {
                let p = &bgra[(row * w + x) * 4..];
                *value = (((66 * p[2] as i32 + 129 * p[1] as i32 + 25 * p[0] as i32 + 128) >> 8)
                    + 16)
                    .clamp(0, 255) as u8;
            }
        });
        uv.chunks_mut(w).enumerate().for_each(|(row, line)| {
            for x in (0..w).step_by(2) {
                let (mut r, mut g, mut b) = (0, 0, 0);
                for dy in 0..2 {
                    for dx in 0..2 {
                        let p = &bgra[((row * 2 + dy) * w + x + dx) * 4..];
                        r += p[2] as i32;
                        g += p[1] as i32;
                        b += p[0] as i32;
                    }
                }
                r /= 4;
                g /= 4;
                b /= 4;
                line[x] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
                line[x + 1] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
            }
        });
        out
    }
}
