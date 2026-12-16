// SPDX-License-Identifier: MIT
//! What a tile set says about itself (`meta.json`, written by `birdokulo-map-prep build`): format version, zoom,
//! bounds, the date of its data and the sources it holds. Hosts fetch the file; the engine reads it
//! ([`Map::set_meta`]), so every host reads it the same way.

use birdokulo_map_format::Source;

#[cfg(feature = "gpu")]
use crate::Map;
use crate::json::{self, Value};

/// The parts of `meta.json` a client uses; everything else in the file is ignored.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TileSetMeta {
    /// The tile format version.
    pub version: Option<u16>,
    pub max_zoom: Option<u8>,
    /// West, south, east, north in degrees.
    pub bounds: Option<[f64; 4]>,
    /// When the data was taken: the OpenStreetMap extract's replication timestamp (ISO 8601, UTC), as the
    /// preparation found it; none for extracts without one.
    pub data_date: Option<String>,
    /// Ids of the sources the tile set holds ([`birdokulo_map_format::source`]), OpenStreetMap first.
    pub sources: Vec<String>,
    /// Which part of a split map the set is (0.2.2): `base`, `3d` (an add-on, [`Map::add_addon`]) or `full`;
    /// none for sets of earlier preparations.
    pub layer: Option<String>,
}

/// `meta.json` is small (a few KiB); more is refused.
const MAX_LEN: usize = 1 << 20;

impl TileSetMeta {
    /// Reads `meta.json` (untrusted: no panics; a key of the wrong type is an error naming it).
    pub fn from_json(text: &str) -> Result<TileSetMeta, String> {
        if text.len() > MAX_LEN {
            return Err(format!("meta.json longer than {} KiB", MAX_LEN / 1024));
        }
        let root = json::parse(text).map_err(|e| format!("meta.json: JSON syntax error at {e}"))?;
        let Value::Object(members) = root else { return Err("meta.json: expected an object".into()) };
        let get = |key: &str| members.iter().find(|(k, _)| k == key).map(|(_, v)| v);
        let bad = |key: &str, what: &str| format!("meta.json: {key}: expected {what}");
        let mut meta = TileSetMeta::default();
        if let Some(v) = get("version") {
            match v {
                Value::Number(n) if (0.0..=65535.0).contains(n) && n.fract() == 0.0 => meta.version = Some(*n as u16),
                _ => return Err(bad("version", "a whole number")),
            }
        }
        if let Some(v) = get("maxzoom") {
            match v {
                Value::Number(n) if (0.0..=24.0).contains(n) && n.fract() == 0.0 => meta.max_zoom = Some(*n as u8),
                _ => return Err(bad("maxzoom", "a zoom level 0 to 24")),
            }
        }
        if let Some(v) = get("bounds") {
            let numbers: Option<Vec<f64>> = match v {
                Value::Array(a) if a.len() == 4 => a
                    .iter()
                    .map(|x| match x {
                        Value::Number(n) if n.is_finite() => Some(*n),
                        _ => None,
                    })
                    .collect(),
                _ => None,
            };
            match numbers {
                Some(b) if b[0] <= b[2] && b[1] <= b[3] => meta.bounds = Some([b[0], b[1], b[2], b[3]]),
                _ => return Err(bad("bounds", "[west, south, east, north] in degrees")),
            }
        }
        match get("data_date") {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) => meta.data_date = Some(s.clone()),
            Some(_) => return Err(bad("data_date", "a string")),
        }
        match get("layer") {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) => meta.layer = Some(s.clone()),
            Some(_) => return Err(bad("layer", "a string")),
        }
        if let Some(v) = get("sources") {
            let Value::Array(list) = v else { return Err(bad("sources", "an array")) };
            for item in list {
                match item {
                    Value::Object(m) => match m.iter().find(|(k, _)| k == "id").map(|(_, v)| v) {
                        Some(Value::String(id)) => meta.sources.push(id.clone()),
                        _ => return Err(bad("sources[].id", "a string")),
                    },
                    _ => return Err(bad("sources", "objects with an id")),
                }
            }
        }
        Ok(meta)
    }

    /// The sources of [`TileSetMeta::sources`] as data: each id with what this engine knows of it (none for an id
    /// of a newer preparation).
    pub fn source_info(&self) -> Vec<(&str, Option<&'static Source>)> {
        self.sources.iter().map(|id| (id.as_str(), birdokulo_map_format::source(id))).collect()
    }
}

#[cfg(feature = "gpu")]
impl Map {
    /// Reads the tile set's `meta.json`: limits tile requests to its bounds and keeps its date and sources
    /// ([`Map::meta`]). An invalid file changes nothing; the error says why.
    pub fn set_meta(&mut self, json: &str) -> Result<&TileSetMeta, String> {
        let meta = TileSetMeta::from_json(json)?;
        if meta.layer.as_deref() == Some("3d") {
            return Err("meta.json: a 3D add-on (layer \"3d\") goes to add_addon, over a base".into());
        }
        if let Some([w, s, e, n]) = meta.bounds {
            self.set_bounds(w, s, e, n);
        }
        self.state.dirty = true;
        Ok(self.meta.insert(meta))
    }

    /// What the last [`Map::set_meta`] read.
    pub fn meta(&self) -> Option<&TileSetMeta> {
        self.meta.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_meta() {
        let new = r#"{"format": "birdokulo-map-tiles", "version": 8, "maxzoom": 14,
            "bounds": [5.86, 47.27, 15.04, 55.06], "data_date": "2026-12-09T21:14:02Z",
            "sources": [{"id": "osm", "licence": "ODbL-1.0"}, {"id": "terrain-bkg-dgm200"}], "zooms": [{"z": 0}]}"#;
        let m = TileSetMeta::from_json(new).unwrap();
        assert_eq!((m.version, m.max_zoom), (Some(8), Some(14)));
        assert_eq!(m.bounds, Some([5.86, 47.27, 15.04, 55.06]));
        assert_eq!(m.data_date.as_deref(), Some("2026-12-09T21:14:02Z"));
        assert_eq!(m.sources, ["osm", "terrain-bkg-dgm200"]);
        assert_eq!(m.source_info()[1].1.map(|s| s.licence), Some("DL-DE-BY-2.0"));
        for (bad, msg) in [
            ("[]", "expected an object"),
            (r#"{"bounds": [1, 2, 0, 3]}"#, "bounds"),
            (r#"{"maxzoom": 1.5}"#, "maxzoom"),
            (r#"{"sources": [{"id": 1}]}"#, "sources[].id"),
            (r#"{"sources": ["Terrain: © GeoBasis-DE / BKG"]}"#, "sources"),
            (r#"{"data_date": 5}"#, "data_date"),
        ] {
            assert!(TileSetMeta::from_json(bad).unwrap_err().contains(msg), "{bad}");
        }
        let unknown = TileSetMeta { sources: vec!["x".into()], ..TileSetMeta::default() };
        assert_eq!(unknown.source_info(), [("x", None)]);
    }
}
