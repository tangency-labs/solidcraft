//! `inspect.section.curves` (#27922): the exact cut of bodies by planes, as closed regions in the
//! plane's own coordinates. Read only: the section view, the document and the undo stack are not
//! touched. The cut is the kernel's B-rep one (`plane_section_regions`), not the display mesh's.

use cad_geom::plane_geom::PlaneGeom;
use cad_geom::profile::{Loop2Geom, Region2Geom, Seg2Geom};
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2};
use serde_json::Value;
use solidcraft_kernel::plane_section_regions;

use super::CommandSpec;
use super::section::{cancelled, construction_plane, length, moved_plane};
use crate::params::bad;
use crate::schema::section_curves::{
    BodyCurves, CurvesUnmeasured, DEFAULT_SAMPLE_TOLERANCE, MAX_BODIES, MAX_PLANES, PlaneCurves, Point2, SAMPLE_TOLERANCE_RANGE, SectionCurvesParams,
    SectionCurvesResult, SectionFrame, SectionLoop, SectionRegion, SectionSegment,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CONTRACT: TypedContract<SectionCurvesParams> = TypedContract::new();

/// Tolerance in mm the kernel joins the cut's loops within: the 1e-6 mm every other reader of
/// `plane_section_regions` takes (`feature-contact`'s `READ`, plate contact).
const JOIN_TOLERANCE: f64 = 1e-6;

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new("inspect.section.curves", "Section Curves", crate::checked!("inspect.section.curves", section_curves))
        .icon("section")
        .noundo()
        .read_only()
        .contract(&CONTRACT)
        .output(output_schema_for::<SectionCurvesResult>)
        .params(
            "bodies: 1-256 body names; planes: 1-256 of {plane: XY|XZ|YZ | construction plane name or id | {origin?, normal} (three numbers \
             each, no axis name), offset?: expr or at?: expr, which move it as in inspect.section (offset runs against the normal)}; \
             sample_tolerance?: expr, 1e-6 to 10 mm (default 0.01 mm), the most a polyline may stray from its segment, but never finer than a \
             millionth of an arc's radius → bodies: [{body, planes: [{frame: {origin, x_dir, y_dir, normal} (world, mm), regions: [{area, outer, \
             holes}]}]}] for each plane in the order given, unmeasured: [{body, plane (its index in planes, from 0), reason}], sample_tolerance \
             (mm). A loop is {signed_area, segments}: the outer loop runs counter-clockwise (area > 0), holes clockwise (area < 0), area of a \
             region = outer less holes, in mm2. Coordinates are in the plane's own frame (world = origin + u*x_dir + v*y_dir). Each segment is \
             exact and has a `polyline` of sampled points: line {a, b}; arc {center, radius, start_angle, end_angle, sweep, direction: ccw|cw} \
             (radians); cubic {p0..p3}; conic {a, apex, b, w} (end weights 1); bezier {degree, points}; rational {degree, points, weights}, a \
             Bezier with a weight for each point. A plane that misses the body gives no regions ([]); a cut that can't be read exactly, or \
             of a mesh or open body, has regions null and its reason in unmeasured. Read only: the section view and the design are \
             unchanged",
        )];

fn point(v: Vec2) -> Point2 {
    [v.x, v.y]
}

fn polyline(s: &Seg2, tol: f64) -> Vec<Point2> {
    s.polyline(tol).into_iter().map(point).collect()
}

pub(super) fn segment(s: &Seg2, tol: f64) -> SectionSegment {
    let polyline = polyline(s, tol);
    match *s {
        Seg2::Line { a, b } => SectionSegment::Line { a: point(a), b: point(b), polyline },
        Seg2::Arc { center, radius, start, sweep } => SectionSegment::Arc {
            center: point(center),
            radius,
            start_angle: start,
            end_angle: start + sweep,
            sweep,
            direction: if sweep >= 0.0 { "ccw" } else { "cw" },
            polyline,
        },
        Seg2::Cubic { p0, p1, p2, p3 } => SectionSegment::Cubic { p0: point(p0), p1: point(p1), p2: point(p2), p3: point(p3), polyline },
        Seg2::Conic { a, apex, b, w } => SectionSegment::Conic { a: point(a), apex: point(apex), b: point(b), w, polyline },
        Seg2::Bezier { n, p } => {
            SectionSegment::Bezier { degree: n, points: p.iter().take(usize::from(n) + 1).copied().map(point).collect(), polyline }
        }
        Seg2::Rational { n, p, w } => SectionSegment::Rational {
            degree: n,
            points: p.iter().take(usize::from(n) + 1).copied().map(point).collect(),
            weights: w.iter().take(usize::from(n) + 1).copied().collect(),
            polyline,
        },
    }
}

fn section_loop(l: &Loop2, tol: f64) -> SectionLoop {
    SectionLoop { signed_area: l.signed_area(), segments: l.segs.iter().map(|s| segment(s, tol)).collect() }
}

fn region(r: &Region2, tol: f64) -> SectionRegion {
    SectionRegion { area: r.area(), outer: section_loop(&r.outer, tol), holes: r.holes.iter().map(|h| section_loop(h, tol)).collect() }
}

fn arr(v: cad_values::Vec3) -> [f64; 3] {
    // `+ 0.0` turns a negative zero into a plain zero in the reply.
    [v.x + 0.0, v.y + 0.0, v.z + 0.0]
}

/// The plane of one entry of `planes`, where `inspect.section` and `inspect.section.measure` cut
/// with the same `plane` and `offset` or `at`. A named plane or a construction plane keeps its own
/// x and y axes; `{origin, normal}` gets a base made from the normal.
fn cutting_plane(s: &Session, e: &Value, cmd: &str) -> Result<Plane> {
    if !e.is_object() {
        return Err(bad(cmd, "must be {plane, offset? or at?}"));
    }
    let (origin, normal, _) = moved_plane(s, e, cmd)?;
    let base = match e.get("plane") {
        Some(Value::String(n)) if Plane::named(n.trim()).is_some() => Plane::named(n.trim()),
        Some(v @ (Value::String(_) | Value::Number(_))) => Some(construction_plane(s, v, cmd)?),
        _ => <Plane as PlaneGeom>::from_normal(origin, normal),
    };
    base.map(|b| Plane { origin, ..b })
        .filter(|c| c.origin.is_finite() && c.x.is_finite() && c.y.is_finite())
        .ok_or_else(|| bad(cmd, "the plane must be finite"))
}

fn section_curves(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.section.curves";
    let sample = match length(s, p, "sample_tolerance", cmd)? {
        None => DEFAULT_SAMPLE_TOLERANCE,
        Some(t) if (SAMPLE_TOLERANCE_RANGE.0..=SAMPLE_TOLERANCE_RANGE.1).contains(&t) => t,
        Some(_) => {
            return Err(bad(cmd, format!("`sample_tolerance` must be between {} and {} mm", SAMPLE_TOLERANCE_RANGE.0, SAMPLE_TOLERANCE_RANGE.1)));
        }
    };
    let names: Vec<&str> = match p.get("bodies") {
        Some(Value::Array(a)) if (1..=MAX_BODIES).contains(&a.len()) => {
            a.iter().map(|v| v.as_str().ok_or_else(|| bad(cmd, "`bodies` must be a list of body names"))).collect::<Result<_>>()?
        }
        _ => return Err(bad(cmd, format!("`bodies` must be a list of 1 to {MAX_BODIES} body names"))),
    };
    let entries = match p.get("planes") {
        Some(Value::Array(a)) if (1..=MAX_PLANES).contains(&a.len()) => a,
        _ => return Err(bad(cmd, format!("`planes` must be a list of 1 to {MAX_PLANES} planes"))),
    };
    // Every plane in the world, before any cut: the first bad one is named.
    let mut planes: Vec<Plane> = Vec::with_capacity(entries.len());
    for (i, e) in entries.iter().enumerate() {
        planes.push(cutting_plane(s, e, cmd).map_err(|err| bad(cmd, format!("`planes[{i}]`: {err}")))?);
    }
    let st = s.world_state()?;
    if let Some(name) = names.iter().find(|n| st.body(n).is_none()) {
        return Err(bad(cmd, format!("no body `{name}`")));
    }
    let (mut bodies, mut unmeasured) = (Vec::with_capacity(names.len()), Vec::new());
    for b in names.iter().filter_map(|n| st.body(n)) {
        let no_section = if b.body.is_mesh() {
            Some("mesh body: it has no exact faces to section")
        } else if b.body.is_surface() {
            Some("open body: its section encloses no area")
        } else {
            None
        };
        let mut out = Vec::with_capacity(planes.len());
        for (i, pl) in planes.iter().enumerate() {
            if cancelled() {
                return Err(crate::EngineError::Cancelled(cmd.into()));
            }
            let cut = match no_section {
                Some(reason) => Err(reason.to_string()),
                None => plane_section_regions(&b.body, pl, JOIN_TOLERANCE).map_err(|e| e.to_string()),
            };
            let regions = match cut {
                Ok(regions) => Some(regions.iter().map(|r| region(r, sample)).collect()),
                // A stop inside the kernel ends the command: the cut is not one it can't make.
                Err(_) if cancelled() => return Err(crate::EngineError::Cancelled(cmd.into())),
                Err(reason) => {
                    unmeasured.push(CurvesUnmeasured { body: b.name.clone(), plane: i, reason });
                    None
                }
            };
            out.push(PlaneCurves {
                frame: SectionFrame { origin: arr(pl.origin), x_dir: arr(pl.x), y_dir: arr(pl.y), normal: arr(pl.normal()) },
                regions,
            });
        }
        bodies.push(BodyCurves { body: b.name.clone(), planes: out });
    }
    let result = SectionCurvesResult { bodies, unmeasured, sample_tolerance: sample, param_warnings: Vec::new() };
    serde_json::to_value(result).map_err(|e| bad(cmd, e.to_string()))
}

#[cfg(test)]
#[path = "section_curves_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
