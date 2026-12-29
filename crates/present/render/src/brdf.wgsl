// How a surface gives back light: GGX for the shine, Lambert for the rest, as glTF's
// metallic-roughness model has it. Stands alone but for the buffer of tables that `brdf::wgsl`
// declares, so that other shaders can take it, such as those that filter an environment. `brdf.rs` has the same
// in Rust, where tests measure it.
// See https://www.khronos.org/gltf/ (Appendix B) and https://google.github.io/filament/Filament.html

const PI: f32 = 3.14159265;
// How much light a surface that isn't metal reflects straight back: that of an index of 1.5.
const DIELECTRIC: f32 = 0.04;
// Smoother has a shine too small for a pixel, and too large for 16 bits.
const SMOOTHEST: f32 = 0.045;

struct Surface {
    // Of length one.
    normal: vec3f,
    // Linear.
    color: vec3f,
    roughness: f32,
    metalness: f32,
}

// The `alpha` of GGX.
fn alpha(roughness: f32) -> f32 {
    let r = clamp(roughness, SMOOTHEST, 1.0);
    return r * r;
}

// How many microfacets face half way between the light and the eye.
fn distribution(a: f32, nh: f32) -> f32 {
    let a2 = a * a;
    let d = nh * nh * (a2 - 1.0) + 1.0;
    return a2 / (PI * d * d);
}

// The height-correlated Smith term over 4 n·l n·v, so that no division by them is needed.
fn visibility(a: f32, nv: f32, nl: f32) -> f32 {
    let a2 = a * a;
    let v = nl * sqrt(nv * nv * (1.0 - a2) + a2);
    let l = nv * sqrt(nl * nl * (1.0 - a2) + a2);
    return 0.5 / max(v + l, 1e-7);
}

// Schlick's: what a surface reflects at an angle, from what it reflects straight back.
fn fresnel(f0: vec3f, vh: f32) -> vec3f {
    let m = 1.0 - clamp(vh, 0.0, 1.0);
    let m2 = m * m;
    return f0 + (1.0 - f0) * (m2 * m2 * m);
}

// What it reflects straight back.
fn reflectance(s: Surface) -> vec3f {
    return mix(vec3f(DIELECTRIC), s.color, s.metalness);
}

// The BRDF times n·l: the light that leaves towards `to_eye` for each unit of light that comes
// from `to_light` straight on. Both of length one.
fn reflected(s: Surface, to_eye: vec3f, to_light: vec3f) -> vec3f {
    return reflected_seen(s, seen(s, to_eye), to_light);
}

// What `reflected` needs of the way to the eye, the same for each light of a pixel. It reads the
// tables, so a pixel with many lights makes it once.
struct Seen {
    to_eye: vec3f,
    nv: f32,
    // What the shine leaves of the light on its way out, over what it leaves on average: the part
    // of `diffuse` that doesn't depend on the light.
    left: f32,
}

fn seen(s: Surface, to_eye: vec3f) -> Seen {
    // Seen from behind, as at the edge of a normal map: as if from the side.
    let nv = max(dot(s.normal, to_eye), 1e-4);
    let left = (1.0 - dielectric_shine(s.roughness, nv)) / (1.0 - shine_on_average(s.roughness));
    return Seen(to_eye, nv, left);
}

// `reflected`, with what it needs of the eye made before.
fn reflected_seen(s: Surface, v: Seen, to_light: vec3f) -> vec3f {
    let nl = dot(s.normal, to_light);
    if nl <= 0.0 {
        return vec3f(0.0);
    }
    let h = normalize(v.to_eye + to_light);
    let nh = max(dot(s.normal, h), 0.0);
    let vh = max(dot(v.to_eye, h), 0.0);
    let a = alpha(s.roughness);
    let f = fresnel(reflectance(s), vh);
    let shine = f * (distribution(a, nh) * visibility(a, v.nv, nl));
    // What enters the surface and comes out again, which a metal doesn't. As `diffuse`.
    let entered = v.left * (1.0 - dielectric_shine(s.roughness, nl)) * (1.0 - s.metalness);
    return (shine + entered * s.color / PI) * nl;
}

// The shine of a surface that isn't metal in a white furnace, seen at `nv`.
fn dielectric_shine(roughness: f32, nv: f32) -> f32 {
    return shine_around(vec3f(DIELECTRIC), roughness, nv).x;
}

// The same on average over the light from all around.
fn shine_on_average(roughness: f32) -> f32 {
    let last = f32(SPLIT_SUM_SIDE - 1u);
    let at = clamp(roughness, 0.0, 1.0) * last;
    let low = min(floor(at), last - 1.0);
    let row = u32(low);
    return mix(brdf_tables.averages[row], brdf_tables.averages[row + 1u], at - low);
}

// How much of the light from `nl` enters a surface that isn't metal and comes out towards `nv`:
// what its shine leaves, on the way in and out. This keeps energy, where glTF's 1 - F(v·h) makes
// light at flat angles. See `brdf::diffuse` in Rust.
fn diffuse(roughness: f32, nv: f32, nl: f32) -> f32 {
    let left = (1.0 - dielectric_shine(roughness, nv)) * (1.0 - dielectric_shine(roughness, nl));
    return left / (1.0 - shine_on_average(roughness));
}

// How much of the light around a surface its shine gives back, on average over the lobe, from
// the split-sum table: f0 times what it scales plus what it adds.
fn shine_around(f0: vec3f, roughness: f32, nv: f32) -> vec3f {
    let ab = split_sum(roughness, nv);
    return f0 * ab.x + ab.y;
}

// The split-sum table between its places: what reflectance scales and what it adds. Its cells are
// in `brdf_tables`, see `brdf::wgsl` in Rust: rows of roughness, columns of n·v, from 0 to 1.
fn split_sum(roughness: f32, nv: f32) -> vec2f {
    let last = f32(SPLIT_SUM_SIDE - 1u);
    let at = clamp(vec2f(roughness, nv), vec2f(0.0), vec2f(1.0)) * last;
    let low = min(floor(at), vec2f(last - 1.0));
    let t = at - low;
    let row = u32(low.x) * SPLIT_SUM_SIDE;
    let column = u32(low.y);
    let top = mix(brdf_tables.cells[row + column], brdf_tables.cells[row + column + 1u], t.y);
    let below = row + SPLIT_SUM_SIDE;
    let bottom = mix(brdf_tables.cells[below + column], brdf_tables.cells[below + column + 1u], t.y);
    return mix(top, bottom, t.x);
}
