struct Parameters {
    count: u32,
    alpha: f32,
    padding: vec2<u32>,
}

@group(0) @binding(0) var<storage, read> source: array<f32>;
@group(0) @binding(1) var<storage, read_write> destination: array<f32>;
@group(0) @binding(2) var<uniform> params: Parameters;

@compute @workgroup_size(128)
fn update(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x < params.count {
        destination[id.x] = destination[id.x] + params.alpha * source[id.x];
    }
}
