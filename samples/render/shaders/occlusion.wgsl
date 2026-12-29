// Values: how much of the picture shows through, from 0 for the occlusion alone. Shows the
// occlusion that `gtao` found: white where a point sees all of the sky, darker where walls and
// things hide it.

@fragment
fn show_occlusion(in: Varying) -> @location(0) vec4f {
    // GTAO may give a little more than 1 on a surface seen from the side.
    let seen = min(bilinear(gtao, in.uv).r, 1.0);
    let picture = nearest(source, in.uv, vec2i(0)).rgb;
    return vec4f(mix(vec3f(seen), picture * seen, values[0]), 1.0);
}
