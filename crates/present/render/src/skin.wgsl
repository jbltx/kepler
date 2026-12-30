// Moves each vertex of a figure with a skin by the matrices of its four joints, mixed by their
// weights, where the vertex buffer of the frame holds it. As `Figure::skinned` does on the
// processor.

struct Item {
    vertex: u32,
    first: u32,
    // Four joints of 16 bits, two in each.
    joints: vec2<u32>,
    weights: vec4<f32>,
}

// The vertices as floats: position, normal, then the rest, which stays.
@group(0) @binding(0) var<storage, read_write> vertices: array<f32>;
@group(0) @binding(1) var<storage, read> items: array<Item>;
@group(0) @binding(2) var<storage, read> matrices: array<mat4x4<f32>>;

// The floats of one vertex: `skin::STRIDE`.
const STRIDE: u32 = 15u;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let i = id.x + id.y * groups.x * 64u;
    if i >= arrayLength(&items) {
        return;
    }
    let item = items[i];
    var joints = array<u32, 4>(
        item.joints.x & 0xffffu,
        item.joints.x >> 16u,
        item.joints.y & 0xffffu,
        item.joints.y >> 16u,
    );
    var m = mat4x4<f32>(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0));
    for (var k = 0u; k < 4u; k++) {
        m += matrices[item.first + joints[k]] * item.weights[k];
    }
    let at = item.vertex * STRIDE;
    let p = vec3<f32>(vertices[at], vertices[at + 1u], vertices[at + 2u]);
    let n = vec3<f32>(vertices[at + 3u], vertices[at + 4u], vertices[at + 5u]);
    let moved = (m * vec4<f32>(p, 1.0)).xyz;
    // By the cofactors, so that the normal stays square to the surface under a scale that differs
    // by axis. A mirror turns them inside out.
    let a = m[0].xyz;
    let b = m[1].xyz;
    let c = m[2].xyz;
    let bc = cross(b, c);
    var turned = bc * n.x + cross(c, a) * n.y + cross(a, b) * n.z;
    if dot(a, bc) < 0.0 {
        turned = -turned;
    }
    let size = length(turned);
    var normal = n;
    if size > 0.0 {
        normal = turned / size;
    }
    vertices[at] = moved.x;
    vertices[at + 1u] = moved.y;
    vertices[at + 2u] = moved.z;
    vertices[at + 3u] = normal.x;
    vertices[at + 4u] = normal.y;
    vertices[at + 5u] = normal.z;
}
