// SPDX-License-Identifier: AGPL-3.0-or-later
//! The map as an image where the terminal shows images (`docs/tui.md`, "Pixels"), by one of three protocols:
//!
//! - **Kitty** (sw.kovidgoyal.net/kitty/graphics-protocol): a PNG placed at `z=-1`, under the text, so names and
//!   markers drawn as cells stay on top and cells left in the default colours show the image. Each new image gets the
//!   other of two ids and the old one is deleted after it, so the map does not flicker. In tmux the image is sent
//!   through to the terminal outside (`allow-passthrough on`) and shown by Unicode placeholders: cells of U+10EEEE
//!   whose colour names the image and whose diacritics its row and column – text that tmux keeps in place.
//! - **iTerm2** (iterm2.com/documentation-images.html): a PNG in the cells, the names written over it again after it.
//! - **Sixel** (DEC VT330/VT340; as xterm, foot and WezTerm read it): the pixels in at most 256 colours – the most
//!   frequent ones, the rest the nearest of them –, the names written over it again after it. In a tmux that does
//!   not draw Sixel itself, `--pixels sixel` sends it through tmux to the terminal outside (`allow-passthrough on`),
//!   placed by the pane's position, which tmux is asked for.
//!
//! Which one a terminal shows is found at start (`detect`).

use std::collections::HashMap;
use std::io::{self, Write};

use ratatui::layout::Rect;

use super::cells::Cell;

/// The two image ids, taken in turn; below 2^24, so a placeholder's colour can name them.
const IDS: [u32; 2] = [0x62_6901, 0x62_6902];
/// Bytes of base64 per Kitty escape sequence: the protocol's limit is 4096.
const CHUNK: usize = 4096;
/// The Kitty placeholder character.
const PLACEHOLDER: char = '\u{10EEEE}';
/// The diacritics that number a placeholder's row and column, in the order of kitty's rowcolumn-diacritics.txt
/// (sw.kovidgoyal.net/kitty/graphics-protocol, "Unicode placeholders").
#[rustfmt::skip]
const DIACRITICS: [char; 297] = [
    '\u{0305}', '\u{030D}', '\u{030E}', '\u{0310}', '\u{0312}', '\u{033D}', '\u{033E}', '\u{033F}', '\u{0346}', '\u{034A}',
    '\u{034B}', '\u{034C}', '\u{0350}', '\u{0351}', '\u{0352}', '\u{0357}', '\u{035B}', '\u{0363}', '\u{0364}', '\u{0365}',
    '\u{0366}', '\u{0367}', '\u{0368}', '\u{0369}', '\u{036A}', '\u{036B}', '\u{036C}', '\u{036D}', '\u{036E}', '\u{036F}',
    '\u{0483}', '\u{0484}', '\u{0485}', '\u{0486}', '\u{0487}', '\u{0592}', '\u{0593}', '\u{0594}', '\u{0595}', '\u{0597}',
    '\u{0598}', '\u{0599}', '\u{059C}', '\u{059D}', '\u{059E}', '\u{059F}', '\u{05A0}', '\u{05A1}', '\u{05A8}', '\u{05A9}',
    '\u{05AB}', '\u{05AC}', '\u{05AF}', '\u{05C4}', '\u{0610}', '\u{0611}', '\u{0612}', '\u{0613}', '\u{0614}', '\u{0615}',
    '\u{0616}', '\u{0617}', '\u{0657}', '\u{0658}', '\u{0659}', '\u{065A}', '\u{065B}', '\u{065D}', '\u{065E}', '\u{06D6}',
    '\u{06D7}', '\u{06D8}', '\u{06D9}', '\u{06DA}', '\u{06DB}', '\u{06DC}', '\u{06DF}', '\u{06E0}', '\u{06E1}', '\u{06E2}',
    '\u{06E4}', '\u{06E7}', '\u{06E8}', '\u{06EB}', '\u{06EC}', '\u{0730}', '\u{0732}', '\u{0733}', '\u{0735}', '\u{0736}',
    '\u{073A}', '\u{073D}', '\u{073F}', '\u{0740}', '\u{0741}', '\u{0743}', '\u{0745}', '\u{0747}', '\u{0749}', '\u{074A}',
    '\u{07EB}', '\u{07EC}', '\u{07ED}', '\u{07EE}', '\u{07EF}', '\u{07F0}', '\u{07F1}', '\u{07F3}', '\u{0816}', '\u{0817}',
    '\u{0818}', '\u{0819}', '\u{081B}', '\u{081C}', '\u{081D}', '\u{081E}', '\u{081F}', '\u{0820}', '\u{0821}', '\u{0822}',
    '\u{0823}', '\u{0825}', '\u{0826}', '\u{0827}', '\u{0829}', '\u{082A}', '\u{082B}', '\u{082C}', '\u{082D}', '\u{0951}',
    '\u{0953}', '\u{0954}', '\u{0F82}', '\u{0F83}', '\u{0F86}', '\u{0F87}', '\u{135D}', '\u{135E}', '\u{135F}', '\u{17DD}',
    '\u{193A}', '\u{1A17}', '\u{1A75}', '\u{1A76}', '\u{1A77}', '\u{1A78}', '\u{1A79}', '\u{1A7A}', '\u{1A7B}', '\u{1A7C}',
    '\u{1B6B}', '\u{1B6D}', '\u{1B6E}', '\u{1B6F}', '\u{1B70}', '\u{1B71}', '\u{1B72}', '\u{1B73}', '\u{1CD0}', '\u{1CD1}',
    '\u{1CD2}', '\u{1CDA}', '\u{1CDB}', '\u{1CE0}', '\u{1DC0}', '\u{1DC1}', '\u{1DC3}', '\u{1DC4}', '\u{1DC5}', '\u{1DC6}',
    '\u{1DC7}', '\u{1DC8}', '\u{1DC9}', '\u{1DCB}', '\u{1DCC}', '\u{1DD1}', '\u{1DD2}', '\u{1DD3}', '\u{1DD4}', '\u{1DD5}',
    '\u{1DD6}', '\u{1DD7}', '\u{1DD8}', '\u{1DD9}', '\u{1DDA}', '\u{1DDB}', '\u{1DDC}', '\u{1DDD}', '\u{1DDE}', '\u{1DDF}',
    '\u{1DE0}', '\u{1DE1}', '\u{1DE2}', '\u{1DE3}', '\u{1DE4}', '\u{1DE5}', '\u{1DE6}', '\u{1DFE}', '\u{20D0}', '\u{20D1}',
    '\u{20D4}', '\u{20D5}', '\u{20D6}', '\u{20D7}', '\u{20DB}', '\u{20DC}', '\u{20E1}', '\u{20E7}', '\u{20E9}', '\u{20F0}',
    '\u{2CEF}', '\u{2CF0}', '\u{2CF1}', '\u{2DE0}', '\u{2DE1}', '\u{2DE2}', '\u{2DE3}', '\u{2DE4}', '\u{2DE5}', '\u{2DE6}',
    '\u{2DE7}', '\u{2DE8}', '\u{2DE9}', '\u{2DEA}', '\u{2DEB}', '\u{2DEC}', '\u{2DED}', '\u{2DEE}', '\u{2DEF}', '\u{2DF0}',
    '\u{2DF1}', '\u{2DF2}', '\u{2DF3}', '\u{2DF4}', '\u{2DF5}', '\u{2DF6}', '\u{2DF7}', '\u{2DF8}', '\u{2DF9}', '\u{2DFA}',
    '\u{2DFB}', '\u{2DFC}', '\u{2DFD}', '\u{2DFE}', '\u{2DFF}', '\u{A66F}', '\u{A67C}', '\u{A67D}', '\u{A6F0}', '\u{A6F1}',
    '\u{A8E0}', '\u{A8E1}', '\u{A8E2}', '\u{A8E3}', '\u{A8E4}', '\u{A8E5}', '\u{A8E6}', '\u{A8E7}', '\u{A8E8}', '\u{A8E9}',
    '\u{A8EA}', '\u{A8EB}', '\u{A8EC}', '\u{A8ED}', '\u{A8EE}', '\u{A8EF}', '\u{A8F0}', '\u{A8F1}', '\u{AAB0}', '\u{AAB2}',
    '\u{AAB3}', '\u{AAB7}', '\u{AAB8}', '\u{AABE}', '\u{AABF}', '\u{AAC1}', '\u{FE20}', '\u{FE21}', '\u{FE22}', '\u{FE23}',
    '\u{FE24}', '\u{FE25}', '\u{FE26}', '\u{10A0F}', '\u{10A38}', '\u{1D185}', '\u{1D186}', '\u{1D187}', '\u{1D188}', '\u{1D189}',
    '\u{1D1AA}', '\u{1D1AB}', '\u{1D1AC}', '\u{1D1AD}', '\u{1D242}', '\u{1D243}', '\u{1D244}',
];

/// How images reach the terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Kitty,
    /// Kitty by Unicode placeholders, sent through tmux.
    KittyTmux,
    Iterm2,
    Sixel,
    /// Sixel sent through tmux to the terminal outside, placed by the pane's position.
    SixelTmux,
}

impl Protocol {
    /// `kitty`, `iterm2` or `sixel` (`kitty` in tmux: through it, by placeholders).
    pub fn parse(s: &str) -> Option<Protocol> {
        match s {
            "kitty" if in_tmux() => Some(Protocol::KittyTmux),
            "kitty" => Some(Protocol::Kitty),
            "iterm2" | "iterm" => Some(Protocol::Iterm2),
            "sixel" => Some(Protocol::Sixel),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Protocol::Kitty => "kitty",
            Protocol::KittyTmux => "kitty via tmux",
            Protocol::Iterm2 => "iterm2",
            Protocol::Sixel => "sixel",
            Protocol::SixelTmux => "sixel via tmux",
        }
    }

    /// Whether names have to be written over the image again after it (it covers the cells' text).
    fn covers_text(self) -> bool {
        matches!(self, Protocol::Iterm2 | Protocol::Sixel | Protocol::SixelTmux)
    }
}

fn in_tmux() -> bool {
    std::env::var_os("TMUX").is_some_and(|v| !v.is_empty())
}

/// What the view changed by, to send a new image only then.
pub type Key = u64;

/// An image to send: where, its pixels (RGB, row by row), the names and markers to draw over it.
#[derive(Debug)]
struct Pending {
    area: Rect,
    size: (usize, usize),
    pixels: Vec<[u8; 3]>,
    overlay: Vec<Cell>,
}

/// The image to send and the one on the screen.
#[derive(Debug)]
pub struct Image {
    pub protocol: Protocol,
    key: Option<Key>,
    pending: Option<Pending>,
    /// The Kitty id on the screen.
    shown: Option<u32>,
    /// Where an image stands that is to go (the look changed, the map was hidden).
    hide: Option<Rect>,
    /// Where the image stands.
    area: Option<Rect>,
    /// Where tmux's pane begins in the terminal outside, in cells (column, row): for Sixel through tmux, which is
    /// placed there by the terminal's own cursor.
    pub pane: (u16, u16),
}

impl Image {
    pub fn new(protocol: Protocol) -> Image {
        let pane = if protocol == Protocol::SixelTmux { tmux_pane().unwrap_or((0, 0)) } else { (0, 0) };
        Image { protocol, key: None, pending: None, shown: None, hide: None, area: None, pane }
    }

    /// Whether the image for `key` is on the screen or about to be.
    pub fn shows(&self, key: Key) -> bool {
        self.key == Some(key) && self.hide.is_none()
    }

    pub fn set(&mut self, key: Key, area: Rect, size: (usize, usize), pixels: Vec<[u8; 3]>, overlay: Vec<Cell>) {
        self.key = Some(key);
        self.pending = Some(Pending { area, size, pixels, overlay });
        self.hide = None;
    }

    /// No image any more (taken away with the next `flush`).
    pub fn hide(&mut self) {
        self.key = None;
        self.pending = None;
        if let Some(area) = self.area.take() {
            self.hide = Some(area);
        }
    }

    /// The text of a cell that shows the image by a placeholder (tmux), and the colour that names the image; `None`
    /// where the protocol needs none.
    pub fn placeholder(&self, col: u16, row: u16) -> Option<(String, [u8; 3])> {
        if self.protocol != Protocol::KittyTmux {
            return None;
        }
        let (r, c) = (DIACRITICS.get(usize::from(row))?, DIACRITICS.get(usize::from(col))?);
        let id = IDS[0];
        Some((format!("{PLACEHOLDER}{r}{c}"), [(id >> 16) as u8, (id >> 8) as u8, id as u8]))
    }

    /// Sends what changed since the last call. The cursor is kept where it was and the colours reset, as ratatui
    /// expects.
    pub fn flush(&mut self, out: &mut impl Write) -> io::Result<()> {
        if let Some(area) = self.hide.take() {
            match self.protocol {
                Protocol::Kitty | Protocol::KittyTmux => {
                    if let Some(id) = self.shown.take() {
                        self.kitty(out, &format!("\x1b_Ga=d,d=I,i={id},q=2\x1b\\"))?;
                    }
                }
                // Images in the cells go when the cells are written: blank them.
                Protocol::Iterm2 | Protocol::Sixel | Protocol::SixelTmux => {
                    write!(out, "\x1b7\x1b[0m")?;
                    for row in area.y..area.y + area.height {
                        write!(out, "\x1b[{};{}H{:w$}", row + 1, area.x + 1, "", w = usize::from(area.width))?;
                    }
                    write!(out, "\x1b8")?;
                }
            }
        }
        let Some(p) = self.pending.take() else { return out.flush() };
        let Pending { area, size: (w, h), pixels, overlay } = p;
        self.area = Some(area);
        write!(out, "\x1b7\x1b[{};{}H", area.y + 1, area.x + 1)?;
        match self.protocol {
            Protocol::Kitty | Protocol::KittyTmux => {
                let tmux = self.protocol == Protocol::KittyTmux;
                // In tmux one id, re-sent in place: the placeholders name it.
                let id = if tmux || self.shown != Some(IDS[0]) { IDS[0] } else { IDS[1] };
                let data = base64(&png(w, h, &pixels));
                let mut chunks = data.as_bytes().chunks(CHUNK).peekable();
                let mut first = true;
                while let Some(chunk) = chunks.next() {
                    let more = u8::from(chunks.peek().is_some());
                    let chunk = std::str::from_utf8(chunk).unwrap_or_default();
                    let head = if !first {
                        format!("m={more}")
                    } else if tmux {
                        // Transmit and make a virtual placement for the placeholders.
                        format!("a=T,f=100,t=d,i={id},q=2,U=1,c={},r={},m={more}", area.width, area.height)
                    } else {
                        // Transmit and place: quiet, cursor not moved, under the text, scaled to the area's cells.
                        format!("a=T,f=100,t=d,i={id},q=2,C=1,z=-1,c={},r={},m={more}", area.width, area.height)
                    };
                    first = false;
                    self.kitty(out, &format!("\x1b_G{head};{chunk}\x1b\\"))?;
                }
                if let Some(old) = self.shown.replace(id).filter(|&old| old != id) {
                    self.kitty(out, &format!("\x1b_Ga=d,d=I,i={old},q=2\x1b\\"))?;
                }
            }
            Protocol::Iterm2 => {
                let png = png(w, h, &pixels);
                write!(
                    out,
                    "\x1b]1337;File=inline=1;size={};width={};height={};preserveAspectRatio=0:{}\x07",
                    png.len(),
                    area.width,
                    area.height,
                    base64(&png)
                )?;
            }
            Protocol::Sixel => out.write_all(&sixel(w, h, &pixels))?,
            Protocol::SixelTmux => {
                // tmux's cursor is not the terminal's: the image is placed by a cursor move of its own, inside the
                // passthrough, and the terminal's cursor put back after it.
                let (col, row) = (self.pane.0 + area.x + 1, self.pane.1 + area.y + 1);
                let mut seq = format!("\x1b7\x1b[{row};{col}H").into_bytes();
                seq.extend_from_slice(&sixel(w, h, &pixels));
                seq.extend_from_slice(b"\x1b8");
                out.write_all(&tmux_passthrough(&seq))?;
            }
        }
        if self.protocol.covers_text() {
            write_cells(out, area, &overlay)?;
        }
        write!(out, "\x1b[0m\x1b8")?;
        out.flush()
    }

    /// A Kitty sequence, wrapped for tmux to pass it on where it goes through tmux.
    fn kitty(&self, out: &mut impl Write, seq: &str) -> io::Result<()> {
        if self.protocol == Protocol::KittyTmux {
            out.write_all(&tmux_passthrough(seq.as_bytes()))
        } else {
            out.write_all(seq.as_bytes())
        }
    }
}

/// A sequence wrapped for tmux to pass it on to the terminal outside: `DCS tmux; … ST`, its escape characters
/// doubled (tmux's `allow-passthrough`).
pub fn tmux_passthrough(seq: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(seq.len() + 16);
    out.extend_from_slice(b"\x1bPtmux;");
    for &b in seq {
        if b == 0x1b {
            out.push(0x1b);
        }
        out.push(b);
    }
    out.extend_from_slice(b"\x1b\\");
    out
}

/// Where the current tmux pane begins in the terminal outside (column, row), asked of tmux
/// (`display-message -p`): the pane's position in its window, below a status line at the top.
fn tmux_pane() -> Option<(u16, u16)> {
    let out = std::process::Command::new("tmux")
        .args(["display-message", "-p", "#{pane_left} #{pane_top} #{status} #{status-position}"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    parse_tmux_pane(&String::from_utf8_lossy(&out.stdout))
}

/// The answer of `tmux_pane`: `left top status position`, where `status` is `off`, `on` or the number of lines.
fn parse_tmux_pane(answer: &str) -> Option<(u16, u16)> {
    let mut parts = answer.split_whitespace();
    let (left, top) = (parts.next()?.parse().ok()?, parts.next()?.parse::<u16>().ok()?);
    let lines = match parts.next() {
        Some("on") => 1,
        Some(n) => n.parse().unwrap_or(0),
        None => 0,
    };
    let above = if parts.next() == Some("top") { lines } else { 0 };
    Some((left, top + above))
}

/// The cells of `overlay` that are not `SEE_THROUGH`, written at their places in true colour.
fn write_cells(out: &mut impl Write, area: Rect, overlay: &[Cell]) -> io::Result<()> {
    let cols = usize::from(area.width);
    let mut last: Option<usize> = None;
    for (at, cell) in overlay.iter().enumerate() {
        if cell.ch == super::cells::SEE_THROUGH {
            continue;
        }
        if last != Some(at.wrapping_sub(1)) || at % cols == 0 {
            write!(out, "\x1b[{};{}H", area.y as usize + at / cols + 1, area.x as usize + at % cols + 1)?;
        }
        let (f, b) = (cell.fg, cell.bg);
        write!(out, "\x1b[38;2;{};{};{};48;2;{};{};{}m{}", f[0], f[1], f[2], b[0], b[1], b[2], cell.ch)?;
        last = Some(at);
    }
    Ok(())
}

fn png(w: usize, h: usize, pixels: &[[u8; 3]]) -> Vec<u8> {
    let rgba: Vec<u8> = pixels.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    birdokulo_map::png::encode(w as u32, h as u32, &rgba)
}

/// The pixels as a Sixel image, the background left transparent: up to 256 colours – the most frequent, every other
/// pixel the nearest of them –, six rows per band, runs of the same sixel shortened (`!n`).
pub fn sixel(w: usize, h: usize, pixels: &[[u8; 3]]) -> Vec<u8> {
    let mut counts: HashMap<[u8; 3], u32> = HashMap::new();
    for p in pixels {
        *counts.entry(*p).or_default() += 1;
    }
    let mut by_count: Vec<([u8; 3], u32)> = counts.into_iter().collect();
    by_count.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let palette: Vec<[u8; 3]> = by_count.iter().take(256).map(|c| c.0).collect();
    let mut index: HashMap<[u8; 3], u8> = palette.iter().enumerate().map(|(i, c)| (*c, i as u8)).collect();
    let mut nearest = |c: [u8; 3]| -> u8 {
        *index.entry(c).or_insert_with(|| {
            let d = |p: &[u8; 3]| (0..3).map(|k| (i32::from(p[k]) - i32::from(c[k])).pow(2)).sum::<i32>();
            palette.iter().enumerate().min_by_key(|(_, p)| d(p)).map_or(0, |(i, _)| i as u8)
        })
    };
    let ids: Vec<u8> = pixels.iter().map(|p| nearest(*p)).collect();
    let mut out = Vec::with_capacity(w * h / 2);
    // P2 = 1: pixels no sixel sets keep what is under them.
    write!(out, "\x1bP0;1;0q\"1;1;{w};{h}").ok();
    for (i, c) in palette.iter().enumerate() {
        let pct = |v: u8| (u32::from(v) * 100 + 127) / 255;
        write!(out, "#{i};2;{};{};{}", pct(c[0]), pct(c[1]), pct(c[2])).ok();
    }
    let mut bits: Vec<Vec<u8>> = vec![Vec::new(); palette.len()];
    for band in (0..h).step_by(6) {
        let mut used = Vec::new();
        for row in band..(band + 6).min(h) {
            for x in 0..w {
                let c = usize::from(ids[row * w + x]);
                if bits[c].is_empty() {
                    bits[c] = vec![0; w];
                    used.push(c);
                }
                bits[c][x] |= 1 << (row - band);
            }
        }
        used.sort_unstable();
        for (k, &c) in used.iter().enumerate() {
            if k > 0 {
                out.push(b'$');
            }
            write!(out, "#{c}").ok();
            let line = std::mem::take(&mut bits[c]);
            let mut x = 0;
            while x < w {
                let v = line[x];
                let run = line[x..].iter().take_while(|&&u| u == v).count();
                let ch = 63 + v;
                if run > 3 {
                    write!(out, "!{run}").ok();
                    out.push(ch);
                } else {
                    out.extend(std::iter::repeat_n(ch, run));
                }
                x += run;
            }
        }
        out.push(b'-');
    }
    out.extend_from_slice(b"\x1b\\");
    out
}

/// Which protocol the terminal shows images by, tried in turn – Kitty, iTerm2, Sixel: each places a small image at
/// the top left by a sequence that moves the cursor past it where it is shown and is ignored where not, then asks
/// for the cursor (`crossterm::cursor::position`). In tmux, whose cursor is its own, Kitty images pass through it
/// unseen, so they are used only where `wanted` (from the command line) names them; Sixel tmux draws itself (where
/// built with it) and moves its cursor, so that is asked; where it does not draw it and `wanted` names Sixel, Sixel
/// goes through tmux to the terminal outside (`Protocol::SixelTmux`), unasked. `None` where nothing moved or no
/// answer came.
pub fn detect(wanted: Option<Protocol>) -> Option<Protocol> {
    use ratatui::crossterm::{cursor, execute, style::Print, terminal};
    if in_tmux() && wanted.is_some_and(|w| w != Protocol::Sixel) {
        return wanted;
    }
    let tmux = in_tmux();
    let one_pixel = base64(&png(1, 1, &[[0, 0, 0]]));
    let probes = [
        (Protocol::Kitty, format!("\x1b_Ga=T,f=24,t=d,s=1,v=1,i={},q=2,c=2,r=1;AAAA\x1b\\", IDS[0])),
        (Protocol::Iterm2, format!("\x1b]1337;File=inline=1;width=2;height=1;preserveAspectRatio=0:{one_pixel}\x07")),
        // 2 × 60 pixels: more than one row in any font, so the cursor goes down past it.
        (Protocol::Sixel, format!("\x1bP0;1;0q\"1;1;2;60#0;2;0;0;0{}\x1b\\", "#0~~-".repeat(10))),
    ];
    let mut out = io::stdout();
    let mut found = None;
    let tried = probes.iter().filter(|(p, _)| wanted.is_none_or(|w| w == *p) && (!tmux || *p == Protocol::Sixel));
    for (protocol, probe) in tried {
        let clear = terminal::Clear(terminal::ClearType::All);
        if execute!(out, clear, cursor::MoveTo(0, 0), Print(probe)).is_err() {
            break;
        }
        match cursor::position() {
            Ok((0, 0)) => {}
            Ok(_) => {
                found = Some(*protocol);
                break;
            }
            Err(_) => break,
        }
    }
    let _ = execute!(out, Print(format!("\x1b_Ga=d,d=I,i={},q=2\x1b\\", IDS[0])));
    if found.is_none() && tmux && wanted == Some(Protocol::Sixel) {
        return Some(Protocol::SixelTmux);
    }
    found
}

/// The size of a cell in pixels, from the terminal's size in pixels (`TIOCGWINSZ`), else asked of the terminal:
/// the cell's (`CSI 16 t`), else the text area's (`CSI 14 t`) divided by the cells; `None` where none says.
pub fn cell_pixels() -> Option<(u16, u16)> {
    use super::ask;
    let size = ratatui::crossterm::terminal::window_size().ok();
    size.filter(|s| s.width > 0 && s.height > 0 && s.columns > 0 && s.rows > 0)
        .and_then(|s| ask::cell_from_window((s.width, s.height), (s.columns, s.rows)))
        .or_else(ask::cell_size)
        .or_else(|| {
            let cells = ratatui::crossterm::terminal::size().ok()?;
            ask::cell_from_window(ask::window_size()?, cells)
        })
}

/// Standard base64 with padding (RFC 4648, section 4).
fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n =
            (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            if k <= c.len() {
                s.push(char::from(ABC[(n >> (18 - 6 * k)) as usize & 63]));
            } else {
                s.push('=');
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flushed(image: &mut Image) -> String {
        let mut out = Vec::new();
        image.flush(&mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn base64_as_the_rfc_gives_it() {
        // RFC 4648, section 10.
        for (input, out) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(input.as_bytes()), out);
        }
    }

    #[test]
    fn kitty_sends_in_chunks_and_swaps_ids() {
        let mut image = Image::new(Protocol::Kitty);
        let area = Rect::new(3, 2, 10, 5);
        // Noise, so the PNG is long enough for two chunks.
        let mut seed = 0x2545_f491u32;
        let noise: Vec<[u8; 3]> = (0..100 * 100)
            .map(|_| {
                // xorshift32
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let b = seed.to_le_bytes();
                [b[0], b[1], b[2]]
            })
            .collect();
        image.set(1, area, (100, 100), noise, Vec::new());
        let text = flushed(&mut image);
        assert!(
            text.starts_with("\x1b7\x1b[3;4H\x1b_Ga=T,f=100,t=d,i=6449409,q=2,C=1,z=-1,c=10,r=5,m=1;"),
            "{}",
            &text[..80]
        );
        assert!(text.contains("\x1b_Gm=0;") && text.ends_with("\x1b[0m\x1b8"));
        image.set(2, area, (1, 1), vec![[1, 2, 3]], Vec::new());
        let text = flushed(&mut image);
        assert!(text.contains("i=6449410") && text.contains("a=d,d=I,i=6449409"));
        image.hide();
        assert_eq!(flushed(&mut image), "\x1b_Ga=d,d=I,i=6449410,q=2\x1b\\");
    }

    #[test]
    fn tmux_wraps_the_sequences_and_names_the_image_in_placeholders() {
        let mut image = Image::new(Protocol::KittyTmux);
        let area = Rect::new(0, 0, 4, 2);
        image.set(1, area, (4, 2), vec![[9, 9, 9]; 8], Vec::new());
        let text = flushed(&mut image);
        assert!(text.contains("\x1bPtmux;\x1b\x1b_Ga=T,f=100,t=d,i=6449409,q=2,U=1,c=4,r=2,m=0;"));
        let (s, colour) = image.placeholder(2, 1).unwrap();
        assert_eq!(s, "\u{10EEEE}\u{030D}\u{030E}");
        assert_eq!(colour, [0x62, 0x69, 0x01]);
        assert!(Image::new(Protocol::Kitty).placeholder(0, 0).is_none());
    }

    #[test]
    fn sixel_through_tmux_is_wrapped_and_placed_by_the_pane() {
        assert_eq!(tmux_passthrough(b"\x1bPq#0~\x1b\\"), b"\x1bPtmux;\x1b\x1bPq#0~\x1b\x1b\\\x1b\\".to_vec());
        assert_eq!(parse_tmux_pane("0 0 on bottom\n"), Some((0, 0)));
        assert_eq!(parse_tmux_pane("81 0 on top\n"), Some((81, 1)));
        assert_eq!(parse_tmux_pane("0 12 2 top"), Some((0, 14)));
        assert_eq!(parse_tmux_pane("5 3 off top"), Some((5, 3)));
        assert_eq!(parse_tmux_pane(""), None);
        let mut image = Image::new(Protocol::Sixel);
        image.protocol = Protocol::SixelTmux;
        image.pane = (10, 1);
        image.set(1, Rect::new(2, 3, 1, 1), (1, 1), vec![[0, 0, 0]], Vec::new());
        let text = flushed(&mut image);
        // tmux's own cursor saved and moved first, then the terminal's, inside the passthrough.
        assert!(text.starts_with("\x1b7\x1b[4;3H\x1bPtmux;\x1b\x1b7\x1b\x1b[5;13H\x1b\x1bP0;1;0q"), "{text:?}");
        assert!(text.contains("\x1b\x1b\\\x1b\x1b8\x1b\\"), "{text:?}");
        assert_eq!(Protocol::SixelTmux.name(), "sixel via tmux");
    }

    #[test]
    fn sixel_bands_runs_and_colours() {
        // 5 × 7: red with a blue column; two bands, the second with one row.
        let (red, blue) = ([255, 0, 0], [0, 0, 255]);
        let pixels: Vec<[u8; 3]> = (0..35).map(|i| if i % 5 == 2 { blue } else { red }).collect();
        let s = String::from_utf8(sixel(5, 7, &pixels)).unwrap();
        assert_eq!(s, "\x1bP0;1;0q\"1;1;5;7#0;2;100;0;0#1;2;0;0;100#0~~?~~$#1??~??-#0@@?@@$#1??@??-\x1b\\");
        // More colours than fit: each beyond the 256 most frequent becomes the nearest of them.
        let many: Vec<[u8; 3]> = (0..300u32).map(|i| [(i % 256) as u8, (i / 256) as u8, 0]).collect();
        let s = String::from_utf8(sixel(300, 1, &many)).unwrap();
        assert!(s.contains("#255;") && !s.contains("#256;"));
        // Long runs shortened.
        let s = String::from_utf8(sixel(10, 6, &[red; 60])).unwrap();
        assert!(s.ends_with("#0!10~-\x1b\\"), "{s}");
    }

    #[test]
    fn iterm2_and_sixel_write_the_names_again() {
        for protocol in [Protocol::Iterm2, Protocol::Sixel] {
            let mut image = Image::new(protocol);
            let area = Rect::new(1, 1, 3, 1);
            let see = Cell { ch: super::super::cells::SEE_THROUGH, fg: [0; 3], bg: [0; 3] };
            let name = Cell { ch: 'A', fg: [1, 2, 3], bg: [4, 5, 6] };
            image.set(1, area, (3, 6), vec![[7, 7, 7]; 18], vec![see, name, see]);
            let text = flushed(&mut image);
            assert!(text.contains("\x1b[2;3H\x1b[38;2;1;2;3;48;2;4;5;6mA"), "{protocol:?}");
            if protocol == Protocol::Iterm2 {
                assert!(text.contains("\x1b]1337;File=inline=1;size="));
            }
            image.hide();
            assert_eq!(flushed(&mut image), "\x1b7\x1b[0m\x1b[2;2H   \x1b8");
        }
    }
}
