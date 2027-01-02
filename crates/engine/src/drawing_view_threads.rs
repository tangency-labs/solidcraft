//! A drawing view's cosmetic threads (#13050): each shown body's threads, drawn by ISO 6410's
//! convention where the view drew their crests ([`thread_lines::on_paper`] pairs them). A modelled
//! thread leaves no cosmetic record, so it draws only its own edges.

use solidcore_record::Seg2;
use solidcraft_doc::drawing::thread_lines::{self, Drawn, Thread, ThreadPiece};
use solidcraft_geom::Aabb2;
use solidcraft_geom::drawing_view::ViewFrame;

use super::ShownSet;
use super::lines::{ViewLine, near};

/// One cosmetic thread's lines in a view, on paper.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadLine {
    /// The index of the body among the shown set's.
    pub shown: usize,
    /// The body is a reference part.
    pub reference: bool,
    pub pieces: Vec<ThreadPiece>,
}

// Keep paths and the visibility order intact. A matching arc needs its centre
// near the crest centre; a matching line needs both ends on the crest. One end
// per segment is therefore enough to rule out a whole block of paths.
const BLOCK: usize = 8;

fn anchors(block: &[Drawn<'_>]) -> Aabb2 {
    block
        .iter()
        .flat_map(|d| d.path)
        .filter_map(|s| match *s {
            Seg2::Arc { center, .. } => Some(center),
            Seg2::Line { a, .. } => Some(a),
            _ => None,
        })
        .collect()
}

// Use the very same paper crests as on_paper. A side-on continuation arbitrarily
// far beyond either end can still decide a limit line. Only bound its constant
// coordinate, and leave diagonal crests to the full scan.
fn window(frame: &ViewFrame, crest: &[Seg2], near_mm: f64) -> Option<Aabb2> {
    let pad = 4.0 * near_mm.max(1e-9);
    match crest {
        [circle] => {
            let Seg2::Arc { center, radius, .. } = frame.seg_to_paper(circle) else { return None };
            Some(Aabb2 { min: center, max: center }.inflated(radius + pad))
        }
        [first, second] => {
            let (Seg2::Line { a, b }, Seg2::Line { a: c, b: d }) = (frame.seg_to_paper(first), frame.seg_to_paper(second)) else { return None };
            let mut bounds = Aabb2::from_iter([a, b, c, d]).inflated(pad);
            if a.x == b.x && c.x == d.x {
                (bounds.min.y, bounds.max.y) = (f64::NEG_INFINITY, f64::INFINITY);
            } else if a.y == b.y && c.y == d.y {
                (bounds.min.x, bounds.max.x) = (f64::NEG_INFINITY, f64::INFINITY);
            } else {
                return None;
            }
            Some(bounds)
        }
        _ => None,
    }
}

// Keep the exact input order. Stop using the index for this body if a
// thread would copy most of the paths (e.g. coincident holes).
fn nearby<'a, 'p>(w: Aabb2, blocks: &mut Vec<Aabb2>, drawn: &'a [Drawn<'p>], local: &'a mut Vec<Drawn<'p>>) -> &'a [Drawn<'p>] {
    if blocks.iter().take(BLOCK).all(|b| b.meets(&w)) {
        blocks.clear();
        return drawn;
    }
    local.clear();
    for (bounds, chunk) in blocks.iter().zip(drawn.chunks(BLOCK)) {
        if bounds.meets(&w) {
            // Bound temporary copies even for interleaved or scattered paths.
            if local.len() + chunk.len() > drawn.len() / 4 {
                blocks.clear();
                return drawn;
            }
            local.extend_from_slice(chunk);
        }
    }
    local
}

/// The threads of the bodies `shown` holds, in the view `frame` places on paper, paired with the
/// `lines` the view drew of each body, sampled from meshes asked for chords of `model_chord_mm`. A
/// thread whose crest the view drew nowhere draws nothing; so does a mesh body's.
pub fn threads(shown: &ShownSet, frame: &ViewFrame, lines: &[ViewLine], model_chord_mm: f64) -> Vec<ThreadLine> {
    let mut scan = shown.state.threads.as_slice();
    if scan.is_empty() || lines.is_empty() || shown.bodies.is_empty() {
        return Vec::new();
    }

    // A plate with many holes only needs one pass. For many placements, index borrowed
    // records by their world body name, in record order. Leave small views allocation-free here.
    let mut by_body: Vec<&solidcraft_doc::ThreadInfo> = Vec::new();
    if shown.bodies.len() >= 24 && scan.len() >= 8 {
        by_body.extend(scan);
        by_body.sort_by_key(|t| t.body.as_str());
        scan = &[];
    }

    // Regular views group each body's lines. Cut faces need not arrive in that order.
    let grouped = shown.bodies.len() > 1 && lines.is_sorted_by_key(|line| line.shown);
    let mut rest = lines;
    let mut drawn = Vec::new();
    let mut blocks = Vec::new();
    let mut local = Vec::new();
    let factor = frame.scale().factor();
    let mut out = Vec::new();
    for (at, one) in shown.bodies.iter().enumerate() {
        let Some(body) = shown.body(one).filter(|b| !b.body.is_mesh()) else { continue };
        let start = by_body.partition_point(|t| t.body < body.name);
        let records = by_body[start..].iter().copied().take_while(|t| t.body == body.name);
        let mut own = records.chain(scan.iter().filter(|t| t.body == body.name)).peekable();
        if own.peek().is_none() {
            continue;
        }
        let batch = if grouped {
            rest = &rest[rest.partition_point(|l| l.shown < at)..];
            let (batch, tail) = rest.split_at(rest.partition_point(|l| l.shown == at));
            rest = tail;
            batch
        } else {
            lines
        };
        drawn.clear();
        drawn.extend(batch.iter().filter(|l| l.shown == at).flat_map(|l| l.pieces.iter().map(|p| Drawn { visibility: p.visibility, path: &p.path })));
        if drawn.is_empty() {
            continue;
        }
        blocks.clear();
        // Build the block bounds lazily: some views have no drawable threads.
        let mut index = drawn.len() >= 128 && own.clone().nth(7).is_some();
        for thread in own.filter_map(Thread::of) {
            // The crest's lines lie off it by up to the chord's sag, as their arcs' cut points do.
            let near_mm = near(model_chord_mm, thread.crest_radius.max(thread.root_radius)) * factor;
            let mut candidates = drawn.as_slice();
            if index {
                let Some(projection) = thread_lines::thread_lines(&frame.basis(), &thread) else { continue };
                if let Some(w) = window(frame, &projection.crest, near_mm) {
                    if blocks.is_empty() {
                        blocks.extend(drawn.chunks(BLOCK).map(anchors));
                    }
                    candidates = nearby(w, &mut blocks, &drawn, &mut local);
                    index = !blocks.is_empty();
                }
            }
            if candidates.is_empty() {
                continue;
            }
            let pieces = thread_lines::on_paper(frame, &thread, candidates, near_mm);
            if !pieces.is_empty() {
                out.push(ThreadLine { shown: at, reference: one.reference, pieces });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::{Vec2, Vec3};
    use solidcraft_doc::ThreadInfo;
    use solidcraft_doc::drawing::thread_lines::ThreadStroke;
    use solidcraft_geom::UnitVec3;
    use solidcraft_geom::drawing_view::{NamedView, Scale};
    use solidcraft_geom::hlr::Visibility::{Hidden, Visible};
    use solidcraft_geom::hlr::{Source, Visibility};
    use solidcraft_geom::section::CurveAccuracy;
    use std::sync::Arc;

    #[test]
    fn a_distant_collinear_crest_can_still_give_a_hidden_limit() {
        let frame = ViewFrame::new(NamedView::Front.basis(), Scale::new(1.0, 1.0).unwrap(), Vec2::ZERO, Vec2::ZERO).unwrap();
        let thread = Thread {
            axis_point: Vec3::ZERO,
            axis: UnitVec3::new(Vec3::Z).unwrap(),
            start: 0.0,
            end: 12.0,
            crest_radius: 3.4,
            root_radius: 4.0,
            internal: true,
            limits: [false; 2],
        };
        let line = |x, a, b| Seg2::Line { a: Vec2::new(x, a), b: Vec2::new(x, b) };
        let unrelated = [line(40.0, 0.0, 12.0)];
        let crest = [line(3.4, 0.0, 12.0)];
        let beyond = [line(3.4, 100.0, 101.0)];
        let mut drawn = vec![Drawn { visibility: Visible, path: &unrelated }; 16 * BLOCK];
        drawn[0] = Drawn { visibility: Hidden, path: &crest };
        drawn[15 * BLOCK] = Drawn { visibility: Visible, path: &beyond };
        let mut blocks: Vec<_> = drawn.chunks(BLOCK).map(anchors).collect();
        let mut local = Vec::new();
        let near_mm = 0.02;
        let projection = thread_lines::thread_lines(&frame.basis(), &thread).unwrap();
        let kept = nearby(window(&frame, &projection.crest, near_mm).unwrap(), &mut blocks, &drawn, &mut local);
        assert_eq!(kept.len(), 2 * BLOCK);
        let pieces = thread_lines::on_paper(&frame, &thread, kept, near_mm);
        assert_eq!(pieces, thread_lines::on_paper(&frame, &thread, &drawn, near_mm));
        assert!(pieces.iter().any(|p| p.stroke == ThreadStroke::Limit && p.visibility == Hidden));
    }

    #[test]
    fn cosmetic_threads_keep_placement_visibility_and_record_order() {
        let (session, _) = crate::drawing_scene::tests::two_cubes();
        let mut set = crate::drawing_view::shown(&session).unwrap();
        set.bodies[1].reference = true;
        let frame = ViewFrame::new(NamedView::Top.basis(), Scale::new(1.0, 1.0).unwrap(), Vec2::ZERO, Vec2::ZERO).unwrap();
        let mut lines = Vec::new();
        // Both placements have crests at the same positions, but only the first is visible.
        for (shown, visibility) in [Visibility::Visible, Visibility::Hidden].into_iter().enumerate() {
            let name = set.body(&set.bodies[shown]).unwrap().name.clone();
            for x in [20.0, 0.0, 30.0, 10.0] {
                let info = ThreadInfo {
                    feature: 1,
                    body: name.clone(),
                    designation: "M8".into(),
                    major_diameter: 8.0,
                    radius: 3.4,
                    pitch: 1.25,
                    internal: true,
                    axis_point: Vec3::new(x, 0.0, 0.0),
                    axis: UnitVec3::new(Vec3::Z).unwrap(),
                    start: 0.0,
                    end: 12.0,
                    form: Default::default(),
                    hand: Default::default(),
                    starts: 1,
                };
                Arc::make_mut(&mut set.state).threads.push(info);
                let arc = Seg2::Arc { center: Vec2::new(x, 0.0), radius: 3.4, start: 0.0, sweep: std::f64::consts::TAU };
                let piece = crate::drawing_view::Piece { visibility, path: vec![arc], accuracy: CurveAccuracy::Analytic };
                lines.push(ViewLine { shown, reference: shown == 1, source: Source::Edge { edge: 0, tangent: false }, pieces: vec![piece] });
            }
        }
        let expected = threads(&set, &frame, &lines, 0.01);
        assert_eq!(expected.len(), 8);
        for t in &expected {
            assert_eq!(t.reference, t.shown == 1);
            assert_eq!(t.pieces[0].visibility, if t.reference { Visibility::Hidden } else { Visibility::Visible });
        }
        // More placements enable the record index. None of them has any lines.
        set.bodies.resize(24, set.bodies[0].clone());
        assert_eq!(threads(&set, &frame, &lines, 0.01), expected);
        lines.rotate_left(2);
        assert_eq!(threads(&set, &frame, &lines, 0.01), expected);
    }
}
