// SPDX-License-Identifier: AGPL-3.0-or-later
//! What a query in free text may name besides an address or a place (spec § 5.9): a coordinate in the ways people
//! write one, a kilometre of a motorway, a crossing of two streets.

/// Reads a coordinate as latitude and longitude, if the text is one and nothing else: decimal degrees
/// (`52.5200, 13.4050`, `52,5200 13,4050`, `N 52.52° E 13.405°`), degrees, minutes and seconds (`52°31'12"N
/// 13°24'18"E`), or UTM (`33U 391779 5820072`, `32N 691608 5334760`). Two plain numbers need a decimal point each –
/// "10115 12" is no coordinate.
pub fn coordinate(text: &str) -> Option<(f64, f64)> {
    let text = text.trim();
    if text.len() > 80 || !text.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    utm(text).or_else(|| degrees(text)).filter(|(lat, lon)| lat.abs() <= 90.0 && lon.abs() <= 180.0)
}

fn utm(text: &str) -> Option<(f64, f64)> {
    let upper = text.to_ascii_uppercase();
    let rest = upper.strip_prefix("UTM").unwrap_or(&upper).trim();
    let parts: Vec<&str> = rest.split([' ', ',', ';']).filter(|p| !p.is_empty()).collect();
    let (zone, band, numbers) = match parts[..] {
        [zone, e, n] if zone.ends_with(|c: char| c.is_ascii_alphabetic()) => {
            (&zone[..zone.len() - 1], &zone[zone.len() - 1..], [e, n])
        }
        [zone, band, e, n] if band.len() == 1 => (zone, band, [e, n]),
        _ => return None,
    };
    let zone: u8 = zone.parse().ok().filter(|z| (1..=60).contains(z))?;
    let band = band.chars().next().filter(|c| ('C'..='X').contains(c) && !matches!(c, 'I' | 'O'))?;
    let number = |t: &str| t.trim_end_matches('M').trim_end_matches(['E', 'N']).parse::<f64>().ok();
    let (e, n) = (number(numbers[0])?, number(numbers[1])?);
    // The northern half only: bands N to X.
    if band < 'N' || !(100_000.0..=900_000.0).contains(&e) || !(0.0..=9_400_000.0).contains(&n) {
        return None;
    }
    Some(birdokulo_sources::utm::to_wgs84(zone, e, n))
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Token {
    Number(f64, bool),
    Degree,
    Minute,
    Second,
    /// N or S with its sign; E or W.
    North(f64),
    East(f64),
}

fn degrees(text: &str) -> Option<(f64, f64)> {
    let chars: Vec<char> = text.chars().collect();
    // A comma is a decimal one where no point is and each number has one: "52,5200 13,4050".
    let decimal_comma = !text.contains('.')
        && chars.windows(3).filter(|w| w[1] == ',' && w[0].is_ascii_digit() && w[2].is_ascii_digit()).count() == 2;
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let digit = |j: usize| chars.get(j).is_some_and(char::is_ascii_digit);
        if c.is_ascii_digit() || (matches!(c, '-' | '+') && digit(i + 1)) {
            let mut number = String::from(c);
            let mut point = false;
            i += 1;
            while let Some(&d) = chars.get(i) {
                if d.is_ascii_digit() {
                    number.push(d);
                } else if !point && digit(i + 1) && (d == '.' || (d == ',' && decimal_comma)) {
                    number.push('.');
                    point = true;
                } else {
                    break;
                }
                i += 1;
            }
            tokens.push(Token::Number(number.parse().ok()?, point));
            continue;
        }
        match c {
            '°' | 'º' => tokens.push(Token::Degree),
            '\'' | '′' | '’' | '´' => {
                if chars.get(i + 1) == Some(&c) {
                    tokens.push(Token::Second);
                    i += 1;
                } else {
                    tokens.push(Token::Minute);
                }
            }
            '"' | '″' | '”' | '“' => tokens.push(Token::Second),
            'N' | 'n' => tokens.push(Token::North(1.0)),
            'S' | 's' => tokens.push(Token::North(-1.0)),
            // O for Ost.
            'E' | 'e' | 'O' | 'o' => tokens.push(Token::East(1.0)),
            'W' | 'w' => tokens.push(Token::East(-1.0)),
            ' ' | ',' | ';' | '/' | '\t' => {}
            _ => return None,
        }
        i += 1;
    }
    // The hemispheres before or after their numbers, but the same way for both.
    let letters: Vec<Token> =
        tokens.iter().copied().filter(|t| matches!(t, Token::North(_) | Token::East(_))).collect();
    let rest: Vec<Token> = tokens.iter().copied().filter(|t| !matches!(t, Token::North(_) | Token::East(_))).collect();
    let mut values: Vec<(f64, bool, bool)> = Vec::new();
    let mut at = 0;
    while at < rest.len() {
        let Token::Number(degree, point) = rest[at] else { return None };
        at += 1;
        let marked = rest.get(at) == Some(&Token::Degree);
        let mut value = degree.abs();
        if marked {
            at += 1;
            for (unit, sign) in [(60.0, Token::Minute), (3600.0, Token::Second)] {
                if let (Some(Token::Number(part, _)), Some(s)) = (rest.get(at), rest.get(at + 1))
                    && *s == sign
                    && (0.0..60.0).contains(part)
                {
                    value += part / unit;
                    at += 2;
                }
            }
        }
        values.push((if degree.is_sign_negative() { -value } else { value }, point, marked));
    }
    let [a, b] = values[..] else { return None };
    match letters[..] {
        [] if (a.1 || a.2) && (b.1 || b.2) => Some((a.0, b.0)),
        [Token::North(ns), Token::East(ew)] => Some((a.0 * ns, b.0 * ew)),
        [Token::East(ew), Token::North(ns)] => Some((b.0 * ns, a.0 * ew)),
        _ => None,
    }
}

/// Reads a kilometre of a motorway: `A9 km 120`, `A 9, km 120,5`, `BAB 9 Kilometer 120`, `km 120 A9` – the road's
/// number as OpenStreetMap writes it (`A 9`) and the kilometre.
pub fn kilometre(text: &str) -> Option<(String, f64)> {
    let text = text.to_lowercase().replace("kilometer", "km").replace("autobahn", "a").replace("bab", "a");
    let (before, after) = text.split_once("km")?;
    let number = |t: &str| t.trim().replace(',', ".").parse::<f64>().ok().filter(|n| (0.0..1500.0).contains(n));
    let road = |t: &str| {
        let digits = t.trim().trim_matches([',', ';', ':']).trim().strip_prefix('a')?.trim();
        (!digits.is_empty() && digits.len() <= 3 && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| format!("A {digits}"))
    };
    if let (Some(road), Some(km)) = (road(before), number(after)) {
        return Some((road, km));
    }
    // "km 120 A9", "120 km A9"
    let rest = format!("{before} {after}");
    let (km, road_text) = rest.trim().split_once([' '])?;
    Some((road(road_text)?, number(km)?))
}

/// Reads two streets and, after a comma, a place: `Friedrichstraße / Unter den Linden, Berlin`, `Hauptstraße Ecke
/// Nebenweg`, `Kreuzung Hauptstraße und Nebenweg`, `Hauptstraße & Nebenweg`.
pub fn crossing(text: &str) -> Option<(String, String, String)> {
    let (streets, place) = match text.split_once(',') {
        Some((s, p)) => (s, p.trim()),
        None => (text, ""),
    };
    let lower = streets.to_lowercase();
    // Lower case may change a text's length in bytes (İ): then the places found would not fit.
    if lower.len() != streets.len() {
        return None;
    }
    let from = ["kreuzung ", "ecke "].iter().find(|w| lower.starts_with(**w)).map_or(0, |w| w.len());
    let mut words = vec!["/", "&", " ecke "];
    if from > 0 {
        words.push(" und ");
    }
    let (at, word) = words.iter().find_map(|w| lower[from..].find(w).map(|at| (from + at, *w)))?;
    let (a, b) = (streets[from..at].trim(), streets[at + word.len()..].trim());
    // Both are names: "Musterstraße 72/74" is a list of house numbers.
    let name = |t: &str| t.chars().filter(|c| c.is_alphabetic()).count() >= 3 || numbered(t);
    (name(a) && name(b)).then(|| (a.to_owned(), b.to_owned(), place.to_owned()))
}

/// A road's number: `B 96`, `L30`.
fn numbered(text: &str) -> bool {
    let mut c = text.chars();
    c.next().is_some_and(|l| matches!(l.to_ascii_uppercase(), 'B' | 'L' | 'K'))
        && !c.as_str().trim().is_empty()
        && c.as_str().trim().bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(text: &str, lat: f64, lon: f64) {
        let (a, b) = coordinate(text).unwrap_or_else(|| panic!("{text}"));
        assert!((a - lat).abs() < 2e-3 && (b - lon).abs() < 2e-3, "{text}: {a}, {b}");
    }

    #[test]
    fn coordinates_as_people_write_them() {
        for text in [
            "52.5200, 13.4050",
            "52.52 13.405",
            "52,5200 13,4050",
            "52,5200, 13,4050",
            "52.52;13.405",
            "N 52.52 E 13.405",
            "52.52° N, 13.405° E",
            "13.405 O 52.52 N",
            "52°31'12\"N 13°24'18\"E",
            "52° 31′ 12″ N, 13° 24′ 18″ O",
            "52°31'12''N 13°24'18''E",
            "52° 31.2' N 13° 24.3' E",
            "33U 391779 5820072",
            "UTM 33 N 391779 5820072",
        ] {
            near(text, 52.52, 13.405);
        }
        near("-33.8688, 151.2093", -33.8688, 151.2093);
        near("33.8688 S 151.2093 E", -33.8688, 151.2093);
        for text in [
            "10115 Berlin",
            "10115",
            "10115 12",
            "12, 13",
            "Musterstraße 7",
            "91.5, 13.4",
            "52.52",
            "7-9",
            "",
            "52.5 13.4 7.1",
            "S 7",
            "12345 67890",
        ] {
            assert_eq!(coordinate(text), None, "{text}");
        }
    }

    #[test]
    fn kilometres_of_a_motorway() {
        for text in ["A9 km 120,5", "A 9, km 120.5", "BAB 9 Kilometer 120,5", "Autobahn 9 km 120,5", "km 120,5 A9"] {
            assert_eq!(kilometre(text), Some(("A 9".to_owned(), 120.5)), "{text}");
        }
        for text in ["A9", "km 12", "Kmstraße 7", "B 96 km 3", "Am Markt 3"] {
            assert_eq!(kilometre(text), None, "{text}");
        }
    }

    #[test]
    fn crossings_of_two_streets() {
        let two = |a: &str, b: &str, p: &str| Some((a.to_owned(), b.to_owned(), p.to_owned()));
        assert_eq!(crossing("Hauptstraße / Nebenweg, Berlin"), two("Hauptstraße", "Nebenweg", "Berlin"));
        assert_eq!(crossing("Hauptstraße Ecke Nebenweg"), two("Hauptstraße", "Nebenweg", ""));
        assert_eq!(crossing("Kreuzung Hauptstraße und Nebenweg"), two("Hauptstraße", "Nebenweg", ""));
        assert_eq!(crossing("Hauptstraße/B 96"), two("Hauptstraße", "B 96", ""));
        assert_eq!(crossing("Musterstraße 72/74"), None);
        assert_eq!(crossing("Straße der Einheit und Freiheit"), None);
    }
}
