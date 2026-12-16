// SPDX-License-Identifier: MIT
// Shaders of the host's layers (`layers/draw.rs`): polygons, lines and outlines (widened on the screen, so they keep
// their pixel width under any pitch), points (discs, rings, symbols at a fixed pixel size), text (the map's glyph
// atlas) and raster tiles. Group 0 is the map's (viewport, terrain exaggeration, glyph atlas); group 1 one draw's
// matrix and parameters; group 3 an image (the symbol atlas or a raster tile). Heights arrive in true metres and
// are exaggerated here.
//
// Depth (since 0.2.6): in 3D a layer is tested against the depth of the ground and the buildings, without writing
// it. For the test each point is moved towards the camera along its ray (`lifted`) – by a fixed distance, so that
// buildings near a point (a shop in a house, a pin in a street) do not hide it while hills do, and by 0.3 % of the
// distance, so that features lying on the ground win against the ground mesh. Points are projected here too, from
// their position in a tile's units: the host's points need no work per frame on the CPU – since 0.3.0 neither do
// clusters and their counts (`vs_layer_glyph`).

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
    // x: how far points move towards the camera for the depth test (physical pixels; 0: no test), y: the camera's
    // distance from the centre of the screen (physical pixels), z, w: the projection's depth factor and near plane.
    depth: vec4<f32>,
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

// A clip position with its depth moved towards the camera along the ray through it (x, y and w stay, so the point
// stays where it is on the screen): eye coordinates from clip space, the distance shortened, the depth of the
// projection (`Camera::tile_matrix`: f · (w − near) at a depth w) for the shorter one.
fn lifted(c: vec4<f32>) -> vec4<f32> {
    if (draw.depth.x <= 0.0) {
        return c;
    }
    let half_view = globals.viewport * 0.5;
    let e = vec3<f32>(c.x * half_view.x / draw.depth.y, c.y * half_view.y / draw.depth.y, c.w);
    let dist = max(length(e), 1e-3);
    let s = max(1.0 - (draw.depth.x + 0.003 * dist) / dist, 0.5);
    return vec4<f32>(c.x, c.y, draw.depth.z * (c.w - draw.depth.w / s), c.w);
}

struct ColorOut {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

// Polygons: the colour comes premultiplied by the layer's fill opacity.
@vertex
fn vs_layer_fill(@location(0) p: vec3<f32>, @location(1) color: vec4<f32>) -> ColorOut {
    var out: ColorOut;
    out.position = lifted(place(p));
    let a = color.a * draw.params.z;
    out.color = vec4<f32>(color.rgb * a, a);
    return out;
}

@fragment
fn fs_layer_color(in: ColorOut) -> @location(0) vec4<f32> {
    return in.color;
}

// Segments: one instance per segment, six vertices (two triangles) widened on the screen and lengthened by half
// the width at both ends, so that joints have no gaps (not at the cuts of a draped line). An end behind the camera is moved along the segment to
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
    ca = lifted(ca);
    cb = lifted(cb);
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
    // flags.y, flags.z: the start or end is a cut of a draped line (since 0.3.0), not a joint – not lengthened.
    let ext = select(1.0 - flags.y, 1.0 - flags.z, c.x > 0.5);
    let offset = normal * c.y * hw + dir * (c.x * 2.0 - 1.0) * hw * ext;
    p = vec4<f32>(p.xy + offset / half_view * p.w, p.zw);
    out.position = p;
    out.color = vec4<f32>(color.rgb * alpha, alpha);
    return out;
}

// Points: one instance per point or cluster, a quad around its place on the screen in physical pixels. The
// position is in the draw's tile units (x, y) and true metres; sizes in logical pixels (the draw's pixel ratio
// makes them physical), a negative width taking the layer's radius at this zoom (`draw.params.x`, physical).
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
fn vs_layer_point(@builtin(vertex_index) i: u32, @location(0) pos: vec3<f32>, @location(1) size: vec2<f32>,
                  @location(2) extra: vec2<f32>, @location(3) uv: vec4<f32>, @location(4) fill: vec4<f32>,
                  @location(5) stroke: vec4<f32>, @location(6) stroke_width: f32) -> PointOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(-1.0, 1.0),
        vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0));
    let ratio = draw.params.y;
    var half_size = size * ratio;
    if (size.x < 0.0) {
        half_size = vec2<f32>(draw.params.x);
    }
    let local = corners[i] * (half_size + vec2<f32>(1.0));
    var out: PointOut;
    out.local = local;
    out.half_size = half_size;
    out.mode = vec2<f32>(extra.y, stroke_width * ratio);
    out.uv = uv;
    out.fill = fill;
    out.stroke = stroke;
    let c = place(pos);
    // Behind the camera or too close to it (as `Camera::to_screen_at` on the CPU): not drawn.
    if (c.w <= draw.depth.y * 0.05) {
        out.position = vec4<f32>(0.0, 0.0, -2.0, 1.0);
        return out;
    }
    let at = vec2<f32>((c.x / c.w * 0.5 + 0.5) * globals.viewport.x, (0.5 - c.y / c.w * 0.5) * globals.viewport.y);
    // extra.x moves the symbol up by that many logical pixels (anchor at the bottom).
    let px = at + vec2<f32>(0.0, -extra.x * ratio) + local;
    let d = lifted(c);
    out.position = vec4<f32>(px.x / globals.viewport.x * 2.0 - 1.0, 1.0 - px.y / globals.viewport.y * 2.0,
                             clamp(d.z / d.w, 0.0, 1.0), 1.0);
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

// The depth of a text's point comes from the CPU (`Projector::depth`), 0 where nothing tests it.
@vertex
fn vs_layer_text(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) color: vec4<f32>,
                 @location(3) halo: vec4<f32>, @location(4) depth: f32) -> TextOut {
    var out: TextOut;
    out.position =
        vec4<f32>(pos.x / globals.viewport.x * 2.0 - 1.0, 1.0 - pos.y / globals.viewport.y * 2.0, depth, 1.0);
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

// Glyphs at a point (the counts of clusters, since 0.3.0): one instance per glyph – its point in the draw's tile
// units and true metres, where the text's pen starts relative to the point (physical pixels; rounded to a pixel
// here, as `text::layout` rounds on the CPU), the glyph's box from there, its box in the glyph atlas (pixels),
// colour and halo – projected here, tested at the point's depth as points are.
@vertex
fn vs_layer_glyph(@builtin(vertex_index) i: u32, @location(0) pos: vec3<f32>, @location(1) origin: vec2<f32>,
                  @location(2) rect: vec4<f32>, @location(3) uv: vec4<f32>, @location(4) color: vec4<f32>,
                  @location(5) halo: vec4<f32>) -> TextOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0));
    let k = corners[i];
    var out: TextOut;
    out.uv = mix(uv.xy, uv.zw, k) / globals.atlas_size;
    out.color = color;
    out.halo = halo;
    let c = place(pos);
    if (c.w <= draw.depth.y * 0.05) {
        out.position = vec4<f32>(0.0, 0.0, -2.0, 1.0);
        return out;
    }
    let at = round(vec2<f32>((c.x / c.w * 0.5 + 0.5) * globals.viewport.x,
                             (0.5 - c.y / c.w * 0.5) * globals.viewport.y) + origin);
    let px = at + mix(rect.xy, rect.zw, k);
    let d = lifted(c);
    out.position = vec4<f32>(px.x / globals.viewport.x * 2.0 - 1.0, 1.0 - px.y / globals.viewport.y * 2.0,
                             clamp(d.z / d.w, 0.0, 1.0), 1.0);
    return out;
}

// Raster tiles: a 17 × 17 grid over the tile, lifted onto the terrain.
struct RasterOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_layer_raster(@location(0) p: vec3<f32>) -> RasterOut {
    var out: RasterOut;
    out.position = lifted(place(p));
    out.uv = p.xy / 4096.0 * draw.uv.xy + draw.uv.zw;
    return out;
}

@fragment
fn fs_layer_raster(in: RasterOut) -> @location(0) vec4<f32> {
    // The tile's pixels are premultiplied.
    return textureSampleLevel(image, image_sampler, in.uv, 0.0) * draw.params.z;
}
