use std::sync::Arc;

use scx_num::units::Length;
use scx_num::vector2d::Point2;
use scx_num::vector3d::{Point3, Vec3};
use scx_nurbs::KnotVector;
use scx_nurbs_surface::{Net, NurbsSurface};

use super::*;

/// A plan with no faces, to add surfaces and faces to by hand.
fn empty_plan() -> TessPlan {
    TessPlan {
        mesh: Arc::new(scx_tess_model::Mesh::default()),
        edge_faces: Vec::new(),
        surfaces: Vec::new(),
        faces: Vec::new(),
        unmeshed: Vec::new(),
    }
}

/// Every id its own index: a body whose faces and edges have no gaps.
const SAME: [u32; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];

/// `plan` numbered as a body with no gaps numbers it.
fn numbered(plan: &TessPlan) -> NumberedPlan<'_> {
    NumberedPlan { plan, faces: &SAME, edges: &SAME }
}

/// Face `id`'s share of a plan on `surface`, at the parameters `uv`.
fn face_plan(id: u32, surface: Option<u32>, uv: &[[f64; 2]]) -> scx_tess_model::FacePlan {
    scx_tess_model::FacePlan {
        face: scx_tess_model::FaceIndex::new(id),
        surface,
        uv: uv.iter().map(|&[u, v]| Point2::new(u, v)).collect(),
        index: Vec::new(),
        fixed: Vec::new(),
        normals: Vec::new(),
        flip: false,
        triangles: Vec::new(),
        poles: Vec::new(),
        gap: Length::ZERO,
    }
}

/// The plane `origin + u x + v y` through the origin.
fn xy_plane() -> PlanSurface {
    PlanSurface::Plane { origin: Point3::new(0.0, 0.0, 0.0), du: Vec3::new(1.0, 0.0, 0.0), dv: Vec3::new(0.0, 1.0, 0.0) }
}

/// The bilinear patch on `[0, 1]²` with corners `c`, u fastest (`c[j·2 + i]` at `(i, j)`).
fn bilinear(c: [[f64; 3]; 4]) -> PlanSurface {
    let knots = || ok(KnotVector::new(1, vec![0.0, 0.0, 1.0, 1.0]));
    // scx's net is u outer.
    let net = ok(Net::new(2, 2, vec![c[0], c[2], c[1], c[3]]));
    PlanSurface::Nurbs { net: Arc::new(ok(NurbsSurface::new(knots(), knots(), net, None))), closed: [false, false] }
}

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

fn check_empty_tessellation(gpu: &TessGpu, plan: &TessPlan) {
    let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let evaluated = ok(gpu.evaluate(numbered(plan)));
    assert!(evaluated.positions.is_empty());
    assert!(evaluated.normals.is_empty());
    assert!(evaluated.triangles.is_empty());

    let mesh = ok(gpu.prepare(numbered(plan)));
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
    let mut plan = empty_plan();
    plan.surfaces = vec![xy_plane()];
    plan.faces = vec![face_plan(0, Some(0), &[])];
    check_empty_tessellation(&gpu, &plan);
}

#[test]
fn tessellation_without_surfaces_does_not_dispatch() {
    let Some(gpu) = gpu() else { return };
    check_empty_tessellation(&gpu, &empty_plan());
}

#[test]
fn a_regular_nurbs_patch_keeps_its_normal_with_nearly_parallel_tangents() {
    let Some(gpu) = gpu() else { return };
    let mut plan = empty_plan();
    for rise in [5e-7, 1e-24] {
        let surface = plan.surfaces.len() as u32;
        plan.surfaces.push(bilinear([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, rise], [2.0, 0.0, rise]]));
        plan.faces.push(face_plan(surface, Some(surface), &[[0.0, 0.0], [0.5, 0.5], [1.0, 1.0]]));
    }
    let mesh = ok(gpu.evaluate(numbered(&plan)));
    assert_eq!(mesh.normals.len(), 6);
    for normal in mesh.normals {
        assert!(normal.x.abs() < 1e-5 && (normal.y + 1.0).abs() < 1e-5 && normal.z.abs() < 1e-5, "{normal:?}");
    }
}

#[test]
fn a_regular_boundary_normal_survives_large_inward_spacing() {
    let Some(gpu) = gpu() else { return };
    let mut plan = empty_plan();
    for offset in [0.0, 1e6] {
        let id = plan.surfaces.len() as u32;
        plan.surfaces.push(bilinear([[offset, 0.0, 0.0], [offset + 1.0, 0.0, 0.0], [offset, 1.0, 0.0], [offset + 1.0, 1.0, 1e6]]));
        plan.faces.push(face_plan(id, Some(id), &[[0.0, 0.0]]));
    }
    let mesh = ok(gpu.evaluate(numbered(&plan)));
    assert_eq!(mesh.normals.len(), 2);
    for normal in mesh.normals {
        assert!(normal.x.abs() < 1e-6 && normal.y.abs() < 1e-6 && (normal.z - 1.0).abs() < 1e-6, "{normal:?}");
    }
}

/// A face the body does not number (an id with no live face) is left out of the packing.
#[test]
fn a_face_the_body_does_not_number_is_left_out() {
    let mut plan = empty_plan();
    plan.surfaces = vec![xy_plane()];
    plan.faces = vec![face_plan(0, Some(0), &[[0.0, 0.0]]), face_plan(1, Some(0), &[[1.0, 0.0], [0.0, 1.0]])];
    let faces = [u32::MAX, 0];
    let packed = ok(PackedPlans::of(&[NumberedPlan { plan: &plan, faces: &faces, edges: &[] }]));
    assert_eq!(packed.count, 2);
}

#[test]
fn plan_validation_matches_the_packing_refusals() {
    let mut plan = empty_plan();
    plan.surfaces = vec![xy_plane()];
    plan.faces = vec![face_plan(7, Some(0), &[])];
    assert!(validate_plan(numbered(&plan)).is_ok());
    assert!(PackedPlans::of(&[numbered(&plan)]).is_ok());
    for reason in ["pole", "fixed", "missing surface"] {
        let mut refused = plan.clone();
        let face = &mut refused.faces[0];
        match reason {
            "pole" => face.poles.push(scx_tess_model::PoleNode { node: 0, rule: scx_tess_model::PoleRule::Averaged }),
            "fixed" => face.surface = None,
            _ => face.surface = Some(1),
        }
        let check = validate_plan(numbered(&refused)).unwrap_err();
        let packed = PackedPlans::of(&[numbered(&refused)]).unwrap_err();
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
