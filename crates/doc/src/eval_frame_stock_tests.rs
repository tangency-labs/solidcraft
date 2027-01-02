//! Stock certification ([`certify_stock`]) gives every member the record it gave when each
//! member's section was laid out on its own and the profile resolved for each (the reference
//! below, as it was), with the frame laid out once (per group) and the profile resolved once.

use super::*;
use serde_json::json;

/// [`certify_stock`] as it was: each member's section ([`member_section`]) laid out on its own,
/// the profile resolved for each member ([`round_record`]).
fn certify_stock_reference(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &mut ModelState, emitted_from: usize, path_route: bool) {
    if !crate::frame_cope::stock_eligible(&f.kind) {
        return;
    }
    let FeatureKind::FrameMember { profile, .. } = &f.kind else { return };
    let produced: Vec<_> =
        st.bodies.iter().enumerate().skip(emitted_from).filter(|(_, b)| b.feature == f.id).map(|(i, b)| (i, b.name.clone())).collect();
    let names: Vec<_> = produced.iter().map(|(_, name)| name.as_str()).collect();
    let Ok(ids) = members_of_bodies(doc, st, f, &names) else { return };
    let path_records = if path_route {
        let Ok(records) = paths::cope_records(doc, vals, f, st) else { return };
        records
    } else {
        BTreeMap::new()
    };
    let records: Vec<_> = produced
        .iter()
        .zip(ids)
        .map(|((index, _), id)| {
            let record = id.as_deref().and_then(|id| {
                if path_route {
                    return path_records.get(id).cloned();
                }
                stock_record_reference(doc, vals, f, st, profile, id)
            });
            (*index, record)
        })
        .collect();
    for (index, record) in records {
        if let (Some(body), Some(record)) = (st.bodies.get_mut(index), record) {
            body.certify_round_member(record);
        }
    }
}

/// The record the reference gave the straight member on line `id`.
fn stock_record_reference(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &ModelState,
    profile: &MemberProfile,
    id: &str,
) -> Option<crate::frame_cope::RoundMember> {
    let (plane, length, _, _) = member_section(doc, vals, f, st, id).ok()?;
    let piece = solidcraft_feature_frames::frames_route::stock_line(plane.origin, plane.offset(length).origin).ok()?;
    round_record(vals, profile, Vec2::ZERO, 0.0, &[piece], Some((plane, length))).ok().flatten()
}

type Line = [[f64; 2]; 2];

/// A sketch on XY of `lines`, the k-th with id `l<k+1>`.
fn lines_sketch(lines: &[Line]) -> FeatureKind {
    let mut sk = Sketch::new();
    for (k, [a, b]) in lines.iter().enumerate() {
        let a = sk.add_point(Vec2::new(a[0], a[1]), None).unwrap();
        let b = sk.add_point(Vec2::new(b[0], b[1]), None).unwrap();
        sk.add_line_pts(a, b, Some(format!("l{}", k + 1).as_str())).unwrap();
    }
    FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: sk }
}

fn tube(diameter: &str) -> serde_json::Value {
    json!({"kind": "round_tube", "diameter": diameter, "wall": "3"})
}

/// A design of one Frame Member along `lines` in the library `profile`, with `extra` fields; the
/// member feature's id.
fn frame(lines: &[Line], profile: serde_json::Value, extra: serde_json::Value) -> (Document, u64) {
    frame_on(lines_sketch(lines), profile, extra)
}

/// [`frame`] on the path sketch `path`.
fn frame_on(path: FeatureKind, profile: serde_json::Value, extra: serde_json::Value) -> (Document, u64) {
    let mut doc = Document::new("stock records");
    let sketch = doc.add_feature(path, None).unwrap();
    let mut kind = json!({"type": "frame_member", "path_sketch": sketch, "profile": {"source": "library", "profile": profile}});
    for (k, v) in extra.as_object().into_iter().flatten() {
        kind[k] = v.clone();
    }
    let id = doc.add_feature(serde_json::from_value(kind).unwrap(), None).unwrap();
    (doc, id)
}

/// Two rails 500 apart and `rungs` rungs between them, each rung ending on both rails' lines.
fn ladder(rungs: u32) -> Vec<Line> {
    let length = 200.0 * f64::from(rungs + 1);
    let mut lines = vec![[[0.0, 0.0], [length, 0.0]], [[0.0, 500.0], [length, 500.0]]];
    lines.extend((1..=rungs).map(|k| [[200.0 * f64::from(k), 0.0], [200.0 * f64::from(k), 500.0]]));
    lines
}

/// The design evaluated, no body certified yet.
fn evaluated(doc: &Document) -> ModelState {
    let mut model = crate::Model::new();
    model.evaluate(doc);
    let mut st = (*model.state()).clone();
    for b in &mut st.bodies {
        b.round_member = None;
    }
    st
}

/// What certification gave each body (its record printed, every number to the bit), and the frame
/// layouts and profile resolutions it took.
struct Certified {
    records: Vec<(String, Option<String>)>,
    layouts: usize,
    resolves: usize,
}

impl Certified {
    fn made(&self) -> usize {
        self.records.iter().filter(|(_, r)| r.is_some()).count()
    }
}

fn certify(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &ModelState, reference: bool) -> Certified {
    let mut st = st.clone();
    let path_route = paths::uses(&st, &f.kind).unwrap();
    SECTION_LAYOUTS.set(0);
    TUBE_RESOLVES.set(0);
    if reference {
        certify_stock_reference(doc, vals, f, &mut st, 0, path_route);
    } else {
        certify_stock(doc, vals, f, &mut st, 0, path_route);
    }
    let records = st.bodies.iter().map(|b| (b.name.to_string(), b.round_member.as_ref().map(|c| format!("{:?}", c.data)))).collect();
    Certified { records, layouts: SECTION_LAYOUTS.get(), resolves: TUBE_RESOLVES.get() }
}

/// The reference's certification and the batched one of `f` in `st`, which must agree body by body.
fn parity_with(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &ModelState) -> [Certified; 2] {
    let before = certify(doc, vals, f, st, true);
    let after = certify(doc, vals, f, st, false);
    assert_eq!(before.records, after.records, "feature {}", f.name);
    [before, after]
}

/// [`parity_with`] of feature `id` of `doc` as evaluated.
fn parity(doc: &Document, id: u64) -> [Certified; 2] {
    let st = evaluated(doc);
    parity_with(doc, &doc.evaluation_values(), doc.feature(id).unwrap(), &st)
}

#[test]
fn a_ladder_is_laid_out_once_for_all_its_members() {
    let lines = ladder(10);
    let (doc, id) = frame(&lines, tube("40"), json!({"body_name": "Rail"}));
    let [before, after] = parity(&doc, id);
    assert_eq!(after.made(), lines.len(), "{:?}", after.records);
    assert_eq!((before.layouts, before.resolves), (lines.len(), lines.len()));
    assert_eq!((after.layouts, after.resolves), (1, 1));
    assert!(before.layouts >= 10 * after.layouts && before.resolves >= 10 * after.resolves);
}

/// Members that cross, overlap along one line, share ends or run on from another's end are each
/// laid as on their own: no member's section depends on which others are asked with it.
#[test]
fn crossing_overlapping_and_touching_members_keep_their_own_sections() {
    let lines = [
        [[0.0, 0.0], [1000.0, 0.0]],
        [[500.0, -400.0], [500.0, 400.0]],
        [[600.0, 0.0], [1400.0, 0.0]],
        [[1000.0, 0.0], [1000.0, 600.0]],
        [[0.0, 0.0], [700.0, 700.0]],
        [[1000.0, 600.0], [0.0, 600.0]],
        [[250.0, 0.0], [250.0, 600.0]],
    ];
    let (doc, id) = frame(&lines, tube("48.3"), json!({"body_name": "Tube", "angle": "15"}));
    let [before, after] = parity(&doc, id);
    assert!(after.made() > 0, "{:?}", after.records);
    assert_eq!(after.layouts, 1);
    assert_eq!(before.layouts, lines.len());
}

/// A grouped frame lays each group out once for its own lines; a group's anchor, locate, angle
/// and mirror stay its own.
#[test]
fn a_grouped_frame_lays_each_group_out_once() {
    let lines = ladder(4);
    let groups = json!([
        {"lines": ["l1", "l2"], "angle": "30"},
        {"lines": ["l3", "l4"], "anchor": "bottom_left"},
        {"lines": ["l5", "l6"], "locate": [5.0, -5.0], "mirror": true, "body_name": "Rung"},
    ]);
    let (doc, id) = frame(&lines, tube("33.7"), json!({"groups": groups}));
    let [before, after] = parity(&doc, id);
    assert_eq!(after.made(), lines.len(), "{:?}", after.records);
    assert_eq!((before.layouts, before.resolves), (6, 6));
    assert_eq!((after.layouts, after.resolves), (3, 1));
}

/// A member trimmed to another keeps its trimmed start and length.
#[test]
fn a_trimmed_member_keeps_its_trimmed_section() {
    let lines = [[[0.0, 0.0], [1000.0, 0.0]], [[500.0, -300.0], [500.0, -50.0]], [[800.0, -300.0], [800.0, -100.0]]];
    let (mut doc, id) = frame(&lines, tube("40"), json!({"body_name": "Rail"}));
    let trim = json!({"type": "frame_trim", "members": [{"feature": id, "line": "l2"}, {"feature": id, "line": "l3"}],
        "to": [{"type": "member", "member": {"feature": id, "line": "l1"}}]});
    doc.add_feature(serde_json::from_value(trim).unwrap(), None).unwrap();
    let st = evaluated(&doc);
    assert!(st.frame_members.iter().any(|m| m.feature == id && m.ends.iter().any(Option::is_some)), "the trim left no record");
    let [before, after] = parity_with(&doc, &doc.evaluation_values(), doc.feature(id).unwrap(), &st);
    assert!(after.made() > 0, "{:?}", after.records);
    assert!(after.layouts < before.layouts, "{} {}", before.layouts, after.layouts);
}

/// Any other profile has no record: nothing is laid out for it.
#[test]
fn a_profile_that_is_no_round_tube_lays_nothing_out() {
    let lines = ladder(5);
    let rect = json!({"kind": "rect_tube", "width": "40", "height": "40", "wall": "3"});
    let (doc, id) = frame(&lines, rect, json!({"body_name": "Rail"}));
    let [before, after] = parity(&doc, id);
    assert_eq!(after.made(), 0);
    assert_eq!(before.layouts, lines.len());
    assert_eq!((after.layouts, after.resolves), (0, 1));
}

/// A diameter that is not a number, infinite, huge, negative or nothing gives the reference's
/// answer: none where the profile cannot be resolved (and then nothing is laid out), else each
/// member's own.
#[test]
fn unresolvable_and_extreme_tube_sizes_match() {
    let (doc, id) = frame(&ladder(2), tube("40"), json!({"body_name": "Rail"}));
    let st = evaluated(&doc);
    let mut f = doc.feature(id).unwrap().clone();
    if let FeatureKind::FrameMember { profile, .. } = &mut f.kind {
        *profile = serde_json::from_value(json!({"source": "library", "profile": tube("D")})).unwrap();
    }
    for d in [40.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -40.0, 0.0, 1e-300, 40.0 + 1e-12] {
        let mut vals = doc.evaluation_values();
        vals.insert("D".into(), Value::length(d));
        let [before, after] = parity_with(&doc, &vals, &f, &st);
        assert!(after.layouts <= 1 && after.resolves <= 1, "{d}");
        if !d.is_finite() {
            assert_eq!((after.made(), after.layouts), (0, 0), "{d}");
        }
        if d == 40.0 {
            assert_eq!(after.made(), 4, "{:?}", after.records);
            assert_eq!(before.layouts, 4);
        }
    }
}

/// Each id gets the reference's answer for it alone: a body with no member, an unknown line,
/// a line asked twice and a line out of order included.
#[test]
fn stock_records_answer_each_id_on_its_own() {
    let (doc, id) = frame(&ladder(3), tube("40"), json!({"body_name": "Rail"}));
    let st = evaluated(&doc);
    let vals = doc.evaluation_values();
    let f = doc.feature(id).unwrap();
    let FeatureKind::FrameMember { profile, .. } = &f.kind else { panic!("not a frame member") };
    let ids: Vec<Option<String>> = [Some("l3"), None, Some("l1"), Some("l3"), Some("l9"), Some(""), Some("l2>l1"), Some("l5"), None]
        .into_iter()
        .map(|id| id.map(str::to_string))
        .collect();
    let want: Vec<_> = ids.iter().map(|id| id.as_deref().and_then(|id| stock_record_reference(&doc, &vals, f, &st, profile, id))).collect();
    SECTION_LAYOUTS.set(0);
    let got = stock_records(&doc, &vals, f, &st, profile, &ids);
    assert_eq!(SECTION_LAYOUTS.get(), 1);
    assert_eq!(format!("{got:?}"), format!("{want:?}"));
    assert!(got.iter().filter(|r| r.is_some()).count() >= 4, "{got:?}");
    // Nothing asked: nothing laid out or resolved.
    SECTION_LAYOUTS.set(0);
    TUBE_RESOLVES.set(0);
    assert_eq!(stock_records(&doc, &vals, f, &st, profile, &[None, None]).len(), 2);
    assert!(stock_records(&doc, &vals, f, &st, profile, &[]).is_empty());
    assert_eq!((SECTION_LAYOUTS.get(), TUBE_RESOLVES.get()), (0, 0));
}

/// A frame laid along a path keeps its path record, with no layout of straight sections. The
/// path is a line, a bend arc and a line, tangent where they meet, as continuous stock needs.
#[test]
fn a_path_frame_keeps_its_path_records() {
    let mut sk = Sketch::new();
    let start = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let bend = sk.add_point(Vec2::new(500.0, 0.0), None).unwrap();
    sk.add_line_pts(start, bend, Some("l1")).unwrap();
    sk.add_arc(Vec2::new(500.0, 200.0), Vec2::new(500.0, 0.0), Vec2::new(700.0, 200.0), [None, Some(bend), None], Some("a1")).unwrap();
    let arc_end = sk.points.len() - 1;
    let end = sk.add_point(Vec2::new(700.0, 600.0), None).unwrap();
    sk.add_line_pts(arc_end, end, Some("l2")).unwrap();
    let path = FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: sk };
    let (doc, id) = frame_on(path, tube("40"), json!({"body_name": "Rail", "lines": ["l1", "a1", "l2"], "continuous": true}));
    let [before, after] = parity(&doc, id);
    assert_eq!(after.made(), 1, "{:?}", after.records);
    assert_eq!((before.layouts, after.layouts), (0, 0));
}

/// Random frames on a coarse grid, so that lines share ends, cross, overlap and repeat.
#[test]
fn random_frames_match_member_by_member() {
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let cases: Vec<(usize, Vec<Line>, &'static str, &'static str, &'static str)> = (0..6)
        .map(|case| {
            let count = 2 + next(6);
            let mut lines = Vec::new();
            while (lines.len() as u64) < count {
                let a = [100.0 * next(9) as f64, 100.0 * next(9) as f64];
                let b = [100.0 * next(9) as f64, 100.0 * next(9) as f64];
                if a != b {
                    lines.push([a, b]);
                }
            }
            let diameter = ["20", "33.7", "48.3"][next(3) as usize];
            let angle = ["0", "15", "90"][next(3) as usize];
            let up = ["Z", "Y", "-X"][next(3) as usize];
            (case, lines, diameter, angle, up)
        })
        .collect();
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(cases.len());
    let next_idx = std::sync::atomic::AtomicUsize::new(0);
    let made: usize = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next_idx = &next_idx;
                let cases = &cases;
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        let mut local = 0usize;
                        loop {
                            let i = next_idx.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some((case, lines, diameter, angle, up)) = cases.get(i) else { break };
                            let (doc, id) = frame(lines, tube(diameter), json!({"body_name": "Tube", "angle": angle, "up": up}));
                            let [before, after] = parity(&doc, id);
                            assert!(after.layouts <= 1 && after.layouts <= before.layouts, "case {case}");
                            local += after.made();
                        }
                        local
                    })
                    .unwrap()
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).sum()
    });
    assert!(made > 0, "no random frame was certified");
}

/// Frame layouts and profile resolutions of stock certification, before and after.
#[test]
#[ignore = "bench: prints the counts table"]
fn stock_certification_counts_bench() {
    let rect = json!({"kind": "rect_tube", "width": "40", "height": "40", "wall": "3"});
    let groups = json!([
        {"lines": (1..=8).map(|k| format!("l{k}")).collect::<Vec<_>>(), "angle": "30"},
        {"lines": (9..=16).map(|k| format!("l{k}")).collect::<Vec<_>>(), "anchor": "bottom_left"},
        {"lines": (17..=24).map(|k| format!("l{k}")).collect::<Vec<_>>()},
    ]);
    let scenarios = [
        ("ladder, 24 round tubes", tube("40"), json!({"body_name": "Rail"})),
        ("ladder, 24 round tubes in 3 groups", tube("40"), json!({"groups": groups})),
        ("ladder, 24 rect tubes", rect, json!({"body_name": "Rail"})),
    ];
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    let speedup = |b: usize, a: usize| if a == 0 { "none left".to_string() } else { format!("{:.1}x", b as f64 / a as f64) };
    for (name, profile, extra) in scenarios {
        let (doc, id) = frame(&ladder(22), profile, extra);
        let [before, after] = parity(&doc, id);
        println!("| {name}: frame layouts | {} | {} | {} |", before.layouts, after.layouts, speedup(before.layouts, after.layouts));
        println!("| {name}: profile resolutions | {} | {} | {} |", before.resolves, after.resolves, speedup(before.resolves, after.resolves));
    }
}

/// [`fit_members`] fits each member's ends on its own thread, the members side by side (#28626): what it makes, drops
/// and refuses is what fitting every end in turn made, dropped and refused.
mod fit_members_side_by_side {
    use super::*;
    use serde_json::json;

    /// [`fit_members`] as it was: every end of `fits` fitted in turn. `swapped` names each fitted face for the other end
    /// (`corner_end` for `corner_start`), to show the parity fingerprint tells roles apart.
    fn fit_members_reference(
        segments: &[(String, Vec3, Vec3)],
        regions: &[Region2],
        placed: &dyn Fn(usize, Vec3) -> Plane,
        ends: &[[Option<CutEnd>; 2]],
        fits: &[Fit],
        (out, crossed, dropped): (&mut [Option<Traced>], &[bool], &mut [bool]),
        (coped, gap): (bool, f64),
        swapped: bool,
    ) -> Result<()> {
        let no_member = |m: usize| DocError::Invalid(format!("no member {m}"));
        let mut tools: HashMap<(usize, u64), kernel::Body> = HashMap::new();
        let gap_of = |f: &Fit| f.gap.unwrap_or(gap);
        for f in fits {
            for &t in &f.against {
                if let std::collections::hash_map::Entry::Vacant(slot) = tools.entry((t, gap_of(f).to_bits())) {
                    slot.insert(member_tool(segments, regions, placed, ends, t, coped, gap_of(f))?.body);
                }
            }
        }
        let inside = regions.first().map(|r| r.interior_point()).ok_or_else(|| DocError::Invalid("the member profile has no area".into()))?;
        for f in fits {
            if dropped.get(f.member) == Some(&true) {
                continue;
            }
            let (id, a, b) = segments.get(f.member).ok_or_else(|| no_member(f.member))?;
            let (end, toward) = if f.at_start { (*a, *a - *b) } else { (*b, *b - *a) };
            let middle = placed(f.member, (*a + *b) * 0.5).to_world(inside);
            let end_role = if f.at_start != swapped { "corner_start" } else { "corner_end" };
            let named: Vec<Traced> = f
                .against
                .iter()
                .filter_map(|&t| {
                    let (body, line) = (tools.get(&(t, gap_of(f).to_bits()))?, &segments.get(t)?.0);
                    let roles = (0..body.face_count()).map(|k| vec![format!("{end_role}:{line}:face:{k}")]).collect();
                    Some(Traced::made(body.clone(), Some(roles)))
                })
                .collect();
            let against: Vec<&Traced> = named.iter().collect();
            let slot = out.get_mut(f.member).ok_or_else(|| no_member(f.member))?;
            let member = slot.take().ok_or_else(|| no_member(f.member))?;
            let crossing = crossed.get(f.member) == Some(&true);
            let fit = || {
                if crossing {
                    frame_multi_trim::fit_piece_end(&member, end, toward, middle, &against, (gap_of(f), true), id)
                } else {
                    frame_multi_trim::fit_end(&member, end, toward, middle, &against, (gap_of(f), true), id).map(Some)
                }
            };
            *slot = fit().or_else(|_| frame_multi_trim::with_exact_reach(fit))?;
            if let (true, None, Some(d)) = (crossing, slot.as_ref(), dropped.get_mut(f.member)) {
                *d = true;
            }
        }
        Ok(())
    }

    /// A 40 x 40 x 3 rectangular tube.
    fn rect() -> Vec<Region2> {
        vec![serde_json::from_value::<frame::Profile>(json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3})).unwrap().region().unwrap()]
    }

    /// An Auto frame of `lines` on XY as it is laid out before its ends are fitted: its pieces, their axes and profile
    /// points, their cut ends, the fits, which pieces a crossing cut, and each piece cut at its corners.
    struct Laid {
        segs: Vec<(String, Vec3, Vec3)>,
        axes: Vec<Axes>,
        ats: Vec<Vec2>,
        ends: Vec<[Option<CutEnd>; 2]>,
        fits: Vec<Fit>,
        crossed: Vec<bool>,
        cut: Vec<Option<Traced>>,
    }

    /// `lines` laid out as [`Laid`] says; `None` where the layout refuses them.
    fn laid(lines: &[Line], regions: &[Region2], coped: bool, gap: f64) -> Option<Laid> {
        let point = |p: [f64; 2]| Vec3::new(p[0], p[1], 0.0);
        let segs: Vec<(String, Vec3, Vec3)> = lines.iter().enumerate().map(|(k, [a, b])| (format!("l{}", k + 1), point(*a), point(*b))).collect();
        let planes = vec![Some((Vec3::Z, Vec3::X)); segs.len()];
        let drawn: Vec<usize> = (0..segs.len()).collect();
        let plan = frame_layout::plan(&segs, &planes, &drawn, &|_, _| true, &|_, _| true, &[]).ok()?;
        let crossed = cut_pieces(&plan);
        let (segs, _, drawn) = pieced(segs, planes, drawn, Some(&plan)).ok()?;
        let axes: Vec<Axes> = segs.iter().map(|(_, a, b)| frame::member_axes(*b - *a, 0.0, frame::UpAxis::Z)).collect::<Option<_>>()?;
        let ats = vec![Vec2::ZERO; segs.len()];
        let (ends, fits, cut) = {
            let placed = placer(&axes, &ats);
            let ((ends, copes), fits) = auto_ends(&segs, regions, &placed, plan, (Some(Vec3::X), &drawn), coped, gap).ok()?;
            let cut = cut_members(&segs, regions, (&placed, &|_, _| None), &ends, copes, Faces::default()).ok()?;
            (ends, fits, cut)
        };
        Some(Laid { segs, axes, ats, ends, fits, crossed, cut })
    }

    /// A body's geometry to the bit: its counts, its box and each edge's faces and points.
    fn shape_bits(body: &kernel::Body) -> String {
        let at = |p: Vec3| [p.x, p.y, p.z].map(f64::to_bits);
        let bounds = body.exact_bounds().ok().map(|b| [at(b.min), at(b.max)]);
        let edges: Vec<(Vec<u32>, Vec<[u64; 3]>)> =
            body.edge_faces_and_points().into_iter().map(|(faces, points)| (faces, points.into_iter().map(at).collect())).collect();
        let counts = (body.face_count(), body.edge_count(), body.vertex_count());
        format!("{counts:?} {bounds:?} {edges:?}")
    }

    /// A body to the bit: its geometry ([`shape_bits`]), and each face's name, whether it follows exact history, its
    /// synonyms and its aliases, as one Frame Member feature names them from the body's lineage, under one body name.
    fn body_bits(t: &Option<Traced>) -> Option<String> {
        let t = t.as_ref()?;
        let feature: Feature = serde_json::from_value(json!({"id": 7, "name": "Frame", "type": "frame_member", "path_sketch": 1,
            "profile": {"source": "library", "profile": {"kind": "rect_tube", "width": "40", "height": "40", "wall": "3"}}}))
        .unwrap();
        let origin = crate::naming::NamingOrigin { feature, before: std::sync::Arc::new(ModelState::default()), depth: 1, mats: Vec::new() };
        let mut body = ModelBody::new("Member".into(), t.body.clone(), 7);
        body.names = crate::naming::NameCell::traced(Some(std::sync::Arc::new(origin)), t.lineage.clone().map(std::sync::Arc::new));
        let names = crate::naming::names(&body);
        let faces: Vec<(&String, bool, Option<(&[String], &[String])>)> = names
            .faces
            .iter()
            .enumerate()
            .map(|(k, name)| (name, names.verified(k), names.info.get(k).map(|i| (i.synonyms.as_slice(), i.aliases.as_slice()))))
            .collect();
        Some(format!("{} {faces:?}", shape_bits(&t.body)))
    }

    /// The result, each member to the bit and which were dropped (none of either on an error).
    type Outcome = (std::result::Result<(), String>, Vec<Option<String>>, Vec<bool>);

    /// The reference's and [`fit_members`]' fits of `fits` on `l`, from the members `out` and `dropped`, which must
    /// agree; [`fit_members`]'.
    fn parity(l: &Laid, regions: &[Region2], fits: &[Fit], (out, dropped): (&[Option<Traced>], &[bool]), (coped, gap): (bool, f64)) -> Outcome {
        let run = |reference: bool| -> Outcome {
            let (mut out, mut dropped) = (out.to_vec(), dropped.to_vec());
            let placed = placer(&l.axes, &l.ats);
            let members = (&mut out[..], &l.crossed[..], &mut dropped[..]);
            let result = if reference {
                fit_members_reference(&l.segs, regions, &placed, &l.ends, fits, members, (coped, gap), false)
            } else {
                fit_members(&l.segs, regions, &placed, &l.ends, fits, members, (coped, gap, true))
            };
            match result {
                Ok(()) => (Ok(()), out.iter().map(body_bits).collect(), dropped),
                Err(e) => (Err(e.to_string()), Vec::new(), Vec::new()),
            }
        };
        let before = run(true);
        let after = run(false);
        assert_eq!(before, after);
        after
    }

    /// `l`'s own fits from its members as cut at their corners, none dropped.
    fn as_laid(l: &Laid, regions: &[Region2], (coped, gap): (bool, f64)) -> Outcome {
        parity(l, regions, &l.fits, (&l.cut, &vec![false; l.segs.len()]), (coped, gap))
    }

    #[test]
    fn a_ladders_rungs_fit_as_one_by_one() {
        let regions = rect();
        let cases = [(false, 0.0), (false, 2.0), (true, 0.0)];
        std::thread::scope(|scope| {
            let handles: Vec<_> = cases
                .into_iter()
                .map(|(coped, gap)| {
                    let regions = &regions;
                    std::thread::Builder::new()
                        .stack_size(8 * 1024 * 1024)
                        .spawn_scoped(scope, move || {
                            let l = laid(&ladder(6), regions, coped, gap).unwrap();
                            // Each rung's two ends on the rails' middles.
                            assert_eq!(l.fits.len(), 12, "{:?}", l.fits);
                            let (result, out, _) = as_laid(&l, regions, (coped, gap));
                            assert_eq!(result, Ok(()));
                            // The rails have no cut end, so no body yet ([`cut_members`]); every rung is fitted.
                            assert!(l.fits.iter().all(|f| out[f.member].is_some()), "{out:?}");
                            assert_ne!(out, l.cut.iter().map(body_bits).collect::<Vec<_>>(), "nothing was fitted");
                            // Each rung's faces are named, from history, for both of its fitted ends.
                            for f in &l.fits {
                                let names = out[f.member].as_deref().unwrap_or_default();
                                assert!(names.contains("corner_start:") && names.contains("corner_end:"), "{names}");
                            }
                        })
                        .unwrap()
                })
                .collect();
            for h in handles {
                h.join().unwrap();
            }
        });
    }

    #[test]
    fn a_swapped_end_role_changes_the_fingerprint() {
        // The old loop naming each fitted face for the other end: the same geometry, other face names, which the
        // fingerprint the parity tests compare tells apart.
        let regions = rect();
        let l = laid(&ladder(6), &regions, false, 0.0).unwrap();
        let fitted = |swapped: bool| {
            let (mut out, mut dropped) = (l.cut.clone(), vec![false; l.segs.len()]);
            let placed = placer(&l.axes, &l.ats);
            let members = (&mut out[..], &l.crossed[..], &mut dropped[..]);
            fit_members_reference(&l.segs, &regions, &placed, &l.ends, &l.fits, members, (false, 0.0), swapped).unwrap();
            out
        };
        let (plain, swapped) = std::thread::scope(|scope| {
            let h1 = std::thread::Builder::new().stack_size(16 * 1024 * 1024).spawn_scoped(scope, || fitted(false)).unwrap();
            let h2 = std::thread::Builder::new().stack_size(16 * 1024 * 1024).spawn_scoped(scope, || fitted(true)).unwrap();
            (h1.join().unwrap(), h2.join().unwrap())
        });
        let shapes = |out: &[Option<Traced>]| out.iter().map(|t| t.as_ref().map(|t| shape_bits(&t.body))).collect::<Vec<_>>();
        assert_eq!(shapes(&plain), shapes(&swapped));
        for f in &l.fits {
            assert_ne!(body_bits(&plain[f.member]), body_bits(&swapped[f.member]), "member {}", f.member);
        }
    }

    #[test]
    fn crossed_pieces_fit_and_drop_as_one_by_one() {
        // Rungs crossing a middle rail, each starting 10 mm short of the bottom rail's far side: its pieces are fitted to
        // the middle rail, and the stub inside the bottom rail is a piece of its own.
        let regions = rect();
        let mut lines: Vec<Line> = vec![[[0.0, 0.0], [1400.0, 0.0]], [[0.0, 500.0], [1400.0, 500.0]], [[0.0, 250.0], [1400.0, 250.0]]];
        lines.extend((1..=6).map(|k| [[200.0 * f64::from(k), -10.0], [200.0 * f64::from(k), 500.0]]));
        std::thread::scope(|scope| {
            let handles: Vec<_> = [0.0, 1.5]
                .into_iter()
                .map(|gap| {
                    let (regions, lines) = (&regions, &lines);
                    std::thread::Builder::new()
                        .stack_size(8 * 1024 * 1024)
                        .spawn_scoped(scope, move || {
                            let l = laid(lines, regions, false, gap).unwrap();
                            assert!(l.crossed.contains(&true), "{:?}", l.crossed);
                            let (result, _, _) = as_laid(&l, regions, (false, gap));
                            assert_eq!(result, Ok(()));
                        })
                        .unwrap()
                })
                .collect();
            for h in handles {
                h.join().unwrap();
            }
        });
    }

    /// Random frames on a coarse grid, so that lines end on others, cross, overlap and repeat; some refused.
    #[test]
    fn random_frames_fit_as_one_by_one() {
        let mut seed = 0x2862_6d0c_5eed_0001_u64;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let regions = rect();
        let cases: Vec<(Vec<Line>, bool, f64)> = (0..12)
            .map(|_| {
                let count = 3 + next(5);
                let mut lines: Vec<Line> = Vec::new();
                while (lines.len() as u64) < count {
                    let a = [100.0 * next(7) as f64, 100.0 * next(7) as f64];
                    let b = [100.0 * next(7) as f64, 100.0 * next(7) as f64];
                    if a != b {
                        lines.push([a, b]);
                    }
                }
                let coped = next(2) == 0;
                let gap = [0.0, 1.0, 2.5][next(3) as usize];
                (lines, coped, gap)
            })
            .collect();
        let workers = std::thread::available_parallelism().map_or(1, usize::from).min(cases.len());
        let next_idx = std::sync::atomic::AtomicUsize::new(0);
        let fitted: usize = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    let next_idx = &next_idx;
                    let cases = &cases;
                    let regions = &regions;
                    std::thread::Builder::new()
                        .stack_size(8 * 1024 * 1024)
                        .spawn_scoped(scope, move || {
                            let mut local = 0usize;
                            loop {
                                let i = next_idx.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                let Some((lines, coped, gap)) = cases.get(i) else { break };
                                let Some(l) = laid(lines, regions, *coped, *gap) else { continue };
                                let (result, _, _) = as_laid(&l, regions, (*coped, *gap));
                                local += usize::from(result.is_ok() && !l.fits.is_empty());
                            }
                            local
                        })
                        .expect("spawn random frame worker")
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).sum()
        });
        assert!(fitted > 0, "no random frame was fitted");
    }

    #[test]
    fn the_first_fit_to_fail_is_the_error() {
        let regions = rect();
        let l = laid(&ladder(6), &regions, false, 0.0).unwrap();
        let none = vec![false; l.segs.len()];
        let fail = |fits: &[Fit], out: &[Option<Traced>], regions: &[Region2]| {
            let (result, _, _) = parity(&l, regions, fits, (out, &none), (false, 0.0));
            result.unwrap_err()
        };
        // Two members with no body: the one fitted first in `fits` names the error, whichever thread fails first.
        let (first, later) = (l.fits[1].member, l.fits[l.fits.len() - 1].member);
        assert_ne!(first, later);
        let mut out = l.cut.clone();
        out[later] = None;
        out[first] = None;
        assert_eq!(fail(&l.fits, &out, &regions), format!("no member {first}"));
        // A member that isn't there, last or first; a tool of one that isn't there; a profile with no area.
        let stray = Fit { member: 999, at_start: true, against: vec![0], gap: None, coped: None };
        let mut fits = l.fits.clone();
        fits.push(stray.clone());
        fail(&fits, &l.cut, &regions);
        fits.insert(0, stray);
        fail(&fits, &l.cut, &regions);
        let mut fits = l.fits.clone();
        fits[5].against.push(999);
        fail(&fits, &l.cut, &regions);
        fail(&l.fits, &l.cut, &[]);
    }

    #[test]
    fn dropped_members_odd_gaps_and_no_fits_match() {
        let regions = rect();
        let l = laid(&ladder(6), &regions, false, 0.0).unwrap();
        let m = l.fits[0].member;
        std::thread::scope(|scope| {
            let h_dropped = std::thread::Builder::new()
                .stack_size(8 * 1024 * 1024)
                .spawn_scoped(scope, || {
                    // A member already dropped keeps its body as it was.
                    let mut dropped = vec![false; l.segs.len()];
                    dropped[m] = true;
                    let (result, out, gone) = parity(&l, &regions, &l.fits, (&l.cut, &dropped), (false, 0.0));
                    assert_eq!(result, Ok(()));
                    assert_eq!(out[m], body_bits(&l.cut[m]));
                    assert!(gone[m]);
                })
                .unwrap();
            let odd_handles: Vec<_> = [(f64::NAN, true), (f64::NAN, false), (-0.0, true), (-0.0, false)]
                .into_iter()
                .map(|(odd, per_fit)| {
                    let (l, regions) = (&l, &regions);
                    std::thread::Builder::new()
                        .stack_size(8 * 1024 * 1024)
                        .spawn_scoped(scope, move || {
                            if per_fit {
                                let fits: Vec<Fit> = l.fits.iter().map(|f| Fit { gap: Some(odd), ..f.clone() }).collect();
                                parity(l, regions, &fits, (&l.cut, &vec![false; l.segs.len()]), (false, 0.0))
                            } else {
                                parity(l, regions, &l.fits, (&l.cut, &vec![false; l.segs.len()]), (false, odd))
                            }
                        })
                        .unwrap()
                })
                .collect();
            // No fits: nothing changes.
            let (result, out, _) = parity(&l, &regions, &[], (&l.cut, &vec![false; l.segs.len()]), (false, 0.0));
            assert_eq!((result, out), (Ok(()), l.cut.iter().map(body_bits).collect()));
            h_dropped.join().unwrap();
            let odd_out: Vec<_> = odd_handles.into_iter().map(|h| h.join().unwrap()).collect();
            for (odd, pair) in [f64::NAN, -0.0].into_iter().zip(odd_out.as_chunks::<2>().0) {
                assert_eq!(pair[0], pair[1]);
                assert!(odd.is_nan() || pair[0].0.is_ok(), "{:?}", pair[0].0);
            }
        });
    }
}
