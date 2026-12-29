// Light from all around, from the sky and from reflection probes: what a surface gives back of
// it, and where a probe's cube holds the light that reaches a point. Comes after brdf.wgsl, and
// `ibl.rs` has the same in Rust, where tests measure it.

// What a surface gives back of the light around it: `specular` is the light around the mirrored
// direction, prefiltered for its roughness, and `irradiance` what a white matt surface gives back
// of it. The split sum weighs the shine. The light that a rough surface's facets bounce between
// them, which the split sum leaves out, comes back as diffuse light (Fdez-Agüera, "A
// Multiple-Scattering Microfacet Model for Real-Time Image-based Lighting", 2019), and a
// dielectric's diffuse light is what both leave. So a white surface in a white world gives back
// all of it, whatever its roughness. As glTF has it, a surface between dielectric and metal is a
// mix of both.
fn around_light(s: Surface, nv: f32, specular: vec3f, irradiance: vec3f) -> vec3f {
    let ab = split_sum(s.roughness, nv);
    let dielectric = scattered(vec3f(DIELECTRIC), ab);
    let metal = scattered(s.color, ab);
    let left = (1.0 - dielectric[0] - dielectric[1]) * s.color;
    let single = mix(dielectric[0], metal[0], s.metalness);
    let multiple = mix(dielectric[1], metal[1], s.metalness);
    return single * specular + (multiple + left * (1.0 - s.metalness)) * irradiance;
}

// The shine of the light around for a reflectance of `f0`: what one bounce gives back, and what
// more bounces do.
fn scattered(f0: vec3f, ab: vec2f) -> array<vec3f, 2> {
    let single = f0 * ab.x + ab.y;
    let kept = ab.x + ab.y;
    // Fresnel on average over the hemisphere, for Schlick's.
    let average = f0 + (1.0 - f0) / 21.0;
    let multiple = single * average / (1.0 - (1.0 - kept) * average) * (1.0 - kept);
    return array<vec3f, 2>(single, multiple);
}

// Where to look in the cube of a probe captured at `at` for the light that comes to `p` from
// `direction`: towards where the ray leaves the box from `low` to `high`, as if all that the
// probe saw lay on the box (Lagarde, "Local Image-based Lighting With Parallax-corrected
// Cubemap", 2012). `p` is inside the box.
fn box_projected(p: vec3f, direction: vec3f, low: vec3f, high: vec3f, at: vec3f) -> vec3f {
    // Along an axis that the ray doesn't go, it never leaves.
    let d = select(direction, vec3f(1e-6), abs(direction) < vec3f(1e-6));
    let leaves = max((high - p) / d, (low - p) / d);
    let t = min(min(leaves.x, leaves.y), leaves.z);
    return p + direction * t - at;
}

// How much a probe lights `p`: all of it inside its box, such as on the walls and the floor of a
// room, then less to nothing `fade` outside.
fn probe_weight(p: vec3f, low: vec3f, high: vec3f, fade: f32) -> f32 {
    let outside = max(max(low - p, p - high), vec3f(0.0));
    return clamp(1.0 - length(outside) / max(fade, 1e-4), 0.0, 1.0);
}
