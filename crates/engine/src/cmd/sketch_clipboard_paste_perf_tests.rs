//! #28130: a paste adds its points and curves through a `SketchBatch`, which lists the sketch's
//! ids once, instead of `Sketch::add_point` and `Sketch::add_curve`, which each search every id
//! the sketch holds for the new one. The old inserts are kept here as the reference: a paste must
//! give the same ids, sketch, design and errors, with one search of the sketch's ids in all.
//! The bench (`paste_bench`, ignored) prints the counts before and after.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::time::Instant;

use cad_values::Vec2;
use solidcraft_doc::Document;
use solidcraft_sketch::{ConstraintKind, CurveKind, GroupScale, LinkKind, LinkSource, Sketch};

use super::{ClipCurve, ORIGIN, PastedIds, SketchClip, clip_of, paste_clip};
use crate::{Result, Session};

thread_local! {
    /// Searches of every id a sketch holds made by a paste's inserts on this thread, and the
    /// points, curves and constraints those searches looked over.
    static SEARCHES: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

/// Count one search of all of `sk`'s ids.
pub(super) fn count_id_search(sk: &Sketch) {
    let size = sk.points.len() + sk.curves.len() + sk.constraints.len();
    SEARCHES.with(|c| {
        let (n, seen) = c.get();
        c.set((n + 1, seen + size));
    });
}

/// The searches since the last call.
fn take() -> (usize, usize) {
    SEARCHES.with(|c| c.replace((0, 0)))
}

/// `paste_clip` before #28130 (without its capacity hints): each point and curve went in with
/// `Sketch::add_point` or `Sketch::add_curve`, each a search of every id the sketch holds.
fn paste_clip_before(sk: &mut Sketch, doc: &mut Document, clip: &SketchClip, t: Vec2, same_sketch: bool, keep_ids: bool) -> Result<PastedIds> {
    if sk.curves.len().saturating_add(clip.curves.len()) > solidcraft_sketch::limits::max_curves() {
        return Err(solidcraft_sketch::SketchError::TooLarge.into());
    }
    let mut pts = Vec::new();
    let origin = sk.points.iter().position(|q| q.id == ORIGIN);
    for (i, q) in clip.points.iter().enumerate() {
        match origin.filter(|_| clip.origin == Some(i)) {
            Some(o) => pts.push(o),
            None => {
                let wanted = clip.point_ids.get(i).filter(|_| keep_ids).map(String::as_str).filter(|x| !x.is_empty());
                count_id_search(sk);
                let n = match sk.add_point(*q + t, wanted) {
                    Err(solidcraft_sketch::SketchError::Duplicate(_)) => {
                        count_id_search(sk);
                        sk.add_point(*q + t, None)?
                    }
                    other => other?,
                };
                pts.push(n);
            }
        }
    }
    let mut made = Vec::new();
    for c in &clip.curves {
        let mut kind = c.kind.clone();
        kind.map_points(&|q| pts.get(q).copied().unwrap_or(usize::MAX));
        let wanted = Some(c.id.as_str()).filter(|x| keep_ids && !x.is_empty());
        count_id_search(sk);
        let i = match sk.add_curve(kind.clone(), wanted) {
            Err(solidcraft_sketch::SketchError::Duplicate(_)) => {
                count_id_search(sk);
                sk.add_curve(kind, None)?
            }
            other => other?,
        };
        if let Some(cu) = sk.curves.get_mut(i) {
            cu.construction = c.construction;
            cu.centerline = c.centerline;
            cu.reversed = c.reversed;
            cu.infinite = c.infinite;
        }
        made.push(i);
    }
    // Resolve owners after all curves exist: paste may have assigned new ids.
    for (c, &i) in clip.curves.iter().zip(&made) {
        let owner = |id: &Option<String>| {
            let at = clip.curves.iter().position(|c| Some(&c.id) == id.as_ref())?;
            sk.curves.get(*made.get(at)?).map(|c| c.id.clone())
        };
        let tangent = owner(&c.spline_handle_of);
        let polygon = owner(&c.spline_control_polygon_of);
        if let Some(curve) = sk.curves.get_mut(i) {
            curve.spline_handle_of = tangent;
            curve.spline_control_polygon_of = polygon;
        }
    }
    let mut cons = Vec::new();
    // Each clipboard constraint's id in the sketch, once pasted.
    let mut pasted: Vec<Option<String>> = Vec::new();
    for c in &clip.constraints {
        let mut kind = c.kind.clone();
        if !kind.remap(&|q| pts.get(q).copied(), &|k| made.get(k).copied()) {
            pasted.push(None);
            continue;
        }
        // Each pasted dimension gets its own parameter, with the same expression.
        let param = c.param.as_ref().map(|(e, u)| doc.new_model_param(e, u)).transpose()?;
        let id = sk.add_constraint(kind, param)?;
        if let Some(nc) = sk.constraints.last_mut() {
            nc.driven = c.driven;
            nc.text = c.text;
            nc.tolerance.clone_from(&c.tolerance);
            nc.role = c.role;
            nc.count = c.count;
        }
        pasted.push(Some(id.clone()));
        cons.push(id);
    }
    if same_sketch {
        for eq in &clip.external_equals {
            let Some(&copied_idx) = made.get(eq.copied) else { continue };
            let Some(ext_idx) = sk.curve_index(&eq.external_id) else { continue };
            let (a, b) = if eq.external_first { (ext_idx, copied_idx) } else { (copied_idx, ext_idx) };
            cons.push(sk.add_constraint(ConstraintKind::Equal { a, b }, None)?);
        }
    }
    for b in &clip.groups {
        let id_of = |k: &usize| made.get(*k).and_then(|i| sk.curves.get(*i)).map(|c| c.id.clone());
        let members: Vec<String> = b.curves.iter().filter_map(id_of).collect();
        let group = match b.axis.as_ref().and_then(id_of) {
            Some(axis) => sk.make_group_on(&members, &axis, b.scale, b.name.clone())?,
            None => sk.make_group(&members, b.scale, None, b.name.clone())?,
        };
        let held: Vec<String> = b.held.iter().filter_map(|k| pasted.get(*k).cloned().flatten()).collect();
        sk.set_group_held(&group.group, &held);
        if b.show_held {
            sk.set_group_show_held(&group.group, true)?;
        }
    }
    let mut ids = BTreeMap::new();
    for (c, i) in clip.curves.iter().zip(&made) {
        if let Some(cu) = sk.curves.get(*i) {
            ids.insert(c.id.clone(), cu.id.clone());
        }
    }
    for (old, i) in clip.point_ids.iter().zip(&pts) {
        if let Some(q) = sk.points.get(*i).filter(|_| !old.is_empty()) {
            ids.insert(old.clone(), q.id.clone());
        }
    }
    let mut curve_ids: Vec<String> = made.iter().filter_map(|i| sk.curves.get(*i).map(|c| c.id.clone())).collect();
    for (src, path) in &clip.texts {
        let mut src = src.clone();
        let LinkSource::Text { at, style, exprs, .. } = &mut src else { continue };
        style.path = path.and_then(|k| made.get(k)).and_then(|i| sk.curves.get(*i)).map(|c| c.id.clone());
        *at += t;
        // The copy sits where it was pasted: its place no longer follows the original's expressions.
        exprs.x = None;
        exprs.y = None;
        let geom = sk.text_source_geometry(&src)?;
        let link = sk.add_link(LinkKind::Text, src, &geom)?;
        curve_ids.extend(sk.link_curves(&link).into_iter().filter_map(|i| sk.curves.get(i).map(|c| c.id.clone())));
    }
    let lone: Vec<String> = clip.lone.iter().filter_map(|n| pts.get(*n)).filter_map(|i| sk.points.get(*i).map(|q| q.id.clone())).collect();
    Ok((curve_ids, lone, cons, ids))
}

/// One paste made both ways, on copies of `sk` and `doc`.
struct Run {
    /// The searches of the sketch's ids, and what they looked over, before and after.
    old: (usize, usize),
    new: (usize, usize),
    old_ms: f64,
    new_ms: f64,
    /// What the new paste gave, and the sketch it left.
    pasted: Result<PastedIds>,
    sketch: Sketch,
}

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

/// Paste `clip` into copies of `sk` and `doc` the old way and the new way, and check that both
/// give the same ids, sketch and design, or the same error. A failed paste fails its edit, which
/// drops its copy of the sketch, so an error is all a failed paste leaves.
fn both(sk: &Sketch, doc: &Document, clip: &SketchClip, t: Vec2, same_sketch: bool, keep_ids: bool) -> Run {
    let (mut old_sk, mut old_doc, mut new_sk, mut new_doc) = (sk.clone(), doc.clone(), sk.clone(), doc.clone());
    take();
    let start = Instant::now();
    let old_out = paste_clip_before(&mut old_sk, &mut old_doc, clip, t, same_sketch, keep_ids);
    let old_ms = ms(start);
    let old = take();
    let start = Instant::now();
    let new_out = paste_clip(&mut new_sk, &mut new_doc, clip, t, same_sketch, keep_ids);
    let new_ms = ms(start);
    let new = take();
    match (&old_out, &new_out) {
        (Ok(a), Ok(b)) => {
            assert_eq!(a, b, "the pasted ids");
            assert!(old_sk == new_sk, "the sketch differs");
            assert!(old_doc == new_doc, "the design differs");
        }
        (Err(a), Err(b)) => assert_eq!(format!("{a:?}"), format!("{b:?}")),
        _ => panic!("before: {old_out:?}, after: {new_out:?}"),
    }
    Run { old, new, old_ms, new_ms, pasted: new_out, sketch: new_sk }
}

/// A design to paste in: its parameters take the pasted dimensions.
fn design() -> Document {
    (*Session::default().doc).clone()
}

/// A clipboard line from point `a` to point `b`, copied from the curve `id`.
fn line(a: usize, b: usize, id: &str) -> ClipCurve {
    ClipCurve {
        id: id.to_string(),
        kind: CurveKind::Line { a, b },
        construction: false,
        centerline: false,
        reversed: false,
        infinite: false,
        spline_handle_of: None,
        spline_control_polygon_of: None,
        chords: false,
    }
}

/// A fixed-seed generator.
struct Lcg(u64);

impl Lcg {
    fn step(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: usize) -> usize {
        (self.step() % n as u64) as usize
    }

    fn coin(&mut self) -> bool {
        self.step().is_multiple_of(2)
    }

    /// A sketch coordinate between -200 and 200 mm.
    fn coord(&mut self) -> f64 {
        self.below(40_001) as f64 / 100.0 - 200.0
    }
}

/// Add a random shape to `sk`: a dimensioned rectangle (now and then a group), a circle with a
/// radius (tied equal to the first one), an arc, an ellipse, a conic, a fit spline (now and then
/// with handles), a control spline (now and then with its control polygon) or a point.
fn add_shape(sk: &mut Sketch, doc: &mut Document, rng: &mut Lcg, circles: &mut Vec<usize>) {
    let (x, y) = (rng.coord(), rng.coord());
    let pt = |sk: &mut Sketch, dx: f64, dy: f64| sk.add_point(Vec2::new(x + dx, y + dy), None).unwrap();
    match rng.below(8) {
        0 => {
            let w = 5.0 + rng.below(20) as f64;
            let p: Vec<usize> = [(0.0, 0.0), (w, 0.0), (w, 8.0), (0.0, 8.0)].into_iter().map(|(dx, dy)| pt(sk, dx, dy)).collect();
            let l: Vec<usize> = p.iter().enumerate().map(|(i, a)| sk.add_line_pts(*a, p[(i + 1) % 4], None).unwrap()).collect();
            sk.add_constraint(ConstraintKind::Horizontal { l: l[0] }, None).unwrap();
            sk.add_constraint(ConstraintKind::Vertical { l: l[1] }, None).unwrap();
            let param = doc.new_model_param(&format!("{w}"), "mm").unwrap();
            sk.add_constraint(ConstraintKind::Length { l: l[0], value: w }, Some(param)).unwrap();
            if rng.coin() {
                let ids: Vec<String> = l.iter().map(|i| sk.curves[*i].id.clone()).collect();
                // A group refused leaves the sketch as it was.
                let _ = sk.make_group(&ids, GroupScale::Fixed, None, None);
            }
        }
        1 => {
            let r = 2.0 + rng.below(8) as f64;
            let c = sk.add_circle(Vec2::new(x, y), r, None, None).unwrap();
            let param = doc.new_model_param(&format!("{r}"), "mm").unwrap();
            sk.add_constraint(ConstraintKind::Radius { c, value: r }, Some(param)).unwrap();
            if let Some(&first) = circles.first() {
                sk.add_constraint(ConstraintKind::Equal { a: first, b: c }, None).unwrap();
            }
            circles.push(c);
        }
        2 => {
            let (c, a, b) = (pt(sk, 0.0, 0.0), pt(sk, 5.0, 0.0), pt(sk, 0.0, 5.0));
            sk.add_curve(CurveKind::Arc { c, a, b }, None).unwrap();
        }
        3 => {
            let (c, m) = (pt(sk, 0.0, 0.0), pt(sk, 6.0, 0.0));
            sk.add_curve(CurveKind::Ellipse { c, m, r: 2.5 }, None).unwrap();
        }
        4 => {
            let (a, b, apex) = (pt(sk, 0.0, 0.0), pt(sk, 10.0, 0.0), pt(sk, 5.0, 6.0));
            sk.add_curve(CurveKind::Conic { a, b, apex, rho: 0.5 }, None).unwrap();
        }
        5 | 6 => {
            let control = rng.coin();
            let pts: Vec<usize> = [(2.0, 3.0), (8.0, 6.0), (17.0, 2.0), (25.0, 10.0)].into_iter().map(|(dx, dy)| pt(sk, dx, dy)).collect();
            let kind = CurveKind::Spline { pts, control, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
            let s = sk.add_curve(kind, None).unwrap();
            // Guides refused leave the sketch as it was.
            if rng.coin() && control {
                let _ = sk.add_spline_control_polygon(s);
            } else if rng.coin() && !control {
                let _ = sk.add_spline_handles(s);
            }
        }
        _ => {
            pt(sk, 0.0, 0.0);
        }
    }
}

/// A sketch of `shapes` random shapes, and the design its dimensions' parameters are in.
fn source(rng: &mut Lcg, shapes: usize) -> (Document, Sketch) {
    let mut doc = design();
    let mut sk = Sketch::new();
    let mut circles = Vec::new();
    for _ in 0..shapes {
        add_shape(&mut sk, &mut doc, rng, &mut circles);
    }
    (doc, sk)
}

/// Ids a copied curve or point may come with: none, or ones a target may hold already.
const IDS: [&str; 10] = ["", "origin", "p1", "p2", "p3", "l1", "l2", "c1", "c1.center", "s1"];

/// A random copy of `sk`: some of its curves and points or, as `sketch.replace` copies, all of
/// them; now and then as another design pastes it; with some flags turned and some ids empty or
/// likely taken. `None` when nothing was chosen.
fn random_clip(rng: &mut Lcg, doc: &Document, sk: &Sketch) -> Option<SketchClip> {
    let whole = rng.below(4) == 0;
    let mut ids = Vec::new();
    for e in sk.curves.iter().map(|c| &c.id).chain(sk.points.iter().map(|q| &q.id)) {
        if e != ORIGIN && (whole || rng.below(3) == 0) {
            ids.push(e.clone());
        }
    }
    let (mut clip, _) = clip_of(doc, sk, 1, &ids, whole, "sketch.copy").ok()?;
    if rng.below(4) == 0 {
        clip = clip.for_another_design();
    }
    for c in &mut clip.curves {
        if rng.below(4) == 0 {
            c.construction = !c.construction;
        }
        if rng.below(4) == 0 {
            c.centerline = !c.centerline;
        }
        if rng.below(4) == 0 {
            c.reversed = !c.reversed;
        }
        if rng.below(4) == 0 {
            c.infinite = !c.infinite;
        }
        if rng.below(6) == 0 {
            c.id = IDS[rng.below(IDS.len())].to_string();
        }
    }
    for id in &mut clip.point_ids {
        if rng.below(6) == 0 {
            *id = IDS[rng.below(IDS.len())].to_string();
        }
    }
    Some(clip)
}

/// `sk` emptied as `sketch.replace` empties it: its origin and its id counters kept.
fn emptied(sk: &Sketch) -> Sketch {
    let mut fresh = sk.clone();
    fresh.points.retain(|q| q.id == ORIGIN);
    fresh.curves.clear();
    fresh.constraints.clear();
    fresh.patterns.clear();
    fresh.groups.clear();
    fresh.links.clear();
    fresh.offsets.clear();
    fresh.freeform_offsets.clear();
    fresh.wires.clear();
    fresh.equations.clear();
    fresh
}

/// Random copies pasted into the sketch they came from, into another sketch and into their sketch
/// emptied (as `sketch.replace` pastes), with and without `keep_ids`: the same ids, sketch,
/// design and errors as the old inserts, with at most one search of the sketch's ids.
#[test]
fn random_pastes_match_the_old_inserts() {
    let mut rng = Lcg(0x2813_0000_0000_0001);
    let (mut pastes, mut oks, mut before, mut after) = (0, 0, 0, 0);
    for _ in 0..40 {
        let shapes = 3 + rng.below(12);
        let (doc, sk) = source(&mut rng, shapes);
        let Some(clip) = random_clip(&mut rng, &doc, &sk) else { continue };
        let mut circles = Vec::new();
        let (mut other, mut other_doc) = (Sketch::new(), doc.clone());
        for _ in 0..rng.below(6) {
            add_shape(&mut other, &mut other_doc, &mut rng, &mut circles);
        }
        let mut circles = Vec::new();
        let (mut fresh, mut fresh_doc) = (emptied(&sk), doc.clone());
        for _ in 0..rng.below(3) {
            add_shape(&mut fresh, &mut fresh_doc, &mut rng, &mut circles);
        }
        let same = clip.source_sketch.is_some();
        for (target, target_doc, same_sketch) in [(&sk, &doc, same), (&other, &other_doc, false), (&fresh, &fresh_doc, false)] {
            let keep_ids = rng.coin();
            let t = if rng.coin() { Vec2::ZERO } else { Vec2::new(rng.coord(), rng.coord()) };
            let run = both(target, target_doc, &clip, t, same_sketch, keep_ids);
            assert!(run.new.0 <= 1, "{:?}", run.new);
            pastes += 1;
            oks += usize::from(run.pasted.is_ok());
            before += run.old.0;
            after += run.new.0;
        }
    }
    assert!(oks > pastes / 2, "{oks} of {pastes} pastes went in");
    assert!(before >= 10 * after, "{before} searches before, {after} after");
}

/// Ids kept where they are free; where taken, fresh ones that step past those the paste itself
/// has just taken (`p2` and `l2`), as the old inserts did.
#[test]
fn taken_kept_ids_fall_back_to_fresh_ids_past_the_ones_the_paste_took() {
    let mut sk = Sketch::new();
    let p1 = sk.add_point(Vec2::new(1.0, 1.0), None).unwrap();
    let l1 = sk.add_line_pts(0, p1, None).unwrap();
    assert_eq!((sk.points[p1].id.as_str(), sk.curves[l1].id.as_str()), ("p1", "l1"));
    let clip = SketchClip {
        points: [0.0, 1.0, 2.0, 3.0].map(|x| Vec2::new(x, 5.0)).to_vec(),
        point_ids: ["p2", "p1", "", "p3"].map(String::from).to_vec(),
        curves: vec![line(0, 1, "l2"), line(1, 2, "l1"), line(2, 3, "")],
        ..Default::default()
    };
    let run = both(&sk, &design(), &clip, Vec2::ZERO, false, true);
    let points: Vec<&str> = run.sketch.points.iter().skip(2).map(|q| q.id.as_str()).collect();
    assert_eq!(points, ["p2", "p3", "p4", "p5"]);
    assert_eq!(run.pasted.unwrap().0, ["l2", "l3", "l4"]);
    assert_eq!(run.old.0, 10, "seven inserts, three of them again with a fresh id");
    assert_eq!(run.new, (1, 3), "one search, over the origin, p1 and l1");
}

/// A move that takes the copy out of the sketch's range, or is not a number, fails the same way.
#[test]
fn moves_out_of_range_fail_the_same_way() {
    let clip = SketchClip {
        points: vec![Vec2::new(1.0, 2.0), Vec2::new(3.0, 4.0)],
        point_ids: vec![String::new(); 2],
        curves: vec![line(0, 1, "")],
        ..Default::default()
    };
    for t in [Vec2::new(1e300, 0.0), Vec2::new(f64::NAN, 0.0), Vec2::new(0.0, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, 1.0)] {
        let run = both(&Sketch::new(), &design(), &clip, t, false, false);
        assert!(run.pasted.is_err(), "{t:?}");
    }
}

/// A curve on a point the copy does not have fails the same way.
#[test]
fn a_curve_on_a_missing_point_fails_the_same_way() {
    let clip = SketchClip {
        points: vec![Vec2::new(1.0, 2.0), Vec2::new(3.0, 4.0)],
        point_ids: vec![String::new(); 2],
        curves: vec![line(0, 1, ""), line(1, 5, "")],
        ..Default::default()
    };
    let run = both(&Sketch::new(), &design(), &clip, Vec2::ZERO, false, false);
    assert!(run.pasted.is_err());
}

/// More curves than a sketch may hold are refused before anything goes in.
#[test]
fn too_many_curves_are_refused_before_any_insert() {
    let clip = SketchClip {
        points: vec![Vec2::ZERO, Vec2::new(1.0, 0.0)],
        point_ids: vec![String::new(); 2],
        curves: vec![line(0, 1, ""); solidcraft_sketch::limits::CEILING_POINTS + 1],
        ..Default::default()
    };
    let run = both(&Sketch::new(), &design(), &clip, Vec2::ZERO, false, false);
    assert!(run.pasted.is_err());
    assert_eq!((run.old, run.new), ((0, 0), (0, 0)), "refused before the inserts");
}

/// An empty copy adds nothing.
#[test]
fn an_empty_copy_adds_nothing() {
    let run = both(&Sketch::new(), &design(), &SketchClip::default(), Vec2::ZERO, false, true);
    assert_eq!(run.pasted.unwrap(), (Vec::new(), Vec::new(), Vec::new(), BTreeMap::new()));
    assert!(run.sketch == Sketch::new());
}

/// `n` 20 x 15 rectangles in rows of 50, added straight to `sk`: the ids of their lines.
fn rectangles(sk: &mut Sketch, n: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut batch = sk.batch();
    for k in 0..n {
        let (x, y) = ((k % 50) as f64 * 30.0, (k / 50) as f64 * 30.0);
        let p: Vec<usize> = [(0.0, 0.0), (20.0, 0.0), (20.0, 15.0), (0.0, 15.0)]
            .into_iter()
            .map(|(dx, dy)| batch.add_point(Vec2::new(x + dx, y + dy), None).unwrap())
            .collect();
        for (i, a) in p.iter().enumerate() {
            lines.push(batch.add_curve(CurveKind::Line { a: *a, b: p[(i + 1) % 4] }, None).unwrap());
        }
    }
    lines.into_iter().map(|i| sk.curves[i].id.clone()).collect()
}

/// A sketch of `n` rectangles, and a copy of its first `k`.
fn grid(n: usize, k: usize) -> (Document, Sketch, SketchClip) {
    let doc = design();
    let mut sk = Sketch::new();
    let lines = rectangles(&mut sk, n);
    let (clip, _) = clip_of(&doc, &sk, 1, &lines[..4 * k], false, "sketch.copy").unwrap();
    (doc, sk, clip)
}

/// 50 rectangles pasted among 100: one search of the sketch's ids instead of one for each of
/// their 200 points and 200 lines.
#[test]
fn a_paste_searches_the_sketch_ids_once_instead_of_once_per_entity() {
    let (doc, sk, clip) = grid(100, 50);
    let run = both(&sk, &doc, &clip, Vec2::new(0.0, -40.0), true, false);
    assert!(run.pasted.is_ok());
    assert_eq!(run.old.0, 400);
    assert_eq!(run.new, (1, 801), "one search, over the origin, 400 points and 400 lines");
    assert!(run.old.1 >= 400 * run.new.1, "{:?} before, {:?} after", run.old, run.new);
}

/// The counts for 500 rectangles pasted among 2,000 (times are indicative only).
#[test]
#[ignore = "bench: prints the counts before and after"]
fn paste_bench() {
    let (doc, sk, clip) = grid(2000, 500);
    let run = both(&sk, &doc, &clip, Vec2::new(0.0, -40.0), true, false);
    assert!(run.pasted.is_ok());
    let speedup = |a: f64, b: f64| a / b.max(f64::MIN_POSITIVE);
    let ((searches_before, seen_before), (searches_after, seen_after)) = (run.old, run.new);
    let searches = speedup(searches_before as f64, searches_after as f64);
    let seen = speedup(seen_before as f64, seen_after as f64);
    let (ms_before, ms_after) = (run.old_ms, run.new_ms);
    let time = speedup(ms_before, ms_after);
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    println!("| id searches, 500 rectangles pasted among 2000 | {searches_before} | {searches_after} | {searches:.0}x |");
    println!("| points, curves and constraints looked over | {seen_before} | {seen_after} | {seen:.0}x |");
    println!("| time (ms, indicative) | {ms_before:.1} | {ms_after:.1} | {time:.1}x |");
}
