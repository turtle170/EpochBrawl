struct Camera {
    center: vec2<f32>,
    scale: vec2<f32>, // pixels-per-unit already divided by half the viewport
    tilt: vec2<f32>,  // sin, cos of the camera pitch
    pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> cam: Camera;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

struct Inst {
    @location(0) pos: vec3<f32>,
    @location(1) size: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) uv: vec4<f32>, // u, v, width, height in atlas space
};

struct Out {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
};

fn project(p: vec3<f32>) -> vec4<f32> {
    let rx = p.x - cam.center.x;
    let ry = p.y - cam.center.y;
    let sx = rx * cam.scale.x;
    let sy = (-ry * cam.tilt.x + p.z * cam.tilt.y) * cam.scale.y;
    let depth = 0.5 - (ry * cam.tilt.y + p.z * cam.tilt.x) * 0.004;
    return vec4<f32>(sx, sy, depth, 1.0);
}

@vertex
fn vs_cube(@builtin(vertex_index) vi: u32, i: Inst) -> Out {
    // top, front (south), west, east: the only faces this camera can see.
    var corners = array<vec3<f32>, 24>(
        vec3(0.,0.,1.), vec3(1.,0.,1.), vec3(1.,1.,1.), vec3(0.,0.,1.), vec3(1.,1.,1.), vec3(0.,1.,1.),
        vec3(0.,1.,0.), vec3(1.,1.,0.), vec3(1.,1.,1.), vec3(0.,1.,0.), vec3(1.,1.,1.), vec3(0.,1.,1.),
        vec3(0.,0.,0.), vec3(0.,1.,0.), vec3(0.,1.,1.), vec3(0.,0.,0.), vec3(0.,1.,1.), vec3(0.,0.,1.),
        vec3(1.,1.,0.), vec3(1.,0.,0.), vec3(1.,0.,1.), vec3(1.,1.,0.), vec3(1.,0.,1.), vec3(1.,1.,1.),
    );
    var shade = array<f32, 4>(1.0, 0.72, 0.56, 0.62);
    var o: Out;
    o.clip = project(i.pos + corners[vi] * i.size);
    let s = shade[vi / 6u];
    o.color = vec4<f32>(i.color.rgb * s, i.color.a);
    o.uv = vec2<f32>(0.0);
    return o;
}

@fragment
fn fs_cube(o: Out) -> @location(0) vec4<f32> {
    return o.color;
}

fn quad(vi: u32) -> vec2<f32> {
    var q = array<vec2<f32>, 6>(
        vec2(0.,0.), vec2(1.,0.), vec2(1.,1.), vec2(0.,0.), vec2(1.,1.), vec2(0.,1.),
    );
    return q[vi];
}

// Billboard anchored at its bottom centre. A negative width mirrors it; size.z turns it about its
// middle, anticlockwise in radians.
@vertex
fn vs_sprite(@builtin(vertex_index) vi: u32, i: Inst) -> Out {
    let c = quad(vi);
    let w = abs(i.size.x);
    let h = i.size.y;
    var clip = project(i.pos);
    let local = (c - vec2<f32>(0.5)) * vec2<f32>(w, h);
    let turn = vec2<f32>(cos(i.size.z), sin(i.size.z));
    clip.x += (local.x * turn.x - local.y * turn.y) * cam.scale.x;
    clip.y += (local.x * turn.y + local.y * turn.x + h * 0.5) * cam.scale.y;
    // Depth of the sprite's middle, so the ground does not cut into its feet.
    clip.z = project(i.pos + vec3<f32>(0.0, 0.0, h * 0.7)).z;
    var u = c.x;
    if (i.size.x < 0.0) { u = 1.0 - c.x; }
    var o: Out;
    o.clip = clip;
    o.color = i.color;
    o.uv = i.uv.xy + vec2<f32>(u, 1.0 - c.y) * i.uv.zw;
    return o;
}

// Magenta pixels in the art are the team colour; color.a is the damage flash.
@fragment
fn fs_sprite(o: Out) -> @location(0) vec4<f32> {
    let t = textureSample(atlas, samp, o.uv);
    if (t.a < 0.5) { discard; }
    var rgb = t.rgb;
    if (rgb.g < 0.2 && rgb.r > 0.2 && abs(rgb.r - rgb.b) < 0.12) {
        rgb = o.color.rgb * clamp(rgb.r * 1.15, 0.0, 1.0);
    }
    rgb = mix(rgb, vec3<f32>(1.0), o.color.a);
    return vec4<f32>(rgb, 1.0);
}
