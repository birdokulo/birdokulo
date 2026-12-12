// SPDX-License-Identifier: AGPL-3.0-or-later
//! The sea as an area, assembled from the extract's `natural=coastline` ways (`docs/map.md`, "Sea").
//!
//! OpenStreetMap draws the coast as ways with the land on their left. Joined end to start they form closed rings –
//! islands (anticlockwise on the map: land inside) and, rarely, water enclosed by land (clockwise) – and open chains
//! that the extract cut at its edge. The sea is the box of the data less the land: each open chain, walked backwards
//! (sea on its left), is continued from its end straight to the nearest edge of the box, along the box anticlockwise
//! to the next place where a chain comes in from the box, and along that chain, until the ring closes. Islands
//! become holes of the sea polygon around them.
//!
//! An extract is cut along a polygon, not along its box, so the straight pieces from a chain's end to the box and
//! the stretches along the box are a guess: beyond the extract's edge, land can come out as sea and sea as land.
//! Inside the extract the coast is exact.

use std::collections::HashMap;

use crate::geom::{P, Rect, point_in_ring, ring_area};

/// What [`assemble`] did, for the log.
#[derive(Debug, Default, Clone, Copy)]
pub struct Stats {
    pub ways: usize,
    pub islands: usize,
    pub enclosed_water: usize,
    pub open_chains: usize,
    pub polygons: usize,
    /// Chain ends that did not pair up with a chain coming in at the next place along the box.
    pub inconsistent: usize,
    /// Gaps between chains bridged (pieces of the coast the extract left out).
    pub gaps_bridged: usize,
    pub holes_outside: usize,
    /// Open ends further than [`MAX_CUT`] from the box's edge: the extract cut the coast inside its box (along its
    /// polygon), so the way from there to the edge is a guess.
    pub inner_cuts: usize,
}

impl Stats {
    /// Whether the open ends pair up along the box (each chain's way out to the edge meets the next chain's way
    /// in). If not, the sea polygons cross themselves or each other and would be drawn wrongly. Ends cut inside the
    /// box ([`Stats::inner_cuts`]) are allowed: a cut box rarely matches the data's bounds exactly, and a cut at a
    /// border in a fjord gives a short guess only.
    pub fn sound(&self) -> bool {
        self.inconsistent == 0
    }
}

/// How far (world units, about 5 km at 50° N) an open end may lie from the box's edge.
pub const MAX_CUT: f64 = 5.0 / 40_075.0 / 0.64;

/// Joins coastline ways (positions, land on the left) end to start: closed rings and open chains, each in the
/// direction of its ways. Ends match when their positions are equal (the same node gives the same position). A way
/// that would have to be turned round to fit is not turned (that would put the land on the wrong side); it starts a
/// chain of its own.
pub fn join_directed(ways: Vec<Vec<P>>) -> (Vec<Vec<P>>, Vec<Vec<P>>) {
    let key = |p: &P| (p[0].to_bits(), p[1].to_bits());
    let ways: Vec<Vec<P>> = ways.into_iter().filter(|w| w.len() >= 2).collect();
    let mut by_start: HashMap<(u64, u64), Vec<usize>> = HashMap::new();
    let mut by_end: HashMap<(u64, u64), Vec<usize>> = HashMap::new();
    for (i, w) in ways.iter().enumerate() {
        by_start.entry(key(&w[0])).or_default().push(i);
        by_end.entry(key(w.last().unwrap())).or_default().push(i);
    }
    let mut used = vec![false; ways.len()];
    let (mut rings, mut chains) = (Vec::new(), Vec::new());
    for start in 0..ways.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let mut line = ways[start].clone();
        // Forwards: a way that starts where the line ends.
        while line.first() != line.last() {
            let end = key(line.last().unwrap());
            let Some(&next) = by_start.get(&end).and_then(|c| c.iter().find(|i| !used[**i])) else { break };
            used[next] = true;
            line.extend_from_slice(&ways[next][1..]);
        }
        // Backwards: a way that ends where the line starts.
        while line.first() != line.last() {
            let first = key(&line[0]);
            let Some(&prev) = by_end.get(&first).and_then(|c| c.iter().find(|i| !used[**i])) else { break };
            used[prev] = true;
            let mut joined = ways[prev].clone();
            joined.extend_from_slice(&line[1..]);
            line = joined;
        }
        if line.len() >= 4 && line.first() == line.last() {
            rings.push(line);
        } else {
            chains.push(line);
        }
    }
    (rings, chains)
}

/// Position along the box's edge, anticlockwise on the map from its south-west corner: the bottom edge eastwards,
/// the right edge northwards, the top edge westwards, the left edge southwards. World coordinates, y down.
fn perimeter(b: &Rect, p: P) -> f64 {
    let (w, h) = (b.x1 - b.x0, b.y1 - b.y0);
    if p[1] >= b.y1 {
        p[0] - b.x0
    } else if p[0] >= b.x1 {
        w + (b.y1 - p[1])
    } else if p[1] <= b.y0 {
        w + h + (b.x1 - p[0])
    } else {
        2.0 * w + h + (p[1] - b.y0)
    }
}

/// The point on the box's edge nearest to `p` (inside the box).
fn to_edge(b: &Rect, p: P) -> P {
    let p = [p[0].clamp(b.x0, b.x1), p[1].clamp(b.y0, b.y1)];
    let d = [p[0] - b.x0, b.x1 - p[0], p[1] - b.y0, b.y1 - p[1]];
    let nearest = (0..4).min_by(|i, j| d[*i].total_cmp(&d[*j])).unwrap();
    match nearest {
        0 => [b.x0, p[1]],
        1 => [b.x1, p[1]],
        2 => [p[0], b.y0],
        _ => [p[0], b.y1],
    }
}

/// The box's corners passed when walking anticlockwise along its edge from position `from` to `to`.
fn corners_between(b: &Rect, from: f64, to: f64) -> Vec<P> {
    let (w, h) = (b.x1 - b.x0, b.y1 - b.y0);
    let total = 2.0 * (w + h);
    let corners = [(w, [b.x1, b.y1]), (w + h, [b.x1, b.y0]), (2.0 * w + h, [b.x0, b.y0]), (0.0, [b.x0, b.y1])];
    let span = (to - from).rem_euclid(total);
    let mut out: Vec<(f64, P)> = corners
        .iter()
        .filter_map(|(t, p)| {
            let d = (t - from).rem_euclid(total);
            (d > 0.0 && d < span).then_some((d, *p))
        })
        .collect();
    out.sort_by(|a, c| a.0.total_cmp(&c.0));
    out.into_iter().map(|(_, p)| p).collect()
}

/// The largest gap between the end of a chain and the start of the next that is bridged, in world units (about
/// 2 km at 50° N): an extract cut along a winding polygon leaves out short pieces of the coast.
const MAX_GAP: f64 = 2.0 / 40_075.0 / 0.64;

/// Bridges gaps where a chain ends near the start of another (or its own) and further from the box's edge than
/// from that start: the extract left out a piece of the coast between them. The shortest gaps first. Returns the
/// chains that closed into rings, and the rest.
fn close_gaps(mut chains: Vec<Vec<P>>, b: &Rect, stats: &mut Stats) -> (Vec<Vec<P>>, Vec<Vec<P>>) {
    let dist = |p: P, q: P| (p[0] - q[0]).hypot(p[1] - q[1]);
    let edge = |p: P| dist(p, to_edge(b, p));
    let mut gaps: Vec<(f64, usize, usize)> = Vec::new();
    for (i, c) in chains.iter().enumerate() {
        let end = *c.last().unwrap();
        for (j, d) in chains.iter().enumerate() {
            let gap = dist(end, d[0]);
            if gap < MAX_GAP && gap < edge(end) {
                gaps.push((gap, i, j));
            }
        }
    }
    gaps.sort_by(|a, c| a.0.total_cmp(&c.0));
    // Union of chains: `next[i]` is the chain that follows i.
    let mut next: Vec<Option<usize>> = vec![None; chains.len()];
    let mut has_prev = vec![false; chains.len()];
    for (_, i, j) in gaps {
        if next[i].is_some() || has_prev[j] {
            continue;
        }
        next[i] = Some(j);
        has_prev[j] = true;
        stats.gaps_bridged += 1;
    }
    let (mut rings, mut out) = (Vec::new(), Vec::new());
    let mut used = vec![false; chains.len()];
    // Start at chains without a predecessor; what is left are cycles.
    let starts: Vec<usize> = (0..chains.len()).filter(|i| !has_prev[*i]).chain(0..chains.len()).collect();
    for start in starts {
        if used[start] {
            continue;
        }
        let mut line: Vec<P> = Vec::new();
        let mut i = start;
        let cycle = loop {
            used[i] = true;
            line.append(&mut chains[i]);
            match next[i] {
                Some(j) if j == start => break true,
                Some(j) if !used[j] => i = j,
                _ => break false,
            }
        };
        if cycle {
            line.push(line[0]);
            rings.push(line);
        } else {
            out.push(line);
        }
    }
    (rings, out)
}

/// Sea polygons (outer ring, then holes; world coordinates) from coastline rings and open chains (positions, land
/// on the left), inside the box `b`. Clockwise closed rings – water enclosed by land – come back as polygons of
/// their own.
pub fn assemble(mut rings: Vec<Vec<P>>, chains: Vec<Vec<P>>, b: Rect, stats: &mut Stats) -> Vec<Vec<Vec<P>>> {
    let total = 2.0 * ((b.x1 - b.x0) + (b.y1 - b.y0));
    let chains: Vec<Vec<P>> = chains.into_iter().filter(|c| c.len() >= 2).collect();
    let (closed, chains) = close_gaps(chains, &b, stats);
    rings.extend(closed);
    stats.open_chains = chains.len();
    let off_edge = |p: P| (p[0] - to_edge(&b, p)[0]).hypot(p[1] - to_edge(&b, p)[1]) > MAX_CUT;
    stats.inner_cuts =
        chains.iter().map(|c| usize::from(off_edge(c[0])) + usize::from(off_edge(*c.last().unwrap()))).sum();
    // Walked backwards, a chain enters at its last point and leaves at its first.
    let enter: Vec<f64> = chains.iter().map(|c| perimeter(&b, to_edge(&b, *c.last().unwrap()))).collect();
    let leave: Vec<f64> = chains.iter().map(|c| perimeter(&b, to_edge(&b, c[0]))).collect();
    let mut polygons: Vec<Vec<Vec<P>>> = Vec::new();
    let mut used = vec![false; chains.len()];
    for first in 0..chains.len() {
        if used[first] {
            continue;
        }
        let mut ring: Vec<P> = Vec::new();
        let mut i = first;
        loop {
            used[i] = true;
            ring.extend(chains[i].iter().rev());
            ring.push(to_edge(&b, chains[i][0]));
            // The next chain coming in, anticlockwise along the box.
            let next = (0..chains.len())
                .min_by(|a, c| {
                    let da = (enter[*a] - leave[i]).rem_euclid(total);
                    let dc = (enter[*c] - leave[i]).rem_euclid(total);
                    da.total_cmp(&dc)
                })
                .unwrap();
            // Is a chain leaving in between? Then the ends do not alternate as they should.
            let gap = (enter[next] - leave[i]).rem_euclid(total);
            if (0..chains.len()).any(|k| k != i && (leave[k] - leave[i]).rem_euclid(total) < gap) {
                stats.inconsistent += 1;
            }
            ring.extend(corners_between(&b, leave[i], enter[next]));
            ring.push(to_edge(&b, *chains[next].last().unwrap()));
            if used[next] {
                if next != first {
                    stats.inconsistent += 1;
                }
                break;
            }
            i = next;
        }
        ring.dedup();
        if ring.len() >= 3 {
            polygons.push(vec![ring]);
        }
    }
    let (mut islands, mut water) = (Vec::new(), Vec::new());
    for ring in rings.into_iter().filter(|r| r.len() >= 4) {
        // Land on the left: anticlockwise on the map (negative area in y-down coordinates) means land inside.
        if ring_area(&ring) < 0.0 { islands.push(ring) } else { water.push(ring) }
    }
    stats.islands = islands.len();
    stats.enclosed_water = water.len();
    if chains.is_empty() && !islands.is_empty() {
        // Only islands: the sea around them fills the box.
        polygons.push(vec![vec![[b.x0, b.y1], [b.x1, b.y1], [b.x1, b.y0], [b.x0, b.y0]]]);
    }
    // Smallest polygons first, so that an island goes to the innermost sea around it.
    polygons.sort_by(|a, c| ring_area(&a[0]).abs().total_cmp(&ring_area(&c[0]).abs()));
    for island in islands {
        match polygons.iter_mut().find(|p| point_in_ring(island[0], &p[0])) {
            Some(p) => p.push(island),
            None => stats.holes_outside += 1,
        }
    }
    polygons.extend(water.into_iter().map(|r| vec![r]));
    stats.polygons = polygons.len();
    polygons
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::ring_area;

    fn area(polygons: &[Vec<Vec<P>>]) -> f64 {
        polygons.iter().map(|p| ring_area(&p[0]).abs() - p[1..].iter().map(|h| ring_area(h).abs()).sum::<f64>()).sum()
    }

    const BOX: Rect = Rect { x0: 0.0, y0: 0.0, x1: 10.0, y1: 10.0 };

    #[test]
    fn joins_in_the_direction_of_the_ways() {
        let p = |i: i32| [f64::from(i), 0.5 * f64::from(i * i)];
        let w = |ids: &[i32]| ids.iter().map(|i| p(*i)).collect::<Vec<P>>();
        let (rings, chains) = join_directed(vec![w(&[3, 4]), w(&[1, 2, 3]), w(&[4, 5, 1]), w(&[7, 8]), w(&[9, 8])]);
        assert_eq!(rings, vec![w(&[3, 4, 5, 1, 2, 3])]);
        // 9 → 8 does not fit 7 → 8 without turning one round.
        assert_eq!(chains.len(), 2);
    }

    #[test]
    fn sea_north_of_a_coast() {
        // A coast across the box at y = 4 (y down: the sea is north, above it). Land on the left: walking west.
        let coast = vec![[10.0, 4.0], [5.0, 5.0], [0.0, 4.0]];
        let mut stats = Stats::default();
        let sea = assemble(Vec::new(), vec![coast], BOX, &mut stats);
        assert_eq!((sea.len(), stats.inconsistent), (1, 0));
        assert!(stats.sound());
        // Above the coast: 10 × 4 plus the triangle down to y = 5.
        assert!((area(&sea) - 45.0).abs() < 1e-9, "{}", area(&sea));
        // The other way round, the sea is south.
        let mut stats = Stats::default();
        let sea = assemble(Vec::new(), vec![vec![[0.0, 4.0], [5.0, 5.0], [10.0, 4.0]]], BOX, &mut stats);
        assert!((area(&sea) - 55.0).abs() < 1e-9, "{}", area(&sea));
    }

    #[test]
    fn a_bay_with_an_island() {
        // The sea comes in from the north between x = 3 and x = 7, down to y = 6; the coast is cut at the top edge
        // (the chain ends at y = 0.5, a little inside the box). An island lies in the bay.
        let coast = vec![[7.0, 0.5], [7.0, 6.0], [3.0, 6.0], [3.0, 0.5]];
        let island = vec![[4.0, 2.0], [4.0, 3.0], [5.0, 3.0], [5.0, 2.0], [4.0, 2.0]];
        assert!(ring_area(&island) < 0.0);
        let mut stats = Stats::default();
        let sea = assemble(vec![island], vec![coast], BOX, &mut stats);
        assert_eq!((sea.len(), sea[0].len(), stats.islands, stats.inconsistent), (1, 2, 1, 0));
        assert!((area(&sea) - (4.0 * 6.0 - 1.0)).abs() < 1e-9, "{}", area(&sea));
    }

    #[test]
    fn two_coasts_and_corners() {
        // The sea in the north-east corner (coast from the top edge to the right edge) and in the south-west corner.
        let ne = vec![[10.0, 4.0], [6.0, 4.0], [6.0, 0.0]];
        let sw = vec![[0.0, 6.0], [4.0, 6.0], [4.0, 10.0]];
        let mut stats = Stats::default();
        let sea = assemble(Vec::new(), vec![ne, sw], BOX, &mut stats);
        assert_eq!((sea.len(), stats.inconsistent), (2, 0));
        assert!((area(&sea) - 32.0).abs() < 1e-9, "{}", area(&sea));
    }

    #[test]
    fn gaps_are_bridged() {
        // The coast of the first test, with a piece missing in the middle (far from the box's edge).
        let a = vec![[10.0, 4.0], [5.0, 5.0]];
        let c = vec![[5.0 - MAX_GAP / 2.0, 5.0], [0.0, 4.0]];
        let mut stats = Stats::default();
        let sea = assemble(Vec::new(), vec![c, a], BOX, &mut stats);
        assert_eq!((sea.len(), stats.gaps_bridged, stats.inconsistent), (1, 1, 0));
        assert!((area(&sea) - 45.0).abs() < 1e-3, "{}", area(&sea));
    }

    #[test]
    fn only_islands() {
        let island = vec![[4.0, 2.0], [4.0, 3.0], [5.0, 3.0], [5.0, 2.0], [4.0, 2.0]];
        let lagoon: Vec<P> = island.iter().rev().map(|p| [p[0] + 3.0, p[1] + 3.0]).collect();
        let mut stats = Stats::default();
        let sea = assemble(vec![island, lagoon], Vec::new(), BOX, &mut stats);
        assert_eq!((stats.islands, stats.enclosed_water), (1, 1));
        assert!((area(&sea) - (100.0 - 1.0 + 1.0)).abs() < 1e-9, "{}", area(&sea));
    }
}
