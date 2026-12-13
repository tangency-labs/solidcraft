enable wgpu_ray_query;

struct ProbeRay {
    origin_end: vec4<f32>,
    direction: vec4<f32>,
    exclude_count: vec4<u32>,
}

@group(0) @binding(0) var scene: acceleration_structure;
@group(0) @binding(1) var<storage, read> rays: array<ProbeRay>;
@group(0) @binding(2) var<storage, read_write> results: array<vec4<u32>>;

@compute @workgroup_size(64)
fn classify(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= arrayLength(&rays) { return; }
    let ray = rays[id.x];
    let eps = 1e-5;
    let end = ray.origin_end.w;
    var mask = 0u;
    var q: ray_query;
    // Force non-opaque candidates. Never commit a hit or reduce tMax here.
    rayQueryInitialize(&q, scene, RayDesc(2u, 255u, eps, end, ray.origin_end.xyz, ray.direction.xyz));
    while rayQueryProceed(&q) {
        let h = rayQueryGetCandidateIntersection(&q);
        let ord = h.instance_custom_data * ray.exclude_count.y + h.primitive_index;
        if h.kind == 1u && ord != ray.exclude_count.x && h.t > eps && h.t < end {
            mask |= select(1u, 2u, (ord & 1u) == 0u);
        }
    }
    results[id.x] = vec4(mask, 0u, 0u, 0u);
}
