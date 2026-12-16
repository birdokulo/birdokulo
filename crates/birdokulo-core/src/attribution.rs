// SPDX-License-Identifier: AGPL-3.0-or-later
//! What an answer must say about where its data comes from (spec § 7.3): the attribution each source's licence asks
//! for. A source without an entry has none on record yet – add it before serving that source.

/// The attribution of a source, by its code in the intermediate format.
pub fn attribution(source: &str) -> Option<&'static str> {
    Some(match source {
        // dl-de/zero-2.0 asks for none; named anyway, as the Geoportal Berlin suggests.
        "be" => "Geoportal Berlin / Adressen Berlin, dl-de/zero-2.0",
        // The coordinates are converted to WGS 84 – "Daten geändert"/"Daten bearbeitet" as the states ask.
        "bb" => "© GeoBasis-DE/LGB, dl-de/by-2-0 (Daten geändert)",
        "bw" => "Datenquelle: LGL, www.lgl-bw.de, dl-de/by-2-0",
        // Any use without conditions (hvbg.hessen.de/geoinformation/open-data, read 2026-12-16), but a source note
        // that is given must mark changes – the coordinates are converted to WGS 84.
        "he" => "Hessische Verwaltung für Bodenmanagement und Geoinformation, dl-de/zero-2.0 (Daten geändert)",
        "sh" => "© GeoBasis-DE/LVermGeo SH/CC BY 4.0 (Quelle verändert)",
        // dl-de/zero-2.0 asks for none; named anyway.
        "nw" => "Geobasis NRW, dl-de/zero-2.0",
        // OPEN: the year should be that of the delivery, not fixed.
        "rp" => "©GeoBasis-DE / LVermGeoRP2026, dl-de/by-2-0, www.lvermgeo.rlp.de [Daten bearbeitet]",
        "sn" => "Quelle: GeoSN, dl-de/by-2-0",
        "st" => "© GeoBasis-DE / LVermGeo ST, dl-de/by-2-0",
        "hb" => "Landesamt GeoInformation Bremen, CC BY 4.0 (Daten geändert)",
        "hh" => "Freie und Hansestadt Hamburg, Landesbetrieb Geoinformation und Vermessung (LGV), dl-de/by-2-0",
        "mv" => "© GeoBasis-DE/M-V 2026, CC BY 4.0 (Daten geändert)",
        "ni" => "LGLN (2026) CC BY 4.0 (Daten geändert)",
        // OPEN: the Saarland's pages name CC BY 4.0 or dl-de/by-2.0; its API says "none".
        "sl" => "© GeoBasis DE/LVGL-SL (2026)",
        // "Quellenvermerk gemäß Absatz 2 Nummer 1" on the download page (2026-12-14).
        "th" => "© GDI-Th, CC BY 4.0 (Daten geändert)",
        "osm" => "© OpenStreetMap contributors, ODbL 1.0",
        _ => return None,
    })
}

/// The attributions for a list of sources, each once, in order.
pub fn attributions<'a>(sources: impl IntoIterator<Item = &'a String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for text in sources.into_iter().filter_map(|s| attribution(s)) {
        if !out.iter().any(|o| o == text) {
            out.push(text.to_owned());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_sources_are_named() {
        let sources = ["bb".to_owned(), "osm".to_owned(), "interpolated".to_owned(), "osm".to_owned()];
        assert_eq!(attributions(&sources), vec![attribution("bb").unwrap(), attribution("osm").unwrap()]);
    }
}
