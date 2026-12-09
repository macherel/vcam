// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Turns vcam's YUYV frames into what the app asked for: another size (centre crop to the same
//! aspect ratio, then nearest-neighbour scaling) and NV12 or YUY2. Plain Rust, tested on any OS.

/// Pixel formats the virtual camera offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Nv12,
    Yuy2,
}

impl Format {
    /// Bytes in one frame of `width` x `height`.
    pub fn frame_len(self, width: u32, height: u32) -> usize {
        let px = width as usize * height as usize;
        match self {
            Format::Nv12 => px * 3 / 2,
            Format::Yuy2 => px * 2,
        }
    }

    /// Bytes per row of the (first) plane.
    pub fn stride(self, width: u32) -> u32 {
        match self {
            Format::Nv12 => width,
            Format::Yuy2 => width * 2,
        }
    }
}

/// Black: shown while vcam isn't sending frames.
pub fn fill_black(format: Format, width: u32, height: u32, out: &mut [u8]) {
    match format {
        Format::Yuy2 => {
            for px in out.as_chunks_mut::<4>().0 {
                px.copy_from_slice(&[16, 128, 16, 128]);
            }
        }
        Format::Nv12 => {
            let luma = width as usize * height as usize;
            out[..luma].fill(16);
            out[luma..].fill(128);
        }
    }
}

/// Writes the YUYV frame `src` (`sw` x `sh`) into `out` as `format` at `dw` x `dh`. `scratch`
/// holds the resized YUYV frame when converting to NV12 at another size.
pub fn convert(
    src: &[u8],
    (sw, sh): (u32, u32),
    format: Format,
    (dw, dh): (u32, u32),
    out: &mut [u8],
    scratch: &mut Vec<u8>,
) {
    let same_size = (sw, sh) == (dw, dh);
    match format {
        Format::Yuy2 if same_size => out.copy_from_slice(&src[..out.len()]),
        Format::Yuy2 => scale_yuyv(src, (sw, sh), out, (dw, dh)),
        Format::Nv12 if same_size => yuyv_to_nv12(src, dw, dh, out),
        Format::Nv12 => {
            scratch.resize(dw as usize * dh as usize * 2, 0);
            scale_yuyv(src, (sw, sh), scratch, (dw, dh));
            yuyv_to_nv12(scratch, dw, dh, out);
        }
    }
}

/// Nearest-neighbour scaling of a YUYV image by pixel pairs, after cropping the source to the
/// destination's aspect ratio (centred), so nothing is stretched.
fn scale_yuyv(src: &[u8], (sw, sh): (u32, u32), dst: &mut [u8], (dw, dh): (u32, u32)) {
    // Crop: the largest centred source region with the destination's aspect ratio.
    let (sw64, sh64, dw64, dh64) = (sw as u64, sh as u64, dw as u64, dh as u64);
    let (cw, ch) = if sw64 * dh64 > sh64 * dw64 {
        ((sh64 * dw64 / dh64) as u32 & !1, sh) // source is wider: crop the sides
    } else {
        (sw, (sw64 * dh64 / dw64) as u32) // source is taller: crop top and bottom
    };
    let (cx, cy) = (((sw - cw) / 2) & !1, (sh - ch) / 2);
    let (src_pairs, dst_pairs) = ((cw / 2) as usize, (dw / 2) as usize);
    let src_stride = sw as usize * 2;
    for (y, row) in dst
        .chunks_exact_mut(dw as usize * 2)
        .take(dh as usize)
        .enumerate()
    {
        let sy = cy as usize + y * ch as usize / dh as usize;
        let src_row = &src[sy * src_stride + cx as usize * 2..];
        for (p, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let sp = p * src_pairs / dst_pairs;
            px.copy_from_slice(&src_row[sp * 4..sp * 4 + 4]);
        }
    }
}

/// Packed YUYV -> NV12: the Y plane, then interleaved U/V at half resolution (averaging each pair
/// of rows).
fn yuyv_to_nv12(src: &[u8], w: u32, h: u32, out: &mut [u8]) {
    let (w, h) = (w as usize, h as usize);
    let (luma, chroma) = out.split_at_mut(w * h);
    for (y, row) in luma.chunks_exact_mut(w).take(h).enumerate() {
        let s = &src[y * w * 2..(y + 1) * w * 2];
        for (d, px) in row.iter_mut().zip(s.as_chunks::<2>().0) {
            *d = px[0];
        }
    }
    for (r, row) in chroma.chunks_exact_mut(w).take(h / 2).enumerate() {
        let a = &src[2 * r * w * 2..(2 * r + 1) * w * 2];
        let b = &src[(2 * r + 1) * w * 2..(2 * r + 2) * w * 2];
        for ((uv, pa), pb) in row
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(a.as_chunks::<4>().0)
            .zip(b.as_chunks::<4>().0)
        {
            uv[0] = (pa[1] as u16 + pb[1] as u16).div_ceil(2) as u8;
            uv[1] = (pa[3] as u16 + pb[3] as u16).div_ceil(2) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A YUYV image whose Y value encodes the pixel's column, U its row, V a constant.
    fn pattern(w: u32, h: u32) -> Vec<u8> {
        let mut v = Vec::new();
        for y in 0..h {
            for x in (0..w).step_by(2) {
                v.extend_from_slice(&[x as u8, y as u8, x as u8 + 1, 200]);
            }
        }
        v
    }

    #[test]
    fn nv12_planes() {
        let src = pattern(4, 2);
        let mut out = vec![0; Format::Nv12.frame_len(4, 2)];
        convert(
            &src,
            (4, 2),
            Format::Nv12,
            (4, 2),
            &mut out,
            &mut Vec::new(),
        );
        assert_eq!(&out[..8], &[0, 1, 2, 3, 0, 1, 2, 3]); // Y
        // U averages rows 0 and 1 (rounded up), V stays 200.
        assert_eq!(&out[8..], &[1, 200, 1, 200]);
    }

    #[test]
    fn same_size_yuy2_is_a_copy() {
        let src = pattern(4, 2);
        let mut out = vec![0; src.len()];
        convert(
            &src,
            (4, 2),
            Format::Yuy2,
            (4, 2),
            &mut out,
            &mut Vec::new(),
        );
        assert_eq!(out, src);
    }

    #[test]
    fn downscale_keeps_every_other_pixel_pair() {
        let src = pattern(8, 4);
        let mut out = vec![0; Format::Yuy2.frame_len(4, 2)];
        convert(
            &src,
            (8, 4),
            Format::Yuy2,
            (4, 2),
            &mut out,
            &mut Vec::new(),
        );
        // Pairs 0 and 2 of rows 0 and 2.
        assert_eq!(
            out,
            [0, 0, 1, 200, 4, 0, 5, 200, 0, 2, 1, 200, 4, 2, 5, 200]
        );
    }

    #[test]
    fn wider_source_is_cropped_not_squeezed() {
        // 16x4 into 8x4: same height, so the centre 8 columns (4..12) come out unscaled.
        let src = pattern(16, 4);
        let mut out = vec![0; Format::Yuy2.frame_len(8, 4)];
        convert(
            &src,
            (16, 4),
            Format::Yuy2,
            (8, 4),
            &mut out,
            &mut Vec::new(),
        );
        assert_eq!(&out[..4], &[4, 0, 5, 200]);
        assert_eq!(&out[12..16], &[10, 0, 11, 200]);
    }

    #[test]
    fn black() {
        let mut out = vec![0; Format::Nv12.frame_len(4, 2)];
        fill_black(Format::Nv12, 4, 2, &mut out);
        assert_eq!(out, [16, 16, 16, 16, 16, 16, 16, 16, 128, 128, 128, 128]);
    }
}
