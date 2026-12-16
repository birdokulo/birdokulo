// SPDX-License-Identifier: MIT
//! The host layers on the GPU: pipelines (`layers.wgsl`), the symbol atlas, and a frame's draw list in three
//! stages of the map's render pass ([`Stage`]). Lives in the map's `Gpu`; the frame is prepared by
//! `Map::host_prepare`/`host_finish` before the pass is recorded.

use wgpu::util::DeviceExt;

use super::symbols;
use crate::text::{TEXT_VERTEX_LEN, TextVertex};

/// Where in the map's render pass a host layer is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// After the map's lines, before its buildings: rasters, polygons and lines below the labels (buildings hide
    /// them).
    Ground = 0,
    /// After the buildings, before the map's labels: points below the labels.
    Points = 1,
    /// After the map's labels: layers above the labels, over everything.
    Top = 2,
}

/// Bytes of one draw's uniform (matrix, parameters, texture transform, depth test) and their stride.
const UNIFORM_LEN: u64 = 112;
const UNIFORM_STRIDE: u64 = 256;
/// Bytes per fill vertex (x, y, metres) and its colour; per segment (two ends) and its colour and flags; per point
/// instance (x, y, metres; half size, lift, mode; atlas box; fill, outline; outline width).
pub const FILL_VERTEX_LEN: u64 = 12;
pub const SEGMENT_LEN: u64 = 24;
pub const SEGMENT_STYLE_LEN: u64 = 8;
pub const POINT_LEN: u64 = 56;
/// Bytes per glyph instance (`vs_layer_glyph`): its point (x, y, metres), the pen's start from the point and the
/// glyph's box from there (physical pixels), its box in the glyph atlas, colour and halo.
pub const GLYPH_LEN: u64 = 60;
/// Points of a raster tile's grid per side.
pub const GRID: u32 = 17;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// One draw; `depth`: tested against the depth of the ground and buildings (3D, the layer's `depth_test`).
#[derive(Debug)]
pub enum Item {
    Fill {
        depth: bool,
        uniform: u32,
        geometry: wgpu::Buffer,
        style: wgpu::Buffer,
        index: wgpu::Buffer,
        count: u32,
    },
    Segments {
        depth: bool,
        uniform: u32,
        geometry: wgpu::Buffer,
        style: wgpu::Buffer,
        count: u32,
    },
    /// Instances of a bucket's point buffer.
    Points {
        depth: bool,
        uniform: u32,
        buffer: wgpu::Buffer,
        range: std::ops::Range<u32>,
    },
    /// Glyph instances of a bucket (cluster counts), projected on the GPU.
    Glyphs {
        depth: bool,
        uniform: u32,
        buffer: wgpu::Buffer,
        count: u32,
    },
    /// Vertices of this frame's text buffer (tested against their own depth, 0 where nothing hides them).
    Text {
        range: std::ops::Range<u32>,
    },
    Raster {
        depth: bool,
        uniform: u32,
        mesh: wgpu::Buffer,
        group: wgpu::BindGroup,
    },
}

/// What a frame draws: uniforms, text (and the depth of each text vertex), and the draws of each stage.
#[derive(Debug, Default)]
pub struct Frame {
    pub uniforms: Vec<u8>,
    pub text: Vec<TextVertex>,
    pub text_depth: Vec<f32>,
    pub items: [Vec<Item>; 3],
}

impl Frame {
    /// Adds one draw's uniform; returns its offset. `depth`: see `Draw::depth` in `layers.wgsl`.
    pub fn uniform(&mut self, matrix: &[f32; 16], params: [f32; 4], uv: [f32; 4], depth: [f32; 4]) -> u32 {
        let at = self.uniforms.len() as u32;
        for f in matrix.iter().chain(&params).chain(&uv).chain(&depth) {
            self.uniforms.extend_from_slice(&f.to_le_bytes());
        }
        self.uniforms.resize(at as usize + UNIFORM_STRIDE as usize, 0);
        at
    }

    /// Adds text quads, all at one depth (0: not tested).
    pub fn add_text(&mut self, quads: Vec<TextVertex>, depth: f32) {
        self.text_depth.extend(std::iter::repeat_n(depth, quads.len()));
        self.text.extend(quads);
    }
}

/// Pipelines of each kind: without (0) and with (1) the depth test.
#[derive(Debug)]
pub struct Pipelines {
    fill: [wgpu::RenderPipeline; 2],
    segment: [wgpu::RenderPipeline; 2],
    point: [wgpu::RenderPipeline; 2],
    glyph: [wgpu::RenderPipeline; 2],
    text: wgpu::RenderPipeline,
    raster: [wgpu::RenderPipeline; 2],
    uniform_layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    uniform_group: wgpu::BindGroup,
    uniform_capacity: u64,
    pub texture_layout: wgpu::BindGroupLayout,
    pub sampler: wgpu::Sampler,
    symbol_texture: wgpu::Texture,
    symbol_group: wgpu::BindGroup,
    pub grid_index: wgpu::Buffer,
    grid_count: u32,
    text_vertices: wgpu::Buffer,
    text_depth: wgpu::Buffer,
    items: [Vec<Item>; 3],
}

fn vertex_buffer(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(256),
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl Pipelines {
    /// Pipelines for targets of `format`, with the map's global bind group layout (group 0) and its shadow map
    /// layout (group 2, bound by the map's pass and left alone here).
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        global_layout: &wgpu::BindGroupLayout,
        shadow_layout: &wgpu::BindGroupLayout,
    ) -> Pipelines {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("birdokulo-map layers"),
            source: wgpu::ShaderSource::Wgsl(include_str!("layers.wgsl").into()),
        });
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("birdokulo-map layer draw"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("birdokulo-map layer image"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let plain = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("birdokulo-map layer shapes"),
            bind_group_layouts: &[Some(global_layout), Some(&uniform_layout)],
            immediate_size: 0,
        });
        let textured = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("birdokulo-map layer images"),
            bind_group_layouts: &[
                Some(global_layout),
                Some(&uniform_layout),
                Some(shadow_layout),
                Some(&texture_layout),
            ],
            immediate_size: 0,
        });
        let text_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("birdokulo-map layer text"),
            bind_group_layouts: &[Some(global_layout)],
            immediate_size: 0,
        });
        let target = [Some(wgpu::ColorTargetState {
            format,
            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        })];
        // Host layers never write depth: they lie on the ground in the order of their stage, and what is drawn later
        // (buildings, labels) covers them. In 3D they test it (`layers.wgsl`): hills hide them.
        let depth = |tested: bool| wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(if tested { wgpu::CompareFunction::LessEqual } else { wgpu::CompareFunction::Always }),
            stencil: Default::default(),
            bias: Default::default(),
        };
        let pipeline = |label: &str,
                        layout: &wgpu::PipelineLayout,
                        vs: &str,
                        fs: &str,
                        buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
                        depth: wgpu::DepthStencilState| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(depth),
                multisample: wgpu::MultisampleState { count: crate::SAMPLE_COUNT, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &target,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let variants = |label: &str,
                        layout: &wgpu::PipelineLayout,
                        vs: &str,
                        fs: &str,
                        buffers: &[Option<wgpu::VertexBufferLayout<'_>>]| {
            [false, true].map(|tested| pipeline(label, layout, vs, fs, buffers, depth(tested)))
        };
        let fill = variants(
            "birdokulo-map layer fill",
            &plain,
            "vs_layer_fill",
            "fs_layer_color",
            &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: FILL_VERTEX_LEN,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: 4,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![1 => Unorm8x4],
                }),
            ],
        );
        let segment = variants(
            "birdokulo-map layer segment",
            &plain,
            "vs_layer_segment",
            "fs_layer_color",
            &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: SEGMENT_LEN,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: SEGMENT_STYLE_LEN,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![2 => Unorm8x4, 3 => Unorm8x4],
                }),
            ],
        );
        let point = variants(
            "birdokulo-map layer point",
            &textured,
            "vs_layer_point",
            "fs_layer_point",
            &[Some(wgpu::VertexBufferLayout {
                array_stride: POINT_LEN,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![
                    0 => Float32x3, 1 => Float32x2, 2 => Float32x2, 3 => Float32x4, 4 => Unorm8x4, 5 => Unorm8x4,
                    6 => Float32
                ],
            })],
        );
        let glyph = variants(
            "birdokulo-map layer glyph",
            &plain,
            "vs_layer_glyph",
            "fs_layer_text",
            &[Some(wgpu::VertexBufferLayout {
                array_stride: GLYPH_LEN,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![
                    0 => Float32x3, 1 => Float32x2, 2 => Float32x4, 3 => Float32x4, 4 => Unorm8x4, 5 => Unorm8x4
                ],
            })],
        );
        // Text carries its own depth: 0 (in front of everything) where nothing is to hide it.
        let text = pipeline(
            "birdokulo-map layer text",
            &text_layout,
            "vs_layer_text",
            "fs_layer_text",
            &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: TEXT_VERTEX_LEN as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4, 3 => Unorm8x4],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: 4,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![4 => Float32],
                }),
            ],
            depth(true),
        );
        let raster = variants(
            "birdokulo-map layer raster",
            &textured,
            "vs_layer_raster",
            "fs_layer_raster",
            &[Some(wgpu::VertexBufferLayout {
                array_stride: FILL_VERTEX_LEN,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3],
            })],
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("birdokulo-map layer images"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let symbol_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("birdokulo-map symbols"),
            size: wgpu::Extent3d { width: symbols::ATLAS, height: symbols::ATLAS, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let symbol_group = Self::image_group(device, &texture_layout, &sampler, &symbol_texture);
        let mut grid: Vec<u16> = Vec::new();
        for j in 0..GRID as u16 - 1 {
            for i in 0..GRID as u16 - 1 {
                let (a, b) = (j * GRID as u16 + i, j * GRID as u16 + i + 1);
                let (c, d) = (a + GRID as u16, b + GRID as u16);
                grid.extend_from_slice(&[a, b, d, a, d, c]);
            }
        }
        let grid_index = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("birdokulo-map raster grid"),
            contents: &grid.iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<u8>>(),
            usage: wgpu::BufferUsages::INDEX,
        });
        let uniform_capacity = 64;
        let (uniforms, uniform_group) = Self::uniform_buffer(device, &uniform_layout, uniform_capacity);
        Pipelines {
            fill,
            segment,
            point,
            glyph,
            text,
            raster,
            uniform_layout,
            uniforms,
            uniform_group,
            uniform_capacity,
            texture_layout,
            sampler,
            symbol_texture,
            symbol_group,
            grid_index,
            grid_count: grid.len() as u32,
            text_vertices: vertex_buffer(device, "birdokulo-map layer text", 4096 * TEXT_VERTEX_LEN as u64),
            text_depth: vertex_buffer(device, "birdokulo-map layer text depth", 4096 * 4),
            items: Default::default(),
        }
    }

    pub fn image_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        texture: &wgpu::Texture,
    ) -> wgpu::BindGroup {
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("birdokulo-map layer image"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
            ],
        })
    }

    fn uniform_buffer(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        n: u64,
    ) -> (wgpu::Buffer, wgpu::BindGroup) {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("birdokulo-map layer uniforms"),
            size: n * UNIFORM_STRIDE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("birdokulo-map layer uniforms"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(UNIFORM_LEN),
                }),
            }],
        });
        (buffer, group)
    }

    /// Uploads changed rows of the symbol atlas.
    pub fn upload_symbols(&self, queue: &wgpu::Queue, symbols: &mut symbols::Symbols) {
        let Some((y0, y1)) = symbols.dirty.take() else { return };
        let a = symbols::ATLAS;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.symbol_texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: 0, y: y0, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &symbols.pixels[(y0 * a * 4) as usize..(y1 * a * 4) as usize],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(a * 4), rows_per_image: None },
            wgpu::Extent3d { width: a, height: y1 - y0, depth_or_array_layers: 1 },
        );
    }

    /// Takes a frame: writes its uniforms and text, keeps its draws for [`Pipelines::draw`].
    pub fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, frame: Frame) {
        let needed = (frame.uniforms.len() as u64 / UNIFORM_STRIDE).max(1);
        if needed > self.uniform_capacity {
            self.uniform_capacity = needed.next_power_of_two();
            (self.uniforms, self.uniform_group) =
                Self::uniform_buffer(device, &self.uniform_layout, self.uniform_capacity);
        }
        if !frame.uniforms.is_empty() {
            queue.write_buffer(&self.uniforms, 0, &frame.uniforms);
        }
        let mut text = Vec::with_capacity(frame.text.len() * TEXT_VERTEX_LEN);
        for v in &frame.text {
            v.write(&mut text);
        }
        if text.len() as u64 > self.text_vertices.size() {
            self.text_vertices =
                vertex_buffer(device, "birdokulo-map layer text", (text.len() as u64).next_power_of_two());
        }
        if !text.is_empty() {
            queue.write_buffer(&self.text_vertices, 0, &text);
        }
        let depth: Vec<u8> = frame.text_depth.iter().flat_map(|d| d.to_le_bytes()).collect();
        if depth.len() as u64 > self.text_depth.size() {
            self.text_depth =
                vertex_buffer(device, "birdokulo-map layer text depth", (depth.len() as u64).next_power_of_two());
        }
        if !depth.is_empty() {
            queue.write_buffer(&self.text_depth, 0, &depth);
        }
        self.items = frame.items;
    }

    /// Records a stage's draws into the map's pass; returns the number of draw calls.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, stage: Stage) -> u32 {
        let items = &self.items[stage as usize];
        for item in items {
            match item {
                Item::Fill { depth, uniform, geometry, style, index, count } => {
                    pass.set_pipeline(&self.fill[*depth as usize]);
                    pass.set_bind_group(1, &self.uniform_group, &[*uniform]);
                    pass.set_vertex_buffer(0, geometry.slice(..));
                    pass.set_vertex_buffer(1, style.slice(..));
                    pass.set_index_buffer(index.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..*count, 0, 0..1);
                }
                Item::Segments { depth, uniform, geometry, style, count } => {
                    pass.set_pipeline(&self.segment[*depth as usize]);
                    pass.set_bind_group(1, &self.uniform_group, &[*uniform]);
                    pass.set_vertex_buffer(0, geometry.slice(..));
                    pass.set_vertex_buffer(1, style.slice(..));
                    pass.draw(0..6, 0..*count);
                }
                Item::Points { depth, uniform, buffer, range } => {
                    pass.set_pipeline(&self.point[*depth as usize]);
                    pass.set_bind_group(1, &self.uniform_group, &[*uniform]);
                    pass.set_bind_group(3, &self.symbol_group, &[]);
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..6, range.clone());
                }
                Item::Glyphs { depth, uniform, buffer, count } => {
                    pass.set_pipeline(&self.glyph[*depth as usize]);
                    pass.set_bind_group(1, &self.uniform_group, &[*uniform]);
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..6, 0..*count);
                }
                Item::Text { range } => {
                    pass.set_pipeline(&self.text);
                    pass.set_vertex_buffer(0, self.text_vertices.slice(..));
                    pass.set_vertex_buffer(1, self.text_depth.slice(..));
                    pass.draw(range.clone(), 0..1);
                }
                Item::Raster { depth, uniform, mesh, group } => {
                    pass.set_pipeline(&self.raster[*depth as usize]);
                    pass.set_bind_group(1, &self.uniform_group, &[*uniform]);
                    pass.set_bind_group(3, group, &[]);
                    pass.set_vertex_buffer(0, mesh.slice(..));
                    pass.set_index_buffer(self.grid_index.slice(..), wgpu::IndexFormat::Uint16);
                    pass.draw_indexed(0..self.grid_count, 0, 0..1);
                }
            }
        }
        items.len() as u32
    }
}

/// A buffer with these bytes.
pub fn buffer(device: &wgpu::Device, label: &str, bytes: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: bytes,
        usage: usage | wgpu::BufferUsages::COPY_DST,
    })
}

#[cfg(test)]
mod tests {
    /// The layer shaders parse and validate without a GPU (as `map.wgsl` in `gpu.rs`).
    #[test]
    fn shaders_validate() {
        let module = naga::front::wgsl::parse_str(include_str!("layers.wgsl")).expect("layers.wgsl parses");
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .expect("layers.wgsl validates");
    }
}
