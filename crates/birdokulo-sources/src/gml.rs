// SPDX-License-Identifier: AGPL-3.0-or-later
//! Hamburg's *ALKIS Adressen* (2026-12-11): one GML file written by FME, one `fme:adressen` per address with
//! `strname`, `hausnr`, `zusatz`, `plz` and a point in EPSG:25832; no district. Read line by line, without an XML
//! library: each element stands on a line of its own.

use std::{
    fs::File,
    io::{BufRead, BufReader},
    path::Path,
};

use birdokulo_core::Record;

use crate::hk::{self, Counts};

/// The text of `<tag>…</tag>` on a line, or the empty text of `<tag/>`.
fn text<'a>(line: &'a str, tag: &str) -> Option<&'a str> {
    let line = line.trim();
    let rest = line.strip_prefix('<')?.strip_prefix(tag)?;
    if rest == "/>" {
        return Some("");
    }
    rest.strip_prefix('>')?.split_once("</").map(|(t, _)| t)
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

#[derive(Default)]
struct Address {
    id: String,
    street: String,
    number: String,
    addition: String,
    postcode: String,
    pos: String,
}

impl Address {
    fn record(&self) -> Option<Record> {
        let (east, north) = self.pos.split_once(' ')?;
        // A sub-number (`22-1`, `15a-1`) is written as everywhere else (`22/1`): as it stands, `22-1` is a block.
        let addition = self.addition.replace('-', "/");
        let oi = format!("DEHH{}", self.id);
        let mut f = [""; 26];
        (f[1], f[3], f[4], f[5], f[7], f[9]) = (&oi, "02", "Hamburg", "0", "00", "000");
        (f[14], f[15], f[16], f[17], f[18], f[19], f[20]) =
            (&self.street, &self.number, &addition, "32", east, north, &self.postcode);
        hk::from_fields(&f)
    }
}

/// Reads one file; `emit` gets each address.
pub fn read(path: &Path, mut emit: impl FnMut(Record)) -> std::io::Result<Counts> {
    let mut counts = Counts::default();
    let mut current: Option<Address> = None;
    for line in BufReader::new(File::open(path)?).lines() {
        let line = line?;
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("<fme:adressen ") {
            let id = rest.split_once("gml:id=\"").and_then(|(_, r)| r.split_once('"')).map(|(id, _)| id);
            current = Some(Address { id: id.unwrap_or_default().to_owned(), ..Address::default() });
        } else if trimmed == "</fme:adressen>" {
            match current.take().and_then(|a| a.record()) {
                Some(record) => {
                    counts.read += 1;
                    emit(record);
                }
                None => counts.skipped += 1,
            }
        } else if let Some(a) = current.as_mut() {
            let set = |field: &mut String, tag: &str| {
                if let Some(t) = text(trimmed, tag) {
                    *field = unescape(t).trim().to_owned();
                }
            };
            set(&mut a.street, "fme:strname");
            set(&mut a.number, "fme:hausnr");
            set(&mut a.addition, "fme:zusatz");
            set(&mut a.postcode, "fme:plz");
            if let Some(pos) = trimmed.strip_prefix("<gml:pos>").and_then(|r| r.strip_suffix("</gml:pos>")) {
                a.pos = pos.trim().to_owned();
            }
        }
    }
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hamburg_address() {
        let dir = std::env::temp_dir().join(format!("birdokulo-gml-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Adressen.gml");
        std::fs::write(
            &path,
            "<fme:featureMember>\n<fme:adressen gml:id=\"id5d0e\">\n<fme:strasse>H0220</fme:strasse>\n\
             <fme:strname>1. Hafenstraße</fme:strname>\n<fme:hausnr>1</fme:hausnr>\n<fme:zusatz/>\n\
             <fme:plz>21079</fme:plz>\n<fme:portsname>Hamburg</fme:portsname>\n<gml:pointProperty>\n\
             <gml:Point srsName=\"EPSG:25832\" srsDimension=\"2\">\n\
             <gml:pos>564482.4610000001 5925077.720000001</gml:pos>\n</gml:Point>\n</gml:pointProperty>\n\
             </fme:adressen>\n</fme:featureMember>\n\
             <fme:adressen gml:id=\"id5d0f\">\n<fme:strname>Bartelsstraße</fme:strname>\n<fme:hausnr>22</fme:hausnr>\n\
             <fme:zusatz>-1</fme:zusatz>\n<gml:pos>565000 5935000</gml:pos>\n</fme:adressen>\n",
        )
        .unwrap();
        let mut got = Vec::new();
        let counts = read(&path, |r| got.push(r)).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(counts, Counts { read: 2, skipped: 0 });
        assert_eq!(got[1].housenumber, "22/1", "a sub-number, not the block 22-1");
        let r = &got[0];
        assert_eq!(
            (r.source.as_str(), r.street.as_str(), r.housenumber.as_str(), r.postcode.as_str(), r.place.as_str()),
            ("hh", "1. Hafenstraße", "1", "21079", "Hamburg")
        );
        assert_eq!(r.area, "02000000");
        assert!((r.lat - 53.47).abs() < 0.02 && (r.lon - 9.96).abs() < 0.02, "{} {}", r.lat, r.lon);
    }
}
