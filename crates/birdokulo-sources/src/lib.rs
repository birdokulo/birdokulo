// SPDX-License-Identifier: AGPL-3.0-or-later
//! The source modules of birdokulo (spec § 7.2): each reads one kind of source into the intermediate format. Official
//! data and OpenStreetMap stay separate layers; every address names its source.

pub mod geo;
pub mod gml;
pub mod hk;
mod kilometres;
pub mod osm;
pub mod pbf;
pub mod shape;
pub mod utm;
