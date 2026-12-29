// Fills cube textures, one face of one level each pass: the sky made in code, the smaller levels
// of a cube, and the prefiltered light around for the scene: by GGX for each roughness, and by
// the cosine for diffuse light. Comes after brdf.wgsl. See `ibl.rs`.

@group(0) @binding(0) var source: texture_cube<f32>;
@group(0) @binding(1) var smooth_sampler: sampler;

// Samples for each texel, of the GGX lobe and of the cosine. The cosine's texels are few.
const SAMPLES: u32 = 256u;
const MATT_SAMPLES: u32 = 1024u;

// The sky, linear: towards the zenith, at the horizon, as the sky behind the scene, and the ground.
const ZENITH: vec3f = vec3f(0.20, 0.33, 0.60);
const HORIZON: vec3f = vec3f(0.50, 0.63, 0.78);
const GROUND: vec3f = vec3f(0.13, 0.12, 0.11);

struct Varying {
    @builtin(position) position: vec4f,
    // Across the face from its top left corner, 0 to 1.
    @location(0) uv: vec2f,
    // The face, the level and how many levels the target has: see `Job` in ibl.rs.
    @location(1) @interpolate(flat) job: u32,
}

@vertex
fn full_face(@builtin(vertex_index) i: u32, @builtin(instance_index) job: u32) -> Varying {
    let corner = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    var out: Varying;
    out.position = vec4f(corner * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0);
    out.uv = corner;
    out.job = job;
    return out;
}

fn face_of(job: u32) -> u32 {
    return job & 7u;
}

fn level_of(job: u32) -> u32 {
    return (job >> 3u) & 31u;
}

fn levels_of(job: u32) -> u32 {
    return job >> 8u;
}

// The direction of a point of a face, of length one. As `ibl::direction` in Rust.
fn face_direction(face: u32, uv: vec2f) -> vec3f {
    let s = uv.x * 2.0 - 1.0;
    let t = uv.y * 2.0 - 1.0;
    var d: vec3f;
    switch face {
        case 0u: { d = vec3f(1.0, -t, -s); }
        case 1u: { d = vec3f(-1.0, -t, s); }
        case 2u: { d = vec3f(s, 1.0, t); }
        case 3u: { d = vec3f(s, -1.0, -t); }
        case 4u: { d = vec3f(s, -t, 1.0); }
        default: { d = vec3f(-s, -t, -1.0); }
    }
    return normalize(d);
}

// The light of the sky from `direction`: deeper blue towards the zenith, the colour behind the
// scene at the horizon, and the ground below. No sun: the sun lights the scene itself.
fn sky(direction: vec3f) -> vec3f {
    let up = clamp(direction.y, -1.0, 1.0);
    let above = mix(HORIZON, ZENITH, sqrt(max(up, 0.0)));
    return mix(GROUND, above, smoothstep(-0.05, 0.05, up));
}

@fragment
fn sky_face(in: Varying) -> @location(0) vec4f {
    return vec4f(sky(face_direction(face_of(in.job), in.uv)), 1.0);
}

// The level above, which `source` is alone: four texels into one.
@fragment
fn downsample(in: Varying) -> @location(0) vec4f {
    let d = face_direction(face_of(in.job), in.uv);
    return vec4f(textureSampleLevel(source, smooth_sampler, d, 0.0).rgb, 1.0);
}

// The Hammersley set: `i` of `count` points, evenly over a square.
fn hammersley(i: u32, count: u32) -> vec2f {
    return vec2f((f32(i) + 0.5) / f32(count), f32(reverseBits(i)) * 2.3283064365386963e-10);
}

// `v`, given around Z, around `n` instead.
fn around_normal(n: vec3f, v: vec3f) -> vec3f {
    let up = select(vec3f(0.0, 0.0, 1.0), vec3f(1.0, 0.0, 0.0), abs(n.z) > 0.999);
    let x = normalize(cross(up, n));
    let y = cross(n, x);
    return x * v.x + y * v.y + n * v.z;
}

// The level of `source` whose texels are as large as the part of the sphere that one of
// `count` samples stands for, at `pdf`: filtered importance sampling (Křivánek and Colbert, GPU
// Gems 3, chapter 20). Their level one larger, as they have it, blurs rough levels by 10% more
// than the integral.
fn level_for(pdf: f32, count: u32) -> f32 {
    let size = f32(textureDimensions(source).x);
    let texel = 4.0 * PI / (6.0 * size * size);
    let sample = 1.0 / (f32(count) * max(pdf, 1e-6));
    return clamp(0.5 * log2(sample / texel), 0.0, f32(textureNumLevels(source) - 1u));
}

// The light around the direction of the texel, weighed by the GGX lobe of the roughness of this
// level, with n = v = r as the split sum has it (Karis, "Real Shading in Unreal Engine 4", 2013).
// The first level is the mirror.
@fragment
fn specular(in: Varying) -> @location(0) vec4f {
    let n = face_direction(face_of(in.job), in.uv);
    let level = level_of(in.job);
    if level == 0u {
        return vec4f(textureSampleLevel(source, smooth_sampler, n, 0.0).rgb, 1.0);
    }
    let a = alpha(f32(level) / f32(max(levels_of(in.job), 2u) - 1u));
    var sum = vec3f(0.0);
    var weight = 0.0;
    for (var i = 0u; i < SAMPLES; i++) {
        let xi = hammersley(i, SAMPLES);
        // The inverse of the distribution of the half vector under GGX.
        let cos2 = (1.0 - xi.y) / (1.0 + (a * a - 1.0) * xi.y);
        let sin_t = sqrt(max(1.0 - cos2, 0.0));
        let phi = 2.0 * PI * xi.x;
        let h = around_normal(n, vec3f(sin_t * cos(phi), sin_t * sin(phi), sqrt(cos2)));
        let nh = dot(n, h);
        let l = 2.0 * nh * h - n;
        let nl = dot(n, l);
        if nl > 0.0 {
            // A light is as likely as D n·h / 4 v·h, and v·h = n·h.
            let pdf = distribution(a, nh) / 4.0;
            sum += textureSampleLevel(source, smooth_sampler, l, level_for(pdf, SAMPLES)).rgb * nl;
            weight += nl;
        }
    }
    return vec4f(sum / max(weight, 1e-6), 1.0);
}

// What a white matt surface facing the direction of the texel gives back of the light around:
// the average of the light over the hemisphere, weighed by the cosine.
@fragment
fn irradiance(in: Varying) -> @location(0) vec4f {
    let n = face_direction(face_of(in.job), in.uv);
    var sum = vec3f(0.0);
    for (var i = 0u; i < MATT_SAMPLES; i++) {
        let xi = hammersley(i, MATT_SAMPLES);
        let cos_t = sqrt(1.0 - xi.y);
        let sin_t = sqrt(xi.y);
        let phi = 2.0 * PI * xi.x;
        let l = around_normal(n, vec3f(sin_t * cos(phi), sin_t * sin(phi), cos_t));
        sum += textureSampleLevel(source, smooth_sampler, l, level_for(cos_t / PI, MATT_SAMPLES)).rgb;
    }
    return vec4f(sum / f32(MATT_SAMPLES), 1.0);
}
