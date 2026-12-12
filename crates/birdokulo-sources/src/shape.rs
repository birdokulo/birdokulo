// SPDX-License-Identifier: AGPL-3.0-or-later
//! Official house coordinates as a Shapefile with the fields of HK-DE as attributes – Bremen's
//! `AX_GeoreferenzierteGebaeudeadresse` (2026-12-11): points in a `.shp`, one row per point in the `.dbf` (UTF-8,
//! fields named `uuid`, `qua`, `lan`, `rbz`, `krs`, `gmd`, `ott`, `sss`, `stn`, `hnr`, `adz`, `plz`, `onm`, `pot`),
//! UTM 32. Read record by record; the `.dbf` is about 1 GB for 176,000 addresses.

use std::{
    fs::File,
    io::{BufReader, Read},
    path::{Path, PathBuf},
};

use birdokulo_core::Record;

use crate::hk::{self, Counts};

/// Why a Shapefile could not be read.
#[derive(Debug, thiserror::Error)]
pub enum ShapeError {
    /// Reading a file.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// Not the Shapefile birdokulo knows.
    #[error("{0}")]
    Format(String),
}

/// The `.shp` and `.dbf` that belong together, whichever of them (or the `.shx`) is named.
fn pair(path: &Path) -> (PathBuf, PathBuf) {
    (path.with_extension("shp"), path.with_extension("dbf"))
}

/// Reads one Shapefile; `emit` gets each address.
pub fn read(path: &Path, mut emit: impl FnMut(Record)) -> Result<Counts, ShapeError> {
    let (shp, dbf) = pair(path);
    let mut shp = BufReader::new(File::open(shp)?);
    let mut dbf = BufReader::new(File::open(dbf)?);
    let format = |what: &str| ShapeError::Format(what.to_owned());

    let mut header = [0u8; 32];
    dbf.read_exact(&mut header)?;
    let rows = u32::from_le_bytes(header[4..8].try_into().expect("4 bytes"));
    let header_len = usize::from(u16::from_le_bytes([header[8], header[9]]));
    let row_len = usize::from(u16::from_le_bytes([header[10], header[11]]));
    let mut descriptors = vec![0u8; header_len - 32];
    dbf.read_exact(&mut descriptors)?;
    let mut columns = Vec::new();
    let mut offset = 1; // the deletion flag
    for d in descriptors.as_chunks::<32>().0 {
        let name = String::from_utf8_lossy(d[..11].split(|&b| b == 0).next().unwrap_or_default()).into_owned();
        let len = usize::from(d[16]);
        columns.push((name, offset, len));
        offset += len;
    }
    if offset != row_len {
        return Err(format("the .dbf's fields do not add up to its row length"));
    }
    let column = |name: &str| columns.iter().find(|c| c.0 == name).map(|c| (c.1, c.2));
    let wanted = ["uuid", "qua", "lan", "rbz", "krs", "gmd", "ott", "sss", "stn", "hnr", "adz", "plz", "onm", "pot"];
    let at: Vec<(usize, usize)> = wanted
        .iter()
        .map(|w| column(w).ok_or_else(|| format(&format!("the .dbf has no field {w}"))))
        .collect::<Result<_, _>>()?;

    let mut skip = [0u8; 100];
    shp.read_exact(&mut skip)?;
    let mut counts = Counts::default();
    let mut row = vec![0u8; row_len];
    for _ in 0..rows {
        dbf.read_exact(&mut row)?;
        let mut head = [0u8; 8];
        shp.read_exact(&mut head)?;
        let words = u32::from_be_bytes(head[4..8].try_into().expect("4 bytes")) as usize;
        let mut content = vec![0u8; words * 2];
        shp.read_exact(&mut content)?;
        // Shape type 1 is a point: x and y follow.
        let point = (content.len() >= 20 && content[0] == 1).then(|| {
            let x = f64::from_le_bytes(content[4..12].try_into().expect("8 bytes"));
            let y = f64::from_le_bytes(content[12..20].try_into().expect("8 bytes"));
            (x, y)
        });
        let values: Vec<String> =
            at.iter().map(|&(o, l)| String::from_utf8_lossy(&row[o..o + l]).trim().to_owned()).collect();
        let v = |i: usize| values[i].as_str();
        let record = point.filter(|_| row[0] != b'*').and_then(|(x, y)| {
            let (east, north) = (format!("{x:.3}"), format!("{y:.3}"));
            let mut f = [""; 26];
            f[1] = v(0);
            f[2] = v(1);
            (f[3], f[5], f[7], f[9], f[11], f[13]) = (v(2), v(3), v(4), v(5), v(6), v(7));
            (f[10], f[14], f[15], f[16]) = (v(12), v(8), v(9), v(10));
            (f[17], f[18], f[19], f[20], f[23]) = ("32", &east, &north, v(11), v(13));
            hk::from_fields(&f)
        });
        match record {
            Some(record) => {
                counts.read += 1;
                emit(record);
            }
            None => counts.skipped += 1,
        }
    }
    Ok(counts)
}
