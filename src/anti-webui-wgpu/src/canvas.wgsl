// Puts a surface on the canvas of a page, pixel by pixel (see `web.rs`).

struct Place {
    // Physical pixels.
    at: vec2<f32>,
    size: vec2<f32>,
    canvas: vec2<f32>,
    unused: vec2<f32>,
}

@group(0) @binding(0) var<uniform> place: Place;
@group(0) @binding(1) var pixels: texture_2d<f32>;

struct Corner {
    @builtin(position) position: vec4<f32>,
    // Pixels of the surface.
    @location(0) p: vec2<f32>,
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> Corner {
    let p = vec2<f32>(f32(i & 1u), f32(i >> 1u)) * place.size;
    let q = (place.at + p) / place.canvas;
    return Corner(vec4<f32>(q.x * 2.0 - 1.0, 1.0 - q.y * 2.0, 0.0, 1.0), p);
}

@fragment
fn fs(in: Corner) -> @location(0) vec4<f32> {
    return textureLoad(pixels, vec2<i32>(floor(in.p)), 0);
}
