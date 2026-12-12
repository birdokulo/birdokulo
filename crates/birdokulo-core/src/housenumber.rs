// SPDX-License-Identifier: AGPL-3.0-or-later
//! House numbers as a type of their own (spec § 4): one number, a block (`7-9`, `12a-c`) or a list (`72 & 74`).

use std::fmt;

use serde::{Deserialize, Serialize};

/// The highest house number.
pub const MAX: u32 = 99_999;

/// One house number: a number and an optional suffix – letters (`12a`) or a sub-number (`12/1`, `12/1a`; Hamburg writes
/// `12-1`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct HouseNumber {
    /// 1 to [`MAX`].
    pub number: u32,
    /// Lower case, empty if there is none: `a`, `bc`, `/1`.
    pub suffix: String,
}

impl HouseNumber {
    /// A number without suffix.
    pub fn plain(number: u32) -> Self {
        HouseNumber { number, suffix: String::new() }
    }

    /// Reads one house number: `27`, `27a`, `27 a`, `27A`, `12/1`, and a sub-number as the states write it – `12-1`,
    /// `15a-1`, `15A/1`, `11A1` – all kept as `12/1`, `15a/1`, `11a/1`.
    pub fn parse(text: &str) -> Option<Self> {
        let text: String = text.split_whitespace().collect::<String>().to_lowercase();
        let digits = text.chars().take_while(char::is_ascii_digit).count();
        if digits == 0 || digits > 5 {
            return None;
        }
        let number: u32 = text[..digits].parse().ok()?;
        (1..=MAX).contains(&number).then_some(())?;
        Some(HouseNumber { number, suffix: suffix(&text[digits..])? })
    }

    /// Whether it is plain: no suffix.
    pub fn is_plain(&self) -> bool {
        self.suffix.is_empty()
    }
}

impl fmt::Display for HouseNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.number, self.suffix)
    }
}

/// Letters (at most two), then perhaps a sub-number – `/`, `-` or, after letters, nothing, then one to three digits and
/// again at most two letters; written as `a/1b`.
fn suffix(text: &str) -> Option<String> {
    let letters = |s: &str| s.chars().take_while(char::is_ascii_lowercase).count();
    let first = letters(text);
    let rest = &text[first..];
    if first > 2 {
        return None;
    }
    if rest.is_empty() {
        return Some(text.to_owned());
    }
    let sub = match rest.strip_prefix(['/', '-']) {
        Some(sub) => sub,
        None if first > 0 => rest,
        None => return None,
    };
    let digits = sub.chars().take_while(char::is_ascii_digit).count();
    let tail = &sub[digits..];
    ((1..=3).contains(&digits) && letters(tail) == tail.len() && tail.len() <= 2)
        .then(|| format!("{}/{}", &text[..first], sub))
}

/// What a query asks for: one house number, a block or a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HouseNumbers {
    /// `27`, `12a`.
    One(HouseNumber),
    /// `7-9`, `7 bis 9`, `12a-c`: from one to the other, both included.
    Block(HouseNumber, HouseNumber),
    /// `72 & 74`, `72 und 74`, `72, 74`, `72/74`.
    List(Vec<HouseNumber>),
}

impl HouseNumbers {
    /// Reads what a query asks for; the text is the run of words that holds the house number.
    pub fn parse(text: &str) -> Option<Self> {
        let text = crate::normalize::fold(text);
        let text = text.trim();
        if let Some((from, to)) = text.split_once(" bis ") {
            return Self::block(from.trim(), to.trim());
        }
        // `7-9` is a block; `22-1`, where the second number is smaller, is a sub-number as Hamburg writes it.
        if let Some((from, to)) = text.split_once('-') {
            return Self::block(from.trim(), to.trim()).or_else(|| HouseNumber::parse(text).map(HouseNumbers::One));
        }
        // `;` is how OpenStreetMap lists several numbers of one building.
        for separator in ["&", " und ", " u. ", " u ", ",", ";"] {
            if text.contains(separator) {
                let parts: Option<Vec<_>> = text.split(separator).map(|part| HouseNumber::parse(part.trim())).collect();
                return parts.filter(|parts| parts.len() >= 2).map(HouseNumbers::List);
            }
        }
        // `72/74` is a list when the second number is larger and on the same side; `12/1` is one house number.
        if let Some((a, b)) = text.split_once('/')
            && let (Some(a), Some(b)) = (HouseNumber::parse(a), HouseNumber::parse(b))
            && a.is_plain()
            && b.is_plain()
            && b.number > a.number
            && a.number % 2 == b.number % 2
        {
            return Some(HouseNumbers::List(vec![a, b]));
        }
        HouseNumber::parse(text).map(HouseNumbers::One)
    }

    fn block(from: &str, to: &str) -> Option<Self> {
        let from = HouseNumber::parse(from)?;
        // `12a-c`: the second part is a suffix of the same number.
        let to = if !to.is_empty() && to.chars().all(|c| c.is_ascii_alphabetic()) {
            HouseNumber { number: from.number, suffix: to.to_lowercase() }
        } else {
            HouseNumber::parse(to)?
        };
        (from < to).then_some(HouseNumbers::Block(from, to))
    }

    /// Whether an existing house number belongs to what is asked for.
    pub fn contains(&self, number: &HouseNumber) -> bool {
        match self {
            HouseNumbers::One(one) => one == number,
            HouseNumbers::List(list) => list.contains(number),
            HouseNumbers::Block(from, to) if from.number == to.number => {
                number.number == from.number && from <= number && number <= to
            }
            HouseNumbers::Block(from, to) => {
                number.is_plain() && from.number <= number.number && number.number <= to.number
            }
        }
    }

    /// The house numbers that must exist for a complete answer: the one, every one of a list, and a block's numbers on
    /// the same side (7-9: 7 and 9; 12a-c: 12a, 12b, 12c; 7-10: just the two ends).
    pub fn required(&self) -> Vec<HouseNumber> {
        match self {
            HouseNumbers::One(one) => vec![one.clone()],
            HouseNumbers::List(list) => list.clone(),
            HouseNumbers::Block(from, to) if from.number == to.number => {
                let (Some(a), Some(b)) = (from.suffix.chars().next(), to.suffix.chars().next()) else {
                    return vec![from.clone(), to.clone()];
                };
                (a..=b).map(|c| HouseNumber { number: from.number, suffix: c.to_string() }).collect()
            }
            HouseNumbers::Block(from, to) if from.number % 2 == to.number % 2 => {
                (from.number..=to.number).step_by(2).map(HouseNumber::plain).collect()
            }
            HouseNumbers::Block(from, to) => vec![from.clone(), to.clone()],
        }
    }
}

impl fmt::Display for HouseNumbers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HouseNumbers::One(one) => write!(f, "{one}"),
            HouseNumbers::Block(from, to) => write!(f, "{from}–{to}"),
            HouseNumbers::List(list) => {
                let parts: Vec<String> = list.iter().map(ToString::to_string).collect();
                write!(f, "{}", parts.join(", "))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(text: &str) -> HouseNumber {
        HouseNumber::parse(text).unwrap()
    }

    #[test]
    fn single_numbers() {
        assert_eq!(n("27"), HouseNumber::plain(27));
        assert_eq!(n("27a"), n("27 A"));
        assert_eq!(n("12/1").suffix, "/1");
        assert!(n("12") < n("12a") && n("12a") < n("13"));
        for wrong in ["", "a", "0", "123456", "12abc", "12/", "12/a", "12/1234", "17.", "1a/", "6ppp", "12a-c"] {
            assert_eq!(HouseNumber::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn blocks_and_lists() {
        let block = HouseNumbers::Block(n("7"), n("9"));
        for text in ["7-9", "7–9", "7 - 9", "7 bis 9"] {
            assert_eq!(HouseNumbers::parse(text), Some(block.clone()), "{text}");
        }
        assert_eq!(block.required(), vec![n("7"), n("9")]);
        assert!(block.contains(&n("8")) && !block.contains(&n("8a")) && !block.contains(&n("10")));
        let list = HouseNumbers::List(vec![n("72"), n("74")]);
        for text in ["72 & 74", "72 u. 74", "72 und 74", "72, 74", "72/74", "72;74"] {
            assert_eq!(HouseNumbers::parse(text), Some(list.clone()), "{text}");
        }
        let letters = HouseNumbers::parse("12a-c").unwrap();
        assert_eq!(letters, HouseNumbers::parse("12a–12c").unwrap());
        assert_eq!(letters.required(), vec![n("12a"), n("12b"), n("12c")]);
        assert!(!letters.contains(&n("12")));
        assert_eq!(HouseNumbers::parse("12/1"), Some(HouseNumbers::One(n("12/1"))));
        assert_eq!(HouseNumbers::parse("9 bis 7"), None);
        assert_eq!(HouseNumbers::parse("22-1"), Some(HouseNumbers::One(n("22/1"))));
        assert_eq!(n("22-1a"), n("22/1a"));
        assert_eq!(n("22/1a").to_string(), "22/1a");
        for (written, kept) in [("15a-1", "15a/1"), ("15A/1", "15a/1"), ("11A1", "11a/1"), ("12 a / 1", "12a/1")] {
            assert_eq!(n(written).to_string(), kept, "{written}");
        }
        assert_eq!(HouseNumbers::parse("15a-1"), Some(HouseNumbers::One(n("15a/1"))));
        assert!(n("15a") < n("15a/1") && n("15a/1") < n("15b"));
        assert_eq!(letters.to_string(), "12a–12c");
    }
}
