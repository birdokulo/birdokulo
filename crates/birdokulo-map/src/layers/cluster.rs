// SPDX-License-Identifier: MIT
//! Clusters of points per zoom level, built once when the points or the cluster settings change (greedy, as
//! supercluster does it): from the highest clustered level down, each point or cluster takes in its unclaimed
//! neighbours within the radius; the new cluster sits at their weighted centre. A cluster made at level `z` splits
//! into its parts at `z + 1` – its expansion zoom.

use std::collections::HashMap;

/// A point (a leaf: `created == LEAF`) or a cluster.
#[derive(Clone, Debug)]
pub struct Node {
    /// World coordinates (`0..1`).
    pub x: f64,
    pub y: f64,
    pub count: u32,
    /// The level the cluster was made at; `LEAF` for a point.
    pub created: u8,
    /// Its parts in `Index::children` (empty for a point).
    pub children: std::ops::Range<u32>,
}

pub const LEAF: u8 = u8::MAX;

#[derive(Clone, Debug, Default)]
pub struct Index {
    /// The points first (node `i` is feature `i`), then the clusters.
    pub nodes: Vec<Node>,
    pub children: Vec<u32>,
    /// Nodes shown at each level `0..=max_zoom`.
    pub levels: Vec<Vec<u32>>,
    pub leaves: u32,
}

impl Index {
    /// Clusters `points` (world coordinates) for levels `0..=max_zoom`, `radius` logical pixels.
    pub fn build(points: &[(f64, f64)], radius: f64, max_zoom: u8) -> Index {
        let mut nodes: Vec<Node> =
            points.iter().map(|&(x, y)| Node { x, y, count: 1, created: LEAF, children: 0..0 }).collect();
        let mut children: Vec<u32> = Vec::new();
        let mut levels: Vec<Vec<u32>> = vec![Vec::new(); max_zoom as usize + 1];
        let mut current: Vec<u32> = (0..points.len() as u32).collect();
        for z in (0..=max_zoom).rev() {
            let r = radius / (256.0 * (z as f64).exp2());
            let cell = |x: f64, y: f64| ((x / r).floor() as i64, (y / r).floor() as i64);
            let mut grid: HashMap<(i64, i64), Vec<u32>> = HashMap::with_capacity(current.len());
            for (k, n) in current.iter().enumerate() {
                let node = &nodes[*n as usize];
                grid.entry(cell(node.x, node.y)).or_default().push(k as u32);
            }
            let mut taken = vec![false; current.len()];
            let mut next: Vec<u32> = Vec::with_capacity(current.len());
            let mut near: Vec<u32> = Vec::new();
            for k in 0..current.len() {
                if taken[k] {
                    continue;
                }
                taken[k] = true;
                let n = current[k];
                let (x, y) = (nodes[n as usize].x, nodes[n as usize].y);
                let (cx, cy) = cell(x, y);
                near.clear();
                for gx in cx - 1..=cx + 1 {
                    for gy in cy - 1..=cy + 1 {
                        let Some(list) = grid.get(&(gx, gy)) else { continue };
                        for &j in list {
                            let o = &nodes[current[j as usize] as usize];
                            if !taken[j as usize] && (o.x - x).powi(2) + (o.y - y).powi(2) <= r * r {
                                near.push(j);
                            }
                        }
                    }
                }
                if near.is_empty() {
                    next.push(n);
                    continue;
                }
                let first = children.len() as u32;
                children.push(n);
                let (mut sx, mut sy, mut count) = {
                    let a = &nodes[n as usize];
                    (a.x * a.count as f64, a.y * a.count as f64, a.count)
                };
                for &j in &near {
                    taken[j as usize] = true;
                    let o = &nodes[current[j as usize] as usize];
                    sx += o.x * o.count as f64;
                    sy += o.y * o.count as f64;
                    count += o.count;
                    children.push(current[j as usize]);
                }
                nodes.push(Node {
                    x: sx / count as f64,
                    y: sy / count as f64,
                    count,
                    created: z,
                    children: first..children.len() as u32,
                });
                next.push(nodes.len() as u32 - 1);
            }
            levels[z as usize] = next.clone();
            current = next;
        }
        Index { nodes, children, levels, leaves: points.len() as u32 }
    }

    /// The nodes shown at `zoom`, or none above the highest clustered level (every point shown).
    pub fn level(&self, zoom: f64) -> Option<&[u32]> {
        let z = zoom.floor().max(0.0) as usize;
        self.levels.get(z).map(|v| v.as_slice())
    }

    /// The zoom level at which a cluster splits into its parts; none for a point.
    pub fn expansion_zoom(&self, node: u32) -> Option<u8> {
        self.nodes.get(node as usize).filter(|n| n.created != LEAF).map(|n| n.created + 1)
    }

    /// Up to `limit` points (feature indices) of a node.
    pub fn leaves(&self, node: u32, limit: usize) -> Vec<u32> {
        let mut out = Vec::new();
        let mut stack = vec![node];
        while let Some(n) = stack.pop() {
            if out.len() >= limit {
                break;
            }
            if n < self.leaves {
                out.push(n);
            } else if let Some(node) = self.nodes.get(n as usize) {
                stack.extend(self.children[node.children.start as usize..node.children.end as usize].iter().rev());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clusters_split_at_their_expansion_zoom() {
        // Two pairs of points: each pair 1/2^20 apart, the pairs 1/2^12 apart.
        let d = 1.0 / (1u64 << 20) as f64;
        let e = 1.0 / (1u64 << 12) as f64;
        let points = [(0.5, 0.5), (0.5 + d, 0.5), (0.5 + e, 0.5), (0.5 + e + d, 0.5)];
        let index = Index::build(&points, 40.0, 16);
        let top = index.level(0.0).unwrap();
        assert_eq!(top.len(), 1);
        assert_eq!(index.nodes[top[0] as usize].count, 4);
        let z = index.expansion_zoom(top[0]).unwrap();
        assert_eq!(index.level(z as f64).unwrap().len(), 2);
        assert_eq!(index.level(z as f64 - 1.0).unwrap().len(), 1);
        let mut leaves = index.leaves(top[0], 10);
        leaves.sort();
        assert_eq!(leaves, [0, 1, 2, 3]);
        assert_eq!(index.leaves(top[0], 3).len(), 3);
        assert!(index.level(17.0).is_none());
        assert_eq!(index.expansion_zoom(0), None);
        // 16: the pairs are still within 40 px of each other (1/2^20 at z16 is 16 px).
        assert_eq!(index.level(16.0).unwrap().len(), 2);
    }
}
