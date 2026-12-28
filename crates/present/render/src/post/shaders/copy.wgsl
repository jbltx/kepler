// Reads `source`, filtered when the sizes differ. Values: a factor.

@fragment
fn copy(in: Varying) -> @location(0) vec4f {
    return bilinear(source, in.uv) * values[0];
}
