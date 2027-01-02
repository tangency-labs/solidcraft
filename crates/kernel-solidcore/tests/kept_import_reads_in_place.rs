//! A kept STEP import is decoded from its entry's bytes where they are: reading it back does not
//! copy the record or the B-reps out of the entry first.
//!
//! The heap is counted with dhat around the warm read (the store hands over the entry without
//! allocating) and around a decode of the same B-reps straight from the entry; what the warm read
//! allocates beyond that decode is the record's parse and the import's own parts, and no longer a
//! second copy of the B-reps.
//!
//! The list of what a STEP file draws is counted the same way: it keeps no copy of the drawings'
//! points.

extern crate solidcraft_kernel_solidcore as solidcraft_kernel;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use solidcore_record::Vec3;
use solidcraft_kernel::{
    Body, BoolOp, ImportStore, boolean, box_solid, cylinder, decode_native_body, encode_native_body, step_export, step_import, wait_for_kept_imports,
    with_import_store,
};

#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

/// One dhat profiler at a time in this binary.
static PROFILING: Mutex<()> = Mutex::new(());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A store of one entry: the bytes written, and the bytes the next read takes (moved out, so the
/// read itself allocates nothing).
#[derive(Default)]
struct OneEntry {
    written: Mutex<Option<(String, Vec<u8>)>>,
    next_read: Mutex<Option<Vec<u8>>>,
    hits: AtomicUsize,
}

impl ImportStore for OneEntry {
    fn identity(&self) -> &str {
        "kept-import-reads-in-place"
    }

    fn read(&self, key: &str) -> Option<Vec<u8>> {
        if lock(&self.written).as_ref().map(|(k, _)| k.as_str()) != Some(key) {
            return None;
        }
        self.hits.fetch_add(1, Ordering::Relaxed);
        lock(&self.next_read).take()
    }

    fn write(&self, key: &str, bytes: &[u8]) {
        *lock(&self.written) = Some((key.to_owned(), bytes.to_vec()));
    }
}

/// `n` separate blocks, each with a round hole of its own size.
fn blocks_with_holes(n: u32) -> String {
    let _one = lock(&PROFILING);
    let bodies: Vec<Body> = (0..n)
        .map(|i| {
            let x = 40.0 * f64::from(i);
            let block = box_solid(Vec3::new(x, 0.0, 0.0), Vec3::new(x + 30.0, 20.0, 10.0)).unwrap();
            let hole = cylinder(Vec3::new(x + 10.0, 10.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0 + f64::from(i % 7) / 4.0, 12.0).unwrap();
            boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap()
        })
        .collect();
    step_export(&bodies.iter().collect::<Vec<_>>(), "kept").unwrap()
}

/// The B-reps of a kept entry, where they are in it: the magic, the record's length and the
/// record (JSON), then the bodies', the healed parts' and the shared parts' B-reps.
fn breps_of(entry: &[u8]) -> (usize, Vec<&[u8]>) {
    let len = usize::try_from(u64::from_le_bytes(entry[8..16].try_into().unwrap())).unwrap();
    let record: serde_json::Value = serde_json::from_slice(&entry[16..16 + len]).unwrap();
    let lengths = |key: &str, field: Option<&str>| -> Vec<usize> {
        let items = record.pointer(key).and_then(|v| v.as_array()).cloned().unwrap_or_default();
        items.iter().map(|v| usize::try_from(field.map_or(v, |f| &v[f]).as_u64().unwrap()).unwrap()).collect()
    };
    let mut sizes = lengths("/bodies", Some("bytes"));
    sizes.extend(lengths("/check/healed", Some("bytes")));
    sizes.extend(lengths("/shares", None));
    let mut rest = &entry[16 + len..];
    let breps = sizes
        .into_iter()
        .map(|n| {
            let (head, tail) = rest.split_at(n);
            rest = tail;
            head
        })
        .collect();
    assert!(rest.is_empty(), "the entry ends with its last B-rep");
    (len, breps)
}

/// What reading a kept import back allocated, against a decode of its B-reps alone.
struct WarmRead {
    bodies: usize,
    entry_bytes: usize,
    record_bytes: usize,
    brep_bytes: usize,
    /// The warm `step_import`: bytes allocated in all, blocks, and the peak of the bytes held.
    read_bytes: u64,
    read_blocks: u64,
    read_peak: usize,
    /// Each B-rep decoded straight from the entry.
    decode_bytes: u64,
    decode_peak: usize,
    /// The fastest of a few warm reads, without counting.
    read_ms: f64,
}

impl WarmRead {
    /// What the warm read allocated beyond decoding the B-reps.
    fn beyond_decode(&self) -> u64 {
        self.read_bytes.saturating_sub(self.decode_bytes)
    }
}

/// `text` read and kept, then read back from the store: its bodies the same to the bit.
fn warm_read(text: &str, timed: usize) -> WarmRead {
    let _one = lock(&PROFILING);
    let store = Arc::new(OneEntry::default());
    let as_store: Arc<dyn ImportStore> = store.clone();
    let read = with_import_store(as_store.clone(), || step_import(text)).unwrap();
    wait_for_kept_imports();
    let entry = lock(&store.written).as_ref().map(|(_, bytes)| bytes.clone()).expect("the import was kept");
    let (record_bytes, breps) = breps_of(&entry);
    let brep_bytes = breps.iter().map(|b| b.len()).sum();

    let (decode, decoded) = {
        let _profiler = dhat::Profiler::builder().testing().build();
        let decoded: Vec<Body> = breps.iter().map(|b| decode_native_body(b).unwrap()).collect();
        (dhat::HeapStats::get(), decoded)
    };
    drop(decoded);

    *lock(&store.next_read) = Some(entry.clone());
    let (warm, back) = {
        let _profiler = dhat::Profiler::builder().testing().build();
        let back = with_import_store(as_store.clone(), || step_import(text)).unwrap();
        (dhat::HeapStats::get(), back)
    };
    assert_eq!(store.hits.load(Ordering::Relaxed), 1, "the second read is the kept import");
    assert!(lock(&store.next_read).is_none(), "the kept bytes were taken");
    assert_eq!(back.bodies.len(), read.bodies.len());
    for (a, b) in back.bodies.iter().zip(&read.bodies) {
        assert_eq!(encode_native_body(&a.body).unwrap(), encode_native_body(&b.body).unwrap(), "the same body to the bit");
        assert_eq!(a.body.cached_measure_bits(), b.body.cached_measure_bits(), "the same measures");
    }
    drop(back);

    let mut read_ms = f64::INFINITY;
    for _ in 0..timed {
        *lock(&store.next_read) = Some(entry.clone());
        let start = Instant::now();
        let again = with_import_store(as_store.clone(), || step_import(text)).unwrap();
        read_ms = read_ms.min(start.elapsed().as_secs_f64() * 1e3);
        drop(again);
    }
    WarmRead {
        bodies: read.bodies.len(),
        entry_bytes: entry.len(),
        record_bytes,
        brep_bytes,
        read_bytes: warm.total_bytes,
        read_blocks: warm.total_blocks,
        read_peak: warm.max_bytes,
        decode_bytes: decode.total_bytes,
        decode_peak: decode.max_bytes,
        read_ms,
    }
}

/// Reading a kept import back allocates less beyond its B-reps' decode than one copy of those
/// B-reps: they are decoded where they are in the entry, not copied out of it first.
#[test]
fn a_kept_import_is_decoded_where_its_bytes_are() {
    let r = warm_read(&blocks_with_holes(6), 0);
    assert_eq!(r.bodies, 6);
    assert!(
        r.beyond_decode() < r.brep_bytes as u64,
        "the warm read allocated {} bytes beyond decoding {} bytes of B-reps (record {} bytes)",
        r.beyond_decode(),
        r.brep_bytes,
        r.record_bytes
    );
}

/// A STEP file with `n` annotations, each drawn with a line, a row of triangles and a polyline
/// through 1,000 points: 3,000 points each.
fn drawn_annotations(n: usize) -> String {
    let points: Vec<String> = (0..1000).map(|i| format!("({i}.,{}.,0.)", i % 2)).collect();
    let row: Vec<String> = (1..=1000).map(|i| i.to_string()).collect();
    let ids: Vec<String> = (0..1000).map(|i| format!("#{}", 5000 + i)).collect();
    let (list, row, ids) = (points.join(","), row.join(","), ids.join(","));
    let mut data = format!(
        "#1=COORDINATES_LIST('',1000,({list}));\n#2=TESSELLATED_CURVE_SET('',#1,(({row})));\n\
         #3=COMPLEX_TRIANGULATED_SURFACE_SET('',#1,1000,(),(),(({row})),());\n#4=POLYLINE('',({ids}));\n\
         #5=TESSELLATED_GEOMETRIC_SET('',(#2,#3,#4));\n#6=TESSELLATED_ANNOTATION_OCCURRENCE('',(),#5);\n"
    );
    data.extend(points.iter().zip(5000..).map(|(p, id)| format!("#{id}=CARTESIAN_POINT('',{p});\n")));
    data.extend((0..n).map(|i| format!("#{}=DRAUGHTING_CALLOUT('Note.{i}',(#6));\n", 100 + i)));
    format!("ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n")
}

/// Listing what a file draws allocates less than a quarter of the drawings' points: it goes through
/// them for the counts and the boxes and builds no lines and no triangles, which nobody may show.
#[test]
fn the_list_of_drawings_is_read_without_their_lines() {
    let _one = lock(&PROFILING);
    let ex = solidcore_step::p21::parse(&drawn_annotations(40)).unwrap();
    let (heap, read) = {
        let _profiler = dhat::Profiler::builder().testing().build();
        let read = solidcore_step::drawing::read(&ex);
        (dhat::HeapStats::get(), read)
    };
    assert_eq!(read.not_read, [""; 0]);
    let drawn: Vec<_> = read.drawings.iter().filter_map(|d| d.drawn.as_ref()).collect();
    assert_eq!(drawn.len(), 40);
    for d in &drawn {
        assert_eq!((d.points, d.lines, d.circles, d.triangles), (3000, 2, 0, 998));
        assert_eq!((d.min, d.max), ([0.0; 3], [999.0, 1.0, 0.0]));
    }
    let points = 40 * 3000 * size_of::<Vec3>() as u64;
    assert!(heap.total_bytes < points / 4, "the list allocated {} bytes for drawings with {points} bytes of points", heap.total_bytes);
}

/// Manual measurement: what reading back a kept import of 48 blocks allocates.
/// `cargo test -p solidcraft-kernel-solidcore --test kept_import_reads_in_place -- kept_import_read_memory --ignored --nocapture`
#[test]
#[ignore = "manual measurement"]
fn kept_import_read_memory() {
    let r = warm_read(&blocks_with_holes(48), 5);
    println!(
        "KEPT_IMPORT_READ bodies={} entry_bytes={} record_bytes={} brep_bytes={} read_alloc_bytes={} read_blocks={} read_peak_bytes={} decode_alloc_bytes={} decode_peak_bytes={} beyond_decode_bytes={} read_ms={:.2}",
        r.bodies,
        r.entry_bytes,
        r.record_bytes,
        r.brep_bytes,
        r.read_bytes,
        r.read_blocks,
        r.read_peak,
        r.decode_bytes,
        r.decode_peak,
        r.beyond_decode(),
        r.read_ms
    );
}
