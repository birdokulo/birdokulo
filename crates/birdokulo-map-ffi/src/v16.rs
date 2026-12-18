// SPDX-License-Identifier: MIT
//! The functions of ABI 1.6 (birdokulo 0.3.1): whether the camera moves by itself, apart from labels fading; on
//! Android a `Surface`'s window from any host's JNI code, without the class `org.birdokulo.sdk.BirdokuloNative`.

use std::ffi::c_void;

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

/// Android: the `ANativeWindow *` of an `android.view.Surface`, with a reference of its own – the handle that
/// `birdokulo_map_new_for_surface` and `birdokulo_map_set_surface` take as kind 4 –; null if `env` or `surface` is
/// null or the surface has no window. The same as the JNI function `BirdokuloNative.windowFromSurface` (since
/// 0.2.4), but callable from a host's own JNI code (any class name) or through FFI where the host holds a `JNIEnv`.
/// Release the window with `birdokulo_map_android_release_window` once no map draws into it (after
/// `birdokulo_map_free`, or after `birdokulo_map_set_surface` gave the map another one or none). Other platforms:
/// always null.
///
/// # Safety
/// `env` is the calling thread's `JNIEnv *`, `surface` a live (local or global) JNI reference to an
/// `android.view.Surface`, or either is null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_android_window_from_surface(
    env: *mut c_void,
    surface: *mut c_void,
) -> *mut c_void {
    if env.is_null() || surface.is_null() {
        return std::ptr::null_mut();
    }
    #[cfg(target_os = "android")]
    {
        // SAFETY: a JNIEnv and a Surface reference (see above), as the NDK function takes them; it acquires a reference.
        unsafe { crate::android::ANativeWindow_fromSurface(env, surface) }
    }
    #[cfg(not(target_os = "android"))]
    std::ptr::null_mut()
}

/// Gives back the reference `birdokulo_map_android_window_from_surface` took. Null is ignored; so is everything on
/// other platforms.
///
/// # Safety
/// `window` is null or from `birdokulo_map_android_window_from_surface`, released once, and no map draws into it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_android_release_window(window: *mut c_void) {
    #[cfg(target_os = "android")]
    if !window.is_null() {
        // SAFETY: a window from ANativeWindow_fromSurface, released once (see above).
        unsafe { crate::android::ANativeWindow_release(window) }
    }
    #[cfg(not(target_os = "android"))]
    let _ = window;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_maps() {
        // SAFETY: null maps are allowed and ignored.
        assert_eq!(unsafe { birdokulo_map_is_moving(std::ptr::null_mut()) }, 0);
    }

    #[test]
    fn no_window_without_a_surface() {
        let some = std::ptr::NonNull::<u8>::dangling().as_ptr().cast::<c_void>();
        // SAFETY: null arguments are refused before anything is read; elsewhere than Android nothing is read at all.
        unsafe {
            assert!(birdokulo_map_android_window_from_surface(std::ptr::null_mut(), some).is_null());
            assert!(birdokulo_map_android_window_from_surface(some, std::ptr::null_mut()).is_null());
            #[cfg(not(target_os = "android"))]
            assert!(birdokulo_map_android_window_from_surface(some, some).is_null());
            birdokulo_map_android_release_window(std::ptr::null_mut());
        }
    }
}
