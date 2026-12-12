// SPDX-License-Identifier: AGPL-3.0-or-later
//! A small server for a tile directory or an archive: `GET /<z>/<x>/<y>.bmt` and `GET /meta.json`, and for an
//! archive `GET /archive.bmap` with range requests (for clients that read the archive themselves). Nothing else.
//! Tiles are files; any web server (or a CDN) can serve them as well – this one only needs no setup.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use anyhow::{Context, Result};
use birdokulo_map_format::TileId;
use birdokulo_map_format::archive::{Archive, FIRST_FETCH, Lookup};

/// Reads `buf.len()` bytes at `offset` without moving a shared cursor (threads read the same file at once).
#[cfg(unix)]
fn read_exact_at(file: &fs::File, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
}

/// Windows: `seek_read` may return fewer bytes; read until the buffer is full.
#[cfg(windows)]
fn read_exact_at(file: &fs::File, mut buf: &mut [u8], mut offset: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        match file.seek_read(buf, offset) {
            Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                buf = &mut buf[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub enum Source {
    Dir(PathBuf),
    Archive { file: fs::File, archive: Archive, len: u64, name: String },
}

impl Source {
    pub fn dir(dir: &Path) -> Result<Source> {
        Ok(Source::Dir(dir.canonicalize().with_context(|| format!("tile directory {}", dir.display()))?))
    }

    /// Opens an archive and reads all its directories.
    pub fn archive(path: &Path) -> Result<Source> {
        let file = fs::File::open(path).with_context(|| path.display().to_string())?;
        let len = file.metadata()?.len();
        let read = |offset: u64, n: usize| -> Result<Vec<u8>> {
            let mut buf = vec![0; n];
            read_exact_at(&file, &mut buf, offset)?;
            Ok(buf)
        };
        let start = read(0, (FIRST_FETCH as u64).min(len) as usize)?;
        let header = birdokulo_map_format::archive::Header::parse(&start).map_err(|e| anyhow::anyhow!("{e}"))?;
        let root = read(header.root.0, header.root.1 as usize)?;
        let mut archive = Archive::new(header, &root).map_err(|e| anyhow::anyhow!("{e}"))?;
        // Every leaf directory.
        let mut leaves = std::collections::HashSet::new();
        let entries = birdokulo_map_format::archive::parse_directory(&root).map_err(|e| anyhow::anyhow!("{e}"))?;
        for e in entries.iter().filter(|e| e.key >> 63 == 1) {
            leaves.insert((e.offset, e.len));
        }
        for (offset, n) in leaves {
            archive.add_directory(offset, &read(offset, n as usize)?).map_err(|e| anyhow::anyhow!("{e}"))?;
        }
        Ok(Source::Archive { file, archive, len, name: path.display().to_string() })
    }

    fn name(&self) -> String {
        match self {
            Source::Dir(d) => d.display().to_string(),
            Source::Archive { name, .. } => name.clone(),
        }
    }

    /// The bytes of a tile or of `meta.json`, if there.
    fn get(&self, path: &str) -> Option<Vec<u8>> {
        match self {
            Source::Dir(dir) => fs::read(dir.join(path)).ok(),
            Source::Archive { file, archive, .. } => {
                let (offset, len) = if path == "meta.json" {
                    archive.header.meta
                } else {
                    let n: Vec<u32> =
                        path.strip_suffix(".bmt")?.split('/').map(|p| p.parse().ok()).collect::<Option<_>>()?;
                    let z = u8::try_from(n[0]).ok().filter(|z| *z <= 24)?;
                    match archive.lookup(TileId::new(z, n[1], n[2])) {
                        Lookup::Tile { offset, len } => (offset, len),
                        _ => return None,
                    }
                };
                let mut buf = vec![0; len as usize];
                read_exact_at(file, &mut buf, offset).ok()?;
                Some(buf)
            }
        }
    }
}

pub fn run(source: Source, host: &str, port: u16) -> Result<()> {
    let listener = TcpListener::bind((host, port)).with_context(|| format!("listening on {host}:{port}"))?;
    eprintln!("serving {} on http://{host}:{port}/", source.name());
    let source = Arc::new(source);
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let source = source.clone();
        thread::spawn(move || {
            let _ = handle(stream, &source);
        });
    }
    Ok(())
}

/// Only `meta.json` and paths of the form `<digits>/<digits>/<digits>.bmt` are served, so no path can leave `dir`.
fn allowed(path: &str) -> bool {
    if path == "meta.json" {
        return true;
    }
    let Some(stem) = path.strip_suffix(".bmt") else { return false };
    let parts: Vec<&str> = stem.split('/').collect();
    parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.len() <= 10 && p.bytes().all(|b| b.is_ascii_digit()))
}

/// A single range `bytes=a-b` or `bytes=a-` (inclusive end), clamped to `len`.
fn range(value: &str, len: u64) -> Option<(u64, u64)> {
    let spec = value.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (a, b) = spec.split_once('-')?;
    let (start, end) = if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        (len.saturating_sub(n), len.checked_sub(1)?)
    } else {
        let start: u64 = a.parse().ok()?;
        let end = if b.is_empty() { len.checked_sub(1)? } else { b.parse::<u64>().ok()?.min(len.checked_sub(1)?) };
        (start, end)
    };
    (start <= end && end < len).then_some((start, end))
}

/// The largest range answered at once (clients read directories and tiles, never the whole file).
const MAX_RANGE: u64 = 64 << 20;

fn handle(mut stream: TcpStream, source: &Source) -> Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    loop {
        let mut request = String::new();
        if reader.read_line(&mut request)? == 0 {
            return Ok(());
        }
        let mut keep_alive = true;
        let mut range_header = None;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
                break;
            }
            let lower = line.to_ascii_lowercase();
            if lower.starts_with("connection: close") {
                keep_alive = false;
            }
            if let Some(v) = lower.strip_prefix("range:") {
                range_header = Some(v.trim().to_string());
            }
        }
        let mut parts = request.split_whitespace();
        let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let path = target.split('?').next().unwrap_or("").trim_start_matches('/');
        let mut extra = String::new();
        let (status, kind, body) = if method != "GET" && method != "HEAD" {
            ("405 Method Not Allowed", "text/plain", b"method not allowed\n".to_vec())
        } else if let (Source::Archive { file, len, .. }, "archive.bmap") = (source, path) {
            extra.push_str("Accept-Ranges: bytes\r\nAccess-Control-Expose-Headers: Content-Range, Content-Length\r\n");
            match range_header.as_deref().map(|r| range(r, *len)) {
                Some(Some((a, b))) if b - a < MAX_RANGE => {
                    let mut buf = vec![0; (b - a + 1) as usize];
                    read_exact_at(file, &mut buf, a)?;
                    extra.push_str(&format!("Content-Range: bytes {a}-{b}/{len}\r\n"));
                    ("206 Partial Content", "application/octet-stream", buf)
                }
                _ => {
                    extra.push_str(&format!("Content-Range: bytes */{len}\r\n"));
                    ("416 Range Not Satisfiable", "text/plain", b"ranges only\n".to_vec())
                }
            }
        } else if !allowed(path) {
            ("404 Not Found", "text/plain", b"not found\n".to_vec())
        } else {
            match source.get(path) {
                Some(body) if path.ends_with(".json") => ("200 OK", "application/json", body),
                Some(body) => ("200 OK", "application/vnd.birdokulo.tile", body),
                // A missing tile is an empty one.
                None => ("404 Not Found", "text/plain", b"not found\n".to_vec()),
            }
        };
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\n\
             Access-Control-Allow-Headers: Range\r\nCache-Control: public, max-age=3600\r\n{extra}Connection: {}\r\n\r\n",
            body.len(),
            if keep_alive { "keep-alive" } else { "close" }
        );
        stream.write_all(head.as_bytes())?;
        if method != "HEAD" {
            stream.write_all(&body)?;
        }
        if !keep_alive {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{allowed, range};

    #[test]
    fn only_tiles_and_meta() {
        assert!(allowed("meta.json"));
        assert!(allowed("14/8800/5373.bmt"));
        assert!(!allowed("../etc/passwd"));
        assert!(!allowed("14/../5373.bmt"));
        assert!(!allowed("14/8800/5373.bmt/x"));
        assert!(!allowed(""));
    }

    #[test]
    fn ranges() {
        assert_eq!(range("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(range("bytes=900-", 1000), Some((900, 999)));
        assert_eq!(range("bytes=-100", 1000), Some((900, 999)));
        assert_eq!(range("bytes=0-5000", 1000), Some((0, 999)));
        assert_eq!(range("bytes=5-1", 1000), None);
        assert_eq!(range("bytes=0-1,5-6", 1000), None);
        assert_eq!(range("bytes=2000-", 1000), None);
    }
}
