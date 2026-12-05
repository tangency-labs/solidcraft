//! Native controls for the live tiled delta witness's short-segment traversal.
use std::time::Duration;
use wgpu::{BufferUsages as B, util::DeviceExt};

const CORE: &str = include_str!("../../../crates/gpu/src/wavefront/wavefront.wgsl");
const ENTRY: &str = r#"
struct Query { high:vec4<f32>, low:vec4<f32>, d:vec4<f32>, range:vec4<u32> };
@group(0) @binding(0) var<storage,read> triangles:array<Triangle>;
@group(0) @binding(1) var<storage,read> nodes:array<Node>;
@group(0) @binding(2) var<storage,read> inputs:array<Query>;
@group(0) @binding(3) var<storage,read_write> outputs:array<vec4<u32>>;
@compute @workgroup_size(16)
fn main(@builtin(global_invocation_id) id:vec3<u32>){
    let i=id.x;
    if i>=arrayLength(&inputs) || i>=arrayLength(&outputs) {return;}
    let v=inputs[i];
    let h=delta_mesh_trace(v.high.xyz,v.d.xyz,v.low.xyz,bitcast<f32>(v.range.x),v.range.y);
    var owner=0u;
    if h.index!=MISS {owner=u32(triangles[h.index].a.w);}
    outputs[i]=vec4(owner,h.error,bitcast<u32>(h.distance),h.index);
}
"#;

#[derive(Clone, Copy)]
struct Face {
    x: f32,
    z: f32,
    owner: u32,
    plane: u32,
    source: bool,
}
struct Case {
    label: &'static str,
    origin: f32,
    low: f32,
    end: f32,
    owner: u32,
    ambiguous: bool,
}

fn run(software: bool, reverse: bool) -> Result<usize, Box<dyn std::error::Error>> {
    let extract = |a: &str, b: &str| -> Result<&str, &'static str> {
        let at = CORE.find(a).ok_or("missing shader start")?;
        let n = CORE[at..].find(b).ok_or("missing shader end")?;
        Ok(&CORE[at..at + n])
    };
    let shader = [
        "const MISS:u32=0xffffffffu; const FAR:f32=1e30; const EPS:f32=1e-5;\n",
        extract("struct Triangle {", "struct HdrDraw")?,
        extract("fn box_hit(", "fn triangle_hit(")?,
        "struct Hit { distance:f32, index:u32, error:u32 };\n",
        extract(
            "fn shell_precise_sum_integer_word(",
            "// Recompare the represented facet planes",
        )?,
        extract("fn delta_mesh_face(", "fn delta_mesh_anchor(")?,
        ENTRY,
    ]
    .concat();

    let mut faces = Vec::new();
    let mut queries = Vec::new();
    let mut add = |c: Case, neighbors: &[(f32, u32, u32)], src_plane: u32| {
        let x = 16. * queries.len() as f32;
        let z = c.origin + c.low;
        faces.push(Face {
            x,
            z,
            owner: 1,
            plane: src_plane,
            source: true,
        });
        faces.extend(neighbors.iter().map(|&(z, owner, plane)| Face {
            x,
            z,
            owner,
            plane,
            source: false,
        }));
        queries.push((x, c));
    };
    let tiny = 2f32.powi(-24);
    let much_smaller = 2f32.powi(-42);
    add(
        Case {
            label: "tiny other owner",
            origin: 0.,
            low: 0.,
            end: 2.,
            owner: 2,
            ambiguous: false,
        },
        &[(tiny, 2, 0), (1., 3, 0)],
        7,
    );
    add(
        Case {
            label: "tiny same owner other plane",
            origin: 0.,
            low: 0.,
            end: 2.,
            owner: 1,
            ambiguous: false,
        },
        &[(tiny, 1, 8), (1., 3, 0)],
        7,
    );
    add(
        Case {
            label: "much smaller positive gap",
            origin: 0.,
            low: 0.,
            end: 2.,
            owner: 2,
            ambiguous: false,
        },
        &[(much_smaller, 2, 0)],
        7,
    );
    add(
        Case {
            label: "other owner at zero",
            origin: 0.,
            low: 0.,
            end: 2.,
            owner: 0,
            ambiguous: true,
        },
        &[(0., 2, 7), (1., 3, 0)],
        7,
    );
    add(
        Case {
            label: "same owned source plane mate",
            origin: 0.,
            low: 0.,
            end: 2.,
            owner: 3,
            ambiguous: false,
        },
        &[(0., 1, 7), (1., 3, 0)],
        7,
    );
    add(
        Case {
            label: "exclusive far endpoint",
            origin: 0.,
            low: 0.,
            end: tiny,
            owner: 0,
            ambiguous: false,
        },
        &[(tiny, 2, 0)],
        7,
    );
    add(
        Case {
            label: "negative hit behind origin",
            origin: 0.,
            low: 0.,
            end: 1.,
            owner: 0,
            ambiguous: false,
        },
        &[(-tiny, 2, 0)],
        7,
    );
    add(
        Case {
            label: "coincident distinct owners",
            origin: 0.,
            low: 0.,
            end: 2.,
            owner: 0,
            ambiguous: true,
        },
        &[(tiny, 2, 0), (tiny, 3, 0)],
        7,
    );
    add(
        Case {
            label: "same positive glass plane mates",
            origin: 0.,
            low: 0.,
            end: 2.,
            owner: 2,
            ambiguous: false,
        },
        &[(tiny, 2, 8), (tiny, 2, 8)],
        7,
    );
    add(
        Case {
            label: "carried-origin gap",
            origin: 1.,
            low: -tiny,
            end: 2.,
            owner: 2,
            ambiguous: false,
        },
        &[(1., 2, 0)],
        7,
    );
    let near_one = 1f32.to_bits();
    let limit = f32::from_bits(near_one + 4);
    add(
        Case {
            label: "last representable competitor in tie interval",
            origin: 0.,
            low: 0.,
            end: 2.,
            owner: 0,
            ambiguous: true,
        },
        &[(1., 2, 0), (limit, 3, 0)],
        7,
    );
    add(
        Case {
            label: "finite endpoint excluded even at tie interval limit",
            origin: 0.,
            low: 0.,
            end: limit,
            owner: 2,
            ambiguous: false,
        },
        &[(1., 2, 0), (limit, 3, 0)],
        7,
    );
    add(
        Case {
            label: "first representable competitor outside tie interval",
            origin: 0.,
            low: 0.,
            end: 2.,
            owner: 2,
            ambiguous: false,
        },
        &[(1., 2, 0), (f32::from_bits(near_one + 5), 3, 0)],
        7,
    );
    if reverse {
        faces.reverse();
    }
    // Interleave per-case triangles across two leaves so the competing
    // surface is not always read by the same primitive loop.
    let (left, right): (Vec<_>, Vec<_>) =
        faces.into_iter().enumerate().partition(|(i, _)| i % 2 == 0);
    let split = left.len();
    let faces: Vec<_> = left.into_iter().chain(right).map(|(_, f)| f).collect();
    let mut vertices = Vec::new();
    for t in &faces {
        let f = [
            [t.x - 1., -1., t.z, t.owner as f32],
            [t.x + 1., -1., t.z, 0.],
            [t.x, 1., t.z, 0.],
            [0.; 4],
            [t.plane as f32, 0., 0., 0.],
            [0.; 4],
            [0.; 4],
            [0.; 4],
            [0., 0., 0., if t.plane == 0 { 0. } else { 1.5 }],
        ];
        vertices.extend(f.into_iter().flatten().flat_map(f32::to_le_bytes));
    }
    let mut node = Vec::new();
    let mut pack_node = |fs: &[Face], base: u32, count: u32| {
        let lo = [
            fs.iter().map(|f| f.x - 1.).fold(f32::INFINITY, f32::min),
            -1.,
            fs.iter().map(|f| f.z).fold(f32::INFINITY, f32::min),
        ];
        let hi = [
            fs.iter()
                .map(|f| f.x + 1.)
                .fold(f32::NEG_INFINITY, f32::max),
            1.,
            fs.iter().map(|f| f.z).fold(f32::NEG_INFINITY, f32::max),
        ];
        for x in lo {
            node.extend(x.to_le_bytes());
        }
        node.extend(base.to_le_bytes());
        for x in hi {
            node.extend(x.to_le_bytes());
        }
        node.extend(count.to_le_bytes());
    };
    pack_node(&faces, 1, 0);
    pack_node(&faces[..split], 0, split as u32);
    pack_node(&faces[split..], split as u32, (faces.len() - split) as u32);
    let mut raw = Vec::new();
    for (x, c) in &queries {
        for v in [*x, 0., c.origin, 0., 0., 0., c.low, 0., 0., 0., 1., 0.] {
            raw.extend(v.to_le_bytes());
        }
        let src = faces
            .iter()
            .position(|f| f.x == *x && f.source)
            .ok_or("missing source primitive")?;
        for v in [c.end.to_bits(), src as u32, 0, 0] {
            raw.extend(v.to_le_bytes());
        }
    }
    let inst = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions {
        force_fallback_adapter: software,
        ..Default::default()
    }))?;
    let info = adapter.get_info();
    if (info.device_type == wgpu::DeviceType::Cpu) != software {
        return Err("unexpected adapter class".into());
    }
    let (d, q) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;
    let upload = |contents: &[u8]| {
        d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents,
            usage: B::STORAGE,
        })
    };
    let vertices = upload(&vertices);
    let nodes = upload(&node);
    let input = upload(&raw);
    let len = 16 * queries.len() as u64;
    let allocate = |usage| {
        d.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: len,
            usage,
            mapped_at_creation: false,
        })
    };
    let out = allocate(B::STORAGE | B::COPY_SRC);
    let read = allocate(B::MAP_READ | B::COPY_DST);
    let shader = d.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(shader.into()),
    });
    let p = d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &shader,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let group = d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &p.get_bind_group_layout(0),
        entries: &[&vertices, &nodes, &input, &out]
            .into_iter()
            .enumerate()
            .map(|(i, b)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: b.as_entire_binding(),
            })
            .collect::<Vec<_>>(),
    });
    let mut e = d.create_command_encoder(&Default::default());
    {
        let mut pp = e.begin_compute_pass(&Default::default());
        pp.set_pipeline(&p);
        pp.set_bind_group(0, &group, &[]);
        pp.dispatch_workgroups(1, 1, 1);
    }
    e.copy_buffer_to_buffer(&out, 0, &read, 0, len);
    let job = q.submit([e.finish()]);
    let s = read.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    s.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    d.poll(wgpu::PollType::Wait {
        submission_index: Some(job),
        timeout: Some(Duration::from_secs(8)),
    })?;
    rx.recv_timeout(Duration::from_secs(10))??;
    let output = s.get_mapped_range()?;
    let mut mismatches = 0;
    for (case_index, ((_, c), b)) in queries.into_iter().zip(output.chunks_exact(16)).enumerate() {
        let u = |i: usize| u32::from_le_bytes(b[i * 4..(i + 1) * 4].try_into().unwrap());
        let error = if c.ambiguous { 16 } else { 0 };
        let source_x = 16. * (case_index as f32);
        let distance_ok = if c.owner == 0 {
            true
        } else {
            faces.get(u(3) as usize).is_some_and(|f| {
                f.x == source_x
                    && !f.source
                    && u(2)
                        == ((f64::from(f.z) - f64::from(c.origin) - f64::from(c.low)) as f32)
                            .to_bits()
            })
        };
        if u(0) != c.owner || u(1) != error || !distance_ok {
            eprintln!(
                "{} reversed={reverse} {} expected owner={} error={error}, got owner={} error={} distance={:e}",
                info.name,
                c.label,
                c.owner,
                u(0),
                u(1),
                f32::from_bits(u(2))
            );
            mismatches += 1;
        }
    }
    println!(
        "adapter={:?} reversed={reverse} cases={} mismatches={mismatches}",
        info.name,
        output.len() / 16
    );
    Ok(mismatches)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let software = match std::env::args().nth(1).as_deref() {
        Some("--software") => true,
        Some("--hardware") => false,
        _ => return Err("select adapter class".into()),
    };
    let mismatches = run(software, false)? + run(software, true)?;
    if mismatches > 0 {
        return Err(format!("{mismatches} mismatching close-segment cases").into());
    }
    Ok(())
}
