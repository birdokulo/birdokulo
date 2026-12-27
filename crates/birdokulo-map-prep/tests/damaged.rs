// SPDX-License-Identifier: AGPL-3.0-or-later
//! `birdokulo-map-prep build` stops at an extract it cannot read whole: tiles from the rest would have holes.

use std::{fs, path::Path, process::Command};

/// A field of Protocol Buffers with bytes in it, fewer than 128.
fn field(number: u8, bytes: &[u8]) -> Vec<u8> {
    [&[number << 3 | 2, u8::try_from(bytes.len()).unwrap()], bytes].concat()
}

/// A blob of an `.osm.pbf` file, not compressed.
fn blob(kind: &str, content: &[u8]) -> Vec<u8> {
    let blob = field(1, content);
    let header = [field(1, kind.as_bytes()), vec![3 << 3, blob.len() as u8]].concat();
    [&(header.len() as u32).to_be_bytes(), &header[..], &blob].concat()
}

/// A block with a road between two nodes, or with only the nodes.
fn data(first: u8, road: bool) -> Vec<u8> {
    let strings: Vec<u8> = ["", "highway", "primary"].iter().flat_map(|s| field(1, s.as_bytes())).collect();
    // Around 52.1° N, 13.1° E: zigzag varints of the units of 1e-7 degrees, then the difference to the first node.
    let nodes = [
        field(1, &[first * 2, 2]),
        field(8, &[0x80, 0xd1, 0xee, 0xf0, 0x03, 0x90, 0x4e]),
        field(9, &[0x80, 0x9b, 0xf7, 0x7c, 0x90, 0x4e]),
    ]
    .concat();
    let way = [vec![1 << 3, first], field(2, &[1]), field(3, &[2]), field(8, &[first * 2, 2])].concat();
    let ways = if road { field(2, &field(3, &way)) } else { Vec::new() };
    [field(1, &strings), field(2, &field(2, &nodes)), ways].concat()
}

/// The exit code and what went to standard error.
fn build(dir: &Path, name: &str, extract: &[u8], buildings: bool) -> (i32, String) {
    let input = dir.join(format!("{name}.osm.pbf"));
    fs::write(&input, extract).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_birdokulo-map-prep"));
    command.arg("build").arg("--input").arg(&input).arg("--out").arg(dir.join(name)).args(["--max-zoom", "10"]);
    if buildings {
        command.arg("--buildings");
    }
    let output = command.output().unwrap();
    (output.status.code().unwrap(), String::from_utf8(output.stderr).unwrap())
}

#[test]
fn a_damaged_extract_is_an_error() {
    let dir = std::env::temp_dir().join(format!("birdokulo-damaged-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let first = [blob("OSMHeader", &[]), blob("OSMData", &data(1, true))].concat();
    let whole = [&first[..], &blob("OSMData", &data(3, false))].concat();
    for buildings in [false, true] {
        let (code, text) = build(&dir, "whole", &whole, buildings);
        assert_eq!(code, 0, "{text}");
        assert!(dir.join("whole/meta.json").exists());

        for (name, cut) in [("length", first.len() + 2), ("header", first.len() + 9), ("blob", whole.len() - 5)] {
            let (code, text) = build(&dir, name, &whole[..cut], buildings);
            assert_eq!(code, 1, "{name}: {text}");
            assert!(text.contains("reading ") && text.contains(&format!("{name}.osm.pbf")), "{text}");
            assert!(text.contains("it ends in the middle of a blob"), "{text}");
            assert!(!dir.join(name).join("meta.json").exists(), "{name}");
        }

        // A block of the right length with something else in it, then one that is whole.
        let block = blob("OSMData", &[0xff; 20]);
        let (code, text) = build(&dir, "block", &[&first[..], &block, &whole[first.len()..]].concat(), buildings);
        assert_eq!(code, 1, "{text}");
        assert!(text.contains("not an .osm.pbf file, or a damaged one"), "{text}");
    }
    fs::remove_dir_all(&dir).unwrap();
}
