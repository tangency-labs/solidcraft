//! A Sweep's tool bodies: its profiles carried along the path, following its guide rails.

use super::*;

/// How far a rail may lie from where it would run beside the path, mm: as far as the ends of two
/// sketch curves that meet may lie apart.
const BESIDE: f64 = 1e-5;

/// What a sweep does with its guide rails.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Rails {
    /// The profile follows them.
    Followed,
    /// They are left out, where all of them run beside the path at one distance: they neither turn
    /// nor size the profile there, so the sweep along the path alone is the same solid.
    LeftOut,
}

/// A planar path and a circular section, both taken from the same solved inputs the
/// feature will read again. Only the raw kernel call is reused. The main thread
/// still builds the lineage from the actual profile, under the feature's own names.
pub(super) struct Input {
    plane: Plane,
    region: Region2,
    path: Vec<kernel::PathSeg>,
    options: kernel::SweepOptions,
}

impl Input {
    pub(super) fn build(&self) -> kernel::Result<Body> {
        kernel::sweep_with(&self.plane, &self.region, &self.path, &self.options)
    }

    // Equality of floating point coordinates alone would accept opposite signed zeros.
    // Unknown segment types or non-default controls are always rebuilt in line.
    pub(super) fn matches(&self, plane: &Plane, region: &Region2, path: &[kernel::PathSeg], options: &kernel::SweepOptions) -> bool {
        use cad_values::Seg2;
        let v2 = |p: Vec2| [p.x.to_bits(), p.y.to_bits()];
        let v3 = |p: Vec3| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
        let frame = |p: &Plane| [v3(p.origin), v3(p.x), v3(p.y)];
        let circle = |r: &Region2| {
            let [Seg2::Arc { center, radius, start, sweep }] = r.outer.segs.as_slice() else { return None };
            r.holes.is_empty().then_some((v2(*center), radius.to_bits(), start.to_bits(), sweep.to_bits()))
        };
        let cubic = |s: &kernel::PathSeg| match s {
            kernel::PathSeg::Curve { plane, seg: Seg2::Cubic { p0, p1, p2, p3 } } => Some((frame(plane), [*p0, *p1, *p2, *p3].map(v2))),
            _ => None,
        };
        frame(&self.plane) == frame(plane)
            && circle(&self.region).is_some_and(|c| Some(c) == circle(region))
            && !path.is_empty()
            && path.len() == self.path.len()
            && self.path.iter().zip(path).all(|(a, b)| cubic(a).is_some_and(|s| Some(s) == cubic(b)))
            && self.options == kernel::SweepOptions::default()
            && options == &self.options
            && options.lean.to_bits() == self.options.lean.to_bits()
            && options.twist.to_bits() == self.options.twist.to_bits()
            && options.scale.to_bits() == self.options.scale.to_bits()
    }
}

/// Limit speculative solves to two small local sketches immediately before a plain
/// new-body sweep. Even if a later edit changes their interpretation in the real
/// state, only identical final kernel arguments can take the prepared solid.
pub(super) fn candidate(doc: &Document, index: usize) -> bool {
    let Some(f) = doc.features.get(index) else { return false };
    let FeatureKind::Sweep {
        sketch,
        profiles: crate::ProfileSel::All,
        path_sketch,
        path,
        path_body: None,
        path_edges,
        orientation: crate::SweepOrientation::Perpendicular,
        twist: None,
        scale: None,
        rails,
        operation: Operation::NewBody,
        targets,
        target_features,
        whole_curves: false,
        ..
    } = &f.kind
    else {
        return false;
    };
    if f.suppressed || !path_edges.is_empty() || !rails.is_empty() || !targets.is_empty() || !target_features.is_empty() {
        return false;
    }
    let [crate::PathEntry::OfPathSketch(curve)] = path.as_slice() else { return false };
    let Some([a, b]) = doc.features.get(index.saturating_sub(2)..index) else { return false };
    if a.id != path_sketch.0 || b.id != sketch.0 || a.id == b.id {
        return false;
    }
    for source in [a, b] {
        let FeatureKind::Sketch { plane: PlaneRef::Custom { .. } | PlaneRef::Origin { .. }, sketch: sk } = &source.kind else { return false };
        if source.suppressed
            || source.component != f.component
            || sk.points.len() > 64
            || sk.curves.len() != 1
            || !sk.links.is_empty()
            || !sk.wires.is_empty()
            || !sk.wire_constraints.is_empty()
            || !sk.equations.is_empty()
            || !sk.patterns.is_empty()
            || !sk.groups.is_empty()
            || !sk.offsets.is_empty()
            || !sk.freeform_offsets.is_empty()
            || !sk.freeform_chain_offsets.is_empty()
        {
            return false;
        }
        let Some(c) = sk.curves.first() else { return false };
        if c.construction {
            return false;
        }
        if source.id == a.id {
            if !sk.constraints.is_empty()
                || c.id != *curve
                || !matches!(&c.kind, CurveKind::Spline { pts, control: false, periodic: false, handles, nurbs: None, .. } if pts.len() <= 64 && handles.is_empty())
            {
                return false;
            }
        } else if !matches!(c.kind, CurveKind::Circle { .. })
            || sk.constraints.len() > 1
            || sk.constraints.iter().any(|c| !matches!(c.kind, solidcraft_sketch::ConstraintKind::Coincident { .. }))
        {
            return false;
        }
    }
    true
}

pub(super) fn prepare(doc: &Document, vals: &BTreeMap<String, Value>, index: usize) -> Option<Input> {
    let mut state = ModelState::default();
    for source in doc.features.get(index.checked_sub(2)?..index)? {
        let FeatureKind::Sketch { plane, sketch } = &source.kind else { return None };
        let mut warning = None;
        eval_sketch(doc, vals, source, plane, sketch, &mut state, &mut warning, crate::project::LostNames::Fail).ok()?;
        if warning.is_some() || kernel::watch::cancelled() || crate::progress::cancelled() {
            return None;
        }
    }
    let mut input = None;
    let _ = tools_via(doc, vals, doc.features.get(index)?, &state, Rails::Followed, Build::Capture(&mut input)).ok()??;
    input
}

enum Build<'a> {
    Inline,
    Capture(&'a mut Option<Input>),
    Prepared(&'a parallel::PreparedSolid),
}

pub(super) fn prepared_tools(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &ModelState,
    solid: &parallel::PreparedSolid,
) -> Result<Vec<Traced>> {
    Ok(tools_via(doc, vals, f, st, Rails::Followed, Build::Prepared(solid))?.unwrap_or_default())
}

/// The bodies the sweep `f` makes, one per profile region. `None` with [`Rails::LeftOut`] where a
/// rail does not run beside the path all along it, and for another feature.
pub(super) fn tools(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &ModelState, with: Rails) -> Result<Option<Vec<Traced>>> {
    tools_via(doc, vals, f, st, with, Build::Inline)
}

fn tools_via(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &ModelState,
    with: Rails,
    mut build: Build<'_>,
) -> Result<Option<Vec<Traced>>> {
    let FeatureKind::Sweep {
        sketch,
        profiles,
        path_sketch,
        path,
        path_body,
        path_edges,
        orientation,
        twist,
        scale,
        rails,
        rail_fit,
        whole_curves,
        ..
    } = &f.kind
    else {
        return Ok(None);
    };
    // The rails the sweep is built along: none where they run beside the path and are asked to be
    // left out.
    let rails_for = |start: Vec3, path: &[kernel::PathSeg]| -> Result<Option<&[crate::SweepRail]>> {
        if with == Rails::Followed {
            return Ok(Some(rails));
        }
        for rail in rails {
            let beside = rail_segments(doc, st, rail, f.component, start)?.is_some_and(|rail| cad_geom::path::runs_beside(path, &rail, BESIDE));
            if !beside {
                return Ok(None);
            }
        }
        Ok(Some(&[]))
    };
    let ss = require_sketch(doc, st, sketch.0, "sketch")?;
    // The path is a chain of a body's edges (#2216) or the curves of a sketch.
    if let Some(body) = path_body {
        // The profile joins the path where both are shown: in the feature's frame, as
        // `edge_path_segments` reads the path's body (#31386).
        let profile = sketch_in_feature_frame(doc, ss, f.component)?;
        let ss = &profile;
        let regions = solidcraft_sketch::merge_regions(&select_profiles(ss, profiles)?);
        let start = regions.first().map(|r| ss.plane.to_world(r.centroid())).unwrap_or_default();
        let tool = |r: &Region2, body: Body| crate::lineage::ProfileRoles::swept(Some(ss), Some(r)).tool(body, None);
        let segs = edge_path_segments(doc, st, f.component, body, path_edges, &f.edge_names, start, Some(&ss.plane))?;
        let path_start = segs.first().map(kernel::PathSeg::start).unwrap_or(start);
        let Some(rails) = rails_for(path_start, &segs)? else { return Ok(None) };
        let turn = sweep_faces::turn(doc, st, vals, f.component, orientation, twist.as_ref(), PathOn::Segs(&segs))?;
        return along_rails(doc, st, rails, f.component, path_start, &[rail_plane(&ss.plane)], |rails| {
            let ctl = sweep_control(vals, &turn, scale, rails, *rail_fit)?;
            regions.iter().map(|r| Ok(tool(r, swept_region(ss, r, &segs, &ctl, *whole_curves)?))).collect()
        })
        .map(Some);
    }
    // Each path curve in the sketch it is in, mapped into the feature's frame: the path
    // may join the curves of several sketches (#16168). The profile and the path are read
    // through the frame captured when the sweep was made, so the body it builds moves with
    // the sweep's own component; a sweep that reads components of its own keeps the live
    // placement of each. A guide rail is read through its own live placement, so a sweep
    // that has one keeps that too.
    let readers = sweep_readers(doc, sketch.0, path, *path_sketch, rails);
    let frames = ReadFrames::of(doc, f, &readers, rails.is_empty());
    let curves = path_curves(doc, st, path, *path_sketch, f.component, &frames)?;
    // The profile joins the path in the feature's frame, whatever sketch each is drawn
    // in (identity when a sketch shares the feature's component).
    let profile_owner = doc.feature(sketch.0).map(|g| g.component).unwrap_or(0);
    let profile = profile_with_transform(ss, &frames.relative(doc, profile_owner)?)?;
    let ss = &profile;
    let regions = solidcraft_sketch::merge_regions(&select_profiles(ss, profiles)?);
    let start = regions.first().map(|r| ss.plane.to_world(r.centroid())).unwrap_or_default();
    let tool = |r: &Region2, body: Body| crate::lineage::ProfileRoles::swept(Some(ss), Some(r)).tool(body, None);
    let points = path_points(&curves, start)?;
    let segs = match points {
        Some(_) => Vec::new(),
        None => path_segments_at(&curves, start, Some(&ss.plane))?,
    };
    let path_start = points
        .as_ref()
        .and_then(|p| kernel::point_path_points(p).first().copied())
        .or_else(|| segs.first().map(kernel::PathSeg::start))
        .unwrap_or(start);
    let Some(rails) = rails_for(path_start, &segs)? else { return Ok(None) };
    let on = points.as_ref().map_or(PathOn::Segs(&segs), PathOn::Points);
    let turn = sweep_faces::turn(doc, st, vals, f.component, orientation, twist.as_ref(), on)?;
    along_rails(doc, st, rails, f.component, path_start, &[rail_plane(&ss.plane)], |rails| {
        let ctl = sweep_control(vals, &turn, scale, rails, *rail_fit)?;
        if let Build::Capture(slot) = &mut build {
            if let [r] = regions.as_slice()
                && !*whole_curves
                && points.is_none()
                && !segs.is_empty()
                && segs.len() <= 64
            {
                let input = Input { plane: ss.plane, region: r.clone(), path: segs.clone(), options: ctl.clone() };
                if input.matches(&ss.plane, r, &segs, &ctl) {
                    **slot = Some(input);
                }
            }
            return Ok(Vec::new());
        }
        if let Build::Prepared(solid) = &build
            && let [r] = regions.as_slice()
            && !*whole_curves
            && points.is_none()
            && let Some(body) = solid.take_sweep(&ss.plane, r, &segs, &ctl)
        {
            return Ok(vec![tool(r, body)]);
        }
        // A path through 3D sketch curves: its drawn splines exactly, the rest as points.
        if let Some(path) = &points {
            return regions.iter().map(|r| Ok(tool(r, kernel::sweep_point_path_with(&ss.plane, r, path, &ctl)?))).collect();
        }
        regions.iter().map(|r| Ok(tool(r, swept_region(ss, r, &segs, &ctl, *whole_curves)?))).collect()
    })
    .map(Some)
}

/// A sweep along guide rails that the kernel `refused` to combine with the bodies it goes into,
/// combined once more (#12106). A rail's walls are splines through stations, a few micrometres off
/// the curves the rail is made of, and where the rail follows a wall of the body the two weave
/// through each other. A rail that runs beside the path at one distance changes nothing, so the
/// sweep is built along the path alone, whose walls are exact. Only after a refusal, so a design
/// that builds keeps its result. Where that does not apply, or is refused as well, the first
/// refusal is the answer. `before` is the state from before the first try.
pub(super) fn beside_rails(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &mut ModelState,
    before: ModelState,
    refused: DocError,
    combine: impl Fn(&mut ModelState, Vec<Traced>) -> Result<()>,
) -> Result<()> {
    let DocError::Kernel(first) = &refused else { return Err(refused) };
    if cut_short(&refused) {
        return Err(refused);
    }
    // The kernel keeps the code of its last failure only, so the first one's is read before more fail.
    let code = kernel::failure::code_for(first);
    let plain = match tools(doc, vals, f, &before, Rails::LeftOut) {
        Ok(Some(plain)) => plain,
        Err(e) if cut_short(&e) => return Err(e),
        Ok(None) | Err(_) => return Err(with_its_code(refused, code)),
    };
    let notes = JOINED_TARGETS.with(|n| std::mem::take(&mut *n.borrow_mut()));
    let mut again = before;
    match combine(&mut again, plain) {
        Ok(()) => {
            *st = again;
            Ok(())
        }
        // Work stopped here is no answer: the stop is passed on, not the first refusal.
        Err(e) if cut_short(&e) => Err(e),
        Err(_) => {
            JOINED_TARGETS.with(|n| *n.borrow_mut() = notes);
            Err(with_its_code(refused, code))
        }
    }
}

/// `refused` with the `code` of its own failure, whatever failed in the kernel since.
fn with_its_code(refused: DocError, code: Option<kernel::ErrorCode>) -> DocError {
    match refused {
        DocError::Kernel(e) => DocError::Kernel(kernel::failure::with_code(e, code)),
        e => e,
    }
}

/// Whether `e` says that the work was stopped, or it was stopped meanwhile.
fn cut_short(e: &DocError) -> bool {
    matches!(e, DocError::Kernel(kernel::KernelError::Stopped(_))) || kernel::watch::cancelled() || crate::progress::cancelled()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sweep_reuse_rejects_signed_zero_and_changed_path() {
        let curve = |x| kernel::PathSeg::Curve {
            plane: Plane::XY,
            seg: cad_values::Seg2::Cubic { p0: Vec2::new(x, 0.0), p1: Vec2::new(1.0, 0.0), p2: Vec2::new(1.0, 1.0), p3: Vec2::new(2.0, 1.0) },
        };
        let input = Input {
            plane: Plane::XY,
            region: Region2 { outer: Loop2::circle(Vec2::ZERO, 1.0), holes: Vec::new() },
            path: vec![curve(0.0)],
            options: kernel::SweepOptions::default(),
        };
        let same = |x| input.matches(&input.plane, &input.region, &[curve(x)], &input.options);
        assert!(same(0.0));
        assert!(!same(-0.0));
        assert!(!same(f64::from_bits(1)));
    }

    /// The first refusal keeps its words and its code when the second try fails in another way.
    #[test]
    fn the_first_refusal_keeps_its_code_after_another_failure() {
        let failure = |call: &str| kernel::ErrorCode { call: call.into(), kind: 1, operation: call.into(), class: "refusal".into() };
        let first = kernel::failure::with_code(kernel::KernelError::Failed("the first".into()), Some(failure("join")));
        let code = kernel::failure::code_for(&first);
        assert_eq!(code, Some(failure("join")));
        let _ = kernel::failure::with_code(kernel::KernelError::Failed("the second".into()), Some(failure("cut")));
        assert_eq!(kernel::failure::code_for(&first), None);
        let kept = with_its_code(DocError::Kernel(first.clone()), code);
        let its_own = |e: &kernel::KernelError| *e == first && kernel::failure::code_for(e) == Some(failure("join"));
        assert!(matches!(&kept, DocError::Kernel(e) if its_own(e)), "{kept:?}");
    }

    /// A rod of radius 2 swept 20 along a line with a guide rail 2 beside it, refused at both
    /// tries for different reasons: the second one's tool is built without the rail, and what
    /// comes back is the first refusal, with its words and its code.
    #[test]
    fn two_refused_tries_of_a_railed_sweep_give_the_first_refusal() {
        use crate::{PathEntry, PlaneRef, ProfileSel, RailFit, SketchId, SweepOrientation, SweepRail};
        use solidcraft_sketch::Sketch;
        use std::f64::consts::PI;
        let mut doc = Document::new("rod beside a rail");
        let sketch = |doc: &mut Document, plane: &str, sketch: Sketch| {
            doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: plane.into() }, sketch }, None).unwrap()
        };
        let mut circle = Sketch::new();
        circle.add_circle(Vec2::ZERO, 2.0, None, Some("c")).unwrap();
        let mut lines = Sketch::new();
        for (x, id) in [(0.0, "path"), (2.0, "rail")] {
            let from = lines.add_point(Vec2::new(x, 0.0), None).unwrap();
            let to = lines.add_point(Vec2::new(x, -20.0), None).unwrap();
            lines.add_line_pts(from, to, Some(id)).unwrap();
        }
        let (circle, lines) = (sketch(&mut doc, "XY", circle), sketch(&mut doc, "XZ", lines));
        let kind = FeatureKind::Sweep {
            target_features: Vec::new(),
            sketch: SketchId(circle),
            profiles: ProfileSel::All,
            path_sketch: SketchId(lines),
            path: vec![PathEntry::OfPathSketch("path".into())],
            path_body: None,
            path_edges: Vec::new(),
            orientation: SweepOrientation::Perpendicular,
            twist: None,
            scale: None,
            rails: vec![SweepRail { sketch: SketchId(lines), curves: vec![PathEntry::OfPathSketch("rail".into())] }],
            rail_fit: RailFit::Scale,
            operation: Operation::NewBody,
            targets: Vec::new(),
            whole_curves: false,
        };
        let sweep = doc.add_feature(kind, None).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

        let failure = |call: &str| kernel::ErrorCode { call: call.into(), kind: 1, operation: call.into(), class: "refusal".into() };
        let refusal =
            |words: &str, call: &str| DocError::Kernel(kernel::failure::with_code(kernel::KernelError::Failed(words.into()), Some(failure(call))));
        let mut state = (*model.state()).clone();
        let tried = std::cell::Cell::new(0);
        let given = beside_rails(
            &doc,
            &BTreeMap::new(),
            doc.feature(sweep).unwrap(),
            &mut state,
            (*model.state()).clone(),
            refusal("the first", "join"),
            |_, tools| {
                tried.set(tried.get() + 1);
                let volume: f64 = tools.iter().map(|t| kernel::measure(&t.body).unwrap().volume).sum();
                assert!((volume - 80.0 * PI).abs() < 1e-6, "{volume}");
                Err(refusal("the second", "cut"))
            },
        );
        assert_eq!(tried.get(), 1);
        let the_first =
            |e: &kernel::KernelError| *e == kernel::KernelError::Failed("the first".into()) && kernel::failure::code_for(e) == Some(failure("join"));
        assert!(matches!(&given, Err(DocError::Kernel(e)) if the_first(e)), "{given:?}");
    }
}
