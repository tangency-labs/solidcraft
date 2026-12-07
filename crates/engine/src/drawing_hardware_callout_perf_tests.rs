//! #28129: a drawing view's edit panel lists the press-in hardware holes of its view on every frame. On a flat
//! pattern view, [`holes`] read them from the whole flat pattern's reply, worked out again each time (its
//! outlines, cut-outs, bends, pockets, perforations and beads); it now reads the same list from the sheet
//! ([`crate::cmd::flat_hardware`]). The old [`holes`] is kept here, as it was, to check the new one against.
//!
//! Why the lists are the same: `flat_reply` refuses exactly when the sheet can't be read (no such sheet metal
//! body, or a flat that doesn't match it), as `flat_hardware` does, since the reply itself never fails without
//! the summary's outline fits. Its `hardware` is the shown sheet's `hardware_copies`, at the design's rigor,
//! serialised from plain fields (which can't fail), and only when there is one: each feature a `u64` and each
//! copy a `u32`, written as JSON integers that `as_u64` reads back as they were, so the old reader skipped none
//! and `u32::try_from` never fell back. That is the list `flat_hardware` takes from the same shown sheet, at
//! the same rigor, in the same order.

use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_doc::drawing::view::ViewKind;
use solidcraft_doc::ids;

use super::*;
use crate::drawing_scene::tests::{in_the_model, plate as sheet_plate};

/// [`holes`] as it was before #28129, kept as the reference: a flat pattern view's holes read from the whole
/// flat pattern's reply.
fn holes_before(s: &Session, d: &Drawing, view: u64) -> Vec<(u64, u32, String)> {
    let Ok(resolved) = d.resolve_view(view) else { return Vec::new() };
    let state = s.model.state();
    let style = style(s, d);
    let mut seen: Vec<(u64, u32)> = Vec::new();
    match resolved.flat {
        Some(of) => {
            let Ok(reply) = crate::cmd::flat_reply(s, Some(&of.body), "drawing.hardware_callout.add") else { return Vec::new() };
            let all = reply.get("hardware").and_then(|h| h.as_array()).into_iter().flatten();
            for h in all {
                let (Some(feature), Some(copy)) =
                    (h.get("feature").and_then(serde_json::Value::as_u64), h.get("copy").and_then(serde_json::Value::as_u64))
                else {
                    continue;
                };
                seen.push((feature, u32::try_from(copy).unwrap_or(u32::MAX)));
            }
        }
        None => {
            // A feature's holes are numbered in the sheet that has them first, as `hardware_callout::read` does.
            let mut done: Vec<u64> = Vec::new();
            for sheet in &state.surface_sheets {
                let own: Vec<(u64, u32)> = sheet.hardware_copies().into_iter().map(|(h, copy)| (h.feature, copy)).collect();
                let edges = sheet.hardware_edge_points();
                let fresh: Vec<u64> = own.iter().map(|(f, _)| *f).filter(|f| !done.contains(f)).collect();
                seen.extend(own.iter().zip(&edges).filter(|((f, _), e)| e.is_some() && fresh.contains(f)).map(|(h, _)| *h));
                done.extend(fresh);
            }
        }
    }
    seen.into_iter()
        .filter_map(|(feature, copy)| {
            let read = hardware_callout::read(&state.surface_sheets, &HardwareRef { feature, copy }).ok()?;
            Some((feature, copy, hardware_callout::text(&read, &style).ok()?.join(" ")))
        })
        .collect()
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// A flush nut with `thread` at `(x, y)` on the top of the plate (2 mm thick), a feature of its own: its id.
fn nut(s: &mut Session, thread: &str, x: f64, y: f64) -> u64 {
    let p = json!({"kind": "flush_nut", "thread": thread, "position": [x, y, 2]});
    in_the_model(s, "sheet.hardware", p)["feature"].as_u64().unwrap()
}

/// A flat pattern view of `s`'s plate and a front view of it folded, on the drawing's first sheet: their ids.
fn views(s: &mut Session) -> (u64, u64) {
    let p = json!({"sheet": "Sheet 1", "body": "Plate", "scale": "1:1", "position_mm": [200, 150]});
    let flat = ids::decode(run(s, "drawing.view.flat", p)["view"].as_str().unwrap()).unwrap();
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let p = json!({"sheet": sheet, "view": "front", "scale": "1:1", "position_mm": [100, 100]});
    let front = ids::decode(run(s, "drawing.view.base", p)["view"].as_str().unwrap()).unwrap();
    (flat, front)
}

/// What each of `views` lists, the same now as before #28129, checked: the lists.
fn same(s: &Session, views: &[u64], case: &str) -> Vec<Vec<(u64, u32, String)>> {
    let d = s.drawing("test").unwrap();
    views
        .iter()
        .map(|&view| {
            let (before, after) = (holes_before(s, d, view), holes(s, d, view));
            assert_eq!(after, before, "{case}: view {view}");
            after
        })
        .collect()
}

/// A fixed-seed xorshift, so a failing case is the same on every run.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// Where a nut can go on the plate: five across and two up, each far enough from the plate's edges, its
/// bend and the other places' holes for the largest nut here (M5 needs 8.8 mm from a hole's centre).
fn place(slot: u64) -> (f64, f64) {
    let x = 15.0 + 15.0 * (slot % 5) as f64;
    let y = if slot < 5 { 25.0 } else { 42.0 };
    (x, y)
}

/// Plates with one to four flush nuts of random threads at random places: the flat pattern view and the
/// folded front view list the same holes, in the same order, with the same text, before and after, in the
/// design's fast rigor and in its certified one.
#[test]
fn random_plates_list_the_same_holes() {
    let mut rng = Rng(0x2812_9000_5EED_0001);
    for case in 0..6 {
        let mut s = sheet_plate();
        let count = 1 + rng.below(4);
        let mut used: Vec<u64> = Vec::new();
        while (used.len() as u64) < count {
            let slot = rng.below(10);
            if !used.contains(&slot) {
                used.push(slot);
            }
        }
        let mut features = Vec::new();
        for slot in &used {
            let thread = ["M3", "M4", "M5"][rng.below(3) as usize];
            let (x, y) = place(*slot);
            features.push(nut(&mut s, thread, x, y));
        }
        let (flat, front) = views(&mut s);
        let lists = same(&s, &[flat, front], &format!("case {case}"));
        let mut listed: Vec<u64> = lists[0].iter().map(|(f, _, _)| *f).collect();
        listed.sort_unstable();
        features.sort_unstable();
        assert_eq!(listed, features, "case {case}: every nut is listed once on the flat view: {lists:?}");
        s.doc_mut().certify_geometry = true;
        same(&s, &[flat, front], &format!("case {case}, certified"));
    }
}

/// A plate with no hardware, a view the drawing doesn't have, a flat view whose body is no sheet metal body,
/// and a sheet its flat no longer matches (a mirror combined into it): the same empty lists as before.
#[test]
fn edge_cases_list_the_same_holes() {
    let mut s = sheet_plate();
    let (flat, front) = views(&mut s);
    let lists = same(&s, &[flat, front, 1], "no hardware");
    assert!(lists.iter().all(Vec::is_empty), "{lists:?}");

    let mut s = sheet_plate();
    nut(&mut s, "M5", 20.0, 30.0);
    let (flat, front) = views(&mut s);
    let mut d = (**s.drawing("test").unwrap()).clone();
    let record = d.views.iter_mut().find(|v| v.id == flat).unwrap();
    if let ViewKind::Flat { body, .. } = &mut Arc::make_mut(record).kind {
        *body = "Nope".into();
    }
    s.doc_mut().put_drawing(Arc::new(d));
    assert!(crate::cmd::flat_reply(&s, Some("Nope"), "test").is_err());
    let lists = same(&s, &[flat, front], "no such body");
    assert!(lists[0].is_empty(), "{lists:?}");
    assert_eq!(lists[1].len(), 1, "{lists:?}");

    let mut s = sheet_plate();
    nut(&mut s, "M5", 20.0, 30.0);
    let (flat, front) = views(&mut s);
    in_the_model(&mut s, "solid.mirror", json!({"bodies": ["Plate"], "plane": "YZ", "combine": true}));
    assert!(crate::cmd::flat_reply(&s, Some("Plate"), "test").is_err(), "the mirrored half isn't in the flat");
    assert!(same(&s, &[flat, front], "mirrored")[0].is_empty());
}

/// Two nuts of one thread, then a nut and a pattern of three of it (the nut and its copies 0 and 1, at x 45
/// and 70) whose copy 0 a cut takes away: copy 1 keeps its number, in the flat pattern's order, before and after.
#[test]
fn a_cut_away_copy_lists_the_same_holes() {
    let mut s = sheet_plate();
    nut(&mut s, "M4", 15.0, 45.0);
    nut(&mut s, "M4", 85.0, 45.0);
    in_the_model(&mut s, "sheet.hardware", json!({"kind": "flush_nut", "thread": "M5", "position": [20, 25, 2], "name": "Nut"}));
    let p = json!({"features": ["Nut"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 25});
    let pattern = in_the_model(&mut s, "solid.pattern.rectangular", p)["feature"].as_u64().unwrap();
    let (flat, front) = views(&mut s);
    let whole = same(&s, &[flat, front], "whole pattern");
    let copies = |list: &[(u64, u32, String)]| list.iter().filter(|(f, _, _)| *f == pattern).map(|(_, c, _)| *c).collect::<Vec<_>>();
    // The pattern's count includes the nut it repeats, which stays its own feature's hole.
    assert_eq!(copies(&whole[0]), [0, 1], "{whole:?}");
    // The pattern's first copy is the nut at x 45: a box round it cuts its hole away.
    in_the_model(&mut s, "solid.box", json!({"corner": [40, 20, -5], "length": 10, "width": 10, "height": 20, "operation": "cut"}));
    let cut = same(&s, &[flat, front], "a copy cut away");
    assert_eq!(copies(&cut[0]), [1], "{cut:?}");
}

/// The count that fails without #28129: a flat pattern view's list works out no flat now, where it worked out
/// the whole flat on every call (every frame the panel is open), and lists the same holes.
#[test]
fn listing_a_flat_views_holes_works_out_no_flat() {
    let mut s = sheet_plate();
    nut(&mut s, "M5", 20.0, 30.0);
    nut(&mut s, "M5", 80.0, 30.0);
    let (flat, _) = views(&mut s);
    let d = s.drawing("test").unwrap();
    let frames = 10;
    let start = crate::cmd::flats_worked_out();
    let after: Vec<_> = (0..frames).map(|_| holes(&s, d, flat)).collect();
    let worked_after = crate::cmd::flats_worked_out() - start;
    let start = crate::cmd::flats_worked_out();
    let before: Vec<_> = (0..frames).map(|_| holes_before(&s, d, flat)).collect();
    let worked_before = crate::cmd::flats_worked_out() - start;
    assert_eq!(after, before);
    assert_eq!(after[0].len(), 2, "{after:?}");
    assert_eq!(worked_before, frames, "the old list worked out the flat once a frame");
    assert_eq!(worked_after, 0, "the new list works out no flat");
}

/// The panel open on a flat pattern view for two seconds at 60 frames a second, on a plate with seven
/// hardware holes (four nuts and a pattern of three): how many flats are worked out, before and after.
#[test]
#[ignore = "bench: cargo test -p solidcraft-engine --lib drawing_hardware_callout::perf_tests -- --ignored --nocapture"]
fn bench_holes_per_frame() {
    let mut s = sheet_plate();
    for (thread, x, y) in [("M3", 15.0, 45.0), ("M4", 40.0, 45.0), ("M5", 65.0, 45.0), ("M4", 85.0, 45.0)] {
        nut(&mut s, thread, x, y);
    }
    in_the_model(&mut s, "sheet.hardware", json!({"kind": "flush_nut", "thread": "M5", "position": [20, 25, 2], "name": "Nut"}));
    in_the_model(&mut s, "solid.pattern.rectangular", json!({"features": ["Nut"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 25}));
    let (flat, front) = views(&mut s);
    let d = s.drawing("test").unwrap();
    let frames = 120;
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (name, view) in [("flat pattern view", flat), ("folded front view", front)] {
        let start = crate::cmd::flats_worked_out();
        let clock = std::time::Instant::now();
        let before: Vec<_> = (0..frames).map(|_| holes_before(&s, d, view)).collect();
        let (worked_before, time_before) = (crate::cmd::flats_worked_out() - start, clock.elapsed());
        let start = crate::cmd::flats_worked_out();
        let clock = std::time::Instant::now();
        let after: Vec<_> = (0..frames).map(|_| holes(&s, d, view)).collect();
        let (worked_after, time_after) = (crate::cmd::flats_worked_out() - start, clock.elapsed());
        assert_eq!(after, before, "{name}");
        let speedup = match worked_before.checked_div(worked_after) {
            Some(x) => format!("{x}x"),
            None if worked_before == 0 => "none either way".to_string(),
            None => "none left".to_string(),
        };
        println!("| {name}, {frames} frames, {} holes: flats worked out | {worked_before} | {worked_after} | {speedup} |", after[0].len());
        println!("| {name}, {frames} frames: time (indicative) | {time_before:?} | {time_after:?} | |");
    }
}
