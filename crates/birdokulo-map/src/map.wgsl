// SPDX-License-Identifier: MIT
// Shaders of the birdokulo map engine: the ground (a mesh over each tile's terrain grid), fills and lines laid on it
// (lines extruded to their width here), 3D buildings with simple directional light, labels.
//
// Every tile has a matrix from its own units (x, y in 0..4096, height in metres) straight to clip space, built in
// f64 on the CPU: perspective, pitch and bearing included, and no float jitter at high zoom.

struct Globals {
    viewport: vec2<f32>,
    atlas_size: vec2<f32>,
    // x: how much building colours from the data replace the style's (0 to 1), y: terrain exaggeration (0: flat),
    // z: hillshade strength (0 to 1), w: darkness of building shadows (0 to 1).
    params: vec4<f32>,
    // The colour of the ground (the theme's background).
    ground: vec4<f32>,
    // Building outlines: colour (rgb) and strength (a, 0: none).
    edge: vec4<f32>,
    // Lit windows: colour (rgb) and share of them lit (a, 0: none).
    window: vec4<f32>,
};

struct Style {
    color: array<vec4<f32>, 64>,
    casing: array<vec4<f32>, 64>,
    // x: width of the line, y: width with casing, z: dash, w: gap after it (physical pixels; 0: solid).
    width: array<vec4<f32>, 64>,
};

struct TileUniform {
    // Tile units (x, y), height in metres → clip space.
    matrix: mat4x4<f32>,
    // The part of the tile to draw, in tile units (x0, y0, x1, y1): its square, or a quarter of it and less when
    // a parent stands in for a child that is still loading.
    clip: vec4<f32>,
    // x: physical pixels per tile unit at the centre of the screen, y: 0 casing / 1 line, z: building height
    // factor (0 to 1 while buildings fade in), w: tile units per metre.
    params: vec4<f32>,
    // The camera in tile units (x, y, height); w: 1 draws buildings as flat footprints (2D).
    eye: vec4<f32>,
    // Tile units (x, y), height in metres → the shadow map (x, y in -1..1, depth 0..1).
    light: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var<uniform> style: Style;
@group(0) @binding(2) var atlas: texture_2d<f32>;
@group(0) @binding(3) var atlas_sampler: sampler;
@group(1) @binding(0) var<uniform> tile: TileUniform;

// The tile's terrain grid: 17 × 17 heights in metres, row by row (row 0 at y = 0), zero where the tile has none.
struct Relief {
    h: array<vec4<f32>, 73>,
};
@group(1) @binding(1) var<uniform> relief: Relief;

// Depth of the buildings as the light sees them (cleared to 1 where none are).
@group(2) @binding(0) var shadow_map: texture_depth_2d;
@group(2) @binding(1) var shadow_sampler: sampler_comparison;

// How much light reaches a point (1: all, 0: in a building's shadow), given in tile units and metres: four
// filtered taps half a texel apart (each compares four texels, so 4 × 4 in all) for a soft edge, and no shadow
// towards the rim of the shadow map's box (it fades out there).
fn sunlit(p: vec2<f32>, metres: f32) -> f32 {
    if (globals.params.w <= 0.0) {
        return 1.0;
    }
    let l = tile.light * vec4<f32>(p, metres, 1.0);
    let rim = max(abs(l.x), abs(l.y));
    if (rim >= 1.0 || l.z >= 1.0) {
        return 1.0;
    }
    let uv = vec2<f32>(l.x * 0.5 + 0.5, 0.5 - l.y * 0.5);
    let texel = 1.0 / vec2<f32>(textureDimensions(shadow_map));
    let o = texel * 0.75;
    let lit = textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(-o.x, -o.y), l.z)
        + textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(o.x, -o.y), l.z)
        + textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(-o.x, o.y), l.z)
        + textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(o.x, o.y), l.z);
    return mix(lit / 4.0, 1.0, smoothstep(0.75, 1.0, rim));
}

// How much a shadow darkens: the theme's darkness where no light comes through.
fn shadowed(lit: f32) -> f32 {
    return 1.0 - globals.params.w * (1.0 - lit);
}

fn sample_height(i: u32) -> f32 {
    return relief.h[i / 4u][i % 4u];
}

// The terrain height in metres (exaggerated) at a point in tile units: linear in each of the two triangles of a
// cell (split by the diagonal from top left to bottom right), as `TerrainGrid::at` in the format crate.
fn terrain(p: vec2<f32>) -> f32 {
    let g = clamp(p / 256.0, vec2<f32>(0.0), vec2<f32>(15.9999));
    let c = floor(g);
    let f = g - c;
    let i = u32(c.x) + u32(c.y) * 17u;
    let h00 = sample_height(i);
    let h10 = sample_height(i + 1u);
    let h01 = sample_height(i + 17u);
    let h11 = sample_height(i + 18u);
    var h: f32;
    if (f.x >= f.y) {
        h = h00 + (h10 - h00) * f.x + (h11 - h10) * f.y;
    } else {
        h = h00 + (h01 - h00) * f.y + (h11 - h01) * f.x;
    }
    return h * globals.params.y;
}

// Light from the north-west, high up (x east, y south, z up).
// Metres footprints lie above the ground.
const FOOTPRINT_LIFT: f32 = 1.5;
// Walls are this much of their light at the ground, full from FOOT_METRES up.
const FOOT_SHADE: f32 = 0.7;
const FOOT_METRES: f32 = 8.0;
const LIGHT = vec3<f32>(-0.42, -0.56, 0.71);

// Brightness of the ground at a point: 1 on the flat, darker on slopes facing away from the light. The slope is
// steepened for the shading only, so the gentle slopes of a 200 m model still read.
fn hillshade(p: vec2<f32>) -> f32 {
    let d = 128.0;
    let k = tile.params.w / (2.0 * d) * 3.0;
    let dx = (terrain(p + vec2<f32>(d, 0.0)) - terrain(p - vec2<f32>(d, 0.0))) * k;
    let dy = (terrain(p + vec2<f32>(0.0, d)) - terrain(p - vec2<f32>(0.0, d))) * k;
    let n = normalize(vec3<f32>(-dx, -dy, 1.0));
    let l = normalize(LIGHT);
    return mix(1.0, clamp(dot(n, l) / l.z, 0.4, 1.3), globals.params.z);
}

// A point on the ground (tile units) to clip space, moved 0.3 % of the way towards the camera so that fills and
// lines win against the ground mesh they lie on (and where the preparation let them depart from the terrain by
// up to a metre).
fn on_ground(p: vec2<f32>) -> vec4<f32> {
    let upm = tile.params.w;
    let q = vec3<f32>(p, terrain(p) * upm);
    let r = q + (tile.eye.xyz - q) * 0.003;
    return tile.matrix * vec4<f32>(r.xy, r.z / upm, 1.0);
}

struct GroundOut {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) local: vec2<f32>,
    // 1: hillshaded (the ground and fills), 0: not (lines).
    @location(2) @interpolate(flat) shaded: u32,
    // Metres above sea level (exaggerated), for the shadows.
    @location(3) metres: f32,
    // Lines: physical pixels along the line (at the centre of the screen), and the dash and gap (0: solid).
    @location(4) along: f32,
    @location(5) @interpolate(flat) dash: vec2<f32>,
};

// The ground mesh, shared by all tiles: grid points (tile units) and, around the edge, a skirt reaching down
// (z = 1) that hides cracks where tiles of different levels meet.
@vertex
fn vs_ground(@location(0) v: vec4<i32>) -> GroundOut {
    var out: GroundOut;
    let p = vec2<f32>(v.xy);
    var h = terrain(p);
    if (v.z != 0) {
        h = h - 0.02 * 4096.0 / tile.params.w;
    }
    out.position = tile.matrix * vec4<f32>(p, h, 1.0);
    out.color = globals.ground;
    out.local = p;
    out.shaded = 1u;
    out.metres = h;
    out.along = 0.0;
    out.dash = vec2<f32>(0.0);
    return out;
}

@vertex
fn vs_fill(@location(0) pos: vec2<i32>, @location(1) cls: vec2<u32>) -> GroundOut {
    var out: GroundOut;
    let p = vec2<f32>(pos);
    out.position = on_ground(p);
    out.color = style.color[cls.x];
    out.local = p;
    out.shaded = 1u;
    out.metres = terrain(p);
    out.along = 0.0;
    out.dash = vec2<f32>(0.0);
    return out;
}

@vertex
fn vs_line(@location(0) pos: vec2<i32>, @location(1) extra: vec4<i32>, @location(2) along: f32) -> GroundOut {
    let cls = u32(extra.z);
    let w = style.width[cls];
    var width = w.x;
    var color = style.color[cls];
    if (tile.params.y < 0.5) {
        width = w.y;
        color = style.casing[cls];
    }
    // Lines thinner than a pixel are drawn one pixel wide and fainter.
    var alpha = 1.0;
    if (width > 0.0 && width < 1.0) {
        alpha = width;
        width = 1.0;
    }
    // Widened on the ground: true to width at the centre of the screen, thinner further away.
    let extrude = vec2<f32>(f32(extra.x), f32(extra.y)) / 63.0;
    let p = vec2<f32>(pos) + extrude * width * 0.5 / tile.params.x;
    var out: GroundOut;
    out.position = on_ground(p);
    out.color = vec4<f32>(color.rgb, color.a * alpha);
    out.local = p;
    out.shaded = 0u;
    out.metres = terrain(p);
    // Dashes on the line, not on its casing.
    out.along = along * tile.params.x;
    out.dash = vec2<f32>(0.0);
    if (tile.params.y >= 0.5) {
        out.dash = w.zw;
    }
    return out;
}

@fragment
fn fs_ground(in: GroundOut) -> @location(0) vec4<f32> {
    if (any(in.local < tile.clip.xy) || any(in.local > tile.clip.zw)) {
        discard;
    }
    if (in.dash.x > 0.0 && in.dash.y > 0.0 && in.along % (in.dash.x + in.dash.y) >= in.dash.x) {
        discard;
    }
    // Hillshade per pixel: per vertex, large triangles would smear it.
    var rgb = in.color.rgb;
    if (in.shaded == 1u && globals.params.y > 0.0 && globals.params.z > 0.0) {
        rgb = rgb * hillshade(in.local);
    }
    // Shadows of buildings, taken half a metre up (the ground does not shadow itself).
    rgb = rgb * shadowed(sunlit(in.local, in.metres + 0.5));
    // Premultiplied alpha.
    return vec4<f32>(rgb * in.color.a, in.color.a);
}

struct BuildingOut {
    @builtin(position) position: vec4<f32>,
    // Tile units, height included: the fragment shader takes each face's normal from it.
    @location(0) local: vec3<f32>,
    // The building's class (its use, `8..16`: the style's colour) and a colour from the data (0: none, 2..253: the
    // palette).
    @location(1) @interpolate(flat) colours: vec2<u32>,
    // Metres above the building's ground (for the shade at the foot of walls).
    @location(2) above: f32,
};

@vertex
fn vs_building(@location(0) pos: vec2<i32>, @location(1) height_colours: vec2<u32>) -> BuildingOut {
    var out: BuildingOut;
    // Heights are above the terrain under each vertex (the preparation keeps roofs level).
    // Footprints (2D) lie just above the ground, so that the terrain's own triangles do not cover them.
    var h = f32(height_colours.x) * 0.1 * tile.params.z;
    if (tile.eye.w > 0.5) {
        h = FOOTPRINT_LIFT;
    }
    out.above = h;
    h = h + terrain(vec2<f32>(pos));
    out.position = tile.matrix * vec4<f32>(vec2<f32>(pos), h, 1.0);
    out.local = vec3<f32>(vec2<f32>(pos), h * tile.params.w);
    out.colours = vec2<u32>(height_colours.y & 0xffu, height_colours.y >> 8u);
    return out;
}

// A building's colour: the style's for its class, mixed with a palette colour from the data as far as the style
// wants (`globals.params.x`).
fn building_colour(kind: u32, data_index: u32) -> vec4<f32> {
    let theme = style.color[kind];
    if (data_index < 2u) {
        return theme;
    }
    // 2..217: a 6 × 6 × 6 colour cube; 218..253: 36 greys.
    let i = data_index - 2u;
    var data = vec3<f32>(f32(i / 36u), f32((i / 6u) % 6u), f32(i % 6u)) / 5.0;
    if (i >= 216u) {
        data = vec3<f32>(f32(i - 216u) / 35.0);
    }
    return vec4<f32>(mix(theme.rgb, data, globals.params.x), theme.a);
}

@fragment
fn fs_building(in: BuildingOut) -> @location(0) vec4<f32> {
    let c = building_colour(in.colours.x, in.colours.y);
    // Footprints (2D): the colour as it is, unlit.
    if (tile.eye.w > 0.5) {
        return vec4<f32>(c.rgb * c.a, c.a);
    }
    // The face's normal from the change of position across the pixel, turned towards the camera (x east, y south,
    // z up). Walls and roofs have one colour; the light tells them apart.
    var n = normalize(cross(dpdx(in.local), dpdy(in.local)));
    if (dot(n, tile.eye.xyz - in.local) < 0.0) {
        n = -n;
    }
    // Half-Lambert, roofs a little brighter (sky light), walls darker towards their foot (a soft contact shade
    // that keeps rows of houses from melting into one plane).
    var light = 0.62 + 0.38 * (0.5 + 0.5 * dot(n, normalize(LIGHT)));
    light = light + 0.08 * max(n.z, 0.0);
    let foot = mix(FOOT_SHADE, 1.0, smoothstep(0.0, FOOT_METRES, in.above));
    light = light * mix(foot, 1.0, max(n.z, 0.0));
    // Shadows of other buildings on faces that turn towards the light (those turned away are dark already);
    // looked up half a metre out of the face, so that it does not shadow itself.
    let towards = dot(n, normalize(LIGHT));
    if (towards > -0.1) {
        let q = in.local + n * 0.5 * tile.params.w;
        let lit = sunlit(q.xy, q.z / tile.params.w);
        light = light * mix(1.0, shadowed(lit), smoothstep(-0.1, 0.3, towards));
    }
    var rgb = c.rgb * light;
    // Window coordinates and their change across the pixel, here in uniform control flow (WGSL wants derivatives
    // there; browsers check it).
    let along = normalize(vec2<f32>(-n.y, n.x));
    let grid = vec2<f32>(dot(in.local.xy, along) / tile.params.w / BAY_METRES, (in.above - 1.0) / STOREY_METRES);
    let grid_width = fwidth(grid);
    if (globals.window.a > 0.0 && abs(n.z) < 0.3) {
        rgb = windows(rgb, in.local, n, in.above, in.colours.x, grid, grid_width);
    }
    return vec4<f32>(rgb * c.a, c.a);
}

// Buildings into the shadow map.
@vertex
fn vs_shadow(@location(0) pos: vec2<i32>, @location(1) height_colours: vec2<u32>) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(pos);
    let h = f32(height_colours.x) * 0.1 * tile.params.z + terrain(p);
    return tile.light * vec4<f32>(p, h, 1.0);
}

// Building outlines (index pairs over the building vertices, found on upload): thin lines in the theme's edge
// colour, pulled 0.1 % of the way towards the camera so that they win against the faces they lie on, and faded in
// between 0.35 and 0.9 pixels per metre (about z15 to z16.5), where they would only add noise.
struct EdgeOut {
    @builtin(position) position: vec4<f32>,
    @location(0) local: vec2<f32>,
};

@vertex
fn vs_edge(@location(0) pos: vec2<i32>, @location(1) height_colours: vec2<u32>) -> EdgeOut {
    var out: EdgeOut;
    let p = vec2<f32>(pos);
    var h = f32(height_colours.x) * 0.1 * tile.params.z;
    if (tile.eye.w > 0.5) {
        h = FOOTPRINT_LIFT;
    }
    let upm = tile.params.w;
    let q = vec3<f32>(p, (h + terrain(p)) * upm);
    let r = q + (tile.eye.xyz - q) * 0.001;
    out.position = tile.matrix * vec4<f32>(r.xy, r.z / upm, 1.0);
    out.local = p;
    return out;
}

@fragment
fn fs_edge(in: EdgeOut) -> @location(0) vec4<f32> {
    let px_per_metre = tile.params.x * tile.params.w;
    let a = globals.edge.a * smoothstep(0.35, 0.9, px_per_metre);
    return vec4<f32>(globals.edge.rgb * a, a);
}

// Lit windows on a wall (a night look): storeys every 3.2 m from 1 m up, a window every 2.8 m along the wall,
// each lit or not by a hash of where it is, more of them in shops and offices, none in sheds; unlit ones a little
// darker than the wall. Edges are smoothed over a pixel, and the pattern fades in between 0.7 and 1.6 pixels per
// metre (about z16 to z17), below which it would only flicker.
const STOREY_METRES: f32 = 3.2;
const BAY_METRES: f32 = 2.8;

fn hash(p: vec3<f32>) -> f32 {
    let q = fract(p * vec3<f32>(0.1031, 0.1030, 0.0973));
    let r = q + dot(q, q.yzx + 33.33);
    return fract((r.x + r.y) * r.z);
}

// `grid`: bays along the wall and storeys up; `width`: their change across the pixel.
fn windows(rgb: vec3<f32>, local: vec3<f32>, n: vec3<f32>, above: f32, kind: u32, grid: vec2<f32>,
           width: vec2<f32>) -> vec3<f32> {
    let upm = tile.params.w;
    let fade = smoothstep(0.7, 1.6, tile.params.x * upm);
    if (fade <= 0.0 || above < 1.0) {
        return rgb;
    }
    let s = grid.x;
    let f = grid.y;
    let ws = width.x;
    let wf = width.y;
    let fs = fract(s);
    let ff = fract(f);
    let across = smoothstep(0.25 - ws, 0.25 + ws, fs) * (1.0 - smoothstep(0.75 - ws, 0.75 + ws, fs));
    let up = smoothstep(0.3 - wf, 0.3 + wf, ff) * (1.0 - smoothstep(0.75 - wf, 0.75 + wf, ff));
    let pane = across * up * fade;
    // Which share of windows is lit, by use (classes 8..15: unknown, residential, commercial, industrial, public,
    // religious, transport, outbuildings).
    var share = array<f32, 8>(0.7, 1.0, 1.3, 0.3, 0.8, 0.15, 0.6, 0.0);
    let k = min(max(kind, 8u), 15u) - 8u;
    // The wall: its distance from the tile's origin along its normal (rounded to metres) tells walls apart.
    let wall = round(dot(local.xy, n.xy) / upm);
    let cell = vec3<f32>(floor(s), floor(f), wall);
    let h = hash(cell);
    let on = step(h, globals.window.a * share[k]);
    let glow = globals.window.rgb * (0.75 + 0.25 * hash(cell + 17.0));
    let unlit = rgb * 0.82;
    return mix(rgb, mix(unlit, glow, on), pane);
}

struct TextOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) halo: vec4<f32>,
};

@vertex
fn vs_text(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) color: vec4<f32>,
           @location(3) halo: vec4<f32>) -> TextOut {
    var out: TextOut;
    out.position = vec4<f32>(pos.x / globals.viewport.x * 2.0 - 1.0, 1.0 - pos.y / globals.viewport.y * 2.0, 0.0, 1.0);
    out.uv = uv / globals.atlas_size;
    out.color = color;
    out.halo = halo;
    return out;
}

@fragment
fn fs_text(in: TextOut) -> @location(0) vec4<f32> {
    let t = textureSample(atlas, atlas_sampler, in.uv);
    let text = t.r * in.color.a;
    let halo = t.g * in.halo.a * (1.0 - text);
    return vec4<f32>(in.color.rgb * text + in.halo.rgb * halo, text + halo);
}
