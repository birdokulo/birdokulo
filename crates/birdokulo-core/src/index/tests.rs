// SPDX-License-Identifier: AGPL-3.0-or-later
use super::*;

/// The synthetic test data (`tests/fixtures/README.md`).
fn index() -> Index {
    let text = include_str!("../../../../tests/fixtures/musterstadt.csv");
    let mut index = Index::new();
    for record in crate::intermediate::parse(text).unwrap() {
        assert!(index.add(&record), "{record:?}");
    }
    index
}

fn first(index: &Index, query: &str) -> Hit {
    index.search(query, 5).into_iter().next().unwrap_or_else(|| panic!("nothing for {query}"))
}

#[test]
fn the_order_of_number_and_street_does_not_matter() {
    let index = index();
    for query in [
        "Bismarckstraße 27 Musterstadt",
        "27 Bismarckstraße Musterstadt",
        "Musterstadt, Bismarckstraße 27",
        "Bismarckstr. 27, 12345 Musterstadt",
        "bismarck str 27 musterstadt",
    ] {
        let hit = first(&index, query);
        assert_eq!((hit.street.as_str(), hit.place.as_str()), ("Bismarckstraße", "Musterstadt"), "{query}");
        assert_eq!((hit.quality, hit.housenumbers.clone()), (Quality::Exact, vec!["27".to_owned()]), "{query}");
    }
}

#[test]
fn official_and_osm_are_kept_apart_and_linked() {
    let index = index();
    let one = first(&index, "Bismarckstraße 1 Musterstadt");
    assert_eq!(one.sources, vec!["be", "osm"]);
    let only_osm = first(&index, "Bismarckstraße 27 Musterstadt");
    assert_eq!(only_osm.sources, vec!["osm"]);
}

#[test]
fn without_a_place_every_place_answers() {
    let index = index();
    let hits = index.search("Bismarckstraße 27", 5);
    let places: Vec<&str> = hits.iter().filter(|h| h.quality == Quality::Exact).map(|h| h.place.as_str()).collect();
    assert_eq!(places.len(), 2, "{hits:?}");
    assert_eq!(first(&index, "Bismarckstraße 27 54321").place, "Beispielstadt");
}

#[test]
fn blocks_and_lists() {
    let index = index();
    let block = first(&index, "Musterstraße 7-9 Musterstadt");
    assert_eq!(block.quality, Quality::Block);
    assert_eq!(block.housenumbers, vec!["7", "8", "9"]);
    assert_eq!(block.label, "Musterstraße 7–9, 12346 Musterstadt");
    let list = first(&index, "Musterallee 72 & 74");
    assert_eq!((list.quality, list.missing.clone()), (Quality::PartialBlock, vec!["74".to_owned()]));
    let letters = first(&index, "Karl-Marx-Allee 12a-c");
    assert_eq!((letters.quality, letters.housenumbers.len()), (Quality::Block, 3));
}

#[test]
fn honest_answers_for_what_is_not_there() {
    let index = index();
    let between = first(&index, "Bismarckstraße 8 Musterstadt");
    assert_eq!(between.quality, Quality::Interpolated);
    let street = first(&index, "Bismarckstraße 99 Musterstadt");
    assert_eq!((street.quality, street.missing.clone()), (Quality::Street, vec!["99".to_owned()]));
    assert!(index.search("Bismarckstraße 1 Nirgendwo", 5).is_empty());
    assert!(index.search("Gibtsnichtweg 1", 5).is_empty());
}

#[test]
fn spellings_typing_errors_and_districts() {
    let index = index();
    assert_eq!(first(&index, "Strasse des 17. Juni 3").quality, Quality::Exact);
    assert_eq!(first(&index, "Karl Marx Allee 14").quality, Quality::Exact);
    let typo = first(&index, "Bismarkstrasse 1 Musterstadt");
    assert_eq!(typo.street, "Bismarckstraße");
    assert!(typo.score < 1.0);
    assert_eq!(first(&index, "Seegefelder Weg 11 Seefeld").place, "Beispielstadt");
    assert_eq!(first(&index, "Musterstrasse Musterstadt").quality, Quality::Street);
}

#[test]
fn osm_without_district_joins_the_official_street() {
    let mut index = index();
    let osm = Record {
        source: "osm".into(),
        street: "Musterstraße".into(),
        housenumber: "3".into(),
        postcode: String::new(),
        place: "Musterstadt".into(),
        district: String::new(),
        area: String::new(),
        lon: 0.0,
        lat: 0.0,
    };
    let before = index.size();
    assert!(index.add(&osm));
    assert_eq!(index.size(), before, "no new street, no new house");
    let hit = first(&index, "Musterstraße 3 Musterstadt");
    assert_eq!(hit.sources, vec!["be", "osm"]);
    assert!(hit.lat > 52.0, "the official coordinate wins");
}

#[test]
fn a_source_number_with_several_houses_adds_each() {
    let mut index = index();
    let record = Record {
        source: "osm".into(),
        street: "Neuer Weg".into(),
        housenumber: "79/81".into(),
        postcode: "12345".into(),
        place: "Musterstadt".into(),
        district: String::new(),
        area: String::new(),
        lon: 13.0,
        lat: 52.0,
    };
    assert!(index.add(&record));
    let hit = first(&index, "Neuer Weg 79-81 Musterstadt");
    assert_eq!((hit.quality, hit.housenumbers.clone()), (Quality::Block, vec!["79".to_owned(), "81".to_owned()]));
}

#[test]
fn a_place_with_an_addition_is_found_by_its_first_part() {
    let mut index = Index::new();
    for place in ["Lübben (Spreewald)", "Lübbenau/Spreewald"] {
        let record = Record {
            source: "osm".into(),
            street: "Lindenstraße".into(),
            housenumber: "6".into(),
            postcode: String::new(),
            place: place.into(),
            district: String::new(),
            area: String::new(),
            lon: 13.9,
            lat: 51.9,
        };
        assert!(index.add(&record));
    }
    assert_eq!(first(&index, "Lindenstraße 6 Lübben").place, "Lübben (Spreewald)");
    assert_eq!(first(&index, "Lindenstraße 6 Lübbenau").place, "Lübbenau/Spreewald");
    assert_eq!(first(&index, "Lindenstraße 6 Lübben (Spreewald)").place, "Lübben (Spreewald)");
}

fn record(street: &str, housenumber: &str, place: &str, district: &str) -> Record {
    Record {
        source: "osm".into(),
        street: street.into(),
        housenumber: housenumber.into(),
        postcode: String::new(),
        place: place.into(),
        district: district.into(),
        area: String::new(),
        lon: 13.0,
        lat: 52.0,
    }
}

#[test]
fn a_part_of_the_name_is_found_in_its_place() {
    let mut index = Index::new();
    for r in
        [record("Walther-Rathenau-Straße", "1", "Beispielstadt", ""), record("Alte Straße", "1", "Beispielstadt", "")]
    {
        assert!(index.add(&r));
    }
    let hit = first(&index, "Rathenaustraße 1 Beispielstadt");
    assert_eq!((hit.street.as_str(), hit.quality), ("Walther-Rathenau-Straße", Quality::Exact));
    assert!(hit.score < 1.0, "a part counts as an error");
    assert!(index.search("Straße 1 Beispielstadt", 5).iter().all(|h| h.street != "Walther-Rathenau-Straße"));
    assert!(index.search("Rathenaustraße 1", 5).is_empty(), "only within a place");
}

#[test]
fn the_bigger_place_comes_first() {
    let mut index = Index::new();
    index.add(&record("Bismarckstraße", "27", "Dorf", ""));
    for n in 1..=40 {
        index.add(&record("Ringstraße", &n.to_string(), "Großstadt", "Nord"));
    }
    index.add(&record("Bismarckstraße", "27", "Großstadt", "Süd"));
    let hits = index.search("Bismarckstraße 27", 5);
    assert_eq!(hits.iter().map(|h| h.place.as_str()).collect::<Vec<_>>(), vec!["Großstadt", "Dorf"]);
}

#[test]
fn short_place_names() {
    for (place, short) in [
        ("Lübben (Spreewald)", Some("Lübben")),
        ("Lübbenau/Spreewald", Some("Lübbenau")),
        ("Frankfurt am Main", Some("Frankfurt")),
        ("Mülheim an der Ruhr", Some("Mülheim")),
        ("Freiburg im Breisgau", Some("Freiburg")),
        ("Berlin", None),
    ] {
        assert_eq!(super::short_place(place), short, "{place}");
    }
}

#[test]
fn namesake_places_stay_apart() {
    // Two municipalities called Altdorf, 25 km apart, each with a Buchenweg 7.
    let mut index = Index::new();
    for (area, lon, postcode) in [("08115001", 8.99, "71155"), ("08116004", 9.27, "")] {
        let mut r = record("Buchenweg", "7", "Altdorf", "");
        (r.source, r.area, r.lon, r.lat, r.postcode) = ("bw".into(), area.into(), lon, 48.6, postcode.into());
        assert!(index.add(&r));
    }
    assert_eq!(index.size(), (2, 2), "two streets, two houses");
    let hits = index.search("Buchenweg 7, Altdorf", 5);
    assert_eq!(hits.len(), 2);
    let without = hits.iter().find(|h| h.lon > 9.0).unwrap();
    assert_eq!(without.postcode, None, "no postcode from the other Altdorf");
    // OpenStreetMap without the key joins by closeness.
    let mut osm = record("Buchenweg", "7", "Altdorf", "");
    (osm.lon, osm.lat) = (9.2701, 48.6);
    assert!(index.add(&osm));
    assert_eq!(index.size(), (2, 2));
}

#[test]
fn a_place_alone_is_the_place() {
    let mut index = Index::new();
    for (street, number, place, lon) in [
        ("Brandenburger Straße", "1", "Potsdam", 13.06),
        ("Brandenburger Straße", "3", "Potsdam", 13.0602),
        ("Breite Straße", "2", "Potsdam", 13.05),
        ("Potsdam", "4", "Klein Bennebek", 9.4),
        ("Harkensee", "1", "Lübeck", 10.7),
        ("Bahnhofstraße", "5", "Falkensee", 13.08),
    ] {
        let mut r = record(street, number, place, "");
        r.lon = lon;
        assert!(index.add(&r));
    }
    let hits = index.search("Potsdam", 5);
    assert_eq!((hits[0].quality, hits[0].label.as_str()), (Quality::Place, "Potsdam"));
    assert!((hits[0].lon - 13.0567).abs() < 0.001, "the mean of its addresses: {}", hits[0].lon);
    assert_eq!(hits[1].label, "Potsdam, Klein Bennebek", "the street of that name after the city");
    let hits = index.search("Falkensee", 5);
    assert_eq!(hits[0].label, "Falkensee");
    // A typing error: still the place, but no longer above an exact street.
    let hits = index.search("Potsdan", 5);
    assert_eq!((hits[0].quality, hits[0].label.as_str()), (Quality::Place, "Potsdam"));
    assert!(hits[0].score < 0.75);
    // A street with a number is not a place answer.
    assert!(index.search("Breite Straße 2 Potsdam", 5).iter().all(|h| h.quality != Quality::Place));
}

#[test]
fn hamburg_sub_numbers() {
    let mut index = Index::new();
    for number in ["22", "22/1", "5", "5/12", "7", "9", "11"] {
        assert!(index.add(&record("Bartelsstraße", number, "Hamburg", "")), "{number}");
    }
    for query in ["Bartelsstraße 22-1 Hamburg", "Bartelsstraße 22/1 Hamburg"] {
        let hit = first(&index, query);
        assert_eq!((hit.quality, hit.housenumbers.clone()), (Quality::Exact, vec!["22/1".to_owned()]), "{query}");
    }
    let sub = first(&index, "Bartelsstraße 5-12 Hamburg");
    assert_eq!((sub.quality, sub.housenumbers.clone()), (Quality::Exact, vec!["5/12".to_owned()]));
    let block = first(&index, "Bartelsstraße 7-11 Hamburg");
    assert_eq!(block.quality, Quality::Block);
}

#[test]
fn a_stray_osm_place_is_no_namesake() {
    let mut index = Index::new();
    for number in 1..=150 {
        let mut r = record("Mönckebergstraße", &number.to_string(), "Hamburg", "");
        (r.source, r.area, r.lon, r.lat) = ("hh".into(), "02000000".into(), 10.0, 53.55);
        assert!(index.add(&r));
    }
    let mut stray = record("Wikingerweg", "1", "Hamburg", "");
    (stray.area, stray.lon, stray.lat) = ("01003000".into(), 10.75, 53.9);
    assert!(index.add(&stray));
    let places: Vec<Hit> = index.search("Hamburg", 5).into_iter().filter(|h| h.quality == Quality::Place).collect();
    assert_eq!(places.len(), 1, "{places:?}");
    assert!((places[0].lon - 10.0).abs() < 0.01);
}
