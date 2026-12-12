// SPDX-License-Identifier: AGPL-3.0-or-later
//! The query parser (spec § 5.2): every way to read a query as street, house number, postcode and place. Which of
//! them is right, the index decides.

use crate::housenumber::HouseNumbers;

/// One way to understand a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    /// The words of the street, as typed.
    pub street: String,
    /// The house number(s), if the query has any.
    pub numbers: Option<HouseNumbers>,
    /// A postcode: five digits.
    pub postcode: Option<String>,
    /// The words of the place or district, as typed; empty if none.
    pub place: String,
    /// Whether the split between street and place lies at a comma or at the house number – the more natural readings.
    pub natural: bool,
}

/// A word of the query, or a comma.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Word(String),
    Comma,
}

fn tokens(query: &str) -> Vec<Token> {
    let mut out = Vec::new();
    for part in query.replace(',', " , ").split_whitespace() {
        out.push(if part == "," { Token::Comma } else { Token::Word(part.to_owned()) });
    }
    out
}

/// Whether a word may start a house number: a digit first, and not an ordinal (`17.` in „Straße des 17. Juni“).
fn starts_number(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_digit()) && !word.ends_with('.')
}

fn is_postcode(word: &str) -> bool {
    word.len() == 5 && word.chars().all(|c| c.is_ascii_digit())
}

/// The longest run of tokens from `start` (at most four) that reads as house numbers, with its end.
fn number_at(tokens: &[Token], start: usize) -> Option<(HouseNumbers, usize)> {
    let Token::Word(first) = &tokens[start] else { return None };
    if !starts_number(first) || is_postcode(first) {
        return None;
    }
    (start + 1..=(start + 4).min(tokens.len())).rev().find_map(|end| {
        let text: Vec<&str> = tokens[start..end]
            .iter()
            .map(|token| match token {
                Token::Word(word) => word.as_str(),
                Token::Comma => ",",
            })
            .collect();
        if matches!(tokens[end - 1], Token::Comma) {
            return None;
        }
        HouseNumbers::parse(&text.join(" ")).map(|numbers| (numbers, end))
    })
}

/// Every reading of a query, the more natural ones first.
pub fn readings(query: &str) -> Vec<Reading> {
    let mut tokens = tokens(query);
    let postcode = tokens.iter().position(|t| matches!(t, Token::Word(w) if is_postcode(w))).map(|at| {
        let Token::Word(word) = tokens.remove(at) else { unreachable!() };
        word
    });
    // Each place a house number may stand gives its own readings; without any, the query is street and place alone.
    let mut numbered: Vec<(HouseNumbers, usize, usize)> =
        (0..tokens.len()).filter_map(|start| number_at(&tokens, start).map(|(n, end)| (n, start, end))).collect();
    // A run inside a longer run (the `9` of `7 - 9`) is not a reading of its own.
    let all = numbered.clone();
    numbered.retain(|(_, start, end)| !all.iter().any(|(_, s, e)| s <= start && end <= e && (s, e) != (start, end)));

    let mut out = Vec::new();
    if numbered.is_empty() {
        split(&tokens, None, None, &postcode, &mut out);
    }
    for (numbers, start, end) in numbered {
        let mut rest = tokens[..start].to_vec();
        rest.extend_from_slice(&tokens[end..]);
        split(&rest, Some(numbers), Some(start), &postcode, &mut out);
    }
    out.sort_by_key(|reading| !reading.natural);
    out
}

/// Every split of the words into street and place, in both orders. `at` is where the house number stood.
fn split(
    tokens: &[Token],
    numbers: Option<HouseNumbers>,
    at: Option<usize>,
    postcode: &Option<String>,
    out: &mut Vec<Reading>,
) {
    let words: Vec<(usize, &str)> = tokens
        .iter()
        .enumerate()
        .filter_map(|(i, t)| match t {
            Token::Word(w) => Some((i, w.as_str())),
            Token::Comma => None,
        })
        .collect();
    let commas: Vec<usize> = tokens.iter().enumerate().filter(|(_, t)| **t == Token::Comma).map(|(i, _)| i).collect();
    let join = |part: &[(usize, &str)]| part.iter().map(|(_, w)| *w).collect::<Vec<_>>().join(" ");
    for k in 0..=words.len() {
        let (a, b) = words.split_at(k);
        // The token index where the split lies: between the last word of `a` and the first of `b`.
        let lo = a.last().map_or(0, |(i, _)| i + 1);
        let hi = b.first().map_or(tokens.len(), |(i, _)| *i);
        let natural = commas.iter().any(|c| (lo..=hi).contains(c))
            || at.is_some_and(|at| (lo..=hi).contains(&at))
            || a.is_empty()
            || b.is_empty();
        for (street, place) in [(a, b), (b, a)] {
            if street.is_empty() || (a.is_empty() || b.is_empty()) && !place.is_empty() {
                continue;
            }
            out.push(Reading {
                street: join(street),
                numbers: numbers.clone(),
                postcode: postcode.clone(),
                place: join(place),
                natural,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::housenumber::HouseNumber;

    fn has(query: &str, street: &str, numbers: &str, place: &str) -> bool {
        let numbers = HouseNumbers::parse(numbers);
        readings(query).iter().any(|r| r.street == street && r.numbers == numbers && r.place == place)
    }

    #[test]
    fn the_usual_ways_to_write_an_address() {
        assert!(has("Bismarckstraße 27 Köln", "Bismarckstraße", "27", "Köln"));
        assert!(has("27 Bismarckstraße Köln", "Bismarckstraße", "27", "Köln"));
        assert!(has("Köln, Bismarckstraße 27", "Bismarckstraße", "27", "Köln"));
        let with_postcode = readings("Bismarckstr. 27, 50672 Köln");
        assert!(
            with_postcode
                .iter()
                .any(|r| r.street == "Bismarckstr." && r.place == "Köln" && r.postcode.as_deref() == Some("50672"))
        );
    }

    #[test]
    fn blocks_lists_and_street_numbers() {
        assert!(has("Musterstraße 7-9 Berlin", "Musterstraße", "7-9", "Berlin"));
        assert!(has("Musterstraße 7 - 9, Berlin", "Musterstraße", "7-9", "Berlin"));
        assert!(has("Musterallee 72 & 74", "Musterallee", "72 & 74", ""));
        assert!(has("Musterallee 72 und 74", "Musterallee", "72 & 74", ""));
        assert!(has("Straße des 17. Juni 3", "Straße des 17. Juni", "3", ""));
        let first = &readings("Musterstraße 7 - 9")[0];
        assert_eq!(first.numbers, Some(HouseNumbers::Block(HouseNumber::plain(7), HouseNumber::plain(9))));
    }

    #[test]
    fn without_number() {
        assert!(
            readings("Unter den Linden Berlin").iter().any(|r| r.street == "Unter den Linden" && r.numbers.is_none())
        );
    }
}
