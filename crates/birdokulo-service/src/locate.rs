// SPDX-License-Identifier: AGPL-3.0-or-later
//! What lies at and around a point (spec § 5.8): the areas it lies in, the nearest address – the building's own, where
//! the point lies in one –, the nearest street, and the nearest named places.

use birdokulo_core::{
    Geo, Hit,
    geo::{Area, AreaKind, Road},
};

/// The areas a point lies in. A field is none where no such area is there: a city that is a state has itself as
/// municipality and county; the coastal sea has a state, but no municipality.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Areas {
    /// The postcode.
    pub postcode: Option<String>,
    /// The locality (*Ortsteil*), as OpenStreetMap has it.
    pub district: Option<String>,
    /// The borough (*Stadtbezirk*), where the city has both.
    pub borough: Option<String>,
    /// The municipality.
    pub municipality: Option<String>,
    /// Its official key, 8 digits in Germany.
    pub municipality_key: Option<String>,
    /// The county (*Landkreis*), or the city that is one (*kreisfreie Stadt*).
    pub county: Option<String>,
    /// Its official key, 5 digits in Germany.
    pub county_key: Option<String>,
    /// The administrative region (*Regierungsbezirk*), in the states that have them.
    pub region: Option<String>,
    /// The state's name.
    pub state_name: Option<String>,
    /// The state as an ISO 3166-2 code.
    pub state: Option<String>,
    /// The country's name.
    pub country_name: Option<String>,
    /// The country as an ISO 3166-1 code.
    pub country: Option<String>,
    /// National parks, nature reserves and other protected areas, the smallest first.
    pub protected: Vec<Protected>,
}

/// A protected area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Protected {
    /// Its name.
    pub name: String,
    /// `national_park` or `protected_area`.
    pub kind: &'static str,
    /// What the law calls it ("Naturschutzgebiet"), where OpenStreetMap says so.
    pub title: Option<String>,
}

impl Areas {
    /// From the areas at a point, as [`Geo::areas_at`] gives them.
    pub(crate) fn of(found: &[&Area]) -> Self {
        let some = |t: &str| (!t.is_empty()).then(|| t.to_owned());
        let first = |kind| found.iter().find(|a| a.kind == kind);
        let level = |level| found.iter().find(|a| a.kind == AreaKind::District && a.level == level);
        let state = first(AreaKind::State);
        let county = first(AreaKind::County);
        // A city that is its own county has a municipality's key of 8 digits; a city that is a state is both.
        let city_state = state.filter(|s| ["DE-BE", "DE-HH", "DE-HB"].contains(&s.key.as_str()));
        let municipality = first(AreaKind::Municipality).or(county.filter(|c| c.key.len() == 8)).or(city_state);
        let county = county.or(city_state);
        let key_of = |a: &Area| match (a.key.as_str(), a.key.len()) {
            ("DE-BE", _) => Some("11000000".to_owned()),
            ("DE-HH", _) => Some("02000000".to_owned()),
            (k, 8) => Some(k.to_owned()),
            (k, 5) => Some(k.to_owned()),
            _ => None,
        };
        let district = level(10).or(level(9)).or(level(11));
        let borough = level(9).filter(|_| district.is_some_and(|d| d.level != 9));
        let country = first(AreaKind::Country);
        Areas {
            postcode: first(AreaKind::Postcode).map(|a| a.name.clone()),
            district: district.map(|a| a.name.clone()),
            borough: borough.map(|a| a.name.clone()),
            municipality: municipality.map(|a| a.name.clone()),
            municipality_key: municipality.and_then(|a| key_of(a)).filter(|k| k.len() == 8),
            county: county.map(|a| a.name.clone()),
            county_key: county.and_then(|a| key_of(a)).map(|k| k[..5].to_owned()),
            region: first(AreaKind::Region).map(|a| a.name.clone()),
            state_name: state.map(|a| a.name.clone()),
            state: state.and_then(|a| some(&a.key)),
            // An extract of a part of Germany does not hold the country's boundary.
            country_name: country
                .map(|a| a.name.clone())
                .or_else(|| state.filter(|a| a.key.starts_with("DE-")).map(|_| "Deutschland".to_owned())),
            country: country
                .and_then(|a| some(&a.key))
                .or_else(|| state.and_then(|a| a.key.split_once('-')).map(|(c, _)| c.to_owned())),
            protected: found
                .iter()
                .filter(|a| a.kind >= AreaKind::NationalPark)
                .map(|a| Protected { name: a.name.clone(), kind: a.kind.name(), title: some(&a.key) })
                .collect(),
        }
    }

    /// At a point.
    pub(crate) fn at(geo: &Geo, lat: f64, lon: f64) -> Self {
        Self::of(&geo.areas_at(lat, lon))
    }

    /// Whether the point lies in none.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// In one line, the closest first: "83471 Schönau am Königssee, Landkreis Berchtesgadener Land, Bayern".
    pub fn label(&self) -> String {
        let place = match (&self.postcode, &self.municipality) {
            (Some(p), Some(m)) => Some(format!("{p} {m}")),
            (p, m) => p.clone().or(m.clone()),
        };
        let mut parts: Vec<String> = place.into_iter().collect();
        for part in [&self.county, &self.state_name].into_iter().flatten() {
            // Berlin is the city, the county and the state: once.
            if self.municipality.as_ref() != Some(part) && !parts.contains(part) {
                parts.push(part.clone());
            }
        }
        if parts.is_empty() {
            parts.extend(self.country_name.clone());
        }
        parts.join(", ")
    }

    /// Fills what an answer's own source does not say: the county, a postcode, the keys.
    pub(crate) fn fill(&self, hit: &mut Hit) {
        if hit.county.is_none() {
            (hit.county, hit.county_key) = (self.county.clone(), self.county_key.clone());
        }
        if hit.municipality_key.is_none() && hit.state.is_none() {
            (hit.municipality_key, hit.state, hit.country) =
                (self.municipality_key.clone(), self.state.clone(), self.country.clone());
        }
    }
}

/// What to say about a point.
#[derive(Debug, Clone, PartialEq)]
pub struct LocateOptions {
    /// The areas it lies in.
    pub areas: bool,
    /// The nearest address, at most [`crate::RADIUS_MAX`] away.
    pub address: bool,
    /// The nearest street or road.
    pub road: bool,
    /// The nearest named places: how many at most; 0 for none.
    pub objects: usize,
    /// How far named places may lie, in metres.
    pub radius: f64,
    /// Only named places of these categories: a key (`tourism`) or key and value (`natural=peak`); empty: all.
    pub categories: Vec<String>,
}

impl Default for LocateOptions {
    fn default() -> Self {
        LocateOptions {
            areas: true,
            address: true,
            road: true,
            objects: 5,
            radius: crate::RADIUS_DEFAULT,
            categories: Vec::new(),
        }
    }
}

impl LocateOptions {
    /// The areas alone: the quick question.
    pub fn areas_only() -> Self {
        LocateOptions { address: false, road: false, objects: 0, ..Self::default() }
    }

    /// From a list of parts: `areas`, `address`, `road`, `objects`; empty: everything.
    pub fn include(list: &str) -> Result<Self, crate::AppError> {
        let all = Self::default();
        if list.trim().is_empty() {
            return Ok(all);
        }
        let mut options = LocateOptions { areas: false, address: false, road: false, objects: 0, ..Self::default() };
        for part in list.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            match part {
                "areas" => options.areas = true,
                "address" => options.address = true,
                "road" => options.road = true,
                "objects" => options.objects = all.objects,
                _ => return Err(crate::AppError::Include),
            }
        }
        Ok(options)
    }
}

/// What lies at and around a point.
#[derive(Debug, Clone, PartialEq)]
pub struct Located {
    /// The point asked for.
    pub lat: f64,
    /// Its longitude.
    pub lon: f64,
    /// The areas in one line; empty without a geo file.
    pub label: String,
    /// The areas it lies in; none where not asked for or without a geo file, empty where it lies in none.
    pub areas: Option<Areas>,
    /// Whether it lies in a building; none without a geo file that holds buildings.
    pub in_building: Option<bool>,
    /// The nearest address – the building's own where it has one.
    pub address: Option<Hit>,
    /// Whether `address` is that of the building the point lies in.
    pub address_of_building: bool,
    /// The nearest street or road, at most [`ROAD_RADIUS`] away; none without a geo file.
    pub road: Option<Road>,
    /// The nearest named places, the nearest first.
    pub objects: Vec<Hit>,
    /// What the sources' licences ask to be shown.
    pub attribution: Vec<String>,
}

/// How far the nearest street may lie, in metres.
pub const ROAD_RADIUS: f64 = 2000.0;
