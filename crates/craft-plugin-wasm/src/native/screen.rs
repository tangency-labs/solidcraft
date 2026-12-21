//! A live screen (`screen@0.1`): one instance kept running between calls, unlike an entry, which
//! gets a fresh instance per run. The app owns the session on a worker thread of its own, calls
//! `start` once and `tick` at the screen's rate, and shows the frames. Each call gets the
//! manifest's fuel afresh and a deadline; memory is the manifest's for the whole session. The
//! component sees only `log` and `source` (the file the user picked for it, if any): no app
//! commands, no files, no clock beyond the time the host passes in.

use super::{compile, execution_error, limit, stack_bytes, store_limits, trap};
use crate::RuntimeOptions;
use craft_plugin::screen::{Frame, Input, MAX_INPUT_EVENTS, ScreenSpec, TICK_DEADLINE_MS};
use craft_plugin::{HostError, Limits, Manifest, Result};
use std::io::{Read, Seek, SeekFrom};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use wasmtime::component::{HasSelf, Linker};
use wasmtime::{Store, StoreLimits, UpdateDeadline};

mod bindings {
    wasmtime::component::bindgen!({ path: "../craft-plugin/wit", world: "screen-plugin" });
}
use bindings::craft::plugin::{log, source, types};
use bindings::exports::craft::plugin::screen_provider as provider;

/// The most a screen may log over a session; more is dropped.
const MAX_LOG_BYTES: usize = 256 * 1024;

struct ScreenState {
    limits: StoreLimits,
    /// The picked file, its name and size.
    file: Option<(std::fs::File, String, u64)>,
    log_bytes: usize,
    /// When the call that is running must end.
    deadline: Instant,
    /// Set when the call ran past its deadline.
    timed_out: bool,
}

impl types::Host for ScreenState {}

impl log::Host for ScreenState {
    fn log(&mut self, level: log::Level, message: String) {
        if self.log_bytes >= MAX_LOG_BYTES {
            return;
        }
        self.log_bytes += message.len();
        let message: String = message.chars().take(1024).filter(|c| !c.is_control()).collect();
        match level {
            log::Level::Error => ::log::warn!(target: "craft_plugin_wasm::screen", "{message}"),
            log::Level::Warn => ::log::info!(target: "craft_plugin_wasm::screen", "{message}"),
            log::Level::Info | log::Level::Debug => ::log::debug!(target: "craft_plugin_wasm::screen", "{message}"),
        }
    }
}

fn refused(field: &str, reason: &str) -> types::PluginError {
    types::PluginError::InvalidInput(types::FieldFailure { field: field.into(), reason: reason.into() })
}

impl source::Host for ScreenState {
    fn read(&mut self, path: String, offset: u64, len: u32) -> std::result::Result<Vec<u8>, types::PluginError> {
        if !path.is_empty() {
            return Err(types::PluginError::PermissionDenied("a screen reads only the file picked for it (path \"\")".into()));
        }
        let Some((file, _, size)) = self.file.as_mut() else { return Err(refused("path", "no file was picked for this screen")) };
        if offset >= *size {
            return Ok(Vec::new());
        }
        let len = (len as usize).min(craft_plugin::MAX_IMPORT_CHUNK_BYTES).min((*size - offset) as usize);
        let mut bytes = vec![0; len];
        file.seek(SeekFrom::Start(offset)).map_err(|e| types::PluginError::Trap(e.to_string()))?;
        file.read_exact(&mut bytes).map_err(|e| types::PluginError::Trap(e.to_string()))?;
        Ok(bytes)
    }
    fn size(&mut self, path: String) -> std::result::Result<Option<u64>, types::PluginError> {
        Ok(if path.is_empty() { self.file.as_ref().map(|(_, _, size)| *size) } else { None })
    }
    fn resolve(&mut self, path: String) -> std::result::Result<Option<String>, types::PluginError> {
        Ok(if path.is_empty() && self.file.is_some() { Some(String::new()) } else { None })
    }
}

fn host_error(error: types::PluginError) -> HostError {
    match error {
        types::PluginError::PermissionDenied(permission) => HostError::PermissionDenied { permission },
        types::PluginError::CommandFailed(types::CommandFailure { command, reason }) => HostError::CommandFailed { command, reason },
        types::PluginError::LimitExceeded(limit) => HostError::LimitExceeded { limit },
        types::PluginError::InvalidManifest(types::FieldFailure { field, reason }) => HostError::InvalidManifest { field, reason },
        types::PluginError::InvalidInput(types::FieldFailure { field, reason }) => HostError::InvalidInput { field, reason },
        types::PluginError::Trap(reason) => trap(reason),
        types::PluginError::Cancelled => HostError::Cancelled,
        types::PluginError::Unsupported(reason) => HostError::Unsupported { reason },
    }
}

/// A running screen. Dropping it stops the instance and its interrupt clock.
pub struct ScreenSession {
    store: Store<ScreenState>,
    guest: bindings::ScreenPlugin,
    spec: ScreenSpec,
    limits: Limits,
    stack: usize,
    /// Stops the epoch clock when dropped.
    _clock: mpsc::Sender<()>,
    /// The instance trapped or ran out of a budget: it is not called again.
    broken: bool,
}

impl ScreenSession {
    /// Instantiate the screen and run its `start`. `file`: the file the user picked for it.
    pub fn start(manifest: &Manifest, component: &[u8], file: Option<&std::path::Path>, options: RuntimeOptions) -> Result<Self> {
        let runtime = manifest.runtime.as_ref().ok_or_else(|| trap("no runtime"))?;
        let spec =
            runtime.screen.clone().ok_or_else(|| HostError::InvalidInput { field: "runtime".into(), reason: "this plugin has no screen".into() })?;
        if !manifest.granted_capabilities().iter().any(|c| c.starts_with("screen@")) {
            return Err(HostError::PermissionDenied { permission: "screen@0.1 is not declared".into() });
        }
        if component.len() > runtime.max_component_bytes() {
            return Err(limit("component size"));
        }
        let limits = runtime.limits.clone();
        let stack = stack_bytes(&limits, options, true)?;
        let (engine, compiled) = compile(component, stack)?;
        let file = match file {
            Some(path) => {
                let opened = std::fs::File::open(path).map_err(|e| HostError::InvalidInput { field: "file".into(), reason: e.to_string() })?;
                let size = opened.metadata().map_err(|e| HostError::InvalidInput { field: "file".into(), reason: e.to_string() })?.len();
                let name = path.file_name().map(|n| n.to_string_lossy().chars().take(255).collect()).unwrap_or_default();
                Some((opened, name, size))
            }
            None => None,
        };
        let state = ScreenState {
            limits: store_limits(&limits, 1_000_000).inner,
            file,
            log_bytes: 0,
            deadline: Instant::now() + Duration::from_millis(limits.deadline_ms),
            timed_out: false,
        };
        let mut store = Store::new(&engine, state);
        store.limiter(|s| &mut s.limits);
        store.set_epoch_deadline(1);
        store.epoch_deadline_callback(|mut context| {
            let state = context.data_mut();
            if Instant::now() >= state.deadline {
                state.timed_out = true;
                return Err(wasmtime::Error::msg("screen deadline exceeded"));
            }
            Ok(UpdateDeadline::Continue(1))
        });
        // One clock for the session's life: it ticks the epoch so a loop that never calls the
        // host still meets its deadline.
        let (stop, stopped) = mpsc::channel::<()>();
        let timer = engine.clone();
        std::thread::Builder::new()
            .name("plugin-screen-clock".into())
            .spawn(move || {
                while matches!(stopped.recv_timeout(super::EPOCH_POLL), Err(mpsc::RecvTimeoutError::Timeout)) {
                    timer.increment_epoch();
                }
            })
            .map_err(|e| trap(format!("could not start the screen clock: {e}")))?;
        let mut linker = Linker::new(&engine);
        bindings::ScreenPlugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |s| s).map_err(|e| trap(e.to_string()))?;
        store.set_fuel(limits.fuel).map_err(|e| trap(e.to_string()))?;
        super::link_optional(&mut linker, &engine, &compiled, &manifest.optional_capabilities).map_err(|e| trap(e.to_string()))?;
        // Undeclared imports remain unlinked.
        let guest = bindings::ScreenPlugin::instantiate(&mut store, &compiled, &linker).map_err(|e| HostError::PermissionDenied {
            permission: format!("a screen component imports only craft:plugin log and source: {}", e.root_cause()),
        })?;
        let mut session = Self { store, guest, spec, limits, stack, _clock: stop, broken: false };
        let picked = session.store.data().file.as_ref().map(|(_, name, size)| source::FileInfo { name: name.clone(), size: *size });
        session.call(Duration::from_millis(session.limits.deadline_ms), |guest, store| guest.call_start(store, picked.as_ref()))?;
        Ok(session)
    }

    pub fn spec(&self) -> &ScreenSpec {
        &self.spec
    }

    /// One step: `now_ms` is how long the screen has run, `input` what the user did since the
    /// last tick (the newest [`MAX_INPUT_EVENTS`]). A new frame, or none to keep the last.
    pub fn tick(&mut self, now_ms: u64, input: &[Input]) -> Result<Option<Frame>> {
        let input: Vec<provider::Input> = input[input.len().saturating_sub(MAX_INPUT_EVENTS)..]
            .iter()
            .map(|event| match event {
                Input::KeyDown(key) => provider::Input::KeyDown(key.clone()),
                Input::KeyUp(key) => provider::Input::KeyUp(key.clone()),
                Input::PointerMove { x, y, dx, dy } => provider::Input::PointerMove(provider::PointerMotion { x: *x, y: *y, dx: *dx, dy: *dy }),
                Input::PointerDown(button) => provider::Input::PointerDown(*button),
                Input::PointerUp(button) => provider::Input::PointerUp(*button),
                Input::Focus(focused) => provider::Input::Focus(*focused),
            })
            .collect();
        let deadline = Duration::from_millis(self.limits.deadline_ms.min(TICK_DEADLINE_MS));
        let frame = self.call(deadline, |guest, store| guest.call_tick(store, now_ms, &input))?;
        let Some(frame) = frame else { return Ok(None) };
        let frame = Frame { width: frame.width, height: frame.height, rgba: frame.rgba };
        frame.check(&self.spec)?;
        Ok(Some(frame))
    }

    fn call<T>(
        &mut self,
        deadline: Duration,
        call: impl FnOnce(&provider::Guest, &mut Store<ScreenState>) -> wasmtime::Result<std::result::Result<T, types::PluginError>>,
    ) -> Result<T> {
        if self.broken {
            return Err(trap("the screen stopped after an earlier failure; start it again"));
        }
        self.store.set_fuel(self.limits.fuel).map_err(|e| trap(e.to_string()))?;
        self.store.data_mut().deadline = Instant::now() + deadline;
        self.store.data_mut().timed_out = false;
        let guest = self.guest.craft_plugin_screen_provider();
        let result = call(guest, &mut self.store);
        match result {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => Err(host_error(error)),
            Err(failure) => {
                // A trap leaves the instance in an unknown state: it is never called again.
                self.broken = true;
                if self.store.data().timed_out {
                    return Err(HostError::Exhausted {
                        limit: "deadline_ms".into(),
                        allowed: u64::try_from(deadline.as_millis()).unwrap_or(u64::MAX),
                    });
                }
                Err(execution_error(&failure, self.store.get_fuel().ok(), &self.limits, self.stack))
            }
        }
    }
}

/// A screen is moved onto the app's worker thread once and stays there.
const _: fn() = || {
    fn send<T: Send>() {}
    send::<ScreenSession>();
};

/// Check a screen component without running it: it compiles, imports only `log` and `source` of
/// this host's WIT, and exports `screen-provider`.
pub(super) fn check(manifest: &Manifest, bytes: &[u8], options: RuntimeOptions) -> Result<()> {
    let runtime = manifest.runtime.as_ref().ok_or_else(|| trap("no runtime"))?;
    if bytes.len() > runtime.max_component_bytes() {
        return Err(limit(&format!("component size: {} bytes is over {} MiB", bytes.len(), runtime.max_component_bytes() >> 20)));
    }
    let (engine, component) = compile(bytes, stack_bytes(&runtime.limits, options, true)?)?;
    let mut linker = Linker::<ScreenState>::new(&engine);
    let link = |e: wasmtime::Error| HostError::InvalidInput { field: "component".into(), reason: format!("{e:#}") };
    bindings::ScreenPlugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |s| s).map_err(link)?;
    super::link_optional(&mut linker, &engine, &component, &manifest.optional_capabilities).map_err(link)?;
    bindings::ScreenPluginPre::new(linker.instantiate_pre(&component).map_err(link)?).map_err(link)?;
    Ok(())
}

/// The native stack the thread that runs a screen needs: the guest's stack and room for the host.
pub fn thread_stack_bytes(manifest: &Manifest, options: RuntimeOptions) -> Result<usize> {
    let limits = manifest.runtime.as_ref().map(|runtime| runtime.limits.clone()).unwrap_or_default();
    Ok(stack_bytes(&limits, options, true)? + 4 * 1024 * 1024)
}
