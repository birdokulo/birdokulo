// SPDX-License-Identifier: AGPL-3.0-or-later
//! Official house coordinates in the nationwide format *Hauskoordinaten Deutschland* (HK-DE) as the states deliver
//! them: UTF-8, semicolon-separated, 26 fields, no header, UTM coordinates. Seen in Berlin's delivery (2026-12-10);
//! Brandenburg's delivery (format "ZSHH", 2026-12-10) has the same layout with a header line, which is skipped.
//! The open deliveries of other states end early, without the postal fields: 24 fields (Sachsen), 21 (Nordrhein-
//! Westfalen, with the date in field 21), 20 (Rheinland-Pfalz); or keep 26 with them empty (Baden-Württemberg,
//! Sachsen-Anhalt). A postcode is taken only where field 21 holds five digits.
//!
//! Not addresses, and skipped: buildings with a made-up number of more than five digits (Baden-Württemberg gives
//! 292,000 buildings without an address one derived from their coordinates, quality C) or the number 0 (Rheinland-
//! Pfalz: castles, farms).
//!
//! Fields used (1-based): 2 address identifier (`DEBE…`, its letters 3–4 name the state), 3 quality, 4 state key,
//! 5 state, 11 municipality (in Berlin: the borough), 13 locality (*Ortsteil*), 15 street, 16 house number, 17 its
//! addition, 18 UTM zone, 19 easting, 20 northing, 21 postcode, 24 postal locality – the district where field 13 is
//! empty (in Brandenburg, about half the addresses).

use birdokulo_core::Record;

use crate::utm;

/// What reading a file found.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    /// Addresses read.
    pub read: usize,
    /// Lines that are not an address in this format.
    pub skipped: usize,
}

/// City states, where the place is the state itself and the municipality field holds a borough.
const CITY_STATES: [&str; 2] = ["11", "02"];

/// Reads one delivery; `emit` gets each address.
pub fn read(text: &str, mut emit: impl FnMut(Record)) -> Counts {
    let mut counts = Counts::default();
    for line in text.lines() {
        match record(line) {
            Some(record) => {
                counts.read += 1;
                emit(record);
            }
            None if line.trim().is_empty() || line.starts_with("nba;") || line.starts_with("nba,") => {}
            None => counts.skipped += 1,
        }
    }
    counts
}

/// A municipality's name as people write it: Sachsen-Anhalt adds the kind ("Eisleben, Lutherstadt",
/// "Oschersleben (Bode), Stadt"), Sachsen puts "Stadt" in front ("Stadt Zwickau").
fn municipality(name: &str) -> &str {
    let name = name.split_once(", ").map_or(name, |(name, _)| name);
    name.strip_prefix("Stadt ").unwrap_or(name)
}

/// The fields of a line: separated by `;`, or – Hessen – by `,` with fields in double quotes.
fn fields(line: &str) -> Vec<String> {
    if line.contains(';') {
        return line.split(';').map(|f| f.trim().to_owned()).collect();
    }
    let mut out = vec![String::new()];
    let mut quoted = false;
    for c in line.chars() {
        match (c, quoted) {
            ('"', _) => quoted = !quoted,
            (',', false) => out.push(String::new()),
            (c, _) => out.last_mut().expect("never empty").push(c),
        }
    }
    out.iter().map(|f| f.trim().to_owned()).collect()
}

fn record(line: &str) -> Option<Record> {
    let owned = fields(line);
    let f: Vec<&str> = owned.iter().map(String::as_str).collect();
    from_fields(&f)
}

/// An address from the fields of HK-DE (0-based here), however a delivery carries them.
pub(crate) fn from_fields(f: &[&str]) -> Option<Record> {
    if f.len() < 20 || !f[1].starts_with("DE") || f[1].len() < 4 {
        return None;
    }
    if f[15].len() > 5 || f[15].trim_start_matches('0').is_empty() {
        return None;
    }
    let zone: u8 = f[17].parse().ok()?;
    let number = |text: &str| text.replace(',', ".").parse::<f64>().ok();
    let mut easting = number(f[18])?;
    let northing = number(f[19])?;
    // Some deliveries put the zone in front of the easting (33392931.938).
    if easting > 1_000_000.0 {
        easting %= 1_000_000.0;
    }
    let (lat, lon) = utm::to_wgs84(zone, easting, northing);
    let place = if CITY_STATES.contains(&f[3]) { f[4] } else { municipality(f[10]) };
    let postcode = f.get(20).copied().filter(|p| p.len() == 5 && p.bytes().all(|b| b.is_ascii_digit()));
    // The municipality's official key: state, administrative region, district, municipality. A city state is one
    // municipality (11000000, 02000000) – Berlin numbers its boroughs in the municipality field, OpenStreetMap does not.
    let area = if CITY_STATES.contains(&f[3]) { format!("{}000000", f[3]) } else { [f[3], f[5], f[7], f[9]].concat() };
    let area = if area.len() == 8 && area.bytes().all(|b| b.is_ascii_digit()) { area } else { String::new() };
    Some(Record {
        source: f[1][2..4].to_lowercase(),
        street: f[14].to_owned(),
        housenumber: format!("{}{}", f[15], f[16]),
        postcode: postcode.unwrap_or_default().to_owned(),
        place: place.to_owned(),
        // Hessen names the municipality again where it has no locality.
        district: match if f[12].is_empty() { f.get(23).copied().unwrap_or_default() } else { f[12] } {
            d if d == place => String::new(),
            d => d.to_owned(),
        },
        area,
        lon: (lon * 1e7).round() / 1e7,
        lat: (lat * 1e7).round() / 1e7,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_berlin_line() {
        // The layout of Berlin's delivery, with an invented address.
        let line = ";DEBE00YY0000TEST;A;11;Berlin;0;;00;;002;Friedrichshain-Kreuzberg;0201;Friedrichshain;10000;\
                    Musterstraße;6;a;33;392931.938;5820647.869;10249;;;;;2026-10-01";
        let mut records = Vec::new();
        let counts = read(&format!("{line}\r\nnot an address\r\n"), |r| records.push(r));
        assert_eq!(counts, Counts { read: 1, skipped: 1 });
        let r = &records[0];
        assert_eq!((r.source.as_str(), r.place.as_str(), r.district.as_str()), ("be", "Berlin", "Friedrichshain"));
        assert_eq!((r.street.as_str(), r.housenumber.as_str(), r.postcode.as_str()), ("Musterstraße", "6a", "10249"));
        assert!((r.lat - 52.5254014).abs() < 1e-6 && (r.lon - 13.4217961).abs() < 1e-6, "{r:?}");
        assert_eq!(r.area, "11000000", "the city state, not the borough");
    }

    #[test]
    fn a_brandenburg_line() {
        // The layout of the LGB's format description, with an invented address: the place is the municipality.
        let text = "nba;oid;qua;landschl;land;regbezschl;regbez;kreisschl;kreis;gmdschl;gmd;ottschl;ott;strschl;str;\
                    hnr;adz;zone;ostwert;nordwert;postplz;postonm;postonmzus;postott;poststr;aud\r\n\
                    N;DEBBAL0000000001;A;12;Brandenburg;0;;63;Havelland;080;Musterstadt;0002;Seefeld;01234;\
                    Seefelder Weg;11;;33;300000,000;5900000,000;14612;Musterstadt;;;Seefelder Weg;2026-09-30\r\n\
                    N;DEBBAL0000000002;A;12;Brandenburg;0;;63;Havelland;080;Musterstadt;0000;;01235;\
                    Lindenweg;1;;33;300000.000;5900000.000;14612;Musterstadt;;Altstadt;Lindenweg;2026-09-30";
        let mut records = Vec::new();
        assert_eq!(read(text, |r| records.push(r)), Counts { read: 2, skipped: 0 });
        let r = &records[0];
        assert_eq!((r.source.as_str(), r.place.as_str(), r.district.as_str()), ("bb", "Musterstadt", "Seefeld"));
        assert_eq!(records[1].district, "Altstadt", "the postal locality where the locality is empty");
        assert!((r.lat - 53.2116188).abs() < 1e-6 && (r.lon - 12.0047860).abs() < 1e-6, "{r:?}");
    }

    #[test]
    fn shorter_deliveries_and_municipality_names() {
        // Nordrhein-Westfalen: 21 fields, the date where the postcode would be; Rheinland-Pfalz: 20.
        let nw = "N;DENW00000000TEST;A;05;Nordrhein-Westfalen;9;Arnsberg;11;Bochum;000;Bochum;0000;;04086;\
                  Musterstr.;50;;32;370279.838;5705335.366;2026-10-01";
        let rp = "N;DERP00000000TEST;A;07;Rheinland-Pfalz;1;Koblenz;32;Altenkirchen (Ww);045;Musterdorf;0000;;\
                  00204;Hauptstraße;58;;32;418052.876;5635487.903";
        let st = ";DEST00000000TEST;A;15;Sachsen-Anhalt;0;;83;Börde;415;Oschersleben (Bode), Stadt;0000;;50072;\
                  Neue Straße;6;;32;649204.271;5768835.779;;;;;;2026-09-03";
        let sn = "N;DESN00000000TEST;A;14;Freistaat Sachsen;5;Chemnitz;11;Chemnitz;000;Stadt Chemnitz;0010;Zentrum;\
                  01570;Musterstraße;112;;33;354330.303;5634651.954;09111;Chemnitz;Sachs;Zentrum";
        let he = "N,DEHE00000000TEST,A,\"06\",Hessen,\"6\",Kassel,\"11\",Kreisfreie Stadt Kassel,\"000\",Kassel,\"1530\",\
                  Kassel,\"00022\",Akazienweg,\"3\",A,\"32\",\"534215.816\",\"5685098.32\"";
        let mut records = Vec::new();
        assert_eq!(read(&format!("nba,oid\n{he}"), |r| records.push(r)), Counts { read: 1, skipped: 0 });
        let r = &records[0];
        assert_eq!(
            (r.source.as_str(), r.place.as_str(), r.district.as_str(), r.housenumber.as_str(), r.area.as_str()),
            ("he", "Kassel", "", "3A", "06611000")
        );
        let mut records = Vec::new();
        let made_up = nw.replace(";50;", ";17656687;");
        let zero = rp.replace(";58;", ";0;");
        let counts = read(&[nw, rp, st, sn, &made_up, &zero].join("\n"), |r| records.push(r));
        assert_eq!(counts, Counts { read: 4, skipped: 2 });
        assert_eq!(records[2].area, "15083415");
        let got: Vec<_> = records.iter().map(|r| (r.source.as_str(), r.place.as_str(), r.postcode.as_str())).collect();
        assert_eq!(
            got,
            vec![
                ("nw", "Bochum", ""),
                ("rp", "Musterdorf", ""),
                ("st", "Oschersleben (Bode)", ""),
                ("sn", "Chemnitz", "09111")
            ]
        );
    }
}
