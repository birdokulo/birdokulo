// SPDX-License-Identifier: AGPL-3.0-or-later
//! A small server for tile sets – directories or archives: `GET /meta.json`, `GET /<z>/<x>/<y>.bmt`, and for an
//! archive `GET /archive.bmap` with range requests (for clients that read the archive themselves). Nothing else
//! but, with the `raster` feature, raster images drawn by the engine (`raster.rs`). Tiles are files; any web server
//! (or a CDN) can serve them as well – this one only needs no setup.
//!
//! **Several formats at once** (`docs/map.md`, "Serving several formats"): every set is served under
//! `/v<format>/…` as well, so that a client puts its engine's format into the path and keeps working when the
//! default set moves on to a newer format. The paths without a version serve the default set.
//!
//! **Swapping a set without downtime** (`docs/map.md`, "Switching tile sets"): an archive is opened again when the
//! file at its path is replaced (another file renamed over it: size, modification time or inode change; checked
//! at most once a second). Requests under way finish with the file they started with. Every answer carries an
//! `ETag` that changes with the set, and `If-None-Match` is answered with 304.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use birdokulo_map_format::TileId;
use birdokulo_map_format::archive::{Archive, FIRST_FETCH, Lookup};
use kernoid_runtime::bail;
use kernoid_runtime::error::{Context, Result};

/// Reads `buf.len()` bytes at `offset` without moving a shared cursor (threads read the same file at once).
#[cfg(unix)]
pub(crate) fn read_exact_at(file: &fs::File, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
}

/// Windows: `seek_read` may return fewer bytes; read until the buffer is full.
#[cfg(windows)]
pub(crate) fn read_exact_at(file: &fs::File, mut buf: &mut [u8], mut offset: u64) -> std::io::Result<()> {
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

/// Writes all of `buf` at `offset` (positional, like [`read_exact_at`]).
#[cfg(unix)]
pub(crate) fn write_all_at(file: &fs::File, buf: &[u8], offset: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, buf, offset)
}

/// Windows: `seek_write` may write fewer bytes; write until all are written.
#[cfg(windows)]
pub(crate) fn write_all_at(file: &fs::File, mut buf: &[u8], mut offset: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        match file.seek_write(buf, offset) {
            Ok(0) => return Err(std::io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                buf = &buf[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// What identifies the file (or directory's `meta.json`) at a path: when it is replaced, this changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity {
    len: u64,
    modified: Option<SystemTime>,
    inode: u64,
}

impl Identity {
    fn of(path: &Path) -> std::io::Result<Identity> {
        let m = fs::metadata(path)?;
        #[cfg(unix)]
        let inode = std::os::unix::fs::MetadataExt::ino(&m);
        #[cfg(not(unix))]
        let inode = 0;
        Ok(Identity { len: m.len(), modified: m.modified().ok(), inode })
    }

    /// A short tag for ETags (FNV-1a over the fields).
    fn tag(&self) -> String {
        let nanos =
            self.modified.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in self.len.to_le_bytes().into_iter().chain(nanos.to_le_bytes()).chain(self.inode.to_le_bytes()) {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
        format!("{h:016x}")
    }
}

/// One opened tile set.
pub enum Source {
    Dir(PathBuf),
    Archive { file: fs::File, archive: Archive, len: u64 },
}

impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Source::Dir(d) => write!(f, "Dir({})", d.display()),
            Source::Archive { len, .. } => write!(f, "Archive({len} bytes)"),
        }
    }
}

impl Source {
    /// Opens an archive and reads all its directories.
    fn archive(path: &Path) -> Result<Source> {
        let file = fs::File::open(path).with_context(|| path.display().to_string())?;
        let len = file.metadata()?.len();
        let read = |offset: u64, n: usize| -> Result<Vec<u8>> {
            let mut buf = vec![0; n];
            read_exact_at(&file, &mut buf, offset)?;
            Ok(buf)
        };
        let start = read(0, (FIRST_FETCH as u64).min(len) as usize)?;
        let header =
            birdokulo_map_format::archive::Header::parse(&start).map_err(|e| kernoid_runtime::format_err!("{e}"))?;
        let root = read(header.root.0, header.root.1 as usize)?;
        let mut archive = Archive::new(header, &root).map_err(|e| kernoid_runtime::format_err!("{e}"))?;
        // Every leaf directory.
        let mut leaves = std::collections::HashSet::new();
        let entries =
            birdokulo_map_format::archive::parse_directory(&root).map_err(|e| kernoid_runtime::format_err!("{e}"))?;
        for e in entries.iter().filter(|e| e.key >> 63 == 1) {
            leaves.insert((e.offset, e.len));
        }
        for (offset, n) in leaves {
            archive
                .add_directory(offset, &read(offset, n as usize)?)
                .map_err(|e| kernoid_runtime::format_err!("{e}"))?;
        }
        Ok(Source::Archive { file, archive, len })
    }

    /// The tile format version: the archive's header, or `"version"` in a directory's `meta.json`.
    fn format(&self) -> Result<u16> {
        match self {
            Source::Archive { archive, .. } => Ok(archive.header.tile_version),
            Source::Dir(dir) => {
                let meta = fs::read_to_string(dir.join("meta.json")).context("meta.json")?;
                meta_version(&meta).context("meta.json without \"version\"")
            }
        }
    }

    /// The bytes of a tile or of `meta.json`, if there, and where they lie in an archive (for the ETag).
    pub fn get(&self, path: &str) -> Option<(Vec<u8>, Option<u64>)> {
        match self {
            Source::Dir(dir) => fs::read(dir.join(path)).ok().map(|b| (b, None)),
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
                Some((buf, Some(offset)))
            }
        }
    }
}

/// `"version": <n>` in a `meta.json` (written by `build`; no JSON parser needed for one number).
fn meta_version(meta: &str) -> Option<u16> {
    let rest = &meta[meta.find("\"version\"")? + 9..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())].parse().ok()
}

/// A tile set as it is served now: the opened source, its format and its tag.
#[derive(Debug)]
pub struct Loaded {
    pub source: Source,
    pub format: u16,
    /// Changes whenever the set is replaced; part of every ETag.
    pub tag: String,
}

/// A tile set given on the command line, opened again when the file at its path is replaced.
#[derive(Debug)]
pub struct Set {
    path: PathBuf,
    is_archive: bool,
    /// The format given with `v<format>=`, if any: a replacement of another format is refused.
    declared: Option<u16>,
    current: Mutex<(Arc<Loaded>, Identity, Instant)>,
}

impl Set {
    fn identity_path(&self) -> PathBuf {
        if self.is_archive { self.path.clone() } else { self.path.join("meta.json") }
    }

    fn load(path: &Path, is_archive: bool, identity: Identity) -> Result<Loaded> {
        let source = if is_archive { Source::archive(path)? } else { Source::Dir(path.to_path_buf()) };
        let format = source.format()?;
        Ok(Loaded { source, format, tag: identity.tag() })
    }

    /// Opens a set: `path` an archive (a file) or a tile directory.
    pub fn open(path: &Path, declared: Option<u16>) -> Result<Set> {
        let is_archive = path.is_file();
        if !is_archive && !path.join("meta.json").is_file() {
            bail!("{} is neither an archive nor a tile directory with meta.json", path.display());
        }
        let ident_path = if is_archive { path.to_path_buf() } else { path.join("meta.json") };
        let identity = Identity::of(&ident_path)?;
        let loaded = Set::load(path, is_archive, identity).with_context(|| path.display().to_string())?;
        if let Some(v) = declared
            && v != loaded.format
        {
            bail!("{} holds tiles of format {}, not {v}", path.display(), loaded.format);
        }
        Ok(Set {
            path: path.to_path_buf(),
            is_archive,
            declared,
            current: Mutex::new((Arc::new(loaded), identity, Instant::now())),
        })
    }

    /// The set as it is now: opened again first if the file was replaced (checked at most once a second).
    pub fn get(&self) -> Arc<Loaded> {
        let mut current = self.current.lock().unwrap_or_else(|e| e.into_inner());
        if current.2.elapsed() >= Duration::from_secs(1) {
            current.2 = Instant::now();
            if let Ok(identity) = Identity::of(&self.identity_path())
                && identity != current.1
            {
                current.1 = identity;
                match Set::load(&self.path, self.is_archive, identity) {
                    Ok(loaded) if self.declared.is_none_or(|v| v == loaded.format) => {
                        eprintln!("{}: replaced, now format {} ({})", self.path.display(), loaded.format, loaded.tag);
                        current.0 = Arc::new(loaded);
                    }
                    Ok(loaded) => eprintln!(
                        "{}: replaced by tiles of format {}, not {}: still serving the earlier file",
                        self.path.display(),
                        loaded.format,
                        current.0.format
                    ),
                    // A file being written may be incomplete: try again on the next check.
                    Err(e) => {
                        current.1 = Identity { len: u64::MAX, modified: None, inode: 0 };
                        eprintln!("{}: replaced, but not readable yet: {e:#}", self.path.display());
                    }
                }
            }
        }
        current.0.clone()
    }

    pub fn name(&self) -> String {
        self.path.display().to_string()
    }
}

/// `serve --archive`/`--dir` values: `<path>` or `v<format>=<path>`.
pub fn parse_set(s: &str) -> Result<(Option<u16>, PathBuf), String> {
    if let Some((v, path)) = s.split_once('=')
        && let Some(n) = v.strip_prefix('v')
        && let Ok(n) = n.parse::<u16>()
    {
        return Ok((Some(n), PathBuf::from(path)));
    }
    Ok((None, PathBuf::from(s)))
}

/// Everything the server serves.
pub struct Server {
    /// Sets by format; at most one per format.
    sets: Vec<(u16, Set)>,
    /// Index into `sets` of the set served without a version in the path.
    default: usize,
    /// `Cache-Control: max-age` of tiles and raster images, in seconds.
    pub max_age: u32,
    #[cfg(feature = "raster")]
    pub raster: Option<crate::raster::Raster>,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server").field("sets", &self.sets).field("default", &self.default).finish()
    }
}

impl Server {
    /// Opens the sets (`(declared format, path)`); the default is the one given without a version, else the one of
    /// the highest format.
    pub fn new(sets: Vec<(Option<u16>, PathBuf)>, max_age: u32) -> Result<Server> {
        if sets.is_empty() {
            bail!("--dir or --archive");
        }
        if sets.iter().filter(|(v, _)| v.is_none()).count() > 1 {
            bail!("at most one tile set without a version (v<format>=<path>)");
        }
        let mut opened: Vec<(u16, Set)> = Vec::new();
        let mut default = None;
        for (declared, path) in &sets {
            let set = Set::open(path, *declared)?;
            let format = set.get().format;
            if opened.iter().any(|(f, _)| *f == format) {
                bail!("two tile sets of format {format}");
            }
            if declared.is_none() {
                default = Some(opened.len());
            }
            opened.push((format, set));
        }
        let default = default.unwrap_or_else(|| (0..opened.len()).max_by_key(|i| opened[*i].0).unwrap_or(0));
        Ok(Server {
            sets: opened,
            default,
            max_age,
            #[cfg(feature = "raster")]
            raster: None,
        })
    }

    /// The set a path names (`v<format>/…` or the default) and the rest of the path.
    fn route<'a>(&self, path: &'a str) -> Option<(&Set, u16, &'a str)> {
        if let Some(rest) = path.strip_prefix('v')
            && let Some((v, rest)) = rest.split_once('/')
            && !v.is_empty()
            && v.len() <= 5
            && v.bytes().all(|b| b.is_ascii_digit())
        {
            let v: u16 = v.parse().ok()?;
            return self.sets.iter().find(|(f, _)| *f == v).map(|(f, s)| (s, *f, rest));
        }
        let (f, s) = &self.sets[self.default];
        Some((s, *f, path))
    }

    /// The set of format `format`, if served.
    #[cfg(feature = "raster")]
    pub fn set_of(&self, format: u16) -> Option<&Set> {
        self.sets.iter().find(|(f, _)| *f == format).map(|(_, s)| s)
    }
}

pub fn run(server: Server, host: &str, port: u16) -> Result<()> {
    let listener = TcpListener::bind((host, port)).with_context(|| format!("listening on {host}:{port}"))?;
    for (format, set) in &server.sets {
        let default = if std::ptr::eq(set, &server.sets[server.default].1) { ", and without a version" } else { "" };
        eprintln!("serving {} (format {format}) on http://{host}:{port}/v{format}/{default}", set.name());
    }
    let server = Arc::new(server);
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let server = server.clone();
        thread::spawn(move || {
            let _ = handle(stream, &server);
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

/// Whether an `If-None-Match` or `If-Match` header names `etag` (or `*`).
fn matches(header: &str, etag: &str) -> bool {
    header.split(',').map(str::trim).any(|t| t == "*" || t == etag || t.strip_prefix("W/") == Some(etag))
}

/// The largest range answered at once (clients read directories and tiles, never the whole file).
const MAX_RANGE: u64 = 64 << 20;

/// What a request asked, as far as the server cares.
#[derive(Debug, Default)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: String,
    pub range: Option<String>,
    pub if_none_match: Option<String>,
    pub if_match: Option<String>,
    pub keep_alive: bool,
}

/// An answer: status, content type, body, extra header lines.
#[derive(Debug)]
pub struct Response {
    pub status: &'static str,
    pub kind: &'static str,
    pub body: Vec<u8>,
    pub headers: String,
}

impl Response {
    pub fn text(status: &'static str, text: &str) -> Response {
        Response { status, kind: "text/plain", body: format!("{text}\n").into_bytes(), headers: String::new() }
    }

    /// A body with an ETag and caching rules, or 304 when the client has it.
    pub fn cached(req: &Request, kind: &'static str, body: Vec<u8>, etag: String, cache: &str) -> Response {
        let headers = format!("ETag: {etag}\r\nCache-Control: {cache}\r\n");
        if req.if_none_match.as_deref().is_some_and(|h| matches(h, &etag)) {
            return Response { status: "304 Not Modified", kind, body: Vec::new(), headers };
        }
        Response { status: "200 OK", kind, body, headers }
    }
}

/// Answers one request.
pub fn respond(server: &Server, req: &Request) -> Result<Response> {
    if req.method != "GET" && req.method != "HEAD" {
        return Ok(Response::text("405 Method Not Allowed", "method not allowed"));
    }
    let Some((set, format, path)) = server.route(&req.path) else {
        return Ok(Response::text("404 Not Found", "no tile set of this format"));
    };
    let loaded = set.get();
    #[cfg(feature = "raster")]
    if path == "static" || path.starts_with("raster/") {
        return Ok(match &server.raster {
            Some(raster) => raster.respond(server, format, path, req),
            None => Response::text("404 Not Found", "raster images are off (serve --raster)"),
        });
    }
    let _ = format;
    if let (Source::Archive { file, len, .. }, "archive.bmap") = (&loaded.source, path) {
        // Clients that read the archive themselves keep reading the file they started with: If-Match.
        let etag = format!("\"{}\"", loaded.tag);
        let mut extra = format!(
            "ETag: {etag}\r\nCache-Control: no-cache\r\nAccept-Ranges: bytes\r\n\
             Access-Control-Expose-Headers: Content-Range, Content-Length, ETag\r\n"
        );
        if req.if_match.as_deref().is_some_and(|h| !matches(h, &etag)) {
            return Ok(Response {
                status: "412 Precondition Failed",
                kind: "text/plain",
                body: b"the archive was replaced\n".to_vec(),
                headers: extra,
            });
        }
        return Ok(match req.range.as_deref().map(|r| range(r, *len)) {
            Some(Some((a, b))) if b - a < MAX_RANGE => {
                let mut buf = vec![0; (b - a + 1) as usize];
                read_exact_at(file, &mut buf, a)?;
                extra.push_str(&format!("Content-Range: bytes {a}-{b}/{len}\r\n"));
                Response { status: "206 Partial Content", kind: "application/octet-stream", body: buf, headers: extra }
            }
            _ => {
                extra.push_str(&format!("Content-Range: bytes */{len}\r\n"));
                Response {
                    status: "416 Range Not Satisfiable",
                    kind: "text/plain",
                    body: b"ranges only\n".to_vec(),
                    headers: extra,
                }
            }
        });
    }
    if !allowed(path) {
        return Ok(Response::text("404 Not Found", "not found"));
    }
    Ok(match loaded.source.get(path) {
        Some((body, at)) => {
            // The tag of the set, and where the tile lies in an archive (identical tiles share their bytes) or its
            // path in a directory.
            let place = at.map_or_else(|| path.replace(['/', '.'], "-"), |o| format!("{o:x}"));
            let etag = format!("\"{}-{place}\"", loaded.tag);
            if path == "meta.json" {
                Response::cached(req, "application/json", body, etag, "no-cache")
            } else {
                let cache = format!("public, max-age={}", server.max_age);
                Response::cached(req, "application/vnd.birdokulo.tile", body, etag, &cache)
            }
        }
        // A missing tile is an empty one.
        None => Response::text("404 Not Found", "not found"),
    })
}

fn handle(mut stream: TcpStream, server: &Server) -> Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let mut req = Request { keep_alive: true, ..Request::default() };
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header)? == 0 || header == "\r\n" || header == "\n" {
                break;
            }
            let lower = header.to_ascii_lowercase();
            let value = |prefix: &str| lower.strip_prefix(prefix).map(|_| header[prefix.len()..].trim().to_string());
            if lower.starts_with("connection: close") {
                req.keep_alive = false;
            }
            if let Some(v) = value("range:") {
                req.range = Some(v);
            }
            if let Some(v) = value("if-none-match:") {
                req.if_none_match = Some(v);
            }
            if let Some(v) = value("if-match:") {
                req.if_match = Some(v);
            }
        }
        let mut parts = line.split_whitespace();
        req.method = parts.next().unwrap_or("").to_string();
        let target = parts.next().unwrap_or("");
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        req.path = path.trim_start_matches('/').to_string();
        req.query = query.to_string();
        let r =
            respond(server, &req).unwrap_or_else(|e| Response::text("500 Internal Server Error", &format!("{e:#}")));
        let head = format!(
            "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\n\
             Access-Control-Allow-Headers: Range, If-None-Match, If-Match\r\n\
             Access-Control-Expose-Headers: ETag\r\n{}Connection: {}\r\n\r\n",
            r.status,
            r.kind,
            r.body.len(),
            r.headers,
            if req.keep_alive { "keep-alive" } else { "close" }
        );
        stream.write_all(head.as_bytes())?;
        if req.method != "HEAD" {
            stream.write_all(&r.body)?;
        }
        if !req.keep_alive {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn versions_and_etags() {
        assert_eq!(meta_version("{\n  \"format\": \"x\",\n  \"version\": 8,\n"), Some(8));
        assert_eq!(meta_version("{\"version\":12}"), Some(12));
        assert_eq!(meta_version("{}"), None);
        assert_eq!(parse_set("v8=a/b.bmap"), Ok((Some(8), PathBuf::from("a/b.bmap"))));
        assert_eq!(parse_set("a=b.bmap"), Ok((None, PathBuf::from("a=b.bmap"))));
        assert!(matches("\"a\", W/\"b\"", "\"b\"") && matches("*", "\"c\"") && !matches("\"a\"", "\"b\""));
    }

    /// A tile directory with one tile, served under its version and without; replaced, the ETag changes.
    #[test]
    fn serves_versions_and_follows_replacement() {
        let dir = std::env::temp_dir().join(format!("birdokulo-serve-{}", std::process::id()));
        let tiles = dir.join("de");
        fs::create_dir_all(tiles.join("3/4")).unwrap();
        let meta = |date: &str| format!("{{\"version\": 8, \"data_date\": \"{date}\"}}");
        fs::write(tiles.join("meta.json"), meta("2026-12-01")).unwrap();
        fs::write(tiles.join("3/4/2.bmt"), b"tile").unwrap();
        let server = Server::new(vec![(None, tiles.clone())], 60).unwrap();
        let get = |path: &str, inm: Option<&str>| {
            let req = Request {
                method: "GET".into(),
                path: path.into(),
                if_none_match: inm.map(str::to_string),
                ..Request::default()
            };
            respond(&server, &req).unwrap()
        };
        let etag = |r: &Response| r.headers.lines().find_map(|l| l.strip_prefix("ETag: ")).unwrap().to_string();
        let a = get("3/4/2.bmt", None);
        assert_eq!((a.status, a.body.as_slice()), ("200 OK", b"tile".as_slice()));
        assert!(a.headers.contains("Cache-Control: public, max-age=60"));
        assert_eq!(get("v8/3/4/2.bmt", None).body, b"tile");
        assert_eq!(get("v9/3/4/2.bmt", None).status, "404 Not Found");
        assert_eq!(get("3/4/2.bmt", Some(&etag(&a))).status, "304 Not Modified");
        let m = get("v8/meta.json", None);
        assert!(m.headers.contains("Cache-Control: no-cache"));
        // Replaced: a new meta.json (another size), seen after the next check.
        std::thread::sleep(Duration::from_millis(1100));
        fs::write(tiles.join("meta.json.new"), meta("2026-12-12T00:00:00Z")).unwrap();
        fs::rename(tiles.join("meta.json.new"), tiles.join("meta.json")).unwrap();
        let b = get("3/4/2.bmt", Some(&etag(&a)));
        assert_eq!(b.status, "200 OK");
        assert_ne!(etag(&a), etag(&b));
        assert!(Server::new(vec![(Some(9), tiles.clone())], 60).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
