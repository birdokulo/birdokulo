// SPDX-License-Identifier: AGPL-3.0-or-later
//! Questions to the terminal whose answers crossterm does not read: the size of a cell in pixels (`CSI 16 t`), of
//! the text area in pixels (`CSI 14 t`) and the terminal's name and version (XTVERSION, `CSI > 0 q`). Each question is followed by one for the cursor (`CSI 6n`),
//! which every terminal this is asked of answers (it was asked before, `crossterm::cursor::position`), so reading up
//! to that answer never waits for one that does not come; whatever came before it is the answer to the question, or
//! nothing. Unix only, from `/dev/tty`, a byte at a time so nothing after the answer is taken from crossterm.

/// The answer to `query`, without the cursor's; `None` where the terminal answered nothing else, did not answer the
/// cursor (checked first) or this is not Unix.
pub fn ask(query: &str) -> Option<String> {
    #[cfg(unix)]
    {
        use std::io::{Read, Write};
        ratatui::crossterm::cursor::position().ok()?;
        let mut tty = std::fs::OpenOptions::new().read(true).write(true).open("/dev/tty").ok()?;
        write!(tty, "{query}\x1b[6n").ok()?;
        tty.flush().ok()?;
        let mut got = Vec::new();
        let mut byte = [0u8; 1];
        // The cursor's answer, `ESC [ row ; column R`, ends what is read.
        while got.len() < 4096 && tty.read(&mut byte).ok()? == 1 {
            got.push(byte[0]);
            if byte[0] == b'R'
                && let Some(start) = got.iter().rposition(|&b| b == 0x1b)
                && got[start + 1..got.len() - 1].iter().skip(1).all(|b| b.is_ascii_digit() || *b == b';')
                && got.get(start + 1) == Some(&b'[')
            {
                got.truncate(start);
                let answer = String::from_utf8_lossy(&got).into_owned();
                return (!answer.is_empty()).then_some(answer);
            }
        }
        None
    }
    #[cfg(not(unix))]
    {
        let _ = query;
        None
    }
}

/// The size of a cell in pixels from the answer to `CSI 16 t`, `CSI 6 ; height ; width t`: width and height.
pub fn parse_cell_size(answer: &str) -> Option<(u16, u16)> {
    parse_size(answer, "\x1b[6;")
}

/// The size of the text area in pixels from the answer to `CSI 14 t`, `CSI 4 ; height ; width t`: width and height.
pub fn parse_window_size(answer: &str) -> Option<(u16, u16)> {
    parse_size(answer, "\x1b[4;")
}

/// `height ; width t` after `head`, as width and height; `None` where either is missing or 0.
fn parse_size(answer: &str, head: &str) -> Option<(u16, u16)> {
    let rest = answer.split(head).nth(1)?;
    let (h, rest) = rest.split_once(';')?;
    let w = rest.split('t').next()?;
    let (w, h) = (w.parse().ok()?, h.parse().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

/// The size of a cell from the size of the text area in pixels and in cells (columns, rows); `None` where a cell
/// would be less than a pixel.
pub fn cell_from_window((w, h): (u16, u16), (cols, rows): (u16, u16)) -> Option<(u16, u16)> {
    let cell = (w.checked_div(cols)?, h.checked_div(rows)?);
    (cell.0 > 0 && cell.1 > 0).then_some(cell)
}

/// The terminal's name and version from the answer to XTVERSION, `DCS > | text ST`.
pub fn parse_version(answer: &str) -> Option<String> {
    let rest = answer.split("\x1bP>|").nth(1)?;
    let text = rest.split(['\x1b', '\x07']).next()?;
    (!text.is_empty()).then(|| text.to_string())
}

/// The size of a cell in pixels, asked of the terminal (`CSI 16 t`).
pub fn cell_size() -> Option<(u16, u16)> {
    parse_cell_size(&ask("\x1b[16t")?)
}

/// The size of the text area in pixels, asked of the terminal (`CSI 14 t`).
pub fn window_size() -> Option<(u16, u16)> {
    parse_window_size(&ask("\x1b[14t")?)
}

/// The terminal's name and version (XTVERSION).
pub fn version() -> Option<String> {
    parse_version(&ask("\x1b[>0q")?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_answers() {
        assert_eq!(parse_cell_size("\x1b[6;20;10t"), Some((10, 20)));
        assert_eq!(parse_cell_size("\x1b[6;0;10t"), None);
        assert_eq!(parse_cell_size("junk"), None);
        assert_eq!(parse_cell_size("\x1b[4;800;1000t"), None, "the window's answer is not the cell's");
        assert_eq!(parse_window_size("\x1b[4;800;1000t"), Some((1000, 800)));
        assert_eq!(parse_window_size("\x1b[4;800t"), None);
        assert_eq!(cell_from_window((1000, 800), (100, 40)), Some((10, 20)));
        assert_eq!(cell_from_window((1000, 800), (0, 40)), None);
        assert_eq!(cell_from_window((50, 800), (100, 40)), None);
        assert_eq!(
            parse_version("\x1bP>|WezTerm 20240203-110809-5046fc22\x1b\\").as_deref(),
            Some("WezTerm 20240203-110809-5046fc22")
        );
        assert_eq!(parse_version("\x1bP>|kitty(0.36.4)\x1b\\").as_deref(), Some("kitty(0.36.4)"));
        assert_eq!(parse_version(""), None);
    }
}
