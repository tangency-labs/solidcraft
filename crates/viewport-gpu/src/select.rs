//! What draws a headless picture: every adapter the platform's native backends offer is
//! classified as hardware (a discrete, integrated or virtual GPU) or software (a GPU driver that
//! runs on the CPU, such as llvmpipe, lavapipe or WARP), and a [`Policy`] picks one. The last
//! tier, below any adapter, is the viewport's CPU rasterizer (no surface analysis, highlights
//! or legends): `auto` lands there only when no adapter qualifies, `cpu` forces it, `hardware`
//! and `software` never use it. macOS uses Metal only, and has no software adapter. The host
//! chooses the policy (from its settings or environment) and passes it; `WGPU_BACKEND`, wgpu's
//! own variable, still narrows the backends.

use serde::Serialize;

/// Whether an adapter is a GPU or a software rasterizer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    Hardware,
    Software,
}

/// Which adapters a headless device may open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Policy {
    /// The best hardware adapter, else a software one.
    #[default]
    Auto,
    /// A hardware adapter or nothing.
    Hardware,
    /// A software adapter or nothing.
    Software,
    /// The CPU rasterizer, whatever adapters there are.
    Cpu,
}

/// Where a policy lands: an adapter of a tier, or the CPU rasterizer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Landing {
    Hardware,
    Software,
    Cpu,
}

impl Landing {
    /// What a picture's reply names as its renderer: `gpu`, `gpu-software` or `cpu`.
    pub fn renderer(self) -> &'static str {
        match self {
            Landing::Hardware => "gpu",
            Landing::Software => "gpu-software",
            Landing::Cpu => "cpu",
        }
    }
}

impl From<Tier> for Landing {
    fn from(t: Tier) -> Self {
        match t {
            Tier::Hardware => Landing::Hardware,
            Tier::Software => Landing::Software,
        }
    }
}

impl Policy {
    /// `auto`, `hardware`, `software` or `cpu` (case-insensitive).
    pub fn parse(s: &str) -> Option<Policy> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Policy::Auto),
            "hardware" | "hw" | "gpu" => Some(Policy::Hardware),
            "software" | "sw" => Some(Policy::Software),
            "cpu" => Some(Policy::Cpu),
            _ => None,
        }
    }

    /// `auto`, `hardware`, `software` or `cpu`.
    pub fn name(self) -> &'static str {
        match self {
            Policy::Auto => "auto",
            Policy::Hardware => "hardware",
            Policy::Software => "software",
            Policy::Cpu => "cpu",
        }
    }

    /// Whether an adapter of `tier` may serve this policy.
    pub fn admits(self, tier: Tier) -> bool {
        match self {
            Policy::Auto => true,
            Policy::Hardware => tier == Tier::Hardware,
            Policy::Software => tier == Tier::Software,
            Policy::Cpu => false,
        }
    }

    /// Where the policy lands when the best qualifying adapter is of tier `adapter` (`None`: no
    /// adapter qualifies): that adapter; else the CPU rasterizer under `auto` (and always under
    /// `cpu`); else nowhere, and a picture is an error.
    pub fn lands_on(self, adapter: Option<Tier>) -> Option<Landing> {
        match (self, adapter) {
            (Policy::Cpu, _) => Some(Landing::Cpu),
            (_, Some(t)) => Some(t.into()),
            (Policy::Auto, None) => Some(Landing::Cpu),
            (Policy::Hardware | Policy::Software, None) => None,
        }
    }
}

/// One adapter as the survey saw it.
#[derive(Clone, Debug, Serialize)]
pub struct AdapterReport {
    pub name: String,
    pub backend: String,
    pub device_type: String,
    pub driver: String,
    pub tier: Tier,
}

/// The backends a headless device looks at on this platform: Metal on macOS, Vulkan and D3D12
/// on Windows, Vulkan elsewhere; `WGPU_BACKEND` narrows them further. One rule on every machine,
/// whatever its driver. Where Vulkan offers no adapter at all, Linux and the BSDs also look at
/// OpenGL ([`gl_when_vulkan_has_none`]).
pub fn native_backends() -> wgpu::Backends {
    let native = if cfg!(target_os = "macos") {
        wgpu::Backends::METAL
    } else if cfg!(target_os = "windows") {
        wgpu::Backends::DX12 | wgpu::Backends::VULKAN
    } else {
        wgpu::Backends::VULKAN
    };
    match wgpu::Backends::from_env() {
        Some(env) if !(env & native).is_empty() => env & native,
        _ => native,
    }
}

pub fn tier_of(t: wgpu::DeviceType) -> Tier {
    match t {
        wgpu::DeviceType::Cpu => Tier::Software,
        wgpu::DeviceType::DiscreteGpu | wgpu::DeviceType::IntegratedGpu | wgpu::DeviceType::VirtualGpu | wgpu::DeviceType::Other => Tier::Hardware,
    }
}

/// Preference among adapters (higher first): a discrete GPU, an integrated one, a virtual one,
/// an unknown kind, a software rasterizer.
fn rank(t: wgpu::DeviceType) -> u8 {
    match t {
        wgpu::DeviceType::DiscreteGpu => 4,
        wgpu::DeviceType::IntegratedGpu => 3,
        wgpu::DeviceType::VirtualGpu => 2,
        wgpu::DeviceType::Other => 1,
        wgpu::DeviceType::Cpu => 0,
    }
}

/// Keep enumeration order for adapters of equal rank.
fn rank_adapters<T>(found: &mut [T], device_type: impl Fn(&T) -> wgpu::DeviceType) {
    found.sort_by_key(|a| std::cmp::Reverse(rank(device_type(a))));
}

fn report(info: &wgpu::AdapterInfo) -> AdapterReport {
    AdapterReport {
        name: info.name.clone(),
        backend: format!("{:?}", info.backend),
        device_type: format!("{:?}", info.device_type),
        driver: [info.driver.as_str(), info.driver_info.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" "),
        tier: tier_of(info.device_type),
    }
}

/// Starts a wgpu instance; a process starts one at a time. Starting an instance loads the Vulkan
/// drivers, and a second thread that started one meanwhile called into NVIDIA's half-loaded
/// driver on Linux: the process crashed inside `vkEnumerateInstanceExtensionProperties` (#10232).
/// Tests open a device each on parallel threads, so they met the crash as they began. Adapters,
/// devices and rendering still run side by side.
pub fn start_instance(desc: wgpu::InstanceDescriptor) -> wgpu::Instance {
    static STARTING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one_at_a_time = STARTING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    wgpu::Instance::new(desc)
}

/// The adapters a new instance made from `desc` offers on `backends`, as wgpu lists them.
///
/// Where wgpu names its Vulkan objects for debuggers (`InstanceFlags::DEBUG`, which a debug build
/// turns on), a process lists its adapters once and every later call gets the same ones.
/// Listing them again meanwhile crashed the process (#18368): for a new instance
/// the Vulkan loader unloads every driver that offers no device (inside
/// `vkEnumeratePhysicalDevices`), and a thread that names an object at that moment
/// (`vkSetDebugUtilsObjectNameEXT`, at every labelled `create_*`) walks the loader's list of every
/// instance's drivers and reads the ones being freed. Tests list adapters while other tests
/// draw, so about one run in eight of the app's GPU tests in a debug build ended with SIGSEGV.
///
/// The one listing is of the native backends ([`native_backends`]), and a call for some of them
/// (the path tracer's, on Windows) gets its part of that listing, in the same order: a listing of
/// its own would be a second one. Backends outside the native ones are listed once for
/// themselves. An empty list is not kept, so a start that found nothing is tried again. Without
/// the names no thread walks that list, and every call lists anew, as a release build always has.
#[cfg(not(target_arch = "wasm32"))]
fn list_adapters(desc: wgpu::InstanceDescriptor, backends: wgpu::Backends) -> Vec<wgpu::Adapter> {
    type Listed = Vec<(wgpu::Backends, Vec<wgpu::Adapter>)>;
    static LISTED: std::sync::Mutex<Listed> = std::sync::Mutex::new(Vec::new());
    let list = |desc: wgpu::InstanceDescriptor, backends: wgpu::Backends| {
        let instance = start_instance(desc);
        let found = pollster::block_on(instance.enumerate_adapters(backends));
        #[cfg(target_os = "windows")]
        retain_vulkan_instance(&instance, &found);
        found
    };
    if !desc.flags.contains(wgpu::InstanceFlags::DEBUG) {
        return list(desc, backends);
    }
    let native = native_backends();
    let (listing, desc) = if native.contains(backends) {
        let mut desc = crate::instance_descriptor_from_env();
        desc.backends = native;
        (native, desc)
    } else {
        (backends, desc)
    };
    // Held while the adapters are listed, so threads that ask together list them once.
    let mut listed = LISTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let found = match listed.iter().find(|(b, _)| *b == listing) {
        Some((_, found)) => found.clone(),
        None => {
            let found = list(desc, listing);
            if !found.is_empty() {
                listed.push((listing, found.clone()));
            }
            found
        }
    };
    found.into_iter().filter(|adapter| offered_on(adapter.get_info().backend, backends)).collect()
}

/// Whether an adapter of `backend` belongs to a listing of `backends`.
fn offered_on(backend: wgpu::Backend, backends: wgpu::Backends) -> bool {
    backends.contains(wgpu::Backends::from(backend))
}

/// The native backends' adapters ([`list_adapters`]), as wgpu lists them.
#[cfg(not(target_arch = "wasm32"))]
pub fn native_adapters() -> Vec<wgpu::Adapter> {
    let mut desc = crate::instance_descriptor_from_env();
    desc.backends = native_backends();
    list_adapters(desc, native_backends())
}

// Some Windows Vulkan drivers crash or hang while unloading their DLL during FLS cleanup.
// Retain one successful instance for the process, while every call still creates its own
// descriptor and devices. Retaining no device also leaves device loss and limits per caller.
#[cfg(target_os = "windows")]
fn retain_vulkan_instance(instance: &wgpu::Instance, found: &[wgpu::Adapter]) {
    if found.iter().any(|adapter| adapter.get_info().backend == wgpu::Backend::Vulkan) {
        static INSTANCE: std::sync::OnceLock<wgpu::Instance> = std::sync::OnceLock::new();
        let _ = INSTANCE.get_or_init(|| instance.clone());
    }
}

/// Whether a headless device also looks at OpenGL: only on Linux and the BSDs, only when the
/// native backends (Vulkan) offered no adapter at all (`vulkan_found`), and only when
/// `WGPU_BACKEND` (`env`) is unset or names OpenGL. That is a machine with no Vulkan driver, not
/// even lavapipe, where Mesa's llvmpipe or a GL-only driver still draws: through 0.48 it drew
/// headless pictures there (#22109). A machine with any Vulkan adapter never starts OpenGL, so
/// the EGL context that deadlocked against a Vulkan device (#10232) is never made next to one.
#[cfg(not(target_arch = "wasm32"))]
fn gl_when_vulkan_has_none(vulkan_found: usize, env: Option<wgpu::Backends>) -> bool {
    !cfg!(any(target_os = "macos", target_os = "windows")) && vulkan_found == 0 && env.is_none_or(|e| e.contains(wgpu::Backends::GL))
}

/// Every adapter the native backends offer, best first, and the backends that were searched:
/// the native ones, plus OpenGL where [`gl_when_vulkan_has_none`].
#[cfg(not(target_arch = "wasm32"))]
fn adapters() -> (Vec<wgpu::Adapter>, wgpu::Backends) {
    let mut searched = native_backends();
    let mut all = native_adapters();
    // This crate's own tests keep the Vulkan-only set: they check the headless device's
    // multisampling and compositing on Vulkan, Metal or D3D12, and OpenGL has tests of its own on
    // an OpenGL instance (`opengl_window_device`). A test runner without Vulkan skips them as
    // before instead of running them on llvmpipe.
    if !cfg!(test) && gl_when_vulkan_has_none(all.len(), wgpu::Backends::from_env()) {
        let mut desc = crate::instance_descriptor_from_env();
        desc.backends = wgpu::Backends::GL;
        all = pollster::block_on(start_instance(desc).enumerate_adapters(wgpu::Backends::GL));
        searched |= wgpu::Backends::GL;
    }
    rank_adapters(&mut all, |a| a.get_info().device_type);
    (all, searched)
}

/// What a survey found, which adapter the policy picks (`chosen` indexes `adapters`) and where
/// it lands (`None`: nowhere, a picture is an error).
#[derive(Clone, Debug, Serialize)]
pub struct Survey {
    pub backends: String,
    pub adapters: Vec<AdapterReport>,
    pub chosen: Option<usize>,
    pub lands_on: Option<Landing>,
}

/// Every adapter the native backends offer, best first, and which one `policy` picks.
#[cfg(not(target_arch = "wasm32"))]
pub fn survey(policy: Policy) -> Survey {
    let (all, searched) = adapters();
    let found: Vec<AdapterReport> = all.iter().map(|a| report(&a.get_info())).collect();
    let chosen = found.iter().position(|r| policy.admits(r.tier));
    let lands_on = policy.lands_on(chosen.and_then(|i| found.get(i)).map(|r| r.tier));
    Survey { backends: format!("{searched:?}"), adapters: found, chosen, lands_on }
}

/// The backends the GPU path tracer may use among the native ones: Vulkan, and Metal on macOS
/// (D3D12 is out, #3217: it was never faster in our measurements and needs minutes to compile
/// its shader at every start, where Vulkan keeps compiled pipelines between runs).
pub fn path_backends() -> wgpu::Backends {
    native_backends() & (wgpu::Backends::VULKAN | wgpu::Backends::METAL)
}

/// The path-tracer adapter `policy` picks among those `keep` accepts, with its report; `None`
/// where `path_backends` is empty (`WGPU_BACKEND=dx12`) or no adapter qualifies.
#[cfg(not(target_arch = "wasm32"))]
pub fn pick_path(policy: Policy, keep: impl Fn(&wgpu::AdapterInfo) -> bool) -> Option<(wgpu::Adapter, AdapterReport)> {
    let backends = path_backends();
    if backends.is_empty() {
        return None;
    }
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
    desc.backends = backends;
    let mut all = list_adapters(desc, backends);
    rank_adapters(&mut all, |a| a.get_info().device_type);
    all.into_iter()
        .filter(|a| keep(&a.get_info()))
        .map(|a| {
            let r = report(&a.get_info());
            (a, r)
        })
        .find(|(_, r)| policy.admits(r.tier))
}

/// The adapter `policy` picks, with its report; `None` when no adapter qualifies.
#[cfg(not(target_arch = "wasm32"))]
pub fn pick(policy: Policy) -> Option<(wgpu::Adapter, AdapterReport)> {
    pick_among(adapters().0, policy)
}

/// Open the first device that works, in the existing adapter preference order. When both native
/// backends on Windows (`VULKAN | DX12`) are eligible, check Vulkan for an admitted discrete GPU
/// first so a standalone Vulkan card skips enumerating D3D12.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn open_headless_device(policy: Policy) -> crate::Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    let tag = |all: Vec<wgpu::Adapter>| {
        all.into_iter().map(|adapter| {
            let info = adapter.get_info();
            (adapter, info.device_type, report(&info))
        })
    };
    let (adapter, (device, queue)) = if native_backends() == (wgpu::Backends::VULKAN | wgpu::Backends::DX12) {
        let for_backend = |backends| {
            let mut desc = crate::instance_descriptor_from_env();
            desc.backends = backends;
            tag(list_adapters(desc, backends)).collect()
        };
        open_preferring_discrete(policy, || for_backend(wgpu::Backends::VULKAN), || for_backend(wgpu::Backends::DX12), crate::open_device)?
    } else {
        open_preferring_discrete(policy, || tag(adapters().0).collect(), Vec::new, crate::open_device)?
    };
    Ok((adapter, device, queue))
}

#[cfg(any(not(target_arch = "wasm32"), test))]
fn open_preferring_discrete<T, U>(
    policy: Policy,
    first: impl FnOnce() -> Vec<(T, wgpu::DeviceType, AdapterReport)>,
    fallback: impl FnOnce() -> Vec<(T, wgpu::DeviceType, AdapterReport)>,
    mut open: impl FnMut(&T) -> crate::Result<U>,
) -> crate::Result<(T, U)> {
    let mut failures = Vec::new();
    let mut try_ranked = |mut items: Vec<(T, wgpu::DeviceType, AdapterReport)>| {
        rank_adapters(&mut items, |(_, device_type, _)| *device_type);
        for (adapter, _, info) in items {
            if !policy.admits(info.tier) {
                continue;
            }
            match open(&adapter) {
                Ok(device) => return Some((adapter, device)),
                Err(error) => {
                    let failure = format!("{} ({}): {error}", info.name, info.backend);
                    log::warn!("Headless adapter failed: {failure}");
                    failures.push(failure);
                }
            }
        }
        None
    };
    let (discrete, mut rest): (Vec<_>, Vec<_>) = if policy.admits(Tier::Hardware) {
        first().into_iter().partition(|(_, dt, _)| *dt == wgpu::DeviceType::DiscreteGpu)
    } else {
        (Vec::new(), first())
    };
    if let Some(hit) = try_ranked(discrete) {
        return Ok(hit);
    }
    rest.extend(fallback());
    if let Some(hit) = try_ranked(rest) {
        return Ok(hit);
    }
    if failures.is_empty() {
        Err(crate::GpuError::NoAdapter(policy.name()))
    } else {
        Err(crate::GpuError::Device(format!("under the '{}' policy: {}", policy.name(), failures.join("; "))))
    }
}

#[cfg(test)]
fn open_first<T, U>(
    policy: Policy,
    found: impl IntoIterator<Item = (T, wgpu::DeviceType, AdapterReport)>,
    open: impl FnMut(&T) -> crate::Result<U>,
) -> crate::Result<(T, U)> {
    open_preferring_discrete(policy, || found.into_iter().collect(), Vec::new, open)
}

/// The adapter `policy` picks among `found`, as [`pick`] picks among the native backends' (best
/// first, the first whose tier the policy admits), with its report; `None` when none qualifies.
/// For a caller with an instance of its own, such as the UI's offscreen tests.
pub fn pick_among(mut found: Vec<wgpu::Adapter>, policy: Policy) -> Option<(wgpu::Adapter, AdapterReport)> {
    rank_adapters(&mut found, |a| a.get_info().device_type);
    found
        .into_iter()
        .map(|a| {
            let r = report(&a.get_info());
            (a, r)
        })
        .find(|(_, r)| policy.admits(r.tier))
}

#[cfg(test)]
mod tests {
    use super::*;

    use wgpu::DeviceType;

    fn candidate(name: &'static str, device_type: DeviceType) -> (&'static str, DeviceType, AdapterReport) {
        let info = AdapterReport {
            name: name.into(),
            backend: "Vulkan".into(),
            device_type: format!("{device_type:?}"),
            driver: String::new(),
            tier: tier_of(device_type),
        };
        (name, device_type, info)
    }

    /// Tests list the adapters while other tests draw. With wgpu naming its Vulkan objects (a debug
    /// build), a thread that listed them on a new instance each time crashed a thread that was
    /// creating labelled objects, inside the Vulkan loader (#18368): this test ended the test
    /// process with SIGSEGV in under a second. The adapters are now listed once. A build without
    /// the names (the `ci` profile) never crashed here and passes either way.
    #[test]
    fn listing_adapters_while_another_thread_names_objects_does_not_crash() {
        let (_adapter, device, _queue) = match crate::open_own_headless(crate::test_env::policy()) {
            Ok(opened) => opened,
            Err(e @ crate::GpuError::NoAdapter(_)) if crate::test_env::skip_unless_required(crate::test_env::required(), &e) => return,
            Err(e) => panic!("the test needs a GPU: {e}"),
        };
        /// Sets its flag when dropped, so a listing thread that fails still ends the other loop.
        struct Done<'a>(&'a std::sync::atomic::AtomicBool);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
        let listed = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                let _done = Done(&listed);
                let first: Vec<_> = native_adapters().iter().map(|a| a.get_info().name).collect();
                for _ in 0..100 {
                    let again: Vec<_> = adapters().0.iter().map(|a| a.get_info().name).collect();
                    assert_eq!(again.len(), first.len(), "every listing offers the same adapters");
                    assert!(pick(crate::test_env::policy()).is_some(), "the device's adapter is still offered");
                }
            });
            while !listed.load(std::sync::atomic::Ordering::Relaxed) {
                drop(device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("named"), entries: &[] }));
            }
        });
    }

    /// A listing of some of the native backends is that part of the one native listing (#18368):
    /// on Windows the path tracer's Vulkan adapters come from the listing of D3D12 and Vulkan.
    #[test]
    fn a_listing_of_fewer_backends_keeps_only_their_adapters() {
        use wgpu::{Backend, Backends};
        let vulkan = Backends::VULKAN;
        assert!(offered_on(Backend::Vulkan, vulkan) && !offered_on(Backend::Dx12, vulkan) && !offered_on(Backend::Gl, vulkan));
        let both = Backends::DX12 | Backends::VULKAN;
        assert!(offered_on(Backend::Vulkan, both) && offered_on(Backend::Dx12, both) && !offered_on(Backend::Metal, both));
        // What the path tracer may use is always among the native backends, so it never lists anew.
        assert!(native_backends().contains(path_backends()));
        let same = |a: &[wgpu::AdapterInfo], b: &[wgpu::AdapterInfo]| {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a.backend, &a.name, a.vendor, a.device) == (b.backend, &b.name, b.vendor, b.device))
        };
        let native: Vec<_> = native_adapters().iter().map(|a| a.get_info()).collect();
        let path_desc = || {
            let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
            desc.backends = path_backends();
            desc
        };
        let path: Vec<_> = list_adapters(path_desc(), path_backends()).iter().map(|a| a.get_info()).collect();
        let expected: Vec<_> = native.into_iter().filter(|i| offered_on(i.backend, path_backends())).collect();
        assert!(same(&path, &expected), "{path:?} vs {expected:?}");
        // The same adapters in the same order as a listing of those backends alone, on an instance
        // of its own, which is what the path tracer listed before. Only where wgpu names no object
        // (the `ci` profile): with the names, a second listing is the crash this avoids.
        if !path_desc().flags.contains(wgpu::InstanceFlags::DEBUG) {
            let alone = pollster::block_on(start_instance(path_desc()).enumerate_adapters(path_backends()));
            let alone: Vec<_> = alone.iter().map(|a| a.get_info()).collect();
            assert!(same(&alone, &expected), "{alone:?} vs {expected:?}");
        }
    }

    #[test]
    fn headless_open_uses_existing_preference_order() {
        let found = [candidate("integrated", DeviceType::IntegratedGpu), candidate("discrete", DeviceType::DiscreteGpu)];
        let mut attempted = Vec::new();
        let opened = open_first(Policy::Hardware, found.clone(), |name| {
            attempted.push(*name);
            Ok(())
        });
        assert_eq!(opened.unwrap(), ("discrete", ()));
        assert_eq!(attempted, ["discrete"]);

        attempted.clear();
        let opened = open_first(Policy::Hardware, found, |name| {
            attempted.push(*name);
            if *name == "discrete" { Err(crate::GpuError::Device("out of memory".into())) } else { Ok(()) }
        });
        assert_eq!(opened.unwrap(), ("integrated", ()));
        assert_eq!(attempted, ["discrete", "integrated"]);
    }

    #[test]
    fn auto_tries_software_after_hardware_device_failure() {
        let found = [candidate("hardware", DeviceType::IntegratedGpu), candidate("software", DeviceType::Cpu)];
        let mut attempted = Vec::new();
        let opened = open_first(Policy::Auto, found, |name| {
            attempted.push(*name);
            if *name == "hardware" { Err(crate::GpuError::Device("out of memory".into())) } else { Ok(42) }
        });
        assert_eq!(attempted, ["hardware", "software"]);
        assert_eq!(opened.unwrap(), ("software", 42));
    }

    #[test]
    fn device_failures_respect_policy_and_report_each_eligible_adapter() {
        let found =
            [candidate("first", DeviceType::DiscreteGpu), candidate("second", DeviceType::DiscreteGpu), candidate("software", DeviceType::Cpu)];
        let mut attempted = Vec::new();
        let result: crate::Result<(&str, ())> = open_first(Policy::Hardware, found, |name| {
            attempted.push(*name);
            Err(crate::GpuError::Device("out of memory".into()))
        });
        assert_eq!(attempted, ["first", "second"]);
        let message = result.unwrap_err().to_string();
        assert!(message.contains("hardware") && message.contains("first") && message.contains("second") && message.contains("out of memory"));
        assert!(!message.contains("software"));

        let result = open_first(Policy::Cpu, [candidate("hardware", DeviceType::IntegratedGpu)], |_| Ok(()));
        assert!(matches!(result, Err(crate::GpuError::NoAdapter("cpu"))));
    }

    #[test]
    fn policies_parse_and_admit_their_tiers() {
        assert_eq!(Policy::parse(" Hardware "), Some(Policy::Hardware));
        assert_eq!(Policy::parse("sw"), Some(Policy::Software));
        assert_eq!(Policy::parse("metal"), None);
        assert_eq!(Policy::parse("CPU"), Some(Policy::Cpu));
        assert!(!Policy::Cpu.admits(Tier::Software) && !Policy::Cpu.admits(Tier::Hardware));
        assert!(Policy::Auto.admits(Tier::Software) && Policy::Auto.admits(Tier::Hardware));
        assert!(!Policy::Hardware.admits(Tier::Software));
        assert!(!Policy::Software.admits(Tier::Hardware));
    }

    /// Hardware GPU, then a software adapter, then the CPU rasterizer: `auto` walks all three,
    /// `hardware` and `software` never fall to the CPU, and `cpu` always lands there.
    #[test]
    fn policies_land_on_their_tiers() {
        use Landing as L;
        let (hw, sw) = (Some(Tier::Hardware), Some(Tier::Software));
        assert_eq!([hw, sw, None].map(|t| Policy::Auto.lands_on(t)), [Some(L::Hardware), Some(L::Software), Some(L::Cpu)]);
        assert_eq!(Policy::Hardware.lands_on(hw), Some(L::Hardware));
        assert_eq!(Policy::Hardware.lands_on(None), None);
        assert_eq!(Policy::Software.lands_on(sw), Some(L::Software));
        assert_eq!(Policy::Software.lands_on(None), None);
        assert_eq!([hw, sw, None].map(|t| Policy::Cpu.lands_on(t)), [Some(L::Cpu); 3]);
        assert_eq!([L::Hardware, L::Software, L::Cpu].map(L::renderer), ["gpu", "gpu-software", "cpu"]);
    }

    #[test]
    fn software_rasterizers_rank_last() {
        assert_eq!(tier_of(wgpu::DeviceType::Cpu), Tier::Software);
        assert!(rank(wgpu::DeviceType::IntegratedGpu) > rank(wgpu::DeviceType::Cpu));
        assert!(rank(wgpu::DeviceType::DiscreteGpu) > rank(wgpu::DeviceType::IntegratedGpu));
    }

    /// OpenGL is searched only where Vulkan found nothing, on Linux and the BSDs, unless
    /// `WGPU_BACKEND` leaves it out (#22109).
    #[test]
    fn opengl_only_where_vulkan_has_no_adapter() {
        use wgpu::Backends as B;
        let unix = !cfg!(any(target_os = "macos", target_os = "windows"));
        assert_eq!(gl_when_vulkan_has_none(0, None), unix);
        assert_eq!(gl_when_vulkan_has_none(0, Some(B::GL)), unix);
        assert_eq!(gl_when_vulkan_has_none(0, Some(B::VULKAN | B::GL)), unix);
        assert!(!gl_when_vulkan_has_none(0, Some(B::VULKAN)), "WGPU_BACKEND=vulkan keeps OpenGL out");
        for found in [1, 2] {
            for env in [None, Some(B::GL), Some(B::VULKAN)] {
                assert!(!gl_when_vulkan_has_none(found, env), "a Vulkan adapter keeps the Vulkan-only path");
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_surveys_metal_only() {
        assert_eq!(native_backends() & !wgpu::Backends::METAL, wgpu::Backends::empty());
        let s = survey(Policy::Auto);
        assert!(s.adapters.iter().all(|a| a.backend == "Metal"), "{s:?}");
    }

    fn candidate_on(name: &'static str, backend: &'static str, device_type: DeviceType) -> (&'static str, DeviceType, AdapterReport) {
        let info = AdapterReport {
            name: name.into(),
            backend: backend.into(),
            device_type: format!("{device_type:?}"),
            driver: String::new(),
            tier: tier_of(device_type),
        };
        (name, device_type, info)
    }

    #[test]
    fn vulkan_discrete_skips_dx12_enumeration() {
        let mut fallback_calls = 0usize;
        let mut attempted = Vec::new();
        let opened = open_preferring_discrete(
            Policy::Auto,
            || vec![candidate_on("vk-dgpu", "Vulkan", DeviceType::DiscreteGpu)],
            || {
                fallback_calls += 1;
                vec![candidate_on("dx12-dgpu", "Dx12", DeviceType::DiscreteGpu)]
            },
            |name| {
                attempted.push(*name);
                Ok(())
            },
        );
        assert_eq!(opened.unwrap(), ("vk-dgpu", ()));
        assert_eq!(attempted, ["vk-dgpu"]);
        assert_eq!(fallback_calls, 0);
    }

    #[test]
    fn integrated_vulkan_falls_back_to_discrete_dx12() {
        let mut fallback_calls = 0usize;
        let mut attempted = Vec::new();
        let opened = open_preferring_discrete(
            Policy::Auto,
            || vec![candidate_on("vk-igpu", "Vulkan", DeviceType::IntegratedGpu)],
            || {
                fallback_calls += 1;
                vec![candidate_on("dx12-dgpu", "Dx12", DeviceType::DiscreteGpu)]
            },
            |name| {
                attempted.push(*name);
                Ok(())
            },
        );
        assert_eq!(fallback_calls, 1);
        assert_eq!(attempted, ["dx12-dgpu"]);
        assert_eq!(opened.unwrap(), ("dx12-dgpu", ()));
    }

    #[test]
    fn refused_vulkan_discrete_tries_dx12_without_retrying_and_keeps_errors() {
        let mut attempted = Vec::new();
        let opened = open_preferring_discrete(
            Policy::Auto,
            || vec![candidate_on("vk-dgpu", "Vulkan", DeviceType::DiscreteGpu), candidate_on("vk-igpu", "Vulkan", DeviceType::IntegratedGpu)],
            || vec![candidate_on("dx12-dgpu", "Dx12", DeviceType::DiscreteGpu)],
            |name| {
                attempted.push(*name);
                if *name == "vk-dgpu" { Err(crate::GpuError::Device("vk failed".into())) } else { Ok(()) }
            },
        );
        assert_eq!(opened.unwrap(), ("dx12-dgpu", ()));
        assert_eq!(attempted, ["vk-dgpu", "dx12-dgpu"]);

        attempted.clear();
        let err = open_preferring_discrete::<&'static str, ()>(
            Policy::Auto,
            || vec![candidate_on("vk-dgpu", "Vulkan", DeviceType::DiscreteGpu), candidate_on("vk-igpu", "Vulkan", DeviceType::IntegratedGpu)],
            || vec![candidate_on("dx12-dgpu", "Dx12", DeviceType::DiscreteGpu)],
            |name| {
                attempted.push(*name);
                Err(crate::GpuError::Device(format!("{name} failed")))
            },
        )
        .unwrap_err()
        .to_string();
        assert_eq!(attempted, ["vk-dgpu", "dx12-dgpu", "vk-igpu"]);
        assert!(err.contains("vk-dgpu (Vulkan): the GPU device could not be opened: vk-dgpu failed"), "{err}");
        assert!(err.contains("dx12-dgpu (Dx12): the GPU device could not be opened: dx12-dgpu failed"), "{err}");
    }

    #[test]
    fn software_policy_checks_fallback_and_ignores_discrete() {
        let mut fallback_calls = 0usize;
        let mut attempted = Vec::new();
        let opened = open_preferring_discrete(
            Policy::Software,
            || vec![candidate_on("vk-dgpu", "Vulkan", DeviceType::DiscreteGpu)],
            || {
                fallback_calls += 1;
                vec![candidate_on("warp", "Dx12", DeviceType::Cpu)]
            },
            |name| {
                attempted.push(*name);
                Ok(())
            },
        );
        assert_eq!(fallback_calls, 1);
        assert_eq!(attempted, ["warp"]);
        assert_eq!(opened.unwrap(), ("warp", ()));
    }

    #[test]
    fn empty_lists_return_same_no_adapter_error() {
        for policy in [Policy::Auto, Policy::Hardware, Policy::Software] {
            let expected = open_first::<&'static str, ()>(policy, [], |_| Ok(())).unwrap_err().to_string();
            let got = open_preferring_discrete::<&'static str, ()>(policy, Vec::new, Vec::new, |_| Ok(())).unwrap_err().to_string();
            assert_eq!(got, expected);
        }
    }
}
