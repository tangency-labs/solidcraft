//! Floating welds (T79) on the model: their sketch path read from a state, which the weld crate
//! does not see, and handed to its builder; and Tangent Chain on a sketch's 3D curves, which
//! follows them as that path does.
use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;

use crate::ModelState;
use crate::weld::{WeldPath, WeldPick, WeldSettings};
use crate::weld_build::{BuiltWeld, WeldBuildRefusal};
use crate::weld_float::FloatPath;
use crate::weld_symbol_place::Tie;

/// What a floating weld follows on `state`: its sketch curves chained and its contours' outlines,
/// with the sketch's normal, the weld's up (Q19). `None` for a weld picked on parts.
pub fn float_path(s: &WeldSettings, state: &ModelState) -> Option<Result<FloatPath, WeldBuildRefusal>> {
    let path = s.path.as_ref()?;
    let chained = state.sketch(path.sketch).filter(|_| s.tangent_chain).map(|solved| chained_path(path, &solved.sketch));
    Some(crate::eval::weld_path(state, chained.as_ref().unwrap_or(path)).map_err(|e| WeldBuildRefusal::Path(e.to_string())))
}

/// `path` with Tangent Chain on (FP06, FP30): each curve it names brings every curve of `sketch`
/// that carries it on smoothly, as the Weld panel adds them while picking; read afresh at each
/// build, so the weld follows the chain as the sketch changes. Each curve is taken once.
fn chained_path(path: &WeldPath, sketch: &solidcraft_sketch::Sketch) -> WeldPath {
    let tolerance = solidcraft_geom::TANGENT_CHAIN;
    let mut curves: Vec<String> = Vec::new();
    for id in &path.curves {
        let chain = match sketch.curve_index(id) {
            Some(start) => sketch.tangent_chain(start, tolerance).into_iter().filter_map(|c| sketch.curves.get(c)).map(|c| c.id.clone()).collect(),
            None => wire_tangent_chain(sketch, id, tolerance),
        };
        for id in chain {
            if !curves.contains(&id) {
                curves.push(id);
            }
        }
    }
    WeldPath { curves, ..path.clone() }
}

/// Tangent Chain on a weld picked on parts (FO44): each edge picked brings every edge of its part
/// that runs on from it smoothly ([`crate::ModelBody::curve_chain`]; a fillet's [`fillet_chain`]), added to its pick group by
/// part, index and middle, as the Weld panel adds them while picking. An edge already picked is
/// not added again, so the panel's own list comes back as it is. A fillet's faces are swapped for
/// the foot edge they name first, where that edge runs on ([`crate::weld_build::chain_face_picks`]).
pub fn chain_edge_picks(s: &mut WeldSettings, state: &ModelState) {
    if !s.tangent_chain {
        return;
    }
    let parts: Vec<(&str, &solidcraft_kernel::Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    crate::weld_build::chain_face_picks(s, &parts);
    let fillet = s.weld_type == "fillet";
    for picks in s.picks.values_mut() {
        let mut more: Vec<WeldPick> = Vec::new();
        for pick in picks.iter().filter(|p| p.edge.is_some()) {
            let (Some(name), Some(index)) = (&pick.body, pick.index) else { continue };
            let Some(body) = state.body(name).filter(|b| !b.body.is_mesh()) else { continue };
            let chain = if fillet { fillet_chain(state, name, index) } else { body.curve_chain(index).into_iter().map(|i| (i, None)).collect() };
            for (i, open) in chain.into_iter().skip(1) {
                let taken = |p: &WeldPick| p.body.as_ref() == Some(name) && p.index == Some(i);
                if picks.iter().chain(&more).any(taken) {
                    continue;
                }
                let middle = || solidcraft_kernel::edge_middle(&body.body, i).ok().flatten().map(|mid| [mid.x, mid.y, mid.z]);
                let Some(at) = open.or_else(middle) else { continue };
                more.push(WeldPick {
                    point: None,
                    edge: Some(at),
                    face: None,
                    body: Some(name.clone()),
                    index: Some(i),
                    name: None,
                    from_edges: None,
                    source: None,
                });
            }
        }
        picks.extend(more);
    }
}

/// The edges Tangent Chain brings a fillet with edge `index` of part `name`, that one first: the edges it runs on into that
/// lie on a joint and are not wholly under another part, each with a place on it open to a bead
/// ([`crate::weld_build::open_edges`]). For the Weld panel's picks and a command's alike.
pub fn fillet_chain(state: &ModelState, name: &str, index: usize) -> Vec<(usize, Option<[f64; 3]>)> {
    let chain = state.body(name).map_or_else(|| vec![index], |body| body.curve_chain(index));
    let parts: Vec<(&str, &solidcraft_kernel::Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let own = parts.iter().position(|(part, _)| *part == name).unwrap_or(parts.len());
    crate::weld_build::open_edges(chain, own, &parts)
}

/// A seam clicked at the two ends of a run of sketch curves (SE16, AlexanderMech 18 Dec): the seam
/// follows those curves, as one picked as its path does, its clicks kept to name the sheet. Each
/// click within [`ON_CURVE_END`] of a curve's end; the curves met end to end from one click to the
/// other, each drawn (not construction) curve of one sketch once. Left as it is for any other
/// weld, or where no sketch runs so.
///
/// shortcut: where several curves go on from one end, the first drawn is followed; search the
/// branches if a guide sketch with forks turns up.
pub fn seam_clicks_on_sketch(s: &mut WeldSettings, state: &ModelState) {
    if s.weld_type != "seam" || s.path.is_some() {
        return;
    }
    let Some(line) = s.picks.get("line") else { return };
    let clicks: Vec<Vec3> = line.iter().filter_map(|p| p.face.or(p.point)).map(|q| Vec3::new(q[0], q[1], q[2])).collect();
    let [from, to] = clicks[..] else { return };
    for ss in &state.sketches {
        // each drawn curve's ends in the world
        let ends: Vec<(String, Vec3, Vec3)> = ss
            .sketch
            .curves
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.construction)
            .filter_map(|(ci, c)| {
                let segs = ss.sketch.segs(ci);
                Some((c.id.clone(), ss.plane.to_world(segs.first()?.start()), ss.plane.to_world(segs.last()?.end())))
            })
            .collect();
        let mut chain: Vec<String> = Vec::new();
        let (mut at, mut reach) = (from, ON_CURVE_END);
        while let Some((id, a, b)) = ends.iter().find(|(id, a, b)| !chain.contains(id) && (a.dist(at) <= reach || b.dist(at) <= reach)) {
            chain.push(id.clone());
            at = if a.dist(at) <= reach { *b } else { *a };
            // curves drawn end to end share their ends
            reach = 1e-6;
            if at.dist(to) <= ON_CURVE_END {
                s.path = Some(WeldPath { sketch: ss.feature, curves: chain, contours: Vec::new() });
                return;
            }
        }
    }
}

/// How near a click lies to a sketch curve's end to be on it (mm, [`seam_clicks_on_sketch`]).
const ON_CURVE_END: f64 = 0.5;

/// Whether the floating weld `s` has the same path on `was` as on `now`, so beads built on `was`
/// still hold: its parts are none, so a sketch edit changes only this. True for a weld picked on
/// parts.
pub fn same_float_path(s: &WeldSettings, was: &ModelState, now: &ModelState) -> bool {
    s.path.is_none() || float_path(s, was).map(Result::ok) == float_path(s, now).map(Result::ok)
}

/// Builds the floating weld `s` along its sketch path on `state`
/// ([`crate::weld_build::build_floating`]).
///
/// # Errors
/// [`WeldBuildRefusal::Picks`] for a weld with no path, [`WeldBuildRefusal::Path`] for a path not
/// in the model, and the builder's.
pub fn build_floating(s: &WeldSettings, state: &ModelState) -> Result<BuiltWeld, WeldBuildRefusal> {
    let path = float_path(s, state).ok_or(WeldBuildRefusal::Picks("a floating weld needs a path"))??;
    // a seam along a sketch curve on the top sheet (SE16): on the parts it lies on
    if s.weld_type == "seam" {
        let parts: Vec<(&str, &solidcraft_kernel::Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        let segs = path.paths.first().ok_or(WeldBuildRefusal::Picks("a seam weld along a sketch needs a curve"))?;
        return crate::weld_build::seam_along(s, &parts, segs);
    }
    crate::weld_build::build_floating(s, path)
}

/// Where a floating weld's symbol is drawn on `state` ([`crate::weld_symbol_place::float_tie`]).
/// None for a weld picked on parts, or a path that is not there.
pub fn float_tie(settings: &WeldSettings, state: &ModelState) -> Option<Tie> {
    crate::weld_symbol_place::float_tie(settings, &float_path(settings, state)?.ok()?)
}

/// Tangent Chain on a sketch's 3D curves: curve `start` with every 3D curve that carries it on
/// smoothly, in both directions, as [`solidcraft_sketch::Sketch::tangent_chain`] follows the flat
/// ones: each ends where the one before does (to 1e-6), turning no more than `tolerance` radians
/// there, and the chain stops where two curves both carry it on. `start` comes first; a closed or
/// unknown curve is a chain of its own.
pub fn wire_tangent_chain(sketch: &solidcraft_sketch::Sketch, start: &str, tolerance: f64) -> Vec<String> {
    const MEETS: f64 = 1e-6;
    /// Where a curve ends, and the way out past it.
    type WireEnd = (Vec3, Vec3);
    let ends = |wire: &solidcraft_sketch::Wire| -> Option<[WireEnd; 2]> {
        let piece = crate::eval::wire_piece(wire).ok()?;
        let segs = solidcraft_kernel::path_segs(&solidcraft_kernel::PointPath { pieces: vec![piece] }).ok()?;
        let (first, last) = (segs.first()?, segs.last()?);
        Some([(first.start(), -first.tangents()?.0), (last.end(), last.tangents()?.1)])
    };
    let mut chain = vec![start.to_string()];
    let Some(wire) = sketch.wires.iter().find(|w| w.id == start) else { return chain };
    let Some(own) = ends(wire).filter(|[a, b]| a.0.dist(b.0) > MEETS) else { return chain };
    // (a world curve and one that follows its component do not share coordinates)
    let others: Vec<(&str, [WireEnd; 2])> =
        sketch.wires.iter().filter(|w| w.id != start && w.space == wire.space).filter_map(|w| Some((w.id.as_str(), ends(w)?))).collect();
    // two unit ways out that run on into each other add to no more than this
    let straight = 2.0 * (tolerance / 2.0).det_sin();
    for mut end in own {
        loop {
            let carries_on = |(id, [a, b]): &(&str, [WireEnd; 2])| {
                let on = |p: &WireEnd| p.0.dist(end.0) <= MEETS && p.1.dist(-end.1) <= straight;
                let far = if on(a) { b } else { on(b).then_some(a)? };
                (!chain.iter().any(|c| c == id)).then(|| (id.to_string(), *far))
            };
            let next: Vec<(String, WireEnd)> = others.iter().filter_map(carries_on).collect();
            let [(id, far)] = &next[..] else { break };
            chain.push(id.clone());
            end = *far;
        }
    }
    chain
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use solidcraft_kernel::{PathSeg, api};

    /// A kernel that sweeps along lines and arcs (the probe's box stands for what it sweeps) but takes
    /// no body in the neutral model. The one of its two calls named `stops` is stopped by the user.
    #[derive(Debug)]
    struct Sweeps {
        stops: Option<&'static str>,
    }

    impl api::HeldKernel for Sweeps {
        fn backend(&self) -> api::BackendId {
            api::BackendId(solidcraft_kernel_probe::NAME)
        }

        fn from_neutral(&self, _given: &api::NeutralBody) -> Option<Result<api::HandedOver, api::BackendError>> {
            Some(Err(if self.stops == Some("from_neutral") {
                api::BackendError::Cancelled("the weld".into())
            } else {
                api::BackendError::Failed("no splines here".into())
            }))
        }

        fn sweep(
            &self,
            _plane: &api::Plane,
            _region: &api::Region2,
            _path: &[PathSeg],
            _options: &api::SweepOptions,
        ) -> Option<Result<std::sync::Arc<dyn api::HeldBody>, api::BackendError>> {
            if self.stops == Some("sweep") {
                return Some(Err(api::BackendError::Cancelled("the weld".into())));
            }
            let made = solidcraft_kernel_probe::ProbeBox::new([0.0; 3], [1.0; 3]).unwrap();
            Some(Ok(std::sync::Arc::new(made)))
        }
    }

    /// A bead along a run of many pieces is one solid of few faces, square or with shaped ends. A
    /// design's own kernel that does not take that solid builds the bead in pieces itself, and the
    /// weld says so with the kernel's reason; one that builds no pieces either refuses the weld. No
    /// bead of solidcore's is put in the design, and a stopped weld goes on with nothing.
    #[test]
    fn a_bead_the_design_s_kernel_does_not_take_whole_is_built_in_pieces_with_a_word() {
        use crate::weld_float::{FloatNote, FloatRefusal, FloatSection, float_weld_ended};
        use solidcraft_kernel::held_kernel::WorkKernel;
        use solidcraft_kernel::{Contour, FillOptions, KernelError, bead::End};
        // A half turn of radius 50 in 40 pieces.
        let step = std::f64::consts::PI / 40.0;
        let turned = |k: i32| step * f64::from(k);
        let at = |k| Vec3::new(50.0 * turned(k).det_cos(), 50.0 * turned(k).det_sin(), 0.0);
        let arc = |k: i32| PathSeg::Arc { a: at(k), center: Vec3::new(0.0, 0.0, 0.0), axis: Vec3::new(0.0, 0.0, 1.0), angle: step };
        let path: Vec<PathSeg> = (0..40).map(arc).collect();
        let section = FloatSection::Fillet { legs: [6.0; 2], angle: std::f64::consts::FRAC_PI_2, flip_side: false, flip_up: false };
        let flat = FillOptions { run_out: None, face: Contour::Flat, second_face: None, depth: None };
        let bead = |ends| float_weld_ended(&path, [0.0, 0.0, 1.0], &section, &flat, ends);
        let square = || bead([End::Square; 2]);
        for (ends, faces) in [([End::Square; 2], 5), ([End::Taper; 2], 11)] {
            let own = bead(ends).unwrap();
            assert_eq!(own.welds.iter().map(solidcraft_kernel::Body::face_count).collect::<Vec<_>>(), [faces], "{ends:?}");
            assert!(own.notes.is_empty(), "{ends:?}: {:?}", own.notes);
        }
        let sweeps = |stops| WorkKernel::only(std::sync::Arc::new(Sweeps { stops }));
        let built = sweeps(None).run(square).unwrap();
        let holders: Vec<_> = built.welds.iter().map(|b| b.held_body().map(|h| h.backend().0)).collect();
        assert_eq!(holders, [Some(solidcraft_kernel_probe::NAME)]);
        assert!(matches!(built.notes.as_slice(), [FloatNote::InPieces { why }] if why.contains("no splines here")), "{:?}", built.notes);
        for stops in ["from_neutral", "sweep"] {
            let end = sweeps(Some(stops)).run(square).unwrap_err();
            assert!(matches!(end, FloatRefusal::Kernel(KernelError::Stopped(_))), "{stops}: {end}");
        }
        let probe = WorkKernel::only(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
        let refused = probe.run(square).unwrap_err();
        assert!(matches!(refused, FloatRefusal::Kernel(KernelError::Refused { .. })), "{refused}");
    }

    /// A sketch's 3D curves, drawn end to end: a line, an arc that leaves it tangent in a plane
    /// across the sketch's, a spline and a control point spline. A weld's path takes them as the arc
    /// and the splines they are, not their chords; Tangent Chain from the line or the arc takes both
    /// and stops at the corner after them.
    #[test]
    fn a_sketch_s_3d_curves_are_followed_as_drawn_and_chained() {
        use solidcraft_sketch::WireSpace::World;
        let v = Vec3::new;
        let mut sketch = solidcraft_sketch::Sketch::new();
        let way = v(0.0, 0.6, 0.8);
        let side = 50.0 * 0.5f64.sqrt();
        let start = v(40.0, 0.0, 0.0);
        // a quarter circle of radius 50 from the line's end along x toward `way`
        let end = start + v(50.0, 0.0, 0.0) + way * 50.0;
        let through = start + v(side, 0.0, 0.0) + way * (50.0 - side);
        let line = sketch.add_drawn_wire_in(&[v(0.0, 0.0, 0.0), start], World).unwrap();
        let arc = sketch.add_drawn_arc_in(&[end, through, start], World).unwrap();
        let on = [end, end + v(30.0, 0.0, 0.0), end + v(50.0, 20.0, 10.0), end + v(80.0, 20.0, 30.0)];
        let spline = sketch.add_drawn_wire_in(&on, World).unwrap();
        let tolerance = solidcraft_geom::TANGENT_CHAIN;
        let chain = |id: &str| wire_tangent_chain(&sketch, id, tolerance);
        assert_eq!(chain(&line), [line.clone(), arc.clone()]);
        assert_eq!(chain(&arc), [arc.clone(), line.clone()]);
        assert_eq!(chain(&spline), std::slice::from_ref(&spline), "a corner ends it");
        assert_eq!(chain("none"), ["none"], "an unknown curve alone");

        let segs = |id: &str| {
            let wire = sketch.wires.iter().find(|w| w.id == id).unwrap();
            solidcraft_kernel::path_segs(&solidcraft_kernel::PointPath { pieces: vec![crate::eval::wire_piece(wire).unwrap()] }).unwrap()
        };
        assert!(matches!(segs(&line)[..], [PathSeg::Line { .. }]));
        let [piece @ PathSeg::Arc { a, center, .. }] = segs(&arc)[..] else { panic!("the arc itself") };
        assert!((a.dist(center) - 50.0).abs() < 1e-9 && (piece.length().unwrap() - 25.0 * std::f64::consts::PI).abs() < 1e-9);
        assert_eq!(segs(&spline).iter().filter(|s| matches!(s, PathSeg::Bezier(_))).count(), 3, "a span between each two points");
        let controlled = sketch.add_drawn_control_in(&on, 3, World).unwrap();
        let wire = sketch.wires.iter().find(|w| w.id == controlled).unwrap();
        let piece = crate::eval::wire_piece(wire).unwrap();
        assert!(matches!(&piece, solidcraft_kernel::PointPiece::Spans(segs) if matches!(segs[..], [PathSeg::Bezier(_)])), "{piece:?}");
    }
}
