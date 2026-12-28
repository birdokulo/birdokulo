// SPDX-License-Identifier: MIT
//! A small PNG encoder (RGBA, 8 bits per channel): the "Sub" filter on every row, zlib and CRC-32 by
//! `kernoid-codec` (as the W3C PNG specification defines chunks, filters and the CRC). Enough for screenshots; no decoder.

use kernoid_codec::{checksum::Crc32, deflate::zlib};

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc = Crc32::default();
    crc.update(kind);
    crc.update(data);
    out.extend_from_slice(&crc.value().to_be_bytes());
}

/// `width` × `height` RGBA pixels (rows tight) as a PNG file. Missing pixels count as transparent black.
pub fn encode(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let row = width as usize * 4;
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for y in 0..height as usize {
        raw.push(1); // Sub: each byte minus the same channel of the pixel to its left.
        for x in 0..row {
            let at = y * row + x;
            let v = rgba.get(at).copied().unwrap_or(0);
            let left = if x >= 4 { rgba.get(at - 4).copied().unwrap_or(0) } else { 0 };
            raw.push(v.wrapping_sub(left));
        }
    }
    let mut out = Vec::with_capacity(raw.len() / 3 + 64);
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]); // 8 bits, RGBA, deflate, adaptive filtering, no interlace
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &zlib::deflate(&raw));
    chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    /// The `png` crate (a dev-dependency) reads what the encoder wrote, pixel for pixel.
    #[test]
    fn png_crate_reads_it() {
        let (w, h) = (37u32, 11u32);
        let rgba: Vec<u8> = (0..w * h * 4).map(|i| (i * 7 % 251) as u8).collect();
        let png = super::encode(w, h, &rgba);
        let decoder = png::Decoder::new(std::io::Cursor::new(png));
        let mut reader = decoder.read_info().unwrap();
        let mut out = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut out).unwrap();
        assert_eq!((info.width, info.height, info.color_type), (w, h, png::ColorType::Rgba));
        assert_eq!(out, rgba);
    }
}
