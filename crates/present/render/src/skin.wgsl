// Moves each vertex of every figure that shares a mesh: adds the morph targets of its figure, then
// moves it by the matrices of its four joints, mixed by their weights. As `Figure::skinned` does
// on the processor.

struct Job {
    // Of the mesh.
    vertices: u32,
    targets: u32,
    // 1 if each three vertices are a triangle with the normal of its face.
    flat_faces: u32,
    // Joints of each figure.
    joints: u32,
    // Where the pose of the first figure starts, and how far the next one is, in `poses`.
    first: u32,
    stride: u32,
    // The first vertex of the first figure in `points`. The next figure follows.
    at: u32,
    // Vertices of all the figures.
    total: u32,
}

// A vertex as the mesh has it. Floats alone, as a vec3f would leave gaps.
struct Rest {
    position: array<f32, 3>,
    normal: array<f32, 3>,
    // Four joints of 16 bits, two in each.
    joints: array<u32, 2>,
    weights: array<f32, 4>,
}

struct Point {
    position: array<f32, 3>,
    normal: array<f32, 3>,
}

@group(0) @binding(0) var<storage, read_write> points: array<Point>;
@group(0) @binding(1) var<storage, read> mesh: array<Rest>;
// For each figure the columns of its joints' matrices, then the weights of its morph targets, four
// in each.
@group(0) @binding(2) var<storage, read> poses: array<vec4f>;
// What each target adds to each vertex, one target after the other.
@group(0) @binding(3) var<storage, read> targets: array<Point>;
@group(0) @binding(4) var<uniform> job: Job;

fn vector(a: array<f32, 3>) -> vec3f {
    return vec3f(a[0], a[1], a[2]);
}

// Position and normal of vertex `v` with the morph targets of the pose at `pose`, and whether any
// adds something.
struct Morphed {
    position: vec3f,
    normal: vec3f,
    any: bool,
}

fn morphed(v: u32, pose: u32) -> Morphed {
    var out = Morphed(vector(mesh[v].position), vector(mesh[v].normal), false);
    for (var t = 0u; t < job.targets; t++) {
        let weight = poses[pose + 4u * job.joints + t / 4u][t % 4u];
        if weight != 0.0 {
            let add = targets[t * job.vertices + v];
            out.position += vector(add.position) * weight;
            out.normal += vector(add.normal) * weight;
            out.any = true;
        }
    }
    return out;
}

fn unit(v: vec3f, otherwise: vec3f) -> vec3f {
    let size = length(v);
    if size > 0.0 {
        return v / size;
    }
    return otherwise;
}

fn joint(pose: u32, j: u32) -> mat4x4f {
    if j >= job.joints {
        return mat4x4f(
            vec4f(1.0, 0.0, 0.0, 0.0),
            vec4f(0.0, 1.0, 0.0, 0.0),
            vec4f(0.0, 0.0, 1.0, 0.0),
            vec4f(0.0, 0.0, 0.0, 1.0),
        );
    }
    let at = pose + 4u * j;
    return mat4x4f(poses[at], poses[at + 1u], poses[at + 2u], poses[at + 3u]);
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u, @builtin(num_workgroups) groups: vec3u) {
    let i = id.x + id.y * groups.x * 64u;
    if i >= job.total {
        return;
    }
    let v = i % job.vertices;
    let pose = job.first + i / job.vertices * job.stride;
    var rest = morphed(v, pose);
    if rest.any {
        if job.flat_faces == 1u {
            let corner = v / 3u * 3u;
            let a = morphed(corner, pose).position;
            let b = morphed(corner + 1u, pose).position;
            let c = morphed(corner + 2u, pose).position;
            rest.normal = unit(cross(b - a, c - a), vec3f(0.0, 1.0, 0.0));
        } else {
            rest.normal = unit(rest.normal, vector(mesh[v].normal));
        }
    }
    var joints = mesh[v].joints;
    var weights = mesh[v].weights;
    var m = mat4x4f(vec4f(0.0), vec4f(0.0), vec4f(0.0), vec4f(0.0));
    for (var k = 0u; k < 4u; k++) {
        let j = (joints[k / 2u] >> (16u * (k % 2u))) & 0xffffu;
        m += joint(pose, j) * weights[k];
    }
    let moved = (m * vec4f(rest.position, 1.0)).xyz;
    // By the cofactors, so that the normal stays square to the surface under a scale that differs
    // by axis. A mirror turns them inside out.
    let a = m[0].xyz;
    let b = m[1].xyz;
    let c = m[2].xyz;
    let bc = cross(b, c);
    var turned = bc * rest.normal.x + cross(c, a) * rest.normal.y + cross(a, b) * rest.normal.z;
    if dot(a, bc) < 0.0 {
        turned = -turned;
    }
    let normal = unit(turned, rest.normal);
    points[job.at + i] = Point(
        array<f32, 3>(moved.x, moved.y, moved.z),
        array<f32, 3>(normal.x, normal.y, normal.z),
    );
}
