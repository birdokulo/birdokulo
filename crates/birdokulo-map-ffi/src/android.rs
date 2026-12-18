// SPDX-License-Identifier: MIT
//! Android only: the JNI functions the Flutter package's Kotlin side calls to turn a `Surface` (of a Flutter
//! `SurfaceProducer`) into the `ANativeWindow *` that `birdokulo_map_new_for_surface` takes as kind 4, and to release
//! it again (`packages/flutter/android/`, class `org.birdokulo.sdk.BirdokuloNative`). Public since 0.2.4 beside the C
//! ABI and versioned with it (docs/stability.md): any Android host may declare that class and use them, without the
//! Flutter package (docs/map.md, "Android without the Flutter package"). Their names and signatures do not change
//! without the C ABI's major rising. Since 0.3.1 (ABI 1.6) the same as plain C functions, for hosts whose own JNI
//! code holds the `JNIEnv` (`birdokulo_map_android_window_from_surface`, `crate::v16`).

use std::ffi::c_void;

#[link(name = "android")]
unsafe extern "C" {
    pub(crate) fn ANativeWindow_fromSurface(env: *mut c_void, surface: *mut c_void) -> *mut c_void;
    pub(crate) fn ANativeWindow_release(window: *mut c_void);
}

/// `BirdokuloNative.windowFromSurface(surface: Surface): Long` – the window with a reference of its own (0 if there
/// is none); release it with `releaseWindow` once the map no longer draws into it.
///
/// # Safety
/// Called by the JVM: `env` is the thread's JNIEnv, `surface` a local reference to an `android.view.Surface`.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_org_birdokulo_sdk_BirdokuloNative_windowFromSurface(
    env: *mut c_void,
    _class: *mut c_void,
    surface: *mut c_void,
) -> i64 {
    if surface.is_null() {
        return 0;
    }
    // SAFETY: a JNIEnv and a Surface from the JVM, as the NDK function takes them; it acquires a reference.
    unsafe { ANativeWindow_fromSurface(env, surface) as i64 }
}

/// `BirdokuloNative.releaseWindow(window: Long)` – gives back the reference `windowFromSurface` took. 0 is ignored.
///
/// # Safety
/// `window` is 0 or from `windowFromSurface`, released once.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_org_birdokulo_sdk_BirdokuloNative_releaseWindow(
    _env: *mut c_void,
    _class: *mut c_void,
    window: i64,
) {
    if window != 0 {
        // SAFETY: a window from ANativeWindow_fromSurface, released once (see above).
        unsafe { ANativeWindow_release(window as *mut c_void) }
    }
}
