// SPDX-License-Identifier: MIT
// Shaders of the host's layers (`layers/draw.rs`): polygons, lines and outlines (widened on the screen, so they keep
// their pixel width under any pitch), points (discs, rings, symbols at a fixed pixel size), text (the map's glyph
// atlas) and raster tiles. Group 0 is the map's (viewport, terrain exaggeration, glyph atlas); group 1 one draw's
// matrix and parameters; group 3 an image (the symbol atlas or a raster tile). Heights arrive in true metres and
// are exaggerated here.

struct Globals {
    viewport: vec2<f32>,
    atlas_size: vec2<f32>,
    // y: terrain exaggeration.
    params: vec4<f32>,
    ground: vec4<f32>,
    edge: vec4<f32>,
    window: vec4<f32>,
};

struct Draw {
    // Bucket or tile units (x, y in 0..4096), height in metres → clip space.
    matrix: mat4x4<f32>,
    // x: line width, y: width of selected lines (physical pixels), z: opacity.
    params: vec4<f32>,
    // Raster tiles: tile units / 4096 · xy + zw → texture coordinates.
    uv: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(2) var atlas: texture_2d<f32>;
@group(0) @binding(3) var atlas_sampler: sampler;
@group(1) @binding(0) var<uniform> draw: Draw;
@group(3) @binding(0) var image: texture_2d<f32>;
@group(3) @binding(1) var image_sampler: sampler;

fn place(p: vec3<f32>) -> vec4<f32> {
    return draw.matrix * vec4<f32>(p.xy, p.z * globals.params.y, 1.0);
}

struct ColorOut {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

// Polygons: the colour comes premultiplied by the layer's fill opacity.
@vertex
fn vs_layer_fill(@location(0) p: vec3<f32>, @location(1) color: vec4<f32>) -> ColorOut {
    var out: ColorOut;
    out.position = place(p);
    let a = color.a * draw.params.z;
    out.color = vec4<f32>(color.rgb * a, a);
    return out;
}

@fragment
fn fs_layer_color(in: ColorOut) -> @location(0) vec4<f32> {
    return in.color;
}

// Segments: one instance per segment, six vertices (two triangles) widened on the screen and lengthened by half
// the width at both ends, so that joints have no gaps. An end behind the camera is moved along the segment to
// just in front of it.
@vertex
fn vs_layer_segment(@builtin(vertex_index) i: u32, @location(0) a: vec3<f32>, @location(1) b: vec3<f32>,
                    @location(2) color: vec4<f32>, @location(3) flags: vec4<f32>) -> ColorOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, -1.0), vec2<f32>(0.0, 1.0), vec2<f32>(1.0, -1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 1.0), vec2<f32>(1.0, -1.0));
    let c = corners[i];
    var ca = place(a);
    var cb = place(b);
    let near = 1e-4;
    var out: ColorOut;
    out.color = vec4<f32>(0.0);
    if (ca.w < near && cb.w < near) {
        out.position = vec4<f32>(0.0, 0.0, -2.0, 1.0);
        return out;
    }
    if (ca.w < near) {
        ca = mix(ca, cb, (near - ca.w) / (cb.w - ca.w));
    }
    if (cb.w < near) {
        cb = mix(cb, ca, (near - cb.w) / (ca.w - cb.w));
    }
    let half_view = globals.viewport * 0.5;
    let sa = ca.xy / ca.w * half_view;
    let sb = cb.xy / cb.w * half_view;
    var dir = vec2<f32>(1.0, 0.0);
    if (distance(sa, sb) > 1e-4) {
        dir = normalize(sb - sa);
    }
    let normal = vec2<f32>(-dir.y, dir.x);
    var width = draw.params.x;
    if (flags.x > 0.5) {
        width = draw.params.y;
    }
    // Thinner than a pixel: one pixel, fainter.
    var alpha = color.a;
    if (width < 1.0) {
        alpha = alpha * width;
        width = 1.0;
    }
    let hw = width * 0.5;
    var p = mix(ca, cb, c.x);
    let offset = normal * c.y * hw + dir * (c.x * 2.0 - 1.0) * hw;
    p = vec4<f32>(p.xy + offset / half_view * p.w, p.zw);
    out.position = p;
    out.color = vec4<f32>(color.rgb * alpha, alpha);
    return out;
}

// Points: one instance per point or cluster, a quad around it in physical pixels.
struct PointOut {
    @builtin(position) position: vec4<f32>,
    // Pixels from the centre.
    @location(0) local: vec2<f32>,
    @location(1) @interpolate(flat) half_size: vec2<f32>,
    // x: 0 disc, 1 ring, 2 image, 3 shape in the feature's colour; y: outline width (physical pixels).
    @location(2) @interpolate(flat) mode: vec2<f32>,
    @location(3) @interpolate(flat) uv: vec4<f32>,
    @location(4) fill: vec4<f32>,
    @location(5) stroke: vec4<f32>,
};

@vertex
fn vs_layer_point(@builtin(vertex_index) i: u32, @location(0) pos: vec2<f32>, @location(1) half_size: vec2<f32>,
                  @location(2) extra: vec2<f32>, @location(3) uv: vec4<f32>, @location(4) fill: vec4<f32>,
                  @location(5) stroke: vec4<f32>, @location(6) stroke_width: f32) -> PointOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(-1.0, 1.0),
        vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0));
    let local = corners[i] * (half_size + vec2<f32>(1.0));
    // extra.x moves the symbol up by that many pixels (anchor at the bottom).
    let px = pos + vec2<f32>(0.0, -extra.x) + local;
    var out: PointOut;
    out.position = vec4<f32>(px.x / globals.viewport.x * 2.0 - 1.0, 1.0 - px.y / globals.viewport.y * 2.0, 0.0, 1.0);
    out.local = local;
    out.half_size = half_size;
    out.mode = vec2<f32>(extra.y, stroke_width);
    out.uv = uv;
    out.fill = fill;
    out.stroke = stroke;
    return out;
}

fn premultiplied(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(c.rgb * c.a, c.a);
}

@fragment
fn fs_layer_point(in: PointOut) -> @location(0) vec4<f32> {
    // Image coordinates first (sampled without derivatives: allowed in any control flow).
    let t = in.local / max(in.half_size, vec2<f32>(1e-3)) * 0.5 + 0.5;
    let texel = textureSampleLevel(image, image_sampler, mix(in.uv.xy, in.uv.zw, t) / vec2<f32>(textureDimensions(image)), 0.0);
    let inside = all(t >= vec2<f32>(0.0)) && all(t <= vec2<f32>(1.0));
    let mode = u32(in.mode.x + 0.5);
    if (mode >= 2u) {
        if (!inside) {
            discard;
        }
        if (mode == 2u) {
            return texel;
        }
        return premultiplied(in.fill) * texel.r + premultiplied(in.stroke) * texel.g;
    }
    let r = in.half_size.x;
    let d = length(in.local);
    let edge = clamp(r - d + 0.5, 0.0, 1.0);
    if (edge <= 0.0) {
        discard;
    }
    var c: vec4<f32>;
    if (mode == 1u) {
        // A ring of the fill colour around an inside of the outline colour.
        let ring = max(2.0, r * 0.3);
        c = mix(in.fill, in.stroke, clamp(r - ring - d + 0.5, 0.0, 1.0));
    } else {
        c = mix(in.stroke, in.fill, clamp(r - in.mode.y - d + 0.5, 0.0, 1.0));
    }
    return premultiplied(c) * edge;
}

// Text in the map's glyph atlas (as the map's own labels: red coverage, green halo).
struct TextOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) halo: vec4<f32>,
};

@vertex
fn vs_layer_text(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) color: vec4<f32>,
                 @location(3) halo: vec4<f32>) -> TextOut {
    var out: TextOut;
    out.position = vec4<f32>(pos.x / globals.viewport.x * 2.0 - 1.0, 1.0 - pos.y / globals.viewport.y * 2.0, 0.0, 1.0);
    out.uv = uv / globals.atlas_size;
    out.color = color;
    out.halo = halo;
    return out;
}

@fragment
fn fs_layer_text(in: TextOut) -> @location(0) vec4<f32> {
    let t = textureSampleLevel(atlas, atlas_sampler, in.uv, 0.0);
    let text = t.r * in.color.a;
    let halo = t.g * in.halo.a * (1.0 - text);
    return vec4<f32>(in.color.rgb * text + in.halo.rgb * halo, text + halo);
}

// Raster tiles: a 17 × 17 grid over the tile, lifted onto the terrain.
struct RasterOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_layer_raster(@location(0) p: vec3<f32>) -> RasterOut {
    var out: RasterOut;
    out.position = place(p);
    out.uv = p.xy / 4096.0 * draw.uv.xy + draw.uv.zw;
    return out;
}

@fragment
fn fs_layer_raster(in: RasterOut) -> @location(0) vec4<f32> {
    // The tile's pixels are premultiplied.
    return textureSampleLevel(image, image_sampler, in.uv, 0.0) * draw.params.z;
}
