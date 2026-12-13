// SPDX-License-Identifier: MIT
//! Everything that talks to wgpu: pipelines, buffers per tile, the glyph atlas texture, and a frame's passes.
//!
//! A frame: clear, the ground mesh of all tiles (over their terrain, writing depth), fills of all tiles, line
//! casings of all tiles, lines of all tiles (so no tile's casing covers a neighbour's road), buildings
//! (depth-tested), labels. Fills and lines test depth against the ground (hills hide what lies behind them) but do
//! not write it, so they are drawn in that order; each tile is cut to its square in the fragment shader. A tile's matrix (tile units to clip space, with perspective)
//! comes from a per-tile uniform (dynamic offset) computed in f64 on the CPU, so there is no float jitter.

use birdokulo_map_format::{
    BUILDING_VERTEX_LEN, FILL_VERTEX_LEN, LINE_VERTEX_LEN, LabelView, LineLabelView, TERRAIN_SIZE, TERRAIN_STEP,
    TerrainGrid, TileId, TileView,
};
use wgpu::util::DeviceExt;

use crate::style::StyleTable;
use crate::text::{ATLAS_SIZE, Atlas, TEXT_VERTEX_LEN, TextVertex};

/// Multisampling for smooth edges (WebGL 2 and every native backend support 4).
pub const SAMPLE_COUNT: u32 = 4;
/// Stride of per-tile uniforms (the minimum dynamic offset alignment wgpu guarantees).
const TILE_UNIFORM_STRIDE: u64 = 256;
/// Bytes of a tile uniform: matrix, clip rectangle, parameters, camera position, light matrix.
const TILE_UNIFORM_LEN: u64 = 176;
/// Bytes of a tile's terrain uniform (17 × 17 heights, padded to whole `vec4`s) and its stride.
const RELIEF_LEN: u64 = 73 * 16;
const RELIEF_STRIDE: u64 = 1280;
/// Bytes of the globals: viewport, atlas size, parameters, ground colour, edge colour, window colour.
const GLOBALS_LEN: u64 = 80;
/// Side of the shadow map in texels (less where the device allows less).
const SHADOW_SIZE: u32 = 4096;
/// The depth buffer (ground and buildings); WebGL 2 has it too.
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

pub struct GpuTile {
    fill_vertices: Option<wgpu::Buffer>,
    fill_indices: Option<wgpu::Buffer>,
    pub fill_count: u32,
    line_vertices: Option<wgpu::Buffer>,
    line_indices: Option<wgpu::Buffer>,
    pub line_count: u32,
    building_vertices: Option<wgpu::Buffer>,
    building_indices: Option<wgpu::Buffer>,
    pub building_count: u32,
    /// The buildings' outline edges: pairs of `u32` indices into the building vertices.
    edge_indices: Option<wgpu::Buffer>,
    pub edge_count: u32,
    /// Sources the tile needs named (`birdokulo_map_format::SOURCES`).
    pub flags: u32,
    index_format: wgpu::IndexFormat,
    pub labels: Vec<LabelView>,
    pub line_labels: Vec<LineLabelView>,
    /// The terrain grid (heights read by the CPU for labels and the camera), and as the shader reads it.
    pub terrain: Option<TerrainGrid>,
    relief: Option<Vec<u8>>,
    pub last_used: u64,
    /// Distance along its line of every line vertex (tile units, `f32`): the second vertex stream of lines, for
    /// dashes (`dash.rs`).
    along: Option<wgpu::Buffer>,
    /// Heights of the buildings per cell, for labels they hide (`occlusion.rs`).
    pub roofs: Option<crate::occlusion::Roofs>,
    /// Bytes the tile holds: its GPU buffers and the CPU copies of labels, terrain and roofs (an estimate).
    pub bytes: u64,
}

/// One tile to draw: its matrix (tile units and metres to clip space, column-major), the part of it to draw (tile
/// units), physical pixels per tile unit at the centre, and how far its buildings have grown (0 to 1).
pub struct Draw {
    pub id: TileId,
    pub matrix: [f32; 16],
    pub clip: [f32; 4],
    pub px_per_unit: f32,
    pub buildings: f32,
    /// Buildings as flat footprints (2D).
    pub footprints: bool,
    /// Tile units per metre.
    pub units_per_metre: f32,
    /// The camera in tile units (x, y, height).
    pub eye: [f32; 3],
    /// Tile units and metres to the shadow map (x, y in -1..1, depth in 0..1), column-major.
    pub light: [f32; 16],
}

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    msaa: wgpu::TextureView,
    depth: wgpu::TextureView,
    size: (u32, u32),
    ground: wgpu::RenderPipeline,
    ground_vertices: wgpu::Buffer,
    ground_indices: wgpu::Buffer,
    ground_count: u32,
    fill: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
    building: wgpu::RenderPipeline,
    edge: wgpu::RenderPipeline,
    text: wgpu::RenderPipeline,
    /// Depth of the buildings as the light sees them, and the pass that draws it.
    shadow: wgpu::RenderPipeline,
    shadow_map: wgpu::TextureView,
    /// The shadow map belongs to the [`crate::MapContext`] and is shared by its maps (not counted in `fixed_bytes`).
    shadow_shared: bool,
    shadow_group: wgpu::BindGroup,
    globals: wgpu::Buffer,
    timer: Option<Timer>,
    style: wgpu::Buffer,
    atlas: wgpu::Texture,
    global_group: wgpu::BindGroup,
    tile_layout: wgpu::BindGroupLayout,
    tile_uniforms: wgpu::Buffer,
    relief_uniforms: wgpu::Buffer,
    tile_group: wgpu::BindGroup,
    tile_capacity: u64,
    text_vertices: wgpu::Buffer,
    text_capacity: u64,
    /// The host's layers (`layers::draw`).
    pub(crate) layers: crate::layers::draw::Pipelines,
}

fn msaa_view(device: &wgpu::Device, format: wgpu::TextureFormat, (w, h): (u32, u32)) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("birdokulo-map attachment"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: SAMPLE_COUNT,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

fn uniform_entry(binding: u32, dynamic: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic,
            min_binding_size: None,
        },
        count: None,
    }
}

/// The shadow map: depth of the buildings as the light sees them, drawn anew at the start of every frame that has
/// shadows, so maps drawn one after the other on one queue can share it ([`crate::MapContext`]).
pub(crate) fn shadow_map(device: &wgpu::Device) -> wgpu::TextureView {
    let side = SHADOW_SIZE.min(device.limits().max_texture_dimension_2d);
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("birdokulo-map shadow map"),
            size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

impl Gpu {
    /// Pipelines, buffers and attachments for a map; the shadow map of a context, or (`None`) one of its own.
    pub(crate) fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        shared_shadow_map: Option<wgpu::TextureView>,
    ) -> Gpu {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("birdokulo-map shaders"),
            source: wgpu::ShaderSource::Wgsl(include_str!("map.wgsl").into()),
        });
        let global_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("birdokulo-map globals"),
            entries: &[
                uniform_entry(0, false),
                uniform_entry(1, false),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let tile_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("birdokulo-map tile"),
            entries: &[uniform_entry(0, true), uniform_entry(1, true)],
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("birdokulo-map globals"),
            size: GLOBALS_LEN,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let style = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("birdokulo-map style"),
            size: (crate::style::SLOTS * 48) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let atlas = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("birdokulo-map glyphs"),
            size: wgpu::Extent3d { width: ATLAS_SIZE, height: ATLAS_SIZE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("birdokulo-map glyphs"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let atlas_view = atlas.create_view(&wgpu::TextureViewDescriptor::default());
        let global_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("birdokulo-map globals"),
            layout: &global_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: style.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&atlas_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&sampler) },
            ],
        });
        let shadow_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("birdokulo-map shadow map"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let shadow_shared = shared_shadow_map.is_some();
        let shadow_map = shared_shadow_map.unwrap_or_else(|| shadow_map(&device));
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("birdokulo-map shadow map"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let shadow_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("birdokulo-map shadow map"),
            layout: &shadow_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&shadow_map) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&shadow_sampler) },
            ],
        });
        let map_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("birdokulo-map tiles"),
            bind_group_layouts: &[Some(&global_layout), Some(&tile_layout), Some(&shadow_layout)],
            immediate_size: 0,
        });
        let caster_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("birdokulo-map shadow casters"),
            bind_group_layouts: &[Some(&global_layout), Some(&tile_layout)],
            immediate_size: 0,
        });
        let text_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("birdokulo-map text"),
            bind_group_layouts: &[Some(&global_layout)],
            immediate_size: 0,
        });
        let target = [Some(wgpu::ColorTargetState {
            format,
            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        })];
        // Labels ignore depth; fills and lines test it (drawn in order on the ground); the ground and buildings
        // test and write it.
        let flat = wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: Default::default(),
            bias: Default::default(),
        };
        let solid = wgpu::DepthStencilState {
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            ..flat.clone()
        };
        let laid = wgpu::DepthStencilState { depth_write_enabled: Some(false), ..solid.clone() };
        let pipeline = |label: &str,
                        layout: &wgpu::PipelineLayout,
                        vs: &str,
                        fs: &str,
                        buffer: wgpu::VertexBufferLayout<'_>| {
            let depth = match vs {
                "vs_building" | "vs_ground" => solid.clone(),
                "vs_fill" | "vs_line" | "vs_edge" => laid.clone(),
                _ => flat.clone(),
            };
            let topology =
                if vs == "vs_edge" { wgpu::PrimitiveTopology::LineList } else { wgpu::PrimitiveTopology::TriangleList };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[Some(buffer)],
                },
                primitive: wgpu::PrimitiveState { topology, ..Default::default() },
                depth_stencil: Some(depth),
                multisample: wgpu::MultisampleState { count: SAMPLE_COUNT, ..Default::default() },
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
        let ground = pipeline(
            "birdokulo-map ground",
            &map_layout,
            "vs_ground",
            "fs_ground",
            wgpu::VertexBufferLayout {
                array_stride: 8,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Sint16x4],
            },
        );
        let (ground_vertices, ground_indices, ground_count) = ground_mesh(&device);
        let fill = pipeline(
            "birdokulo-map fill",
            &map_layout,
            "vs_fill",
            "fs_ground",
            wgpu::VertexBufferLayout {
                array_stride: FILL_VERTEX_LEN as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Sint16x2, 1 => Uint16x2],
            },
        );
        // Lines read two streams: the tile's vertices and their distances along the line (for dashes).
        let line = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("birdokulo-map line"),
            layout: Some(&map_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_line"),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: LINE_VERTEX_LEN as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Sint16x2, 1 => Sint8x4],
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: 4,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![2 => Float32],
                    }),
                ],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(laid.clone()),
            multisample: wgpu::MultisampleState { count: SAMPLE_COUNT, ..Default::default() },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_ground"),
                compilation_options: Default::default(),
                targets: &target,
            }),
            multiview_mask: None,
            cache: None,
        });
        let building = pipeline(
            "birdokulo-map building",
            &map_layout,
            "vs_building",
            "fs_building",
            wgpu::VertexBufferLayout {
                array_stride: BUILDING_VERTEX_LEN as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Sint16x2, 1 => Uint16x2],
            },
        );
        let edge = pipeline(
            "birdokulo-map building edge",
            &map_layout,
            "vs_edge",
            "fs_edge",
            wgpu::VertexBufferLayout {
                array_stride: BUILDING_VERTEX_LEN as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Sint16x2, 1 => Uint16x2],
            },
        );
        // Buildings into the shadow map: depth only, single-sampled, pushed back a little where faces slope away
        // from the light so that lit faces do not shadow themselves.
        let shadow = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("birdokulo-map shadow casters"),
            layout: Some(&caster_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_shadow"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: BUILDING_VERTEX_LEN as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Sint16x2, 1 => Uint16x2],
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: wgpu::DepthBiasState { constant: 0, slope_scale: 1.5, clamp: 0.0 },
            }),
            multisample: Default::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        });
        let text = pipeline(
            "birdokulo-map text",
            &text_layout,
            "vs_text",
            "fs_text",
            wgpu::VertexBufferLayout {
                array_stride: TEXT_VERTEX_LEN as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4, 3 => Unorm8x4],
            },
        );
        let timer = device.features().contains(wgpu::Features::TIMESTAMP_QUERY).then(|| Timer::new(&device, &queue));
        let tile_capacity = 64;
        let (tile_uniforms, relief_uniforms, tile_group) = Self::tile_buffer(&device, &tile_layout, tile_capacity);
        let text_capacity = 4096 * TEXT_VERTEX_LEN as u64;
        let text_vertices = Self::text_buffer(&device, text_capacity);
        let size = (width, height);
        let layers = crate::layers::draw::Pipelines::new(&device, format, &global_layout, &shadow_layout);
        Gpu {
            msaa: msaa_view(&device, format, size),
            depth: msaa_view(&device, DEPTH_FORMAT, size),
            device,
            queue,
            format,
            size,
            ground,
            ground_vertices,
            ground_indices,
            ground_count,
            fill,
            line,
            building,
            edge,
            text,
            shadow,
            shadow_map,
            shadow_shared,
            shadow_group,
            globals,
            timer,
            style,
            atlas,
            global_group,
            tile_layout,
            tile_uniforms,
            relief_uniforms,
            tile_group,
            tile_capacity,
            text_vertices,
            text_capacity,
            layers,
        }
    }

    /// Uniforms for `n` tile passes (two per tile: casing and line) and as many terrain grids.
    fn tile_buffer(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        n: u64,
    ) -> (wgpu::Buffer, wgpu::Buffer, wgpu::BindGroup) {
        let uniform = |label, size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let buffer = uniform("birdokulo-map tile uniforms", n * TILE_UNIFORM_STRIDE);
        let relief = uniform("birdokulo-map terrain uniforms", n * RELIEF_STRIDE);
        fn entry(binding: u32, buffer: &wgpu::Buffer, size: u64) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(size),
                }),
            }
        }
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("birdokulo-map tile uniforms"),
            layout,
            entries: &[entry(0, &buffer, TILE_UNIFORM_LEN), entry(1, &relief, RELIEF_LEN)],
        });
        (buffer, relief, group)
    }

    fn text_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("birdokulo-map text vertices"),
            size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if self.size != (width, height) {
            self.size = (width, height);
            self.msaa = msaa_view(&self.device, self.format, self.size);
            self.depth = msaa_view(&self.device, DEPTH_FORMAT, self.size);
        }
    }

    /// Uploads a checked tile's buffers as they are in the file.
    pub fn upload(&self, bytes: &[u8], view: &TileView, frame: u64) -> GpuTile {
        let buffer = |range: &std::ops::Range<usize>, usage, label| {
            (!range.is_empty()).then(|| {
                self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents: &bytes[range.clone()],
                    usage,
                })
            })
        };
        let n = |range: &std::ops::Range<usize>| (range.len() / view.index_len) as u32;
        let along =
            crate::dash::along(&bytes[view.line_vertices.clone()], &bytes[view.line_indices.clone()], view.index_len);
        let roofs = crate::occlusion::Roofs::from_buildings(
            &bytes[view.building_vertices.clone()],
            &bytes[view.building_indices.clone()],
            view.index_len,
        );
        let edges = crate::edges::outline(
            &bytes[view.building_vertices.clone()],
            &bytes[view.building_indices.clone()],
            view.index_len,
            units_per_metre(view.id) as f32,
        );
        let labels_bytes: usize = view.labels.iter().map(|l| std::mem::size_of_val(l) + l.name.len()).sum::<usize>()
            + view
                .line_labels
                .iter()
                .map(|l| std::mem::size_of_val(l) + l.name.len() + l.points.len() * 4)
                .sum::<usize>();
        let tile_bytes = [
            &view.fill_vertices,
            &view.fill_indices,
            &view.line_vertices,
            &view.line_indices,
            &view.building_vertices,
            &view.building_indices,
        ]
        .iter()
        .map(|r| r.len() as u64)
        .sum::<u64>()
            + edges.len() as u64 * 4
            + along.len() as u64 * 4
            + labels_bytes as u64
            + if view.terrain.is_some() { RELIEF_LEN + (TERRAIN_SIZE * TERRAIN_SIZE * 8) as u64 } else { 0 }
            + roofs.as_ref().map_or(0, |r| r.bytes());
        GpuTile {
            bytes: tile_bytes,
            along: (!along.is_empty()).then(|| {
                self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("line distances"),
                    contents: &along.iter().flat_map(|d| d.to_le_bytes()).collect::<Vec<u8>>(),
                    usage: wgpu::BufferUsages::VERTEX,
                })
            }),
            roofs,
            edge_indices: (!edges.is_empty()).then(|| {
                self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("edge indices"),
                    contents: &edges.iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<u8>>(),
                    usage: wgpu::BufferUsages::INDEX,
                })
            }),
            edge_count: edges.len() as u32,
            fill_vertices: buffer(&view.fill_vertices, wgpu::BufferUsages::VERTEX, "fill vertices"),
            fill_indices: buffer(&view.fill_indices, wgpu::BufferUsages::INDEX, "fill indices"),
            fill_count: n(&view.fill_indices),
            line_vertices: buffer(&view.line_vertices, wgpu::BufferUsages::VERTEX, "line vertices"),
            line_indices: buffer(&view.line_indices, wgpu::BufferUsages::INDEX, "line indices"),
            line_count: n(&view.line_indices),
            building_vertices: buffer(&view.building_vertices, wgpu::BufferUsages::VERTEX, "building vertices"),
            building_indices: buffer(&view.building_indices, wgpu::BufferUsages::INDEX, "building indices"),
            building_count: n(&view.building_indices),
            flags: view.flags,
            index_format: if view.index_len == 2 { wgpu::IndexFormat::Uint16 } else { wgpu::IndexFormat::Uint32 },
            labels: view.labels.clone(),
            line_labels: view.line_labels.clone(),
            relief: view.terrain.as_ref().map(|t| {
                let mut out = vec![0u8; RELIEF_LEN as usize];
                for j in 0..TERRAIN_SIZE {
                    for i in 0..TERRAIN_SIZE {
                        let k = (j * TERRAIN_SIZE + i) * 4;
                        out[k..k + 4].copy_from_slice(&(t.sample(i, j) as f32).to_le_bytes());
                    }
                }
                out
            }),
            terrain: view.terrain.clone(),
            last_used: frame,
        }
    }

    /// Records and submits one frame; returns the number of draw calls.
    pub fn render<'a>(
        &mut self,
        target: &wgpu::TextureView,
        draws: &[Draw],
        tile: impl Fn(TileId) -> Option<&'a GpuTile>,
        style: &StyleTable,
        atlas: &mut Atlas,
        text: &[TextVertex],
    ) -> u32 {
        let (w, h) = self.size;
        const EXTENT: f32 = birdokulo_map_format::EXTENT as f32;
        let mut globals = Vec::with_capacity(GLOBALS_LEN as usize);
        let [r, g, b, a] = style.background;
        let [er, eg, eb, ea] = style.edges;
        let [wr, wg, wb, wa] = style.windows;
        for f in [
            w as f32,
            h as f32,
            ATLAS_SIZE as f32,
            ATLAS_SIZE as f32,
            style.data_colour_mix,
            style.exaggeration,
            style.hillshade,
            style.shadows,
            r,
            g,
            b,
            a,
            er,
            eg,
            eb,
            ea,
            wr,
            wg,
            wb,
            wa,
        ] {
            globals.extend_from_slice(&f.to_le_bytes());
        }
        self.queue.write_buffer(&self.globals, 0, &globals);
        self.queue.write_buffer(&self.style, 0, &style.as_bytes());
        if let Some((y0, y1)) = atlas.dirty.take() {
            let start = (y0 * ATLAS_SIZE * 4) as usize;
            let end = (y1 * ATLAS_SIZE * 4) as usize;
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.atlas,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: 0, y: y0, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &atlas.pixels[start..end],
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(ATLAS_SIZE * 4), rows_per_image: None },
                wgpu::Extent3d { width: ATLAS_SIZE, height: y1 - y0, depth_or_array_layers: 1 },
            );
        }

        // Two uniforms per tile: casing pass and line pass.
        let needed = (draws.len() as u64 * 2).max(1);
        if needed > self.tile_capacity {
            self.tile_capacity = needed.next_power_of_two();
            (self.tile_uniforms, self.relief_uniforms, self.tile_group) =
                Self::tile_buffer(&self.device, &self.tile_layout, self.tile_capacity);
        }
        let mut relief = vec![0u8; (draws.len().max(1) as u64 * RELIEF_STRIDE) as usize];
        for (i, d) in draws.iter().enumerate() {
            if let Some(r) = tile(d.id).and_then(|t| t.relief.as_ref()) {
                let at = i * RELIEF_STRIDE as usize;
                relief[at..at + r.len()].copy_from_slice(r);
            }
        }
        self.queue.write_buffer(&self.relief_uniforms, 0, &relief);
        let offsets = |i: usize, pass: u64| {
            [((i as u64 * 2 + pass) * TILE_UNIFORM_STRIDE) as u32, (i as u64 * RELIEF_STRIDE) as u32]
        };
        let mut uniforms = vec![0u8; (needed * TILE_UNIFORM_STRIDE) as usize];
        for (i, d) in draws.iter().enumerate() {
            for pass in 0..2 {
                let at = (i * 2 + pass) * TILE_UNIFORM_STRIDE as usize;
                let params = [d.px_per_unit, pass as f32, d.buildings, d.units_per_metre];
                let eye = [d.eye[0], d.eye[1], d.eye[2], if d.footprints { 1.0 } else { 0.0 }];
                for (k, f) in d.matrix.iter().chain(&d.clip).chain(&params).chain(&eye).chain(&d.light).enumerate() {
                    uniforms[at + k * 4..at + k * 4 + 4].copy_from_slice(&f.to_le_bytes());
                }
            }
        }
        self.queue.write_buffer(&self.tile_uniforms, 0, &uniforms);

        let mut text_bytes = Vec::with_capacity(text.len() * TEXT_VERTEX_LEN);
        for v in text {
            v.write(&mut text_bytes);
        }
        if text_bytes.len() as u64 > self.text_capacity {
            self.text_capacity = (text_bytes.len() as u64).next_power_of_two();
            self.text_vertices = Self::text_buffer(&self.device, self.text_capacity);
        }
        if !text_bytes.is_empty() {
            self.queue.write_buffer(&self.text_vertices, 0, &text_bytes);
        }

        // A reading of an earlier frame may have come back; time this frame if none is pending.
        let _ = self.device.poll(wgpu::PollType::Poll);
        let timed = self.timer.as_mut().is_some_and(Timer::collect);
        let timing = self.timer.as_ref().filter(|_| timed);
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        let mut calls = 0;
        // The shadow map: buildings as the light sees them (cleared to "nothing", so no shadows where none are
        // drawn).
        let draws_buildings = |d: &&Draw| d.buildings > 0.0 && d.clip == [0.0, 0.0, EXTENT, EXTENT] && !d.footprints;
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("birdokulo-map shadow map"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.shadow_map,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if style.shadows > 0.0 {
                pass.set_pipeline(&self.shadow);
                pass.set_bind_group(0, &self.global_group, &[]);
                for (i, d) in draws.iter().enumerate().filter(|(_, d)| draws_buildings(d)) {
                    let Some(t) = tile(d.id) else { continue };
                    let (Some(v), Some(ix)) = (&t.building_vertices, &t.building_indices) else { continue };
                    pass.set_bind_group(1, &self.tile_group, &offsets(i, 0));
                    pass.set_vertex_buffer(0, v.slice(..));
                    pass.set_index_buffer(ix.slice(..), t.index_format);
                    pass.draw_indexed(0..t.building_count, 0, 0..1);
                    calls += 1;
                }
            }
        }
        {
            let [r, g, b, a] = style.background.map(f64::from);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("birdokulo-map frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.msaa,
                    depth_slice: None,
                    resolve_target: Some(target),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: timing.map(|t| wgpu::RenderPassTimestampWrites {
                    query_set: &t.set,
                    beginning_of_pass_write_index: Some(0),
                    end_of_pass_write_index: Some(1),
                }),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.global_group, &[]);
            pass.set_bind_group(2, &self.shadow_group, &[]);
            // The ground.
            pass.set_pipeline(&self.ground);
            pass.set_vertex_buffer(0, self.ground_vertices.slice(..));
            pass.set_index_buffer(self.ground_indices.slice(..), wgpu::IndexFormat::Uint16);
            for (i, d) in draws.iter().enumerate() {
                if tile(d.id).is_none() {
                    continue;
                }
                pass.set_bind_group(1, &self.tile_group, &offsets(i, 0));
                pass.draw_indexed(0..self.ground_count, 0, 0..1);
                calls += 1;
            }
            // Fills.
            pass.set_pipeline(&self.fill);
            for (i, d) in draws.iter().enumerate() {
                let Some(t) = tile(d.id) else { continue };
                let (Some(v), Some(ix)) = (&t.fill_vertices, &t.fill_indices) else { continue };
                pass.set_bind_group(1, &self.tile_group, &offsets(i, 0));
                pass.set_vertex_buffer(0, v.slice(..));
                pass.set_index_buffer(ix.slice(..), t.index_format);
                pass.draw_indexed(0..t.fill_count, 0, 0..1);
                calls += 1;
            }
            // Casings, then lines.
            pass.set_pipeline(&self.line);
            for line_pass in 0..2u64 {
                for (i, d) in draws.iter().enumerate() {
                    let Some(t) = tile(d.id) else { continue };
                    let (Some(v), Some(ix), Some(along)) = (&t.line_vertices, &t.line_indices, &t.along) else {
                        continue;
                    };
                    pass.set_bind_group(1, &self.tile_group, &offsets(i, line_pass));
                    pass.set_vertex_buffer(0, v.slice(..));
                    pass.set_vertex_buffer(1, along.slice(..));
                    pass.set_index_buffer(ix.slice(..), t.index_format);
                    pass.draw_indexed(0..t.line_count, 0, 0..1);
                    calls += 1;
                }
            }
            // The host's layers on the ground (below the buildings).
            calls += self.layers.draw(&mut pass, crate::layers::draw::Stage::Ground);
            // Buildings (a parent standing in for a child draws none: they would show twice or be cut).
            pass.set_pipeline(&self.building);
            for (i, d) in draws.iter().enumerate() {
                let Some(t) = tile(d.id) else { continue };
                let (Some(v), Some(ix)) = (&t.building_vertices, &t.building_indices) else { continue };
                if d.buildings <= 0.0 || d.clip != [0.0, 0.0, EXTENT, EXTENT] {
                    continue;
                }
                pass.set_bind_group(1, &self.tile_group, &offsets(i, 0));
                pass.set_vertex_buffer(0, v.slice(..));
                pass.set_index_buffer(ix.slice(..), t.index_format);
                pass.draw_indexed(0..t.building_count, 0, 0..1);
                calls += 1;
            }
            // Their outlines, over the same vertices.
            if style.edges[3] > 0.0 {
                pass.set_pipeline(&self.edge);
                for (i, d) in draws.iter().enumerate() {
                    let Some(t) = tile(d.id) else { continue };
                    let (Some(v), Some(ix)) = (&t.building_vertices, &t.edge_indices) else { continue };
                    if d.buildings <= 0.0 || d.clip != [0.0, 0.0, EXTENT, EXTENT] {
                        continue;
                    }
                    pass.set_bind_group(1, &self.tile_group, &offsets(i, 0));
                    pass.set_vertex_buffer(0, v.slice(..));
                    pass.set_index_buffer(ix.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..t.edge_count, 0, 0..1);
                    calls += 1;
                }
            }
            // The host's points below the labels.
            calls += self.layers.draw(&mut pass, crate::layers::draw::Stage::Points);
            // Labels and marker.
            if !text.is_empty() {
                pass.set_pipeline(&self.text);
                pass.set_vertex_buffer(0, self.text_vertices.slice(..text_bytes.len() as u64));
                pass.draw(0..text.len() as u32, 0..1);
                calls += 1;
            }
            // The host's layers above the labels.
            calls += self.layers.draw(&mut pass, crate::layers::draw::Stage::Top);
        }
        if let Some(t) = timing {
            encoder.resolve_query_set(&t.set, 0..2, &t.resolve, 0);
            encoder.copy_buffer_to_buffer(&t.resolve, 0, &t.read, 0, 16);
        }
        self.queue.submit([encoder.finish()]);
        if let Some(t) = timing {
            t.start_read();
        }
        calls
    }

    /// The format the map draws into.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    /// Bytes of what the map holds whatever it shows (an estimate from the sizes): attachments, shadow map, glyph
    /// atlas texture, uniform and text buffers, the ground mesh.
    pub fn fixed_bytes(&self) -> u64 {
        let (w, h) = (self.size.0 as u64, self.size.1 as u64);
        let texel = self.format.block_copy_size(None).unwrap_or(4) as u64;
        let side =
            if self.shadow_shared { 0 } else { SHADOW_SIZE.min(self.device.limits().max_texture_dimension_2d) as u64 };
        w * h * SAMPLE_COUNT as u64 * (texel + 4)
            + side * side * 4
            + (ATLAS_SIZE as u64).pow(2) * 4
            + self.tile_capacity * (TILE_UNIFORM_STRIDE + RELIEF_STRIDE)
            + self.text_capacity
            + GLOBALS_LEN
            + (crate::style::SLOTS * 48) as u64
            + self.ground_vertices.size()
            + self.ground_indices.size()
    }

    /// GPU milliseconds of the last frame whose timestamps came back.
    pub fn gpu_ms(&self) -> Option<f64> {
        self.timer.as_ref().and_then(|t| t.last_ms)
    }
}

/// The ground mesh all tiles share: the terrain grid's points, two triangles per cell (split along the same
/// diagonal as the terrain), and a skirt around the edge (`z = 1`: the shader lowers it).
/// Tile units per metre on the ground at a tile's centre (Web Mercator).
pub fn units_per_metre(id: TileId) -> f64 {
    let n = (1u64 << id.z) as f64;
    let lat =
        std::f64::consts::FRAC_PI_2 - 2.0 * (std::f64::consts::PI * (2.0 * (id.y as f64 + 0.5) / n - 1.0)).exp().atan();
    n * birdokulo_map_format::EXTENT as f64 / (crate::EARTH_CIRCUMFERENCE * lat.cos())
}

fn ground_mesh(device: &wgpu::Device) -> (wgpu::Buffer, wgpu::Buffer, u32) {
    let n = TERRAIN_SIZE as u16;
    let mut vertices: Vec<u8> = Vec::new();
    let mut push = |i: u16, j: u16, skirt: i16| {
        for v in [(i as i32 * TERRAIN_STEP) as i16, (j as i32 * TERRAIN_STEP) as i16, skirt, 0] {
            vertices.extend_from_slice(&v.to_le_bytes());
        }
    };
    for j in 0..n {
        for i in 0..n {
            push(i, j, 0);
        }
    }
    // The edge, clockwise from the top left, once on the ground and once lowered.
    let mut edge: Vec<(u16, u16)> = Vec::new();
    edge.extend((0..n - 1).map(|i| (i, 0)));
    edge.extend((0..n - 1).map(|j| (n - 1, j)));
    edge.extend((1..n).rev().map(|i| (i, n - 1)));
    edge.extend((1..n).rev().map(|j| (0, j)));
    let skirt = n * n;
    for (i, j) in &edge {
        push(*i, *j, 1);
    }
    let mut indices: Vec<u16> = Vec::new();
    for j in 0..n - 1 {
        for i in 0..n - 1 {
            let (a, b, c, d) = (j * n + i, j * n + i + 1, (j + 1) * n + i, (j + 1) * n + i + 1);
            indices.extend_from_slice(&[a, b, d, a, d, c]);
        }
    }
    for k in 0..edge.len() {
        let next = (k + 1) % edge.len();
        let (top0, top1) = (edge[k].1 * n + edge[k].0, edge[next].1 * n + edge[next].0);
        let (low0, low1) = (skirt + k as u16, skirt + next as u16);
        indices.extend_from_slice(&[top0, low0, top1, top1, low0, low1]);
    }
    let bytes: Vec<u8> = indices.iter().flat_map(|i| i.to_le_bytes()).collect();
    let buffer = |contents: &[u8], usage, label| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents, usage })
    };
    (
        buffer(&vertices, wgpu::BufferUsages::VERTEX, "birdokulo-map ground vertices"),
        buffer(&bytes, wgpu::BufferUsages::INDEX, "birdokulo-map ground indices"),
        indices.len() as u32,
    )
}

/// Timestamp queries around the render pass, read back without waiting: a frame is timed only while no earlier
/// reading is pending.
struct Timer {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
    /// 0 idle, 1 waiting for the mapping, 2 mapped.
    state: std::sync::Arc<std::sync::atomic::AtomicU8>,
    period_ns: f32,
    last_ms: Option<f64>,
}

impl Timer {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Timer {
        let buffer = |label, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: 16,
                usage,
                mapped_at_creation: false,
            })
        };
        Timer {
            set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("birdokulo-map timer"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolve: buffer(
                "birdokulo-map timer resolve",
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            ),
            read: buffer("birdokulo-map timer read", wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
            state: Default::default(),
            period_ns: queue.get_timestamp_period(),
            last_ms: None,
        }
    }

    /// Takes a finished reading; true if this frame may be timed.
    fn collect(&mut self) -> bool {
        use std::sync::atomic::Ordering;
        match self.state.load(Ordering::Acquire) {
            2 => {
                if let Ok(data) = self.read.slice(..).get_mapped_range() {
                    let t0 = u64::from_le_bytes(data[0..8].try_into().unwrap_or_default());
                    let t1 = u64::from_le_bytes(data[8..16].try_into().unwrap_or_default());
                    if t1 > t0 {
                        self.last_ms = Some((t1 - t0) as f64 * self.period_ns as f64 / 1e6);
                    }
                }
                self.read.unmap();
                self.state.store(0, Ordering::Release);
                true
            }
            0 => true,
            _ => false,
        }
    }

    fn start_read(&self) {
        use std::sync::atomic::Ordering;
        self.state.store(1, Ordering::Release);
        let state = self.state.clone();
        self.read.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            state.store(if r.is_ok() { 2 } else { 0 }, Ordering::Release);
        });
    }
}

#[cfg(test)]
mod tests {
    /// The shaders parse and validate without a GPU (a reserved word or a type error would otherwise only show when
    /// an app starts). Naga does not check uniformity (derivatives such as `fwidth` only in uniform control flow);
    /// browsers do – check the web demo too.
    #[test]
    fn shaders_validate() {
        let module = naga::front::wgsl::parse_str(include_str!("map.wgsl")).expect("map.wgsl parses");
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .expect("map.wgsl validates");
    }
}
