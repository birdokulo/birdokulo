// SPDX-License-Identifier: MIT
//! What birdokulo 0.2.3 added on the web, as in the C ABI 1.4: the kind of adapter a map draws on, so that a page can
//! tell a software rasteriser (a browser without GPU access draws WebGL 2 with SwiftShader or llvmpipe) from a GPU
//! and choose server-drawn raster tiles instead (`docs/map.md`, "When the GPU cannot draw"). The C ABI's software
//! context has no counterpart: a browser picks its adapter itself.

use wasm_bindgen::prelude::*;

use crate::WebMap;

#[wasm_bindgen]
impl WebMap {
    /// The kind of the adapter, as `birdokulo_map_adapter_type`: 0 other or unknown, 1 integrated GPU, 2 discrete
    /// GPU, 3 virtual GPU, 4 CPU (a software rasteriser). Browsers may hide it (WebGPU without adapter info): then 0.
    #[wasm_bindgen(js_name = adapterType)]
    pub fn adapter_type(&self) -> u32 {
        match self.map.device().adapter_info().device_type {
            wgpu::DeviceType::Other => 0,
            wgpu::DeviceType::IntegratedGpu => 1,
            wgpu::DeviceType::DiscreteGpu => 2,
            wgpu::DeviceType::VirtualGpu => 3,
            wgpu::DeviceType::Cpu => 4,
        }
    }
}
