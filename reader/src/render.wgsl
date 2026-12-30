struct View { matrix: mat4x4f, right: vec4f, up: vec4f, back: vec4f, eye: vec4f, half_pixel: vec4f }
@group(0) @binding(0) var<uniform> view: View;

struct Surface { @builtin(position) at: vec4f, @location(0) world: vec3f, @location(1) normal: vec3f,
                 @location(2) color: vec4f }

@vertex fn surface(@location(0) at: vec3f, @location(1) normal: vec4f, @location(2) color: vec4f) -> Surface {
    return Surface(view.matrix * vec4f(at, 1), at, normal.xyz, color);
}

// Lamps that move with the camera: direction to the right, up and towards the viewer; then the colour
const LAMPS = array(
    array(vec3f(0, 0, 1), vec3f(0.3166)),
    array(vec3f(0.1116, 0.7660, 0.6330), vec3f(0.95, 0.9237, 0.8571)),
    array(vec3f(-0.0449, -0.9659, 0.2549), vec3f(0.2876, 0.2955, 0.3167)),
    array(vec3f(0.9397, 0, -0.3420), vec3f(0.2714)),
    array(vec3f(-0.9397, 0, -0.3420), vec3f(0.2714)));

// How a colour looks on a surface that faces along `side`
fn shade(color: vec3f, at: vec3f, side: vec3f) -> vec3f {
    let eye = normalize(view.eye.xyz - at);
    var normal = normalize(side);
    if (dot(normal, eye) < 0) { normal = -normal; }  // both sides of a surface look the same
    var diffuse = vec3f(0);
    var shine = vec3f(0);
    for (var i = 0; i < 5; i++) {
        let lamp = LAMPS[i];
        let to = lamp[0].x * view.right.xyz + lamp[0].y * view.up.xyz + lamp[0].z * view.back.xyz;
        let facing = max(dot(normal, to), 0);
        diffuse += facing * lamp[1];
        if (facing > 0) { shine += pow(max(dot(reflect(-to, normal), eye), 0), 20) * lamp[1]; }
    }
    return color * (0.26 + 0.85 * diffuse + 0.12 * shine);
}

@fragment fn lit(in: Surface) -> @location(0) vec4f {
    return vec4f(shade(in.color.rgb, in.world, in.normal), 1);
}

struct Flat { @builtin(position) at: vec4f, @location(0) color: vec4f }

const CORNERS = array(vec2f(0, -1), vec2f(1, -1), vec2f(0, 1), vec2f(0, 1), vec2f(1, -1), vec2f(1, 1));

// A line from a to b as a thin rectangle, or a square point when both are the same
@vertex fn segment(@builtin(vertex_index) i: u32, @location(0) a: vec3f, @location(1) b: vec3f,
                   @location(2) color: vec4f, @location(3) normal: vec4f) -> Flat {
    let p = view.matrix * vec4f(a, 1);
    let q = view.matrix * vec4f(b, 1);
    let along = q.xy / q.w - p.xy / p.w;
    let size = length(along);
    let forward = select(vec2f(1, 0), along / max(size, 1e-9), size > 1e-9);
    let corner = CORNERS[i];
    var at = select(p, q, corner.x > 0);
    let aside = vec2f(-forward.y, forward.x) * corner.y + forward * (2 * corner.x - 1);
    at += vec4f(aside * view.half_pixel.x * at.w, -view.half_pixel.y * at.w, 0);  // a little nearer than its surface
    if (any(normal.xyz != vec3f(0))) {
        return Flat(at, vec4f(clamp(shade(color.rgb, a, normal.xyz), vec3f(0), vec3f(1)), 1));
    }
    return Flat(at, color);
}

@fragment fn plain(in: Flat) -> @location(0) vec4f { return vec4f(in.color.rgb * in.color.a, in.color.a); }
