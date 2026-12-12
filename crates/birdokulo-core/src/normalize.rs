// SPDX-License-Identifier: AGPL-3.0-or-later
//! Normalisation of names (spec § 5.1): applied the same way to the index and to a query.

/// Lower case, `ß` → `ss`, `ä ö ü` → `ae oe ue`, other diacritics removed.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'ß' => out.push_str("ss"),
            'ä' | 'æ' => out.push_str("ae"),
            'ö' | 'œ' => out.push_str("oe"),
            'ü' => out.push_str("ue"),
            'à' | 'á' | 'â' | 'ã' | 'å' | 'ā' | 'ą' => out.push('a'),
            'ç' | 'ć' | 'č' => out.push('c'),
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' | 'ě' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' | 'ī' => out.push('i'),
            'ł' => out.push('l'),
            'ñ' | 'ń' | 'ň' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ø' | 'ō' => out.push('o'),
            'ř' => out.push('r'),
            'ś' | 'š' => out.push('s'),
            'ù' | 'ú' | 'û' | 'ū' | 'ů' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'ź' | 'ż' | 'ž' => out.push('z'),
            '–' | '—' => out.push('-'),
            c => out.push(c),
        }
    }
    out
}

/// Expands the usual abbreviations of a folded word: `str.`, `str` and a word ending in `str.` or `str` → `…strasse`;
/// `pl.` and a word ending in `pl.` → `…platz`.
fn expand(word: &str) -> String {
    if let Some(stem) = word.strip_suffix("str.").or_else(|| word.strip_suffix("str")) {
        return format!("{stem}strasse");
    }
    if let Some(stem) = word.strip_suffix("pl.") {
        return format!("{stem}platz");
    }
    word.to_owned()
}

/// The key a name is compared by: folded, abbreviations expanded, only letters and digits.
/// `Bismarckstraße`, `Bismarck-Straße`, `Bismarck Str.` and `bismarckstr` share the key `bismarckstrasse`.
pub fn key(text: &str) -> String {
    fold(text)
        .split_whitespace()
        .map(expand)
        .flat_map(|word| word.chars().filter(|c| c.is_alphanumeric()).collect::<Vec<_>>())
        .collect()
}

/// The edit distance (Levenshtein) between two keys, or `None` once it is certainly above `max`.
pub fn distance(a: &str, b: &str, max: usize) -> Option<usize> {
    if a.is_ascii() && b.is_ascii() {
        // Keys are almost always ASCII (umlauts and ß are folded): no allocation per comparison.
        if a.len().abs_diff(b.len()) > max {
            return None;
        }
        return levenshtein(a.as_bytes(), b.as_bytes(), max);
    }
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    levenshtein(&a, &b, max)
}

fn levenshtein<T: PartialEq>(a: &[T], b: &[T], max: usize) -> Option<usize> {
    if a.len().abs_diff(b.len()) > max {
        return None;
    }
    // Rows on the stack for the usual key lengths; longer keys allocate.
    const ROW: usize = 64;
    let (mut p, mut c) = ([0usize; ROW], [0usize; ROW]);
    let (mut pv, mut cv);
    let (previous, current): (&mut [usize], &mut [usize]) = if b.len() < ROW {
        (&mut p[..=b.len()], &mut c[..=b.len()])
    } else {
        pv = vec![0; b.len() + 1];
        cv = vec![0; b.len() + 1];
        (&mut pv[..], &mut cv[..])
    };
    let (mut previous, mut current) = (previous, current);
    for (j, v) in previous.iter_mut().enumerate() {
        *v = j;
    }
    for (i, ca) in a.iter().enumerate() {
        current[0] = i + 1;
        let mut lowest = current[0];
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            current[j + 1] = (previous[j] + cost).min(previous[j + 1] + 1).min(current[j] + 1);
            lowest = lowest.min(current[j + 1]);
        }
        if lowest > max {
            return None;
        }
        std::mem::swap(&mut previous, &mut current);
    }
    Some(previous[b.len()]).filter(|d| *d <= max)
}

/// How many typing errors a key of this length may have (spec § 5.3): 1 up to 8 letters, 2 above.
pub fn tolerance(key: &str) -> usize {
    if key.chars().count() <= 8 { 1 } else { 2 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spellings_of_a_street_share_a_key() {
        for spelling in ["Bismarckstraße", "Bismarck-Straße", "Bismarck Str.", "bismarckstr", "BISMARCKSTRASSE"] {
            assert_eq!(key(spelling), "bismarckstrasse", "{spelling}");
        }
        assert_eq!(key("Straße des 17. Juni"), "strassedes17juni");
        assert_eq!(key("Karl-Marx-Allee"), key("Karl Marx Allee"));
        assert_eq!(key("München"), key("Muenchen"));
        assert_eq!(key("Frankfurt (Oder)"), "frankfurtoder");
        assert_eq!(key("Alexanderpl."), "alexanderplatz");
    }

    #[test]
    fn distances_stop_early() {
        assert_eq!(distance("bismarckstrasse", "bismarkstrasse", 2), Some(1));
        assert_eq!(distance("kitten", "sitting", 3), Some(3));
        assert_eq!(distance("kitten", "sitting", 2), None);
        assert_eq!(distance("a", "abcd", 2), None);
    }
}
