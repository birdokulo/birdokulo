// SPDX-License-Identifier: AGPL-3.0-or-later
//! Reads entries of ZIP files, as several states publish their LoD2 tiles (stored or deflated, ZIP64 included; no
//! encryption, no archives split over several disks). The archives come from outside: names are only compared, never used as paths, every size is checked
//! against the file and a limit before anything is allocated, and each entry's CRC-32 is verified.

use std::io::{Read, Seek, SeekFrom};

use flate2::Crc;
use flate2::read::DeflateDecoder;
use kernoid_runtime::error::Result;
use kernoid_runtime::{bail, ensure};

/// The largest entry read (uncompressed); the largest LoD2 tiles are a few hundred megabytes.
pub const MAX_ENTRY: u64 = 4 << 30;

/// An entry of the central directory.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    method: u16,
    crc: u32,
    compressed: u64,
    pub size: u64,
    offset: u64,
}

/// The central directory of a ZIP file (or of a ZIP held in memory).
pub fn entries<R: Read + Seek>(r: &mut R) -> Result<Vec<Entry>> {
    let len = r.seek(SeekFrom::End(0))?;
    // End of central directory: 22 bytes plus a comment of up to 64 KiB, at the very end.
    let tail_len = len.min(22 + 65_535);
    r.seek(SeekFrom::Start(len - tail_len))?;
    let mut tail = vec![0u8; tail_len as usize];
    r.read_exact(&mut tail)?;
    let Some(at) = (0..tail.len().saturating_sub(21)).rev().find(|&i| tail[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])
    else {
        bail!("not a ZIP file (no end of central directory)");
    };
    let e = &tail[at..];
    let (mut count, mut size, mut offset) = (u16_at(e, 10) as u64, u32_at(e, 12) as u64, u32_at(e, 16) as u64);
    if count == 0xffff || size == 0xffff_ffff || offset == 0xffff_ffff {
        // ZIP64: a locator (20 bytes) right before the end record points to the ZIP64 end record.
        let eocd = len - tail_len + at as u64;
        ensure!(eocd >= 20, "ZIP64 locator missing");
        r.seek(SeekFrom::Start(eocd - 20))?;
        let mut locator = [0u8; 20];
        r.read_exact(&mut locator)?;
        ensure!(locator[..4] == [0x50, 0x4b, 0x06, 0x07], "ZIP64 locator missing");
        let at64 = u64_at(&locator, 8);
        ensure!(at64 + 56 <= len, "ZIP64 end record past the end of the file");
        r.seek(SeekFrom::Start(at64))?;
        let mut end = [0u8; 56];
        r.read_exact(&mut end)?;
        ensure!(end[..4] == [0x50, 0x4b, 0x06, 0x06], "broken ZIP64 end record");
        (count, size, offset) = (u64_at(&end, 32), u64_at(&end, 40), u64_at(&end, 48));
    }
    ensure!(offset.checked_add(size).is_some_and(|e| e <= len), "central directory past the end of the file");
    // Each entry takes at least 46 bytes of the directory.
    ensure!(count <= size / 46, "more entries than the central directory holds");
    let count = count as usize;
    r.seek(SeekFrom::Start(offset))?;
    let mut dir = vec![0u8; size as usize];
    r.read_exact(&mut dir)?;

    let mut entries = Vec::with_capacity(count);
    let mut p = 0usize;
    for _ in 0..count {
        ensure!(p + 46 <= dir.len() && dir[p..p + 4] == [0x50, 0x4b, 0x01, 0x02], "broken central directory");
        let d = &dir[p..];
        let flags = u16_at(d, 8);
        let (name_len, extra_len, comment_len) =
            (u16_at(d, 28) as usize, u16_at(d, 30) as usize, u16_at(d, 32) as usize);
        ensure!(p + 46 + name_len + extra_len + comment_len <= dir.len(), "broken central directory");
        let mut entry = Entry {
            name: String::from_utf8_lossy(&d[46..46 + name_len]).into_owned(),
            method: u16_at(d, 10),
            crc: u32_at(d, 16),
            compressed: u32_at(d, 20) as u64,
            size: u32_at(d, 24) as u64,
            offset: u32_at(d, 42) as u64,
        };
        ensure!(flags & 1 == 0, "{}: encrypted entries are not supported", entry.name);
        // ZIP64: the sizes and the offset marked 0xffffffff follow, in this order, in the extra field 0x0001.
        let marked = [entry.size, entry.compressed, entry.offset].map(|v| v == 0xffff_ffff);
        if marked.iter().any(|&m| m) {
            let mut extra = &d[46 + name_len..46 + name_len + extra_len];
            let mut values = None;
            while extra.len() >= 4 {
                let (id, n) = (u16_at(extra, 0), u16_at(extra, 2) as usize);
                ensure!(4 + n <= extra.len(), "{}: broken extra field", entry.name);
                if id == 1 {
                    values = Some(&extra[4..4 + n]);
                }
                extra = &extra[4 + n..];
            }
            let Some(mut v) = values else { bail!("{}: ZIP64 sizes missing", entry.name) };
            for (i, field) in [&mut entry.size, &mut entry.compressed, &mut entry.offset].into_iter().enumerate() {
                if marked[i] {
                    ensure!(v.len() >= 8, "{}: ZIP64 field too short", entry.name);
                    *field = u64_at(v, 0);
                    v = &v[8..];
                }
            }
        }
        ensure!(
            entry.offset.checked_add(entry.compressed).is_some_and(|e| e <= len),
            "{}: past the end of the file",
            entry.name
        );
        entries.push(entry);
        p += 46 + name_len + extra_len + comment_len;
    }
    Ok(entries)
}

/// The bytes of an entry; with `limit`, only its first `limit` bytes (and no CRC check).
pub fn read<R: Read + Seek>(r: &mut R, entry: &Entry, limit: Option<u64>) -> Result<Vec<u8>> {
    ensure!(entry.size <= MAX_ENTRY, "{}: {} bytes is more than the limit", entry.name, entry.size);
    r.seek(SeekFrom::Start(entry.offset))?;
    let mut local = [0u8; 30];
    r.read_exact(&mut local)?;
    ensure!(local[..4] == [0x50, 0x4b, 0x03, 0x04], "{}: no local header", entry.name);
    let skip = u16_at(&local, 26) as i64 + u16_at(&local, 28) as i64;
    r.seek(SeekFrom::Current(skip))?;
    let raw = r.take(entry.compressed);
    let want = limit.map_or(entry.size, |l| l.min(entry.size));
    // Reserve no more than the data can plausibly hold (deflate expands at most about 1:1032).
    let mut out = Vec::with_capacity(want.min(entry.compressed.saturating_mul(1032)).min(256 << 20) as usize);
    match entry.method {
        0 => raw.take(want).read_to_end(&mut out)?,
        8 => DeflateDecoder::new(raw).take(want).read_to_end(&mut out)?,
        m => bail!("{}: compression method {m} is not supported", entry.name),
    };
    if limit.is_none() {
        ensure!(out.len() as u64 == entry.size, "{}: {} of {} bytes", entry.name, out.len(), entry.size);
        let mut crc = Crc::new();
        crc.update(&out);
        ensure!(crc.sum() == entry.crc, "{}: CRC mismatch", entry.name);
    }
    Ok(out)
}

/// An entry's content as a stream (stored or deflated), checked as it is read: its size and CRC-32 at the end – a
/// damaged entry ends in an error, never in short data taken as whole.
pub fn reader<'a, R: Read + Seek>(r: &'a mut R, entry: &Entry) -> Result<EntryReader<'a>> {
    ensure!(entry.size <= MAX_ENTRY, "{}: {} bytes is more than the limit", entry.name, entry.size);
    r.seek(SeekFrom::Start(entry.offset))?;
    let mut local = [0u8; 30];
    r.read_exact(&mut local)?;
    ensure!(local[..4] == [0x50, 0x4b, 0x03, 0x04], "{}: no local header", entry.name);
    let skip = u16_at(&local, 26) as i64 + u16_at(&local, 28) as i64;
    r.seek(SeekFrom::Current(skip))?;
    let raw: Box<dyn Read + 'a> = Box::new(r.take(entry.compressed));
    let inner: Box<dyn Read + 'a> = match entry.method {
        0 => raw,
        8 => Box::new(DeflateDecoder::new(raw)),
        m => bail!("{}: compression method {m} is not supported", entry.name),
    };
    Ok(EntryReader { inner: inner.take(entry.size), crc: Crc::new(), read: 0, entry: entry.clone() })
}

/// See [`reader`].
pub struct EntryReader<'a> {
    inner: std::io::Take<Box<dyn Read + 'a>>,
    crc: Crc,
    read: u64,
    entry: Entry,
}

impl Read for EntryReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.crc.update(&buf[..n]);
        self.read += n as u64;
        if n == 0 && !buf.is_empty() {
            let bad = |what: String| std::io::Error::new(std::io::ErrorKind::InvalidData, what);
            let read = self.read;
            if read != self.entry.size {
                return Err(bad(format!("{}: {read} of {} bytes", self.entry.name, self.entry.size)));
            }
            if self.crc.sum() != self.entry.crc {
                return Err(bad(format!("{}: CRC mismatch", self.entry.name)));
            }
        }
        Ok(n)
    }
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

fn u64_at(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(b[i..i + 8].try_into().expect("8 bytes"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    /// A ZIP with one stored and one deflated entry, written by hand; `zip64`: sizes, offsets and the end record
    /// as ZIP64 (as Hessen's archives have them).
    fn sample(zip64: bool) -> Vec<u8> {
        let files: [(&str, &[u8], bool); 2] =
            [("a.gml", b"stored text", false), ("dir/b.xml", b"deflated text, deflated", true)];
        let (mut zip, mut dir) = (Vec::new(), Vec::new());
        for (name, data, deflate) in files {
            let body = if deflate {
                let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                e.write_all(data).unwrap();
                e.finish().unwrap()
            } else {
                data.to_vec()
            };
            let mut crc = Crc::new();
            crc.update(data);
            let offset = zip.len() as u32;
            let method: u16 = if deflate { 8 } else { 0 };
            let wide = |v: u32| if zip64 { 0xffff_ffff } else { v };
            let extra: Vec<u8> = if zip64 {
                [data.len() as u64, body.len() as u64, offset as u64].iter().flat_map(|v| v.to_le_bytes()).collect()
            } else {
                Vec::new()
            };
            let common = |v: &mut Vec<u8>, extra_len: u16| {
                v.extend(method.to_le_bytes());
                v.extend([0u8; 4]);
                v.extend(crc.sum().to_le_bytes());
                v.extend(wide(body.len() as u32).to_le_bytes());
                v.extend(wide(data.len() as u32).to_le_bytes());
                v.extend((name.len() as u16).to_le_bytes());
                v.extend(extra_len.to_le_bytes());
            };
            zip.extend([0x50, 0x4b, 0x03, 0x04, 20, 0, 0, 0]);
            common(&mut zip, 0);
            zip.extend(name.as_bytes());
            zip.extend(&body);
            dir.extend([0x50, 0x4b, 0x01, 0x02, 20, 0, 20, 0, 0, 0]);
            let extra_len = if zip64 { 4 + extra.len() as u16 } else { 0 };
            common(&mut dir, extra_len);
            // Comment length, disk, internal and external attributes.
            dir.extend([0u8; 10]);
            dir.extend(wide(offset).to_le_bytes());
            dir.extend(name.as_bytes());
            if zip64 {
                dir.extend(1u16.to_le_bytes());
                dir.extend((extra.len() as u16).to_le_bytes());
                dir.extend(&extra);
            }
        }
        let at = zip.len() as u32;
        zip.extend(&dir);
        if zip64 {
            let end64 = zip.len() as u64;
            zip.extend([0x50, 0x4b, 0x06, 0x06]);
            zip.extend(44u64.to_le_bytes());
            zip.extend([45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            zip.extend(2u64.to_le_bytes());
            zip.extend(2u64.to_le_bytes());
            zip.extend((dir.len() as u64).to_le_bytes());
            zip.extend((at as u64).to_le_bytes());
            zip.extend([0x50, 0x4b, 0x06, 0x07, 0, 0, 0, 0]);
            zip.extend(end64.to_le_bytes());
            zip.extend(1u32.to_le_bytes());
            zip.extend([0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
            zip.extend([0xffu8; 8]);
        } else {
            zip.extend([0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0, 2, 0, 2, 0]);
            zip.extend((dir.len() as u32).to_le_bytes());
            zip.extend(at.to_le_bytes());
        }
        zip.extend(0u16.to_le_bytes());
        zip
    }

    #[test]
    fn reads_stored_and_deflated_entries() {
        for zip64 in [false, true] {
            let mut r = Cursor::new(sample(zip64));
            let list = entries(&mut r).unwrap();
            assert_eq!(list.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["a.gml", "dir/b.xml"]);
            assert_eq!(read(&mut r, &list[0], None).unwrap(), b"stored text");
            assert_eq!(read(&mut r, &list[1], None).unwrap(), b"deflated text, deflated");
            assert_eq!(read(&mut r, &list[1], Some(8)).unwrap(), b"deflated");
            for (entry, text) in list.iter().zip([&b"stored text"[..], b"deflated text, deflated"]) {
                let mut streamed = Vec::new();
                reader(&mut r, entry).unwrap().read_to_end(&mut streamed).unwrap();
                assert_eq!(streamed, text);
            }
        }
    }

    #[test]
    fn rejects_damage() {
        let mut bytes = sample(false);
        // A changed byte in the stored entry's data fails the CRC.
        let i = bytes.windows(6).position(|w| w == b"stored").unwrap();
        bytes[i] = b'S';
        let mut r = Cursor::new(bytes);
        let list = entries(&mut r).unwrap();
        assert!(read(&mut r, &list[0], None).is_err());
        let mut text = Vec::new();
        assert!(reader(&mut r, &list[0]).unwrap().read_to_end(&mut text).is_err());
        assert!(entries(&mut Cursor::new(b"no zip here".to_vec())).is_err());
    }
}
