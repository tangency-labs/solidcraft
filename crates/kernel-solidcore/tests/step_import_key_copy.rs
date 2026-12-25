//! The cache keys of a STEP import are taken from the text with the header's time stamps pinned.
//! A file whose stamp moved finds the import already read, in memory and in the import store,
//! under the same keys. `step_import_peak_memory` (ignored) measures how far a read raises this
//! process's peak memory past the text itself.

extern crate solidcraft_kernel_solidcore as solidcraft_kernel;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use solidcore_record::Vec3;
use solidcraft_kernel::{
    ExportBody, ImportStore, StepHeader, StepReading, box_solid, step_export_bodies, step_import, step_import_shared_with_workers,
};

/// A box exported with `time_stamp` in its header, then `pad` bytes of unreferenced points in
/// its data section: a large file with one solid to convert.
fn step_text(time_stamp: &str, pad: usize) -> String {
    let bx = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 5.0)).unwrap();
    let header = StepHeader {
        file_name: "padded.step".into(),
        part_number: String::new(),
        revision: String::new(),
        time_stamp: time_stamp.into(),
        author: "a".into(),
        organization: "o".into(),
        description: "d".into(),
        ..Default::default()
    };
    let exported = step_export_bodies(&[ExportBody { name: "Box".into(), body: &bx, color: None }], &header).unwrap();
    let end = exported.rfind("ENDSEC;").unwrap();
    let mut text = String::with_capacity(exported.len() + pad + 64);
    text.push_str(&exported[..end]);
    let mut id = 10_000_000u64;
    while text.len() < end + pad {
        text.push_str(&format!("#{id}=CARTESIAN_POINT('',({}.,{}.,0.));\n", id % 1000, id % 977));
        id += 1;
    }
    text.push_str(&exported[end..]);
    // The stamp is pinned on a copy of the same length: there is something to pin.
    let pinned = solidcraft_geom::step_text::normalize_header_timestamps(text.as_bytes());
    assert!(matches!(pinned, std::borrow::Cow::Owned(_)), "no time stamp to pin");
    assert_eq!(pinned.len(), text.len());
    text
}

/// An import store in memory that notes each key read.
#[derive(Default)]
struct Recording {
    entries: Mutex<HashMap<String, Vec<u8>>>,
    reads: Mutex<Vec<String>>,
}

impl ImportStore for Recording {
    fn identity(&self) -> &str {
        "recording"
    }

    fn read(&self, key: &str) -> Option<Vec<u8>> {
        self.reads.lock().unwrap().push(key.to_string());
        self.entries.lock().unwrap().get(key).cloned()
    }

    fn write(&self, key: &str, bytes: &[u8]) {
        self.entries.lock().unwrap().insert(key.to_string(), bytes.to_vec());
    }
}

#[test]
fn a_moved_header_time_stamp_reads_the_same_cached_import() {
    // Over the size kept after its last user, so a dropped import leaves the memory cache.
    let first = step_text("2026-01-02T03:04:05", 2 << 20);
    let second = step_text("2026-06-07T08:09:10", 2 << 20);
    let store = Arc::new(Recording::default());
    let (a, b, c) = solidcraft_kernel::with_import_store(store.clone(), || {
        let a = step_import_shared_with_workers(&first, 1).unwrap();
        // In memory: the import read for the first text, under the second text's stamp.
        let mut reading = StepReading::new(&second).unwrap();
        assert!(!reading.step(), "the second text was read again");
        let b = reading.finish_shared().unwrap();
        let summary = |imp: &solidcraft_kernel::StepImport| (imp.bodies.len(), imp.warnings.clone(), imp.time_stamp.clone(), imp.file_name.clone());
        let (a_summary, b_summary) = (summary(&a), summary(&b));
        // The check ends before the import is let go, so the read is kept.
        a.report.checks.wait();
        drop((a, b));
        solidcraft_kernel::wait_for_kept_imports();
        // In the store, once the memory cache let it go: found under the same key.
        let c = step_import_shared_with_workers(&second, 1).unwrap();
        (a_summary, b_summary, summary(&c))
    });
    assert_eq!(a.2, "2026-01-02T03:04:05");
    assert_eq!(b.2, "2026-06-07T08:09:10");
    assert_eq!(c.2, "2026-06-07T08:09:10");
    assert_eq!((a.0, &a.1, &a.3), (b.0, &b.1, &b.3));
    assert_eq!((a.0, &a.1, &a.3), (c.0, &c.1, &c.3));
    let reads = store.reads.lock().unwrap().clone();
    assert_eq!(reads.len(), 2, "{reads:?}");
    assert_eq!(reads[0], reads[1]);
    assert!(store.entries.lock().unwrap().contains_key(&reads[0]), "the first read was not kept");
    // The same as a read with no cache at all.
    let plain = step_import(&second).unwrap();
    assert_eq!((plain.bodies.len(), &plain.warnings, &plain.time_stamp, &plain.file_name), (c.0, &c.1, &c.2, &c.3));
}

/// A `Vm*:` field of `/proc/self/status`, in bytes; `None` where there is none (not Linux).
fn vm_bytes(field: &str) -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let kb: u64 = status.lines().find_map(|line| line.strip_prefix(field))?.trim().trim_end_matches("kB").trim().parse().ok()?;
    kb.checked_mul(1024)
}

#[test]
#[ignore = "measure: cargo test -p solidcraft-kernel-solidcore --test step_import_key_copy -- step_import_peak_memory --ignored --nocapture"]
fn step_import_peak_memory() {
    let text = step_text("2026-12-12T10:00:00", 40 << 20);
    let Some(before) = vm_bytes("VmHWM:") else {
        println!("STEP_IMPORT_PEAK unavailable=1");
        return;
    };
    let start = std::time::Instant::now();
    let imp = step_import_shared_with_workers(&text, 1).unwrap();
    let ms = start.elapsed().as_millis();
    let after = vm_bytes("VmHWM:").unwrap_or(before);
    assert_eq!(imp.bodies.len(), 1);
    let rise = after.saturating_sub(before);
    println!(
        "STEP_IMPORT_PEAK text_bytes={} peak_rise_bytes={rise} peak_rise_mb={} rise_over_text={:.2} import_ms={ms}",
        text.len(),
        rise >> 20,
        rise as f64 / text.len() as f64
    );
}
