// SPDX-License-Identifier: AGPL-3.0-or-later
//! Reverse geocoding (spec § 5.7): the addresses nearest to a point. The index keeps, per cell of a grid in degrees,
//! the streets with a house in it; a point looks at the cells around it, ring by ring, until the nearest houses are
//! closer than anything further out can be.

use std::collections::HashSet;

use crate::{
    housenumber::HouseNumbers,
    index::{Hit, Store, answer},
    names::{FORMER_NAME, split_category},
};

/// Cells per degree: a cell is 0.01° – 1.1 km north to south, about 0.7 km east to west in Germany.
pub(crate) const PER_DEGREE: f64 = 100.0;

/// The most metres a reverse search looks.
pub const RADIUS_MAX: f64 = 10_000.0;

/// What a reverse search asks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reverse {
    /// How many addresses at most.
    pub limit: usize,
    /// Only addresses at most this many metres away.
    pub radius: f64,
}

/// What a search for the named places around a point asks.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Nearby {
    /// How many named places at most.
    pub limit: usize,
    /// Only those at most this many metres away.
    pub radius: f64,
    /// Only these categories: a key (`tourism`) or a key and a value (`natural=peak`). Empty: all.
    pub categories: Vec<String>,
}

impl Nearby {
    fn wants(&self, category: &str) -> bool {
        category != FORMER_NAME
            && (self.categories.is_empty()
                || self
                    .categories
                    .iter()
                    .any(|c| c == category || category.split_once('=').is_some_and(|(k, _)| k == c)))
    }
}

/// The cell of a coordinate: its row and column from the south-west corner of the world, as one number whose bytes
/// (big endian) sort as the numbers do – the key of the cell in the index file.
pub(crate) fn cell(lat: f64, lon: f64) -> u64 {
    let (row, column) = cell_at(lat, lon);
    cell_key(row, column)
}

pub(crate) fn cell_at(lat: f64, lon: f64) -> (i64, i64) {
    ((lat * PER_DEGREE).floor() as i64, (lon * PER_DEGREE).floor() as i64)
}

pub(crate) fn cell_key(row: i64, column: i64) -> u64 {
    let row = (row + (90.0 * PER_DEGREE) as i64).max(0) as u64;
    let column = (column + (180.0 * PER_DEGREE) as i64).max(0) as u64;
    (row << 32) | column
}

/// Metres between two coordinates on a sphere (haversine).
pub(crate) fn metres(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (lat1, lat2) = (a.0.to_radians(), b.0.to_radians());
    let (dlat, dlon) = (lat2 - lat1, (b.1 - a.1).to_radians());
    let h = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * 6_371_000.0 * h.sqrt().asin()
}

/// The addresses nearest to a point, the nearest first, each with its distance in metres.
pub(crate) fn reverse(store: &impl Store, lat: f64, lon: f64, options: &Reverse) -> Vec<Hit> {
    let (row, column) = cell_at(lat, lon);
    // A cell's shorter side, in metres: every house of ring r + 1 is at least r of them away.
    let side = 111_320.0 / PER_DEGREE * lat.to_radians().cos().clamp(0.01, 1.0);
    let mut seen: HashSet<usize> = HashSet::new();
    // (metres, street, house number) of every house within the radius.
    let mut near: Vec<(f64, usize, usize)> = Vec::new();
    for ring in 0i64.. {
        let reach = ring as f64 * side;
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let enough = near.len() >= options.limit && near[options.limit - 1].0 <= (reach - side).max(0.0);
        if enough || reach - side > options.radius {
            break;
        }
        for (r, c) in ring_cells(row, column, ring) {
            for id in store.streets_in_cell(cell_key(r, c)) {
                if !seen.insert(id) {
                    continue;
                }
                for (at, (_, house)) in store.street(id).houses.iter().enumerate() {
                    let d = metres((lat, lon), (house.lat, house.lon));
                    if d <= options.radius {
                        near.push((d, id, at));
                    }
                }
            }
        }
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.truncate(options.limit);
    near.into_iter()
        .map(|(d, id, at)| {
            let street = store.street(id);
            let number = HouseNumbers::One(street.houses[at].0.clone());
            let mut hit = answer(&street, Some(&number), store);
            hit.score = 1.0;
            hit.distance = Some((d * 10.0).round() / 10.0);
            hit
        })
        .collect()
}

/// The named places nearest to a point, the nearest first, each with its distance in metres. One mapped as an area
/// counts from its middle, as everywhere in the index.
pub(crate) fn nearby(store: &impl Store, lat: f64, lon: f64, options: &Nearby) -> Vec<Hit> {
    let (row, column) = cell_at(lat, lon);
    let side = 111_320.0 / PER_DEGREE * lat.to_radians().cos().clamp(0.01, 1.0);
    let mut near: Vec<(f64, usize)> = Vec::new();
    for ring in 0i64.. {
        let reach = (ring - 1).max(0) as f64 * side;
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        if ring > 0 && (reach > options.radius || (near.len() >= options.limit && near[options.limit - 1].0 <= reach)) {
            break;
        }
        for (r, c) in ring_cells(row, column, ring) {
            for id in store.names_in_cell(cell_key(r, c)) {
                let named = store.named(id);
                let d = metres((lat, lon), (named.lat, named.lon));
                if d <= options.radius && options.wants(split_category(named.category).0) {
                    near.push((d, id));
                }
            }
        }
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    near.truncate(options.limit);
    near.into_iter()
        .map(|(d, id)| {
            let mut hit = crate::names::answer(&store.named(id), store);
            hit.score = 1.0;
            hit.distance = Some((d * 10.0).round() / 10.0);
            hit
        })
        .collect()
}

/// The cells of a square ring around a cell: the cell itself for ring 0.
pub(crate) fn ring_cells(row: i64, column: i64, ring: i64) -> Vec<(i64, i64)> {
    if ring == 0 {
        return vec![(row, column)];
    }
    let mut cells = Vec::with_capacity(8 * ring as usize);
    for c in column - ring..=column + ring {
        cells.push((row - ring, c));
        cells.push((row + ring, c));
    }
    for r in row - ring + 1..row + ring {
        cells.push((r, column - ring));
        cells.push((r, column + ring));
    }
    cells
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_and_rings() {
        assert_eq!(ring_cells(0, 0, 1).len(), 8);
        assert_eq!(ring_cells(5, 5, 2).len(), 16);
        assert!(cell(52.5, 13.4) < cell(52.51, 13.4), "north sorts after south");
        assert!(cell(52.5, 13.4) < cell(52.5, 13.41));
        assert_eq!(cell(-89.999, -179.999) >> 32, 0);
        assert!((metres((52.5, 13.4), (52.5, 13.4)) - 0.0).abs() < 1e-9);
        assert!((metres((52.0, 13.0), (53.0, 13.0)) - 111_195.0).abs() < 10.0);
    }
}
