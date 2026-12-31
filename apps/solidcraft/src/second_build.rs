//! The process the second build of a design runs in ([`solidcraft_engine::kernel_trial_apart`]), where a
//! build names a kernel for designs: this same program, run as `solidcraft --second-build`. It opens no
//! window and writes nothing; the design comes in by its input, and what became of it goes out by its output.
//! It runs below the window's priority, and ends once its input closes, so also when the app was killed.

use std::io::Read as _;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};

use solidcraft_engine::doc::progress::Progress;
use solidcraft_engine::kernel::held_kernel::for_designs;
use solidcraft_engine::kernel_trial_apart::{Apart, StartApart, answer};

pub const ARG: &str = "--second-build";

/// What the process ends with where the window let it go.
const LET_GO: i32 = 3;

/// For the window's program: starts itself for a second build.
pub fn starter() -> Arc<StartApart> {
    Arc::new(|_| {
        let mut command = Command::new(std::env::current_exe()?);
        command.arg(ARG).env_remove("SOLIDCRAFT_WATCHDOG_CHILD");
        let (child, input, output) = spawned(command)?;
        Ok(apart(child, input, output))
    })
}

/// The process, ended and waited for when dropped.
struct Held(Arc<Mutex<Child>>);

impl Drop for Held {
    fn drop(&mut self) {
        let mut child = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // One that ended by itself says how; an answer is whole before this.
        let ended = child.try_wait();
        let _ = child.kill();
        let status = child.wait();
        if let (Ok(Some(_)), Ok(status)) = (ended, status)
            && !status.success()
        {
            log::warn!("the second build's process ended with {status}");
        }
    }
}

type Spawned = (Arc<Mutex<Child>>, ChildStdin, ChildStdout);

fn spawned(mut command: Command) -> std::io::Result<Spawned> {
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    }
    let mut child = command.spawn()?;
    let Some((input, output)) = child.stdin.take().zip(child.stdout.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(std::io::ErrorKind::BrokenPipe.into());
    };
    Ok((Arc::new(Mutex::new(child)), input, output))
}

fn apart(child: Arc<Mutex<Child>>, input: impl std::io::Write + Send + 'static, output: impl std::io::Read + Send + 'static) -> Apart {
    let held = Box::new(Held(child.clone()));
    let end = Arc::new(move || {
        // Held by another thread, it is being ended already.
        if let Ok(mut child) = child.try_lock() {
            let _ = child.kill();
        }
    });
    Apart { input: Box::new(input), output: Box::new(output), end, held }
}

/// `solidcraft --second-build`: builds the one design it is given, and ends.
pub fn child() -> ! {
    #[cfg(target_os = "windows")]
    crate::native_crash::quiet_child();
    #[cfg(unix)]
    let _ = rustix::process::nice(10);
    solidcraft_engine::kernel::start();
    solidcraft_engine::kernel::rigor::follow_designs();
    solidcraft_cli::install_kernel();
    std::process::exit(i32::from(!answered()))
}

/// Answers what stands in the input; whether it could.
fn answered() -> bool {
    let kernel = for_designs();
    let gone = |mut input: std::io::Stdin| {
        let watch = move || {
            let mut one = [0u8; 1];
            while matches!(input.read(&mut one), Ok(1..)) {}
            std::process::exit(LET_GO);
        };
        // Without this thread nobody would notice that the window is gone: no build then.
        if std::thread::Builder::new().name("second build input".into()).spawn(watch).is_err() {
            std::process::exit(LET_GO);
        }
    };
    let work = move || answer(std::io::stdin(), std::io::stdout(), kernel, Arc::new(Progress::default()), gone).is_ok();
    solidcraft_engine::kernel::kernel_thread("second build").spawn(work).is_ok_and(|work| work.join().unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader, Write};
    use std::time::{Duration, Instant};

    use serde_json::json;
    use solidcraft_engine::Session;
    use solidcraft_engine::io::limits::{self, FileLimits};
    use solidcraft_engine::io::vfs::{self, NetworkPolicy};
    use solidcraft_engine::kernel::api::{BackendError, BackendId, HeldBody, HeldKernel, Primitive, StoredBody};
    use solidcraft_engine::kernel::held_kernel::with_for_designs;
    use solidcraft_engine::kernel_trial_apart::build_designs_apart;
    use solidcraft_engine::sketch::limits::{self as sketch_limits, DEFAULT_POINTS};
    use solidcraft_kernel_probe::{ProbeKernel, WaitingKernel};

    use super::*;

    const HOW: &str = "SOLIDCRAFT_TEST_SECOND_BUILD";
    /// What a test program says before this is its own.
    const FROM_HERE: &[u8] = b"second build from here\n";

    fn ready() {
        solidcraft_engine_app::install();
        solidcraft_engine::io::set_evaluation_source("second build test");
    }

    /// A sketch limit, a file limit and a network place as a person may set them.
    fn set_by_the_person() -> (usize, FileLimits, NetworkPolicy) {
        let files = FileLimits { design: FileLimits::DEFAULT.design * 2, ..FileLimits::DEFAULT };
        (DEFAULT_POINTS + 1000, files, NetworkPolicy { allow_all: false, hosts: vec!["second-build-test".into()] })
    }

    /// The probe, which makes nothing unless the program is set as [`set_by_the_person`] says.
    #[derive(Debug)]
    struct AsSet;

    impl HeldKernel for AsSet {
        fn backend(&self) -> BackendId {
            ProbeKernel.backend()
        }

        fn version(&self) -> Option<String> {
            ProbeKernel.version()
        }

        fn primitive(&self, p: &Primitive) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
            let set = (sketch_limits::max_points(), limits::preferred(), vfs::network_policy());
            if set == set_by_the_person() { ProbeKernel.primitive(p) } else { Some(Err(BackendError::Failed(format!("set otherwise: {set:?}")))) }
        }

        fn restore(&self, stored: &StoredBody) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
            ProbeKernel.restore(stored)
        }
    }

    /// The process, started by the test below.
    #[test]
    fn process() {
        let Ok(how) = std::env::var(HOW) else { return };
        let mut out = std::io::stdout();
        out.write_all(FROM_HERE).unwrap();
        out.flush().unwrap();
        if how == "crash" {
            std::process::abort();
        }
        ready();
        // Held here, the kernel never goes on.
        let (_go, waiting) = WaitingKernel::new();
        let kernel: Arc<dyn HeldKernel> = match how.as_str() {
            "wait" => waiting,
            "as set" => Arc::new(AsSet),
            _ => Arc::new(ProbeKernel),
        };
        std::process::exit(i32::from(!with_for_designs(kernel, answered)));
    }

    /// The process's input, which the test can close.
    type Input = Arc<Mutex<Option<ChildStdin>>>;

    struct Closable(Input);

    impl Write for Closable {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().as_mut().ok_or(std::io::ErrorKind::BrokenPipe)?.write(bytes)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct Started {
        child: Option<Arc<Mutex<Child>>>,
        input: Input,
    }

    fn started(how: &str, seen: &Mutex<Started>) -> std::io::Result<Apart> {
        let mut command = Command::new(std::env::current_exe()?);
        command.args(["--exact", "second_build::tests::process", "--nocapture", "--test-threads=1"]).env(HOW, how);
        let (child, input, output) = spawned(command)?;
        let mut seen = seen.lock().unwrap();
        seen.child = Some(child.clone());
        *seen.input.lock().unwrap() = Some(input);
        let (mut output, mut line) = (BufReader::new(output), Vec::new());
        while !line.ends_with(FROM_HERE) {
            line.clear();
            if output.read_until(b'\n', &mut line)? == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
        }
        Ok(apart(child, Closable(seen.input.clone()), output))
    }

    /// A design is built in the process and comes back with its bodies. One that crashes leaves the design
    /// as it is and the program running. What the person set for the program holds there too. A build the window lets go ends its process at once, and so does
    /// an input that closes, as it does when the app is killed.
    #[test]
    fn a_second_build_runs_in_a_process_that_ends_with_the_window() {
        ready();
        let path = std::env::temp_dir().join(format!("solidcraft-second-build-{}.sc", std::process::id()));
        let file = json!({"path": path});
        let mut from = Session::default();
        from.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        from.execute("file.save", &file).unwrap();
        let begun = |how: &'static str| {
            let seen = Arc::new(Mutex::new(Started::default()));
            let to = seen.clone();
            build_designs_apart(Arc::new(move |_| started(how, &to)));
            let kernel: Arc<dyn HeldKernel> = if how == "wait" { WaitingKernel::new().1 } else { Arc::new(ProbeKernel) };
            let mut s = Session::default();
            s.open_stale = Some(Box::new(|_| {}));
            with_for_designs(kernel, || s.execute("doc.open", &file)).unwrap();
            s.execute("solid.box", &json!({"corner": [100, 0, 0], "length": 5, "width": 5, "height": 5})).unwrap();
            assert!(s.kernel_trial_pending());
            s.tick_kernel_trial(Default::default(), Duration::ZERO, Arc::new(|| {}));
            assert!(s.kernel_trial_progress().is_some(), "{how}: it runs");
            (s, seen)
        };
        let until = |what: &str, done: &mut dyn FnMut() -> bool| {
            let since = Instant::now();
            while !done() {
                assert!(since.elapsed() < Duration::from_secs(120), "{what}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let taken_up = |s: &mut Session, what: &str| {
            until(what, &mut || {
                s.tick_kernel_trial(Default::default(), Duration::ZERO, Arc::new(|| {}));
                !s.kernel_trial_pending()
            });
            let held = |b: &&solidcraft_engine::doc::ModelBody| b.body.held_body().is_some_and(|b| b.backend().0 == "probe");
            let state = s.model.state();
            (s.doc.runs_on.name(), state.bodies.len(), state.bodies.iter().filter(held).count())
        };
        let (mut s, _) = begun("build");
        assert_eq!(taken_up(&mut s, "it is built"), (Some("probe"), 2, 2));
        let (points, files, network) = set_by_the_person();
        sketch_limits::set_max_points(points).unwrap();
        limits::set_preferred(files).unwrap();
        vfs::set_network_policy(network);
        let (mut s, _) = begun("as set");
        assert_eq!(taken_up(&mut s, "it is built"), (Some("probe"), 2, 2), "{:?}", s.doc.runs_on);
        sketch_limits::set_max_points(DEFAULT_POINTS).unwrap();
        limits::set_preferred(FileLimits::DEFAULT).unwrap();
        vfs::set_network_policy(NetworkPolicy::default());
        let (mut s, _) = begun("crash");
        assert_eq!(taken_up(&mut s, "the crash is seen"), (Some("solidcore"), 2, 0));

        let ended = |seen: &Mutex<Started>| {
            let child = seen.lock().unwrap().child.clone().unwrap();
            let mut status = None;
            until("the process ends", &mut || {
                status = child.lock().unwrap().try_wait().unwrap();
                status.is_some()
            });
            status.unwrap()
        };
        // Its process is there and has the design: the waiting kernel holds it from then on.
        let waits = |seen: &Mutex<Started>| {
            until("the process starts", &mut || seen.lock().unwrap().child.is_some());
            std::thread::sleep(Duration::from_millis(500));
            assert!(seen.lock().unwrap().child.as_ref().unwrap().lock().unwrap().try_wait().unwrap().is_none(), "it still builds");
        };
        let (mut s, seen) = begun("wait");
        waits(&seen);
        s.cancel_kernel_trial();
        assert_ne!(ended(&seen).code(), Some(0));
        let (mut s, seen) = begun("wait");
        waits(&seen);
        drop(seen.lock().unwrap().input.lock().unwrap().take());
        assert_eq!(ended(&seen).code(), Some(LET_GO));
        assert_eq!(taken_up(&mut s, "its end is seen"), (Some("solidcore"), 2, 0));
        let _ = std::fs::remove_file(&path);
    }
}
