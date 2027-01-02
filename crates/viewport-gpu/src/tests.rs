use cad_values::Vec3;

use super::*;

/// The GPU, or `None` with a note when the machine has no adapter (CI runners without a GPU),
/// unless a GPU is required ([`test_env`]). A device that cannot build the pipeline fails the
/// test: that is a shader the device rejects (as D3D12's FXC once did), not a missing GPU.
fn gpu() -> Option<TessGpu> {
    match TessGpu::headless(test_env::policy()) {
        Ok(g) => {
            eprintln!("GPU: {}", g.adapter_name());
            Some(g)
        }
        Err(e @ GpuError::Pipeline(_)) => panic!("{e}"),
        Err(e) => {
            test_env::skip_unless_required(test_env::required(), &e);
            None
        }
    }
}

fn ok<T, E: std::fmt::Debug>(r: std::result::Result<T, E>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => panic!("{e:?}"),
    }
}

/// wgpu creates an empty layout while opening a device. Older Intel Vulkan drivers crashed
/// when its descriptor pool had no sizes (#10670, gfx-rs/wgpu#9845). Set WGPU_BACKEND=vulkan,
/// VIEWPORT_TEST_GPU=hardware and VIEWPORT_TEST_REQUIRE_GPU=1 to require hardware Vulkan.
#[test]
fn a_headless_device_can_allocate_an_empty_bind_group() {
    let (_, device, _queue) = match open_headless(test_env::policy()) {
        Ok(opened) => opened,
        Err(e) if test_env::skip_unless_required(test_env::required(), &e) => return,
        Err(e) => panic!("{e}"),
    };
    let scopes = error_scopes(&device);
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[] });
    let _group = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &layout, entries: &[] });
    assert_eq!(caught(scopes), None);
}

/// Several scopes catch errors: running out of memory is reported in preference to the validation
/// errors a refused buffer causes (#4791), and `buffer_init` pads like `create_buffer_init`.
#[test]
fn out_of_memory_is_reported_before_secondary_validation_errors() {
    let validation = || wgpu::Error::Validation { source: "invalid buffer".into(), description: "invalid buffer".into() };
    let oom = || wgpu::Error::OutOfMemory { source: "refused".into() };
    let picked = preferred_error([validation(), oom()]).map(|e| describe_error(&e));
    assert_eq!(picked.as_deref(), Some("GPU out of memory"));
    let picked = preferred_error([validation()]).map(|e| describe_error(&e));
    assert!(picked.is_some_and(|m| m.contains("invalid buffer")));
    assert!(preferred_error([]).is_none());
    // A refused buffer keeps that kind, with the same message as before.
    let refused = GpuError::refused(&oom());
    assert!(matches!(refused, GpuError::OutOfMemory));
    assert_eq!(refused.to_string(), GpuError::Render(describe_error(&oom())).to_string());
    assert!(matches!(GpuError::refused(&validation()), GpuError::Render(m) if m.contains("invalid buffer")));
    let Ok((_, device, _)) = open_headless(test_env::policy()) else { return };
    let buffer = buffer_init(&device, "test", &[1, 2, 3], wgpu::BufferUsages::VERTEX);
    assert_eq!(buffer.map(|b| b.size()).map_err(|e| e.to_string()), Ok(wgpu::COPY_BUFFER_ALIGNMENT));
}

/// Error scopes an early return drops pop last-pushed first, as wgpu requires: a buffer the
/// device refused between the push and the pop (the GPU cull's `?`) panicked wgpu with
/// "Mismatched pop_error_scope" and failed a save (#24983).
#[test]
fn error_scopes_dropped_by_an_early_return_pop_in_order() {
    let Ok((_, device, _)) = open_headless(test_env::policy()) else { return };
    let caller = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let refused = || -> Option<wgpu::Buffer> {
        let _scopes = error_scopes(&device);
        let usage = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::MAP_WRITE;
        drop(device.create_buffer(&wgpu::BufferDescriptor { label: Some("refused"), size: 16, usage, mapped_at_creation: false }));
        None
    };
    assert!(refused().is_none());
    let error = popped(caller.pop());
    assert!(error.is_none(), "the dropped scopes keep the error from the caller's: {error:?}");
}

/// [`buffer_write`]'s buffer holds what it was given, padded with zeros to whole words as
/// [`buffer_init`]'s is, in the command buffers submitted after it.
#[test]
fn a_buffer_written_through_the_queue_holds_its_contents_padded() {
    let Ok((_, device, queue)) = open_headless(test_env::policy()) else { return };
    for contents in [&[][..], &[7][..], &[1, 2, 3, 4][..], &[1, 2, 3, 4, 5, 6][..]] {
        let buffer = ok(buffer_write(&device, &queue, "test", contents, wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_SRC));
        let mut want = contents.to_vec();
        want.resize(contents.len().div_ceil(4).max(1) * 4, 0);
        assert_eq!(buffer.size(), want.len() as u64);
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: buffer.size(),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&buffer, 0, &read, 0, buffer.size());
        queue.submit([encoder.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(ok(read.slice(..).get_mapped_range()).to_vec(), want, "{contents:?}");
    }
}

/// A buffer the device does not make is an error, as [`buffer_init`]'s is, whatever it was to hold:
/// the scene upload then keeps the previous picture.
#[test]
fn a_buffer_the_device_refuses_is_an_error_when_written() {
    let Ok((_, device, queue)) = open_headless(test_env::policy()) else { return };
    let limit = device.limits().max_buffer_size;
    // Only where asking for too much takes little memory here.
    let Some(size) = usize::try_from(limit).ok().filter(|l| *l <= 512 << 20).and_then(|l| l.checked_add(4)) else { return };
    let contents = vec![0; size];
    assert!(buffer_write(&device, &queue, "test", &contents, wgpu::BufferUsages::VERTEX).is_err());
    // The device goes on making buffers.
    assert!(buffer_write(&device, &queue, "test", &[1, 2, 3, 4], wgpu::BufferUsages::VERTEX).is_ok());
}

#[test]
fn the_hlsl_for_fxc_has_no_arrays_fxc_must_unroll_loops_for() {
    use naga::back::hlsl;
    let module = ok(naga::front::wgsl::parse_str(SHADER));
    let info = ok(naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::default()).validate(&module));
    let options = hlsl::Options {
        shader_model: hlsl::ShaderModel::V5_1,
        force_loop_bounding: true,
        restrict_indexing: true,
        fake_missing_bindings: true,
        ..Default::default()
    };
    let pipeline = hlsl::PipelineOptions::default();
    let mut out = String::new();
    ok(hlsl::Writer::new(&mut out, &options, &pipeline).write(&module, &info, None));
    assert!(out.contains("void main("), "{out}");
    // Struct members that are arrays: `float n0_[8];` inside a `struct ... { };`.
    let mut in_struct = false;
    for line in out.lines() {
        let l = line.trim();
        if l.starts_with("struct ") && !l.ends_with(';') {
            in_struct = true;
        } else if l.starts_with("};") {
            in_struct = false;
        } else if in_struct {
            assert!(!l.contains('['), "an array inside a struct: {l}");
        }
        assert!(!l.contains("]["), "a two-dimensional array: {l}");
    }
}

/// A display plan as a kernel other than solidcore could give one: owned surfaces read through
/// [`DisplayPlan`], so these tests need no kernel crate.
#[derive(Clone, Debug, Default)]
struct Plan {
    surfaces: Vec<Surface>,
    faces: Vec<FacePlan>,
}

/// An owned surface of a [`Plan`].
#[derive(Clone, Debug)]
enum Surface {
    Plane { origin: Vec3, du: Vec3, dv: Vec3 },
    Nurbs { degree: [usize; 2], knots: [Vec<f64>; 2], count: [usize; 2], ctrl: Vec<[f64; 4]> },
    Revolved { degree: usize, knots: Vec<f64>, ctrl: Vec<[f64; 4]>, origin: Vec3, axis: Vec3, transform: [[f64; 4]; 3], swap: bool },
}

impl Surface {
    /// The unit square of the XY plane.
    fn xy() -> Surface {
        Surface::Plane { origin: Vec3::ZERO, du: Vec3::X, dv: Vec3::Y }
    }
}

impl DisplayPlan for Plan {
    fn surface_count(&self) -> usize {
        self.surfaces.len()
    }
    fn surface(&self, i: usize) -> Option<PlanSurface<'_>> {
        Some(match self.surfaces.get(i)? {
            Surface::Plane { origin, du, dv } => PlanSurface::Plane { origin: *origin, du: *du, dv: *dv },
            Surface::Nurbs { degree, knots, count, ctrl } => {
                PlanSurface::Nurbs { degree: *degree, knots: [&knots[0], &knots[1]], count: *count, ctrl, closed: [false, false] }
            }
            Surface::Revolved { degree, knots, ctrl, origin, axis, transform, swap } => PlanSurface::Revolved {
                profile: cad_mesh::PlanCurve { degree: *degree, knots, ctrl },
                origin: *origin,
                axis: *axis,
                transform: *transform,
                swap: *swap,
            },
        })
    }
    fn faces(&self) -> &[FacePlan] {
        &self.faces
    }
    fn edges(&self) -> &[Vec<Vec3>] {
        &[]
    }
    fn edge_faces(&self) -> &[Vec<u32>] {
        &[]
    }
}

fn check_empty_tessellation(gpu: &TessGpu, plan: &Plan) {
    let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let evaluated = ok(gpu.evaluate(plan));
    assert!(evaluated.positions.is_empty());
    assert!(evaluated.normals.is_empty());
    assert!(evaluated.triangles.is_empty());

    let mesh = ok(gpu.prepare(plan));
    assert_eq!(mesh.vertex_count, 0);
    assert_eq!(mesh.index_count, 0);
    assert!(mesh._inputs[1].size() >= std::mem::size_of::<[u32; SURFACE_WORDS]>() as u64);
    assert!(mesh._inputs[2].size() >= std::mem::size_of::<f32>() as u64);
    assert!(mesh._inputs[3].size() >= std::mem::size_of::<[u32; VERTEX_WORDS]>() as u64);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    gpu.record(&mut encoder, &mesh);
    gpu.queue.submit([encoder.finish()]);
    ok(gpu.device.poll(wgpu::PollType::wait_indefinitely()));
    let error = pollster::block_on(scope.pop());
    assert!(error.is_none(), "{error:?}");
}

#[test]
fn tessellation_without_vertices_does_not_dispatch() {
    let Some(gpu) = gpu() else { return };
    let plan = Plan { surfaces: vec![Surface::xy()], faces: vec![FacePlan { surface: Some(0), ..Default::default() }] };
    check_empty_tessellation(&gpu, &plan);
}

#[test]
fn tessellation_without_surfaces_does_not_dispatch() {
    let Some(gpu) = gpu() else { return };
    check_empty_tessellation(&gpu, &Plan::default());
}

#[test]
fn a_regular_nurbs_patch_keeps_its_normal_with_nearly_parallel_tangents() {
    let Some(gpu) = gpu() else { return };
    let mut plan = Plan::default();
    for rise in [5e-7, 1e-24] {
        let surface = plan.surfaces.len() as u32;
        plan.surfaces.push(Surface::Nurbs {
            degree: [1, 1],
            knots: [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]],
            count: [2, 2],
            ctrl: vec![[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0], [1.0, 0.0, rise, 1.0], [2.0, 0.0, rise, 1.0]],
        });
        plan.faces.push(FacePlan { face: surface, surface: Some(surface), uv: vec![[0.0, 0.0], [0.5, 0.5], [1.0, 1.0]], ..Default::default() });
    }
    let mesh = ok(gpu.evaluate(&plan));
    assert_eq!(mesh.normals.len(), 6);
    for normal in mesh.normals {
        assert!(normal.x.abs() < 1e-5 && (normal.y + 1.0).abs() < 1e-5 && normal.z.abs() < 1e-5, "{normal:?}");
    }
}

#[test]
fn a_regular_boundary_normal_survives_large_inward_spacing() {
    let Some(gpu) = gpu() else { return };
    let mut plan = Plan::default();
    for offset in [0.0, 1e6] {
        let id = plan.surfaces.len() as u32;
        plan.surfaces.push(Surface::Nurbs {
            degree: [1, 1],
            knots: [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]],
            count: [2, 2],
            ctrl: vec![[offset, 0.0, 0.0, 1.0], [offset + 1.0, 0.0, 0.0, 1.0], [offset, 1.0, 0.0, 1.0], [offset + 1.0, 1.0, 1e6, 1.0]],
        });
        plan.faces.push(FacePlan { face: id, surface: Some(id), uv: vec![[0.0, 0.0]], ..Default::default() });
    }
    let mesh = ok(gpu.evaluate(&plan));
    assert_eq!(mesh.normals.len(), 2);
    for normal in mesh.normals {
        assert!(normal.x.abs() < 1e-6 && normal.y.abs() < 1e-6 && (normal.z - 1.0).abs() < 1e-6, "{normal:?}");
    }
}

#[test]
fn plan_validation_matches_the_packing_refusals() {
    let plan = Plan { surfaces: vec![Surface::xy()], faces: vec![FacePlan { face: 7, surface: Some(0), ..Default::default() }] };
    assert!(validate_plan(&plan).is_ok());
    assert!(PackedPlans::of(&[&plan]).is_ok());
    for reason in ["pole", "fixed", "missing surface"] {
        let mut refused = plan.clone();
        let face = &mut refused.faces[0];
        match reason {
            "pole" => face.poles.push(cad_mesh::PoleNode { node: 0, rule: cad_mesh::PoleRule::Averaged }),
            "fixed" => face.surface = None,
            _ => face.surface = Some(1),
        }
        let check = validate_plan(&refused).unwrap_err();
        let packed = PackedPlans::of(&[&refused]).unwrap_err();
        assert_eq!(check.to_string(), packed.to_string(), "{reason}");
        match reason {
            "pole" => assert!(matches!(check, GpuError::PoleNodes { face: 7 })),
            "fixed" => assert!(matches!(check, GpuError::Unsupported(_))),
            _ => assert!(matches!(check, GpuError::Failed(_))),
        }
    }
}

/// The window device's request (`window_device_request`) on top of egui-wgpu's stock one: an
/// adapter that meets the stock limits gets them unchanged, the request never asks for more than
/// the adapter offers, and the device opens with it.
#[test]
fn the_window_device_request_fits_the_adapter_and_opens() {
    let Ok((adapter, _, _)) = open_headless(test_env::policy()) else { return };
    let offered = adapter.limits();
    // egui-wgpu 0.37's own default request for this adapter.
    let base_limits =
        if adapter.get_info().backend == wgpu::Backend::Gl { wgpu::Limits::downlevel_webgl2_defaults() } else { wgpu::Limits::default() };
    let stock = wgpu::Limits { max_texture_dimension_2d: 8192, ..base_limits };
    let base = wgpu::DeviceDescriptor { label: Some("egui wgpu device"), required_limits: stock.clone(), ..Default::default() };
    let request = window_device_request(&adapter, base);
    assert!(request.required_limits.check_limits(&offered), "asks for no more than the adapter offers");
    if stock.check_limits(&offered) {
        assert_eq!(request.required_limits, stock, "an adapter that meets the stock limits gets them as they are");
    }
    assert_eq!(
        request.required_features.contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES),
        adapter.features().contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
    );
    assert_eq!(request.required_features.contains(FLOAT_DEPTH_STENCIL), adapter.features().contains(FLOAT_DEPTH_STENCIL));
    let (device, _) = ok(pollster::block_on(adapter.request_device(&request)));
    if adapter.features().contains(FLOAT_DEPTH_STENCIL) {
        let depth = depth_format(&device, true);
        assert_eq!(depth, wgpu::TextureFormat::Depth32FloatStencil8);
        assert!(view::reversed_depth(Some(depth)));
    }
}

/// Metal's slope-scaled depth bias is weaker than the other backends' (an edge on a face turned
/// 60° lost half its width on an Apple GPU), so a Metal pipeline takes twice the slope; the
/// others, and the bias's constant steps and clamp, stay as written.
#[test]
fn a_metal_pipeline_takes_twice_the_slope_scale_and_no_other_backend_does() {
    let bias = view::FACE_BIAS;
    for backend in [wgpu::Backend::Vulkan, wgpu::Backend::Dx12, wgpu::Backend::Gl, wgpu::Backend::BrowserWebGpu, wgpu::Backend::Noop] {
        let same = view::with_slope_gain(bias, view::slope_gain(backend));
        assert_eq!((same.constant, same.slope_scale, same.clamp), (bias.constant, bias.slope_scale, bias.clamp), "{backend:?}");
    }
    let metal = view::with_slope_gain(bias, view::slope_gain(wgpu::Backend::Metal));
    assert_eq!(metal.slope_scale, 2.0 * bias.slope_scale);
    assert_eq!((metal.constant, metal.clamp), (bias.constant, bias.clamp));
}

#[test]
fn packed_plans_of_at_rebases_plane_nurbs_revolved_and_pinned_vertices() {
    let shift = Vec3::new(100_000.0, -200_000.0, 50_000.0);
    let make_plan = |offset: Vec3| {
        let h = |x: f64, y: f64, z: f64, w: f64| [(x + offset.x) * w, (y + offset.y) * w, (z + offset.z) * w, w];
        let mut plan = Plan {
            surfaces: vec![
                Surface::Plane { origin: offset + Vec3::new(0.1, 0.2, 0.3), du: Vec3::X, dv: Vec3::Y },
                Surface::Nurbs {
                    degree: [1, 1],
                    knots: [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]],
                    count: [2, 2],
                    ctrl: vec![h(0.0, 0.0, 0.0, 1.0), h(0.6, 0.0, 0.0, 2.0), h(0.0, 0.4, 0.0, 1.0), h(0.6, 0.4, 0.25, 0.5)],
                },
                Surface::Revolved {
                    degree: 1,
                    knots: vec![0.0, 0.0, 1.0, 1.0],
                    ctrl: vec![h(0.05, 0.0, 0.0, 1.0), h(0.05, 0.0, 0.15, 2.0)],
                    origin: offset + Vec3::new(0.2, 0.2, 0.1),
                    axis: Vec3::Z,
                    transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
                    swap: false,
                },
            ],
            faces: vec![FacePlan {
                face: 0,
                surface: Some(0),
                uv: vec![[0.0, 0.0], [0.1, 0.2]],
                fixed: vec![offset + Vec3::new(0.05, 0.15, 0.25)],
                ..Default::default()
            }],
        };
        plan.faces.push(FacePlan { face: 1, surface: Some(1), uv: vec![[0.5, 0.5]], ..Default::default() });
        plan.faces.push(FacePlan { face: 2, surface: Some(2), uv: vec![[0.0, 0.5]], ..Default::default() });
        plan
    };
    let at_zero = make_plan(Vec3::ZERO);
    let far = make_plan(shift);
    let want = ok(PackedPlans::of(&[&at_zero]));
    assert_eq!(ok(PackedPlans::of_at(&[&at_zero], Vec3::ZERO)), want);
    let got = ok(PackedPlans::of_at(&[&far], shift));
    assert_eq!(got.surfaces, want.surfaces);
    assert_eq!(got.vertices, want.vertices);
    assert_eq!(got.data.len(), want.data.len());
    // Revolved packs its profile relative to its revolution origin (same offset subtracted from both).
    let plane_start = want.surfaces[8] as usize;
    for k in 0..3 {
        assert!((got.data[plane_start + k] - want.data[plane_start + k]).abs() < 1e-6);
    }
    let nurbs_ctrl = want.surfaces[SURFACE_WORDS + 7] as usize;
    for k in 0..16 {
        assert!((got.data[nurbs_ctrl + k] - want.data[nurbs_ctrl + k]).abs() < 1e-6, "nurbs[{k}]");
    }
    let rev_origin = want.surfaces[2 * SURFACE_WORDS + 8] as usize;
    assert_eq!(&got.data[rev_origin..rev_origin + 3], &[0.0, 0.0, 0.0]);
    let rev_transform = rev_origin + 6;
    assert!((got.data[rev_transform + 3] - 0.2).abs() < 1e-6);
    assert!((got.data[rev_transform + 7] - 0.2).abs() < 1e-6);
    assert!((got.data[rev_transform + 11] - 0.1).abs() < 1e-6);
    // Pinned vertex in far plan is shifted to match zero plan exactly.
    let pinned_bits = &got.vertices[4..7];
    let want_pinned = &want.vertices[4..7];
    assert_eq!(pinned_bits, want_pinned);
}
