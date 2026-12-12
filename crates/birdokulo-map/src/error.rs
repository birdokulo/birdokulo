// SPDX-License-Identifier: MIT
//! Why the map cannot draw, as a value a host can act on: no GPU adapter, an adapter below the limits the engine
//! needs, a device that could not be created, a device lost while running, a surface or frame that failed. Every
//! binding hands these on with their code (C ABI: numbers, wasm and the SDKs: the `kind` text), so a host can tell
//! "fall back to something else" (no adapter, limits, device) from "try again" (device lost, frame).

use std::fmt;
use std::sync::{Arc, Mutex};

/// Why the map cannot draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MapError {
    /// No GPU adapter (no driver, a headless machine, a browser with WebGPU and WebGL 2 off).
    NoAdapter(String),
    /// The adapter offers less than the engine needs (WebGL 2's guaranteed limits); the message names the first
    /// limit that is too small.
    Limits(String),
    /// The adapter would not create a device.
    Device(String),
    /// The device was lost while the map ran (driver reset, GPU removed, the browser reclaimed it) or reported an
    /// error the engine did not expect. The map draws nothing more; a host creates a new one.
    DeviceLost(String),
    /// A frame could not be drawn or read back (the surface was not ready, the readback failed).
    Frame(String),
}

impl MapError {
    /// A stable number for the C ABI: 1 no adapter, 2 limits, 3 device, 4 device lost, 5 frame (0 is "no error").
    pub fn code(&self) -> u32 {
        match self {
            MapError::NoAdapter(_) => 1,
            MapError::Limits(_) => 2,
            MapError::Device(_) => 3,
            MapError::DeviceLost(_) => 4,
            MapError::Frame(_) => 5,
        }
    }

    /// A stable name for wasm and the SDKs: `no-adapter`, `limits`, `device`, `device-lost`, `frame`.
    pub fn kind(&self) -> &'static str {
        match self {
            MapError::NoAdapter(_) => "no-adapter",
            MapError::Limits(_) => "limits",
            MapError::Device(_) => "device",
            MapError::DeviceLost(_) => "device-lost",
            MapError::Frame(_) => "frame",
        }
    }

    /// What happened, in words.
    pub fn message(&self) -> &str {
        match self {
            MapError::NoAdapter(m)
            | MapError::Limits(m)
            | MapError::Device(m)
            | MapError::DeviceLost(m)
            | MapError::Frame(m) => m,
        }
    }

    /// Whether this GPU will not draw the map at all, so that the host should show something else (a static image,
    /// raster tiles, a list) instead of trying again: no adapter, limits, device. A lost device or a failed frame
    /// may pass – create the map again.
    pub fn is_permanent(&self) -> bool {
        matches!(self, MapError::NoAdapter(_) | MapError::Limits(_) | MapError::Device(_))
    }
}

impl fmt::Display for MapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self {
            MapError::NoAdapter(_) => "no GPU adapter",
            MapError::Limits(_) => "GPU limits too small",
            MapError::Device(_) => "no GPU device",
            MapError::DeviceLost(_) => "GPU device lost",
            MapError::Frame(_) => "frame failed",
        };
        if self.message().is_empty() { f.write_str(what) } else { write!(f, "{what}: {}", self.message()) }
    }
}

impl std::error::Error for MapError {}

/// The limits the engine asks for: what WebGL 2 guarantees, with the texture sizes the adapter allows.
pub fn required_limits(adapter: &wgpu::Adapter) -> wgpu::Limits {
    wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits())
}

/// A device and queue for the map on `adapter`: [`MapError::Limits`] if the adapter offers less than the engine
/// needs (named), [`MapError::Device`] if it refuses for another reason.
pub async fn request_device(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue), MapError> {
    let required = required_limits(adapter);
    let mut short = Vec::new();
    required.check_limits_with_fail_fn(&adapter.limits(), false, |name, wanted, allowed| {
        short.push(format!("{name}: needs {wanted}, the adapter has {allowed}"));
    });
    if !short.is_empty() {
        return Err(MapError::Limits(short.join("; ")));
    }
    adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("birdokulo-map"),
            required_features: adapter.features() & wgpu::Features::TIMESTAMP_QUERY,
            required_limits: required,
            ..Default::default()
        })
        .await
        .map_err(|e| MapError::Device(e.to_string()))
}

/// Where the device reports trouble: the first loss or unexpected error is kept for the host to read.
#[derive(Clone, Debug, Default)]
pub(crate) struct Fault(Arc<Mutex<Option<MapError>>>);

impl Fault {
    /// Listens to `device`: its loss (not its regular end when the map is dropped) and errors nobody caught, which
    /// would otherwise end the process.
    pub(crate) fn watch(device: &wgpu::Device) -> Fault {
        let fault = Fault::default();
        let lost = fault.clone();
        device.set_device_lost_callback(move |reason, message| {
            if reason != wgpu::DeviceLostReason::Destroyed {
                lost.set(MapError::DeviceLost(message));
            }
        });
        let errors = fault.clone();
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| errors.set(MapError::DeviceLost(e.to_string()))));
        fault
    }

    pub(crate) fn set(&self, error: MapError) {
        if let Ok(mut slot) = self.0.lock()
            && slot.is_none()
        {
            *slot = Some(error);
        }
    }

    pub(crate) fn get(&self) -> Option<MapError> {
        self.0.lock().ok().and_then(|slot| slot.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_kinds_are_stable() {
        let all = [
            MapError::NoAdapter(String::new()),
            MapError::Limits("max_texture_dimension_2d: needs 2048, the adapter has 1024".into()),
            MapError::Device("x".into()),
            MapError::DeviceLost("x".into()),
            MapError::Frame("x".into()),
        ];
        let codes: Vec<u32> = all.iter().map(MapError::code).collect();
        assert_eq!(codes, [1, 2, 3, 4, 5]);
        let kinds: Vec<&str> = all.iter().map(MapError::kind).collect();
        assert_eq!(kinds, ["no-adapter", "limits", "device", "device-lost", "frame"]);
        assert_eq!(all[0].to_string(), "no GPU adapter");
        assert!(all[1].to_string().starts_with("GPU limits too small: max_texture"));
        assert!(all[2].is_permanent() && !all[3].is_permanent());
        let fault = Fault::default();
        fault.set(all[3].clone());
        fault.set(all[4].clone());
        assert_eq!(fault.get(), Some(all[3].clone()));
    }
}
