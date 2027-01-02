//! Exact printable strokes from one resolved, explicitly owned sheet sketch.
//!
//! This adapter neither resolves expressions nor solves or publishes a sketch. Its input must
//! come from the drawing's read-only solve boundary. The public resolved type can also be built
//! by callers, so geometry sizes, references and auxiliary families are checked before using
//! the shared geometry helpers. These checks are not a substitute for drawing validation.

use std::collections::BTreeSet;

use cad_values::{Seg2, Vec2};
use solidcraft_doc::drawing::{MAX_SHEET_SPLINE_DEGREE, SolvedSheetSketch};
use solidcraft_doc::ids;
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::paper::line::{LineGroup, LineKind, Pens};
use solidcraft_geom::paper::{Group, Item, MAX_LINE_MM, MAX_RECORDS, ObjectKind, Scene};
use solidcraft_geom::prelude::*;
use solidcraft_geom::{EPS, Similarity2};
use solidcraft_sketch::{Curve, CurveKind, MAX_CONSTRAINTS, MAX_COORD, MAX_CURVES, MAX_POINTS, MAX_SPLINE_POINTS, Sketch};

use crate::Result;
use crate::params::bad;

/// Printable curves in authored order, in physical paper millimetres. Construction geometry
/// (including infinite construction lines) is excluded independently of editor visibility.
/// The caller supplies the ordinary stroke width ([`paper_group_by_curve`]: each curve's by its id). Without a sheet, centerlines use the default
/// ISO line group. A view's sketch comes out in its plane's coordinates, and [`through`] puts it on paper.
pub fn paper_group(solved: &SolvedSheetSketch, width_mm: f64) -> Result<Group> {
    styled_group(solved, width_mm, LineGroup::DEFAULT, true)
}

/// The sheet or view supplies the same centerline style as its manual center marks.
pub(super) fn styled_group(solved: &SolvedSheetSketch, width_mm: f64, group_style: impl Into<Pens>, iso: bool) -> Result<Group> {
    if !width_mm.is_finite() || width_mm <= 0.0 || width_mm > MAX_LINE_MM {
        return Err(error(solved, None, "paper line width must be finite, above zero and at most 10 mm"));
    }
    styled_group_by_curve(solved, width_mm, |_| None, group_style, iso)
}

/// [`paper_group`] with each curve's width from `width_of`, given the curve's id, a centerline's too.
pub fn paper_group_by_curve(solved: &SolvedSheetSketch, width_of: impl Fn(&str) -> f64) -> Result<Group> {
    styled_group_by_curve(solved, LineKind::Visible.width_mm(LineGroup::DEFAULT), |id| Some(width_of(id)), LineGroup::DEFAULT, true)
}

/// [`styled_group`] with a curve's own width from `own_of`, given its id (#25625): none draws an
/// ordinary curve `width_mm` wide and a centerline as its style's; one of its own draws either at
/// that width, a centerline keeping its chain.
pub(super) fn styled_group_by_curve(
    solved: &SolvedSheetSketch,
    width_mm: f64,
    own_of: impl Fn(&str) -> Option<f64>,
    group_style: impl Into<Pens>,
    iso: bool,
) -> Result<Group> {
    let group_style = group_style.into();
    let printable = check(solved)?;
    let mut group = Group { object: solved.id, kind: ObjectKind::Sketch, items: Vec::with_capacity(printable.len()) };
    for (index, count) in printable {
        let curve = solved.sketch.curves.get(index).ok_or_else(|| error(solved, None, "printable curve disappeared"))?;
        check_arc_sweep(solved, curve)?;
        let mut path = match curve.kind {
            CurveKind::Line { .. } | CurveKind::Circle { .. } | CurveKind::Arc { .. } => solved.sketch.exact_pieces(index),
            CurveKind::Ellipse { .. } | CurveKind::EllipticalArc { .. } | CurveKind::Spline { .. } | CurveKind::Conic { .. } => {
                solved.sketch.exact_segs(index).ok_or_else(|| error(solved, Some(&curve.id), "exact curve pieces are unavailable"))?
            }
        };
        // The shared control-spline conversion filters unrepresentable Béziers. Require every
        // expected span, rather than allowing a missing piece or a future fallback to disappear.
        if path.len() != count || path.is_empty() {
            return Err(error(solved, Some(&curve.id), "exact conversion did not retain every curve piece"));
        }
        if let CurveKind::Arc { b, .. } = curve.kind {
            let end = solved.sketch.point(b).ok_or_else(|| error(solved, Some(&curve.id), "arc references an unknown end point"))?;
            if !path.last().is_some_and(|piece| piece.end().dist(end) <= EPS) {
                return Err(error(solved, Some(&curve.id), "analytic arc does not retain its authored end within the paper endpoint tolerance"));
            }
        }
        if curve.reversed {
            path.reverse();
            path.iter_mut().for_each(|piece| *piece = piece.reversed());
        }
        let same_ends = || curve.kind.ends().and_then(|(a, b)| solved.sketch.point(a).zip(solved.sketch.point(b))).is_some_and(|(a, b)| a == b);
        let closed = match curve.kind {
            CurveKind::Line { .. } => false,
            CurveKind::Circle { .. } | CurveKind::Ellipse { .. } => true,
            CurveKind::Spline { periodic, .. } => periodic || same_ends(),
            CurveKind::Arc { .. } | CurveKind::EllipticalArc { .. } | CurveKind::Conic { .. } => same_ends(),
        };
        let own = own_of(&curve.id);
        let width_mm = own.unwrap_or(width_mm);
        if !width_mm.is_finite() || width_mm <= 0.0 || width_mm > MAX_LINE_MM {
            return Err(error(solved, Some(&curve.id), "paper line width must be finite, above zero and at most 10 mm"));
        }
        let item = if curve.centerline {
            let [line @ Seg2::Line { .. }] = path.as_slice() else {
                return Err(error(solved, Some(&curve.id), "a centerline must have one straight segment"));
            };
            let mut stroke = super::marks::stroke(*line, group_style, iso);
            if let (Some(own), Item::Stroke { width_mm, .. }) = (own, &mut stroke) {
                *width_mm = own;
            }
            stroke
        } else {
            Item::Stroke { path, closed, width_mm, pattern: None }
        };
        // Validate each curve separately so range, degeneracy and continuity errors name its
        // local identity. Moving its checked items out avoids cloning its exact geometry.
        let mut alone = Scene::new(Vec2::new(1.0, 1.0), vec![Group { object: solved.id, kind: ObjectKind::Sketch, items: vec![item] }]);
        alone.validate().map_err(|why| error(solved, Some(&curve.id), why.to_string()))?;
        let checked = alone.groups.pop().ok_or_else(|| error(solved, Some(&curve.id), "checked curve disappeared"))?;
        group.items.extend(checked.items);
    }
    // Paper has no public group-validation API. A legal dummy sheet checks this standalone
    // group without translating, scaling, clipping or otherwise changing its paper geometry.
    let mut scene = Scene::new(Vec2::new(1.0, 1.0), vec![group]);
    scene.validate().map_err(|why| error(solved, None, why.to_string()))?;
    scene.groups.pop().ok_or_else(|| error(solved, None, "checked sketch disappeared"))
}

/// A view's sketch strokes ([`paper_group`]'s, in the view plane's own coordinates) on paper through
/// the view's `frame`: its scale and where it puts the plane, centred on the view as the view's lines
/// are. A view turned `rotation` degrees on its sheet (#13044) draws through its turned basis, so the
/// strokes are turned with it first: a sketch keeps to the model it was drawn over. Widths are paper
/// widths already, so they stay. [`paper_group`] makes strokes only: any other kind of item is
/// refused, so none reaches paper in the plane's coordinates.
pub fn through(group: &Group, frame: &ViewFrame, rotation: f64) -> std::result::Result<Group, String> {
    let map = frame.paper_map();
    let turned = Similarity2::new(map.scale(), map.angle() + rotation.to_radians(), map.apply(Vec2::ZERO))
        .ok_or_else(|| "a view's turn is a finite number of degrees".to_string())?;
    let item = |item: &Item| match item {
        Item::Stroke { path, closed, width_mm, pattern } => {
            let path: Vec<_> = path.iter().map(|seg| seg.similar(&turned)).collect();
            // The one patterned sketch stroke is a centerline. Keep its long dash centered
            // on the projected length, without scaling the physical dash or gap lengths.
            let pattern = match (pattern, path.as_slice()) {
                (Some(dashes), [Seg2::Line { a, b }]) => {
                    let length = solidcraft_feature_drawing::ops::paper_gaps::straight_length([a.x, a.y], [b.x, b.y]);
                    Some(crate::drawing_view::centred_dashes(dashes.lengths_mm.clone(), length))
                }
                _ => pattern.clone(),
            };
            Ok(Item::Stroke { path, closed: *closed, width_mm: *width_mm, pattern })
        }
        Item::Fill { .. } | Item::Text(_) | Item::Picture(_) => Err("not supported yet: a fill, text or picture in a view's sketch".to_string()),
    };
    let items = group.items.iter().map(item).collect::<std::result::Result<_, _>>()?;
    Ok(Group { items, ..*group })
}

/// Refuse the tiny nonzero sweep that the shared analytic helper widens to a full turn.
/// Exact coincident endpoints still intentionally describe a complete circle. The check is
/// only reached for printable curves, after their points and references have been checked.
fn check_arc_sweep(solved: &SolvedSheetSketch, curve: &Curve) -> Result<()> {
    let CurveKind::Arc { c, a, b } = curve.kind else { return Ok(()) };
    let point = |index| solved.sketch.point(index).ok_or_else(|| error(solved, Some(&curve.id), "arc references an unknown point"));
    let (center, start, end) = (point(c)?, point(a)?, point(b)?);
    if start != end {
        let sweep = solidcraft_kernel::affine::counterclockwise_sweep(center, start, end)
            .ok_or_else(|| error(solved, Some(&curve.id), "arc has no finite nonzero radial directions"))?;
        // Sketch::segs adds a full turn at this cutoff, including across atan2's branch seam.
        if sweep <= 1e-12 {
            return Err(error(solved, Some(&curve.id), "noncoincident arc sweep at or below 1e-12 radians cannot be converted exactly"));
        }
    }
    Ok(())
}

fn error(solved: &SolvedSheetSketch, curve: Option<&str>, why: impl std::fmt::Display) -> crate::EngineError {
    let local = curve.map_or_else(String::new, |id| format!(", curve `{id:.512}`"));
    bad(
        super::CMD,
        format!(
            "sheet sketch: drawing {}, sheet {}, sketch {}{local}: {why}",
            ids::encode(solved.drawing),
            ids::encode(solved.sheet),
            ids::encode(solved.id)
        ),
    )
}

fn identity<'a>(solved: &SolvedSheetSketch, ids: &mut BTreeSet<&'a str>, id: &'a str) -> Result<()> {
    if id.len() > 512 || id.trim().is_empty() || id.chars().any(char::is_control) || !ids.insert(id) {
        return Err(error(solved, Some(id), "local identity is empty, excessive, contains controls or is duplicated"));
    }
    Ok(())
}

/// Bound all input-dependent work and output records before allocating exact curve pieces.
fn check(solved: &SolvedSheetSketch) -> Result<Vec<(usize, usize)>> {
    let sk = &solved.sketch;
    if solved.drawing == 0 || solved.sheet == 0 || solved.id == 0 {
        return Err(error(solved, None, "drawing, sheet and sketch identities must be nonzero"));
    }
    if !solved.report.keeps_orientation() {
        return Err(error(solved, None, "the sheet sketch has no accepted solved state"));
    }
    if sk.points.len() > MAX_POINTS || sk.curves.len() > MAX_CURVES || sk.constraints.len() > MAX_CONSTRAINTS {
        return Err(error(solved, None, "sheet sketch array limit exceeded"));
    }
    if !sk.links.is_empty()
        || !sk.patterns.is_empty()
        || !sk.offsets.is_empty()
        || sk.has_freeform_offsets()
        || !sk.wires.is_empty()
        || !sk.equations.is_empty()
    {
        return Err(error(solved, None, "not supported yet: sheet sketch links, patterns, offsets, 3D wires or equation curves"));
    }
    if sk.view.three_d || sk.view.slice {
        return Err(error(solved, None, "model-only sketch view is not a sheet sketch"));
    }
    let origin = sk.points.first().ok_or_else(|| error(solved, None, "missing fixed local origin"))?;
    if origin.id != "origin" || origin.pos != Vec2::ZERO || !origin.fixed || origin.link.is_some() || origin.exprs.is_some() {
        return Err(error(solved, None, "point zero must be the fixed local origin"));
    }
    let mut ids = BTreeSet::new();
    for point in &sk.points {
        identity(solved, &mut ids, &point.id)?;
        if !point.pos.is_finite() || point.pos.x.abs() >= MAX_COORD || point.pos.y.abs() >= MAX_COORD || point.link.is_some() {
            return Err(error(solved, Some(&point.id), "point is nonfinite, out of range or linked"));
        }
    }
    for constraint in &sk.constraints {
        identity(solved, &mut ids, &constraint.id)?;
        if constraint.kind.value().is_some_and(|value| !value.is_finite()) || constraint.text.is_some_and(|at| !at.is_finite()) {
            return Err(error(solved, Some(&constraint.id), "constraint has a nonfinite value or label position"));
        }
    }
    let mut entities = sk.points.len().saturating_add(sk.curves.len()).saturating_add(sk.constraints.len());
    let mut records = 1usize; // The group itself, plus one item and its pieces per printable curve.
    let mut printable = Vec::new();
    for (index, curve) in sk.curves.iter().enumerate() {
        identity(solved, &mut ids, &curve.id)?;
        if curve.link.is_some() {
            return Err(error(solved, Some(&curve.id), "not supported yet: linked sheet sketch curve"));
        }
        if curve.centerline && (curve.construction || curve.infinite || !matches!(curve.kind, CurveKind::Line { .. })) {
            return Err(error(solved, Some(&curve.id), "a sheet sketch centerline must be a finite, non-construction line"));
        }
        if curve.infinite && !(curve.construction && matches!(curve.kind, CurveKind::Line { .. })) {
            return Err(error(solved, Some(&curve.id), "only a construction line can be infinite"));
        }
        let count = pieces(solved, curve, sk, &mut entities)?;
        if entities > MAX_POINTS + MAX_CURVES + MAX_CONSTRAINTS {
            return Err(error(solved, Some(&curve.id), "sheet sketch entity limit exceeded"));
        }
        if curve.construction {
            continue;
        }
        if let CurveKind::Conic { rho, .. } = curve.kind
            && 1.0 - rho < 1e-9
        {
            return Err(error(solved, Some(&curve.id), "conic rho is too close to one for exact paper conversion"));
        }
        records = records.saturating_add(1).saturating_add(count);
        if records > MAX_RECORDS {
            return Err(error(solved, Some(&curve.id), format!("exact strokes exceed the paper scene record limit of {MAX_RECORDS}")));
        }
        printable.push((index, count));
    }
    Ok(printable)
}

fn pieces(solved: &SolvedSheetSketch, curve: &Curve, sk: &Sketch, entities: &mut usize) -> Result<usize> {
    let fail = |why| error(solved, Some(&curve.id), why);
    if let CurveKind::Spline { pts, degree, control, periodic, nurbs, handles } = &curve.kind {
        if !(2..=MAX_SPLINE_POINTS).contains(&pts.len())
            || !(1..=MAX_SHEET_SPLINE_DEGREE).contains(degree)
            || (*control && pts.len() <= usize::from(*degree))
        {
            return Err(fail("invalid sheet spline size or degree"));
        }
        if *periodic && (*control || *degree != 3 || pts.len() < 4) {
            return Err(fail("periodic sheet spline must be a cubic fit spline"));
        }
        if !handles.is_empty() && (*control || handles.len() != if *periodic { pts.len() - 1 } else { pts.len() }) {
            return Err(fail("invalid sheet spline tangent handles"));
        }
        if let Some(nurbs) = nurbs {
            if !*control || *periodic {
                return Err(fail("only an open control spline has its own knots"));
            }
            nurbs.check(pts.len(), *degree).map_err(|_| fail("invalid sheet spline knots or weights"))?;
        }
        *entities = entities.saturating_add(pts.len()).saturating_add(handles.len());
    }
    if curve.kind.point_ids().iter().any(|&index| sk.points.get(index).is_none()) {
        return Err(fail("curve references an unknown point"));
    }
    match &curve.kind {
        CurveKind::Line { a, b } => {
            if a == b {
                return Err(fail("line needs distinct point identities"));
            }
            Ok(1)
        }
        CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. } | CurveKind::EllipticalArc { r, .. } => {
            if !r.is_finite() || *r <= 0.0 || *r >= MAX_COORD {
                return Err(fail("curve radius is nonfinite or out of range"));
            }
            // Loop2::circle is one exact full-turn arc on the current record model.
            if matches!(curve.kind, CurveKind::EllipticalArc { .. }) {
                let index = sk.curve_index(&curve.id).ok_or_else(|| fail("unknown elliptical arc"))?;
                let spans = sk.exact_segs(index).ok_or_else(|| fail("invalid elliptical arc interval"))?;
                if spans.is_empty() {
                    return Err(fail("empty elliptical arc interval"));
                }
                Ok(spans.len())
            } else {
                Ok(if matches!(curve.kind, CurveKind::Ellipse { .. }) { 4 } else { 1 })
            }
        }
        CurveKind::Arc { .. } => Ok(1),
        CurveKind::Conic { rho, .. } => {
            if !rho.is_finite() || *rho <= 0.0 || *rho >= 1.0 {
                return Err(fail("conic rho must be finite and between zero and one"));
            }
            Ok(1)
        }
        // A curvature-continuous fillet draws as a run of polynomial pieces.
        kind if kind.lead_in().is_some() => Ok(cad_geom::lead_in::PIECES),
        CurveKind::Spline { nurbs: Some(nurbs), .. } => Ok(nurbs.knots.windows(2).filter(|pair| pair[0] < pair[1]).count()),
        CurveKind::Spline { pts, degree, control, .. } => Ok(pts.len() - if *control { usize::from(*degree) } else { 1 }),
    }
}
