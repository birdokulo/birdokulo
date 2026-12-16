// SPDX-License-Identifier: AGPL-3.0-or-later
//! The map as an image, sent by the Kitty graphics protocol (sw.kovidgoyal.net/kitty/graphics-protocol): a PNG
//! (`f=100`) placed over the map's cells at `z=-1`, under the text, so names and markers drawn as cells stay on top
//! and cells left in the default colours show the image. Each new image gets the other of two ids and the old one is
//! deleted after it, so the map does not flicker. Kitty, Ghostty, WezTerm, Rio and Warp state support; others are
//! found at start (`supported`).

use std::io::{self, Write};

use ratatui::layout::Rect;

/// The two image ids, taken in turn.
const IDS: [u32; 2] = [0x6269_7201, 0x6269_7202];
/// Bytes of base64 per escape sequence: the protocol's limit is 4096.
const CHUNK: usize = 4096;

/// What the view changed by, to send a new image only then.
pub type Key = (u64, u64, u64, usize, Rect, (u16, u16));

/// The image to send and the one on the screen.
#[derive(Debug, Default)]
pub struct Image {
    key: Option<Key>,
    /// PNG and where, still to send.
    pending: Option<(Rect, Vec<u8>)>,
    /// The id on the screen.
    shown: Option<u32>,
    /// Delete the shown image (the look changed, the map was hidden).
    hide: bool,
}

impl Image {
    /// Whether the image for `key` is on the screen or about to be.
    pub fn shows(&self, key: Key) -> bool {
        self.key == Some(key) && !self.hide
    }

    pub fn set(&mut self, key: Key, area: Rect, png: Vec<u8>) {
        self.key = Some(key);
        self.pending = Some((area, png));
        self.hide = false;
    }

    /// No image any more (sent with the next `flush`).
    pub fn hide(&mut self) {
        self.key = None;
        self.pending = None;
        self.hide = self.shown.is_some();
    }

    /// Sends what changed since the last call: the new image, then deletes the old. The cursor is kept where it was,
    /// as ratatui expects.
    pub fn flush(&mut self, out: &mut impl Write) -> io::Result<()> {
        if self.hide {
            if let Some(id) = self.shown.take() {
                write!(out, "\x1b_Ga=d,d=I,i={id},q=2\x1b\\")?;
            }
            self.hide = false;
        }
        if let Some((area, png)) = self.pending.take() {
            let id = if self.shown == Some(IDS[0]) { IDS[1] } else { IDS[0] };
            write!(out, "\x1b7\x1b[{};{}H", area.y + 1, area.x + 1)?;
            let data = base64(&png);
            let mut chunks = data.as_bytes().chunks(CHUNK).peekable();
            let mut first = true;
            while let Some(chunk) = chunks.next() {
                let more = u8::from(chunks.peek().is_some());
                if first {
                    // Transmit and place: PNG, quiet, cursor not moved, under the text, scaled to the area's cells.
                    write!(
                        out,
                        "\x1b_Ga=T,f=100,t=d,i={id},q=2,C=1,z=-1,c={},r={},m={more};",
                        area.width, area.height
                    )?;
                    first = false;
                } else {
                    write!(out, "\x1b_Gm={more};")?;
                }
                out.write_all(chunk)?;
                out.write_all(b"\x1b\\")?;
            }
            if let Some(old) = self.shown.replace(id) {
                write!(out, "\x1b_Ga=d,d=I,i={old},q=2\x1b\\")?;
            }
            write!(out, "\x1b8")?;
        }
        out.flush()
    }
}

/// Whether the terminal shows Kitty images: one of a single pixel is placed over two cells at the top left without
/// `C=1`, so a terminal that shows it moves the cursor past it; one that does not ignores the sequence. Then deleted.
/// Asks for the cursor (`crossterm::cursor::position`); `false` where no answer comes.
pub fn supported() -> bool {
    use ratatui::crossterm::{cursor, execute, style::Print, terminal};
    let mut out = io::stdout();
    let probe = format!("\x1b_Ga=T,f=24,t=d,s=1,v=1,i={},q=2,c=2,r=1;AAAA\x1b\\", IDS[0]);
    let placed = execute!(out, cursor::MoveTo(0, 0), terminal::Clear(terminal::ClearType::CurrentLine), Print(probe))
        .is_ok()
        && cursor::position().ok() == Some((2, 0));
    let _ = execute!(out, Print(format!("\x1b_Ga=d,d=I,i={},q=2\x1b\\", IDS[0])));
    placed
}

/// The size of a cell in pixels, from the terminal's size in pixels (`TIOCGWINSZ`); `None` where it is not known.
pub fn cell_pixels() -> Option<(u16, u16)> {
    let size = ratatui::crossterm::terminal::window_size().ok()?;
    (size.width > 0 && size.height > 0 && size.columns > 0 && size.rows > 0)
        .then(|| (size.width / size.columns, size.height / size.rows))
        .filter(|&(w, h)| w > 0 && h > 0)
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

    #[test]
    fn base64_as_the_rfc_gives_it() {
        // RFC 4648, section 10.
        for (input, out) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(input.as_bytes()), out);
        }
    }

    #[test]
    fn sends_in_chunks_and_swaps_ids() {
        let mut image = Image::default();
        let area = Rect::new(3, 2, 10, 5);
        image.set((0, 0, 0, 0, area, (8, 16)), area, vec![7; 5000]);
        let mut out = Vec::new();
        image.flush(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("\x1b7\x1b[3;4H\x1b_Ga=T,f=100,t=d,i=1651077633,q=2,C=1,z=-1,c=10,r=5,m=1;"));
        assert!(text.contains("\x1b_Gm=0;") && text.ends_with("\x1b8"));
        image.set((1, 0, 0, 0, area, (8, 16)), area, vec![1]);
        let mut out = Vec::new();
        image.flush(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("i=1651077634") && text.contains("a=d,d=I,i=1651077633"));
        image.hide();
        let mut out = Vec::new();
        image.flush(&mut out).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "\x1b_Ga=d,d=I,i=1651077634,q=2\x1b\\");
    }
}
