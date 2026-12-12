// SPDX-License-Identifier: MIT
//! A small PNG encoder (RGBA, 8 bits per channel): the "Sub" filter on every row, zlib by `miniz_oxide`, CRC-32 of
//! its own (as the W3C PNG specification defines chunks, filters and the CRC). Enough for screenshots; no decoder.

/// The CRC-32 table (polynomial 0xedb88320, as PNG and zlib use).
fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    for (n, entry) in table.iter_mut().enumerate() {
        let mut c = n as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *entry = c;
    }
    table
}

fn crc32(table: &[u32; 256], parts: &[&[u8]]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for part in parts {
        for b in *part {
            c = table[((c ^ *b as u32) & 0xff) as usize] ^ (c >> 8);
        }
    }
    c ^ 0xffff_ffff
}

fn chunk(out: &mut Vec<u8>, table: &[u32; 256], kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32(table, &[kind, data]).to_be_bytes());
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
    let table = crc_table();
    let mut out = Vec::with_capacity(raw.len() / 3 + 64);
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]); // 8 bits, RGBA, deflate, adaptive filtering, no interlace
    chunk(&mut out, &table, b"IHDR", &header);
    chunk(&mut out, &table, b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6));
    chunk(&mut out, &table, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn crc_of_a_known_string() {
        assert_eq!(super::crc32(&super::crc_table(), &[b"123456789"]), 0xcbf4_3926);
    }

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
