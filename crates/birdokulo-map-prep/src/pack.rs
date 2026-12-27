// SPDX-License-Identifier: AGPL-3.0-or-later
//! Packs a tile directory (`meta.json`, `z/x/y.bmt`) into one archive file (`birdokulo_map_format::archive`).

use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::Instant;

use birdokulo_map_format::TileId;
use birdokulo_map_format::archive::layout;
use kernoid_runtime::bail;
use kernoid_runtime::error::{Context, Result};
use rayon::prelude::*;

/// Two SipHash values with different prefixes: 128 bits, so equal hashes mean equal tiles in practice.
fn hash(bytes: &[u8]) -> u128 {
    let one = |seed: u8| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        seed.hash(&mut h);
        bytes.hash(&mut h);
        h.finish() as u128
    };
    one(0) << 64 | one(1)
}

/// The tiles under `dir`: `z/x/y.bmt` with numeric names only.
fn tiles(dir: &Path) -> Result<Vec<TileId>> {
    let mut ids = Vec::new();
    let number =
        |p: &Path| p.file_name()?.to_str()?.strip_suffix(".bmt").unwrap_or(p.file_name()?.to_str()?).parse().ok();
    for z in fs::read_dir(dir)? {
        let z = z?.path();
        let Some(zoom) = number(&z).filter(|z: &u32| *z <= 24) else { continue };
        if !z.is_dir() {
            continue;
        }
        for x in fs::read_dir(&z)? {
            let x = x?.path();
            let Some(xn) = number(&x) else { continue };
            for y in fs::read_dir(&x)? {
                let y = y?.path();
                if y.extension().is_some_and(|e| e == "bmt")
                    && let Some(yn) = number(&y)
                {
                    ids.push(TileId::new(zoom as u8, xn, yn));
                }
            }
        }
    }
    Ok(ids)
}

pub fn run(dir: &Path, out: &Path) -> Result<()> {
    let t = Instant::now();
    let meta = fs::read(dir.join("meta.json")).with_context(|| format!("{}/meta.json", dir.display()))?;
    let version = serde_version(&meta)?;
    let ids = tiles(dir)?;
    let listed: Vec<(TileId, u32, u128)> = ids
        .par_iter()
        .map(|id| {
            let bytes = fs::read(dir.join(id.path()))?;
            Ok((*id, u32::try_from(bytes.len())?, hash(&bytes)))
        })
        .collect::<Result<_>>()?;
    let l = layout(&listed, &meta, version);
    let mut w = BufWriter::with_capacity(1 << 20, fs::File::create(out).with_context(|| out.display().to_string())?);
    w.write_all(&l.head)?;
    let mut total = l.head.len() as u64;
    for chunk in l.order.chunks(256) {
        let data: Vec<Vec<u8>> =
            chunk.par_iter().map(|i| fs::read(dir.join(listed[*i].0.path()))).collect::<Result<_, _>>()?;
        for (i, bytes) in chunk.iter().zip(data) {
            if hash(&bytes) != listed[*i].2 {
                bail!("{} changed while packing", listed[*i].0.path());
            }
            total += bytes.len() as u64;
            w.write_all(&bytes)?;
        }
    }
    w.flush()?;
    eprintln!(
        "packed {} tiles ({} distinct) into {} ({:.1} MB, directories {:.1} MB) in {:.1?}",
        listed.len(),
        l.order.len(),
        out.display(),
        total as f64 / 1e6,
        (l.head.len() - meta.len()) as f64 / 1e6,
        t.elapsed()
    );
    Ok(())
}

/// The tile format version from `meta.json` (`"version": N`), without a JSON parser.
fn serde_version(meta: &[u8]) -> Result<u16> {
    let text = std::str::from_utf8(meta)?;
    let at = text.find("\"version\"").context("meta.json has no version")?;
    let rest = text[at + 9..].trim_start().trim_start_matches(':').trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    Ok(digits.parse()?)
}
