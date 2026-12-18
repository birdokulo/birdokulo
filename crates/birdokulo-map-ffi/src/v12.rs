// SPDX-License-Identifier: MIT
//! The functions of ABI 1.2 (birdokulo 0.2.1): several maps on one device (contexts), drawing into a surface the
//! host owns instead of handing out RGBA, gestures and animated flights, cache and memory limits, screenshots as
//! PNG, and labels hidden behind buildings and hills (`docs/map.md`, "Embedding").

use std::ffi::{CString, c_char, c_void};
use std::ptr::NonNull;

use birdokulo_map::offscreen::{FORMAT, Offscreen};
use birdokulo_map::wgpu;
use birdokulo_map::wgpu::rwh;
use birdokulo_map::{CameraTarget, Limits, Map, MapContext, MapError};

use crate::{BirdokuloMap, LAST_ERROR, c_string, get};

/// A GPU device several maps share (`birdokulo_map_context_new`).
#[derive(Debug)]
pub struct BirdokuloContext {
    pub(crate) context: MapContext,
    adapter: CString,
}

/// Hands a context to the host.
pub(crate) fn context(context: MapContext) -> *mut BirdokuloContext {
    let adapter = c_string(&context.adapter_name());
    Box::into_raw(Box::new(BirdokuloContext { context, adapter }))
}

/// A surface the host owns, and how it is configured.
#[derive(Debug)]
pub(crate) struct SurfaceTarget {
    /// None while the host has taken the surface away (`birdokulo_map_set_surface` with a null handle, ABI 1.4).
    pub(crate) surface: Option<wgpu::Surface<'static>>,
    /// Where new surfaces for this map are made (`birdokulo_map_set_surface`), and the adapter they must suit.
    pub(crate) instance: wgpu::Instance,
    pub(crate) adapter: wgpu::Adapter,
    pub(crate) config: wgpu::SurfaceConfiguration,
    /// Milliseconds the last `birdokulo_map_present` took on the CPU (draw, encode, submit, present).
    pub(crate) frame_ms: f64,
    /// The adapter can copy from the surface's textures (`birdokulo_map_present_read`, ABI 1.3).
    pub(crate) copyable: bool,
    /// The last frame read back from the surface (`birdokulo_map_present_read`): RGBA, rows tight.
    pub(crate) pixels: Vec<u8>,
}

impl SurfaceTarget {
    pub(crate) fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.config.width = width.max(1);
        self.config.height = height.max(1);
        if let Some(surface) = &self.surface {
            surface.configure(device, &self.config);
        }
    }
}

fn fail(e: &MapError) {
    LAST_ERROR.with(|last| *last.borrow_mut() = (e.code(), c_string(&e.to_string())));
}

fn succeed() {
    LAST_ERROR.with(|last| *last.borrow_mut() = (0, CString::default()));
}

/// Wraps an engine map for the host.
pub(crate) fn wrap(map: Map, target: Offscreen, adapter: String, surface: Option<SurfaceTarget>) -> *mut BirdokuloMap {
    Box::into_raw(Box::new(BirdokuloMap {
        map,
        target,
        requests: Vec::new(),
        staging: Vec::new(),
        adapter: c_string(&adapter),
        attribution: CString::default(),
        theme_error: CString::default(),
        theme_text: CString::default(),
        text: CString::default(),
        meta_error: CString::default(),
        points: Vec::new(),
        layers: crate::layers::Buffers::default(),
        surface,
        iosurfaces: None,
        png: Vec::new(),
    }))
}

/// A GPU device for several maps (`birdokulo_map_new_in`, `birdokulo_map_new_for_surface`). Null if there is none:
/// `birdokulo_map_error(NULL)` and `birdokulo_map_error_text(NULL)` say why.
#[unsafe(no_mangle)]
pub extern "C" fn birdokulo_map_context_new() -> *mut BirdokuloContext {
    match MapContext::new() {
        Ok(c) => {
            succeed();
            context(c)
        }
        Err(e) => {
            fail(&e);
            std::ptr::null_mut()
        }
    }
}

/// Frees a context. Maps made in it keep the device alive until they are freed too. Null is ignored.
///
/// # Safety
/// `context` is null or from `birdokulo_map_context_new`, and not used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_context_free(context: *mut BirdokuloContext) {
    if !context.is_null() {
        // SAFETY: created by Box::into_raw in birdokulo_map_context_new, freed once.
        drop(unsafe { Box::from_raw(context) });
    }
}

/// Name and backend of the context's adapter, NUL-terminated; valid while the context lives.
///
/// # Safety
/// `context` is null or a live context.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_context_adapter(context: *const BirdokuloContext) -> *const c_char {
    // SAFETY: the caller passes a live context or null.
    unsafe { context.as_ref() }.map_or(std::ptr::null(), |c| c.adapter.as_ptr())
}

/// A map on the context's device, drawing offscreen (RGBA, `birdokulo_map_render`) like `birdokulo_map_new`.
/// Null for a null context.
///
/// # Safety
/// `context` is null or a live context.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_new_in(
    context: *const BirdokuloContext,
    width: u32,
    height: u32,
    pixel_ratio: f64,
    max_zoom: u8,
) -> *mut BirdokuloMap {
    // SAFETY: the caller passes a live context or null.
    let Some(c) = (unsafe { context.as_ref() }) else { return std::ptr::null_mut() };
    let map = c.context.map(FORMAT, width, height, pixel_ratio, max_zoom);
    let target = Offscreen::new(map.device(), width, height);
    wrap(map, target, c.context.adapter_name(), None)
}

/// Kinds of surface for `birdokulo_map_new_for_surface`, and the handle each takes.
pub mod kind {
    /// Apple: a `CAMetalLayer *` (iOS, macOS).
    pub const METAL_LAYER: u32 = 1;
    /// macOS: an `NSView *` (wgpu puts a `CAMetalLayer` on it).
    pub const NS_VIEW: u32 = 2;
    /// iOS: a `UIView *`.
    pub const UI_VIEW: u32 = 3;
    /// Android: an `ANativeWindow *` (from `ANativeWindow_fromSurface`).
    pub const ANDROID_WINDOW: u32 = 4;
    /// Windows: an `HWND`; `display` optionally the `HINSTANCE`.
    pub const WIN32_HWND: u32 = 5;
    /// Linux: a `wl_surface *`; `display` the `wl_display *`.
    pub const WAYLAND: u32 = 6;
    /// Linux: an Xlib `Window` (the id, cast to a pointer); `display` the `Display *`.
    pub const XLIB: u32 = 7;
    /// Linux: an XCB window id (cast to a pointer); `display` the `xcb_connection_t *`.
    pub const XCB: u32 = 8;
    /// Windows (XAML: UWP, XAML islands, WinUI): the `ISwapChainPanelNative *` of a `SwapChainPanel` (DX12).
    pub const SWAP_CHAIN_PANEL: u32 = 9;
    /// Windows: an `IDCompositionVisual *` (DX12).
    pub const COMPOSITION_VISUAL: u32 = 10;
}

/// The wgpu target for a kind of handle; why not, if it cannot be made.
///
/// # Safety
/// The handles are what `kind` names, alive until the surface is dropped.
pub(crate) unsafe fn target(
    kind: u32,
    handle: *mut c_void,
    display: *mut c_void,
) -> Result<wgpu::SurfaceTargetUnsafe, String> {
    let Some(h) = NonNull::new(handle) else { return Err("the handle is null".to_owned()) };
    let raw = |window: rwh::RawWindowHandle, display: Option<rwh::RawDisplayHandle>| {
        Ok(wgpu::SurfaceTargetUnsafe::RawHandle { raw_display_handle: display, raw_window_handle: window })
    };
    let display_ptr = NonNull::new(display);
    match kind {
        #[cfg(target_vendor = "apple")]
        kind::METAL_LAYER => Ok(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(handle)),
        kind::NS_VIEW => raw(
            rwh::RawWindowHandle::AppKit(rwh::AppKitWindowHandle::new(h)),
            Some(rwh::RawDisplayHandle::AppKit(rwh::AppKitDisplayHandle::new())),
        ),
        kind::UI_VIEW => raw(
            rwh::RawWindowHandle::UiKit(rwh::UiKitWindowHandle::new(h)),
            Some(rwh::RawDisplayHandle::UiKit(rwh::UiKitDisplayHandle::new())),
        ),
        kind::ANDROID_WINDOW => raw(
            rwh::RawWindowHandle::AndroidNdk(rwh::AndroidNdkWindowHandle::new(h)),
            Some(rwh::RawDisplayHandle::Android(rwh::AndroidDisplayHandle::new())),
        ),
        kind::WIN32_HWND => {
            let Some(hwnd) = std::num::NonZeroIsize::new(handle as isize) else { return Err("null HWND".to_owned()) };
            let mut w = rwh::Win32WindowHandle::new(hwnd);
            w.hinstance = std::num::NonZeroIsize::new(display as isize);
            raw(rwh::RawWindowHandle::Win32(w), Some(rwh::RawDisplayHandle::Windows(rwh::WindowsDisplayHandle::new())))
        }
        kind::WAYLAND => {
            let Some(d) = display_ptr else { return Err("Wayland needs the wl_display".to_owned()) };
            raw(
                rwh::RawWindowHandle::Wayland(rwh::WaylandWindowHandle::new(h)),
                Some(rwh::RawDisplayHandle::Wayland(rwh::WaylandDisplayHandle::new(d))),
            )
        }
        kind::XLIB => raw(
            rwh::RawWindowHandle::Xlib(rwh::XlibWindowHandle::new(handle as std::ffi::c_ulong)),
            Some(rwh::RawDisplayHandle::Xlib(rwh::XlibDisplayHandle::new(display_ptr, 0))),
        ),
        kind::XCB => {
            let Some(id) = u32::try_from(handle as usize).ok().and_then(std::num::NonZeroU32::new) else {
                return Err("not an XCB window id".to_owned());
            };
            raw(
                rwh::RawWindowHandle::Xcb(rwh::XcbWindowHandle::new(id)),
                Some(rwh::RawDisplayHandle::Xcb(rwh::XcbDisplayHandle::new(display_ptr, 0))),
            )
        }
        #[cfg(windows)]
        kind::SWAP_CHAIN_PANEL => Ok(wgpu::SurfaceTargetUnsafe::SwapChainPanel(handle)),
        #[cfg(windows)]
        kind::COMPOSITION_VISUAL => Ok(wgpu::SurfaceTargetUnsafe::CompositionVisual(handle)),
        _ => Err(format!("surface kind {kind} is not supported on this platform")),
    }
}

/// A map that draws straight into a surface the host owns (no copy through the CPU): `kind` says what `handle`
/// (and `display`, where the platform needs one) are – see the header and `docs/map.md`, "Drawing into a surface".
/// With a context, on its device (the surface must be one its adapter can present to); with null, on a device of its
/// own picked for the surface. Draw with `birdokulo_map_present`; `birdokulo_map_render` returns null for such a map.
/// Null on failure: `birdokulo_map_error(NULL)` and `_error_text(NULL)` say why (3 when the surface cannot be made).
///
/// # Safety
/// `context` is null or live; `handle` and `display` are what `kind` names and stay valid until the map is freed.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn birdokulo_map_new_for_surface(
    context: *const BirdokuloContext,
    kind: u32,
    handle: *mut c_void,
    display: *mut c_void,
    width: u32,
    height: u32,
    pixel_ratio: f64,
    max_zoom: u8,
) -> *mut BirdokuloMap {
    // SAFETY: passed on from the caller.
    match unsafe { surface_map(context, kind, handle, display, width, height, pixel_ratio, max_zoom) } {
        Ok(map) => {
            succeed();
            map
        }
        Err(e) => {
            fail(&e);
            std::ptr::null_mut()
        }
    }
}

/// # Safety
/// As for `birdokulo_map_new_for_surface`.
#[allow(clippy::too_many_arguments)]
unsafe fn surface_map(
    context: *const BirdokuloContext,
    kind: u32,
    handle: *mut c_void,
    display: *mut c_void,
    width: u32,
    height: u32,
    pixel_ratio: f64,
    max_zoom: u8,
) -> Result<*mut BirdokuloMap, MapError> {
    // SAFETY: the caller passes a live context or null.
    let shared = unsafe { context.as_ref() }.map(|c| c.context.clone());
    // SAFETY: the caller guarantees the handles are of `kind` and outlive the map (which owns the surface).
    let target = unsafe { target(kind, handle, display) }.map_err(|e| MapError::Device(format!("no surface: {e}")))?;
    let instance = match (&shared, &target) {
        (Some(c), _) => c.instance.clone(),
        // A device of its own: the instance gets the host's display, as OpenGL (EGL) needs it on Linux and Android,
        // and honours wgpu's environment variables (`WGPU_BACKEND=gl` and so on; docs/map.md).
        (None, wgpu::SurfaceTargetUnsafe::RawHandle { raw_display_handle: Some(d), .. }) => {
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle(Box::new(HostDisplay(*d))).with_env())
        }
        (None, _) => wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle().with_env()),
    };
    // SAFETY: as above.
    let surface =
        unsafe { instance.create_surface_unsafe(target) }.map_err(|e| MapError::Device(format!("no surface: {e}")))?;
    let context = match shared {
        Some(c) => c,
        None => {
            let adapter = birdokulo_map::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                ..Default::default()
            }))
            .map_err(|e| MapError::NoAdapter(e.to_string()))?;
            birdokulo_map::block_on(MapContext::on(instance, adapter))?
        }
    };
    let caps = surface.get_capabilities(&context.adapter);
    let Some(format) = surface_format(&caps.formats) else {
        return Err(MapError::Device("the adapter cannot present to this surface".to_owned()));
    };
    let (width, height) = (width.max(1), height.max(1));
    let config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        width,
        height,
        present_mode: wgpu::PresentMode::Fifo,
        desired_maximum_frame_latency: 2,
        alpha_mode: caps.alpha_modes.first().copied().unwrap_or(wgpu::CompositeAlphaMode::Auto),
        view_formats: vec![],
        color_space: wgpu::SurfaceColorSpace::Auto,
    };
    surface.configure(&context.device, &config);
    let map = context.map(format, width, height, pixel_ratio, max_zoom);
    // The RGBA path is not used for a surface map; a 1 × 1 target keeps the struct whole.
    let target = Offscreen::new(map.device(), 1, 1);
    let copyable = caps.usages.contains(wgpu::TextureUsages::COPY_SRC);
    let surface = SurfaceTarget {
        surface: Some(surface),
        instance: context.instance.clone(),
        adapter: context.adapter.clone(),
        config,
        frame_ms: 0.0,
        copyable,
        pixels: Vec::new(),
    };
    Ok(wrap(map, target, context.adapter_name(), Some(surface)))
}

/// The format a surface map draws in: 8-bit BGRA or RGBA without sRGB conversion (the style's colours are sRGB
/// values; screenshots and `birdokulo_map_present_read` take 4 bytes a pixel), else any other without sRGB
/// conversion, else the first. Wayland and Android offer 10-bit and half-float formats too, sometimes first.
fn surface_format(formats: &[wgpu::TextureFormat]) -> Option<wgpu::TextureFormat> {
    use wgpu::TextureFormat::{Bgra8Unorm, Rgba8Unorm};
    [Bgra8Unorm, Rgba8Unorm]
        .into_iter()
        .find(|f| formats.contains(f))
        .or_else(|| formats.iter().copied().find(|f| !f.is_srgb()))
        .or(formats.first().copied())
}

/// The host's display connection (Wayland, X11, Android, …) for a wgpu instance of a surface map's own.
#[derive(Debug)]
struct HostDisplay(rwh::RawDisplayHandle);

// SAFETY: the handle is a plain pointer the host keeps valid while the map lives (the contract of
// `birdokulo_map_new_for_surface`); wgpu only reads it, and the map is used by one thread at a time.
unsafe impl Send for HostDisplay {}
// SAFETY: as for Send.
unsafe impl Sync for HostDisplay {}

impl rwh::HasDisplayHandle for HostDisplay {
    fn display_handle(&self) -> Result<rwh::DisplayHandle<'_>, rwh::HandleError> {
        // SAFETY: valid while the map lives, see above.
        Ok(unsafe { rwh::DisplayHandle::borrow_raw(self.0) })
    }
}

/// Draws a frame into the map's surface and presents it. 0 drawn, 1 not drawn (the surface was out of date or
/// busy; it is configured again – draw again), -1 the map cannot draw (`birdokulo_map_error`) or has no surface.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_present(map: *mut BirdokuloMap) -> i32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let Some(s) = m.surface.as_mut() else { return -1 };
    if m.map.error().is_some() {
        return -1;
    }
    // Taken away by the host (ABI 1.4): nothing to draw into until it gives a new one.
    let Some(surface) = s.surface.as_ref() else { return 1 };
    let started = std::time::Instant::now();
    let frame = match surface.get_current_texture() {
        wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
        _ => {
            surface.configure(m.map.device(), &s.config);
            return 1;
        }
    };
    let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
    m.map.render(&view);
    m.map.queue().present(frame);
    s.frame_ms = started.elapsed().as_secs_f64() * 1000.0;
    if m.map.error().is_some() { -1 } else { 0 }
}

/// Turns by `bearing` and tilts by `pitch` degrees around a screen point (logical pixels): the ground under it stays.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_rotate_tilt_around(
    map: *mut BirdokuloMap,
    bearing: f64,
    pitch: f64,
    x: f64,
    y: f64,
) {
    // SAFETY: see `get`.
    if let Some(m) = unsafe { get(map) } {
        m.map.rotate_tilt_around(bearing, pitch, x, y);
    }
}

/// Lets the map glide on after a drag: the pointer's velocity in logical pixels per second.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_fling(map: *mut BirdokuloMap, vx: f64, vy: f64) {
    // SAFETY: see `get`.
    if let Some(m) = unsafe { get(map) } {
        m.map.fling(vx, vy);
    }
}

/// Moves the camera in `duration_ms` (0 at once, below 0 from the distance): eased, or along a fly-to arc for long
/// moves. Pitch and bearing in degrees.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn birdokulo_map_ease_to(
    map: *mut BirdokuloMap,
    lon: f64,
    lat: f64,
    zoom: f64,
    pitch: f64,
    bearing: f64,
    duration_ms: f64,
) {
    // SAFETY: see `get`.
    if let Some(m) = unsafe { get(map) } {
        m.map.ease_to(CameraTarget { lon, lat, zoom, pitch, bearing }, duration_ms);
    }
}

/// `birdokulo_map_fit_bounds`, animated as `birdokulo_map_ease_to`; returns the zoom it ends at.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn birdokulo_map_fit_bounds_animated(
    map: *mut BirdokuloMap,
    west: f64,
    south: f64,
    east: f64,
    north: f64,
    padding: f64,
    duration_ms: f64,
) -> f64 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(f64::NAN, |m| m.map.fit_bounds_animated(west, south, east, north, padding, duration_ms))
}

/// Stops a running flight or fling.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_cancel_animation(map: *mut BirdokuloMap) {
    // SAFETY: see `get`.
    if let Some(m) = unsafe { get(map) } {
        m.map.cancel_animation();
    }
}

/// 1 while a flight or fling runs.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_is_animating(map: *mut BirdokuloMap) -> i32 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(0, |m| i32::from(m.map.is_animating()))
}

/// Advances animations by `dt_ms` milliseconds (from then on frames no longer advance them by themselves); returns
/// 1 while one still runs.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_tick(map: *mut BirdokuloMap, dt_ms: f64) -> i32 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(0, |m| i32::from(m.map.tick(dt_ms)))
}

/// Cache and drawing limits: tiles kept (0: the default 400), megabytes the loaded tiles may take (0: no limit),
/// tiles drawn at once (0: the default 160). `birdokulo_map_memory` 5–7 give the limits in effect.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_set_limits(
    map: *mut BirdokuloMap,
    cache_tiles: u32,
    cache_mb: f64,
    max_tiles: u32,
) {
    // SAFETY: see `get`.
    if let Some(m) = unsafe { get(map) } {
        let d = Limits::default();
        let pick = |v: u32, default: usize| if v == 0 { default } else { v as usize };
        let bytes = if cache_mb.is_finite() && cache_mb > 0.0 { (cache_mb * 1048576.0) as u64 } else { 0 };
        m.map.set_limits(Limits {
            cache_tiles: pick(cache_tiles, d.cache_tiles),
            cache_bytes: bytes,
            max_tiles: pick(max_tiles, d.max_tiles),
        });
    }
}

/// What the map holds: 0 tiles loaded, 1 tiles known empty, 2 tiles being fetched, 3 bytes of the loaded tiles,
/// 4 bytes of the fixed part (attachments, shadow map, glyph atlas, buffers), 5 cache tile limit, 6 cache byte
/// limit (0 none), 7 tiles drawn at most, 8 bytes of the library's own buffers for the host (staging, points, PNG,
/// RGBA frame). Bytes are estimates from buffer sizes.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_memory(map: *mut BirdokuloMap, what: u32) -> f64 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return f64::NAN };
    let r = m.map.memory();
    let l = m.map.limits();
    match what {
        0 => r.tiles_loaded as f64,
        1 => r.tiles_empty as f64,
        2 => r.tiles_in_flight as f64,
        3 => r.tile_bytes as f64,
        4 => r.fixed_bytes as f64,
        5 => l.cache_tiles as f64,
        6 => l.cache_bytes as f64,
        7 => l.max_tiles as f64,
        8 => own_bytes(m) as f64,
        _ => f64::NAN,
    }
}

fn own_bytes(m: &BirdokuloMap) -> usize {
    m.staging.capacity()
        + m.points.capacity() * 8
        + m.png.capacity()
        + m.requests.capacity() * 4
        + m.target.pixels.capacity() * 2
        + m.surface.as_ref().map_or(0, |s| s.pixels.capacity())
}

/// Gives memory back under pressure: 1 drops the tiles the last frame did not draw, 2 every tile (fetched again
/// when needed) and the library's buffers for the host. Returns the bytes freed (as `birdokulo_map_memory` counts).
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_trim_memory(map: *mut BirdokuloMap, level: u32) -> f64 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return 0.0 };
    let mut freed = m.map.trim_memory(level) as usize;
    if level >= 2 {
        let before = own_bytes(m);
        m.staging = Vec::new();
        m.points = Vec::new();
        m.png = Vec::new();
        if let Some(s) = m.surface.as_mut() {
            s.pixels = Vec::new();
        }
        freed += before - own_bytes(m);
    }
    freed as f64
}

/// The current view as a PNG file (drawn again, read back, encoded): its bytes, `*len` of them; valid until the
/// next call on the map. Null on error (`birdokulo_map_error`). Works for surface maps too.
///
/// # Safety
/// `map` as for every function here; `len` null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_screenshot_png(map: *mut BirdokuloMap, len: *mut usize) -> *const u8 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return std::ptr::null() };
    match m.map.screenshot_png() {
        Ok(png) => {
            m.png = png;
            if !len.is_null() {
                // SAFETY: the caller passes a writable size_t.
                unsafe { *len = m.png.len() };
            }
            m.png.as_ptr()
        }
        Err(e) => {
            m.map.report(e);
            std::ptr::null()
        }
    }
}

/// Labels hidden from the camera by buildings or hills are left out (1, the default) or drawn anyway (0); returns
/// the setting. `birdokulo_map_stat` 8 counts the labels left out, 9 the milliseconds placing labels took.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_set_label_occlusion(map: *mut BirdokuloMap, on: i32) -> i32 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(0, |m| {
        m.map.set_label_occlusion(on != 0);
        i32::from(m.map.label_occlusion())
    })
}

/// On macOS: a real `CAMetalLayer` (made through the Objective-C runtime, not in a window), a map drawing into it,
/// and – ignored by default – frame times against the RGBA path with real tiles
/// (`BIRDOKULO_TILES=<dir> cargo test -p birdokulo-map-ffi --release -- --ignored --nocapture`).
#[cfg(all(test, target_os = "macos"))]
pub(crate) mod tests {
    use super::*;

    #[link(name = "QuartzCore", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }

    /// Sends a message without arguments.
    pub(crate) fn send(receiver: *mut c_void, selector: &std::ffi::CStr) -> *mut c_void {
        // SAFETY: objc_msgSend called with the signature of a method without arguments returning an object (or
        // nothing), as the selectors used here are.
        unsafe {
            let f: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            f(receiver, sel_registerName(selector.as_ptr()))
        }
    }

    pub(crate) fn metal_layer() -> *mut c_void {
        // SAFETY: a class name, NUL-terminated.
        let class = unsafe { objc_getClass(c"CAMetalLayer".as_ptr()) };
        assert!(!class.is_null());
        send(class, c"new")
    }

    pub(crate) fn load_tiles(m: *mut BirdokuloMap, dir: &std::path::Path) {
        loop {
            // SAFETY: a live map; the request array holds 1 + 3n numbers.
            let tiles: Vec<u32> = unsafe {
                let p = crate::birdokulo_map_requests(m);
                std::slice::from_raw_parts(p, 1 + 3 * *p as usize).to_vec()
            };
            if tiles[0] == 0 {
                break;
            }
            for t in tiles[1..].chunks(3) {
                let path = dir.join(format!("{}/{}/{}.bmt", t[0], t[1], t[2]));
                // SAFETY: a live map; the staging buffer has the length asked for.
                unsafe {
                    match std::fs::read(&path) {
                        Ok(bytes) => {
                            let p = crate::birdokulo_map_staging(m, bytes.len());
                            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
                            crate::birdokulo_map_tile_loaded(m, t[0], t[1], t[2], bytes.len());
                        }
                        Err(_) => crate::birdokulo_map_tile_missing(m, t[0], t[1], t[2]),
                    }
                }
            }
        }
    }

    #[test]
    fn draws_into_a_metal_layer() {
        let layer = metal_layer();
        let null = std::ptr::null();
        // SAFETY: the layer lives until it is released below, after the map is freed.
        unsafe {
            let m =
                birdokulo_map_new_for_surface(null, kind::METAL_LAYER, layer, std::ptr::null_mut(), 640, 480, 2.0, 14);
            if m.is_null() {
                eprintln!(
                    "skipped: {:?}",
                    std::ffi::CStr::from_ptr(crate::birdokulo_map_error_text(std::ptr::null_mut()))
                );
                send(layer, c"release");
                return;
            }
            crate::birdokulo_map_set_view(m, 13.4, 52.52, 12.0);
            for _ in 0..3 {
                assert!(birdokulo_map_present(m) >= 0);
            }
            assert!(crate::birdokulo_map_render(m).is_null(), "no RGBA path for a surface map");
            crate::birdokulo_map_resize(m, 320, 200, 1.0);
            assert_eq!(birdokulo_map_present(m), 0);
            // ABI 1.3: the frame read back from the layer's texture, at the new size.
            let (mut w, mut h) = (0, 0);
            let rgba = crate::v13::birdokulo_map_present_read(m, &mut w, &mut h);
            assert!(
                !rgba.is_null(),
                "{:?}",
                std::ffi::CStr::from_ptr(crate::birdokulo_map_error_text(std::ptr::null_mut()))
            );
            assert_eq!((w, h), (320, 200));
            assert_eq!(*rgba.add(3), 255, "opaque");
            let mut len = 0;
            let png = birdokulo_map_screenshot_png(m, &mut len);
            assert!(!png.is_null() && len > 8 && *png.add(1) == b'P');
            // A wrong kind or a null handle fails with a reason.
            assert!(birdokulo_map_new_for_surface(null, 99, layer, std::ptr::null_mut(), 1, 1, 1.0, 14).is_null());
            assert_eq!(crate::birdokulo_map_error(std::ptr::null_mut()), 3);
            crate::birdokulo_map_free(m);
            send(layer, c"release");
        }
    }

    #[test]
    fn maps_in_a_context_and_gestures() {
        let c = birdokulo_map_context_new();
        if c.is_null() {
            return;
        }
        // SAFETY: a live context and maps, used by this thread only.
        unsafe {
            let (a, b) = (birdokulo_map_new_in(c, 200, 100, 1.0, 14), birdokulo_map_new_in(c, 300, 100, 1.0, 14));
            birdokulo_map_context_free(c);
            assert!(!crate::birdokulo_map_render(a).is_null() && !crate::birdokulo_map_render(b).is_null());
            birdokulo_map_ease_to(a, 13.4, 52.5, 12.0, 30.0, 10.0, 100.0);
            assert_eq!(birdokulo_map_is_animating(a), 1);
            assert_eq!(crate::v16::birdokulo_map_is_moving(a), 1);
            assert_eq!(birdokulo_map_tick(a, 200.0), 0);
            assert_eq!(crate::v16::birdokulo_map_is_moving(a), 0);
            assert_eq!(crate::birdokulo_map_view(a, 2), 12.0);
            birdokulo_map_fling(a, 500.0, 0.0);
            birdokulo_map_cancel_animation(a);
            assert_eq!(birdokulo_map_is_animating(a), 0);
            birdokulo_map_set_limits(a, 50, 16.0, 0);
            assert_eq!(
                (birdokulo_map_memory(a, 5), birdokulo_map_memory(a, 6), birdokulo_map_memory(a, 7)),
                (50.0, 16.0 * 1048576.0, 160.0)
            );
            assert!(birdokulo_map_memory(a, 4) > 0.0);
            crate::birdokulo_map_staging(a, 4096);
            assert!(birdokulo_map_trim_memory(a, 2) >= 4096.0);
            assert_eq!(birdokulo_map_set_label_occlusion(a, 0), 0);
            crate::birdokulo_map_free(a);
            crate::birdokulo_map_free(b);
        }
    }

    pub(crate) fn median(mut v: Vec<f64>) -> f64 {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    }

    /// Frame times with real tiles: drawing into a `CAMetalLayer` against drawing offscreen and reading RGBA back,
    /// each frame waited for until the GPU is done.
    #[test]
    #[ignore]
    fn surface_against_rgba() {
        let Ok(dir) = std::env::var("BIRDOKULO_TILES") else { return eprintln!("BIRDOKULO_TILES not set") };
        let dir = std::path::PathBuf::from(dir);
        let (w, h) = (2400, 1600);
        let layer = metal_layer();
        // SAFETY: live maps and layer, used by this thread only; the layer outlives the surface map.
        unsafe {
            let c = birdokulo_map_context_new();
            let rgba = birdokulo_map_new_in(c, w, h, 2.0, 14);
            let surf = birdokulo_map_new_for_surface(c, kind::METAL_LAYER, layer, std::ptr::null_mut(), w, h, 2.0, 14);
            assert!(!surf.is_null());
            for m in [rgba, surf] {
                crate::birdokulo_map_set_view(m, 13.405, 52.517, 16.0);
                crate::birdokulo_map_set_orientation(m, 50.0, 20.0);
                load_tiles(m, &dir);
            }
            let device = (*surf).map.device().clone();
            let mut times = [Vec::new(), Vec::new()];
            for _ in 0..60 {
                let t = std::time::Instant::now();
                assert!(!crate::birdokulo_map_render(rgba).is_null());
                times[0].push(t.elapsed().as_secs_f64() * 1000.0);
                let t = std::time::Instant::now();
                assert_eq!(birdokulo_map_present(surf), 0);
                device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                times[1].push(t.elapsed().as_secs_f64() * 1000.0);
            }
            // Without waiting: what the calling thread spends per frame.
            let mut cpu = Vec::new();
            for _ in 0..60 {
                assert_eq!(birdokulo_map_present(surf), 0);
                cpu.push(crate::birdokulo_map_stat(surf, 0));
            }
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            eprintln!("surface, not waiting for the GPU: median {:.2} ms on the calling thread", median(cpu));
            eprintln!(
                "{w} × {h}: RGBA (draw, read back, copy) median {:.2} ms; surface (draw, present, GPU done) median {:.2} ms",
                median(times[0].clone()),
                median(times[1].clone())
            );
            crate::birdokulo_map_free(rgba);
            crate::birdokulo_map_free(surf);
            birdokulo_map_context_free(c);
            send(layer, c"release");
        }
    }

    fn rss_mb() -> f64 {
        let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output();
        out.ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<f64>().ok()).unwrap_or(f64::NAN)
            / 1024.0
    }

    /// What further maps cost: on devices of their own (`BIRDOKULO_SHARED` unset) or on one device shared through a
    /// context (`BIRDOKULO_SHARED=1`) – time to create one and draw its first frame, and the growth of the process's
    /// resident memory per map (on Apple's unified memory that includes GPU allocations). Run each mode in a
    /// process of its own.
    #[test]
    #[ignore]
    fn further_map_cost() {
        let shared = std::env::var("BIRDOKULO_SHARED").is_ok();
        let (w, h) = (1200, 800);
        // SAFETY: live maps and context, used by this thread only.
        unsafe {
            let c = if shared { birdokulo_map_context_new() } else { std::ptr::null_mut() };
            let new = || {
                if shared { birdokulo_map_new_in(c, w, h, 2.0, 14) } else { crate::birdokulo_map_new(w, h, 2.0, 14) }
            };
            let first = new();
            crate::birdokulo_map_render(first);
            let before = rss_mb();
            let mut maps = Vec::new();
            let mut times = Vec::new();
            for _ in 0..6 {
                let t = std::time::Instant::now();
                let m = new();
                crate::birdokulo_map_render(m);
                times.push(t.elapsed().as_secs_f64() * 1000.0);
                maps.push(m);
            }
            eprintln!(
                "further maps {}: median {:.1} ms to create and draw one, +{:.1} MB resident per map",
                if shared { "in one context" } else { "on devices of their own" },
                median(times),
                (rss_mb() - before) / maps.len() as f64
            );
            for m in maps {
                crate::birdokulo_map_free(m);
            }
            crate::birdokulo_map_free(first);
            birdokulo_map_context_free(c);
        }
    }
}
