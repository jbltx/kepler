//! The WGSL of an effect: its expressions and modifiers become the code of a compute shader that
//! spawns and steps particles, as [`sim`](crate::sim) does on the CPU, and of the billboards that
//! draw them.

use crate::expr::{Expr, curve_lengths, literal};
use crate::sim::{STEP, basis};
use crate::{Blend, Effect, Modifier, Position, Velocity};
use kepler_math::Vec3;
use std::fmt::Write;

/// What every shader of an effect starts with.
const COMMON: &str = "
struct Particle {
    position: vec3<f32>,
    age: f32,
    velocity: vec3<f32>,
    life: f32,
    color: vec4<f32>,
    size: f32,
    alive: u32,
    pad0: u32,
    pad1: u32,
}

fn hash(x: u32) -> u32 {
    let state = x * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn fract_of(x: f32) -> f32 {
    return x - floor(x);
}

fn ratio_of(p: Particle) -> f32 {
    return clamp(p.age / max(p.life, 1e-6), 0.0, 1.0);
}
";

/// The compute shader that steps particles: `update`, then `spawn`.
const SIMULATE: &str = "
struct Step {
    time: f32,
    count: u32,
    first: u32,
    capacity: u32,
}

struct Counters {
    free: atomic<u32>,
    dropped: atomic<u32>,
}

@group(0) @binding(0) var<storage, read_write> particles: array<Particle>;
@group(0) @binding(1) var<storage, read_write> free: array<u32>;
@group(0) @binding(2) var<storage, read_write> counters: Counters;
@group(0) @binding(3) var<uniform> step: Step;

var<private> index: u32;

fn rand(slot: u32) -> f32 {
    let h = hash(SEED ^ hash(index ^ hash(slot)));
    return f32(h >> 8u) * (1.0 / 16777216.0);
}

fn in_cone(u: f32, v: f32, angle: f32) -> vec3<f32> {
    let y = 1.0 + (cos(angle) - 1.0) * u;
    let r = sqrt(max(0.0, 1.0 - y * y));
    let a = v * 6.28318530717958647692;
    return vec3<f32>(r * cos(a), y, r * sin(a));
}

@compute @workgroup_size(64)
fn update(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if i >= step.capacity {
        return;
    }
    var p = particles[i];
    if p.alive == 0u {
        return;
    }
    p.age += STEP;
    if p.age >= p.life {
        p.alive = 0u;
        particles[i] = p;
        free[atomicAdd(&counters.free, 1u)] = i;
        return;
    }
    let time = step.time;
    let ratio = ratio_of(p);
//FORCES
    var at = p.position + p.velocity * STEP;
//COLLIDE
    p.position = at;
    particles[i] = p;
}

// As on the CPU, request `id.x` takes the place at `id.x` from the end of the list, whatever order
// the invocations run in. The list doesn't change in this pass: `settle` takes them off after it.
@compute @workgroup_size(64)
fn spawn(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = atomicLoad(&counters.free);
    if id.x >= min(step.count, n) {
        return;
    }
    let slot = free[n - 1u - id.x];
    index = step.first + id.x;
    let time = step.time;
    var p: Particle;
//INIT
    p.age = 0.0;
    p.alive = 1u;
    particles[slot] = p;
}

// One invocation, after `spawn`: those that got a place leave the list, the others are dropped.
@compute @workgroup_size(1)
fn settle() {
    let n = atomicLoad(&counters.free);
    let taken = min(step.count, n);
    atomicStore(&counters.free, n - taken);
    atomicAdd(&counters.dropped, step.count - taken);
}
";

/// Sorts particles back to front: a key for each, then the passes of a bitonic sort.
pub const SORT: &str = "
struct Camera {
    matrix: mat4x4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    eye: vec4<f32>,
    time: f32,
    capacity: u32,
    sorted: u32,
    pad: u32,
}

struct Pass {
    j: u32,
    k: u32,
}

@group(0) @binding(0) var<storage, read> particles: array<Particle>;
@group(0) @binding(1) var<storage, read_write> order: array<vec2<u32>>;
@group(0) @binding(2) var<uniform> camera: Camera;
@group(0) @binding(3) var<uniform> pass_: Pass;

@compute @workgroup_size(64)
fn keys(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if i >= arrayLength(&order) {
        return;
    }
    // The dead and the padding go last.
    var key = 0xffffffffu;
    if i < camera.capacity && particles[i].alive != 0u {
        // For positive floats the bits keep the order, so the inverse puts the far first.
        key = ~bitcast<u32>(max(distance(camera.eye.xyz, particles[i].position), 1e-6));
    }
    order[i] = vec2<u32>(key, i);
}

@compute @workgroup_size(64)
fn sort(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    let l = i ^ pass_.j;
    if l <= i || l >= arrayLength(&order) {
        return;
    }
    let a = order[i];
    let b = order[l];
    let up = (i & pass_.k) == 0u;
    if (a.x > b.x) == up {
        order[i] = b;
        order[l] = a;
    }
}
";

/// Draws each particle as a disc that faces the camera.
const DRAW: &str = "
struct Camera {
    matrix: mat4x4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    eye: vec4<f32>,
    time: f32,
    capacity: u32,
    sorted: u32,
    pad: u32,
}

@group(0) @binding(0) var<storage, read> particles: array<Particle>;
@group(0) @binding(1) var<storage, read> order: array<vec2<u32>>;
@group(0) @binding(2) var<uniform> camera: Camera;

struct Out {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
}

@vertex
fn vertex(@builtin(vertex_index) v: u32, @builtin(instance_index) n: u32) -> Out {
    var out: Out;
    var i = n;
    if camera.sorted != 0u {
        i = order[n].y;
    }
    // Outside the picture.
    out.clip = vec4<f32>(0.0, 0.0, 2.0, 1.0);
    if i >= camera.capacity {
        return out;
    }
    let p = particles[i];
    if p.alive == 0u {
        return out;
    }
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(-1.0, 1.0),
        vec2<f32>(-1.0, 1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
    );
    let c = corners[v];
    let time = camera.time;
    let ratio = ratio_of(p);
    let size = __SIZE__;
    let at = p.position + (camera.right.xyz * c.x + camera.up.xyz * c.y) * (size * 0.5);
    out.clip = camera.matrix * vec4<f32>(at, 1.0);
    out.uv = c;
    out.color = p.color * gradient(ratio);
    return out;
}

@fragment
fn fragment(in: Out) -> @location(0) vec4<f32> {
    let a = in.color.a * max(0.0, 1.0 - dot(in.uv, in.uv));
    return vec4<f32>(in.color.rgb * a, a);
}
";

fn vec3(v: Vec3) -> String {
    format!(
        "vec3<f32>({}, {}, {})",
        literal(v.x),
        literal(v.y),
        literal(v.z)
    )
}

fn vec4(c: [f32; 4]) -> String {
    let c = c.map(literal);
    format!("vec4<f32>({}, {}, {}, {})", c[0], c[1], c[2], c[3])
}

/// A function `curve_<n>` for each number of keys that the expressions give `curve`.
fn curves<'a>(exprs: impl IntoIterator<Item = &'a Expr>) -> String {
    let mut out = String::new();
    for n in curve_lengths(exprs) {
        let _ = write!(
            out,
            "
fn curve_{n}(t: f32, keys: array<f32, {n}>) -> f32 {{
    var k = keys;
    let x = clamp(t, 0.0, 1.0) * {last}.0;
    let i = min(u32(floor(x)), {before}u);
    return k[i] + (k[i + 1u] - k[i]) * (x - f32(i));
}}
",
            last = n - 1,
            before = n - 2,
        );
    }
    out
}

/// Every expression of the effect.
fn exprs(effect: &Effect) -> Vec<&Expr> {
    let init = &effect.init;
    let mut all = vec![&init.life, &init.size, &effect.render.size];
    match &init.velocity {
        Velocity::Cone { speed, .. } | Velocity::Sphere { speed } => all.push(speed),
        Velocity::Vector(e) => all.extend(e),
    }
    for m in &effect.update {
        match m {
            Modifier::Drag(e) | Modifier::Attractor { strength: e, .. } => all.push(e),
            Modifier::Accelerate(e) => all.extend(e),
            Modifier::Gravity(_) | Modifier::Floor { .. } => {}
        }
    }
    all
}

fn constants(effect: &Effect) -> String {
    format!(
        "const SEED: u32 = {}u;\nconst STEP: f32 = {};\n",
        effect.seed,
        literal(STEP)
    )
}

/// The compute shader of `effect`, with the entry points `update` and `spawn`.
#[must_use]
pub fn simulate(effect: &Effect) -> String {
    let mut forces = String::new();
    let mut collide = String::new();
    for m in &effect.update {
        let line = match m {
            Modifier::Gravity(g) => format!("    p.velocity += {} * STEP;\n", vec3(*g)),
            Modifier::Drag(e) => format!(
                "    p.velocity = p.velocity * max(0.0, 1.0 - {} * STEP);\n",
                e.wgsl()
            ),
            Modifier::Attractor { at, strength } => format!(
                "    {{
        let d = {} - p.position;
        let l = length(d);
        if l > 1e-4 {{
            p.velocity += d * ({} * STEP / l);
        }}
    }}\n",
                vec3(*at),
                strength.wgsl()
            ),
            Modifier::Accelerate(e) => format!(
                "    p.velocity += vec3<f32>({}, {}, {}) * STEP;\n",
                e[0].wgsl(),
                e[1].wgsl(),
                e[2].wgsl()
            ),
            Modifier::Floor { height, bounce } => {
                let _ = write!(
                    collide,
                    "    if at.y < {h} {{
        at.y = {h};
        p.velocity.y = -p.velocity.y * {b};
    }}\n",
                    h = literal(*height),
                    b = literal(*bounce)
                );
                continue;
            }
        };
        forces.push_str(&line);
    }
    let body = SIMULATE
        .replace("//FORCES\n", &forces)
        .replace("//COLLIDE\n", &collide)
        .replace("//INIT\n", &init(effect));
    format!(
        "{}{COMMON}{}{body}",
        constants(effect),
        curves(exprs(effect))
    )
}

fn init(effect: &Effect) -> String {
    let s = effect.shape_slots();
    let init = &effect.init;
    let position = match init.position {
        Position::Point { at } => vec3(at),
        Position::Sphere {
            at,
            radius,
            surface,
        } => {
            let r = if surface {
                literal(radius)
            } else {
                format!("{} * pow(rand({}u), 1.0 / 3.0)", literal(radius), s + 2)
            };
            format!(
                "{} + in_cone(rand({s}u), rand({}u), 3.14159265358979323846) * {r}",
                vec3(at),
                s + 1
            )
        }
        Position::Box { at, half } => format!(
            "{} + {} * (vec3<f32>(rand({s}u), rand({}u), rand({}u)) * 2.0 - 1.0)",
            vec3(at),
            vec3(half),
            s + 1,
            s + 2
        ),
    };
    let velocity = match &init.velocity {
        Velocity::Cone { axis, angle, speed } => {
            let (t, b) = basis(*axis);
            format!(
                "{{
        let w = in_cone(rand({}u), rand({}u), {});
        p.velocity = ({} * w.x + {} * w.y + {} * w.z) * {};
    }}",
                s + 3,
                s + 4,
                literal(*angle),
                vec3(t),
                vec3(*axis),
                vec3(b),
                speed.wgsl()
            )
        }
        Velocity::Sphere { speed } => format!(
            "p.velocity = in_cone(rand({}u), rand({}u), 3.14159265358979323846) * {};",
            s + 3,
            s + 4,
            speed.wgsl()
        ),
        Velocity::Vector(e) => format!(
            "p.velocity = vec3<f32>({}, {}, {});",
            e[0].wgsl(),
            e[1].wgsl(),
            e[2].wgsl()
        ),
    };
    format!(
        "    p.position = {position};
    {velocity}
    p.life = {};
    p.size = {};
    p.color = {};
",
        init.life.wgsl(),
        init.size.wgsl(),
        vec4(init.color)
    )
}

/// The shader that sorts particles, with the entry points `keys` and `sort`.
#[must_use]
pub fn sort() -> String {
    format!("{COMMON}{SORT}")
}

/// The billboards of `effect`, with the entry points `vertex` and `fragment`.
#[must_use]
pub fn draw(effect: &Effect) -> String {
    let render = &effect.render;
    let mut gradient = format!(
        "\nfn gradient(t: f32) -> vec4<f32> {{\n    var c = {};\n",
        vec4(render.color[0].1)
    );
    for pair in render.color.windows(2) {
        let [(a, ca), (b, cb)] = [pair[0], pair[1]];
        let t = if b > a {
            format!("clamp((t - {}) / {}, 0.0, 1.0)", literal(a), literal(b - a))
        } else {
            "1.0".to_owned()
        };
        let _ = writeln!(
            gradient,
            "    if t > {} {{\n        c = mix({}, {}, {t});\n    }}",
            literal(a),
            vec4(ca),
            vec4(cb)
        );
    }
    gradient.push_str("    return c;\n}\n");
    let body = DRAW.replace("__SIZE__", &render.size.wgsl());
    format!(
        "{}{COMMON}{}{gradient}{body}",
        constants(effect),
        curves(exprs(effect))
    )
}

/// How the billboards add to the picture. Their colour is premultiplied by alpha.
#[must_use]
pub fn blend(blend: Blend) -> wgpu::BlendState {
    let dst = match blend {
        Blend::Additive => wgpu::BlendFactor::One,
        Blend::Alpha => wgpu::BlendFactor::OneMinusSrcAlpha,
    };
    let part = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: dst,
        operation: wgpu::BlendOperation::Add,
    };
    wgpu::BlendState {
        color: part,
        alpha: part,
    }
}
