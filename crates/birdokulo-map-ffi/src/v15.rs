// SPDX-License-Identifier: MIT
//! The functions of ABI 1.5 (birdokulo 0.2.6): labels that fade in and out across frames (`docs/map.md`, "Labels").

use crate::{BirdokuloMap, get};

/// Labels fade in when they are placed and out when they are not any more, over `ms` milliseconds (0: at once, as
/// before 1.5; the default is 200) – since birdokulo 0.3.0 the host's labels (`birdokulo_map_layer_set_labels`) and
/// the marker too. While labels fade the map counts as animating (`birdokulo_map_is_animating`,
/// `birdokulo_map_needs_redraw`); time passes with the frames, or with `birdokulo_map_tick` where the host ticks. A
/// jump (`birdokulo_map_set_view`, `_fit_bounds`, a resize, `_set_2d`) shows the labels at once. Returns the
/// duration in effect (clamped to 0 to 10 000; not a number: 0); -1 for a null map.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_set_label_fade(map: *mut BirdokuloMap, ms: f64) -> f64 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(-1.0, |m| {
        m.map.set_label_fade(ms);
        m.map.label_fade()
    })
}

/// The duration labels fade over (milliseconds; 0: they do not fade); -1 for a null map.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_label_fade(map: *mut BirdokuloMap) -> f64 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(-1.0, |m| m.map.label_fade())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_maps() {
        // SAFETY: null maps are allowed and ignored.
        unsafe {
            assert_eq!(birdokulo_map_set_label_fade(std::ptr::null_mut(), 100.0), -1.0);
            assert_eq!(birdokulo_map_label_fade(std::ptr::null_mut()), -1.0);
        }
    }
}
