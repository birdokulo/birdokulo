// SPDX-License-Identifier: AGPL-3.0-or-later
//! The domain of birdokulo, without I/O: normalisation, house numbers, the query parser, the intermediate format, the
//! index with forward geocoding, and the index file as bytes. The specification is `docs/spec.md`; section numbers refer to it.

pub mod attribution;
pub mod frozen;
pub mod geo;
pub mod housenumber;
pub mod index;
pub mod intermediate;
pub mod layers;
pub(crate) mod names;
pub mod normalize;
pub mod query;
pub mod region;
pub mod reverse;
pub(crate) mod typos;

pub use frozen::{Frozen, FrozenError};
pub use geo::{Geo, GeoError};
pub use housenumber::{HouseNumber, HouseNumbers};
pub use index::{
    Bbox, Coverage, Geocoder, Hit, HouseRange, Index, Meta, Nearby, Options, Quality, Query, Record, Reverse,
    StateCoverage, Structured,
};
pub use layers::{Layer, Layers};
pub use names::FORMER_NAME;
