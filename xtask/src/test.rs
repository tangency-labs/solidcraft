//! `cargo xtask test`: build the workspace's tests once, then run every test binary.
//! By default they all run at once, with sequential doc/wasm `side` jobs alongside.
//! SOLIDCRAFT_TEST_JOBS opts into a shared bound for test binaries and those side jobs, and
//! splits each binary's libtest threads and action-matrix workers across the binaries in flight.

use std::ffi::OsStr;
use std::process::{Command, Stdio};
use std::sync::{Mutex, mpsc};
use std::time::Instant;

use crate::{cargo, root};

/// A test executable from `cargo test --no-run`.
struct TestBin {
    label: String,
    /// nextest's binary id, which the known-failing and quarantine lists name tests by:
    /// `solidcraft-kernel` for a library, `solidcraft-cli::naming_corpus` for an integration
    /// test, `solidcraft::bin/solidcraft` for a binary.
    id: String,
    exe: String,
    dir: String,
}

/// The kernel's boolean property tests draw new random inputs every run, so CI runs them only in
/// its nightly property-tests job, and so does this unless `SOLIDCRAFT_PROPERTY_TESTS` is set.
const PROPERTY_TESTS: &str = "solidcraft-kernel-solidcore::boolean_props";

/// The tests CI's gate (`cargo xtask known-failing`) lets fail: those known to fail today and
/// the flaky ones in quarantine, by nextest's `<binary id>::<test name>`.
#[derive(Default)]
struct Allowed {
    known: Vec<String>,
    quarantined: Vec<String>,
}

impl Allowed {
    fn read(root: &std::path::Path) -> Result<Self, String> {
        let names = |file: &str| -> Result<Vec<String>, String> {
            let path = root.join(file);
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let list = crate::kernel_cases::known_failing(&text).map_err(|e| format!("{file}: {e}"))?;
            Ok(list.into_iter().map(|(test, _)| test.to_string()).collect())
        };
        Ok(Self { known: names(crate::known_failing::LIST)?, quarantined: names(crate::known_failing::QUARANTINE)? })
    }
}

/// Build the tests with `cargo_args` (e.g. `--locked`), run each binary with `test_args`, and run
/// the `side` jobs in order. A configured job bound includes the sequential side-job worker.
/// Each prints a line when it ends; a failure prints its whole output and does not cancel work.
pub fn run(cargo_args: &[&str], test_args: &[&str], side: Vec<(String, Command)>) -> Result<(), String> {
    let limit = job_limit(std::env::var_os("SOLIDCRAFT_TEST_JOBS").as_deref())?;
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mem_gib = host_memory_gib();
    let allowed = Allowed::read(&root())?;
    let mut bins = build(cargo_args)?;
    if std::env::var_os("SOLIDCRAFT_PROPERTY_TESTS").is_none() && bins.iter().any(|b| b.id == PROPERTY_TESTS) {
        bins.retain(|b| b.id != PROPERTY_TESTS);
        eprintln!("test: {PROPERTY_TESTS} left out: it draws new random inputs every run (CI runs it nightly); SOLIDCRAFT_PROPERTY_TESTS=1 runs it");
    }
    let start = Instant::now();
    let side_count = side.len();
    let total_batches = bins.len() + usize::from(!side.is_empty());
    let jobs = match limit {
        Some(n) => n.min(total_batches.max(1)),
        None => default_binary_jobs(total_batches, cpus, mem_gib),
    };
    let thread_budget = match limit {
        Some(_) => cpus,
        None => memory_capped_test_threads(cpus, mem_gib),
    };
    let split = thread_split(Some(jobs), thread_budget);
    let mut batches: Vec<Vec<(String, Command, Option<String>)>> = Vec::with_capacity(bins.len() + 1);
    if !side.is_empty() {
        batches.push(side.into_iter().map(|(label, c)| (label, c, None)).collect());
    }
    let graded_args = graded_args(test_args);
    let mut one_at_a_time = Vec::new();
    for b in &bins {
        match gpu_path_split(&b.id, test_args, std::env::var_os("RUST_TEST_THREADS").is_some()) {
            Some((rest, alone)) => {
                batches.push(vec![(b.label.clone(), binary_command(b, &[&graded_args[..], &rest[..]].concat(), split), Some(b.id.clone()))]);
                let label = format!("{} (one at a time)", b.label);
                one_at_a_time.push((label, binary_command(b, &[&graded_args[..], &alone[..]].concat(), split), Some(b.id.clone())));
            }
            None => batches.push(vec![(b.label.clone(), binary_command(b, &graded_args, split), Some(b.id.clone()))]),
        }
    }
    if !one_at_a_time.is_empty() {
        batches.push(one_at_a_time);
    }
    let jobs = jobs.min(batches.len().max(1));
    let split_note = split.map_or(String::new(), |t| format!("; {t} test threads and matrix workers per binary unless overridden"));
    eprintln!("test: {} binaries, {side_count} side jobs; at most {jobs} concurrent top-level commands{split_note}", bins.len());
    let mut failed = Vec::new();
    run_bounded(
        batches,
        jobs,
        |batch, tx| {
            for (label, c, id) in batch {
                let t0 = Instant::now();
                let result = match id {
                    Some(id) => finish_graded(c, &id, &allowed),
                    None => finish(c),
                };
                let _ = tx.send((label, result, t0.elapsed().as_secs_f64()));
            }
        },
        |(label, result, secs)| match result {
            Ok(summary) => println!("ok    {label:<44} {secs:6.1}s  {summary}"),
            Err(output) => {
                println!("FAIL  {label:<44} {secs:6.1}s\n{output}");
                failed.push(label);
            }
        },
    );
    println!("test: {} binaries in {:.1}s", bins.len(), start.elapsed().as_secs_f64());
    if failed.is_empty() { Ok(()) } else { Err(format!("failed: {}", failed.join(", "))) }
}

/// The tests nextest's `gpu-path` test group runs one at a time (`.config/nextest.toml`): the
/// GPU path tracer's, which each open a device of their own and compile its pipelines, and one
/// ui-egui test that drives a progressive render. libtest knows no test groups, so without this
/// they run with every test thread at once, beside the other binaries on the GPU (#9040). Each
/// entry is the binary's id, the libtest filter, and whether the filter names one test exactly.
const GPU_PATH: [(&str, &str, bool); 2] = [
    ("solidcraft-gpu", "path::", false),
    ("solidcraft-ui-egui", "render_workspace::tests::progressive_image_controls_route_to_the_registered_host", true),
];

/// The test arguments a caller may pass and still have the `gpu-path` tests run apart: flags that
/// take no value and select no tests by name.
const SPLIT_KEEPS: [&str; 6] = ["--nocapture", "--show-output", "--ignored", "--include-ignored", "--quiet", "-q"];

/// For a binary with tests in the `gpu-path` group: the arguments that leave them out of its
/// usual run, and those that run only them, on one test thread. `None` for any other binary, and
/// when the caller chose tests or threads itself, in `test_args` or with `RUST_TEST_THREADS`
/// (`caller_threads`): an explicit thread count wins, and libtest joins several filters with
/// "or", so adding one to the caller's would run tests the caller left out.
fn gpu_path_split(id: &str, test_args: &[&str], caller_threads: bool) -> Option<(Vec<&'static str>, Vec<&'static str>)> {
    if caller_threads || !test_args.iter().all(|a| SPLIT_KEEPS.contains(a)) {
        return None;
    }
    let (_, filter, exact) = GPU_PATH.iter().find(|(bin, _, _)| *bin == id)?;
    let exact = if *exact { &["--exact"][..] } else { &[] };
    let rest = [exact, &["--skip", filter]].concat();
    let alone = [exact, &[*filter, "--test-threads", "1"]].concat();
    Some((rest, alone))
}

/// The arguments a graded binary gets: the caller's, with `--format pretty` added unless the
/// caller chose a format. The grader reads passing tests from pretty's `test <name> ... ok`
/// lines, and an explicit `--format pretty` outranks `-q`/`--quiet` (terse output names only
/// failures), so a known-failing test that passes is still reported as fixed.
fn graded_args<'a>(test_args: &[&'a str]) -> Vec<&'a str> {
    let mut args = test_args.to_vec();
    if !test_args.iter().any(|a| *a == "--format" || a.starts_with("--format=")) {
        args.extend(["--format", "pretty"]);
    }
    args
}

/// An absent limit preserves the existing unbounded default; invalid input fails before the test build.
fn job_limit(value: Option<&OsStr>) -> Result<Option<usize>, String> {
    let Some(value) = value else { return Ok(None) };
    value
        .to_str()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n > 0)
        .map(Some)
        .ok_or_else(|| "SOLIDCRAFT_TEST_JOBS must be a positive integer".into())
}

/// The per-binary worker count that keeps the whole run inside the machine's parallelism:
/// `cpus` shared between `jobs` binaries in flight, never below one. No limit means no split,
/// so each binary keeps the thread count it would have chosen on its own.
fn thread_split(limit: Option<usize>, cpus: usize) -> Option<usize> {
    limit.map(|jobs| (cpus.max(1) / jobs.max(1)).max(1))
}

/// Parse `MemTotal` (in KiB) from `/proc/meminfo`.
#[cfg(any(target_os = "linux", test))]
fn parse_meminfo_total_kib(text: &str) -> Option<u64> {
    text.lines().find_map(|line| line.strip_prefix("MemTotal:")).and_then(|rest| rest.split_whitespace().next()).and_then(|n| n.parse::<u64>().ok())
}

/// Host memory ceiling in GiB (respecting Linux cgroup limits when lower), or `None` when
/// unreadable. Used to bound default test concurrency on 16–32 GiB laptops without ever failing
/// when the host does not expose memory metadata (#14100).
pub(crate) fn host_memory_gib() -> Option<usize> {
    #[cfg(target_os = "linux")]
    {
        let mut bytes = std::fs::read_to_string("/proc/meminfo").ok().and_then(|t| parse_meminfo_total_kib(&t)).map(|kib| kib.saturating_mul(1024));
        for path in ["/sys/fs/cgroup/memory.max", "/sys/fs/cgroup/memory/memory.limit_in_bytes"] {
            if let Ok(raw) = std::fs::read_to_string(path) {
                if let Ok(limit) = raw.trim().parse::<u64>() {
                    // Ignore sentinel values near u64::MAX (~unbounded cgroup v1).
                    if limit > 0 && limit < (1u64 << 60) {
                        bytes = Some(bytes.map_or(limit, |b| b.min(limit)));
                    }
                }
                break;
            }
        }
        bytes.map(|b| (b / (1024 * 1024 * 1024)) as usize).filter(|&g| g > 0)
    }
    #[cfg(target_os = "macos")]
    {
        let out = Command::new("sysctl").args(["-n", "hw.memsize"]).output().ok()?;
        let bytes = String::from_utf8_lossy(&out.stdout).trim().parse::<u64>().ok()?;
        let gib = (bytes / (1024 * 1024 * 1024)) as usize;
        (gib > 0).then_some(gib)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

/// Memory-aware default test-thread budget (~2 GiB per concurrent test process): keeps 16 GiB
/// high-core laptops from swap-thrashing while leaving 32+ GiB machines at full CPU concurrency.
pub(crate) fn memory_capped_test_threads(cpus: usize, mem_gib: Option<usize>) -> usize {
    let cpus = cpus.max(1);
    mem_gib.map_or(cpus, |gib| (gib / 2).max(1)).min(cpus)
}

/// Default concurrent libtest binaries when `SOLIDCRAFT_TEST_JOBS` is unset: bounded to ~4 GiB
/// per binary and `cpus`, instead of spawning every workspace test binary simultaneously (#14100).
fn default_binary_jobs(batches: usize, cpus: usize, mem_gib: Option<usize>) -> usize {
    let cpus = cpus.max(1);
    let cap = mem_gib.map_or(cpus, |gib| (gib / 4).max(1)).min(cpus);
    cap.clamp(1, batches.max(1))
}

/// The thread stack for the test binaries: 8 MiB, as a Linux main thread has, against the 2 MiB
/// std gives a thread by default. `RUST_MIN_STACK` sets it for every thread std starts without a
/// stack size of its own, libtest's test threads among them, and child processes inherit it. On
/// Windows a ui-egui test that keeps several app states on its stack outgrew 2 MiB, and its stack
/// overflow ended the binary before more than 960 of its tests had reported.
const TEST_STACK: &str = "8388608";

/// `RUST_MIN_STACK` for the test binaries: [`TEST_STACK`], or `None` when the caller set it.
pub fn stack_env(inherited: Option<&OsStr>) -> Option<&'static str> {
    inherited.is_none().then_some(TEST_STACK)
}

/// The value to hand a binary for `name`, or `None` when the caller set it explicitly: an
/// inherited `RUST_TEST_THREADS` or `ACTION_MATRIX_JOBS` always outranks the budget.
fn budget_env(name: &str, split: Option<usize>) -> Option<String> {
    split.filter(|_| std::env::var_os(name).is_none()).map(|threads| threads.to_string())
}

/// Workers only hold the queue lock while taking a job. Reporting remains live, and neither
/// a failed job nor a failed side command removes any remaining work from the queue.
fn run_bounded<T: Send, R: Send>(tasks: Vec<T>, jobs: usize, work: impl Fn(T, &mpsc::Sender<R>) + Sync, mut report: impl FnMut(R)) {
    let workers = jobs.max(1).min(tasks.len());
    let queue = Mutex::new(tasks.into_iter());
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let queue = &queue;
            let work = &work;
            let tx = tx.clone();
            scope.spawn(move || {
                loop {
                    let task = queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner).next();
                    let Some(task) = task else { break };
                    work(task, &tx);
                }
            });
        }
        drop(tx);
        for result in rx {
            report(result);
        }
    });
}

/// The command for one built test binary. With a split in force each binary's own libtest
/// threads and action-matrix workers are bounded to it, unless the caller already set them.
fn binary_command(b: &TestBin, test_args: &[&str], split: Option<usize>) -> Command {
    let mut c = Command::new(&b.exe);
    c.args(test_args).current_dir(&b.dir).env("CARGO_MANIFEST_DIR", &b.dir);
    for name in ["RUST_TEST_THREADS", "ACTION_MATRIX_JOBS"] {
        if let Some(threads) = budget_env(name, split) {
            c.env(name, threads);
        }
    }
    if let Some(stack) = stack_env(std::env::var_os("RUST_MIN_STACK").as_deref()) {
        c.env("RUST_MIN_STACK", stack);
    }
    c
}

/// Run to the end: the last `test result:` line on success, all output on failure.
fn finish(mut c: Command) -> Result<String, String> {
    let out = c.stdin(Stdio::null()).output().map_err(|e| format!("failed to spawn: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if out.status.success() {
        Ok(stdout.lines().rev().find(|l| l.starts_with("test result:")).unwrap_or("").trim_start_matches("test result: ").to_string())
    } else {
        Err(format!("{stdout}{}\n({})", String::from_utf8_lossy(&out.stderr), out.status))
    }
}

/// Run a test binary to the end and grade it as CI's gate does: a test on the known-failing or
/// quarantine list may fail, any other may not, and a known-failing test that passes is fixed
/// and must leave the list. A binary that ends without its `test result:` line (a crash, an
/// abort) fails whatever its tests did.
fn finish_graded(mut c: Command, id: &str, allowed: &Allowed) -> Result<String, String> {
    let out = c.stdin(Stdio::null()).output().map_err(|e| format!("failed to spawn: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let all = || format!("{stdout}{}\n({})", String::from_utf8_lossy(&out.stderr), out.status);
    grade(id, out.status.success(), &stdout, allowed).map_err(|why| format!("{}\n{why}", all()))
}

/// The verdict on one binary's run from its libtest output: the summary to print, or why it
/// fails.
fn grade(id: &str, success: bool, stdout: &str, allowed: &Allowed) -> Result<String, String> {
    let summary = stdout.lines().rev().find(|l| l.starts_with("test result:")).map(|l| l.trim_start_matches("test result: ").to_string());
    let full = |name: &str| format!("{id}::{name}");
    let failed: Vec<String> = failures(stdout).iter().map(|n| full(n)).collect();
    let fixed: Vec<String> = passes(stdout).iter().map(|n| full(n)).filter(|t| allowed.known.contains(t) && !failed.contains(t)).collect();
    let mut problems = Vec::new();
    if !success && (summary.is_none() || failed.is_empty()) {
        problems.push("the binary failed without a test failing (a crash or abort)".to_string());
    }
    if let Some(n) = summary.as_deref().and_then(failed_count).filter(|n| *n != failed.len()) {
        problems.push(format!("libtest counted {n} failed but its failures list names {}", failed.len()));
    }
    for test in &failed {
        if !allowed.known.contains(test) && !allowed.quarantined.contains(test) {
            problems.push(format!("REGRESSION, failed and not on the known-failing list: {test}"));
        }
    }
    for test in &fixed {
        problems.push(format!("FIXED, remove it from {}: {test}", crate::known_failing::LIST));
    }
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }
    let summary = summary.unwrap_or_default();
    let known = failed.iter().filter(|t| allowed.known.contains(t)).count();
    let quarantined = failed.len() - known;
    Ok(match (known, quarantined) {
        (0, 0) => summary,
        (k, 0) => format!("{summary}; {k} known failing"),
        (0, q) => format!("{summary}; {q} quarantined failed"),
        (k, q) => format!("{summary}; {k} known failing, {q} quarantined failed"),
    })
}

/// The tests libtest names in its closing `failures:` list, just above `test result:`. The
/// list is the only record that survives `--nocapture` (a test's own output can land between
/// `test <name> ... ` and its `FAILED`) and that captured output cannot imitate (it is printed
/// in the first `failures:` section, above this one).
fn failures(stdout: &str) -> Vec<String> {
    let lines: Vec<&str> = stdout.lines().collect();
    let Some(end) = lines.iter().rposition(|l| l.starts_with("test result:")) else { return Vec::new() };
    let mut i = end;
    while i > 0 && lines[i - 1].trim().is_empty() {
        i -= 1;
    }
    let mut names = Vec::new();
    while i > 0 && lines[i - 1].starts_with("    ") {
        i -= 1;
        names.push(lines[i].trim().to_string());
    }
    if i == 0 || lines[i - 1] != "failures:" {
        return Vec::new();
    }
    names.reverse();
    names
}

/// The failed count in a `test result:` summary (`FAILED. 2 passed; 1 failed; …`).
fn failed_count(summary: &str) -> Option<usize> {
    summary.split(';').find_map(|part| part.trim().strip_suffix(" failed")?.parse().ok())
}

/// The tests that passed, from pretty output's `test <name> ... ok` lines above the first
/// `failures:` section, so captured output is never read. A pass whose line a test's own
/// output split (`--nocapture`) is missed, which can only hide a fix, never a failure.
fn passes(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .take_while(|line| *line != "failures:")
        .filter_map(|line| {
            let name = line.strip_prefix("test ")?.strip_suffix(" ... ok")?;
            let name = name.strip_suffix(" - should panic").unwrap_or(name);
            (!name.contains(" ... ")).then(|| name.to_string())
        })
        .collect()
}

/// nextest's binary id for a test target of `package`.
fn binary_id(package: &str, kind: &str, name: &str) -> String {
    match kind {
        "lib" | "rlib" | "proc-macro" | "cdylib" | "staticlib" | "dylib" => package.to_string(),
        "test" => format!("{package}::{name}"),
        other => format!("{package}::{other}/{name}"),
    }
}

/// The package name in a cargo package id: `path+file:///…/crates/engine#solidcraft-engine@0.45.0`,
/// or `path+file:///…/solidcraft-cli#0.45.0` where the folder has the package's name.
fn package_name(package_id: &str) -> String {
    let (url, fragment) = package_id.split_once('#').unwrap_or((package_id, ""));
    match fragment.split_once('@') {
        Some((name, _)) => name.to_string(),
        None => url.rsplit('/').next().unwrap_or("").to_string(),
    }
}

/// `cargo test --workspace --profile ci --no-run`, and the executables it built.
fn build(cargo_args: &[&str]) -> Result<Vec<TestBin>, String> {
    let mut c = cargo();
    c.args(["test", "--workspace", "--profile", "ci", "--no-run", "--message-format=json-render-diagnostics"]).args(cargo_args);
    eprintln!("$ cargo test --workspace --profile ci --no-run");
    let out = c.stderr(Stdio::inherit()).output().map_err(|e| format!("cargo test --no-run: failed to spawn: {e}"))?;
    if !out.status.success() {
        return Err(format!("cargo test --no-run: exited with {}", out.status));
    }
    let mut bins: Vec<TestBin> = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Ok(m) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let Some(exe) = m["executable"].as_str().filter(|_| m["reason"] == "compiler-artifact" && m["profile"]["test"] == true) else {
            continue;
        };
        if bins.iter().any(|b| b.exe == exe) {
            continue;
        }
        let manifest = std::path::Path::new(m["manifest_path"].as_str().unwrap_or_default()).to_path_buf();
        let dir = manifest.parent().map(|d| d.to_path_buf()).unwrap_or_else(root);
        let pkg = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let kind = m["target"]["kind"][0].as_str().unwrap_or("");
        let name = m["target"]["name"].as_str().unwrap_or("");
        let label = format!("{pkg} {kind} {name}");
        let id = binary_id(&package_name(m["package_id"].as_str().unwrap_or_default()), kind, name);
        bins.push(TestBin { label, id, exe: exe.to_string(), dir: dir.to_string_lossy().into_owned() });
    }
    if bins.is_empty() {
        return Err("cargo test --no-run built no test executables".into());
    }
    Ok(bins)
}

/// The doc tests (`cargo test --doc`), to run as a side job.
pub fn doc_tests(cargo_args: &[&str], test_args: &[&str]) -> (String, Command) {
    let mut c = cargo();
    c.args(["test", "--workspace", "--profile", "ci", "--doc"]).args(cargo_args).arg("--").args(test_args);
    ("doc tests".into(), c)
}

#[cfg(test)]
mod tests {
    use super::{
        Allowed, GPU_PATH, TEST_STACK, TestBin, binary_command, binary_id, budget_env, default_binary_jobs, failed_count, failures, gpu_path_split,
        grade, graded_args, job_limit, memory_capped_test_threads, package_name, parse_meminfo_total_kib, passes, run_bounded, stack_env,
        thread_split,
    };
    use std::ffi::OsStr;
    use std::path::Path;
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn job_limit_is_opt_in_and_rejects_invalid_values() {
        assert_eq!(job_limit(None).unwrap(), None);
        for value in [1, 2, usize::MAX] {
            assert_eq!(job_limit(Some(OsStr::new(&value.to_string()))).unwrap(), Some(value));
        }
        for value in ["", "0", "-1", "two", "1.5", " 2", "2 ", "184467440737095516150"] {
            assert!(job_limit(Some(OsStr::new(value))).is_err(), "{value:?}");
        }
    }

    #[test]
    fn bounded_workers_run_every_job_after_failure_with_budgets_one_and_two() {
        for budget in [1, 2] {
            let active = AtomicUsize::new(0);
            let peak = AtomicUsize::new(0);
            let first_wave = Barrier::new(budget);
            let mut results = Vec::new();
            run_bounded(
                (0..8).collect(),
                budget,
                |id, tx| {
                    let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(now, Ordering::SeqCst);
                    if id < budget {
                        first_wave.wait();
                    }
                    active.fetch_sub(1, Ordering::SeqCst);
                    let outcome = if id == 0 { Err("deliberate first-job failure") } else { Ok(()) };
                    tx.send((id, outcome)).unwrap();
                },
                |result| results.push(result),
            );
            assert_eq!(peak.load(Ordering::SeqCst), budget);
            assert_eq!(active.load(Ordering::SeqCst), 0);
            results.sort_by_key(|(id, _)| *id);
            assert_eq!(results.iter().map(|(id, _)| *id).collect::<Vec<_>>(), (0..8).collect::<Vec<_>>());
            assert_eq!(results.iter().filter(|(_, result)| result.is_err()).count(), 1);
            assert_eq!(results[0].1, Err("deliberate first-job failure"));
        }
    }

    #[test]
    fn side_batch_keeps_order_and_failure_does_not_skip_docs_or_binaries() {
        for budget in [1, 2] {
            let batches = vec![
                vec![("wasm", Err("deliberate wasm failure")), ("doc tests", Ok("passed"))],
                vec![("test one", Ok("passed"))],
                vec![("test two", Ok("passed"))],
            ];
            let mut results = Vec::new();
            run_bounded(
                batches,
                budget,
                |batch, tx| {
                    for result in batch {
                        tx.send(result).unwrap();
                    }
                },
                |result| results.push(result),
            );
            assert_eq!(results.len(), 4);
            assert!(results.iter().position(|(label, _)| *label == "wasm") < results.iter().position(|(label, _)| *label == "doc tests"));
            results.sort_by_key(|(label, _)| *label);
            assert_eq!(
                results,
                vec![("doc tests", Ok("passed")), ("test one", Ok("passed")), ("test two", Ok("passed")), ("wasm", Err("deliberate wasm failure"))]
            );
        }
    }

    #[test]
    fn empty_queue_and_excess_budget_do_not_invent_jobs() {
        let mut results = Vec::new();
        run_bounded(Vec::<usize>::new(), 2, |id, tx| tx.send(id).unwrap(), |id| results.push(id));
        assert!(results.is_empty());
        run_bounded(vec![7], usize::MAX, |id, tx| tx.send(id).unwrap(), |id| results.push(id));
        assert_eq!(results, [7]);
    }

    #[test]
    fn thread_split_shares_the_cpus_between_the_binaries_in_flight() {
        assert_eq!(thread_split(None, 32), None);
        assert_eq!(thread_split(Some(1), 32), Some(32));
        assert_eq!(thread_split(Some(4), 32), Some(8));
        assert_eq!(thread_split(Some(8), 32), Some(4));
        assert_eq!(thread_split(Some(32), 32), Some(1));
        // More binaries than cores still gives each one a worker, and one core is never zero.
        assert_eq!(thread_split(Some(64), 32), Some(1));
        assert_eq!(thread_split(Some(4), 1), Some(1));
        assert_eq!(thread_split(Some(4), 0), Some(1));
        assert_eq!(thread_split(Some(0), 8), Some(8));
    }

    #[test]
    fn test_threads_get_a_larger_stack_unless_the_caller_chose_one() {
        assert_eq!(stack_env(None), Some(TEST_STACK));
        assert_eq!(stack_env(Some(OsStr::new("65536"))), None);
        if std::env::var_os("RUST_MIN_STACK").is_none() {
            let bin = TestBin { label: "pkg test t".into(), id: "pkg::t".into(), exe: "true".into(), dir: ".".into() };
            let c = binary_command(&bin, &[], None);
            let stack = c.get_envs().find(|(k, _)| *k == OsStr::new("RUST_MIN_STACK")).and_then(|(_, v)| v);
            assert_eq!(stack, Some(OsStr::new(TEST_STACK)));
        }
    }

    #[test]
    fn budget_env_leaves_an_explicit_caller_override_alone() {
        // PATH is set in every test process, so it stands in for a caller-set override.
        assert!(std::env::var_os("PATH").is_some());
        assert_eq!(budget_env("PATH", Some(4)), None);
        assert_eq!(budget_env("PATH", None), None);
        assert_eq!(budget_env("SOLIDCRAFT_BUDGET_ENV_PROBE", Some(4)).as_deref(), Some("4"));
        assert_eq!(budget_env("SOLIDCRAFT_BUDGET_ENV_PROBE", None), None);
    }

    #[test]
    fn binary_command_bounds_threads_and_matrix_workers_only_under_a_budget() {
        let bin = TestBin { label: "pkg test t".into(), id: "pkg::t".into(), exe: "true".into(), dir: ".".into() };
        let env_of = |c: &std::process::Command, name: &str| {
            c.get_envs().find(|(k, _)| *k == OsStr::new(name)).and_then(|(_, v)| v).map(|v| v.to_string_lossy().into_owned())
        };
        for name in ["RUST_TEST_THREADS", "ACTION_MATRIX_JOBS"] {
            assert_eq!(env_of(&binary_command(&bin, &["--exact", "x"], None), name), None, "{name} unset without a budget");
            if std::env::var_os(name).is_none() {
                assert_eq!(env_of(&binary_command(&bin, &["--exact", "x"], Some(6)), name).as_deref(), Some("6"), "{name} follows the budget");
            }
        }
        let c = binary_command(&bin, &["--exact", "x"], None);
        assert_eq!(c.get_current_dir(), Some(Path::new(".")));
        assert_eq!(env_of(&c, "CARGO_MANIFEST_DIR").as_deref(), Some("."));
        assert_eq!(c.get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>(), ["--exact", "x"]);
    }

    #[test]
    fn gpu_path_tests_run_one_at_a_time_apart_from_the_rest_of_their_binary() {
        let (rest, alone) = gpu_path_split("solidcraft-gpu", &[], false).unwrap();
        assert_eq!(rest, ["--skip", "path::"]);
        assert_eq!(alone, ["path::", "--test-threads", "1"]);
        let (rest, alone) = gpu_path_split("solidcraft-ui-egui", &["--nocapture"], false).unwrap();
        let test = "render_workspace::tests::progressive_image_controls_route_to_the_registered_host";
        assert_eq!(rest, ["--exact", "--skip", test]);
        assert_eq!(alone, ["--exact", test, "--test-threads", "1"]);
        assert_eq!(gpu_path_split("solidcraft-engine", &[], false), None);
        assert_eq!(gpu_path_split("solidcraft-gpu::depth", &[], false), None, "only the library holds the path tests");
        for caller in [&["path::tracer"][..], &["--exact", "x"], &["--test-threads", "4"], &["--skip", "slow"]] {
            assert_eq!(gpu_path_split("solidcraft-gpu", caller, false), None, "{caller:?} chose tests or threads");
        }
        assert_eq!(gpu_path_split("solidcraft-gpu", &[], true), None, "RUST_TEST_THREADS chose the threads");
    }

    #[test]
    fn gpu_path_matches_the_nextest_group() {
        let config = std::fs::read_to_string(crate::root().join(".config/nextest.toml")).unwrap();
        let group = config.split("[[profile.ci.overrides]]").find(|o| o.contains("test-group = \"gpu-path\"")).unwrap();
        let filter = group.split("filter = \"\"\"").nth(1).and_then(|f| f.split("\"\"\"").next()).unwrap();
        let mut terms: Vec<String> = filter.split('|').map(|t| t.split_whitespace().collect::<String>()).collect();
        let mut expected: Vec<String> = GPU_PATH
            .iter()
            .map(|(bin, test, exact)| {
                let test = if *exact { format!("={test}") } else { format!("/^{test}/") };
                format!("(package(={bin})&test({test}))")
            })
            .collect();
        terms.sort();
        expected.sort();
        assert_eq!(terms, expected, "GPU_PATH and the gpu-path group in .config/nextest.toml must name the same tests");
    }

    fn allowed() -> Allowed {
        Allowed { known: vec!["pkg::a::known".into()], quarantined: vec!["pkg::a::flaky".into()] }
    }

    #[test]
    fn binary_ids_match_nextest() {
        assert_eq!(binary_id("solidcraft-kernel", "lib", "solidcraft_kernel"), "solidcraft-kernel");
        assert_eq!(binary_id("solidcraft-cli", "test", "naming_corpus"), "solidcraft-cli::naming_corpus");
        assert_eq!(binary_id("solidcraft", "bin", "solidcraft"), "solidcraft::bin/solidcraft");
        assert_eq!(package_name("path+file:///w/crates/engine#solidcraft-engine@0.45.0"), "solidcraft-engine");
        assert_eq!(package_name("path+file:///w/apps/solidcraft-cli#0.45.0"), "solidcraft-cli");
    }

    /// libtest's pretty output for `results`, (name, passed), with each failure's captured
    /// output and the closing list, as Rust 1.99 prints it.
    fn pretty(results: &[(&str, bool)]) -> String {
        let mut out = format!("\nrunning {} tests\n", results.len());
        for (name, ok) in results {
            out += &format!("test {name} ... {}\n", if *ok { "ok" } else { "FAILED" });
        }
        let failed: Vec<&str> = results.iter().filter(|(_, ok)| !ok).map(|(n, _)| *n).collect();
        if !failed.is_empty() {
            out += "\nfailures:\n\n";
            for name in &failed {
                out += &format!("---- {name} stdout ----\n\nthread '{name}' panicked at t.rs:1:1:\nboom\n\n");
            }
            out += "\nfailures:\n";
            for name in &failed {
                out += &format!("    {name}\n");
            }
        }
        let verdict = if failed.is_empty() { "ok" } else { "FAILED" };
        out + &format!(
            "\ntest result: {verdict}. {} passed; {} failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n\n",
            results.len() - failed.len(),
            failed.len()
        )
    }

    #[test]
    fn libtest_output_gives_failures_and_passes() {
        let out = pretty(&[("a::x", true), ("a::y - should panic", true), ("a::z", false)]);
        assert_eq!(failures(&out), ["a::z"]);
        assert_eq!(passes(&out), ["a::x", "a::y"]);
        assert_eq!(failed_count("FAILED. 2 passed; 1 failed; 0 ignored"), Some(1));
        assert_eq!(failures("running 1 test\ntest a::x ... ok\n\ntest result: ok. 1 passed; 0 failed\n"), Vec::<String>::new());
    }

    #[test]
    fn listed_failures_pass_the_gate_and_others_do_not() {
        let both = pretty(&[("a::ok", true), ("a::known", false), ("a::flaky", false)]);
        assert_eq!(
            grade("pkg", false, &both, &allowed()).unwrap(),
            "FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s; 1 known failing, 1 quarantined failed"
        );
        let new = pretty(&[("a::known", false), ("a::new", false)]);
        assert!(grade("pkg", false, &new, &allowed()).unwrap_err().contains("REGRESSION, failed and not on the known-failing list: pkg::a::new"));
        // The same names in another binary are not listed.
        assert!(grade("other", false, &both, &allowed()).is_err());
    }

    /// `--nocapture --test-threads=1`, as Rust 1.99 prints it: a test's output lands between its
    /// name and its result, so only the closing list names every failure.
    #[test]
    fn a_failure_hidden_by_its_own_output_is_still_graded() {
        let out = "\nrunning 3 tests\ntest a::known ... FAILED\ntest a::new ... \nthread 'a::new' panicked at t.rs:2:47:\nboom\nhalf a lineFAILED\n\
                   test a::ok ... ok\n\nfailures:\n\nfailures:\n    a::known\n    a::new\n\n\
                   test result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
        assert!(grade("pkg", false, out, &allowed()).unwrap_err().contains("REGRESSION, failed and not on the known-failing list: pkg::a::new"));
    }

    /// A failing test whose captured output looks like a result line invents no failure.
    #[test]
    fn captured_output_is_not_read_as_results() {
        let out = pretty(&[("a::known", false)]).replace("boom\n", "boom\ntest a::other ... FAILED\ntest a::known ... ok\n");
        assert_eq!(
            grade("pkg", false, &out, &allowed()).unwrap(),
            "FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s; 1 known failing"
        );
    }

    #[test]
    fn a_failures_list_that_disagrees_with_the_count_fails_the_gate() {
        let out = pretty(&[("a::known", false)]).replace("1 failed", "2 failed");
        assert!(grade("pkg", false, &out, &allowed()).unwrap_err().contains("libtest counted 2 failed but its failures list names 1"));
    }

    /// `-q` prints dots for passes, so the grader asks for pretty output unless a format was chosen.
    #[test]
    fn graded_binaries_get_pretty_output() {
        assert_eq!(graded_args(&["-q"]), ["-q", "--format", "pretty"]);
        assert_eq!(graded_args(&["--format", "terse"]), ["--format", "terse"]);
        assert_eq!(graded_args(&["--format=json"]), ["--format=json"]);
    }

    #[test]
    fn a_known_failure_that_passes_must_leave_the_list() {
        let out = pretty(&[("a::known", true), ("a::flaky", true)]);
        let err = grade("pkg", true, &out, &allowed()).unwrap_err();
        assert!(err.contains("FIXED, remove it from tests/KNOWN_FAILING_TESTS: pkg::a::known"), "{err}");
        assert!(!err.contains("flaky"), "a quarantined test that passes is not an error: {err}");
    }

    #[test]
    fn a_crash_fails_even_when_every_failed_test_is_listed() {
        assert!(grade("pkg", false, "test a::known ... FAILED\n", &allowed()).unwrap_err().contains("crash"));
        assert!(grade("pkg", false, "running 3 tests\n", &allowed()).unwrap_err().contains("crash"));
        assert_eq!(
            grade("pkg", true, &pretty(&[("a::ok", true)]), &allowed()).unwrap(),
            "ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s"
        );
    }

    #[test]
    fn memory_aware_concurrency_bounds_low_ram_hosts_without_starving_large_ones() {
        assert_eq!(parse_meminfo_total_kib("MemTotal:       16384000 kB\nMemFree: 100 kB\n"), Some(16_384_000));
        assert_eq!(parse_meminfo_total_kib("MemFree: 100 kB\n"), None);
        assert_eq!(memory_capped_test_threads(16, Some(16)), 8);
        assert_eq!(memory_capped_test_threads(16, Some(32)), 16);
        assert_eq!(memory_capped_test_threads(4, Some(16)), 4);
        assert_eq!(memory_capped_test_threads(8, Some(1)), 1);
        assert_eq!(memory_capped_test_threads(16, None), 16);
        assert_eq!(default_binary_jobs(60, 16, Some(16)), 4);
        assert_eq!(default_binary_jobs(60, 16, Some(32)), 8);
        assert_eq!(default_binary_jobs(60, 4, Some(16)), 4);
        assert_eq!(default_binary_jobs(2, 16, Some(32)), 2);
        assert_eq!(default_binary_jobs(60, 8, None), 8);
    }

    #[test]
    fn the_real_lists_parse() {
        let allowed = Allowed::read(&crate::root()).unwrap();
        assert!(allowed.known.iter().chain(&allowed.quarantined).all(|t| t.contains("::")));
    }
}
