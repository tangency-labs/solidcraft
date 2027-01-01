use solidcraft_geom::prelude::*;
use solidcraft_kernel::{Body, BoolOp};
use solidcraft_kernel_api::Vec3;

use solidcraft_kernel::api::TessPlan;
use solidcraft_kernel::services::tess::EvalSurface;
use solidcraft_viewport_gpu::{GpuError, PackedPlans, SHADER, TessGpu, VERTEX_STRIDE};

/// The adapter policy this crate's GPU tests run under: the host's, from its environment.
pub(crate) fn policy() -> solidcraft_viewport_gpu::select::Policy {
    crate::env::policy().unwrap_or_else(|e| panic!("{e}"))
}

/// The plan the kernel hands out (plain data), as the model holds it.
type GeomPlan = TessPlan;

/// A plan written out in solidcore-tess's form, for plans built from literal numbers.
type KernelPlan = solidcraft_kernel::services::tess::TessPlan;

/// `plan` as the model hands it to the GPU ([`solidcraft_engine::doc::gpu_plan`]).
fn gpu_form(plan: &GeomPlan) -> TessPlan {
    solidcraft_engine::doc::gpu_plan::gpu_plan(plan)
}

/// The GPU, or `None` with a note when the machine has no adapter (CI runners without a GPU).
/// A device that cannot build the pipeline fails the test: that is a shader the device rejects
/// (as D3D12's FXC once did), not a missing GPU. `SOLIDCRAFT_REQUIRE_GPU=1` (the Windows CI job,
/// on the WARP software adapter) fails without an adapter too. The device is the one this
/// module's tests share ([`shared_device`]).
fn gpu() -> Option<TessGpu> {
    usable(shared_device().and_then(|(adapter, device, queue)| TessGpu::new(adapter.get_info().name, device, queue)))
}

/// [`gpu`] on a device of its own, which closes when the `TessGpu` is dropped: for the test of
/// device lifetimes, which must open and close a device each time.
fn fresh_gpu() -> Option<TessGpu> {
    usable(TessGpu::headless(crate::tests::policy()))
}

/// The tessellator `opened` gave, or `None` with a note when there is no adapter ([`gpu`]).
fn usable(opened: Result<TessGpu, GpuError>) -> Option<TessGpu> {
    match opened {
        Ok(g) => {
            eprintln!("GPU: {}", g.adapter_name());
            Some(g)
        }
        Err(e @ GpuError::Pipeline(_)) => panic!("{e}"),
        Err(e) if std::env::var_os("SOLIDCRAFT_REQUIRE_GPU").is_some() => panic!("a GPU is required here: {e}"),
        Err(e) => {
            eprintln!("skipping the GPU comparison: {e}");
            None
        }
    }
}

/// The device this module's tests share, opened by the first test that asks while none is open.
/// It closes when the last test thread that asked for it ends.
///
/// With a device each, every test closed one as it ended. NVIDIA's Linux driver deadlocks when
/// one thread ends while another closes a Vulkan device, and libtest ends a thread with every
/// test, so the test run froze now and then. `solidcraft-viewport-gpu`'s own tests share their
/// device for the same reason (#10232).
fn shared_device() -> Result<Opened, GpuError> {
    shared().map(|opened| (*opened).clone())
}

/// An adapter, device and queue, as [`solidcraft_viewport_gpu::open_headless`] hands them out.
type Opened = (wgpu::Adapter, wgpu::Device, wgpu::Queue);

/// [`shared_device`]'s device as its sharers hold it: one allocation for each open device.
fn shared() -> Result<std::sync::Arc<Opened>, GpuError> {
    use std::sync::{Arc, Mutex, PoisonError, Weak};
    static SHARED: Mutex<Weak<Opened>> = Mutex::new(Weak::new());
    thread_local! {
        /// The shared device this thread asked for, held until the thread ends.
        static HELD: std::cell::RefCell<Option<Arc<Opened>>> = const { std::cell::RefCell::new(None) };
    }
    // Held while a device opens, so tests that start together open one device, not one each.
    let mut shared = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    let opened = match shared.upgrade() {
        Some(opened) => opened,
        None => {
            let opened = Arc::new(solidcraft_viewport_gpu::open_headless(crate::tests::policy())?);
            *shared = Arc::downgrade(&opened);
            opened
        }
    };
    drop(shared);
    // The last thread to end closes the device from `HELD`'s destructor, and closing it takes
    // wgpu's snatch lock, which a debug build records in a thread-local of wgpu's. A poll uses
    // that thread-local before `HELD`, so it outlives `HELD` (thread-locals are destroyed in the
    // reverse order of their first use).
    // On Metal, closing the queue waits for it inside an autorelease pool, which a debug build
    // of objc2 records in a thread-local of its own; making a buffer opens a pool on Metal (and
    // does nothing of the kind elsewhere), so that thread-local outlives `HELD` too. As
    // `solidcraft-viewport-gpu`'s `test_env::shared_headless` does.
    let _ = opened.1.poll(wgpu::PollType::Poll);
    opened
        .1
        .create_buffer(&wgpu::BufferDescriptor { label: None, size: 4, usage: wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
        .destroy();
    HELD.with(|held| *held.borrow_mut() = Some(opened.clone()));
    Ok(opened)
}

/// A test that asks twice gets one device, not a second one: its first device stays open, and
/// no test closes a device while another runs (#31228). The allocations are compared, not the
/// devices: wgpu compares a device by an id that the first device of every instance shares.
#[test]
fn a_test_thread_gets_the_same_shared_device_each_time_it_asks() {
    let first = match shared() {
        Ok(opened) => opened,
        Err(e) => {
            assert!(std::env::var_os("SOLIDCRAFT_REQUIRE_GPU").is_none(), "a GPU is required here: {e}");
            eprintln!("skipping: {e}");
            return;
        }
    };
    let second = ok(shared());
    assert!(std::sync::Arc::ptr_eq(&first, &second), "a second request opened a second device");
}

/// Native teardown can fail after the test body returns, so verify a fresh process's exit too.
#[test]
fn fresh_headless_devices_finish_and_their_process_exits() {
    const CHILD: &str = "SOLIDCRAFT_GPU_LIFETIME_TEST_CHILD";
    const COMPLETE: &str = "headless GPU lifetimes completed: 10";
    const UNAVAILABLE: &str = "headless GPU lifetimes unavailable";
    if std::env::var_os(CHILD).as_deref() == Some(std::ffi::OsStr::new("1")) {
        // NVIDIA's Linux driver deadlocks when a thread ends while another destroys a Vulkan
        // device: the ending thread's EGL cleanup waits for the driver's lock, and the device's
        // destruction waits for a driver thread that waits for it too (#10232's third freeze).
        // Neither worker ends until both have dropped every device; the wait is in a guard, so
        // a worker that panics still lets the other go.
        struct Together<'a>(&'a std::sync::Barrier);
        impl Drop for Together<'_> {
            fn drop(&mut self) {
                self.0.wait();
            }
        }
        let barrier = std::sync::Barrier::new(2);
        let made = std::thread::scope(|scope| {
            let create = || {
                let _together = Together(&barrier);
                let mut made = 0;
                for _ in 0..5 {
                    let Some(device) = fresh_gpu() else { return made };
                    assert!(!device.adapter_name().is_empty());
                    drop(device);
                    made += 1;
                }
                made
            };
            let first = scope.spawn(create);
            // A second worker that can't start would leave the first waiting for it: wait in
            // its place, so the first ends and the failure shows at once.
            let second = match std::thread::Builder::new().spawn_scoped(scope, create) {
                Ok(second) => second,
                Err(e) => {
                    barrier.wait();
                    panic!("the second GPU worker could not start: {e}");
                }
            };
            [ok(first.join()), ok(second.join())]
        });
        if made == [0, 0] && std::env::var_os("SOLIDCRAFT_REQUIRE_GPU").is_none() {
            println!("{UNAVAILABLE}");
            return;
        }
        assert_eq!(made, [5, 5], "both workers must finish every actual GPU lifetime");
        println!("{COMPLETE}");
        return;
    }
    let mut child = ok(std::process::Command::new(ok(std::env::current_exe()))
        .args(["--exact", "tests::fresh_headless_devices_finish_and_their_process_exits", "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn());
    // This bounds a stuck native destructor; it is not a performance expectation.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(300);
    let stdout_pipe = ok(child.stdout.take().ok_or("missing child stdout pipe"));
    let stderr_pipe = ok(child.stderr.take().ok_or("missing child stderr pipe"));
    fn drain(mut pipe: impl std::io::Read) -> (Vec<u8>, std::io::Result<usize>, bool) {
        const CAPTURE_LIMIT: usize = 4 * 1024 * 1024;
        let mut bytes = Vec::new();
        let mut buffer = [0; 8192];
        let mut total = 0_usize;
        let mut truncated = false;
        loop {
            match pipe.read(&mut buffer) {
                Ok(0) => return (bytes, Ok(total), truncated),
                Ok(count) => {
                    total = total.saturating_add(count);
                    let keep = count.min(CAPTURE_LIMIT.saturating_sub(bytes.len()));
                    bytes.extend_from_slice(&buffer[..keep]);
                    truncated |= keep < count;
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return (bytes, Err(error), truncated),
            }
        }
    }
    let (timed_out, poll_error, kill_error, status, stdout, stderr) = std::thread::scope(|scope| {
        let stdout = match std::thread::Builder::new().name("gpu-test-stdout".into()).spawn_scoped(scope, move || drain(stdout_pipe)) {
            Ok(reader) => reader,
            Err(error) => {
                let kill = child.kill();
                let status = child.wait();
                panic!("could not start GPU child stdout reader: {error}; kill={kill:?}, status={status:?}");
            }
        };
        let stderr = match std::thread::Builder::new().name("gpu-test-stderr".into()).spawn_scoped(scope, move || drain(stderr_pipe)) {
            Ok(reader) => reader,
            Err(error) => {
                let kill = child.kill();
                let status = child.wait();
                let drained = stdout.join();
                panic!("could not start GPU child stderr reader: {error}; kill={kill:?}, status={status:?}, stdout={drained:?}");
            }
        };
        let mut poll_error = None;
        let mut kill_error = None;
        let timed_out = loop {
            match child.try_wait() {
                Ok(Some(_)) => break false,
                Ok(None) => {}
                Err(error) => {
                    poll_error = Some(error);
                    kill_error = child.kill().err();
                    break false;
                }
            }
            if std::time::Instant::now() >= deadline {
                kill_error = child.kill().err();
                break true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        let status = child.wait();
        (timed_out, poll_error, kill_error, status, ok(stdout.join()), ok(stderr.join()))
    });
    let (stdout_bytes, stdout_read, stdout_truncated) = stdout;
    let (stderr_bytes, stderr_read, stderr_truncated) = stderr;
    let stdout = String::from_utf8_lossy(&stdout_bytes);
    let stderr = String::from_utf8_lossy(&stderr_bytes);
    assert!(
        !timed_out
            && poll_error.is_none()
            && status.as_ref().is_ok_and(|status| status.success())
            && stdout_read.is_ok()
            && stderr_read.is_ok()
            && !stdout_truncated
            && !stderr_truncated,
        "native GPU child timed_out={timed_out}, status={status:?}, poll={poll_error:?}, kill={kill_error:?}, stdout={stdout_read:?}, stderr={stderr_read:?}, truncated=({stdout_truncated},{stderr_truncated}):\n{stdout}\n{stderr}"
    );
    assert!(
        stdout.contains(COMPLETE) || (std::env::var_os("SOLIDCRAFT_REQUIRE_GPU").is_none() && stdout.contains(UNAVAILABLE)),
        "the child must execute the scoped GPU lifetimes: {stdout}\n{stderr}"
    );
}

/// A shader the device rejects when the pipeline is created (its binding 1 is writable, the
/// layout's read-only), standing in for one a device's compiler cannot build.
const REJECTED: &str = "
@group(0) @binding(1) var<storage, read_write> surfaces: array<u32>;
@group(0) @binding(4) var<storage, read_write> out: array<vec4<f32>>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    surfaces[gid.x] = 1u;
    out[gid.x] = vec4<f32>(0.0);
}
";

/// A pipeline the device cannot build is an error the caller can fall back from (to the CPU
/// mesh), not a panic in the device's uncaptured-error handler; and the device stays usable.
#[test]
fn a_pipeline_the_device_rejects_is_an_error_not_a_crash() {
    let (adapter, device, queue) = match shared_device() {
        Ok(d) => d,
        Err(e) => {
            assert!(std::env::var_os("SOLIDCRAFT_REQUIRE_GPU").is_none(), "a GPU is required here: {e}");
            eprintln!("skipping: {e}");
            return;
        }
    };
    let name = adapter.get_info().name;
    match TessGpu::with_shader(name.clone(), device.clone(), queue.clone(), REJECTED) {
        Err(GpuError::Pipeline(e)) => eprintln!("rejected as expected: {e}"),
        Err(e) => panic!("unexpected error: {e}"),
        Ok(_) => panic!("the rejected shader built a pipeline"),
    }
    // Not wgsl at all: also an error, not a panic.
    assert!(matches!(TessGpu::with_shader(name.clone(), device.clone(), queue.clone(), "fn main( {"), Err(GpuError::Pipeline(_))));
    // The same device then builds the real pipeline and evaluates on it.
    let gpu = ok(TessGpu::new(name, device, queue));
    let body = ok(solidcraft_kernel::torus(Vec3::ZERO, 6.0, 1.5));
    let plan = ok(body.mesh_plan(&solidcraft_kernel::MeshTolerance::chord(0.01)));
    assert_eq!(ok(gpu.evaluate(&gpu_form(&plan))).positions.len(), ok(solidcraft_kernel::evaluate::plan_mesh(&plan)).positions.len());
}

/// The shader as the D3D12 backend translates it (naga's HLSL for shader model 5.1, the FXC
/// target, with wgpu's options) avoids what FXC cannot compile without unrolling a loop:
/// arrays inside structs and two-dimensional arrays written by a loop counter. Runs everywhere;
/// the Windows CI job compiles the real thing with FXC.
/// The shader's basis slots hold the highest degree the CPU evaluator takes, so every surface
/// the CPU evaluates the GPU evaluates too.
#[test]
fn the_shader_takes_every_degree_the_cpu_evaluator_does() {
    let slots = format!("const W: u32 = {}u;", solidcraft_geom::bspline::MAX_SPLINE_DEGREE + 1);
    assert!(SHADER.contains(&slots), "tess.wgsl must declare `{slots}`");
}

/// Older NVIDIA Vulkan drivers (a Kepler GeForce GT 730 on 456.71) misread an array value indexed
/// by a loop counter: with the NURBS basis held in `let`, a third of a model's vertices came out
/// millimetres off and the view showed stretched wedges, while D3D12 on the same card was right
/// (#18685). The same arrays held in `var` are read right, so the shader indexes arrays only
/// through a variable.
#[test]
fn the_shader_indexes_arrays_only_through_variables() {
    let module = ok(naga::front::wgsl::parse_str(SHADER));
    let info = ok(naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module));
    let functions = module.functions.iter().map(|(handle, function)| (function, &info[handle]));
    let entries = module.entry_points.iter().enumerate().map(|(i, entry)| (&entry.function, info.get_entry_point(i)));
    for (function, function_info) in functions.chain(entries) {
        for (handle, expression) in function.expressions.iter() {
            let naga::Expression::Access { base, .. } = expression else { continue };
            let base_type = function_info[*base].ty.inner_with(&module.types);
            assert!(
                !matches!(base_type, naga::TypeInner::Array { .. }),
                "{:?} indexes an array value by a run-time index ({handle:?}): hold the array in a `var`",
                function.name
            );
        }
    }
}

/// Browsers compile WGSL with Tint, which keeps a rule of the WGSL grammar that naga doesn't: a
/// shift, `&`, `|` and `^` don't mix in one expression without parentheses (`a << 3u | b` is
/// refused, `(a << 3u) | b` isn't). A shader that breaks it runs on the desktop and leaves the
/// web app's 3D view black (#11080). Every shader in the repository keeps to it.
#[test]
fn no_shader_mixes_shifts_and_bitwise_operators_without_parentheses() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut shaders = Vec::new();
    let mut dirs = vec![root.join("assets"), root.join("crates"), root.join("vendor")];
    while let Some(dir) = dirs.pop() {
        for entry in ok(std::fs::read_dir(&dir)) {
            let path = ok(entry).path();
            if path.is_dir() {
                if !path.ends_with("target") {
                    dirs.push(path);
                }
            } else if path.extension().is_some_and(|e| e == "wgsl") {
                shaders.push(path);
            }
        }
    }
    assert!(shaders.iter().any(|p| p.ends_with("crates/viewport-gpu/shaders/viewport.wgsl")), "{shaders:?}");
    let mut found = Vec::new();
    for path in &shaders {
        for (n, line) in ok(std::fs::read_to_string(path)).lines().enumerate() {
            if let Some(ops) = mixed_bitwise(line) {
                found.push(format!("{}:{}: {ops}: {}", path.display(), n + 1, line.trim()));
            }
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
    // The check finds the line #11080 reported, and takes it parenthesized.
    assert_eq!(mixed_bitwise("let v = ((x ^ y) & 1u) << 3u | (y & 1u) << 2u;").as_deref(), Some("shift and |"));
    assert_eq!(mixed_bitwise("let v = (((x ^ y) & 1u) << 3u) | ((y & 1u) << 2u);"), None);
    assert_eq!(mixed_bitwise("let a = f(&p, x & 1u, y | 2u) && b || c; // x << 1u | y"), None);
    assert_eq!(mixed_bitwise("var<storage> m: array<vec2<f32>>; let b = a & 1u ^ c;").as_deref(), Some("& and ^"));
}

/// The bitwise operators (a shift, `&`, `|`, `^`) that one parenthesized group of a WGSL line
/// mixes, when it mixes more than one: what WGSL needs parentheses for. `&&`, `||`, an
/// address-of `&` and a `>>` closing two generic brackets (`vec2<f32>>`) aren't counted.
fn mixed_bitwise(line: &str) -> Option<String> {
    let chars: Vec<char> = line.split("//").next().unwrap_or("").chars().collect();
    let at = |i: usize| chars.get(i).copied().unwrap_or(' ');
    let mixed = |g: &Vec<&str>| (g.len() > 1).then(|| g.join(" and "));
    let mut groups: Vec<Vec<&str>> = vec![Vec::new()];
    let (mut i, mut prev) = (0, ' ');
    while i < chars.len() {
        let (c, next) = (at(i), at(i + 1));
        let mut op = None;
        match c {
            '(' | '[' => groups.push(Vec::new()),
            ')' | ']' | ',' | ';' | '{' | '}' => {
                if let Some(m) = groups.last().and_then(mixed) {
                    return Some(m);
                }
                if matches!(c, ')' | ']') && groups.len() > 1 {
                    groups.pop();
                } else if let Some(g) = groups.last_mut() {
                    g.clear();
                }
            }
            '<' if next == '<' => {
                op = Some("shift");
                i += 1;
            }
            '>' if next == '>' => {
                let after = at(i + 2);
                if after == ' ' || after == '_' || after.is_alphanumeric() {
                    op = Some("shift");
                }
                i += 1;
            }
            '&' | '|' if next == c => i += 1,
            '&' if prev == '_' || prev == ')' || prev == ']' || prev.is_alphanumeric() => op = Some("&"),
            '|' => op = Some("|"),
            '^' => op = Some("^"),
            _ => {}
        }
        if let (Some(op), Some(g)) = (op, groups.last_mut())
            && !g.contains(&op)
        {
            g.push(op);
        }
        if !at(i).is_whitespace() {
            prev = at(i);
        }
        i += 1;
    }
    groups.iter().find_map(mixed)
}

fn ok<T, E: std::fmt::Debug>(r: std::result::Result<T, E>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => panic!("{e:?}"),
    }
}

fn bodies() -> Vec<(&'static str, Body)> {
    let bx = ok(solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 4.0)));
    let pin = ok(solidcraft_kernel::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::Z, 2.0, 6.0));
    let cross = ok(solidcraft_kernel::cylinder(Vec3::new(5.0, -1.0, 2.0), Vec3::Y, 1.0, 12.0));
    let cut = |a: &Body, b: &Body| ok(solidcraft_kernel::boolean(a, b, BoolOp::Cut)).unwrap_or_else(|| a.clone());
    let edges = [Vec3::new(5.0, 0.0, 4.0), Vec3::new(10.0, 5.0, 4.0), Vec3::new(5.0, 10.0, 4.0), Vec3::new(0.0, 5.0, 4.0)];
    vec![
        ("box with a hole", cut(&bx, &pin)),
        ("cross hole", cut(&pin, &cross)),
        ("torus", ok(solidcraft_kernel::torus(Vec3::ZERO, 6.0, 1.5))),
        ("fillets", ok(solidcraft_kernel::fillet(&bx, &edges, 1.5))),
        ("sphere", ok(solidcraft_kernel::sphere(Vec3::ZERO, 12.0))),
        (
            "mirrored",
            ok(solidcraft_kernel::transform_matrix(&pin, [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [3.0, 0.0, 1.0, 1.0]])),
        ),
    ]
}

#[test]
fn higher_order_rational_pole_normals_match_their_exact_plane_on_the_gpu() {
    let Some(gpu) = gpu() else { return };
    let mut plan = KernelPlan::default();
    let mut expected_normals = Vec::new();

    for degree in [2, 6, solidcraft_geom::bspline::MAX_SPLINE_DEGREE] {
        for scale in [1e-7, 1.0, 1e7] {
            for rational in [false, true] {
                for reverse in [false, true] {
                    for swap in [false, true] {
                        let degrees = if swap { [1, degree] } else { [degree, 1] };
                        let counts = degrees.map(|d| d + 1);
                        let knots = degrees.map(|d| std::iter::repeat_n(0.0, d + 1).chain(std::iter::repeat_n(1.0, d + 1)).collect());
                        let mut controls = Vec::new();
                        for j in 0..counts[1] {
                            for i in 0..counts[0] {
                                let (r, t) = if swap { (j, i) } else { (i, j) };
                                let r = if reverse { degree - r } else { r };
                                let x = r as f64 / degree as f64;
                                let z = (r * r.saturating_sub(1)) as f64 / (degree * (degree - 1)) as f64 * t as f64;
                                let w = if rational { 1.0 + 0.1 * (r % 3) as f64 } else { 1.0 };
                                controls.push([scale * (7.0 + x) * w, scale * 2.0 * w, scale * (5.0 + z) * w, w]);
                            }
                        }
                        // The entire rational surface is in y=2*scale; its
                        // positive-r side has outward normal -Y. At r=0 the
                        // cross product vanishes quadratically, not linearly.
                        let surface = EvalSurface::nurbs(degrees, knots, counts, controls);
                        let expected = Vec3::Y * if reverse != swap { 1.0 } else { -1.0 };
                        for t in [0.0, 0.37, 1.0] {
                            let pole = if reverse { 1.0 } else { 0.0 };
                            let uv = if swap { [t, pole] } else { [pole, t] };
                            let surface_id = plan.surfaces.len() as u32;
                            plan.surfaces.push(surface.clone());
                            plan.faces.push(solidcraft_kernel::services::tess::FacePlan {
                                face: surface_id,
                                surface: Some(surface_id),
                                uv: vec![uv],
                                ..Default::default()
                            });
                            expected_normals.push(expected);
                        }
                    }
                }
            }
        }
    }
    let got = ok(gpu.evaluate(&plan));
    assert_eq!(got.normals.len(), expected_normals.len());
    for (i, (normal, expected)) in got.normals.iter().zip(&expected_normals).enumerate() {
        assert!(normal.dist(*expected) < 2e-3, "pole {i}: {normal:?}, exact {expected:?}");
    }
}

/// Different weights on a collapsed rational boundary must not turn placement
/// roundoff into a new pole normal. Keep the CPU rigid-placement contract as
/// strict as the document's placed-plan test, and compare the GPU too.
#[test]
fn rational_sphere_pole_normals_follow_rigid_placements_on_cpu_and_gpu() {
    let Some(gpu) = gpu() else { return };
    let body = ok(solidcraft_kernel::sphere(Vec3::new(0.0, 1.0, 2.0), 3.0));
    let plan = ok(body.mesh_plan(&solidcraft_kernel::MeshTolerance { chord: (body.size() * 1e-3).max(1e-3), angle: Some(20f64.to_radians()) }));
    let local = ok(solidcraft_kernel::evaluate::plan_mesh(&plan));
    for matrix in [
        solidcraft_engine::doc::rigid(Vec3::new(10.0, 20.0, 30.0), Vec3::ZERO, Vec3::Z, 0.7),
        solidcraft_engine::doc::rigid(Vec3::new(-4.0, 5.0, 1.0), Vec3::new(1.0, 1.0, 0.0), Vec3::X, 1.1),
    ] {
        let placed = solidcraft_kernel::transformed_plan(&plan, &matrix);
        let cpu = ok(solidcraft_kernel::evaluate::plan_mesh(&placed));
        let gpu = ok(gpu.evaluate(&gpu_form(&placed)));
        assert_eq!(cpu.normals.len(), local.normals.len());
        assert_eq!(gpu.normals.len(), local.normals.len());
        for (index, ((local, cpu), gpu)) in local.normals.iter().zip(&cpu.normals).zip(&gpu.normals).enumerate() {
            let expected = solidcraft_engine::doc::apply_vector(&matrix, *local);
            assert!(expected.dist(*cpu) < 1e-9, "CPU pole placement vertex{index}: expected{expected:?}, actual{cpu:?}");
            assert!(expected.dist(*gpu) < 2e-3, "GPU pole placement vertex{index}: expected{expected:?}, actual{gpu:?}");
        }
    }
}
#[test]
fn gpu_evaluation_matches_the_cpu() {
    let Some(gpu) = gpu() else { return };
    for (name, body) in bodies() {
        let plan = ok(body.mesh_plan(&solidcraft_kernel::MeshTolerance::chord(0.01)));
        let cpu = ok(solidcraft_kernel::evaluate::plan_mesh(&plan));
        let got = ok(gpu.evaluate(&gpu_form(&plan)));
        assert_eq!(got.triangles, cpu.triangles, "{name}");
        assert_eq!(got.tri_face, cpu.tri_face, "{name}");
        assert_eq!(got.positions.len(), cpu.positions.len(), "{name}");
        let size = 20.0;
        for (k, (p, q)) in got.positions.iter().zip(&cpu.positions).enumerate() {
            assert!(p.dist(*q) < size * 1e-5, "{name}: vertex {k} at {p:?}, CPU {q:?}");
        }
        for (k, (n, m)) in got.normals.iter().zip(&cpu.normals).enumerate() {
            assert!(n.dist(*m) < 2e-3, "{name}: normal {k} {n:?}, CPU {m:?}");
        }
        // Fixed edge nodes are exact: shared boundaries are bit-identical to the CPU mesh's.
        let mut k = 0;
        for f in &plan.faces {
            for (j, p) in f.fixed.iter().enumerate() {
                assert_eq!(got.positions.get(k + j), Some(p), "{name}");
            }
            k += f.uv.len();
        }
    }
}

/// A sphere's pole has no cross product to give its normal: the shader takes it from a step
/// inside, and that step must stay in the surface's parameter range. Stepping out of it gave a
/// normal from the other side of the sphere, the dark quarter-disc at a fillet's corner patch
/// (#14889).
#[test]
fn a_spheres_pole_normal_is_the_surfaces_normal_on_the_gpu() {
    let Some(gpu) = gpu() else { return };
    let body = ok(solidcraft_kernel::sphere(Vec3::ZERO, 12.0));
    let plan = ok(body.mesh_plan(&solidcraft_kernel::MeshTolerance::chord(0.01)));
    let got = ok(gpu.evaluate(&gpu_form(&plan)));
    let mut poles = 0;
    for (p, n) in got.positions.iter().zip(&got.normals) {
        let Some(radial) = p.normalized() else { continue };
        if radial.z.abs() > 0.999 {
            poles += 1;
            assert!(n.dist(radial) < 2e-3, "pole normal {n:?} is not {radial:?}");
        }
    }
    assert!(poles >= 2, "both poles are vertices");
}

/// A cone's apex has a node of its own for each triangle there, at the triangle's own place on
/// the collapsed side, and the shader gives each its own normal, near the CPU's (#24803). It
/// takes it from a step inside, where f32 leaves the tangent round the axis short, so there the
/// two agree only to a degree or so (0.011 rad on an RTX 3050, 0.020 on llvmpipe).
#[test]
fn a_cones_apex_has_each_triangles_normal_on_the_gpu() {
    let Some(gpu) = gpu() else { return };
    let mut session = solidcraft_engine_app::session();
    ok(session.execute("solid.cone", &serde_json::json!({"radius": 10, "height": 20})));
    let state = session.model.state();
    let body = ok(state.bodies.first().ok_or("no cone"));
    let plan = ok(body.body.mesh_plan(&solidcraft_kernel::MeshTolerance::chord(0.01)));
    let cpu = ok(solidcraft_kernel::evaluate::plan_mesh(&plan));
    let got = ok(gpu.evaluate(&gpu_form(&plan)));
    let (mut corners, mut across) = (0, std::collections::BTreeSet::new());
    for (k, ((p, n), m)) in got.positions.iter().zip(&got.normals).zip(&cpu.normals).enumerate() {
        let apex = p.dist(Vec3::Z * 20.0) < 1e-4;
        assert!(n.dist(*m) < if apex { 3e-2 } else { 2e-3 }, "normal {k} {n:?}, CPU {m:?}");
        if apex {
            corners += 1;
            across.insert([(n.x * 100.0).round() as i64, (n.y * 100.0).round() as i64]);
        }
    }
    assert!(corners > 8 && across.len() > 8, "{corners} corners at the apex with {} normals", across.len());
}

/// The point of a pin of 3 mm that stands 13 m from the origin is shaded as one at the origin: in f32 its tangents near the tip were the
/// difference of coordinates of 13447 mm, and the tip was drawn with streaks and light patches. Moved there as a plan, as a placed part
/// is, and as a body; the exact normals are the CPU's for the cone at the origin (far out its own at the tip are rounding noise too).
#[test]
fn a_small_cone_far_from_the_origin_keeps_its_normals_on_the_gpu() {
    let Some(gpu) = gpu() else { return };
    let mut session = solidcraft_engine_app::session();
    ok(session.execute("solid.cone", &serde_json::json!({"radius": 1.5, "height": 2.1})));
    let state = session.model.state();
    let body = &ok(state.bodies.first().ok_or("no cone")).body;
    let tolerance = solidcraft_kernel::MeshTolerance::chord(0.001);
    let away = Vec3::new(1882.55, -13447.6, 40.0);
    let matrix = solidcraft_engine::doc::rigid(away, Vec3::ZERO, Vec3::Z, 0.0);
    let moved = ok(solidcraft_kernel::transform_matrix(body, matrix));
    let near = ok(body.mesh_plan(&tolerance));
    let exact = ok(solidcraft_kernel::evaluate::plan_mesh(&near));
    let plans = [solidcraft_kernel::transformed_plan(&near, &matrix), ok(moved.mesh_plan(&tolerance))];
    for (which, plan) in plans.iter().enumerate() {
        let got = ok(gpu.evaluate(&gpu_form(plan)));
        assert_eq!(got.normals.len(), exact.normals.len());
        let mut tips = 0;
        for (k, ((p, n), (q, m))) in got.positions.iter().zip(&got.normals).zip(exact.positions.iter().zip(&exact.normals)).enumerate() {
            let tip = q.dist(Vec3::Z * 2.1) < 1e-6;
            tips += usize::from(tip);
            assert!(p.dist(away + *q) < 3e-3, "plan {which}: vertex {k} at {p:?}, at the origin {q:?}");
            assert!(n.dist(*m) < if tip { 6e-2 } else { 5e-3 }, "plan {which}: normal {k} {n:?}, exact {m:?}, at the tip: {tip}");
        }
        assert!(tips > 8, "plan {which}: {tips} corners at the tip");
    }
}

/// A plan drawn straight from the GPU: `prepare` and `record` into an encoder, as the viewport
/// does, give the vertices and triangles the CPU evaluator gives (read back here only to check).
#[test]
fn a_resident_mesh_matches_the_cpu() {
    let Some(gpu) = gpu() else { return };
    for (name, body) in bodies() {
        let plan = ok(body.mesh_plan(&solidcraft_kernel::MeshTolerance { chord: 0.01, angle: Some(std::f64::consts::PI / 9.0) }));
        let cpu = ok(solidcraft_kernel::evaluate::plan_mesh(&plan));
        let mesh = ok(gpu.prepare(&gpu_form(&plan)));
        assert_eq!(mesh.vertex_count as usize, cpu.positions.len(), "{name}");
        assert_eq!(mesh.index_count as usize, cpu.triangles.len() * 3, "{name}");
        assert_eq!(mesh.vertex_face.len(), cpu.positions.len(), "{name}");
        for (t, f) in cpu.triangles.iter().zip(&cpu.tri_face) {
            assert!(t.iter().all(|&i| mesh.vertex_face[i as usize] == *f), "{name}: a triangle's vertices belong to its face");
        }
        let d = gpu.device();
        let read = |src: &wgpu::Buffer, size: u64| {
            let dst = d.create_buffer(&wgpu::BufferDescriptor {
                label: Some("test read"),
                size,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let mut enc = d.create_command_encoder(&Default::default());
            gpu.record(&mut enc, &mesh);
            enc.copy_buffer_to_buffer(src, 0, &dst, 0, size);
            gpu.queue().submit([enc.finish()]);
            let slice = dst.slice(..);
            slice.map_async(wgpu::MapMode::Read, |_| {});
            ok(d.poll(wgpu::PollType::wait_indefinitely()));
            let bytes = ok(slice.get_mapped_range());
            bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect::<Vec<f32>>()
        };
        let out = read(&mesh.vertices, u64::from(mesh.vertex_count) * VERTEX_STRIDE);
        for (k, (p, n)) in cpu.positions.iter().zip(&cpu.normals).enumerate() {
            let at = |i: usize| f64::from(out[8 * k + i]);
            assert!(Vec3::new(at(0), at(1), at(2)).dist(*p) < 20.0 * 1e-5, "{name}: vertex {k}");
            assert!(Vec3::new(at(4), at(5), at(6)).dist(*n) < 2e-3, "{name}: normal {k}");
        }
    }
}

/// Several bodies in one buffer and one dispatch (a viewport's scene): each plan's part holds
/// exactly its own vertices and triangles, evaluated as the CPU evaluates that plan alone.
#[test]
fn a_scene_in_one_dispatch_matches_each_body_on_the_cpu() {
    let Some(gpu) = gpu() else { return };
    let plans: Vec<GeomPlan> = bodies()
        .iter()
        .map(|(_, b)| ok(b.mesh_plan(&solidcraft_kernel::MeshTolerance { chord: 0.01, angle: Some(std::f64::consts::PI / 9.0) })))
        .collect();
    let gpu_plans: Vec<TessPlan> = plans.iter().map(gpu_form).collect();
    let refs: Vec<&dyn solidcraft_viewport_gpu::DisplayPlan> = gpu_plans.iter().map(|p| p as &dyn solidcraft_viewport_gpu::DisplayPlan).collect();
    let mesh = ok(gpu.prepare_many(&refs, Vec3::ZERO));
    assert_eq!(mesh.parts.len(), plans.len());
    let d = gpu.device();
    let size = u64::from(mesh.vertex_count) * VERTEX_STRIDE;
    let dst = d.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test read"),
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut enc = d.create_command_encoder(&Default::default());
    gpu.record(&mut enc, &mesh);
    enc.copy_buffer_to_buffer(&mesh.vertices, 0, &dst, 0, size);
    gpu.queue().submit([enc.finish()]);
    let slice = dst.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    ok(d.poll(wgpu::PollType::wait_indefinitely()));
    let out: Vec<f32> = ok(slice.get_mapped_range()).as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    for ((plan, part), (name, _)) in plans.iter().zip(&mesh.parts).zip(bodies()) {
        let cpu = ok(solidcraft_kernel::evaluate::plan_mesh(plan));
        assert_eq!((part.vertices.end - part.vertices.start) as usize, cpu.positions.len(), "{name}");
        assert_eq!((part.indices.end - part.indices.start) as usize, cpu.triangles.len() * 3, "{name}");
        for (k, p) in cpu.positions.iter().enumerate() {
            let i = part.vertices.start as usize + k;
            let q = Vec3::new(f64::from(out[8 * i]), f64::from(out[8 * i + 1]), f64::from(out[8 * i + 2]));
            assert!(q.dist(*p) < 20.0 * 1e-5, "{name}: vertex {k}");
        }
    }
}

/// Display meshing of a 400-hole plate (#303's benchmark): reference mesher, plan, CPU and GPU
/// evaluation. `cargo test --release -p solidcraft-gpu bench_plate -- --ignored --nocapture`.
#[test]
#[ignore]
fn bench_plate() {
    use solidcraft_kernel_api::{Loop2, Plane, Region2, Seg2, Vec2};
    let rect = |w: f64| Loop2 {
        segs: vec![
            Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(w, 0.0) },
            Seg2::Line { a: Vec2::new(w, 0.0), b: Vec2::new(w, w) },
            Seg2::Line { a: Vec2::new(w, w), b: Vec2::new(0.0, w) },
            Seg2::Line { a: Vec2::new(0.0, w), b: Vec2::new(0.0, 0.0) },
        ],
    };
    let holes: Vec<Loop2> = (0..400)
        .map(|k| {
            let c = Vec2::new(5.0 + 10.0 * (k % 20) as f64, 5.0 + 10.0 * (k / 20) as f64);
            Loop2 { segs: vec![Seg2::Arc { center: c, radius: 3.0, start: 0.0, sweep: -std::f64::consts::TAU }] }
        })
        .collect();
    let plate = ok(solidcraft_kernel::extrude(&Plane::XY, &[Region2 { outer: rect(200.0), holes }], 0.0, 5.0)).remove(0);
    let gpu = gpu();
    let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1e3;
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    println!("faces {}", plate.face_count());
    println!("| tol | reference | plan | CPU eval | GPU eval | triangles (ref / plan) |");
    for tol in [0.3, 0.03, 0.006] {
        let (mut r, mut p, mut c, mut g) = (vec![], vec![], vec![], vec![]);
        let (mut nr, mut np) = (0, 0);
        for _ in 0..5 {
            let t = std::time::Instant::now();
            let m = ok(plate.mesh(&solidcraft_kernel::MeshTolerance::chord(tol)));
            r.push(ms(t));
            nr = m.triangles.len();
            let t = std::time::Instant::now();
            let plan = ok(plate.mesh_plan(&solidcraft_kernel::MeshTolerance::chord(tol)));
            p.push(ms(t));
            let t = std::time::Instant::now();
            let m = ok(solidcraft_kernel::evaluate::plan_mesh(&plan));
            c.push(ms(t));
            np = m.triangles.len();
            if let Some(gpu) = &gpu {
                let t = std::time::Instant::now();
                let _ = ok(gpu.evaluate(&gpu_form(&plan)));
                g.push(ms(t));
            }
        }
        let g = if g.is_empty() { "-".to_string() } else { format!("{:.1} ms", median(g)) };
        println!("| {tol} | {:.1} ms | {:.1} ms | {:.1} ms | {g} | {nr} / {np} |", median(r), median(p), median(c));
    }
}

/// Plans that use every packed field: a plane face with a pinned node, a flipped rational NURBS
/// face closed along u, and a revolved face with its parameters swapped under a mirroring transform.
fn synthetic_plans() -> Vec<KernelPlan> {
    use solidcraft_kernel::services::tess::{EvalCurve, EvalSurface, FacePlan};
    let plane = EvalSurface::Plane { origin: Vec3::new(1.0, 2.0, 3.0), du: Vec3::new(0.5, 0.0, 0.0), dv: Vec3::new(0.0, 0.25, 0.0) };
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let ctrl = vec![[1.0, 0.0, 0.0, 1.0], [w, w, 0.0, w], [0.0, 1.0, 0.0, 1.0], [1.0, 0.0, 2.0, 1.0], [w, w, 2.0 * w, w], [0.0, 1.0, 2.0, 1.0]];
    let nurbs = EvalSurface::Nurbs {
        degree: [2, 1],
        knots: [vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]],
        count: [3, 2],
        ctrl,
        closed: [true, false],
    };
    let profile = EvalCurve { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], ctrl: vec![[2.0, 0.0, 0.0, 1.0], [3.0, 0.0, 1.5, 1.0]] };
    let revolved = EvalSurface::Revolved {
        profile,
        origin: Vec3::new(0.0, 0.0, -1.0),
        axis: Vec3::Z,
        transform: [[-1.0, 0.0, 0.0, 4.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.5]],
        swap: true,
    };
    let face = |face: u32, surface: u32, flip: bool, fixed: Vec<Vec3>| FacePlan {
        face,
        surface: Some(surface),
        uv: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [0.75, 0.5]],
        fixed,
        normals: Vec::new(),
        flip,
        triangles: vec![[0, 1, 2], [1, 3, 2]],
        poles: Vec::new(),
    };
    vec![
        KernelPlan {
            surfaces: vec![plane, nurbs],
            faces: vec![face(0, 0, false, vec![Vec3::new(1.0, 2.0, 3.0)]), face(1, 1, true, Vec::new())],
            edges: vec![vec![Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.5, 2.0, 3.0)]],
            edge_faces: vec![vec![0]],
        },
        KernelPlan { surfaces: vec![revolved], faces: vec![face(0, 0, false, Vec::new())], edges: Vec::new(), edge_faces: Vec::new() },
    ]
}

/// FNV-1a over what the shader reads of packed plans (surface headers, data, vertices) and what
/// the blocking evaluation restores (the pinned nodes), so packing is pinned byte for byte.
fn packed_digest(plans: &[&TessPlan]) -> u64 {
    let plans: Vec<&dyn solidcraft_viewport_gpu::DisplayPlan> = plans.iter().map(|p| *p as &dyn solidcraft_viewport_gpu::DisplayPlan).collect();
    let packed = ok(PackedPlans::of(&plans));
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for w in &packed.surfaces {
        eat(&w.to_le_bytes());
    }
    for x in &packed.data {
        eat(&x.to_bits().to_le_bytes());
    }
    for w in &packed.vertices {
        eat(&w.to_le_bytes());
    }
    eat(&(packed.count as u64).to_le_bytes());
    for (k, p) in &packed.fixed {
        eat(&(*k as u64).to_le_bytes());
        for c in [p.x, p.y, p.z] {
            eat(&c.to_bits().to_le_bytes());
        }
    }
    h
}

/// What the shader is given, byte for byte, for plans built from literal numbers: one of each
/// surface kind, alone and packed together. A kernel-made body's plan rounds differently on
/// x86-64 and arm64, so real bodies are only required to pack, and to pack the same way twice.
#[test]
fn plans_pack_to_the_same_bytes() {
    let tol = solidcraft_kernel::MeshTolerance::chord(0.05);
    let real: Vec<TessPlan> = bodies().into_iter().map(|(_, b)| gpu_form(&ok(b.mesh_plan(&tol)))).collect();
    for plan in &real {
        assert_eq!(packed_digest(&[plan]), packed_digest(&[plan]), "packing a plan twice gives the same bytes");
    }
    let written = synthetic_plans();
    let synthetic: Vec<TessPlan> = written.iter().map(|p| gpu_form(&p.to_data())).collect();
    let kinds = |k: fn(&EvalSurface) -> bool| written.iter().flat_map(|p| &p.surfaces).filter(|s| k(s)).count();
    assert!(kinds(|s| matches!(s, EvalSurface::Plane { .. })) > 0);
    assert!(kinds(|s| matches!(s, EvalSurface::Nurbs { .. })) > 0 && kinds(|s| matches!(s, EvalSurface::Revolved { .. })) > 0);
    let digests: Vec<u64> = synthetic.iter().map(|p| packed_digest(&[p])).collect();
    let together = packed_digest(&synthetic.iter().collect::<Vec<_>>());
    assert_eq!((digests, together), (vec![5379207237662626536, 16919141291401223349], 4471009163941807655));
}

/// A plan with pole nodes (one vertex per incident triangle, its own normal) is refused by name:
/// the shader has no rule for them, so the body is drawn from its CPU mesh as any refused plan is.
#[test]
fn a_plan_with_pole_nodes_is_refused_by_name() {
    let mut plan = gpu_form(&synthetic_plans()[0].to_data());
    let face = plan.faces.get_mut(1).map(|f| {
        f.poles.push(solidcraft_kernel::services::tess::PoleNode { node: 0, rule: solidcraft_kernel::services::tess::PoleRule::Averaged });
        f.face
    });
    assert_eq!(face, Some(1));
    assert!(matches!(PackedPlans::of(&[&plan]), Err(GpuError::PoleNodes { face: 1 })));
    let Some(gpu) = gpu() else { return };
    assert!(matches!(gpu.prepare(&plan), Err(GpuError::PoleNodes { face: 1 })));
    assert!(matches!(gpu.evaluate(&plan), Err(GpuError::PoleNodes { face: 1 })));
}
