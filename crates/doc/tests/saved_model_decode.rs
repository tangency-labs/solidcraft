//! What reading a saved model's states back allocates (`SavedModel::final_state`, as an open
//! that adopts the model does): each record is decoded where it is, not copied first.

use std::sync::{Arc, Mutex, PoisonError};

use cad_values::Vec2;
use serde_json::json;
use solidcraft_doc::{Document, FeatureKind, Model, ModelState, PlaneRef, SavedModel};
use solidcraft_sketch::Sketch;

#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

/// dhat counts one profiler at a time.
static PROFILER: Mutex<()> = Mutex::new(());

/// A design of one sketch of `lines` separate lines, and the model it saves.
fn line_sketch_model(lines: u32) -> SavedModel {
    let mut doc = Document::new("saved model decode");
    let mut sketch = Sketch::default();
    for i in 0..lines {
        let x = f64::from(i) * 3.0;
        sketch.add_line(Vec2::new(x, 0.0), Vec2::new(x + 1.0, 2.0), None, None, None).expect("add a line");
    }
    doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, None).expect("add the sketch");
    let mut model = Model::new();
    model.evaluate(&doc);
    model.saved(&doc).expect("a sketch allows a model cache")
}

/// The final state `saved` reads back, with the bytes and blocks allocated to read it.
fn decode(saved: &SavedModel) -> (Arc<ModelState>, u64, u64) {
    let _profiler = dhat::Profiler::builder().testing().build();
    let state = saved.final_state().expect("read the saved states");
    let stats = dhat::HeapStats::get();
    (state, stats.total_bytes, stats.total_blocks)
}

/// A field this build does not read costs nothing to read past: a record is not copied whole
/// before its fields are decoded. The states read back are the same.
#[test]
fn reading_saved_states_does_not_copy_their_records() {
    const PAD: usize = 1 << 20;
    let _one = PROFILER.lock().unwrap_or_else(PoisonError::into_inner);
    let saved = line_sketch_model(20);
    let mut padded = SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
    padded.records["sketches"][0]["report"]["unread"] = json!("x".repeat(PAD));
    let (plain, plain_bytes, _) = decode(&saved);
    let (read, padded_bytes, _) = decode(&padded);
    assert_eq!(format!("{:?}", plain.sketches), format!("{:?}", read.sketches));
    assert_eq!(plain.bodies.len(), read.bodies.len());
    assert!(
        padded_bytes < plain_bytes + (PAD / 2) as u64,
        "an unread field of {PAD} bytes made reading allocate {} more bytes ({plain_bytes} without it)",
        padded_bytes.saturating_sub(plain_bytes)
    );
}

/// Measure: what reading back the states of a 400-line sketch allocates.
#[test]
#[ignore = "measure: cargo test -p solidcraft-doc --test saved_model_decode -- measure_saved_states_decode --ignored --nocapture"]
fn measure_saved_states_decode() {
    let _one = PROFILER.lock().unwrap_or_else(PoisonError::into_inner);
    let saved = line_sketch_model(400);
    let start = std::time::Instant::now();
    let (state, bytes, blocks) = decode(&saved);
    let us = start.elapsed().as_micros();
    assert_eq!(state.sketches.len(), 1);
    println!("SAVED_STATES_DECODE lines=400 bytes={bytes} blocks={blocks} us={us}");
}
