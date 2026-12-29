//! Linked STEP workload. Run each measurement in a fresh process on the same
//! machine and record the build, worker count and cache state alongside it.
//!
//! - `generate DIR` creates a new directory (1.25 GiB plus the two parents).
//! - `tree PARENT` lists the paths without opening any part files.
//! - `select PARENT 0 256 9999` loads three occurrences of two definitions.
//! - `export PARENT NEW_DIR 0 256 9999` also saves the filtered delivery.
//! - `all PARENT` requests the whole tree under the same aggregate budget.
//! - `cancel PARENT` asks to stop after the first member block.
//!
//! Use assembly.step or missing.step as PARENT. Path numbers start at zero
//! and exclude the parent root. Time to first body includes its whole member.

#[cfg(not(target_arch = "wasm32"))]
#[path = "linked_step/fixture.rs"]
mod fixture;

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Write;
    use std::path::Path;
    use std::sync::{Arc, OnceLock};
    use std::time::Instant;

    use fixture::{MEMBER_BYTES, OCCURRENCES, PARTS};
    use solidcraft_io::step_links::{Geometry, Limits, inspect};
    use solidcraft_io::{limits, safe_write};
    use solidcraft_kernel::watch;

    #[derive(Default)]
    struct Timing {
        stop: bool,
        cancelled_at: OnceLock<Instant>,
        first: OnceLock<Instant>,
    }

    impl watch::Watch for Timing {
        fn cancelled(&self) -> bool {
            self.cancelled_at.get().is_some()
        }

        fn progress(&self, stage: &'static str, _: usize, _: usize) {
            match stage {
                "reading STEP member" if self.stop => {
                    self.cancelled_at.get_or_init(Instant::now);
                }
                "loaded STEP definition" => {
                    self.first.get_or_init(Instant::now);
                }
                _ => {}
            }
        }
    }

    let mut args = std::env::args().skip(1);
    let action = args.next().ok_or("expected generate, tree, select, export, all or cancel")?;
    let path = args.next().ok_or("expected a directory or parent STEP file")?;
    let mut out = std::io::stdout().lock();
    if action == "generate" {
        if args.next().is_some() {
            return Err("generate takes one new directory".into());
        }
        let root = Path::new(&path);
        std::fs::create_dir(root)?;
        let parts = root.join("parts");
        std::fs::create_dir(&parts)?;
        for i in 0..PARTS {
            let member = fixture::member(i, MEMBER_BYTES)?;
            safe_write::create_atomic(&parts.join(format!("pin-{i:03}.step")), &member)?;
        }
        for (name, missing) in [("assembly.step", None), ("missing.step", Some(15))] {
            let parent = fixture::parent(PARTS, OCCURRENCES, missing)?;
            safe_write::create_atomic(&root.join(name), parent.as_bytes())?;
        }
        return Ok(());
    }

    let folder = Path::new(&path).parent().and_then(Path::to_str).filter(|s| !s.is_empty()).unwrap_or(".");
    let started = Instant::now();
    let parent = limits::read(&path, limits::Kind::Step)?;
    // The full comparison opts into a larger job, never a larger file.
    let budget = Limits { bytes: PARTS * MEMBER_BYTES + parent.len(), ..Default::default() };
    let assembly = inspect(&parent, budget)?;
    let tree = started.elapsed();
    let paths: Vec<_> = assembly.paths().collect();
    let destination = if action == "export" { Some(args.next().ok_or("expected an output folder")?) } else { None };
    let rows = match action.as_str() {
        "tree" => {
            for (index, (row, instance)) in paths.iter().enumerate() {
                let revision = assembly.revision(instance.definition).unwrap_or_default();
                for doc in assembly.documents(instance.definition) {
                    writeln!(out, "{index}\trow {row}\tdefinition {}\t{revision:?}\t{:?}", instance.definition, doc.path)?;
                }
            }
            return Ok(());
        }
        "select" | "export" => {
            let mut rows = Vec::new();
            for index in args {
                rows.push(paths.get(index.parse::<usize>()?).ok_or("no such occurrence")?.0);
            }
            rows
        }
        "all" | "cancel" => {
            if args.next().is_some() {
                return Err("only select takes path numbers".into());
            }
            assembly.instances().iter().enumerate().filter_map(|(row, instance)| instance.parent.is_none().then_some(row)).collect()
        }
        _ => return Err("expected generate, tree, select, export, all or cancel".into()),
    };

    let timing = Arc::new(Timing { stop: action == "cancel", ..Default::default() });
    let result = watch::watching(timing.clone(), || assembly.load_branches(folder, &rows, None));
    let finished = Instant::now();
    if timing.stop {
        let cancelled = timing.cancelled_at.get().ok_or("no member block was read")?;
        if !matches!(result, Err(e) if e.to_string().contains("cancelled")) {
            return Err("expected a cancelled selection".into());
        }
        writeln!(out, "{}", serde_json::json!({"cancellation_us": finished.duration_since(*cancelled).as_micros()}))?;
        return Ok(());
    }
    let selection = result?;
    if let Some(directory) = destination {
        selection.save(Path::new(&directory))?;
    }
    let (mut loaded, mut missing, mut pending, mut unreadable) = (0usize, 0usize, 0usize, 0usize);
    for &(row, instance) in &paths {
        for doc in assembly.documents(instance.definition) {
            match selection.geometry(row, doc.entity).ok_or("missing document state")? {
                Geometry::Loaded(_) => loaded += 1,
                Geometry::Pending => pending += 1,
                Geometry::Missing => missing += 1,
                Geometry::Unreadable(_) => unreadable += 1,
            }
        }
    }
    // VmHWM is the process high-water mark on Linux. On other platforms
    // collect peak RSS externally and leave this field null.
    #[cfg(not(target_os = "linux"))]
    let peak_kib: Option<u64> = None;
    #[cfg(target_os = "linux")]
    let peak_kib = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| status.lines().find_map(|line| line.strip_prefix("VmHWM:")?.split_whitespace().next()?.parse::<u64>().ok()));
    let report = serde_json::json!({
        "tree_us": tree.as_micros(),
        "first_body_us": timing.first.get().map(|instant| instant.duration_since(started).as_micros()),
        "total_us": finished.duration_since(started).as_micros(),
        "peak_rss_kib": peak_kib,
        "occurrences": paths.len(),
        "loaded": loaded, "pending": pending, "missing": missing, "unreadable": unreadable,
        "usage": selection.usage(),
    });
    writeln!(out, "{report}")?;
    Ok(())
}
