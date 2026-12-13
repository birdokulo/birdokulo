// SPDX-License-Identifier: AGPL-3.0-or-later
//! Typing errors in a key map (spec § 5.3, § 9): the keys within a few edits of a word, found by walking the map with
//! one row of the edit-distance table per character – computed as the walk goes, never built ahead.
//!
//! Until 0.2.2 this was a Levenshtein automaton built ahead (`fst`'s): milliseconds to build and up to 10,000 states of
//! 4 KB each, so a thread kept the last eight – and a server for Germany grew by up to a gigabyte with them (spec § 9).
//! A row is a dozen bytes on the stack of the walk, and nothing is kept between queries.

use fst::Automaton;

/// The longest word, in characters, whose typing errors are looked for this way; a longer one is compared only with
/// keys of the same beginning (`frozen.rs`). Keys are rarely longer than 40 characters.
pub(crate) const LONGEST: usize = 63;

/// The most typing errors looked for (spec § 5.3 allows two).
const MOST: usize = 3;

/// The cells of a row kept: those within `max` of the diagonal – any other is certainly above `max`.
const BAND: usize = 2 * MOST + 1;

/// The keys within `max` edits (insertions, deletions, substitutions of a character) of a word.
#[derive(Debug)]
pub(crate) struct Typos {
    wanted: Vec<char>,
    /// At most [`MOST`]; a cell above `max` is kept at `max + 1`.
    max: u8,
}

/// Where the walk is: of the edit distances of what was read so far to each start of the word, those within `max` of
/// the diagonal – cell `k` is the start of `depth - max + k` characters –, and the bytes of a character not yet
/// complete (keys are UTF-8; almost always ASCII, as umlauts and ß are folded). A dozen bytes, copied as the walk goes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Row {
    band: [u8; BAND],
    /// How many characters were read.
    depth: u16,
    pending: [u8; 4],
    pending_len: u8,
}

impl Typos {
    /// None for a word longer than [`LONGEST`] or more than [`MOST`] errors.
    pub(crate) fn new(wanted: &str, max: usize) -> Option<Self> {
        let wanted: Vec<char> = wanted.chars().collect();
        (wanted.len() <= LONGEST && max <= MOST).then_some(Typos { wanted, max: max as u8 })
    }

    /// The start of the word cell `k` of a row at `depth` stands for, if it is one: `0..=len`.
    fn start_of(&self, depth: u16, k: usize) -> Option<usize> {
        let j = (usize::from(depth) + k).checked_sub(usize::from(self.max))?;
        (j <= self.wanted.len()).then_some(j)
    }

    /// The distance to the whole word, if it is within the band.
    fn whole(&self, row: &Row) -> Option<u8> {
        let k = (self.wanted.len() + usize::from(self.max)).checked_sub(usize::from(row.depth))?;
        row.band.get(k).copied().filter(|_| k <= 2 * usize::from(self.max))
    }

    /// The next row once character `c` is read.
    fn step(&self, row: &Row, c: char) -> Row {
        let limit = self.max + 1;
        let depth = row.depth.saturating_add(1);
        let width = 2 * usize::from(self.max);
        let mut next = Row { band: [limit; BAND], depth, pending: [0; 4], pending_len: 0 };
        for k in 0..=width {
            let Some(j) = self.start_of(depth, k) else { continue };
            next.band[k] = if j == 0 {
                // The empty start: every character read is an insertion.
                u8::try_from(depth).unwrap_or(u8::MAX).min(limit)
            } else {
                // The same start of the word one row up is cell k + 1 there, the start one shorter cell k.
                let replace = row.band[k].saturating_add(u8::from(self.wanted[j - 1] != c));
                let insert = if k < width { row.band[k + 1].saturating_add(1) } else { limit };
                let delete = if k > 0 { next.band[k - 1].saturating_add(1) } else { limit };
                replace.min(insert).min(delete).min(limit)
            };
        }
        next
    }
}

/// How many bytes a UTF-8 character has, by its first byte.
fn char_len(first: u8) -> u8 {
    match first {
        0xf0.. => 4,
        0xe0.. => 3,
        _ => 2,
    }
}

impl Automaton for Typos {
    type State = Row;

    fn start(&self) -> Row {
        let limit = self.max + 1;
        let mut row = Row { band: [limit; BAND], depth: 0, pending: [0; 4], pending_len: 0 };
        for k in 0..=2 * usize::from(self.max) {
            if let Some(j) = self.start_of(0, k) {
                row.band[k] = (j as u8).min(limit);
            }
        }
        row
    }

    fn is_match(&self, row: &Row) -> bool {
        row.pending_len == 0 && self.whole(row).is_some_and(|d| d <= self.max)
    }

    fn can_match(&self, row: &Row) -> bool {
        row.band[..=2 * usize::from(self.max)].iter().any(|&d| d <= self.max)
    }

    fn accept(&self, row: &Row, byte: u8) -> Row {
        if row.pending_len == 0 && byte < 0x80 {
            return self.step(row, char::from(byte));
        }
        // A character of several bytes: gathered, then read as one.
        let mut next = *row;
        if byte >= 0xc0 || next.pending_len == 0 {
            next.pending_len = 0;
        }
        if usize::from(next.pending_len) < next.pending.len() {
            next.pending[usize::from(next.pending_len)] = byte;
            next.pending_len += 1;
        }
        if next.pending_len < char_len(next.pending[0]) {
            return next;
        }
        // A broken sequence, which no key holds, counts as one character unlike any of the word.
        let c = std::str::from_utf8(&next.pending[..usize::from(next.pending_len)])
            .ok()
            .and_then(|s| s.chars().next())
            .unwrap_or(char::REPLACEMENT_CHARACTER);
        self.step(&next, c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::normalize::distance;

    /// The distance the walk finds for a whole key, as the map's search would.
    fn walk(wanted: &str, key: &str, max: usize) -> Option<usize> {
        let typos = Typos::new(wanted, max).unwrap();
        let mut row = typos.start();
        for b in key.bytes() {
            if !typos.can_match(&row) {
                return None;
            }
            row = typos.accept(&row, b);
        }
        typos.is_match(&row).then(|| usize::from(typos.whole(&row).unwrap()))
    }

    #[test]
    fn the_walk_agrees_with_the_distance() {
        let words = [
            "bismarckstrasse",
            "bismarkstrasse",
            "bismarckstr",
            "hauptstrasse",
            "haupstrasse",
            "berlin",
            "brelin",
            "a",
            "",
            "kitten",
            "sitting",
            "łodz",
            "lodz",
            "straßburg",
            "strasburg",
            "fernsehturm",
        ];
        for a in words {
            for b in words {
                for max in 0..=3 {
                    assert_eq!(walk(a, b, max), distance(a, b, max), "{a:?} {b:?} {max}");
                }
            }
        }
    }

    #[test]
    fn the_walk_agrees_with_the_distance_on_random_words() {
        let mut seed = 20261213u64;
        let mut word = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let len = (seed >> 60) as usize;
            (0..len).map(|i| ['a', 'b', 'c', 'ä'][((seed >> (2 * i + 8)) & 3) as usize]).collect::<String>()
        };
        for _ in 0..3000 {
            let (a, b) = (word(), word());
            for max in 0..=2 {
                assert_eq!(walk(&a, &b, max), distance(&a, &b, max), "{a:?} {b:?} {max}");
            }
        }
    }

    #[test]
    fn a_map_is_searched() {
        let map = fst::Map::from_iter([("bismarckstrasse", 1), ("bismarkstrasse", 2), ("hauptstrasse", 3)]).unwrap();
        let typos = Typos::new("bismarckstrase", 2).unwrap();
        let found = fst::IntoStreamer::into_stream(map.search(&typos)).into_str_vec().unwrap();
        assert_eq!(found, [("bismarckstrasse".to_owned(), 1), ("bismarkstrasse".to_owned(), 2)]);
        assert!(Typos::new(&"x".repeat(LONGEST + 1), 2).is_none());
        assert!(Typos::new(&"x".repeat(LONGEST), 2).is_some());
    }
}
