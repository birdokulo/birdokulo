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
    // The block asked for, machine-readable: ends and step.
    let range = |from: &str, to: &str, step| Some(HouseRange { from: from.into(), to: to.into(), step });
    assert_eq!(block.range, range("7", "9", 2));
    assert_eq!(letters.range, range("12a", "12c", 1));
    assert_eq!(first(&index, "Musterstraße 7 bis 10 Musterstadt").range, range("7", "10", 1));
    assert_eq!(list.range, None, "a list names its numbers");
    assert_eq!(first(&index, "Musterstraße 7 Musterstadt").range, None);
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
        ..Default::default()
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
        ..Default::default()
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
            ..Default::default()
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
        ..Default::default()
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

#[test]
fn results_name_municipality_state_and_country() {
    let mut index = Index::new();
    let mut r = record("Buchenweg", "7", "Altdorf", "");
    (r.source, r.area) = ("bw".into(), "08115001".into());
    assert!(index.add(&r));
    let hit = first(&index, "Buchenweg 7 Altdorf");
    assert_eq!(hit.municipality_key.as_deref(), Some("08115001"));
    assert_eq!((hit.state.as_deref(), hit.country.as_deref()), (Some("DE-BW"), Some("DE")));
    let place = first(&index, "Altdorf");
    assert_eq!((place.quality, place.state.as_deref()), (Quality::Place, Some("DE-BW")));
    // Without a key, nothing is claimed.
    let musterstadt = first(&self::index(), "Bismarckstraße 1 Musterstadt");
    assert_eq!((musterstadt.municipality_key, musterstadt.state, musterstadt.country), (None, None, None));
}

fn find(index: &Index, query: Query, options: Options) -> Vec<Hit> {
    Geocoder::find(index, &query, &options)
}

#[test]
fn search_as_you_type() {
    let index = index();
    let typing = Options { complete: true, ..Options::limit(5) };
    // The start of a street, with and without a place.
    for query in ["Bismarcks", "Karl-Ma", "Beispielstadt, Seegef", "Seegef"] {
        assert!(!find(&index, Query::Text(query), typing).is_empty(), "{query}");
        assert!(index.search(query, 5).iter().all(|h| h.quality != Quality::Street), "only when asked: {query}");
    }
    let hits = find(&index, Query::Text("Karl-Ma"), typing);
    assert_eq!(hits[0].street, "Karl-Marx-Allee");
    // A finished name stays before what it completes to, and too short a start completes nothing.
    assert!(find(&index, Query::Text("Mu"), typing).iter().all(|h| h.quality == Quality::Place));
    // The start of a place, alone or after the street.
    let hits = find(&index, Query::Text("Beispiels"), typing);
    assert_eq!((hits[0].quality, hits[0].place.as_str()), (Quality::Place, "Beispielstadt"));
    let hits = find(&index, Query::Text("Bismarckstraße 27, Musters"), typing);
    assert_eq!((hits[0].quality, hits[0].place.as_str()), (Quality::Exact, "Musterstadt"));
    // The start of a postcode after the house number.
    let hits = find(&index, Query::Text("Bismarckstraße 1, 543"), typing);
    assert!(!hits.is_empty() && hits.iter().all(|h| h.place == "Beispielstadt"), "{hits:?}");
    assert!(find(&index, Query::Text("Bismarckstraße 1, 999"), typing).is_empty());
    // A space does not end a name, a comma does.
    assert_eq!(find(&index, Query::Text("Straße des "), typing)[0].street, "Straße des 17. Juni");
    assert!(find(&index, Query::Text("Seegef,"), typing).is_empty());
    // A place of exactly the typed name does not hide the longer ones.
    let mut both = Index::new();
    for (street, place) in [("Dorfstraße", "Düssel"), ("Brinellstraße", "Düsseldorf")] {
        assert!(both.add(&record(street, "1", place, "")));
    }
    let hits = find(&both, Query::Text("Brinellstraße 1, Düssel"), typing);
    assert_eq!(hits[0].place, "Düsseldorf");
}

#[test]
fn fields_instead_of_free_text() {
    let index = index();
    let fields = |street: &str, housenumber: &str, postcode: &str, place: &str| Structured {
        street: street.into(),
        housenumber: housenumber.into(),
        postcode: postcode.into(),
        place: place.into(),
    };
    let one = |f: Structured| find(&index, Query::Structured(&f), Options::limit(5));
    let hits = one(fields("Musterstraße", "7-9", "", "Musterstadt"));
    assert_eq!(hits[0].quality, Quality::Block);
    let hits = one(fields("Straße des 17. Juni", "3", "", ""));
    assert_eq!((hits[0].quality, hits[0].street.as_str()), (Quality::Exact, "Straße des 17. Juni"));
    assert!(one(fields("Bismarckstraße", "1", "", "Nirgendwo")).is_empty());
    assert!(one(fields("Bismarckstraße", "x", "", "")).is_empty(), "no house number");
    let place = one(fields("", "", "", "Beispielstadt"));
    assert_eq!((place[0].quality, place[0].label.as_str()), (Quality::Place, "Beispielstadt"));
    assert!(one(fields("", "", "", "")).is_empty());
}

#[test]
fn closeness_and_a_box() {
    let mut index = Index::new();
    for (place, lon) in [("Westdorf", 8.0), ("Ostdorf", 14.0)] {
        let mut r = record("Lindenweg", "1", place, "");
        r.lon = lon;
        assert!(index.add(&r));
    }
    let near = |lon: f64| Options { focus: Some((52.5, lon)), ..Options::limit(5) };
    let places = |hits: Vec<Hit>| hits.into_iter().map(|h| h.place).collect::<Vec<_>>();
    assert_eq!(places(find(&index, Query::Text("Lindenweg 1"), near(13.0))), ["Ostdorf", "Westdorf"]);
    assert_eq!(places(find(&index, Query::Text("Lindenweg 1"), near(7.0))), ["Westdorf", "Ostdorf"]);
    let west = Bbox { west: 5.0, south: 50.0, east: 10.0, north: 55.0 };
    let boxed = Options { bbox: Some(west), ..Options::limit(5) };
    assert_eq!(places(find(&index, Query::Text("Lindenweg 1"), boxed)), ["Westdorf"]);
}

#[test]
fn what_an_index_covers() {
    let mut index = index();
    let mut r = record("Amtsweg", "1", "Berlin", "");
    (r.source, r.area) = ("be".into(), "11000000".into());
    assert!(index.add(&r));
    let coverage = Geocoder::coverage(&index);
    let berlin = &coverage.states[0];
    assert_eq!((berlin.state.as_deref(), berlin.addresses, berlin.official), (Some("DE-BE"), 1, 1));
    let unknown = coverage.states.last().unwrap();
    assert_eq!(unknown.state, None, "without a key last");
    assert_eq!(unknown.addresses + 1, index.size().1);
    assert!(unknown.sources["osm"] > 0 && unknown.sources["be"] > 0);
}

/// A small place called exactly what was typed, and big places with a district that starts like it.
fn places_and_districts() -> Index {
    let mut index = Index::new();
    let mut add = |street: &str, count: usize, place: &str, district: &str, lon: f64| {
        for n in 1..=count {
            let mut r = record(street, &n.to_string(), place, district);
            r.lon = lon;
            assert!(index.add(&r));
        }
    };
    add("Bahnhofstraße", 5, "Hamm", "", 7.8);
    add("Hauptstraße", 3, "Hamm", "", 7.81);
    add("Hammer Straße", 50, "Bochum", "Hamme", 7.2);
    add("Westring", 200, "Bochum", "Mitte", 7.21);
    add("Dorfstraße", 4, "Berg", "", 11.3);
    add("Alte Holstenstraße", 80, "Hamburg", "Bergedorf", 10.2);
    add("Berg-am-Laim-Straße", 90, "München", "Berg am Laim", 11.6);
    add("Wiener Straße", 40, "Berlin", "Kreuzberg", 13.4);
    add("Kirchweg", 2, "Kreuzberg", "", 7.0);
    index
}

#[test]
fn a_place_typed_in_full_comes_before_what_it_completes_to() {
    let index = places_and_districts();
    let typing = Options { complete: true, ..Options::limit(5) };
    let labels = |query: &str, options: Options| {
        find(&index, Query::Text(query), options).into_iter().map(|h| h.label).collect::<Vec<_>>()
    };
    // The place itself, not a bigger place with a district that starts like it.
    assert_eq!(labels("Hamm", typing)[0], "Hamm");
    assert_eq!(labels("Hamm", typing)[1], "Hamme, Bochum", "the completion names the district it completes");
    assert_eq!(labels("Hamm", Options::limit(5))[0], "Hamm");
    assert_eq!(labels("Berg", typing)[0], "Berg");
    assert!(labels("Berg", typing).contains(&"Bergedorf, Hamburg".to_owned()));
    // A start completes as before: the biggest first.
    assert_eq!(labels("Ham", typing)[0], "Hamburg", "{:?}", find(&index, Query::Text("Ham"), typing));
    // A place by its own name before a place through a district of that name (spec § 5.4).
    let hits = find(&index, Query::Text("Kreuzberg"), Options::limit(5));
    assert_eq!(hits.iter().map(|h| h.label.as_str()).collect::<Vec<_>>()[..2], ["Kreuzberg", "Kreuzberg, Berlin"]);
    assert!(hits[0].score > hits[1].score);
    // A typing error in a whole name comes before a completion; in an unfinished word it ranks with them.
    assert_eq!(labels("Hamn", Options::limit(5))[0], "Hamm");
    assert_eq!(labels("Hamn,", typing)[0], "Hamm");
    assert_eq!(labels("Hamburk", typing)[0], "Hamburg");
    let hits = find(&index, Query::Text("Hamb"), typing);
    assert_eq!(hits[0].label, "Hamburg", "the start of Hamburg before Hamm, one letter away: {hits:?}");
    // After a street too: the house in the place typed in full first.
    let hits = find(&index, Query::Text("Hauptstraße 1, Hamm"), typing);
    assert_eq!((hits[0].quality, hits[0].place.as_str()), (Quality::Exact, "Hamm"));
}

/// Addresses and named places of two cities.
pub(crate) fn with_names() -> Index {
    let mut index = Index::new();
    let mut add = |street: &str, number: &str, place: &str, lon: f64, lat: f64, name: &str, category: &str| {
        let mut r = record(street, number, place, "");
        (r.lon, r.lat, r.name, r.category) = (lon, lat, name.into(), category.into());
        assert!(index.add(&r), "{r:?}");
    };
    add("Jahnstraße", "", "Stuttgart", 9.1902, 48.7557, "Fernsehturm Stuttgart", "tourism=attraction");
    add("Jahnstraße", "118", "Stuttgart", 9.1890, 48.7560, "", "");
    add("Königstraße", "1", "Stuttgart", 9.18, 48.78, "", "");
    add("Panoramastraße", "1A", "Berlin", 13.4094, 52.5208, "Berliner Fernsehturm", "man_made=tower");
    add("Alexanderplatz", "1", "Berlin", 13.4130, 52.5219, "", "");
    add("Markt", "3", "Musterstadt", 13.1, 52.1, "Apotheke am Markt", "amenity=pharmacy");
    add("Markt", "5", "Musterstadt", 13.1002, 52.1001, "", "");
    index
}

#[test]
fn named_places_are_found_by_name() {
    let index = with_names();
    let hit = first(&index, "Fernsehturm Stuttgart");
    assert_eq!((hit.quality, hit.name.as_deref()), (Quality::Name, Some("Fernsehturm Stuttgart")));
    assert_eq!(hit.category.as_deref(), Some("tourism=attraction"));
    assert_eq!((hit.street.as_str(), hit.housenumbers.len(), hit.place.as_str()), ("Jahnstraße", 0, "Stuttgart"));
    assert_eq!(hit.label, "Fernsehturm Stuttgart, Jahnstraße, Stuttgart");
    // A part of the name, with the place; a typing error; the place apart by a comma.
    for query in ["Fernsehturm Berlin", "Fernsehturm, Berlin", "Berliner Fernsehturm", "Berliner Fernsehtrum"] {
        let hit = first(&index, query);
        assert_eq!((hit.quality, hit.name.as_deref()), (Quality::Name, Some("Berliner Fernsehturm")), "{query}");
    }
    let berlin = first(&index, "Berliner Fernsehturm");
    assert_eq!(
        (berlin.housenumbers.clone(), berlin.label.as_str()),
        (vec!["1A".to_owned()], "Berliner Fernsehturm, Panoramastraße 1A, Berlin")
    );
    assert_eq!(first(&index, "Apotheke Musterstadt").name.as_deref(), Some("Apotheke am Markt"));
    assert!(index.search("Apotheke Berlin", 5).iter().all(|h| h.quality != Quality::Name), "not in Berlin");
    // A place stays the place; an address with a name is an address too.
    assert_eq!(first(&index, "Stuttgart").quality, Quality::Place);
    assert_eq!(first(&index, "Panoramastraße 1A Berlin").quality, Quality::Exact);
    // Typed as it goes.
    let typing = Options { complete: true, ..Options::limit(5) };
    let hits = find(&index, Query::Text("Fernsehtu"), typing);
    assert!(hits.iter().filter(|h| h.quality == Quality::Name).count() == 2, "{hits:?}");
    // A name that is the start of a place does not hide the place while it is typed.
    let mut index = with_names();
    let mut r = record("Hafenstraße", "", "Hamburg", "");
    (r.lon, r.lat, r.name, r.category) = (10.0, 53.55, "Stutt".into(), "shop=bakery".into());
    assert!(index.add(&r));
    let hits = find(&index, Query::Text("Stutt"), typing);
    assert_eq!((hits[0].quality, hits[0].label.as_str()), (Quality::Place, "Stuttgart"), "{hits:?}");
    assert_eq!(first(&index, "Stutt").quality, Quality::Name, "typed in full, the name");
    assert_eq!(Geocoder::names(&index), 4);
}

#[test]
fn reverse_finds_the_nearest_addresses() {
    let index = with_names();
    let near = |lat, lon, limit, radius| Geocoder::reverse(&index, lat, lon, &Reverse { limit, radius });
    let hits = near(52.5208, 13.4095, 5, 1000.0);
    assert_eq!(hits.len(), 2, "{hits:?}");
    assert_eq!((hits[0].street.as_str(), hits[0].housenumbers.clone()), ("Panoramastraße", vec!["1a".to_owned()]));
    assert_eq!(hits[0].quality, Quality::Exact);
    assert!(hits[0].distance.unwrap() < 10.0 && hits[1].distance.unwrap() > hits[0].distance.unwrap());
    assert_eq!(near(52.5208, 13.4095, 1, 1000.0).len(), 1);
    assert!(near(52.5208, 13.4095, 5, 1.0).is_empty(), "nothing within a metre");
    // Across cells: Stuttgart's houses lie in two, the point in a third.
    let hits = near(48.77, 9.185, 5, 5000.0);
    assert_eq!(hits.len(), 2);
    assert!(hits.windows(2).all(|w| w[0].distance <= w[1].distance));
    assert!(near(0.0, 0.0, 5, 10_000.0).is_empty());
}

/// Named places of the same name in several places, as in the data: a station, a bus station, a restaurant and a bar
/// called like the station or tower, towers with and without entries in Wikidata.
fn with_namesakes() -> Index {
    let mut index = with_names();
    let mut add = |street: &str, place: &str, lon: f64, lat: f64, name: &str, category: &str, importance: u8| {
        let mut r = record(street, "", place, "");
        (r.lon, r.lat, r.name, r.category, r.importance) = (lon, lat, name.into(), category.into(), importance);
        assert!(index.add(&r), "{r:?}");
    };
    add("Willy-Brandt-Platz", "Leipzig", 12.3820, 51.3455, "Hauptbahnhof", "amenity=restaurant", 0);
    add("Willy-Brandt-Platz", "Leipzig", 12.3810, 51.3450, "Hauptbahnhof", "amenity=bus_station", 0);
    add("Willy-Brandt-Platz", "Leipzig", 12.3826, 51.3451, "Leipzig Hauptbahnhof", "railway=station", 60);
    add("Bahnhofsplatz", "Leipzig", 12.3700, 51.3400, "Hauptbahnhof Grill", "amenity=fast_food", 0);
    add("Porschestraße", "Wolfsburg", 10.7865, 52.4227, "Fernsehturm", "amenity=bar", 0);
    add("Alexanderplatz", "Berlin", 13.4115, 52.5215, "Fernsehturm", "amenity=bar", 0);
    add("Hauptstraße", "Kleinstadt", 11.0, 50.0, "Fernsehturm", "man_made=tower", 0);
    add("Jahnstraße", "Stuttgart", 9.1920, 48.7550, "Ruhbank (Fernsehturm)", "railway=station", 50);
    // A sight and the station named after it, both in Wikidata and Wikipedia: the sight first.
    add("Pariser Platz", "Berlin", 13.3777, 52.5163, "Brandenburger Tor", "tourism=attraction", 60);
    add("Unter den Linden", "Berlin", 13.3810, 52.5168, "Brandenburger Tor", "railway=station", 60);
    let mut house = record("Willy-Brandt-Platz", "5", "Leipzig", "");
    (house.lon, house.lat) = (12.3830, 51.3440);
    assert!(index.add(&house));
    index
}

#[test]
fn prominent_named_places_first() {
    let mut index = with_namesakes();
    // The tower in Berlin has entries in Wikidata and Wikipedia and an area: importance 70.
    let mut r = record("Panoramastraße", "", "Berlin", "");
    (r.lon, r.lat, r.name, r.category, r.importance) =
        (13.4094, 52.5208, "Berliner Fernsehturm".into(), "tourism=attraction".into(), 70);
    assert!(index.add(&r));
    let frozen = crate::frozen::Frozen::open(index.to_bytes()).unwrap();
    for store in [&index as &dyn Geocoder, &frozen] {
        let names = |query: &str| -> Vec<(String, String)> {
            store
                .search(query, 5)
                .into_iter()
                .filter(|h| h.quality == Quality::Name)
                .map(|h| (h.name.unwrap_or_default(), h.category.unwrap_or_default()))
                .collect()
        };
        // The station, not the restaurant called "Hauptbahnhof": the name is the words asked for and the place's.
        for query in ["Hauptbahnhof Leipzig", "Hauptbahnhof, Leipzig", "Leipzig Hauptbahnhof", "Hauptbahnhof"] {
            let first = names(query).into_iter().next();
            assert_eq!(first, Some(("Leipzig Hauptbahnhof".into(), "railway=station".into())), "{query}");
        }
        let leipzig = names("Hauptbahnhof Leipzig");
        let bus = leipzig.iter().position(|(_, c)| c == "amenity=bus_station").unwrap();
        let restaurant = leipzig.iter().position(|(_, c)| c == "amenity=restaurant").unwrap();
        assert!(bus < restaurant, "a bus station before a restaurant of the same name: {leipzig:?}");
        assert_eq!(names("Brandenburger Tor")[0].1, "tourism=attraction");
        // "Fernsehturm" alone: the prominent tower, not a bar of that name; with a place, the tower there.
        assert_eq!(names("Fernsehturm")[0].0, "Berliner Fernsehturm");
        assert_eq!(names("Fernsehturm, Berlin")[0].0, "Berliner Fernsehturm");
        assert_eq!(names("Fernsehturm Berlin")[0].0, "Berliner Fernsehturm");
        assert_eq!(names("Fernsehturm Stuttgart")[0].0, "Fernsehturm Stuttgart");
        assert_eq!(names("Fernsehturm Wolfsburg")[0], ("Fernsehturm".into(), "amenity=bar".into()), "the only one");
        // The category is answered without the importance kept with it.
        assert!(
            store.search("Fernsehturm", 10).iter().all(|h| !h.category.as_deref().unwrap_or("").contains('\u{1f}'))
        );
        // Still below a place of that name.
        let hit = &store.search("Leipzig", 1)[0];
        assert_eq!(hit.quality, Quality::Place);
        assert!(store.search("Hauptbahnhof", 5).iter().all(|h| h.score < 0.85));
    }
}

/// As in the data of Germany (0.2.3): a stadium and the station named after it, main stations in several cities, an
/// open space tagged as a recreation ground.
fn with_sights_and_stations() -> Index {
    let mut index = Index::new();
    let mut add = |place: &str, lon: f64, lat: f64, name: &str, category: &str, importance: u8| {
        let mut r = record("", "", place, "");
        (r.lon, r.lat, r.name, r.category, r.importance) = (lon, lat, name.into(), category.into(), importance);
        assert!(index.add(&r), "{r:?}");
    };
    // The S-Bahn station: Wikidata, Wikipedia, station category 3; the stadium: both and its area.
    add("Berlin", 13.2428, 52.5113, "Olympiastadion", "railway=station", 70);
    add("Berlin", 13.2408, 52.5148, "Olympiastadion Berlin", "leisure=stadium", 80);
    add("München", 11.5464, 48.1730, "Olympiastadion München", "leisure=stadium", 70);
    add("Berlin", 13.2446, 52.5163, "Hockey-Olympiastadion", "leisure=stadium", 45);
    // A station of the underground called "Hauptbahnhof" and the main stations of three cities, category 1.
    add("Frankfurt am Main", 8.6638, 50.1077, "Hauptbahnhof", "railway=station", 60);
    add("Frankfurt am Main", 8.6630, 50.1070, "Frankfurt (Main) Hauptbahnhof", "railway=station", 90);
    add("Berlin", 13.3697, 52.5249, "Berlin Hauptbahnhof", "railway=station", 90);
    add("Leipzig", 12.3826, 51.3451, "Leipzig Hauptbahnhof", "railway=station", 90);
    add("Berlin", 13.4000, 52.4750, "Tempelhofer Feld", "landuse=recreation_ground", 70);
    add("Berlin", 13.4066, 52.4803, "Tempelhofer Feld Court", "leisure=pitch", 0);
    // Berlin is the biggest of the places.
    for (place, n) in [("Berlin", 9), ("Frankfurt am Main", 3), ("Leipzig", 2), ("München", 5)] {
        for i in 1..=n {
            let mut house = record("Hauptstraße", &i.to_string(), place, "");
            (house.lon, house.lat) = (10.0 + f64::from(i) / 100.0, 50.0);
            assert!(index.add(&house));
        }
    }
    index
}

/// G-10 (0.2.4): a place typed with one error is the place, not the named places that carry its name – and the
/// order of exact answers holds with one error: a street typed exactly, the place, a named place, a street.
#[test]
fn a_place_typed_with_an_error_comes_before_named_places_in_it() {
    let mut index = with_sights_and_stations();
    let mut add = |street: &str, place: &str, lon: f64, name: &str, category: &str, importance: u8| {
        let mut r = record(street, "", place, "");
        (r.lon, r.lat, r.name, r.category, r.importance) = (lon, 52.0, name.into(), category.into(), importance);
        assert!(index.add(&r), "{r:?}");
    };
    add("Babelsberger Straße", "Potsdam", 13.0670, "Potsdam Hauptbahnhof", "railway=station", 90);
    add("Am Neuen Palais", "Potsdam", 13.0150, "Universität Potsdam", "amenity=university", 80);
    add("Bahnhofsplatz", "Frankfurt (Oder)", 14.5468, "Frankfurt (Oder)", "railway=station", 90);
    add("Pariser Platz", "Berlin", 13.3777, "Brandenburger Tor", "tourism=attraction", 90);
    for (street, place, lon) in [
        ("Breite Straße", "Potsdam", 13.05),
        ("Potsdam", "Klein Bennebek", 9.4),
        ("Karl-Marx-Straße", "Frankfurt (Oder)", 14.55),
        ("Hauptbahnhof", "Stuttgart", 9.18),
    ] {
        let mut r = record(street, "1", place, "");
        r.lon = lon;
        assert!(index.add(&r));
    }
    let frozen = crate::frozen::Frozen::open(index.to_bytes()).unwrap();
    for store in [&index as &dyn Geocoder, &frozen] {
        let first = |query: &str| {
            let hit = store.search(query, 5).into_iter().next().unwrap();
            (hit.quality, hit.label)
        };
        // A word of a longer name typed with an error: the place first (0.2.3: the station and the university).
        assert_eq!(first("Potsdm"), (Quality::Place, "Potsdam".into()));
        // The place split in two by a word of its own name.
        assert_eq!(first("Frankfrt Oder"), (Quality::Place, "Frankfurt (Oder)".into()));
        // A whole name typed with an error still finds the named place before a street of that name with errors.
        assert_eq!(first("Brandenburger Tro"), (Quality::Name, "Brandenburger Tor, Pariser Platz, Berlin".into()));
        assert_eq!(first("Hauptbahnhf").0, Quality::Name);
        let hits = store.search("Potsdm", 5);
        assert!(hits[0].score < 0.75, "below a street typed exactly");
        assert!(hits.iter().skip(1).all(|h| h.score < hits[0].score), "{hits:?}");
    }
}

/// A rare word one typing error from a town is the town, not a little-known name holding the word; and a mountain asked
/// for by its landscape is the mountain, with the brackets typed its municipality.
#[test]
fn a_town_before_a_rare_word_and_a_mountain_by_its_landscape() {
    let mut index = Index::new();
    let mut name = |place: &str, name: &str, category: &str, importance: u8| {
        let mut r = record("", "", place, "");
        (r.lon, r.lat, r.name, r.category, r.importance) = (14.0, 51.0, name.into(), category.into(), importance);
        assert!(index.add(&r), "{r:?}");
    };
    name("Wilthen", "Rostok-Denkmal", "historic=memorial", 0);
    name("Kleinstadt", "Bahnhof Rostak", "railway=station", 60);
    name("Feldberg (Schwarzwald)", "Feldberg", "tourism=viewpoint", 60);
    name("Feldberg (Schwarzwald)", "Hotel Feldberg", "tourism=hotel", 0);
    name("Altenberg (Harz)", "Altenberg", "natural=peak", 0);
    for (place, houses) in [("Rostock", 10_000), ("Feldberg (Schwarzwald)", 3), ("Altenberg (Harz)", 3)] {
        for n in 1..=houses {
            assert!(index.add(&record("Lange Straße", &n.to_string(), place, "")));
        }
    }
    let frozen = crate::frozen::Frozen::open(index.to_bytes()).unwrap();
    for store in [&index as &dyn Geocoder, &frozen] {
        let first = |query: &str| {
            let hit = store.search(query, 5).into_iter().next().unwrap();
            (hit.quality, hit.name.unwrap_or(hit.place))
        };
        assert_eq!(first("Rostok"), (Quality::Place, "Rostock".into()));
        assert_eq!(first("Rostak"), (Quality::Name, "Bahnhof Rostak".into()), "a prominent name keeps its rank");
        assert_eq!(first("Rostok-Denkmal").0, Quality::Name);
        for query in ["Feldberg Schwarzwald", "Feldberg, Schwarzwald"] {
            assert_eq!(first(query), (Quality::Name, "Feldberg".into()), "{query}");
        }
        for query in ["Feldberg", "Feldberg (Schwarzwald)"] {
            assert_eq!(first(query), (Quality::Place, "Feldberg (Schwarzwald)".into()), "{query}");
        }
        assert_eq!(first("Altenberg Harz").0, Quality::Place, "a hill without an entry in Wikidata");
    }
}

#[test]
fn sights_before_stations_and_the_biggest_main_station() {
    let index = with_sights_and_stations();
    let frozen = crate::frozen::Frozen::open(index.to_bytes()).unwrap();
    for store in [&index as &dyn Geocoder, &frozen] {
        let names = |query: &str| -> Vec<String> {
            store
                .search(query, 10)
                .into_iter()
                .filter(|h| h.quality == Quality::Name)
                .map(|h| h.name.unwrap_or_default())
                .collect()
        };
        // The stadium, then the other stadium of that name, then the station named after it.
        let olympia = names("Olympiastadion");
        assert_eq!(olympia[..3], ["Olympiastadion Berlin", "Olympiastadion München", "Olympiastadion"], "{olympia:?}");
        assert_eq!(names("Olympiastadion Berlin")[0], "Olympiastadion Berlin");
        assert_eq!(names("Olympiastadion München")[0], "Olympiastadion München");
        // "Hauptbahnhof" alone: the main station of the biggest place; with a place, the main station there.
        let main = names("Hauptbahnhof");
        assert_eq!(main[0], "Berlin Hauptbahnhof", "{main:?}");
        assert_eq!(names("Hauptbahnhof Frankfurt")[0], "Frankfurt (Main) Hauptbahnhof");
        assert_eq!(names("Hauptbahnhof Leipzig")[0], "Leipzig Hauptbahnhof");
        // The open space by its name, before what is named after it.
        assert_eq!(names("Tempelhofer Feld")[0], "Tempelhofer Feld");
    }
}

/// F-2 (0.3.1): a place whose addresses come with several municipality keys – official ones and OpenStreetMap's
/// `addr:city` in a neighbouring municipality, or without a key – still has a state: that of the key with the most
/// addresses. Before 0.3.1 it had none ("Kassel", `state: null`).
#[test]
fn a_place_of_several_keys_has_the_state_of_most_of_its_addresses() {
    let mut index = Index::new();
    let mut add = |source: &str, street: &str, number: usize, area: &str, lon: f64| {
        let mut r = record(street, &number.to_string(), "Kassel", "");
        (r.source, r.area, r.lon, r.lat) = (source.into(), area.into(), lon, 51.31);
        assert!(index.add(&r));
    };
    for n in 1..=30 {
        add("he", "Königsstraße", n, "06611000", 9.49);
    }
    // OpenStreetMap: a street of Kassel without a key, and one of a neighbouring municipality with the postal place.
    add("osm", "Friedrich-Ebert-Straße", 1, "", 9.48);
    add("osm", "Kasseler Straße", 1, "06633017", 9.52);
    let frozen = crate::frozen::Frozen::open(index.to_bytes()).unwrap();
    for store in [&index as &dyn Geocoder, &frozen] {
        let hits = store.search("Kassel", 5);
        let place = hits.iter().find(|h| h.quality == Quality::Place).unwrap();
        assert_eq!((place.state.as_deref(), place.country.as_deref()), (Some("DE-HE"), Some("DE")), "{hits:?}");
        assert_eq!(place.municipality_key, None, "two municipalities: no key is claimed");
        assert_eq!(store.search("Kassl", 5)[0].state.as_deref(), Some("DE-HE"));
    }
    // Across a state border: Berlin's state, not that of a few addresses in Brandenburg called Berlin.
    let mut index = Index::new();
    for n in 1..=20 {
        let mut r = record("Unter den Linden", &n.to_string(), "Berlin", "");
        (r.source, r.area, r.lat, r.lon) = ("be".into(), "11000000".into(), 52.52, 13.39);
        assert!(index.add(&r));
    }
    let mut r = record("Berliner Straße", "1", "Berlin", "");
    (r.area, r.lat, r.lon) = ("12061433".into(), 52.4, 13.5);
    assert!(index.add(&r));
    let place = index.search("Berlin", 5).into_iter().find(|h| h.quality == Quality::Place).unwrap();
    assert_eq!(place.state.as_deref(), Some("DE-BE"));
}

/// G-1 (0.3.1): a typing error in the place beside a named place or a street: the big place one letter away, not a
/// village whose name is one letter away as well – "Kassl Rathaus" was "Rathaus Kastl" (0.2.4 to 0.3.0).
#[test]
fn a_place_typed_with_an_error_beside_a_name_is_the_big_place() {
    let mut index = Index::new();
    let mut add = |street: &str, number: &str, place: &str, lon: f64, name: &str, importance: u8| {
        let mut r = record(street, number, place, "");
        (r.lon, r.lat, r.name, r.importance) = (lon, 51.0, name.into(), importance);
        r.category = if name.is_empty() { String::new() } else { "amenity=townhall".into() };
        assert!(index.add(&r), "{r:?}");
    };
    // The village's town hall carries the village's name and has a Wikidata entry; the city's is just "Rathaus".
    add("Marktplatz", "", "Kastl", 11.68, "Rathaus Kastl", 60);
    add("Marktplatz", "1", "Kastl", 11.68, "", 0);
    add("Obere Königsstraße", "", "Kassel", 9.49, "Rathaus", 0);
    for n in 1..=40 {
        add("Obere Königsstraße", &n.to_string(), "Kassel", 9.49, "", 0);
    }
    let frozen = crate::frozen::Frozen::open(index.to_bytes()).unwrap();
    for store in [&index as &dyn Geocoder, &frozen] {
        for query in ["Kassl Rathaus", "Rathaus Kassl", "Rathaus, Kassl", "Kasel Rathaus"] {
            let hit = store.search(query, 5).into_iter().next().unwrap();
            assert_eq!((hit.quality, hit.place.as_str()), (Quality::Name, "Kassel"), "{query}");
        }
        // Typed right, each is found where it is.
        assert_eq!(store.search("Rathaus Kastl", 5)[0].place, "Kastl");
        assert_eq!(store.search("Rathaus Kassel", 5)[0].place, "Kassel");
        // A street that only the village has: the village, typing error or not.
        assert_eq!(store.search("Marktplatz 1, Kassl", 5)[0].place, "Kastl");
        assert_eq!(store.search("Obere Königsstraße 3, Kastel", 5)[0].place, "Kassel");
    }
}

/// G-2 (0.3.1): a street by a former name – OpenStreetMap's `old_name`, kept as a named place of category
/// `old_name` – is today's street, with the former name in the answer.
#[test]
fn a_former_street_name_finds_the_street_today() {
    let mut index = Index::new();
    let mut add = |street: &str, number: &str, place: &str, area: &str, lon: f64, name: &str, category: &str| {
        let mut r = record(street, number, place, "");
        (r.area, r.lon, r.lat, r.name, r.category) = (area.into(), lon, 52.37, name.into(), category.into());
        r.postcode = if number.is_empty() { String::new() } else { "30159".into() };
        assert!(index.add(&r), "{r:?}");
    };
    for n in ["1", "2", "3"] {
        add("Platz der Menschenrechte", n, "Hannover", "03241001", 9.739, "", "");
    }
    add("Platz der Menschenrechte", "", "Hannover", "03241001", 9.7391, "Trammplatz", crate::names::FORMER_NAME);
    // A namesake today's street in another town, far away: not what the former name names.
    add("Platz der Menschenrechte", "1", "Musterstadt", "03241002", 13.4, "", "");
    let frozen = crate::frozen::Frozen::open(index.to_bytes()).unwrap();
    for store in [&index as &dyn Geocoder, &frozen] {
        for query in ["Trammplatz 2, Hannover", "Trammplatz 2", "Trammplatz 2, 30159 Hannover"] {
            let hits = store.search(query, 5);
            let hit = &hits[0];
            assert_eq!(hit.quality, Quality::Exact, "{query}: {hits:?}");
            assert_eq!(hit.label, "Platz der Menschenrechte 2, 30159 Hannover", "{query}");
            assert_eq!(hit.former_name.as_deref(), Some("Trammplatz"), "{query}");
            assert!(hit.score < 1.0, "below today's name");
            assert!(hits.iter().all(|h| h.place == "Hannover"), "{query}: {hits:?}");
        }
        let street = &store.search("Trammplatz, Hannover", 5)[0];
        assert_eq!((street.quality, street.street.as_str()), (Quality::Street, "Platz der Menschenrechte"));
        assert_eq!(street.former_name.as_deref(), Some("Trammplatz"));
        // Not a named place of its own; today's name has no former name in the answer.
        assert!(store.search("Trammplatz", 5).iter().all(|h| h.quality != Quality::Name));
        let today = &store.search("Platz der Menschenrechte 2, Hannover", 5)[0];
        assert_eq!((today.score, today.former_name.as_deref()), (1.0, None));
        let fields = Structured {
            street: "Trammplatz".into(),
            housenumber: "2".into(),
            place: "Hannover".into(),
            ..Default::default()
        };
        let hits = store.find(&Query::Structured(&fields), &Options::limit(5));
        assert_eq!(hits[0].former_name.as_deref(), Some("Trammplatz"));
        assert!(store.search("Trammplatz 2, Musterstadt", 5).is_empty(), "only where the former name was");
    }
}
