// SPDX-License-Identifier: MIT
//! The functions of ABI 1.6 (birdokulo 0.3.1): whether the camera moves by itself, apart from labels fading.

use crate::{BirdokuloMap, get};

/// 1 while the camera moves by itself – a flight (`birdokulo_map_ease_to`, `_fit_bounds_animated`) or a fling –, else
/// 0; 0 for a null map. Unlike `birdokulo_map_is_animating` it stays 0 while only labels fade: the signal that the
/// camera stands still (to load data for the view, for instance). Direct moves (pan, zoom, set_view – a host's own
/// gestures) take effect at once and are the host's to know; `birdokulo_map_view_revision` counts them.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_is_moving(map: *mut BirdokuloMap) -> i32 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(0, |m| i32::from(m.map.is_moving()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_maps() {
        // SAFETY: null maps are allowed and ignored.
        assert_eq!(unsafe { birdokulo_map_is_moving(std::ptr::null_mut()) }, 0);
    }
}
