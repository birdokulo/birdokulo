// SPDX-License-Identifier: AGPL-3.0-or-later
//! The intermediate format (spec § 7.2): UTF-8 CSV, header
//! `source,street,housenumber,postcode,place,district,area,lon,lat,name,category,importance`, one address or named
//! place per line, fields in double quotes where they hold a comma or a quote. The formats of 0.2.0, without `name`
//! and `category`, and of 0.2.1, without `importance`, are still read: their lines are addresses, and named places
//! of importance 0.

use crate::index::Record;

/// The header every file starts with.
pub const HEADER: &str = "source,street,housenumber,postcode,place,district,area,lon,lat,name,category,importance";
/// The header of 0.2.1: without the importance of named places.
pub const HEADER_0_2_1: &str = "source,street,housenumber,postcode,place,district,area,lon,lat,name,category";
/// The header of 0.2.0: addresses only.
pub const HEADER_0_2_0: &str = "source,street,housenumber,postcode,place,district,area,lon,lat";

/// Why a file could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FormatError {
    /// The first line is not [`HEADER`].
    #[error("the first line is not the header `{HEADER}`")]
    Header,
    /// A line that cannot be read.
    #[error("line {0}: {1}")]
    Line(usize, String),
}

/// The fields of one line.
fn fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            ('"', _) => quoted = !quoted,
            (',', false) => out.push(std::mem::take(&mut field)),
            (c, _) => field.push(c),
        }
    }
    out.push(field);
    out
}

/// A field as written: runs of white space – line breaks included, which some sources have in names – become one
/// space, and none at either end; one address stays one line.
fn field(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.contains([',', '"']) { format!("\"{}\"", text.replace('"', "\"\"")) } else { text.to_owned() }
}

/// One address as a line of the format, without the line break.
pub fn line(r: &Record) -> String {
    [&r.source, &r.street, &r.housenumber, &r.postcode, &r.place, &r.district, &r.area].map(|f| field(f)).join(",")
        + &format!(",{},{},{},{},", r.lon, r.lat, field(&r.name), field(&r.category))
        + &if r.importance > 0 { r.importance.to_string() } else { String::new() }
}

/// Every address of a file; empty lines are skipped.
pub fn parse(text: &str) -> Result<Vec<Record>, FormatError> {
    let mut lines = text.lines().enumerate();
    header(lines.next().map_or("", |(_, l)| l))?;
    let mut out = Vec::new();
    for (at, line) in lines {
        out.extend(record(at + 1, line)?);
    }
    Ok(out)
}

/// Checks the first line, so that a reader can go line by line without holding a whole file.
pub fn header(line: &str) -> Result<(), FormatError> {
    let line = line.trim_start_matches('\u{feff}').trim();
    if [HEADER, HEADER_0_2_1, HEADER_0_2_0].contains(&line) { Ok(()) } else { Err(FormatError::Header) }
}

/// One line after the header; `number` counts from 1 and names the line in an error. An empty line is none.
pub fn record(number: usize, line: &str) -> Result<Option<Record>, FormatError> {
    if line.trim().is_empty() {
        return Ok(None);
    }
    let f = fields(line);
    let wrong = |what: &str| FormatError::Line(number, what.to_owned());
    let mut f = f;
    if f.len() == 9 {
        f.extend([String::new(), String::new()]);
    }
    if f.len() == 11 {
        f.push(String::new());
    }
    let [source, street, housenumber, postcode, place, district, area, lon, lat, name, category, importance] =
        <[String; 12]>::try_from(f).map_err(|f| wrong(&format!("{} fields instead of 12", f.len())))?;
    let lon: f64 = lon.trim().parse().map_err(|_| wrong("lon is not a number"))?;
    let lat: f64 = lat.trim().parse().map_err(|_| wrong("lat is not a number"))?;
    if !(-180.0..=180.0).contains(&lon) || !(-90.0..=90.0).contains(&lat) {
        return Err(wrong("coordinate out of range"));
    }
    let importance = match importance.trim() {
        "" => 0,
        text => text.parse::<u8>().ok().filter(|i| *i <= 100).ok_or_else(|| wrong("importance is not 0 to 100"))?,
    };
    Ok(Some(Record {
        source,
        street,
        housenumber,
        postcode,
        place,
        district,
        area,
        lon,
        lat,
        name,
        category,
        importance,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_and_quotes() {
        let text = format!(
            "{HEADER_0_2_0}\nbe,\"Weg, Alter\",1,12345,Ort,,,13.1,52.1\n\nosm,\"Der \"\"Weg\"\"\",2a,,Ort,Teil,,13,52\n"
        );
        let records = parse(&text).unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].street, "Weg, Alter");
        assert_eq!(records[1].street, "Der \"Weg\"");
        assert_eq!(parse("a,b\n"), Err(FormatError::Header));
        let first = "source,street,housenumber,postcode,place,district,lon,lat";
        assert_eq!(parse(&format!("{first}\n")), Err(FormatError::Header), "the first version, without area");
        assert!(matches!(parse(&format!("{HEADER}\nbe,x,1,,o,,,abc,52\n")), Err(FormatError::Line(2, _))));
        let mut records = records;
        records[1].area = "12063080".into();
        let written: String = records.iter().map(|r| line(r) + "\n").collect();
        let mut broken = records[0].clone();
        broken.street = "Carl-von-Ossietzky-Straße \r\n\r\n".into();
        assert!(!line(&broken).contains(['\r', '\n']));
        assert!(line(&broken).contains(",Carl-von-Ossietzky-Straße,"));
        assert_eq!(parse(&format!("{HEADER}\n{written}")).unwrap(), records);
        // A named place: name and category, with or without an address.
        let mut named = records[0].clone();
        (named.name, named.category) = ("Café \"Zum Weg\", am Markt".into(), "amenity=cafe".into());
        named.housenumber.clear();
        let written = line(&named);
        assert!(written.ends_with(",\"Café \"\"Zum Weg\"\", am Markt\",amenity=cafe,"), "{written}");
        assert_eq!(parse(&format!("{HEADER}\n{written}\n")).unwrap(), [named.clone()]);
        assert_eq!(parse(&format!("{HEADER_0_2_1}\n{}\n", written.trim_end_matches(','))).unwrap(), [named.clone()]);
        named.importance = 60;
        let written = line(&named);
        assert!(written.ends_with(",amenity=cafe,60"), "{written}");
        assert_eq!(parse(&format!("{HEADER}\n{written}\n")).unwrap(), [named]);
        assert!(matches!(parse(&format!("{HEADER}\nbe,x,1,,o,,,13,52,n,c,101\n")), Err(FormatError::Line(2, _))));
        assert!(matches!(parse(&format!("{HEADER}\nbe,x,1,,o,,,13,52,n\n")), Err(FormatError::Line(2, _))));
    }
}
