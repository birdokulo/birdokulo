// SPDX-License-Identifier: AGPL-3.0-or-later
//! An index file read on demand answers exactly as one read whole – checked on real data, outside the repository:
//!
//! ```sh
//! BIRDOKULO_INDEX=de.birdokulo BIRDOKULO_SAMPLE=measure-sample.json \
//!   cargo test --release -p birdokulo-store --test real_data -- --ignored --nocapture
//! ```
//!
//! The sample is what `scripts/measure.py sample` writes. Each query runs on both, one right after the other, and the
//! answer times of each are printed: in the process, without HTTP (docs/spec.md § 9).

use std::time::{Duration, Instant};

use birdokulo_core::{Hit, Options, Query, Reverse, Structured};
use birdokulo_store::{Data, Memory, load_with};

fn open(path: &str, memory: Memory) -> Data {
    let started = Instant::now();
    let (data, _) = load_with(&[path], memory).unwrap();
    eprintln!("{memory:?}: opened in {:.2?}", started.elapsed());
    data
}

/// Median, 95 % and the slowest, in milliseconds.
fn times(mut t: Vec<Duration>) -> String {
    t.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let (median, p95, slowest) = (t[t.len() / 2], t[t.len() * 95 / 100], t[t.len() - 1]);
    format!("median {:.2} ms, 95 % {:.2} ms, slowest {:.1} ms", ms(median), ms(p95), ms(slowest))
}

/// Answer times on disk and in memory, per kind of query.
type Times = std::collections::BTreeMap<&'static str, (Vec<Duration>, Vec<Duration>)>;

#[test]
#[ignore = "needs an index file and a sample outside the repository"]
fn on_disk_answers_as_in_memory_on_real_data() {
    let (Ok(index), Ok(sample)) = (std::env::var("BIRDOKULO_INDEX"), std::env::var("BIRDOKULO_SAMPLE")) else {
        panic!("set BIRDOKULO_INDEX and BIRDOKULO_SAMPLE");
    };
    let sample: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(sample).unwrap()).unwrap();
    let disk = open(&index, Memory::Disk);
    let full = open(&index, Memory::Full);
    let field = |a: &serde_json::Value, k: &str| a[k].as_str().unwrap_or_default().to_owned();
    let mut seed = 20261213u64;
    let mut jitter = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((seed >> 33) as f64 / (1u64 << 31) as f64 - 0.5) * 0.004
    };
    let (mut kinds, mut queries) = (Times::new(), 0);
    // One after the other, in turns which first: the first builds the typing-error automata, the second finds them.
    let mut run = |kind: &'static str, ask: &dyn Fn(&Data) -> Vec<Hit>| {
        let timed = |data: &Data| {
            let started = Instant::now();
            (ask(data), started.elapsed())
        };
        let ((a, on_disk), (b, in_memory)) = match queries % 2 {
            0 => (timed(&disk), timed(&full)),
            _ => {
                let b = timed(&full);
                (timed(&disk), b)
            }
        };
        let (disk_times, memory_times) = kinds.entry(kind).or_default();
        disk_times.push(on_disk);
        memory_times.push(in_memory);
        assert_eq!(a, b, "{kind}");
        queries += 1;
    };
    for (i, a) in sample["addresses"].as_array().unwrap().iter().enumerate() {
        let (street, number, place) = (field(a, "street"), field(a, "housenumber"), field(a, "place"));
        let text = format!("{street} {number}, {place}");
        run("search", &|d: &Data| d.search(&text, 5));
        let fields = Structured { street, housenumber: number, postcode: field(a, "postcode"), place };
        run("structured", &|d: &Data| d.find(&Query::Structured(&fields), &Options::limit(5)));
        let lat = field(a, "lat").parse::<f64>().unwrap() + jitter();
        let lon = field(a, "lon").parse::<f64>().unwrap() + jitter();
        run("reverse", &|d: &Data| d.reverse(lat, lon, &Reverse { limit: 5, radius: 1000.0 }));
        if i < 100 {
            for end in text.char_indices().map(|(at, _)| at).skip(3).chain([text.len()]) {
                let typed = &text[..end];
                let options = Options { complete: true, ..Options::limit(5) };
                run("as you type", &|d: &Data| d.find(&Query::Text(typed), &options));
            }
        }
    }
    for p in sample["places"].as_array().unwrap() {
        let place = field(p, "place");
        run("place", &|d: &Data| d.search(&place, 5));
    }
    for (kind, (on_disk, in_memory)) in kinds {
        eprintln!("{kind} ({}): on disk {}; in memory {}", on_disk.len(), times(on_disk), times(in_memory));
    }
    eprintln!("{queries} queries, the same answers");
}

/// What the named places cost search as you type (docs/spec.md § 9): every start from three characters of 100 random
/// addresses, asked of an index file with named places and of one with the same addresses alone, in turns which first,
/// three times – the first round only warms the page cache. In one process, without HTTP: the difference per query
/// does not depend on how busy the machine is as much as two servers measured one after the other do.
///
/// ```sh
/// BIRDOKULO_INDEX=de.birdokulo BIRDOKULO_ADDRESSES=de-addresses.birdokulo BIRDOKULO_SAMPLE=measure-sample.json \
///   cargo test --release -p birdokulo-store --test real_data named_places_cost -- --ignored --nocapture
/// ```
#[test]
#[ignore = "needs two index files and a sample outside the repository"]
fn named_places_cost_as_you_type() {
    let vars = ["BIRDOKULO_INDEX", "BIRDOKULO_ADDRESSES", "BIRDOKULO_SAMPLE"].map(std::env::var);
    let [Ok(names), Ok(addresses), Ok(sample)] = vars else {
        panic!("set BIRDOKULO_INDEX, BIRDOKULO_ADDRESSES and BIRDOKULO_SAMPLE");
    };
    let sample: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(sample).unwrap()).unwrap();
    let (with, without) = (open(&names, Memory::Disk), open(&addresses, Memory::Disk));
    let field = |a: &serde_json::Value, k: &str| a[k].as_str().unwrap_or_default().to_owned();
    let mut typed = Vec::new();
    for a in sample["addresses"].as_array().unwrap().iter().take(100) {
        let text = format!("{} {}, {}", field(a, "street"), field(a, "housenumber"), field(a, "place"));
        typed.extend(
            text.char_indices().map(|(at, _)| at).skip(3).chain([text.len()]).map(|end| text[..end].to_owned()),
        );
    }
    let options = Options { complete: true, ..Options::limit(5) };
    let timed = |data: &Data, q: &str| {
        let started = Instant::now();
        let hits = data.find(&Query::Text(q), &options);
        (started.elapsed(), hits.len())
    };
    for round in 0..3 {
        let (mut a, mut b, mut more) = (Vec::new(), Vec::new(), Vec::new());
        for (i, q) in typed.iter().enumerate() {
            let ((x, _), (y, _)) = if i % 2 == 0 {
                (timed(&with, q), timed(&without, q))
            } else {
                let y = timed(&without, q);
                (timed(&with, q), y)
            };
            more.push((x.as_secs_f64() * 1000.0 - y.as_secs_f64() * 1000.0, q.as_str()));
            a.push(x);
            b.push(y);
        }
        more.sort_by(|a, b| a.0.total_cmp(&b.0));
        if round > 0 {
            eprintln!(
                "round {round}, {} starts: with named places {}; addresses alone {}; the difference per query: 5 % \
                 {:.2} ms, median {:.2} ms, 95 % {:.2} ms",
                typed.len(),
                times(a),
                times(b),
                more[more.len() * 5 / 100].0,
                more[more.len() / 2].0,
                more[more.len() * 95 / 100].0
            );
            let most: Vec<String> = more.iter().rev().take(10).map(|(ms, q)| format!("{q:?} {ms:.1} ms")).collect();
            eprintln!("  costing most: {}", most.join(", "));
        }
    }
}
