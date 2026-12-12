// SPDX-License-Identifier: AGPL-3.0-or-later
//! Where an address lies, as codes (spec § 6): the state and the country from the municipality key.
//!
//! The first two digits of a German municipality key (*Amtlicher Gemeindeschlüssel*, AGS) are the state's key
//! (*Länderschlüssel*, 01 Schleswig-Holstein to 16 Thüringen); the state is given as its ISO 3166-2 code.

/// The ISO 3166-2 codes of the German states, by the two first digits of the municipality key (01 to 16).
const STATES: [&str; 16] = [
    "DE-SH", "DE-HH", "DE-NI", "DE-HB", "DE-NW", "DE-HE", "DE-RP", "DE-BW", "DE-BY", "DE-SL", "DE-BE", "DE-BB",
    "DE-MV", "DE-SN", "DE-ST", "DE-TH",
];

/// The state of a municipality key, as an ISO 3166-2 code (`DE-BE`); none for an empty or unknown key.
pub fn state(municipality_key: &str) -> Option<&'static str> {
    if municipality_key.len() != 8 || !municipality_key.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number: usize = municipality_key[..2].parse().ok()?;
    STATES.get(number.checked_sub(1)?).copied()
}

/// The country of a municipality key, as an ISO 3166-1 code: `DE` wherever [`state`] knows the state.
pub fn country(municipality_key: &str) -> Option<&'static str> {
    state(municipality_key).map(|_| "DE")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_from_the_key() {
        assert_eq!(state("11000000"), Some("DE-BE"));
        assert_eq!(state("12054000"), Some("DE-BB"), "Potsdam");
        assert_eq!(state("01001000"), Some("DE-SH"));
        assert_eq!(state("16051000"), Some("DE-TH"));
        assert_eq!(country("05315000"), Some("DE"), "Köln");
        for wrong in ["", "17000000", "00000000", "1100000", "1100000x"] {
            assert_eq!(state(wrong), None, "{wrong}");
        }
    }
}
