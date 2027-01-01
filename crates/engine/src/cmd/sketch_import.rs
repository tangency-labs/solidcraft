//! Sketch drawing exchange: Insert DXF, Insert SVG, Insert Airfoil and sketch DXF export.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Aabb2, Seg2Geom};
use std::collections::{HashMap, HashSet};

use cad_values::{Seg2, Vec2};
use serde_json::{Value, json};
use solidcraft_io::{AirfoilFormat, DxfEntity, DxfLayer, Geom2, MAX_AIRFOIL_BYTES, MAX_DRAWING_BYTES, SvgShape};
use solidcraft_sketch::{Analysis, ConstraintKind, CurveKind, GroupScale, LinkKind, LinkSource, Profile, Sketch};

use super::CommandSpec;
use super::sketch::{Left, edit_solved, ids_of};
use super::sketch_store;
use crate::params::{bad, bool_, num, num_any, opt_vec2, str_};
use crate::schema::sketch_import::{
    AirfoilInserted, DrawingBoundsParams, DrawingBoundsResult, DrawingBox, DrawingInserted, DxfExported, ExportDxfParams, ExportDxfResult,
    ExportSvgParams, ExportSvgResult, InsertAirfoilParams, InsertDxfParams, InsertSvgParams, InsertedGroup, SketchSolve, SvgExported,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const INSERT_DXF_CONTRACT: TypedContract<InsertDxfParams> = TypedContract::new();
const INSERT_SVG_CONTRACT: TypedContract<InsertSvgParams> = TypedContract::new();
const INSERT_AIRFOIL_CONTRACT: TypedContract<InsertAirfoilParams> = TypedContract::new();
const DRAWING_BOUNDS_CONTRACT: TypedContract<DrawingBoundsParams> = TypedContract::new();
const EXPORT_DXF_CONTRACT: TypedContract<ExportDxfParams> = TypedContract::new();
const EXPORT_SVG_CONTRACT: TypedContract<ExportSvgParams> = TypedContract::new();

/// A command's reply as JSON, built from the type its output schema describes so the two can't
/// drift apart.
/// An insert's `angle` in degrees, refused when a design file could not hold it as radians (the
/// group's axis and a text's turn keep it, and the file holds no number past 1e9).
fn angle_within_file(degrees: f64, cmd: &str) -> Result<f64> {
    crate::schema::sketch_import::AngleDegrees::within_file(degrees).map_err(|why| bad(cmd, format!("`angle` {why}")))
}

fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("sketch.insert_dxf", "Insert DXF", crate::checked!("sketch.insert_dxf", insert_dxf))
        .at("SKETCH", "INSERT")
        .icon("sketch_dxf")
        .contract(&INSERT_DXF_CONTRACT)
        .output(output_schema_for::<DrawingInserted>)
        .params(concat!("path | text: DXF, ASCII or (by `path`) binary (blocks expanded); at?: [x,y] offset, scale? | width? | height?: mm, the size of the drawn geometry's bounds before rotation, aspect kept (win over scale); angle?: degrees, about the drawing's origin (or its centre); align?: \"origin\" (default: `at` is where the file's origin goes) | \"center\" (`at` is where the drawing's middle goes and it turns and scales about it); tolerance?: mm within which ends join (default 0.0001); simplify?: mm on the drawing as it is drawn, at any scale, 0 to 100 (default 0: every edge as drawn) — runs of lines that meet end to end are replaced by fewer lines that follow them within this distance, so a dense drawing comes in with fewer curves (arcs, circles, splines and text stay as drawn); group?: bool (default false: the curves it adds become one group, as sketch.group.make makes one, with Fixed scale: its origin where `at` puts the file's origin (or the drawing's middle with align center), its axis along `angle` and about the drawing's size; imported text joins the group; the reply's `group` gives its id, axis and origin); fixed?: bool (a Fix constraint on every point the drawing adds, as sketch.constraint.fix puts one; a circle's or ellipse's radius stays free; with group, only the group's two axis ends and the points no curve holds, so Ungroup then leaves its curves free and only the axis line fixed; default false); plane?: (when no sketch is active, a new sketch on it; default XY)", created_doc!())),
    CommandSpec::new("sketch.insert_svg", "Insert SVG", crate::checked!("sketch.insert_svg", insert_svg))
        .at("SKETCH", "INSERT")
        .icon("svg")
        .contract(&INSERT_SVG_CONTRACT)
        .output(output_schema_for::<DrawingInserted>)
        .params(concat!("path | text: SVG; at?: [x,y] offset, scale? | width? | height?: mm, the drawing's size before rotation, aspect kept (win over scale); dpi?: the dots per inch the file's pixels are read at, 1 to 10000 (default 96; a file drawn at 72 dpi comes in at its drawn size with 72; lengths with a unit such as mm keep it); size_from?: \"geometry\" (default: width and height are the bounds of the drawn geometry) | \"viewbox\" (the SVG sheet: its viewBox, else its width and height; a drawing smaller than its sheet then comes out smaller than width or height say); angle?: degrees, about the drawing's origin (or its centre); flip_x?: bool (default false: mirror left to right about the anchor before turning); flip_y?: bool (default false: mirror top to bottom about the anchor before turning; with flip_x too, turns 180 degrees including text; one flip alone keeps text letters unmirrored with a warning); align?: \"origin\" (default: `at` is where the file's origin goes) | \"center\" (`at` is where the drawing's (or sheet's) middle goes and it turns and scales about it); tolerance?: mm within which ends join (default 0.0001); simplify?: mm on the drawing as it is drawn, at any scale, 0 to 100 (default 0: every edge as drawn) — runs of lines that meet end to end are replaced by fewer lines that follow them within this distance, so a dense drawing comes in with fewer curves (arcs, circles, splines and text stay as drawn); group?: bool (default false: the curves it adds become one group, as sketch.group.make makes one, with Fixed scale: its origin where `at` puts the file's origin (or the drawing's middle with align center, the sheet's middle with size_from viewbox too), its axis along `angle` and about the drawing's size; imported text joins the group; the reply's `group` gives its id, axis and origin); fixed?: bool (every point it adds gets a Fix constraint, so the drawing stays where it is put; with group, only the group's two axis ends and the points no curve holds, so Ungroup then leaves its curves free and only the axis line fixed); plane?: (when no sketch is active, a new sketch on it; default XY)", created_doc!())),
    CommandSpec::new("sketch.insert_airfoil", "Insert Airfoil", crate::checked!("sketch.insert_airfoil", insert_airfoil))
        .at("SKETCH", "INSERT")
        .icon("airfoil")
        .contract(&INSERT_AIRFOIL_CONTRACT)
        .output(output_schema_for::<AirfoilInserted>)
        .params(concat!("path | text: airfoil coordinates (.dat, Selig or Lednicer, told apart by content; format?: \"selig\" | \"lednicer\" overrides) | naca: the number of a NACA 4- or 5-digit section, as text (\"2412\", \"23012\"; sharp?: bool, close its trailing edge to a point); chord: mm (> 0); pivot?: share of the chord that `at` places and `angle` turns about (0 leading edge, 0.25 quarter chord, 1 trailing edge; default 0); at?: [x,y] mm (default [0,0]); angle?: degrees, counter-clockwise about the pivot; flip?: bool, mirror across the chord line; tolerance?: mm within which points join (default 0.0001; a trailing edge within it is closed, else a line closes it); plane?: (when no sketch is active, a new sketch on it; default XY); name?: the new sketch's name. One fit point spline through every point; replies with the point count, the trailing edge's gap, the largest deviation of merged points and the largest bulge of the spline between points", created_doc!())),
    CommandSpec::new("sketch.drawing_bounds", "Drawing Size", crate::checked!("sketch.drawing_bounds", drawing_bounds))
        .icon("svg")
        .noundo().read_only()
        .contract(&DRAWING_BOUNDS_CONTRACT)
        .output(output_schema_for::<DrawingBoundsResult>)
        .params("path | text: SVG or DXF (by `format`: \"svg\" | \"dxf\", default by the file name, else SVG); dpi?: SVG only, the dots per inch its pixels are read at, 1 to 10000 (default 96); fit?: bool (also work out the smallest Simplify distance, mm on the drawing to 0.01, at which `sketch.insert_svg`/`_dxf` would add it to a sketch without running out of points or curves — `auto_simplify`: 0 when it fits as drawn, left out when no distance up to the cap does; the window's Auto figures); returns min, max, width and height of the drawn geometry in the file's own size, how many drawn elements it has (`edges`, about what the insert adds curves for), and for an SVG with a viewBox (or width and height) its sheet: {min, max, width, height}"),
    CommandSpec::new("sketch.export_dxf", "Save As DXF", crate::checked!("sketch.export_dxf", export_dxf))
        .icon("sketch_dxf")
        .noundo()
        .contract(&EXPORT_DXF_CONTRACT)
        .output(output_schema_for::<ExportDxfResult>)
        .params("sketch?: id|name (default active); path?: file to write (else the DXF text is returned); units?: \"design\" | \"in\" | \"inch\" | \"mm\" | \"cm\" | \"m\" | \"ft\" (default mm); layer?: profile layer name (default \"0\"); layers?: \"single\" | \"roles\" (default \"single\": all on `layer`; \"roles\": outer on \"OUTLINE\", holes on \"CUT\"); join?: bool (default false: R12 LINE/ARC; true: closed loops as LWPOLYLINE with arc bulges). Construction curves are left out; with a path, a sketch with nothing else to write is refused"),
    CommandSpec::new("sketch.export_svg", "Save As SVG", crate::checked!("sketch.export_svg", export_svg))
        .icon("svg")
        .noundo()
        .contract(&EXPORT_SVG_CONTRACT)
        .output(output_schema_for::<ExportSvgResult>)
        .params("sketch?: id|name (default active); path?: file to write (else the SVG text is returned); units?: \"mm\" | \"cm\" | \"in\" | \"inch\" (default mm). The file's width and height carry the unit and its viewBox is the same size without one, so it opens 1:1; the Y axis points down as SVG has it, so the picture is the sketch as seen. Each closed profile is one closed path with its holes as sub-paths; circles, arcs and lines stay themselves and other curves are line segments; construction curves are left out"),
];

/// The sketch import command for a drawing file name, regardless of extension case.
pub fn drawing_import_command(path: &str) -> Option<&'static str> {
    match solidcraft_io::formats::import_for_path(path)?.id {
        "dxf-sketch" => Some("sketch.insert_dxf"),
        "svg-sketch" => Some("sketch.insert_svg"),
        _ => None,
    }
}

fn source_text(p: &Value, cmd: &str, svg: bool) -> Result<String> {
    if let Some(t) = str_(p, "text") {
        if t.len() > MAX_DRAWING_BYTES {
            return Err(bad(cmd, "the drawing is too large"));
        }
        return Ok(t.to_string());
    }
    let path = str_(p, "path").filter(|x| !x.trim().is_empty() && x.len() < 4096).ok_or_else(|| bad(cmd, "give `path` or `text`"))?;
    // A file over the limit is refused with its size and the limit (#26631).
    let bytes = solidcraft_io::limits::read_drawing(path).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    if svg {
        return solidcraft_io::decode_svg(&bytes).map_err(|e| drawing_error(p, svg, e.to_string()));
    }
    solidcraft_io::dxf_text_from_bytes(&bytes).map_err(|e| drawing_error(p, svg, e.to_string()))
}

/// A problem with the drawing file's contents (not with the command's parameters), named after
/// the file so the message says which drawing it is about (#9641).
fn drawing_error(p: &Value, svg: bool, msg: String) -> EngineError {
    let name = str_(p, "path")
        .and_then(|x| std::path::Path::new(x).file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| if svg { "SVG" } else { "DXF" }.to_string());
    EngineError::Other(format!("{name}: {msg}"))
}

/// Add imported geometry to a sketch, sharing end points that meet.
/// Adds the geometry; end points closer than `q` (mm) become one point, so drawings whose
/// ends almost meet still make closed profiles.
pub(super) fn add_geometry(sk: &mut Sketch, geom: &[Geom2], f: &dyn Fn(Vec2) -> Vec2, k: f64, q: f64) -> Result<(Vec<usize>, Vec<Geom2>)> {
    add_geometry_counting(sk, geom, f, k, q).map(|(curves, texts, _)| (curves, texts))
}

/// The shapes of a drawing that made no curve, by kind (a point and a text are not curves, so
/// they are not counted): `empty` ones had no length or size to draw, `refused` ones were shaped
/// well but the sketch would not take them (a radius beyond its range).
#[derive(Default)]
pub(super) struct Dropped {
    empty: std::collections::BTreeMap<&'static str, usize>,
    refused: std::collections::BTreeMap<&'static str, usize>,
}

/// [`add_geometry`], also counting the shapes that made no curve: a line, arc or conic whose ends
/// came to one point, a circle or ellipse with no size, a spline with fewer than two distinct points.
pub(super) fn add_geometry_counting(
    sk: &mut Sketch,
    geom: &[Geom2],
    f: &dyn Fn(Vec2) -> Vec2,
    k: f64,
    q: f64,
) -> Result<(Vec<usize>, Vec<Geom2>, Dropped)> {
    add_geometry_counting_oriented(sk, geom, f, k, q, false)
}

/// [`add_geometry_counting`], swapping arc ends when `mirrored` (an orientation-reversing map)
/// so counter-clockwise arcs stay on the mirrored side instead of drawing their complement.
fn add_geometry_counting_oriented(
    sk: &mut Sketch,
    geom: &[Geom2],
    f: &dyn Fn(Vec2) -> Vec2,
    k: f64,
    q: f64,
    mirrored: bool,
) -> Result<(Vec<usize>, Vec<Geom2>, Dropped)> {
    // A dense drawing adds tens of thousands of points and curves: a batch finds each new id
    // without searching the whole sketch, so the insert takes time in proportion to its size.
    let sk = &mut sk.batch();
    let mut map: HashMap<(i64, i64), Vec<(Vec2, usize)>> = HashMap::new();
    let mut pt = |sk: &mut solidcraft_sketch::SketchBatch, p: Vec2| -> Result<usize> {
        let p = f(p);
        let key = ((p.x / q).floor() as i64, (p.y / q).floor() as i64);
        for dx in -1..=1 {
            for dy in -1..=1 {
                // A coordinate far out saturates its bucket: its neighbours must not wrap round.
                if let Some(v) = map.get(&(key.0.saturating_add(dx), key.1.saturating_add(dy)))
                    && let Some((_, i)) = v.iter().find(|(o, _)| o.dist(p) <= q)
                {
                    return Ok(*i);
                }
            }
        }
        let i = sk.add_point(p, None)?;
        map.entry(key).or_default().push((p, i));
        Ok(i)
    };
    let mut curves = Vec::new();
    let mut texts = Vec::new();
    let mut dropped = Dropped::default();
    for g in geom {
        let made = match g {
            Geom2::Point(p) => {
                pt(sk, *p)?;
                None
            }
            Geom2::Line(a, b) => {
                let (a, b) = (pt(sk, *a)?, pt(sk, *b)?);
                (a != b).then_some(CurveKind::Line { a, b })
            }
            Geom2::Circle(c, r) => Some(CurveKind::Circle { c: sk.add_point(f(*c), None)?, r: r * k }),
            Geom2::Arc { c, a, b } => {
                // Only curve ends join in the weld map; an arc's centre stays its own point and
                // moves onto the perpendicular bisector of the (possibly welded) ends so both ends
                // remain at the same radius even when every point is fixed (#27979).
                // A single-axis flip reverses orientation, so swap ends to keep the same sweep.
                let (a, b) = if mirrored { (*b, *a) } else { (*a, *b) };
                let (a_i, b_i) = (pt(sk, a)?, pt(sk, b)?);
                let fc = f(*c);
                if a_i != b_i
                    && fc.dist(f(a)) > 1e-12
                    && let (Some(pa), Some(pb)) = (sk.sketch().point(a_i), sk.sketch().point(b_i))
                {
                    let c_pos = if fc.x.is_finite() && fc.y.is_finite() {
                        solidcraft_kernel::planar::bisector_centre([pa.x, pa.y], [pb.x, pb.y], [fc.x, fc.y])
                            .map(|[x, y]| Vec2::new(x, y))
                            .filter(|q| q.x.is_finite() && q.y.is_finite())
                            .unwrap_or(fc)
                    } else {
                        fc
                    };
                    if c_pos.dist(pa) > 1e-12 {
                        let c_i = sk.add_point(c_pos, None)?;
                        Some(CurveKind::Arc { c: c_i, a: a_i, b: b_i })
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            Geom2::Ellipse { c, major, minor } => {
                let (fc, fm) = (f(*c), f(*major));
                if fc.dist(fm) > 1e-12 {
                    Some(CurveKind::Ellipse { c: sk.add_point(fc, None)?, m: sk.add_point(fm, None)?, r: minor * k })
                } else {
                    None
                }
            }
            Geom2::Spline { pts, control, degree } => {
                let mut idx = Vec::new();
                // A spline past the cap keeps every n-th point and always its last, so a loop stays
                // closed (taking the first ones only cut its tail off, #11119).
                let cap = solidcraft_sketch::MAX_SPLINE_POINTS;
                let keep: Vec<&Vec2> = if pts.len() > cap {
                    (0..cap).map(|k| &pts[(k * (pts.len() - 1) + (cap - 1) / 2) / (cap - 1)]).collect()
                } else {
                    pts.iter().collect()
                };
                for p in keep {
                    let i = pt(sk, *p)?;
                    if idx.last() != Some(&i) {
                        idx.push(i);
                    }
                }
                (idx.len() >= 2).then_some(CurveKind::Spline {
                    pts: idx,
                    control: *control,
                    degree: *degree,
                    periodic: false,
                    nurbs: None,
                    handles: Vec::new(),
                })
            }
            // A spline with its own knots keeps every control point, as the knots count them
            // (#9355): only its two ends join other curves' ends; the points between are its own,
            // even where two of them coincide. One that is no valid sketch spline (too many
            // points for one) is drawn as before, evenly spaced over a share of its points.
            Geom2::Nurbs { pts, degree, knots, weights } => {
                let nurbs = solidcraft_sketch::Nurbs { knots: knots.clone(), weights: weights.clone() };
                match (pts.first(), pts.last()) {
                    (Some(first), Some(last)) if nurbs.check(pts.len(), *degree).is_ok() => {
                        let mut idx = Vec::with_capacity(pts.len());
                        idx.push(pt(sk, *first)?);
                        for p in pts.iter().take(pts.len() - 1).skip(1) {
                            idx.push(sk.add_point(f(*p), None)?);
                        }
                        idx.push(pt(sk, *last)?);
                        Some(CurveKind::Spline { pts: idx, control: true, degree: *degree, periodic: false, nurbs: Some(nurbs), handles: Vec::new() })
                    }
                    _ => {
                        let cap = solidcraft_sketch::MAX_SPLINE_POINTS;
                        let keep: Vec<&Vec2> = if pts.len() > cap {
                            (0..cap).map(|k| &pts[(k * (pts.len() - 1) + (cap - 1) / 2) / (cap - 1)]).collect()
                        } else {
                            pts.iter().collect()
                        };
                        let mut idx = Vec::new();
                        for p in keep {
                            let i = pt(sk, *p)?;
                            if idx.last() != Some(&i) {
                                idx.push(i);
                            }
                        }
                        (idx.len() >= 2).then_some(CurveKind::Spline {
                            pts: idx,
                            control: true,
                            degree: *degree,
                            periodic: false,
                            nurbs: None,
                            handles: Vec::new(),
                        })
                    }
                }
            }
            Geom2::Conic { a, apex, b, rho } => {
                let (a_i, b_i) = (pt(sk, *a)?, pt(sk, *b)?);
                let fx = f(*apex);
                if a_i != b_i
                    && sk.sketch().point(a_i).is_some_and(|pa| fx.dist(pa) > 1e-12)
                    && sk.sketch().point(b_i).is_some_and(|pb| fx.dist(pb) > 1e-12)
                {
                    let x_i = sk.add_point(fx, None)?;
                    Some(CurveKind::Conic { a: a_i, b: b_i, apex: x_i, rho: *rho })
                } else {
                    None
                }
            }
            Geom2::Text { text, at, height, angle } => {
                texts.push(Geom2::Text { text: text.clone(), at: f(*at), height: height * k, angle: *angle });
                None
            }
        };
        // A shape with a size the sketch cannot hold (a radius from 1e9 up) is the sketch's
        // refusal; one with no size at all, which the sketch also refuses, is not.
        let added = match made {
            None => None,
            Some(kind) => {
                let too_big =
                    matches!(kind, CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. } if r.is_finite() && r >= solidcraft_sketch::MAX_COORD);
                match sk.add_curve(kind, None) {
                    Ok(c) => Some(Ok(c)),
                    // A full sketch is an error, so the insert is undone: carrying on would leave a
                    // part of the drawing with no word of the rest (#32879).
                    Err(e @ solidcraft_sketch::SketchError::TooLarge) => return Err(e.into()),
                    Err(e) => too_big.then_some(Err(e)),
                }
            }
        };
        match added {
            Some(Ok(c)) => curves.push(c),
            none_or_refused => {
                let name = match g {
                    Geom2::Point(_) | Geom2::Text { .. } => continue,
                    Geom2::Line(..) => "line",
                    Geom2::Circle(..) => "circle",
                    Geom2::Arc { .. } => "arc",
                    Geom2::Ellipse { .. } => "ellipse",
                    Geom2::Spline { .. } | Geom2::Nurbs { .. } => "spline",
                    Geom2::Conic { .. } => "elliptical arc",
                };
                let kind = if none_or_refused.is_some() { &mut dropped.refused } else { &mut dropped.empty };
                *kind.entry(name).or_default() += 1;
            }
        }
    }
    Ok((curves, texts, dropped))
}

/// The notes for the shapes of a DXF that came to nothing: those with no length or size to draw,
/// and those the sketch refused for another reason.
fn dropped_notes(dropped: &Dropped) -> Vec<String> {
    let list =
        |m: &std::collections::BTreeMap<&'static str, usize>| m.iter().map(|(name, n)| format!("{n} {name}(s)")).collect::<Vec<_>>().join(", ");
    let mut notes = Vec::new();
    if !dropped.empty.is_empty() {
        notes.push(format!("{} with no length or size to draw were left out", list(&dropped.empty)));
    }
    if !dropped.refused.is_empty() {
        notes.push(format!("{} the sketch would not take (a size beyond its range) were left out", list(&dropped.refused)));
    }
    notes
}

/// The points a sketch draws a free-form curve through: its extent is theirs. `None` when a sketch
/// does not take the curve, which is then measured by its control points.
fn drawn_points(g: &Geom2) -> Option<Vec<Vec2>> {
    let mut sk = Sketch::new();
    let (made, _) = add_geometry(&mut sk, std::slice::from_ref(g), &|p| p, 1.0, 1e-9).ok()?;
    let drawn: Vec<Vec2> = made.iter().flat_map(|c| sk.polyline(*c)).collect();
    (!drawn.is_empty()).then_some(drawn)
}

/// The box around a drawing's geometry (arcs, circles and curves by their extent).
pub(super) fn bounds_of(geom: &[Geom2]) -> Option<(Vec2, Vec2)> {
    let mut pts: Vec<Vec2> = Vec::new();
    for g in geom {
        match g {
            Geom2::Point(p) => pts.push(*p),
            Geom2::Line(a, b) => pts.extend([*a, *b]),
            Geom2::Circle(c, r) => pts.extend([*c + Vec2::new(*r, *r), *c - Vec2::new(*r, *r)]),
            Geom2::Arc { c, a, b } => {
                let r = c.dist(*a);
                let (a0, mut a1) = ((*a - *c).angle(), (*b - *c).angle());
                while a1 <= a0 {
                    a1 += std::f64::consts::TAU;
                }
                pts.extend([*a, *b]);
                // The four extreme directions that lie on the arc.
                for q in 0..4 {
                    let mut d = f64::from(q) * std::f64::consts::FRAC_PI_2;
                    while d < a0 {
                        d += std::f64::consts::TAU;
                    }
                    if d < a1 {
                        pts.push(*c + Vec2::from_angle(d) * r);
                    }
                }
            }
            // As the sketch draws them: an ellipse reaches its two radii only along its axes, and a
            // spline stays inside its control points' hull (weights are positive) but seldom reaches it.
            Geom2::Ellipse { c, major, minor } => pts.extend(drawn_points(g).unwrap_or_else(|| {
                let r = c.dist(*major).max(*minor);
                vec![*c + Vec2::new(r, r), *c - Vec2::new(r, r)]
            })),
            Geom2::Spline { pts: sp, .. } | Geom2::Nurbs { pts: sp, .. } => pts.extend(drawn_points(g).unwrap_or_else(|| sp.clone())),
            // Points along the curve, not its apex, which can lie well outside it (an elliptical
            // arc of a DXF comes in as conics, #8155).
            Geom2::Conic { a, apex, b, rho } if *rho > 0.0 && *rho < 1.0 => {
                let seg = cad_values::Seg2::Conic { a: *a, apex: *apex, b: *b, w: rho / (1.0 - rho) };
                pts.extend((0..=64).map(|i| seg.point_at(f64::from(i) / 64.0)));
            }
            Geom2::Conic { a, apex, b, .. } => pts.extend([*a, *apex, *b]),
            Geom2::Text { at, .. } => pts.push(*at),
        }
    }
    let first = *pts.first()?;
    let (lo, hi) = pts.iter().fold((first, first), |(lo, hi), p| (Vec2::new(lo.x.min(p.x), lo.y.min(p.y)), Vec2::new(hi.x.max(p.x), hi.y.max(p.y))));
    (lo.x.is_finite() && lo.y.is_finite() && hi.x.is_finite() && hi.y.is_finite()).then_some((lo, hi))
}

/// A drawing as read: its geometry, the box around it, its text, and what the reading warns
/// about (an SVG cubic kept as drawn that the curve check refuses, #16190).
type Drawing = (Vec<Geom2>, (Vec2, Vec2), String, Vec<String>);

/// The drawing's geometry and the box around it; a drawing with none is an error that says why
/// (#9641).
/// The dots per inch an SVG's pixels are read at: `dpi`, else CSS's 96 (#20240).
fn dpi_of(p: &Value, cmd: &str, svg: bool) -> Result<f64> {
    let Some(v) = p.get("dpi").filter(|v| !v.is_null()) else { return Ok(solidcraft_io::SVG_DEFAULT_DPI) };
    if !svg {
        return Err(bad(cmd, "`dpi` is for SVG drawings; a DXF has no pixels"));
    }
    v.as_f64().filter(|d| (1.0..=10000.0).contains(d)).ok_or_else(|| bad(cmd, "`dpi` must be a number from 1 to 10000 (dots per inch)"))
}

/// Entity kinds with their counts, as words: `2 HATCH and 1 SOLID`.
fn entity_list(kinds: &[(String, usize)]) -> String {
    let parts: Vec<String> = kinds.iter().map(|(name, n)| format!("{n} {name}")).collect();
    match parts.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => parts.join(""),
    }
}

fn read_drawing(p: &Value, cmd: &str, svg: bool) -> Result<Drawing> {
    let text = source_text(p, cmd, svg)?;
    let dpi = dpi_of(p, cmd, svg)?;
    let (geom, warnings) = if svg {
        solidcraft_io::read_svg_drawing_at(&text, dpi)
            .map(|d| (d.geometry, d.warnings.iter().map(ToString::to_string).chain(d.left_out.warnings()).collect()))
    } else {
        let noted = |(g, left_out): (Vec<_>, Vec<(String, usize)>)| {
            let note = (!left_out.is_empty())
                .then(|| format!("{} entities are not read (a flat import takes lines, arcs, circles, polylines, ellipses, splines, points and text in model space)", entity_list(&left_out)));
            (g, note.into_iter().collect::<Vec<String>>())
        };
        solidcraft_io::read_dxf_counting(&text).map(noted).or_else(|e| {
            // Long splines kept whole carry more than thinned ones, and an INSERT array repeats
            // it, so a drawing can pass the reader's work limit only for that: read it thinned.
            let Ok((g, mut warnings)) = solidcraft_io::read_dxf_thinned(&text).map(noted) else { return Err(e) };
            warnings.push(thinned_note("read", &e.to_string()));
            Ok((g, warnings))
        })
    }
    .map_err(|e| drawing_error(p, svg, e.to_string()))?;
    let Some(bounds) = bounds_of(&geom) else {
        let why = if svg { solidcraft_io::svg_nothing_to_import(&text) } else { "the DXF has no entities SolidCraft reads".to_string() };
        return Err(drawing_error(p, svg, why));
    };
    Ok((geom, bounds, text, warnings))
}

/// The warning for a DXF whose long splines were thinned because it could not be `done` ("read",
/// "added") with them whole, and `why`.
fn thinned_note(done: &str, why: &str) -> String {
    format!(
        "the drawing could not be {done} with its long SPLINEs kept whole ({why}), so each SPLINE with more than 500 control points was thinned to 500, as before"
    )
}

/// The box around a drawing, as the reply describes it: `min`, `max` and the span between them.
fn drawing_box((lo, hi): (Vec2, Vec2)) -> DrawingBox {
    DrawingBox { min: [lo.x, lo.y], max: [hi.x, hi.y], width: hi.x - lo.x, height: hi.y - lo.y }
}

/// How big a drawing is in its own file, to size it before it is inserted.
fn drawing_bounds(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.drawing_bounds";
    let name_is_dxf = str_(p, "path").is_some_and(|x| x.to_ascii_lowercase().ends_with(".dxf"));
    let svg = match str_(p, "format") {
        Some(f) => !f.eq_ignore_ascii_case("dxf"),
        None => !name_is_dxf,
    };
    let (geom, bounds, text, _) = read_drawing(p, cmd, svg)?;
    // Only an SVG names a sheet, and only when it says how big its sheet is.
    let dpi = dpi_of(p, cmd, svg)?;
    let sheet = svg.then(|| solidcraft_io::svg_sheet_at(&text, dpi)).flatten().map(drawing_box);
    // The window's Auto figure: what it takes to fit a sketch, worked out here on the same read.
    let auto_simplify = if bool_(p, "fit").unwrap_or(false) {
        let span = (bounds.1.x - bounds.0.x).max(bounds.1.y - bounds.0.y);
        fit_simplify(&geom, span)
    } else {
        None
    };
    reply(cmd, DrawingBoundsResult { drawing: drawing_box(bounds), sheet, edges: geom.len(), auto_simplify, param_warnings: Vec::new() })
}

/// The most a drawing may be simplified by, in mm: `simplify` is brought inside this.
const MAX_SIMPLIFY_MM: f64 = 100.0;
/// The most `tolerance` joins ends across, mm.
const MAX_JOIN_MM: f64 = 10.0;

/// The join tolerance the insert commands use when the caller gives none, in mm of the drawing's
/// place.
const DEFAULT_TOLERANCE_MM: f64 = 1e-4;

/// The smallest Simplify distance (mm on the drawing, to 0.01) at which the insert would add
/// `geom` to a sketch on a scratch model: `Some(0.0)` when it fits as drawn, `None` when no
/// distance up to the cap (a hundredth of its span, and [`MAX_SIMPLIFY_MM`]) does. Counted as
/// `sketch.insert_svg` adds it, so a drawing whose curves the sketch cannot take as drawn (a
/// field of splines the simplify distance leaves as drawn) says none fits rather than guessing.
fn fit_simplify(geom: &[Geom2], span: f64) -> Option<f64> {
    let cap = MAX_SIMPLIFY_MM.min(span * 0.01);
    if !(cap > 0.0 && cap.is_finite()) {
        return None;
    }
    let fits = |d: f64| {
        // As drawn is a borrow: a drawing too large for the sketch is refused before it is
        // copied, which is the common case for a window that asks.
        let cut: std::borrow::Cow<[Geom2]> =
            if d > 0.0 { std::borrow::Cow::Owned(simplify_lines(geom, d, DEFAULT_TOLERANCE_MM).0) } else { std::borrow::Cow::Borrowed(geom) };
        if cut.len() > solidcraft_sketch::limits::max_points() {
            return false;
        }
        let mut sk = Sketch::new();
        add_geometry(&mut sk, cut.as_ref(), &|q: Vec2| q, 1.0, DEFAULT_TOLERANCE_MM).is_ok()
    };
    if fits(0.0) {
        return Some(0.0);
    }
    if !fits(cap) {
        return None;
    }
    // Bisect for the smallest distance that fits, on the 0.01 mm the window's box steps in.
    let (mut no, mut yes) = (0.0_f64, cap);
    for _ in 0..40 {
        if yes - no <= 0.005 {
            break;
        }
        let mid = ((no + yes) / 2.0 * 100.0).ceil() / 100.0;
        if mid <= no || mid >= yes {
            break;
        }
        if fits(mid) {
            yes = mid;
        } else {
            no = mid;
        }
    }
    Some(if cap >= 0.01 { (yes * 100.0).ceil() / 100.0 } else { yes })
}

/// Why a drawing was not simplified as far as asked (a run too complex for the work budget):
/// it is inserted as drawn, never coarser than the tolerance allows.
fn simplify_short_note() -> &'static str {
    "part of the drawing has too many edges to simplify within the time allowed; that part was inserted as drawn"
}

/// `geom` with runs of consecutive lines that meet end to end replaced by fewer lines following
/// the same outline within `tol` (file units): no removed vertex lies further than `tol` from the
/// lines kept, so no point of the outline moves by more than that. Every other entity is left
/// as it is, and ends a run. The second value is false when the work budget ran out, when the
/// run is kept as drawn.
fn simplify_lines(geom: &[Geom2], tol: f64, join: f64) -> (Vec<Geom2>, bool) {
    let mut out: Vec<Geom2> = Vec::with_capacity(geom.len());
    if !(tol > 0.0 && tol.is_finite()) {
        out.extend_from_slice(geom);
        return (out, true);
    }
    let mut complete = true;
    let mut run: Vec<Vec2> = Vec::new();
    let flush = |run: &mut Vec<Vec2>, out: &mut Vec<Geom2>, complete: &mut bool| {
        if run.len() >= 2 {
            let (kept, done) = douglas_peucker(run, tol);
            *complete &= done;
            for pair in kept.windows(2) {
                out.push(Geom2::Line(pair[0], pair[1]));
            }
        }
        run.clear();
    };
    for item in geom {
        match item {
            Geom2::Line(a, b) => {
                match run.last() {
                    // The run goes on through the vertex shared with the line before it.
                    Some(end) if end.dist(*a) <= join => {}
                    // A new run: the line before it ended elsewhere (or there is none yet).
                    None => {}
                    Some(_) => flush(&mut run, &mut out, &mut complete),
                }
                if run.is_empty() {
                    run.push(*a);
                }
                run.push(*b);
            }
            other => {
                flush(&mut run, &mut out, &mut complete);
                out.push(other.clone());
            }
        }
    }
    flush(&mut run, &mut out, &mut complete);
    (out, complete)
}

/// The points of `points` that keep their outline within `tol`: Douglas-Peucker on a stack (no
/// recursion, so a drawing of a million vertices cannot overflow it), with a work budget so one
/// cannot hold an import for long. Its ends are always kept. When the budget runs out, the run
/// is kept as drawn (never a coarser outline than asked for) and the second value is false.
fn douglas_peucker(points: &[Vec2], tol: f64) -> (Vec<Vec2>, bool) {
    let n = points.len();
    if n <= 2 {
        return (points.to_vec(), true);
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut stack = vec![(0usize, n - 1)];
    let budget = n.saturating_mul(64).saturating_add(100_000);
    let mut work = 0usize;
    let mut complete = true;
    while let Some((i, j)) = stack.pop() {
        if j <= i + 1 {
            continue;
        }
        let (a, b) = (points[i], points[j]);
        let mut farthest = 0.0;
        let mut at = i;
        for (k, q) in points.iter().enumerate().take(j).skip(i + 1) {
            work += 1;
            let d = point_segment_distance(*q, a, b);
            if d > farthest {
                farthest = d;
                at = k;
            }
        }
        if farthest > tol {
            keep[at] = true;
            stack.push((i, at));
            stack.push((at, j));
        }
        if work > budget {
            keep.iter_mut().for_each(|k| *k = true);
            complete = false;
            break;
        }
    }
    let kept: Vec<Vec2> = points.iter().zip(&keep).filter(|(_, kept)| **kept).map(|(p, _)| *p).collect();
    (kept, complete)
}

/// The distance from `p` to the segment `a`–`b` (its nearest point, not its line's): the
/// projection and the nearest point are the geometry layer's ([`Seg2Geom::closest_param`]).
fn point_segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let segment = Seg2::Line { a, b };
    segment.point_at(segment.closest_param(p)).dist(p)
}

fn insert(s: &mut Session, p: &Value, cmd: &str, svg: bool) -> Result<Value> {
    if !svg && let Some(key) = ["flip_x", "flip_y"].into_iter().find(|k| p.get(*k).is_some_and(|v| !v.is_null())) {
        return Err(bad(cmd, format!("`{key}` is for SVG drawings; a DXF is not mirrored on insert")));
    }
    let flip_flag = |key: &str| -> Result<bool> {
        match p.get(key) {
            None | Some(Value::Null) => Ok(false),
            Some(Value::Bool(b)) => Ok(*b),
            Some(_) => Err(bad(cmd, format!("`{key}` must be true or false"))),
        }
    };
    let (flip_x, flip_y) = (flip_flag("flip_x")?, flip_flag("flip_y")?);
    let group = match p.get("group") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`group` must be true or false")),
    };
    if !svg && want_3d(p, cmd)? {
        if group {
            return Err(bad(cmd, "`group` does not apply with `three_d`: the 3D lines come in ungrouped"));
        }
        if num_any(p, "simplify").is_some_and(|d| d != 0.0) {
            return Err(bad(cmd, "`simplify` does not apply with `three_d`: every segment comes in as drawn"));
        }
        let text = source_text(p, cmd, false)?;
        let (mut geom3, mut skipped) = solidcraft_io::read_dxf_3d_counting(&text).map_err(|e| drawing_error(p, false, e.to_string()))?;
        let fresh = s.active_sketch.is_none();
        // The text goes flat into a sketch of its own. What is read here is not left out.
        let want_text = bool_(p, "text_sketch").unwrap_or(false);
        let mut notes: Vec<String> = Vec::new();
        let mut labels = Vec::new();
        if want_text && fresh {
            // Text that can't be read does not stop the lines, which come in without this option.
            match solidcraft_io::read_dxf_labels(&text) {
                Ok(read) => labels = read,
                Err(e) => notes.push(format!("the drawing's text could not be read, so it was left out: {e}")),
            }
        }
        for (name, count) in &mut skipped {
            let read = labels.iter().filter(|l| name.eq_ignore_ascii_case(label_kind(l))).count();
            *count = count.saturating_sub(read);
        }
        skipped.retain(|(_, count)| *count > 0);
        if let Some(names) = layer_names(p, cmd)? {
            let mut have = solidcraft_io::layers_3d(&geom3);
            for l in &labels {
                if !have.contains(&l.layer) {
                    have.push(l.layer.clone());
                }
            }
            let mut keep = Vec::new();
            for n in &names {
                match have.iter().find(|h| h.eq_ignore_ascii_case(n)) {
                    Some(h) => keep.push(h.clone()),
                    None => return Err(bad(cmd, format!("the drawing has no layer {n:?}; its layers are: {}", have.join(", ")))),
                }
            }
            geom3.retain(|g| keep.contains(&g.layer));
            labels.retain(|l| keep.iter().any(|k| k.eq_ignore_ascii_case(&l.layer)));
        }
        let texts: Vec<Geom2> = labels.into_iter().map(|l| l.text).collect();
        let Some((lo, hi)) = solidcraft_io::bounds_3d(&geom3) else {
            return Err(drawing_error(p, false, "the DXF has no lines, polylines or points to read in 3D".into()));
        };
        // A size in millimetres wins over a factor, as in 2D; the aspect ratio is kept.
        let sized_by = |key: &str, from: f64, to: f64| -> Result<Option<f64>> {
            match num(p, key).filter(|v| v.is_finite() && *v > 0.0) {
                None => Ok(None),
                Some(_) if !(to - from > 1e-9) => Err(bad(cmd, format!("the drawing has no {key} to size by"))),
                Some(v) => Ok(Some(v / (to - from))),
            }
        };
        let k = match (sized_by("width", lo[0], hi[0])?, sized_by("height", lo[1], hi[1])?) {
            (Some(k), _) | (None, Some(k)) => k,
            (None, None) => num(p, "scale").filter(|k| *k > 1e-9 && *k < 1e6).unwrap_or(1.0),
        };
        let angle = angle_within_file(p.get("angle").and_then(Value::as_f64).filter(|a| a.is_finite()).unwrap_or(0.0), cmd)?.to_radians();
        let off = opt_vec2(cmd, p, "at")?.unwrap_or(Vec2::ZERO);
        // `at_z` moves the placed drawing up or down, as `at` moves it across.
        let at_z = num(p, "at_z").filter(|z| z.is_finite()).unwrap_or(0.0);
        // The pivot's height stays 0, so `center` brings the middle of the box to the origin in X and
        // Y only and both keep the file's own heights (scaled); `at_z` is what moves them.
        let pivot = match str_(p, "align") {
            None | Some("origin") => [0.0, 0.0, 0.0],
            Some("center") => [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, 0.0],
            Some(_) => return Err(bad(cmd, "`align` must be \"origin\" or \"center\"")),
        };
        // Placed in millimetres first, so `flatten` is the distance in the sketch, not in the file.
        solidcraft_io::place_entities(&mut geom3, pivot, k, angle, [off.x, off.y, at_z]);
        let flatten = num_any(p, "flatten").filter(|t| t.is_finite() && *t > 0.0).unwrap_or(0.0);
        let (flattened, left) = solidcraft_io::flatten_closed_loops(&mut geom3, flatten);
        let by_layer = bool_(p, "by_layer").unwrap_or(true);
        let mut reply = super::sketch_3d::insert_drawing_3d(s, p, cmd, &geom3, by_layer)?;
        if want_text && !fresh {
            notes.push("`text_sketch` needs a new sketch: the sketch being edited is 3D and holds no text".into());
        } else if !texts.is_empty() {
            // Placed like the points around it.
            let f = placement(Vec2::new(pivot[0], pivot[1]), Vec2::new(k, k), angle, off);
            let total = texts.len();
            let texts: Vec<Geom2> = texts
                .into_iter()
                .filter_map(|g| match g {
                    Geom2::Text { text, at, height, angle } => Some(Geom2::Text { text, at: f(at), height: height * k, angle }),
                    _ => None,
                })
                .collect();
            // The sketch is flat, so it lies at the height of the file's points (the labels belong to
            // them; the file's other lines may run far above or below), else at the middle of the
            // placed heights, and moves with them (Place by, Z box) instead of staying at Z 0.
            let heights: Vec<f64> =
                geom3.iter().filter_map(|g| if let solidcraft_io::Geom3::Point(p) = &g.geom { Some(p.z) } else { None }).collect();
            let z = if heights.is_empty() {
                solidcraft_io::bounds_3d(&geom3).map_or(0.0, |(lo, hi)| (lo[2] + hi[2]) * 0.5)
            } else {
                heights.iter().sum::<f64>() / heights.len() as f64
            };
            let plane = json!({"origin": [0.0, 0.0, z], "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 1.0, 0.0]});
            if let Some((sketch, n)) = texts_into_own_sketch(s, cmd, plane, texts, angle)? {
                notes.extend(text_left_out_note(n, total));
                if let Some(map) = reply.as_object_mut() {
                    map.insert("text_sketch".into(), json!(sketch));
                    map.insert("texts".into(), json!(n));
                }
            }
        }
        if !skipped.is_empty() {
            notes.push(format!("{} entities are not read in 3D (lines, polylines, points, arcs and circles are)", entity_list(&skipped)));
        }
        if flattened + left > 0 {
            notes.push(format!(
                "{flattened} closed loops were snapped onto their best-fit plane (within {flatten} mm); {left} deviate more or do not settle on a plane and stay as measured"
            ));
        }
        // The reply has a `warnings` list only when it has something to say.
        if let Some(map) = reply.as_object_mut()
            && !notes.is_empty()
        {
            let list = map.entry("warnings").or_insert_with(|| json!([]));
            if let Some(list) = list.as_array_mut() {
                list.extend(notes.into_iter().map(Value::from));
            }
        }
        return Ok(reply);
    }
    if !svg && let Some(key) = ["layers", "by_layer", "flatten"].into_iter().find(|k| p.get(*k).is_some_and(|v| !v.is_null())) {
        return Err(bad(cmd, format!("`{key}` needs `three_d: true`: a flat import reads every layer as one drawing")));
    }
    let (geom, (lo, hi), text, mut warnings) = read_drawing(p, cmd, svg)?;
    if !svg && solidcraft_io::read_dxf_3d(&text).is_ok_and(|g| solidcraft_io::spans_z(&g, 1e-6)) {
        warnings
            .push("the drawing leaves one plane; it was flattened onto the sketch plane. Pass `three_d: true` to keep its Z in a 3D sketch".into());
    }
    if !svg {
        warnings.extend(solidcraft_io::dxf_unit_note(&text));
    }
    // The drawing's own span, for `simplify`'s cap: `size_from` below may replace `lo` and `hi`
    // with the SVG's sheet, which is not what is simplified.
    let drawing_span = (hi.x - lo.x).max(hi.y - lo.y);
    // What `width`, `height` and `align: center` refer to: the drawn geometry, or the SVG sheet.
    let (lo, hi) = match str_(p, "size_from") {
        None | Some("geometry") => (lo, hi),
        Some("viewbox") if !svg => return Err(bad(cmd, "`size_from: viewbox` is for SVG drawings; a DXF has no sheet")),
        Some("viewbox") => solidcraft_io::svg_sheet_at(&text, dpi_of(p, cmd, svg)?)
            .ok_or_else(|| bad(cmd, "the SVG has no viewBox or width and height to size by"))?,
        Some(_) => return Err(bad(cmd, "`size_from` must be \"geometry\" or \"viewbox\"")),
    };
    // A size in millimetres wins over a factor; the aspect ratio is always kept.
    let natural = (hi.x - lo.x, hi.y - lo.y);
    let sized = |key: &str, of: fn(&(f64, f64)) -> f64| -> Result<Option<f64>> {
        let Some(v) = p.get(key) else { return Ok(None) };
        let want = v.as_f64().filter(|w| w.is_finite() && *w > 0.0).ok_or_else(|| bad(cmd, format!("`{key}` must be a positive number (mm)")))?;
        let have = Some(of(&natural)).filter(|h| *h > 1e-9).ok_or_else(|| bad(cmd, format!("the drawing has no {key} to size")))?;
        Ok(Some(want / have))
    };
    let from_size = match sized("width", |n| n.0)? {
        Some(k) => Some(k),
        None => sized("height", |n| n.1)?,
    };
    let k = from_size.or_else(|| num(p, "scale")).filter(|k| *k > 1e-9 && *k < 1e6).unwrap_or(1.0);
    let angle = match p.get("angle") {
        Some(v) => {
            angle_within_file(v.as_f64().filter(|a| a.is_finite()).ok_or_else(|| bad(cmd, "`angle` must be a number (degrees)"))?, cmd)?.to_radians()
        }
        None => 0.0,
    };
    let pivot = match str_(p, "align") {
        None | Some("origin") => Vec2::ZERO,
        Some("center") => (lo + hi) * 0.5,
        Some(_) => return Err(bad(cmd, "`align` must be \"origin\" or \"center\"")),
    };
    let off = opt_vec2(cmd, p, "at")?.unwrap_or(Vec2::ZERO);
    let mut created = None;
    if s.active_sketch.is_none() {
        let mut cp = json!({"plane": p.get("plane").cloned().unwrap_or(json!("XY")), "project_edges": false});
        if let Some(n) = str_(p, "name") {
            cp["name"] = json!(n);
        }
        let r = (super::find_command("sketch.create").ok_or_else(|| bad(cmd, "sketch.create"))?.run)(s, &cp)?;
        created = r.get("sketch").and_then(Value::as_u64);
    }
    let tol = num_any(p, "tolerance").filter(|t| t.is_finite() && *t > 0.0).unwrap_or(1e-4).clamp(1e-9, MAX_JOIN_MM);
    let sx = if flip_x { -k } else { k };
    let sy = if flip_y { -k } else { k };
    let f = placement(pivot, Vec2::new(sx, sy), angle, off);
    let mirrored = flip_x != flip_y;
    let text_angle = if flip_x && flip_y { angle + std::f64::consts::PI } else { angle };
    // `simplify` is measured on the drawing as it is drawn, so it means the same at any size
    // factor: the preview, imported at scale 1, then simplifies exactly as the confirmed command
    // does. It is never more than a hundredth of the drawing's own span, so a drawing cannot be
    // simplified away altogether.
    let simplify = num_any(p, "simplify").filter(|s| *s > 0.0).map(|s| s.clamp(0.0, MAX_SIMPLIFY_MM)).unwrap_or(0.0);
    let geom = if simplify > 0.0 {
        let tol_file = simplify.min(drawing_span * 0.01);
        let (simplified, complete) = simplify_lines(&geom, tol_file, tol / k);
        if !complete {
            warnings.push(simplify_short_note().into());
        }
        simplified
    } else {
        geom
    };
    // A text keeps its own turn (an SVG `rotate(90)` is a quarter turn) and takes the insert's `angle`
    // on top of it (plus half a turn when both flips are on); the design stores the sum, and a file holds no angle past 1e9 radians.
    if let Some(sum) = geom
        .iter()
        .filter_map(|g| if let Geom2::Text { angle: own, .. } = g { Some(own + text_angle) } else { None })
        .find(|a| a.abs() > solidcraft_doc::format::MAX_REAL)
    {
        return Err(bad(
            cmd,
            format!(
                "`angle` {:e} degrees turns a text of the drawing to {sum:e} radians, past the {:e} radians a design file holds: give a smaller angle",
                angle.to_degrees(),
                solidcraft_doc::format::MAX_REAL
            ),
        ));
    }
    // A dense SVG/DXF (a floorplan) can yield far more entities than a sketch takes; refuse
    // before adding so the message names the cap and what reduces it (#10874). Scale alone does
    // not shrink the count; `simplify` does.
    let fixed = bool_(p, "fixed").unwrap_or(false);
    let want_own = !svg && bool_(p, "text_sketch").unwrap_or(false);
    // Text that gets a sketch of its own stays out of the group too.
    let own_text = want_own && created.is_some();
    let place = |s: &mut Session, geom: &[Geom2]| -> Result<_> {
        let limit = solidcraft_sketch::limits::max_points();
        // A group adds its axis: one line and its two points.
        let axis = if group { 2 } else { 0 };
        if geom.len() + axis > limit {
            // Not a parameter's fault: the drawing itself is too dense (and `simplify`, a parameter,
            // is what brings it under the cap), so the message stands on its own.
            return Err(EngineError::Other(format!(
                "the drawing has {} curves{}, and a sketch takes at most {limit} points or curves: insert it with `simplify` (mm, the Simplify field) so the drawing is followed with fewer edges, split it across sketches or raise Preferences > Sketch > Largest sketch (up to {}); changing scale does not reduce how many curves it has",
                geom.len(),
                if group { " and a group's axis" } else { "" },
                solidcraft_sketch::limits::CEILING_POINTS
            )));
        }
        // `sketch::edit`, but keeping the solve as a typed value for the reply.
        let target = sketch_store::target(s, p, cmd)?;
        edit_solved(s, target, false, Analysis::Freedom, |sk, _| {
            let first = sk.points.len();
            let (cs, texts, dropped) = add_geometry_counting_oriented(sk, geom, &f, k, tol, mirrored)?;
            let gap = small_gap(sk, &(first..sk.points.len()));
            let ids = ids_of(sk, &cs);
            let mut group_ids = ids.clone();
            let (remaining_texts, n_text_in_group) = if group && !own_text {
                let mut n = 0usize;
                for t in texts {
                    let Geom2::Text { text, at, height, angle: own } = t else { continue };
                    let mark = sk.added_mark();
                    let source = LinkSource::Text {
                        text,
                        at,
                        height,
                        angle: own + text_angle,
                        font: None,
                        color: None,
                        style: Default::default(),
                        exprs: Default::default(),
                    };
                    if let Ok(text_geom) = sk.text_source_geometry(&source)
                        && !text_geom.is_empty()
                        && let Ok(link) = sk.add_link(LinkKind::Text, source, &text_geom)
                    {
                        group_ids.extend(ids_of(sk, &sk.link_curves(&link)));
                        n += 1;
                    } else {
                        sk.drop_added(mark);
                    }
                }
                (Vec::new(), n)
            } else {
                (texts, 0)
            };
            let added = first..sk.points.len();
            // As a group: the curves (and text) keep their shape about an origin where the placement
            // puts the file's origin (or the drawing's middle), its axis along the insert angle.
            if group && !group_ids.is_empty() {
                let (points, curves) = (solidcraft_sketch::limits::max_points(), solidcraft_sketch::limits::max_curves());
                if sk.points.len() + 2 > points || sk.curves.len() + 1 > curves {
                    return Err(EngineError::Other(format!(
                        "the drawing fills the sketch ({points} points, {curves} curves at most), which leaves no room for a group's axis line: insert it without Insert as group (`group`), with Simplify, or raise Preferences > Sketch > Largest sketch"
                    )));
                }
            }
            let made = if group && !group_ids.is_empty() {
                Some(sk.make_group_at(&group_ids, GroupScale::Fixed, off, angle, None).map_err(|e| bad(cmd, e.to_string()))?)
            } else {
                None
            };
            // Fixed where it is put: a Fix constraint on every point the drawing added (a circle's
            // or ellipse's radius stays free); for a group, on its axis ends and on the points no
            // member holds. Refused as a whole when the constraints would not fit.
            let to_fix: Vec<usize> = match (&made, fixed) {
                (_, false) => Vec::new(),
                (None, true) => added.collect(),
                (Some(m), true) => {
                    let Some(CurveKind::Line { a, b }) = sk.curve_index(&m.axis).and_then(|i| sk.curves.get(i)).map(|c| &c.kind) else {
                        return Err(bad(cmd, "the group has no axis to fix"));
                    };
                    let members: std::collections::HashSet<&str> =
                        sk.groups.iter().find(|b| b.id == m.group).map(|b| b.points.iter().map(|(id, _)| id.as_str()).collect()).unwrap_or_default();
                    let loose = added.filter(|q| sk.points.get(*q).is_some_and(|pt| !members.contains(pt.id.as_str())));
                    [*a, *b].into_iter().chain(loose).collect()
                }
            };
            let limit = solidcraft_sketch::limits::max_constraints();
            if !to_fix.is_empty() && sk.constraints.len() + to_fix.len() > limit {
                return Err(bad(cmd, format!("fixing the drawing's points needs more than the sketch's {limit} constraints")));
            }
            // A batch finds each Fix's id, and any Fix the sketch already has, without searching
            // every constraint and id for each point.
            if !to_fix.is_empty() {
                let mut batch = sk.batch();
                for q in &to_fix {
                    batch.add_constraint(ConstraintKind::Fix { p: *q }, None)?;
                }
            }
            Ok(((ids, remaining_texts, n_text_in_group, to_fix.len(), made, dropped, gap), Left::Unsolved))
        })
    };
    let ((curves, texts, n_text_in_group, n_fixed, made, dropped, gap), report) = match place(s, &geom) {
        // The drawing could not be added with its long splines kept whole (#10875), whatever the reason:
        // too many points or curves for the sketch, no room left for a group's axis. Nothing the drawing
        // imported before may be refused, so it is read as it was before, each SPLINE past the point cap
        // thinned to the cap, and added instead; what that gives, an import or its error, is the answer.
        // A drawing that fails for a reason the thinned read cannot cure is read and added twice before
        // that error comes back.
        Err(e) if !svg => {
            let thin = solidcraft_io::read_dxf_thinned(&text)
                .ok()
                .map(|(g, _)| if simplify > 0.0 { simplify_lines(&g, simplify.min(drawing_span * 0.01), tol / k).0 } else { g });
            match thin.filter(|g| *g != geom) {
                Some(g) => {
                    let done = place(s, &g)?;
                    warnings.push(thinned_note("added", &e.to_string()));
                    done
                }
                None => return Err(e),
            }
        }
        r => r?,
    };
    // Said of a DXF only: an SVG's import is the subject of its own notes.
    if !svg {
        warnings.extend(dropped_notes(&dropped));
    }
    warnings.extend(gap);
    if group && made.is_none() {
        warnings.push("the drawing has no curves to make a group of; nothing was made a group".into());
    }
    let info = report.map(|rep| SketchSolve { solved: rep.keeps_orientation(), dof: rep.shown_dof() });
    // Text becomes sketch text.
    let id = sketch_store::active(s).ok_or_else(|| bad(cmd, "no sketch"))?;
    let mut text_sketch = None;
    let n_text = if own_text {
        // The drawing's own sketch is finished first: only one sketch is edited at a time.
        (super::find_command("sketch.finish").ok_or_else(|| bad(cmd, "sketch.finish"))?.run)(s, &json!({}))?;
        let plane = p.get("plane").cloned().unwrap_or(json!("XY"));
        let total = texts.iter().filter(|t| matches!(t, Geom2::Text { .. })).count();
        match texts_into_own_sketch(s, cmd, plane, texts, angle)? {
            Some((sketch, n)) => {
                warnings.extend(text_left_out_note(n, total));
                text_sketch = Some(sketch);
                n
            }
            None => 0,
        }
    } else {
        if want_own {
            warnings.push("`text_sketch` needs a new sketch: the drawing went into the sketch being edited, text included".into());
        }
        if group { n_text_in_group } else { add_texts(s, id, texts, text_angle)? }
    };
    if mirrored && n_text > 0 {
        warnings.push("the drawing's text was placed at its flipped position without mirroring its letters".into());
    }
    reply(
        cmd,
        DrawingInserted {
            sketch: id,
            created_sketch: created,
            curves: curves.len(),
            texts: n_text,
            text_sketch,
            fixed: fixed.then_some(n_fixed),
            group: made.map(|m| InsertedGroup { id: m.group, axis: m.axis, origin: m.origin }),
            info,
            created: None,
            layers: Vec::new(),
            warnings,
            param_warnings: Vec::new(),
        },
    )
}

/// A warning for a drawing whose outline comes in open by a hair (#38823): how many ends of the
/// curves at the points `added` touch no other curve, and the gap between two of them that reads as
/// an outline left open ([`solidcraft_sketch::outline_gap`]) and that `tolerance` can close. None
/// without such a gap: a drawing has loose ends on purpose too, in dashes, centre marks and hatching.
fn small_gap(sk: &Sketch, added: &std::ops::Range<usize>) -> Option<String> {
    let ends = solidcraft_sketch::loose_ends(sk);
    let open: Vec<usize> = ends.open.into_iter().filter(|p| added.contains(p)).collect();
    let (p, _, apart) = solidcraft_sketch::outline_gap(sk, &open, &ends.untied, MAX_JOIN_MM)?;
    let at = sk.point(p)?;
    let apart = format!("{apart:.6}");
    Some(format!(
        "an outline in the drawing may be open: {} ends touch no other curve, and two of them are {} mm apart, at ({:.3}, {:.3}); a `tolerance` above that joins them",
        open.len(),
        apart.trim_end_matches('0').trim_end_matches('.'),
        at.x,
        at.y
    ))
}

/// The `layers` of a DXF insert: `None` when not given.
fn layer_names(p: &Value, cmd: &str) -> Result<Option<Vec<String>>> {
    match p.get("layers") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| v.as_str().map(str::to_string).ok_or_else(|| bad(cmd, "`layers` must list layer names")))
            .collect::<Result<Vec<_>>>()
            .map(Some),
        Some(_) => Err(bad(cmd, "`layers` must list layer names")),
    }
}

/// Whether a DXF insert reads the drawing in 3D: only when `three_d` is `true`, so an insert
/// that does not ask for it behaves as before.
fn want_3d(p: &Value, cmd: &str) -> Result<bool> {
    match p.get("three_d") {
        Some(Value::Bool(b)) => Ok(*b),
        None | Some(Value::Null) => Ok(false),
        Some(_) => Err(bad(cmd, "`three_d` must be true or false")),
    }
}

fn insert_dxf(s: &mut Session, p: &Value) -> Result<Value> {
    insert(s, p, "sketch.insert_dxf", false)
}

fn insert_svg(s: &mut Session, p: &Value) -> Result<Value> {
    insert(s, p, "sketch.insert_svg", true)
}

/// Link the drawing's texts into sketch `id`, in order, turned by the insert's `angle`; returns
/// how many were linked. A text that can't be linked is skipped, not refused, and leaves nothing
/// behind. All of them go into one copy of the design and the sketch, kept once at the end
/// (#28869): linking a text reads the design only for the sketch's plane and frame, which the
/// texts before it don't change, and the ids each one gets come from the sketch as the texts
/// before it left it, as when each text was kept on its own.
fn add_texts(s: &mut Session, id: u64, texts: Vec<Geom2>, angle: f64) -> Result<usize> {
    if !texts.iter().any(|t| matches!(t, Geom2::Text { .. })) {
        return Ok(0);
    }
    #[cfg(test)]
    super::sketch::design_copies::record();
    let mut doc = (*s.doc).clone();
    let mut sk = sketch_store::read(&doc, id)?.clone();
    let mut n = 0;
    for t in texts {
        let Geom2::Text { text, at, height, angle: own } = t else { continue };
        let mark = sk.added_mark();
        let source =
            LinkSource::Text { text, at, height, angle: own + angle, font: None, color: None, style: Default::default(), exprs: Default::default() };
        if super::sketch_project::add_link(s, &doc, id, &mut sk, LinkKind::Text, source, None).is_ok() {
            n += 1;
        } else {
            sk.drop_added(mark);
        }
    }
    // Nothing linked: the design stays as it was, not even replaced by its copy.
    if n > 0 {
        sketch_store::write(&mut doc, id, sk)?;
        s.set_doc(doc);
    }
    Ok(n)
}

/// Put the drawing's `texts` in a new sketch named "Text" on `plane` and finish it; returns the
/// sketch and how many texts it holds. No texts: no sketch.
fn texts_into_own_sketch(s: &mut Session, cmd: &str, plane: Value, texts: Vec<Geom2>, angle: f64) -> Result<Option<(u64, usize)>> {
    if !texts.iter().any(|t| matches!(t, Geom2::Text { .. })) {
        return Ok(None);
    }
    let create = super::find_command("sketch.create").ok_or_else(|| bad(cmd, "sketch.create"))?;
    let made = (create.run)(s, &json!({"plane": plane, "project_edges": false, "name": "Text"}))?;
    let id = made.get("sketch").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "the Text sketch was not made"))?;
    let n = add_texts(s, id, texts, angle)?;
    let finish = super::find_command("sketch.finish").ok_or_else(|| bad(cmd, "sketch.finish"))?;
    (finish.run)(s, &json!({}))?;
    Ok(Some((id, n)))
}

/// What to say when the Text sketch took only `n` of the drawing's `total` texts.
fn text_left_out_note(n: usize, total: usize) -> Option<String> {
    (n < total).then(|| format!("{} of {total} texts were left out of the Text sketch: they are blank, or too small or too large to draw", total - n))
}

/// The DXF type name of a label.
fn label_kind(label: &solidcraft_io::DxfLabel) -> &'static str {
    match label.kind {
        solidcraft_io::DxfTextRecordKind::Text => "TEXT",
        solidcraft_io::DxfTextRecordKind::MText => "MTEXT",
    }
}

fn binary_airfoil_error(p: &Value) -> EngineError {
    airfoil_error(p, "Insert Airfoil needs a Selig or Lednicer .dat coordinate file. This file contains binary data.".into())
}

/// Keep binary controls out of line errors, which quote the offending token. Older
/// files can have a name and comments in a local encoding above the coordinates.
fn binary_airfoil(bytes: &[u8], prefix: bool) -> bool {
    if bytes.iter().any(|&b| b.is_ascii_control() && !char::from(b).is_whitespace()) {
        return true;
    }
    // A prefix can end in the middle of a UTF-8 character.
    let undecodable = |line: &[u8]| std::str::from_utf8(line).is_err_and(|e| !prefix || e.error_len().is_some());
    if !undecodable(bytes) {
        return false;
    }
    if !bytes.contains(&b'\n') {
        // The prefix may be just the start of a long name in a local encoding.
        return !prefix;
    }
    bytes.split(|&b| b == b'\n').map(<[u8]>::trim_ascii).filter(|line| !line.is_empty() && !line.starts_with(b"#")).skip(1).any(undecodable)
}

/// An oversized image needs the same hint as a small one. Inspect only the first 4 KiB.
fn binary_airfoil_prefix(path: &str) -> bool {
    solidcraft_io::vfs::with_reader(path, |file| {
        let mut head = [0; 4096];
        file.read_exact(&mut head).is_ok() && binary_airfoil(&head, true)
    })
    .unwrap_or(false)
}

/// The airfoil file's text, from `text` or the file at `path`.
fn airfoil_text(p: &Value, cmd: &str) -> Result<String> {
    if let Some(t) = str_(p, "text") {
        if t.len() > MAX_AIRFOIL_BYTES {
            return Err(bad(cmd, "the airfoil file is too large"));
        }
        if binary_airfoil(t.as_bytes(), false) {
            return Err(binary_airfoil_error(p));
        }
        return Ok(t.to_string());
    }
    let path = str_(p, "path").filter(|x| !x.trim().is_empty() && x.len() < 4096).ok_or_else(|| bad(cmd, "give `path` or `text`"))?;
    let bytes = solidcraft_io::vfs::read(path, MAX_AIRFOIL_BYTES).map_err(|e| {
        if e.kind() == std::io::ErrorKind::InvalidData && binary_airfoil_prefix(path) {
            return binary_airfoil_error(p);
        }
        EngineError::Other(format!("{path}: {e}"))
    })?;
    if binary_airfoil(&bytes, false) {
        return Err(binary_airfoil_error(p));
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// A problem with the airfoil file's contents, named after the file (or "airfoil" for text).
fn airfoil_error(p: &Value, msg: String) -> EngineError {
    let name = str_(p, "path")
        .and_then(|x| std::path::Path::new(x).file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "airfoil".to_string());
    EngineError::Other(format!("{name}: {msg}"))
}

/// Where a point of an inserted file lands in the sketch: moved so `pivot` is at the origin,
/// scaled per axis by `scale` (a negative `scale.y` mirrors), turned by `angle` (radians,
/// counter-clockwise) and placed at `offset`. The one placement of every insert here.
fn placement(pivot: Vec2, scale: Vec2, angle: f64, offset: Vec2) -> impl Fn(Vec2) -> Vec2 {
    let (sin, cos) = angle.det_sin_cos();
    move |q: Vec2| {
        let v = Vec2::new((q.x - pivot.x) * scale.x, (q.y - pivot.y) * scale.y);
        Vec2::new(v.x * cos - v.y * sin, v.x * sin + v.y * cos) + offset
    }
}

/// Insert an airfoil as one fit point spline through the points of its coordinate file, or of the
/// NACA section its number stands for (#15529), at the chord given, with a line across an open
/// trailing edge (#14202).
fn insert_airfoil(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.insert_airfoil";
    let naca = match p.get("naca").filter(|v| !v.is_null()) {
        None => None,
        Some(_) if ["text", "path"].iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null())) => {
            return Err(bad(cmd, "give `naca` or a file (`path` or `text`), not both"));
        }
        Some(v) => Some(v.as_str().ok_or_else(|| bad(cmd, "`naca` must be text, such as \"2412\""))?),
    };
    let sharp = match p.get("sharp").filter(|v| !v.is_null()) {
        None => false,
        Some(_) if naca.is_none() => return Err(bad(cmd, "`sharp` goes with `naca`")),
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`sharp` must be true or false"))?,
    };
    let text = if naca.is_none() { airfoil_text(p, cmd)? } else { String::new() };
    let chord = p
        .get("chord")
        .and_then(Value::as_f64)
        .filter(|c| c.is_finite() && *c > 0.0)
        .ok_or_else(|| bad(cmd, "`chord` must be a positive number (mm)"))?;
    let pivot = match p.get("pivot") {
        Some(v) => v.as_f64().filter(|a| a.is_finite()).ok_or_else(|| bad(cmd, "`pivot` must be a number (a share of the chord)"))?,
        None => 0.0,
    };
    let angle = match p.get("angle") {
        Some(v) => {
            angle_within_file(v.as_f64().filter(|a| a.is_finite()).ok_or_else(|| bad(cmd, "`angle` must be a number (degrees)"))?, cmd)?.to_radians()
        }
        None => 0.0,
    };
    let flip = match p.get("flip").filter(|v| !v.is_null()) {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`flip` must be true or false")),
    };
    let format = match p.get("format").filter(|v| !v.is_null()) {
        None => None,
        Some(v) => Some(v.as_str().and_then(AirfoilFormat::parse).ok_or_else(|| bad(cmd, "`format` must be \"selig\" or \"lednicer\""))?),
    };
    let tol = num_any(p, "tolerance").filter(|t| t.is_finite() && *t > 0.0).unwrap_or(1e-4).clamp(1e-9, MAX_JOIN_MM);
    let off = opt_vec2(cmd, p, "at")?.unwrap_or(Vec2::ZERO);
    let airfoil = match naca {
        Some(number) => solidcraft_io::naca_airfoil(number, sharp),
        None => solidcraft_io::read_airfoil(&text, format),
    }
    .map_err(|e| airfoil_error(p, e.to_string()))?;
    if airfoil.points.len() > solidcraft_sketch::MAX_SPLINE_POINTS {
        return Err(airfoil_error(p, format!("{} points; a spline takes at most {}", airfoil.points.len(), solidcraft_sketch::MAX_SPLINE_POINTS)));
    }
    // Chord units to the sketch: scaled to the chord, mirrored when asked, turned about the pivot
    // and placed.
    let place = placement(Vec2::new(pivot, 0.0), Vec2::new(chord, if flip { -chord } else { chord }), angle, off);
    let file_points: Vec<Vec2> = airfoil.points.iter().map(|q| place(*q)).collect();
    // Points within the tolerance of the one before become one sketch point, as `add_geometry`
    // would make them; doing it here says how many, and leaves the spline's points known.
    let mut spline: Vec<Vec2> = Vec::with_capacity(file_points.len());
    // Each merged point, with the index of the spline point that stands for it.
    let mut near: Vec<(usize, [f64; 3])> = Vec::new();
    for q in &file_points {
        if spline.last().is_some_and(|k| k.dist(*q) <= tol) {
            near.push((spline.len() - 1, [q.x, q.y, 0.0]));
        } else {
            spline.push(*q);
        }
    }
    let merged = near.len();
    let (Some(first), Some(last)) = (spline.first().copied(), spline.last().copied()) else {
        return Err(airfoil_error(p, "no points".into()));
    };
    let te_gap = first.dist(last);
    let closed = te_gap <= tol;
    if closed {
        // The spline ends where it starts: a sharp trailing edge, not a periodic (rounded) one.
        spline.pop();
        spline.push(first);
        if last != first {
            near.push((spline.len() - 1, [last.x, last.y, 0.0]));
        }
    }
    if spline.len() < 4 {
        return Err(airfoil_error(p, format!("{} points left within a tolerance of {tol} mm; an airfoil needs at least four", spline.len())));
    }
    let mut geom = vec![Geom2::Spline { pts: spline.clone(), control: false, degree: 3 }];
    if !closed {
        geom.push(Geom2::Line(last, first));
    }
    // The merged points against the spline points that stand for them, and the spline against
    // the straight lines between its points: the kernel bounds both.
    let pieces: Vec<[[f64; 3]; 4]> = solidcraft_sketch::fit_beziers(&spline).iter().map(|piece| piece.map(|c| [c.x, c.y, 0.0])).collect();
    let fit = solidcraft_kernel::curves::fit_spline_bounds(&pieces, &near).map_err(|e| airfoil_error(p, e.to_string()))?;

    let mut created = None;
    if s.active_sketch.is_none() {
        let mut cp = json!({"plane": p.get("plane").cloned().unwrap_or(json!("XY")), "project_edges": false});
        if let Some(n) = str_(p, "name") {
            cp["name"] = json!(n);
        }
        let r = (super::find_command("sketch.create").ok_or_else(|| bad(cmd, "sketch.create"))?.run)(s, &cp)?;
        created = r.get("sketch").and_then(Value::as_u64);
    }
    let target = sketch_store::target(s, p, cmd)?;
    let (curves, report) = edit_solved(s, target, false, Analysis::Freedom, |sk, _| {
        let (cs, _) = add_geometry(sk, &geom, &|q| q, 1.0, tol)?;
        Ok((ids_of(sk, &cs), Left::Unsolved))
    })?;
    let info = report.map(|rep| SketchSolve { solved: rep.keeps_orientation(), dof: rep.shown_dof() });
    reply(
        cmd,
        AirfoilInserted {
            sketch: target,
            created_sketch: created,
            curves: curves.len(),
            name: airfoil.name,
            format: if naca.is_some() { "naca" } else { airfoil.format.name() }.to_string(),
            points: airfoil.points.len(),
            merged,
            trailing_edge: if closed { "closed" } else { "open" }.to_string(),
            te_gap,
            deviation: fit.deviation,
            bulge: fit.bulge,
            info,
            created: None,
            param_warnings: Vec::new(),
        },
    )
}

fn sorted_curve_ids<'a>(ids: &'a [String]) -> Vec<&'a str> {
    let mut v: Vec<&'a str> = ids.iter().map(String::as_str).collect();
    v.sort_unstable();
    v
}

/// The sketch's 3D curves (a 3D sketch's lines, splines and arcs, and curves projected onto
/// faces). The DXF and SVG exports are flat drawings of the sketch plane and leave these out; a
/// lone 3D point is no curve.
fn curves_3d(sk: &Sketch) -> usize {
    sk.wires.iter().filter(|w| w.pts.len() > 1).count()
}

/// What a flat export says about the `n` 3D curves it cannot hold.
fn flat_leaves_3d(n: usize) -> String {
    let curves = if n == 1 { "1 3D curve" } else { &format!("{n} 3D curves") };
    format!("the export is a flat drawing of the sketch plane, so it leaves out the sketch's {curves}")
}

/// Which profiles the joined DXF and the SVG draw, and whether each sits inside a hole. A profile
/// that fills another's hole is that hole's inside, and the hole already draws its edge; one that
/// fills a hole within that is a part again, with holes of its own. So every other level is drawn,
/// which writes each edge of nested outlines once and leaves none out.
fn drawn_profiles(profiles: &[Profile]) -> Vec<(&Profile, bool)> {
    // Every hole by its curves, with its area and the profile it is cut in. The curves alone do
    // not tell: two crossing circles in a rectangle name the hole round both, the lens and each
    // crescent alike.
    let mut holes: HashMap<Vec<&str>, Vec<(f64, usize)>> = HashMap::new();
    for (i, prof) in profiles.iter().enumerate() {
        for (ids, hole) in prof.hole_curves.iter().zip(&prof.region.holes) {
            holes.entry(sorted_curve_ids(ids)).or_default().push((hole.signed_area().abs(), i));
        }
    }
    let parents: Vec<Option<usize>> = profiles
        .iter()
        .map(|p| {
            let area = p.region.outer.signed_area().abs();
            holes.get(&sorted_curve_ids(&p.outer_curves))?.iter().find(|(a, _)| (a - area).abs() <= 1e-6 * area.max(1.0)).map(|(_, i)| *i)
        })
        .collect();
    let parent = |i: usize| parents.get(i).copied().flatten();
    let mut drawn = Vec::new();
    for (i, prof) in profiles.iter().enumerate() {
        // Bounded by the number of profiles, so that no parent chain can loop.
        let depth = std::iter::successors(parent(i), |p| parent(*p)).take(profiles.len()).count();
        if depth % 2 == 0 {
            drawn.push((prof, depth > 0));
        }
    }
    drawn
}

/// The parts of the profiles' open curves (lines, arcs, splines and conics) that no drawn outline
/// covers: an end that runs on past the loop it helps to close. An outline holds only the pieces
/// that bound its region. A closed curve (a circle, an ellipse, a periodic spline) bounds a region
/// itself, so it has no such end.
fn past_outlines(sk: &Sketch, drawn: &[(&Profile, bool)], in_profile: &HashSet<&str>) -> Vec<Seg2> {
    // Closer than this is the same place: outline ends are joined across smaller gaps.
    const TOL: f64 = 1e-3;
    let outlines: Vec<(Aabb2, Seg2)> = drawn
        .iter()
        .flat_map(|(p, _)| std::iter::once(&p.region.outer).chain(&p.region.holes))
        .flat_map(|lp| &lp.segs)
        .map(|seg| (seg.bounds().inflated(TOL), *seg))
        .collect();
    let mut past = Vec::new();
    for (i, c) in sk.curves.iter().enumerate() {
        let open =
            matches!(c.kind, CurveKind::Line { .. } | CurveKind::Arc { .. } | CurveKind::Conic { .. } | CurveKind::Spline { periodic: false, .. });
        if c.construction || !open || !in_profile.contains(c.id.as_str()) {
            continue;
        }
        // The pieces the outlines are cut from: exact, as a spline's or a conic's loop pieces are.
        let pieces = sk.exact_pieces(i);
        // A curve that ends where it starts (a spline whose last control point is its first) bounds a
        // region itself, as a periodic one does: it is the outline, with no end running past.
        if pieces.first().zip(pieces.last()).is_some_and(|(first, last)| first.start().dist(last.end()) <= TOL) {
            continue;
        }
        for seg in pieces {
            // Only the outline segments whose boxes meet this one's can run along it.
            let bounds = seg.bounds();
            let near: Vec<Seg2> = outlines.iter().filter(|(b, _)| b.overlaps(&bounds)).map(|(_, o)| *o).collect();
            past.extend(seg.uncovered_by(&near, TOL));
        }
    }
    past
}

/// Why a flat export finds no built sketch `id`, and what builds it again (#35227): the sketch is
/// suppressed, or it is after the history marker. Any other cause keeps the plain refusal.
fn not_built(s: &Session, id: u64) -> EngineError {
    let Some((at, f)) = s.doc.features.iter().enumerate().find(|(_, f)| f.id == id) else {
        return EngineError::Other("that sketch is not evaluated".into());
    };
    let why = if f.suppressed {
        format!("`{}` is suppressed, so it is not built: unsuppress it to export it", f.name)
    } else if s.doc.marker.is_some_and(|marker| at >= marker) {
        format!("`{}` is after the history marker, so it is not built: move the marker past it to export it", f.name)
    } else {
        "that sketch is not evaluated".to_string()
    };
    EngineError::Other(why)
}

fn export_dxf(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.export_dxf";
    let id = sketch_store::target(s, p, cmd)?;
    let st = s.model.state();
    let ss = st.sketch(id).ok_or_else(|| not_built(s, id))?;
    let sk = &ss.sketch;

    let units_val = p.get("units").filter(|v| !v.is_null());
    if let Some(v) = units_val
        && !v.is_string()
    {
        return Err(bad(cmd, "`units` must be a string"));
    }
    let units_param = str_(p, "units").map(str::to_ascii_lowercase);
    let (insunits, scale) = match units_param.as_deref() {
        None => (4, 1.0),
        Some("design") => {
            let doc_units = solidcraft_doc::expr::length_unit_or_mm(&s.doc.units);
            match doc_units.to_ascii_lowercase().as_str() {
                "in" | "inch" => (1, 1.0 / 25.4),
                "ft" => (2, 1.0 / 304.8),
                "cm" => (5, 0.1),
                "m" => (6, 0.001),
                _ => (4, 1.0),
            }
        }
        Some("in" | "inch") => (1, 1.0 / 25.4),
        Some("ft") => (2, 1.0 / 304.8),
        Some("mm") => (4, 1.0),
        Some("cm") => (5, 0.1),
        Some("m") => (6, 0.001),
        Some(other) => {
            return Err(bad(cmd, format!("unsupported unit `{other}` (use \"design\", \"mm\", \"in\", \"cm\", \"m\", or \"ft\")")));
        }
    };

    let layer_val = p.get("layer").filter(|v| !v.is_null());
    if let Some(v) = layer_val
        && !v.is_string()
    {
        return Err(bad(cmd, "`layer` must be a string"));
    }
    let custom_layer = str_(p, "layer").map(str::trim).filter(|s| !s.is_empty());
    if let Some(name) = custom_layer
        && let Some(c) = solidcraft_io::DxfLayer::name_refusal(name)
    {
        return Err(bad(
            cmd,
            format!("`layer` {name:?} cannot be a DXF layer name: it holds {c:?}; use letters, digits, spaces and - _ . $ ( ) # +"),
        ));
    }

    let layers_val = p.get("layers").filter(|v| !v.is_null());
    if let Some(v) = layers_val
        && !v.is_string()
    {
        return Err(bad(cmd, "`layers` must be \"single\" or \"roles\""));
    }
    let roles_layers = match str_(p, "layers").map(str::to_ascii_lowercase).as_deref() {
        None | Some("single") => false,
        Some("roles") => true,
        Some(_) => return Err(bad(cmd, "`layers` must be \"single\" or \"roles\"")),
    };

    let join = match p.get("join").filter(|v| !v.is_null()) {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`join` must be true or false")),
    };

    let path_val = p.get("path").filter(|v| !v.is_null());
    if let Some(v) = path_val
        && !v.is_string()
    {
        return Err(bad(cmd, "`path` must be a string"));
    }

    // As the flat pattern's DXF: free-form curves exactly or as tangent arcs and lines. Without
    // it they stay sampled lines, as before.
    let curves = match p.get("curves").filter(|v| !v.is_null()) {
        None => None,
        Some(v) => Some(v.as_str().and_then(super::dxf_curves).ok_or_else(|| bad(cmd, "`curves` must be exact or arcs"))?),
    };
    let style = curves.map(|c| match c {
        super::DxfCurves::Exact => solidcraft_io::DxfPathStyle::Exact,
        super::DxfCurves::Arcs => solidcraft_io::DxfPathStyle::Arcs { tolerance_mm: solidcraft_kernel::PLANAR_FIT_TOL },
    });

    let is_default = units_val.is_none() && layer_val.is_none() && layers_val.is_none() && !join && curves.is_none();

    let (text, entity_count) = if is_default {
        let mut geom = Vec::new();
        for (i, c) in sk.curves.iter().enumerate() {
            if c.construction {
                continue;
            }
            let pt = |k: usize| sk.point(k).unwrap_or_default();
            match &c.kind {
                CurveKind::Line { a, b } => geom.push(Geom2::Line(pt(*a), pt(*b))),
                CurveKind::Circle { c, r } => geom.push(Geom2::Circle(pt(*c), *r)),
                CurveKind::Arc { c, a, b } => geom.push(Geom2::Arc { c: pt(*c), a: pt(*a), b: pt(*b) }),
                _ => {
                    let poly = sk.polyline(i);
                    geom.extend(poly.windows(2).map(|w| Geom2::Line(w[0], w[1])));
                }
            }
        }
        let count = geom.len();
        (solidcraft_io::write_dxf(&geom), count)
    } else if !join {
        let hole_keys: std::collections::HashSet<Vec<&str>> =
            ss.profiles.iter().flat_map(|p| p.hole_curves.iter().map(|h| sorted_curve_ids(h))).collect();

        let mut outline_ids = std::collections::HashSet::new();
        let mut cut_ids = std::collections::HashSet::new();
        if roles_layers {
            for prof in &ss.profiles {
                for holes in &prof.hole_curves {
                    for id in holes {
                        cut_ids.insert(id.as_str());
                    }
                }
                if !hole_keys.contains(&sorted_curve_ids(&prof.outer_curves)) {
                    for id in &prof.outer_curves {
                        outline_ids.insert(id.as_str());
                    }
                }
            }
        }
        let base_layer = custom_layer.unwrap_or("0");
        let mut entities = Vec::new();
        let mut shaped = Vec::new();
        for (i, c) in sk.curves.iter().enumerate() {
            if c.construction {
                continue;
            }
            let layer = if roles_layers {
                if cut_ids.contains(c.id.as_str()) {
                    "CUT"
                } else if outline_ids.contains(c.id.as_str()) {
                    "OUTLINE"
                } else {
                    base_layer
                }
            } else {
                base_layer
            };
            if let Some(style) = style {
                for shape in curve_dxf_shapes(cmd, sk, i, style, scale)? {
                    shaped.push(DxfEntity { layer: layer.into(), shape });
                }
                continue;
            }
            let pt = |k: usize| sk.point(k).unwrap_or_default() * scale;
            match &c.kind {
                CurveKind::Line { a, b } => entities.push((layer, Geom2::Line(pt(*a), pt(*b)))),
                CurveKind::Circle { c, r } => entities.push((layer, Geom2::Circle(pt(*c), *r * scale))),
                CurveKind::Arc { c, a, b } => entities.push((layer, Geom2::Arc { c: pt(*c), a: pt(*a), b: pt(*b) })),
                _ => {
                    let poly = sk.polyline(i);
                    for w in poly.windows(2) {
                        entities.push((layer, Geom2::Line(w[0] * scale, w[1] * scale)));
                    }
                }
            }
        }
        if style.is_some() {
            // SPLINE and ELLIPSE need the AutoCAD 2000 writer the flat pattern uses.
            let mut names = std::collections::BTreeSet::new();
            if roles_layers {
                names.extend(["OUTLINE", "CUT"]);
            }
            names.extend(shaped.iter().map(|e| e.layer.as_str()));
            let layers: Vec<DxfLayer> = names.iter().map(|name| DxfLayer::new(*name, if *name == "CUT" { 4 } else { 7 })).collect();
            let count = shaped.len();
            (solidcraft_io::write_dxf_drawing_units(&layers, &shaped, insunits)?, count)
        } else {
            let count = entities.len();
            (solidcraft_io::write_dxf_entities(&entities, insunits), count)
        }
    } else {
        // join: true -> emit closed loops as LWPOLYLINE with bulges for arcs
        let mut outline_ids = std::collections::HashSet::new();
        let mut cut_ids = std::collections::HashSet::new();
        for prof in &ss.profiles {
            for id in &prof.outer_curves {
                outline_ids.insert(id.as_str());
            }
            for holes in &prof.hole_curves {
                for id in holes {
                    cut_ids.insert(id.as_str());
                }
            }
        }
        let base_layer = custom_layer.unwrap_or("0");
        let mut entities = Vec::new();
        let drawn = drawn_profiles(&ss.profiles);
        for &(prof, in_hole) in &drawn {
            // A part standing in a hole is cut out, as the same curve is without `join`.
            let outer_layer = match (roles_layers, in_hole) {
                (false, _) => base_layer,
                (true, false) => "OUTLINE",
                (true, true) => "CUT",
            };
            let hole_layer = if roles_layers { "CUT" } else { base_layer };
            for (lp, layer) in std::iter::once((&prof.region.outer, outer_layer)).chain(prof.region.holes.iter().map(|h| (h, hole_layer))) {
                match style {
                    // Lines and arcs run on as one polyline; other curves break it, written exactly.
                    Some(solidcraft_io::DxfPathStyle::Exact) => {
                        for shape in solidcraft_io::path_shapes(solidcraft_io::DxfPath::Closed(lp), solidcraft_io::DxfPathStyle::Polyline)
                            .map_err(|e| EngineError::Other(format!("{cmd}: {e}")))?
                        {
                            entities.push(DxfEntity { layer: layer.into(), shape: shape.scaled(scale) });
                        }
                    }
                    // Tangent arcs and lines, each its own entity.
                    Some(style) => {
                        for shape in solidcraft_io::path_shapes(solidcraft_io::DxfPath::Closed(lp), style)
                            .map_err(|e| EngineError::Other(format!("{cmd}: {e}")))?
                        {
                            entities.push(DxfEntity { layer: layer.into(), shape: shape.scaled(scale) });
                        }
                    }
                    None => entities.push(DxfEntity { layer: layer.into(), shape: solidcraft_io::loop_lwpolyline_scaled(lp, scale) }),
                }
            }
        }
        let in_profile = outline_ids.union(&cut_ids).copied().collect();
        for seg in past_outlines(sk, &drawn, &in_profile) {
            let path = [seg];
            let write = |style| solidcraft_io::path_shapes(solidcraft_io::DxfPath::Open(&path), style);
            // With no style asked for, an end the exact writer refuses goes as a polyline, as the
            // loose open curves do, rather than failing the whole export.
            let shapes = write(style.unwrap_or(solidcraft_io::DxfPathStyle::Exact))
                .or_else(|e| if style.is_none() { write(solidcraft_io::DxfPathStyle::Polyline) } else { Err(e) })
                .map_err(|e| EngineError::Other(format!("{cmd}: {e}")))?;
            entities.extend(shapes.into_iter().map(|shape| DxfEntity { layer: base_layer.into(), shape: shape.scaled(scale) }));
        }
        // Preserve any non-profile open curves as disconnected entities so nothing is lost
        for (i, c) in sk.curves.iter().enumerate() {
            if c.construction || outline_ids.contains(c.id.as_str()) || cut_ids.contains(c.id.as_str()) {
                continue;
            }
            if let Some(style) = style {
                for shape in curve_dxf_shapes(cmd, sk, i, style, scale)? {
                    entities.push(DxfEntity { layer: base_layer.into(), shape });
                }
                continue;
            }
            let pt = |k: usize| sk.point(k).unwrap_or_default() * scale;
            match &c.kind {
                CurveKind::Line { a, b } => {
                    entities.push(DxfEntity { layer: base_layer.into(), shape: solidcraft_io::DxfShape::Line(pt(*a), pt(*b)) })
                }
                CurveKind::Circle { c, r } => {
                    entities.push(DxfEntity { layer: base_layer.into(), shape: solidcraft_io::DxfShape::Circle { c: pt(*c), r: *r * scale } })
                }
                CurveKind::Arc { c, a, b } => {
                    let center = pt(*c);
                    let pa = pt(*a);
                    let pb = pt(*b);
                    let r = center.dist(pa);
                    let a0 = (pa - center).angle().to_degrees().rem_euclid(360.0);
                    let a1 = (pb - center).angle().to_degrees().rem_euclid(360.0);
                    entities.push(DxfEntity { layer: base_layer.into(), shape: solidcraft_io::DxfShape::Arc { c: center, r, a0, a1 } });
                }
                _ => {
                    let poly = sk.polyline(i);
                    let points: Vec<Vec2> = poly.into_iter().map(|p| p * scale).collect();
                    entities.push(DxfEntity { layer: base_layer.into(), shape: solidcraft_io::DxfShape::Polyline { points } });
                }
            }
        }
        let mut layer_names = std::collections::BTreeSet::new();
        if roles_layers {
            layer_names.insert("OUTLINE".to_string());
            layer_names.insert("CUT".to_string());
        }
        for e in &entities {
            layer_names.insert(e.layer.clone());
        }
        let layers: Vec<DxfLayer> = layer_names
            .iter()
            .map(|name| match name.as_str() {
                "OUTLINE" => DxfLayer::new(name, 7),
                "CUT" => DxfLayer::new(name, 4),
                _ => DxfLayer::new(name, 7),
            })
            .collect();
        let count = entities.len();
        (solidcraft_io::write_dxf_drawing_units(&layers, &entities, insunits)?, count)
    };

    let left_out = curves_3d(sk);
    // A drawing with nothing in it would pass for a sketch with nothing in it.
    if entity_count == 0 && left_out > 0 {
        return Err(bad(cmd, format!("{}, and there is nothing else to write", flat_leaves_3d(left_out))));
    }
    let warnings: Vec<String> = (left_out > 0).then(|| flat_leaves_3d(left_out)).into_iter().collect();

    if let Some(path) = str_(p, "path").filter(|x| !x.trim().is_empty()) {
        // An empty file looks saved and then opens as nothing (#29037).
        if entity_count == 0 {
            return Err(bad(cmd, "the sketch has no curves to export (construction curves are left out), so no file was written"));
        }
        solidcraft_io::vfs::write(path, text.as_bytes()).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
        let exported = DxfExported::Written { path: path.to_string(), entities: entity_count };
        return reply(cmd, ExportDxfResult { exported, warnings, param_warnings: Vec::new() });
    }
    let exported = DxfExported::Text { dxf: text, entities: entity_count };
    reply(cmd, ExportDxfResult { exported, warnings, param_warnings: Vec::new() })
}

/// One sketch curve's exact pieces as DXF shapes in `style` (the flat pattern's conversion),
/// scaled to the file's unit. A curve that ends where it starts goes as a closed path, so a whole
/// ellipse can be one ELLIPSE.
pub(super) fn curve_dxf_shapes(
    cmd: &str,
    sk: &Sketch,
    i: usize,
    style: solidcraft_io::DxfPathStyle,
    scale: f64,
) -> Result<Vec<solidcraft_io::DxfShape>> {
    let pt = |k: usize| sk.point(k).unwrap_or_default() * scale;
    match sk.curves.get(i).map(|c| &c.kind) {
        Some(CurveKind::Line { a, b }) => return Ok(vec![solidcraft_io::DxfShape::Line(pt(*a), pt(*b))]),
        Some(CurveKind::Circle { c, r }) => return Ok(vec![solidcraft_io::DxfShape::Circle { c: pt(*c), r: *r * scale }]),
        _ => {}
    }
    let segs = sk.exact_pieces(i);
    let closed = segs.first().zip(segs.last()).is_some_and(|(first, last)| first.start() == last.end());
    let shapes = if closed {
        solidcraft_io::path_shapes(solidcraft_io::DxfPath::Closed(&cad_values::Loop2 { segs }), style)
    } else {
        solidcraft_io::path_shapes(solidcraft_io::DxfPath::Open(&segs), style)
    };
    let id = sk.curves.get(i).map_or("?", |c| c.id.as_str());
    Ok(shapes.map_err(|e| EngineError::Other(format!("{cmd}: curve {id}: {e}")))?.into_iter().map(|s| s.scaled(scale)).collect())
}

fn export_svg(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.export_svg";
    let id = sketch_store::target(s, p, cmd)?;
    let st = s.model.state();
    let ss = st.sketch(id).ok_or_else(|| not_built(s, id))?;
    let sk = &ss.sketch;

    if let Some(v) = p.get("units").filter(|v| !v.is_null())
        && !v.is_string()
    {
        return Err(bad(cmd, "`units` must be a string"));
    }
    let (unit, per_mm) = match str_(p, "units") {
        None => ("mm", 1.0),
        Some(name) => solidcraft_io::svg_unit(name).ok_or_else(|| bad(cmd, format!("unsupported unit `{name}` (use \"mm\", \"cm\" or \"in\")")))?,
    };
    if let Some(v) = p.get("path").filter(|v| !v.is_null())
        && !v.is_string()
    {
        return Err(bad(cmd, "`path` must be a string"));
    }

    // A profile is drawn as one closed contour with its holes, as `sketch.export_dxf` draws it.
    let mut in_profile = std::collections::HashSet::new();
    for prof in &ss.profiles {
        for id in prof.outer_curves.iter().chain(prof.hole_curves.iter().flatten()) {
            in_profile.insert(id.as_str());
        }
    }
    let drawn = drawn_profiles(&ss.profiles);
    let mut shapes: Vec<SvgShape> =
        drawn.iter().map(|(prof, _)| SvgShape::Region { outer: &prof.region.outer, holes: prof.region.holes.iter().collect() }).collect();
    shapes.extend(past_outlines(sk, &drawn, &in_profile).into_iter().map(|seg| SvgShape::Curve(vec![seg])));
    // Whatever is not part of a profile is drawn on its own, so nothing visible is lost.
    for (i, c) in sk.curves.iter().enumerate() {
        if c.construction || in_profile.contains(c.id.as_str()) {
            continue;
        }
        let pt = |k: usize| sk.point(k).unwrap_or_default();
        shapes.push(match &c.kind {
            CurveKind::Line { a, b } => SvgShape::Line(pt(*a), pt(*b)),
            CurveKind::Circle { c, r } => SvgShape::Circle(pt(*c), *r),
            CurveKind::Arc { c, a, b } => SvgShape::Arc { c: pt(*c), a: pt(*a), b: pt(*b) },
            // Ellipses, conics and splines go as their exact pieces (cubics, conic arcs), not sampled.
            _ => SvgShape::Curve(sk.exact_pieces(i)),
        });
    }
    let left_out = curves_3d(sk);
    if shapes.is_empty() && left_out > 0 {
        return Err(bad(cmd, format!("{}, and there is nothing else to write", flat_leaves_3d(left_out))));
    }
    let warnings: Vec<String> = (left_out > 0).then(|| flat_leaves_3d(left_out)).into_iter().collect();
    let elements = shapes.len();
    let text = solidcraft_io::write_svg(&shapes, unit, per_mm).map_err(|e| bad(cmd, e.to_string()))?;

    if let Some(path) = str_(p, "path").filter(|x| !x.trim().is_empty()) {
        solidcraft_io::vfs::write(path, text.as_bytes()).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
        let exported = SvgExported::Written { path: path.to_string(), elements };
        return reply(cmd, ExportSvgResult { exported, warnings, param_warnings: Vec::new() });
    }
    let exported = SvgExported::Text { svg: text, elements };
    reply(cmd, ExportSvgResult { exported, warnings, param_warnings: Vec::new() })
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use cad_values::Vec2;
    use serde_json::json;
    use solidcraft_geom::prelude::*;
    use solidcraft_io::Geom2;

    use crate::Session;

    /// #38823: an outline open by a hair says so, with the gap a larger `tolerance` closes, also in a
    /// drawing that has a centre mark. Ends a drawing leaves loose on purpose say nothing: those of an
    /// open outline, a short line, a centre mark, a dashed line, an arrow and hatching, near or far
    /// apart, beside a plate that closes.
    #[test]
    fn a_small_gap_in_a_drawing_is_said() {
        let dxf = |lines: &[[f64; 4]]| {
            let line = |[a, b, c, d]: &[f64; 4]| format!("0\nLINE\n8\n0\n10\n{a}\n20\n{b}\n11\n{c}\n21\n{d}\n");
            format!("0\nSECTION\n2\nENTITIES\n{}0\nENDSEC\n0\nEOF\n", lines.iter().map(line).collect::<String>())
        };
        let said = |lines: &[[f64; 4]], tolerance: f64| {
            let r = Session::default().execute("sketch.insert_dxf", &json!({"text": dxf(lines), "tolerance": tolerance})).unwrap();
            r.get("warnings").and_then(|w| w.as_array()).and_then(|w| w.first()).and_then(|w| w.as_str()).unwrap_or_default().to_string()
        };
        let plate = |gap: f64| vec![[0.0, 0.0, 100.0, 0.0], [100.0, gap, 100.0, 60.0], [100.0, 60.0, 0.0, 60.0], [0.0, 60.0, 0.0, 0.0]];
        // A cross 6 long with 1.2 out of its middle on each arm, so its pieces are 2.4 long.
        let mark = |x: f64, y: f64| vec![[x - 3.0, y, x - 0.6, y], [x + 0.6, y, x + 3.0, y], [x, y - 3.0, x, y - 0.6], [x, y + 0.6, x, y + 3.0]];
        let dashes: Vec<[f64; 4]> = (0..25).map(|k| [10.0 + 3.0 * f64::from(k), 30.0, 12.0 + 3.0 * f64::from(k), 30.0]).collect();
        let hatch = |step: f64| -> Vec<[f64; 4]> { (0..40).map(|k| [20.0 + step * f64::from(k), 1.0, 20.0 + step * f64::from(k), 59.0]).collect() };
        let arrow = vec![[10.0, 70.0, 90.0, 70.0], [11.0, 70.5, 13.0, 71.0], [11.0, 69.5, 13.0, 69.0]];
        let with = |gap: f64, more: Vec<[f64; 4]>| [plate(gap), more].concat();

        for (lines, ends) in [(plate(0.001), 2), (with(0.001, mark(50.0, 30.0)), 10), (with(0.3, dashes.clone()), 52)] {
            let gap = lines[1][1];
            let w = said(&lines, 1e-4);
            assert!(w.contains(&format!("{ends} ends touch no other curve, and two of them are {gap} mm apart, at (100.000, 0.")), "{w}");
            assert_eq!(said(&lines, gap * 1.1), "", "closed by the tolerance it asks for");
        }
        for (what, more) in [
            ("nothing", vec![]),
            ("a short line", vec![[10.0, 10.0, 10.1, 10.0]]),
            ("a centre mark", mark(50.0, 30.0)),
            ("dashes", dashes),
            ("hatching 0.5 apart", hatch(0.5)),
            ("hatching 1 apart", hatch(1.0)),
            ("an arrow", arrow),
        ] {
            assert_eq!(said(&with(0.0, more), 1e-4), "", "{what}");
        }
        assert_eq!(said(&plate(0.0)[..2], 1e-4), "", "an open outline");
    }

    /// A flat DXF insert says what it assumed or dropped that no entity kind explains: the length
    /// unit when `$INSUNITS` is a code the DXF reference does not list (the lengths are read as mm,
    /// as ever), and the shapes that have no length or size to draw, counted by kind. A drawing
    /// without either says nothing, and what is drawn does not change.
    #[test]
    fn a_dxf_says_which_shapes_have_nothing_to_draw_and_which_unit_it_assumed() {
        const LINE: &str = "0\nLINE\n10\n0\n20\n0\n11\n10\n21\n0\n";
        let file = |header: &str, entities: &str| {
            format!("0\nSECTION\n2\nHEADER\n{header}0\nENDSEC\n0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n")
        };
        let insert = |text: &str| Session::default().execute("sketch.insert_dxf", &json!({"text": text}));
        let words = |r: &serde_json::Value| -> Vec<String> {
            r.get("warnings")
                .and_then(|w| w.as_array())
                .map(|w| w.iter().filter_map(|w| w.as_str().map(str::to_string)).collect())
                .unwrap_or_default()
        };
        // A drawing of one line, in mm, in inches, unitless or with no unit given: no warnings.
        for header in ["", "9\n$INSUNITS\n70\n4\n", "9\n$INSUNITS\n70\n1\n", "9\n$INSUNITS\n70\n0\n"] {
            let r = insert(&file(header, LINE)).unwrap();
            assert_eq!(r["curves"], 1, "{header:?}: {r}");
            assert!(r.get("warnings").is_none(), "{header:?}: {r}");
        }
        // A unit code the reference does not list (or that is no number) is read as mm, and the
        // reply says so; the line is the one a drawing with no unit gets.
        for code in ["99", "-1", "1.5", "mm"] {
            let r = insert(&file(&format!("9\n$INSUNITS\n70\n{code}\n"), LINE)).unwrap();
            let note = format!("$INSUNITS {code} is not a unit the DXF reference lists, so lengths are read as 1 mm per unit");
            assert_eq!(words(&r), [note], "{code}: {r}");
            assert_eq!(r["curves"], 1, "{code}: {r}");
        }
        // Shapes with no length or size to draw, by kind. The line is the only curve made; a
        // point, which is not a curve, is not counted.
        let none = "0\nCIRCLE\n10\n0\n20\n0\n40\n0\n0\nCIRCLE\n10\n0\n20\n0\n40\n-2\n\
                    0\nARC\n10\n0\n20\n0\n40\n5\n50\n30\n51\n30\n\
                    0\nLINE\n10\n3\n20\n3\n11\n3\n21\n3\n\
                    0\nELLIPSE\n10\n0\n20\n0\n11\n5\n21\n0\n40\n0\n\
                    0\nPOINT\n10\n1\n20\n1\n";
        let r = insert(&file("", &format!("{LINE}{none}"))).unwrap();
        assert_eq!(r["curves"], 1, "{r}");
        assert_eq!(words(&r), ["1 arc(s), 2 circle(s), 1 ellipse(s), 1 line(s) with no length or size to draw were left out"], "{r}");
        // Both notes, and a coordinate beyond what a drawing holds leaves its line to the notes
        // of the entities the import does not read.
        let both = file("9\n$INSUNITS\n70\n99\n", &format!("{LINE}0\nCIRCLE\n10\n0\n20\n0\n40\n0\n0\nLINE\n10\n1e13\n20\n0\n11\n1\n21\n1\n"));
        let r = insert(&both).unwrap();
        assert_eq!(r["curves"], 1, "{r}");
        assert_eq!(
            words(&r),
            [
                "1 LINE entities are not read (a flat import takes lines, arcs, circles, polylines, ellipses, splines, points and text in model space)",
                "$INSUNITS 99 is not a unit the DXF reference lists, so lengths are read as 1 mm per unit",
                "1 circle(s) with no length or size to draw were left out"
            ],
            "{r}"
        );
        // A circle with a size, but one beyond what a sketch holds, is not "no size": it is said to
        // be a shape the sketch would not take, and the zero-size circle beside it is still counted
        // as one with nothing to draw.
        let r = insert(&file("", &format!("{LINE}0\nCIRCLE\n10\n0\n20\n0\n40\n1e9\n0\nCIRCLE\n10\n0\n20\n0\n40\n0\n"))).unwrap();
        assert_eq!(r["curves"], 1, "{r}");
        assert_eq!(
            words(&r),
            [
                "1 circle(s) with no length or size to draw were left out",
                "1 circle(s) the sketch would not take (a size beyond its range) were left out"
            ],
            "{r}"
        );
        // `$INSUNITS` with no value after it (the next pair is another group code) names no unit.
        let r = insert(&file("9\n$INSUNITS\n", LINE)).unwrap();
        assert_eq!(r["curves"], 1, "{r}");
        assert!(r.get("warnings").is_none(), "{r}");
        // A file of nothing the import reads, and an empty one, are refused as before.
        for text in [file("9\n$INSUNITS\n70\n99\n", "0\nHATCH\n"), file("", "")] {
            let err = insert(&text).unwrap_err().to_string();
            assert!(err.contains("no entities SolidCraft reads"), "{err}");
        }
    }

    /// A `simplify` of 1e9 or more is brought inside its range, as 1000 is, not read as left out:
    /// two lines that meet end to end come in as one, and with `three_d` it is refused.
    #[test]
    fn a_huge_simplify_is_brought_inside_its_range_not_read_as_left_out() {
        let dxf = "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n11\n5\n21\n0.01\n0\nLINE\n10\n5\n20\n0.01\n11\n10\n21\n0\n0\nENDSEC\n0\nEOF\n";
        let curves = |p: serde_json::Value| Session::default().execute("sketch.insert_dxf", &p).unwrap()["curves"].as_u64();
        assert_eq!(curves(json!({"text": dxf})), Some(2));
        for huge in [json!(1000), json!(1e9), json!(1e12), json!(1e300)] {
            assert_eq!(curves(json!({"text": dxf, "simplify": huge})), Some(1), "simplify {huge}");
        }
        assert_eq!(curves(json!({"text": dxf, "simplify": -1e12})), Some(2));
        for huge in [json!(1e9), json!(1e12), json!(-1e12)] {
            let e =
                Session::default().execute("sketch.insert_dxf", &json!({"text": dxf, "three_d": true, "simplify": huge})).unwrap_err().to_string();
            assert!(e.contains("`simplify` does not apply with `three_d`"), "simplify {huge}: {e}");
        }
    }

    #[test]
    fn a_dxf_that_leaves_the_plane_comes_in_as_a_3d_sketch_when_asked() {
        let dxf = "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n30\n0\n11\n10\n21\n0\n31\n7\n\
                   0\nPOLYLINE\n70\n8\n0\nVERTEX\n10\n10\n20\n0\n30\n7\n70\n32\n0\nVERTEX\n10\n10\n20\n10\n30\n-3\n70\n32\n0\nSEQEND\n\
                   0\nPOINT\n10\n5\n20\n5\n30\n5\n0\nENDSEC\n0\nEOF\n";
        // `three_d: true`: two lines and a point, in a new sketch with 3D Sketch on.
        let mut s = Session::default();
        let r = s.execute("sketch.insert_dxf", &json!({"text": dxf, "three_d": true})).unwrap();
        assert_eq!(r["curves"], 3, "{r}");
        let id = r["sketch"].as_u64().unwrap();
        assert!(super::sketch_store::read(&s.doc, id).unwrap().view.three_d);
        // What a 3D import leaves out is counted by type in the reply.
        let with_extras = dxf.replace("0\nPOINT", "0\nSPLINE\n10\n0\n20\n0\n0\nTEXT\n10\n0\n20\n0\n1\nA\n0\nTEXT\n10\n5\n20\n0\n1\nB\n0\nPOINT");
        let r = Session::default().execute("sketch.insert_dxf", &json!({"text": with_extras, "three_d": true})).unwrap();
        assert_eq!(r["curves"], 3, "{r}");
        let words: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).collect();
        assert!(words.iter().any(|w| w.contains("1 SPLINE and 2 TEXT entities are not read in 3D")), "{words:?}");
        // Without it the drawing is flattened onto the plane as before, and the reply says so.
        let mut s = Session::default();
        let r = s.execute("sketch.insert_dxf", &json!({"text": dxf})).unwrap();
        let id = r["sketch"].as_u64().unwrap();
        assert!(!super::sketch_store::read(&s.doc, id).unwrap().view.three_d);
        assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("three_d")), "{r}");
    }

    /// A flat DXF import says which entity kinds it left out, as the 3D import and the SVG import
    /// do: ones a sketch has no curve for, and paper space (here the second LINE).
    #[test]
    fn a_flat_dxf_import_names_the_entity_kinds_it_leaves_out() {
        let dxf = "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n11\n10\n21\n0\n\
                   0\nHATCH\n10\n0\n20\n0\n0\nSOLID\n10\n0\n20\n0\n11\n1\n21\n0\n12\n0\n22\n1\n0\nSOLID\n10\n5\n20\n5\n\
                   0\nLINE\n67\n1\n10\n0\n20\n0\n11\n3\n21\n3\n0\nENDSEC\n0\nEOF\n";
        let r = Session::default().execute("sketch.insert_dxf", &json!({"text": dxf})).unwrap();
        assert_eq!(r["curves"], 1, "{r}");
        let words: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).collect();
        assert!(words.iter().any(|w| w.contains("1 HATCH, 1 LINE and 2 SOLID entities are not read")), "{words:?}");
        // A drawing that leaves nothing out has no such note.
        let plain = "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n11\n10\n21\n0\n0\nENDSEC\n0\nEOF\n";
        let r = Session::default().execute("sketch.insert_dxf", &json!({"text": plain})).unwrap();
        assert!(r.get("warnings").and_then(|w| w.as_array()).is_none_or(|w| w.iter().all(|w| !w.as_str().unwrap().contains("not read"))), "{r}");
    }

    /// Arcs, circles and the curved segments of polylines come in as true 3D arcs.
    #[test]
    fn arcs_circles_and_bulges_come_in_as_3d_arcs() {
        let dxf = "0\nSECTION\n2\nENTITIES\n\
            0\nARC\n8\nA\n10\n0\n20\n0\n30\n2\n40\n5\n50\n0\n51\n90\n\
            0\nCIRCLE\n8\nA\n10\n20\n20\n0\n30\n2\n40\n3\n\
            0\nLWPOLYLINE\n8\nA\n90\n3\n70\n0\n38\n2\n10\n40\n20\n0\n10\n42\n20\n0\n42\n1\n10\n44\n20\n2\n\
            0\nENDSEC\n0\nEOF\n";
        let mut s = Session::default();
        let r = s.execute("sketch.insert_dxf", &json!({"text": dxf, "three_d": true, "by_layer": false})).unwrap();
        // The arc, the circle's two halves, the polyline's straight piece and its curved segment.
        assert_eq!(r["curves"], 5, "{r}");
        assert!(r.get("warnings").and_then(|w| w.as_array()).is_none_or(|w| w.iter().all(|w| !w.as_str().unwrap().contains("not read"))), "{r}");
        let id = r["sketch"].as_u64().unwrap();
        let sk = super::sketch_store::read(&s.doc, id).unwrap();
        assert_eq!(sk.wires.iter().filter(|w| w.arc.is_some()).count(), 4, "the arc, two circle halves and the bulge are true arcs");
    }

    /// Where the arcs land: the stored arc's centre, radius and normal, for an ARC at an elevation
    /// and for one drawn in a flipped coordinate system (extrusion 0, 0, -1: a mirrored drawing).
    #[test]
    fn arcs_land_on_their_centre_radius_and_plane() {
        let arcs_of = |entities: &str| {
            let dxf = format!("0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n");
            let mut s = Session::default();
            let r = s.execute("sketch.insert_dxf", &json!({"text": dxf, "three_d": true, "by_layer": false})).unwrap();
            let sk = super::sketch_store::read(&s.doc, r["sketch"].as_u64().unwrap()).unwrap();
            sk.wires.iter().filter_map(|w| w.arc).collect::<Vec<_>>()
        };
        let near = |v: cad_values::Vec3, want: [f64; 3]| {
            assert!((v.x - want[0]).abs() < 1e-9 && (v.y - want[1]).abs() < 1e-9 && (v.z - want[2]).abs() < 1e-9, "{v:?} != {want:?}");
        };
        // ARC at elevation 2: centre (10, 0, 2), radius 5, 0 to 90 degrees, counter-clockwise about +Z.
        let arcs = arcs_of("0\nARC\n10\n10\n20\n0\n30\n2\n40\n5\n50\n0\n51\n90\n");
        assert_eq!(arcs.len(), 1);
        near(arcs[0].center, [10.0, 0.0, 2.0]);
        near(arcs[0].normal, [0.0, 0.0, 1.0]);
        near(arcs[0].start, [15.0, 0.0, 2.0]);
        near(arcs[0].end, [10.0, 5.0, 2.0]);
        assert!((arcs[0].radius - 5.0).abs() < 1e-9);
        // The same ARC with extrusion (0, 0, -1): the object system is mirrored (x to -x, z to -z), so
        // the centre is (-10, 0, -2), the arc runs about -Z, and it still spans a quarter turn.
        let arcs = arcs_of("0\nARC\n10\n10\n20\n0\n30\n2\n40\n5\n50\n0\n51\n90\n210\n0\n220\n0\n230\n-1\n");
        assert_eq!(arcs.len(), 1);
        near(arcs[0].center, [-10.0, 0.0, -2.0]);
        near(arcs[0].normal, [0.0, 0.0, -1.0]);
        near(arcs[0].start, [-15.0, 0.0, -2.0]);
        near(arcs[0].end, [-10.0, 5.0, -2.0]);
        assert!((arcs[0].radius - 5.0).abs() < 1e-9);
        // An ARC that turns a full circle is two half arcs, not lost.
        let arcs = arcs_of("0\nARC\n10\n0\n20\n0\n30\n0\n40\n3\n50\n0\n51\n360\n");
        assert_eq!(arcs.len(), 2);
        let arcs = arcs_of("0\nARC\n10\n0\n20\n0\n30\n0\n40\n3\n50\n40\n51\n40\n");
        assert_eq!(arcs.len(), 2);
    }

    /// Place by Middle centres the drawing in X and Y only, as before; both Place by choices keep
    /// the file's own heights (scaled about 0), and `at_z` moves them.
    #[test]
    fn place_by_middle_keeps_the_heights_and_at_z_moves_them() {
        let dxf = "0\nSECTION\n2\nENTITIES\n0\nLINE\n8\nA\n10\n100\n20\n0\n30\n1980\n11\n110\n21\n10\n31\n2000\n0\nENDSEC\n0\nEOF\n";
        let ends = |extra: serde_json::Value| {
            let mut params = json!({"text": dxf, "three_d": true, "by_layer": false});
            if let (Some(map), Some(more)) = (params.as_object_mut(), extra.as_object()) {
                map.extend(more.clone());
            }
            let mut s = Session::default();
            let r = s.execute("sketch.insert_dxf", &params).unwrap();
            let sk = super::sketch_store::read(&s.doc, r["sketch"].as_u64().unwrap()).unwrap();
            let w = sk.wires.iter().find(|w| w.fit.len() == 2).expect("the line is a 3D wire");
            (w.fit[0], w.fit[1])
        };
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} vs {b}");
        let (a, b) = ends(json!({"align": "origin"}));
        near(a.z, 1980.0);
        near(b.z, 2000.0);
        let (a, b) = ends(json!({}));
        near(a.z, 1980.0);
        near(b.z, 2000.0);
        let (a, b) = ends(json!({"align": "center"}));
        near(a.x, -5.0);
        near(a.y, -5.0);
        near(a.z, 1980.0);
        near(b.z, 2000.0);
        // At twice the size the heights scale about 0, as they always did.
        let (a, b) = ends(json!({"align": "center", "scale": 2}));
        near(a.z, 3960.0);
        near(b.z, 4000.0);
        // `at_z` moves the placed heights, whichever Place by is chosen.
        let (a, b) = ends(json!({"align": "center", "at_z": -1980}));
        near(a.z, 0.0);
        near(b.z, 20.0);
        let (a, b) = ends(json!({"align": "origin", "at_z": 5}));
        near(a.z, 1985.0);
        near(b.z, 2005.0);
    }

    /// `text_sketch` puts the drawing's text in a sketch named Text of its own, flat and placed like
    /// the rest, in a flat import and with `three_d` alike; without it the text stays where it was.
    #[test]
    fn text_sketch_puts_the_text_in_a_sketch_of_its_own() {
        let dxf = "0\nSECTION\n2\nENTITIES\n0\nLINE\n8\nA\n10\n100\n20\n0\n30\n1980\n11\n110\n21\n10\n31\n2000\n0\nTEXT\n8\nA\n10\n105\n20\n5\n30\n1990\n40\n2\n1\nhi\n0\nENDSEC\n0\nEOF\n";
        for three_d in [true, false] {
            let mut s = Session::default();
            let r = s.execute("sketch.insert_dxf", &json!({"text": dxf, "three_d": three_d, "text_sketch": true, "align": "center"})).unwrap();
            let own = r["text_sketch"].as_u64().unwrap_or_else(|| panic!("a Text sketch (three_d {three_d}): {r}"));
            assert_ne!(Some(own), r["sketch"].as_u64(), "not the drawing's sketch (three_d {three_d})");
            assert_eq!(r["texts"], json!(1), "one text (three_d {three_d}): {r}");
            assert!(s.active_sketch.is_none(), "both sketches are finished (three_d {three_d})");
            let sk = super::sketch_store::read(&s.doc, own).unwrap();
            assert!(sk.points.len() > 3, "the text has outlines (three_d {three_d})");
            assert!(!r.to_string().contains("TEXT entities are not read"), "text is read: {r}");
        }
        // As a group: the lines are the group, and the text still goes to its own sketch.
        let mut s = Session::default();
        let r = s.execute("sketch.insert_dxf", &json!({"text": dxf, "group": true, "text_sketch": true})).unwrap();
        let own = r["text_sketch"].as_u64().unwrap_or_else(|| panic!("a Text sketch beside the group: {r}"));
        assert_eq!((r["texts"].as_u64(), r["group"].is_object()), (Some(1), true), "{r}");
        let lines = super::sketch_store::read(&s.doc, r["sketch"].as_u64().unwrap()).unwrap();
        assert!(lines.links.is_empty() && lines.groups.len() == 1, "no text in the group's sketch");
        assert!(super::sketch_store::read(&s.doc, own).unwrap().groups.is_empty(), "the text is not grouped");
        // With Keep Z the Text sketch lies at the height of the file's points (else the middle of
        // the placed heights) and follows `at_z`: a file whose lines run far above its points
        // keeps the labels with the points.
        let tall = "0\nSECTION\n2\nENTITIES\n0\nPOINT\n8\nA\n10\n0\n20\n0\n30\n1985\n0\nLINE\n8\nB\n10\n0\n20\n0\n30\n1000\n11\n10\n21\n10\n31\n3000\n0\nTEXT\n8\nA\n10\n1\n20\n1\n30\n1985\n40\n2\n1\nhi\n0\nENDSEC\n0\nEOF\n";
        for (extra, z) in
            [(json!({"align": "origin"}), 1985.0), (json!({"align": "origin", "at_z": -1985}), 0.0), (json!({"align": "center"}), 1985.0)]
        {
            let mut params = json!({"text": tall, "three_d": true, "text_sketch": true});
            if let (Some(map), Some(more)) = (params.as_object_mut(), extra.as_object()) {
                map.extend(more.clone());
            }
            let mut s = Session::default();
            let r = s.execute("sketch.insert_dxf", &params).unwrap();
            let own = r["text_sketch"].as_u64().unwrap();
            let height = s.world_state().unwrap().sketch(own).unwrap().plane.origin.z;
            assert!((height - z).abs() < 1e-6, "{extra}: the Text sketch lies at {height}, not {z}");
        }
        for (extra, z) in [
            (json!({"align": "origin"}), 1990.0),
            (json!({"align": "origin", "at_z": -2000}), -10.0),
            (json!({"align": "center", "at_z": 7}), 1997.0),
        ] {
            let mut params = json!({"text": dxf, "three_d": true, "text_sketch": true});
            if let (Some(map), Some(more)) = (params.as_object_mut(), extra.as_object()) {
                map.extend(more.clone());
            }
            let mut s = Session::default();
            let r = s.execute("sketch.insert_dxf", &params).unwrap();
            let own = r["text_sketch"].as_u64().unwrap();
            let height = s.world_state().unwrap().sketch(own).unwrap().plane.origin.z;
            assert!((height - z).abs() < 1e-6, "{extra}: the Text sketch lies at {height}, not {z}");
        }
        // Left out: the text stays in the drawing's sketch (flat), or is not read (3D).
        let mut s = Session::default();
        let r = s.execute("sketch.insert_dxf", &json!({"text": dxf})).unwrap();
        assert!(r.get("text_sketch").is_none(), "{r}");
        assert_eq!(r["texts"], json!(1));
        let mut s = Session::default();
        let r = s.execute("sketch.insert_dxf", &json!({"text": dxf, "three_d": true})).unwrap();
        assert_eq!(r["texts"], json!(0));
    }

    /// Keep Z with `text_sketch` reads the labels and nothing else of the flat drawing: `layers`
    /// picks them too, MTEXT that came in is not reported as left out, a block array the flat
    /// reader refuses does not matter, and text that can't be read or drawn is reported.
    #[test]
    fn keep_z_text_follows_the_layers_and_says_what_it_left_out() {
        let line = |layer: &str| format!("0\nLINE\n8\n{layer}\n10\n0\n20\n0\n30\n0\n11\n10\n21\n10\n31\n5\n");
        let label = |kind: &str, layer: &str, x: f64| format!("0\n{kind}\n8\n{layer}\n10\n{x}\n20\n1\n40\n2\n1\nhi\n");
        let dxf = |before: &str, entities: &str| format!("{before}0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n");
        let run = |text: &str, more: serde_json::Value| {
            let mut params = json!({"text": text, "three_d": true, "text_sketch": true});
            if let (Some(map), Some(more)) = (params.as_object_mut(), more.as_object()) {
                map.extend(more.clone());
            }
            Session::default().execute("sketch.insert_dxf", &params)
        };
        // One label on each of two layers, and a layer that holds nothing but text.
        let two = dxf("", &[line("A"), label("TEXT", "A", 1.0), line("B"), label("TEXT", "b2", 5.0)].concat());
        for (layers, texts) in [(json!(["a"]), 1), (json!(["B"]), 0), (json!(["A", "B2"]), 2)] {
            let r = run(&two, json!({"layers": layers})).unwrap();
            assert_eq!(r["texts"], json!(texts), "{layers}: {r}");
            assert!(!r.to_string().contains("not read in 3D"), "a label on another layer was not asked for: {r}");
        }
        let e = run(&two, json!({"layers": ["C"]})).unwrap_err().to_string();
        assert!(e.contains("A, B, b2"), "{e}");
        // MTEXT comes in and is not reported; what did not come in still is.
        let r = run(&dxf("", &[line("A"), label("MTEXT", "A", 1.0), "0\nSPLINE\n8\nA\n".into()].concat()), json!({})).unwrap();
        assert_eq!(r["texts"], json!(1), "{r}");
        assert!(!r.to_string().contains("MTEXT") && r.to_string().contains("1 SPLINE"), "{r}");
        // A block array past the flat reader's limit.
        let block = format!(
            "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nB\n10\n0\n20\n0\n{}0\nENDBLK\n0\nENDSEC\n",
            "0\nLINE\n10\n0\n20\n0\n11\n1\n21\n1\n".repeat(4)
        );
        let array = "0\nINSERT\n2\nB\n10\n0\n20\n0\n70\n10000\n71\n10000\n44\n2\n45\n2\n".to_string();
        let r = run(&dxf(&block, &[array, line("A"), label("TEXT", "A", 1.0)].concat()), json!({})).unwrap();
        assert_eq!((&r["curves"], &r["texts"]), (&json!(1), &json!(1)), "{r}");
        assert!(r.to_string().contains("1 INSERT"), "{r}");
        // Text the reader refuses: the lines still come in, and the reply says why there is no text.
        let long = format!("0\nTEXT\n8\nA\n10\n0\n20\n0\n40\n2\n1\n{}\n", "x".repeat(5_000_000));
        let r = run(&dxf("", &[line("A"), long].concat()), json!({})).unwrap();
        assert_eq!((&r["curves"], &r["texts"]), (&json!(1), &json!(0)), "{r}");
        let said = r["warnings"].to_string();
        assert!(said.contains("text could not be read") && said.contains("1 TEXT"), "{r}");
        // Too small to draw: the reply says so, flat and with Keep Z.
        for three_d in [true, false] {
            let r = run(&dxf("", &[line("A"), label("TEXT", "A", 1.0)].concat()), json!({"scale": 1e-7, "three_d": three_d})).unwrap();
            assert_eq!(r["texts"], json!(0), "{r}");
            assert!(r["warnings"].to_string().contains("1 of 1 texts were left out"), "three_d {three_d}: {r}");
        }
    }

    /// A file that imported as chords before still imports: a bulge so small the arc's radius is
    /// out of range is a line, and arcs past the sketch's size budget are left out and counted while
    /// the lines still come in.
    #[test]
    fn arcs_never_fail_an_import_that_lines_alone_would_finish() {
        let tiny = "0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n8\nA\n90\n2\n70\n0\n38\n0\n10\n0\n20\n0\n42\n1e-8\n10\n100\n20\n0\n0\nENDSEC\n0\nEOF\n";
        let mut s = Session::default();
        let r = s.execute("sketch.insert_dxf", &json!({"text": tiny, "three_d": true, "by_layer": false})).unwrap();
        assert_eq!(r["curves"], 1, "{r}");
        let sk = super::sketch_store::read(&s.doc, r["sketch"].as_u64().unwrap()).unwrap();
        assert!(sk.wires.iter().all(|w| w.arc.is_none()), "the nearly straight segment is a chord");
        // Large circles, each two sampled wires: more than the sketch stores.
        let mut dxf = String::from("0\nSECTION\n2\nENTITIES\n0\nLINE\n8\nA\n10\n0\n20\n0\n30\n0\n11\n10\n21\n0\n31\n0\n");
        for i in 0..700 {
            dxf.push_str(&format!("0\nCIRCLE\n8\nA\n10\n{}\n20\n0\n30\n0\n40\n1000\n", 5000 + 3000 * i));
        }
        dxf.push_str("0\nENDSEC\n0\nEOF\n");
        let mut s = Session::default();
        let r = s.execute("sketch.insert_dxf", &json!({"text": dxf, "three_d": true, "by_layer": false})).unwrap();
        let sk = super::sketch_store::read(&s.doc, r["sketch"].as_u64().unwrap()).unwrap();
        assert!(sk.wires.iter().any(|w| w.arc.is_none()), "the line came in: {r}");
        let words: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).collect();
        assert!(words.iter().any(|w| w.contains("arcs were left out")), "{words:?}");
        assert!(sk.wires.iter().filter(|w| w.arc.is_some()).count() < 1400);
    }

    /// Options the 3D import cannot honour are refused, not ignored: a grouped or simplified 3D
    /// import, and the layer options of a flat one.
    #[test]
    fn options_the_import_cannot_honour_are_refused() {
        let dxf = "0\nSECTION\n2\nENTITIES\n0\nLINE\n8\nA\n10\n0\n20\n0\n30\n0\n11\n10\n21\n0\n31\n7\n0\nENDSEC\n0\nEOF\n";
        let refused = |extra: serde_json::Value| {
            let mut p = json!({"text": dxf});
            for (k, v) in extra.as_object().unwrap() {
                p[k] = v.clone();
            }
            Session::default().execute("sketch.insert_dxf", &p).unwrap_err().to_string()
        };
        assert!(refused(json!({"three_d": true, "group": true})).contains("group"));
        assert!(refused(json!({"three_d": true, "simplify": 0.5})).contains("simplify"));
        assert!(refused(json!({"layers": ["A"]})).contains("three_d"));
        assert!(refused(json!({"flatten": 1})).contains("three_d"));
        // Sized by width, the 3D import takes the same keys as the flat one.
        let r = Session::default().execute("sketch.insert_dxf", &json!({"text": dxf, "three_d": true, "width": 20, "align": "center"})).unwrap();
        assert_eq!(r["curves"], 1, "{r}");
    }

    #[test]
    fn dxf_and_svg_round_trip_into_sketches() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [30, 20]})).unwrap();
        s.execute("sketch.circle.center", &json!({"center": [10, 10], "radius": 4})).unwrap();
        let out = s.execute("sketch.export_dxf", &json!({})).unwrap();
        let dxf = out["dxf"].as_str().unwrap().to_string();
        s.execute("sketch.finish", &json!({})).unwrap();
        // Insert it again as a new sketch, offset: same profiles.
        let r = s.execute("sketch.insert_dxf", &json!({"text": dxf, "at": [100, 0]})).unwrap();
        assert_eq!(r["curves"], 5, "{r}");
        let id = r["sketch"].as_u64().unwrap();
        let ss = s.model.state().sketch(id).unwrap().clone();
        let mut areas: Vec<f64> = ss.profiles.iter().map(|p| p.area).collect();
        areas.sort_by(|a, b| a.total_cmp(b));
        assert_eq!(areas.len(), 2, "{areas:?}");
        assert!((areas[1] - (600.0 - std::f64::consts::PI * 16.0)).abs() < 1e-6, "{areas:?}");
        // SVG with a path and text, into the active sketch.
        let svg =
            r#"<svg width="40mm" height="40mm" viewBox="0 0 40 40"><path d="M0 0 H40 V40 H0 Z"/><text x="5" y="20" font-size="10">Hi</text></svg>"#;
        let r = s.execute("sketch.insert_svg", &json!({"text": svg})).unwrap();
        assert_eq!(r["curves"], 4, "{r}");
        assert_eq!(r["texts"], 1, "{r}");
        assert!(s.execute("sketch.insert_svg", &json!({"text": "<svg></svg>"})).is_err());
        assert!(s.execute("sketch.insert_dxf", &json!({"path": "/nonexistent.dxf"})).is_err());
        s.execute("sketch.finish", &json!({})).unwrap();
        // Ends that miss by 0.00005 still close the square; with a tighter tolerance they don't.
        let gappy = "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n11\n10\n21\n0\n0\nLINE\n10\n10.00005\n20\n0\n11\n10\n21\n10\n0\nLINE\n10\n10\n20\n10\n11\n0\n21\n10\n0\nLINE\n10\n0\n20\n10.00003\n11\n0\n21\n0.00004\n0\nENDSEC\n0\nEOF\n";
        for (tol, n) in [(1e-4, 1), (1e-6, 0)] {
            let r = s.execute("sketch.insert_dxf", &json!({"text": gappy, "tolerance": tol})).unwrap();
            let ss = s.model.state().sketch(r["sketch"].as_u64().unwrap()).unwrap().clone();
            assert_eq!(ss.profiles.len(), n, "tolerance {tol}");
            s.execute("sketch.finish", &json!({})).unwrap();
        }
    }

    /// #15408: an SVG can repeat the same cubic outline backwards without losing its profile.
    #[test]
    fn repeated_svg_cubic_outlines_keep_their_curves_and_extrude() {
        let mut s = Session::default();
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg">
            <path d="M0 0 C0 5 12 4 11 -1 C10 -6 -1 -5 0 0 Z"/>
            <path d="M0 0 C-1 -5 10 -6 11 -1 C12 4 0 5 0 0 Z"/>
        </svg>"#;
        let imported = s.execute("sketch.insert_svg", &json!({"text": svg})).unwrap();
        assert_eq!(imported["curves"], 4, "all source curves remain editable");
        let id = imported["sketch"].as_u64().unwrap();
        let areas = profile_areas(&s, id);
        assert_eq!(areas.len(), 1, "{areas:?}");
        // 1/2 ∮ (x dy - y dx) for the cubics is 1353/20 square pixels; SVG uses 96 dpi.
        let area = 1353.0 / 20.0 * (25.4_f64 / 96.0).det_powi(2);
        assert!((areas[0] - area).abs() < 1e-12, "{areas:?}");
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"distance": 2})).unwrap();
        assert_eq!(s.model.state().bodies.len(), 1);
        let volume = total_volume(&s);
        assert!((volume - area * 2.0).abs() < 1e-6, "volume {volume}");
    }

    /// #25681: `sketch.insert_svg` mirrors geometry horizontally/vertically about its anchor
    /// before turning, keeps arcs on the mirrored side (not their reflex complement), warns when
    /// a single flip leaves text letters unmirrored, turns text 180 degrees when both flips are
    /// on, and refuses flip flags on DXF or non-boolean values.
    #[test]
    fn svg_insert_flips_geometry_arcs_and_text_about_the_anchor() {
        let mut s = Session::default();
        // Asymmetric L-shape with a quarter-circle arc on the upper-right corner (SVG y down -> sketch y up).
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="40mm" viewBox="0 0 60 40">
            <path d="M 5 35 L 5 5 L 35 5 A 15 15 0 0 1 50 20 L 20 20 L 20 35 Z"/>
            <text x="40" y="32" font-size="6">Hi</text>
        </svg>"#;
        let arc_midpoints = |s: &Session, id: u64| -> Vec<Vec2> {
            let st = s.model.state();
            let sk = &st.sketch(id).unwrap().sketch;
            (0..sk.curves.len())
                .filter_map(|i| match sk.shape(i) {
                    Some(solidcraft_sketch::Shape::Round { c, r, start, sweep }) if sweep < std::f64::consts::TAU - 1e-6 => {
                        let mid = start + sweep * 0.5;
                        Some(c + Vec2::new(mid.det_cos(), mid.det_sin()) * r)
                    }
                    _ => None,
                })
                .collect()
        };
        let bounds = |s: &Session, id: u64| -> (Vec2, Vec2) {
            let st = s.model.state();
            let sk = &st.sketch(id).unwrap().sketch;
            let mut pts = Vec::new();
            for (i, c) in sk.curves.iter().enumerate() {
                if c.link.is_some() {
                    continue;
                }
                match sk.shape(i) {
                    Some(solidcraft_sketch::Shape::Line { a, b }) => pts.extend([a, b]),
                    Some(solidcraft_sketch::Shape::Round { c, r, start, sweep }) if sweep < std::f64::consts::TAU - 1e-6 => {
                        let end = start + sweep;
                        pts.extend([c + Vec2::new(start.det_cos(), start.det_sin()) * r, c + Vec2::new(end.det_cos(), end.det_sin()) * r]);
                    }
                    _ => {}
                }
            }
            let lo = Vec2::new(pts.iter().map(|p| p.x).fold(f64::MAX, f64::min), pts.iter().map(|p| p.y).fold(f64::MAX, f64::min));
            let hi = Vec2::new(pts.iter().map(|p| p.x).fold(f64::MIN, f64::max), pts.iter().map(|p| p.y).fold(f64::MIN, f64::max));
            (lo, hi)
        };
        let text_of = |s: &Session, id: u64| -> (Vec2, f64) {
            let st = s.model.state();
            let sk = &st.sketch(id).unwrap().sketch;
            sk.links
                .iter()
                .find_map(|l| match l.source {
                    solidcraft_sketch::LinkSource::Text { at, angle, .. } => Some((at, angle)),
                    _ => None,
                })
                .expect("text link")
        };

        // Baseline: unflipped, aligned to center at [0, 0].
        let base_r = s.execute("sketch.insert_svg", &json!({"text": svg, "align": "center"})).unwrap();
        let base_id = base_r["sketch"].as_u64().unwrap();
        assert!(base_r.get("warnings").is_none(), "{base_r}");
        let base_mid = arc_midpoints(&s, base_id);
        assert_eq!(base_mid.len(), 1);
        let base_area = profile_areas(&s, base_id).into_iter().fold(0.0_f64, f64::max);
        let expected_area = 450.0 + 225.0 + std::f64::consts::FRAC_PI_4 * 225.0;
        assert!((base_area - expected_area).abs() < 1e-6, "base area {base_area} vs {expected_area}");
        let (base_lo, base_hi) = bounds(&s, base_id);
        let (base_txt, base_ang) = text_of(&s, base_id);
        s.execute("sketch.finish", &json!({})).unwrap();

        // Flip horizontal (left-to-right), vertical (top-to-bottom), and both (180° turn).
        for (fx, fy, want_warn, want_ang) in
            [(true, false, true, base_ang), (false, true, true, base_ang), (true, true, false, base_ang + std::f64::consts::PI)]
        {
            let r = s.execute("sketch.insert_svg", &json!({"text": svg, "align": "center", "flip_x": fx, "flip_y": fy})).unwrap();
            let id = r["sketch"].as_u64().unwrap();
            let sx = if fx { -1.0 } else { 1.0 };
            let sy = if fy { -1.0 } else { 1.0 };
            let mid = arc_midpoints(&s, id);
            assert_eq!(mid.len(), 1, "flip=({fx},{fy})");
            let want_mid = Vec2::new(base_mid[0].x * sx, base_mid[0].y * sy);
            assert!(mid[0].dist(want_mid) < 1e-6, "flip=({fx},{fy}): arc mid {:?} vs {want_mid:?}", mid[0]);
            let area = profile_areas(&s, id).into_iter().fold(0.0_f64, f64::max);
            assert!((area - base_area).abs() < 1e-6, "flip=({fx},{fy}): area {area} vs {base_area}");
            let (lo, hi) = bounds(&s, id);
            assert!(
                (lo.x - base_lo.x).abs() < 1e-6
                    && (hi.x - base_hi.x).abs() < 1e-6
                    && (lo.y - base_lo.y).abs() < 1e-6
                    && (hi.y - base_hi.y).abs() < 1e-6
            );
            let (txt, ang) = text_of(&s, id);
            assert!(txt.dist(Vec2::new(base_txt.x * sx, base_txt.y * sy)) < 1e-6, "flip=({fx},{fy}): text {txt:?}");
            assert!((ang - want_ang).abs() < 1e-9, "flip=({fx},{fy}): angle {ang} vs {want_ang}");
            let has_warn = r
                .get("warnings")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|w| w.iter().any(|m| m.as_str().is_some_and(|t| t.contains("without mirroring"))));
            assert_eq!(has_warn, want_warn, "flip=({fx},{fy}): {r}");
            s.execute("sketch.finish", &json!({})).unwrap();
        }

        // Flip horizontal about the file's origin moves positive X into negative X; angle turns after flip.
        let r = s.execute("sketch.insert_svg", &json!({"text": svg, "align": "origin", "flip_x": true, "angle": 90})).unwrap();
        let id = r["sketch"].as_u64().unwrap();
        let (lo, hi) = bounds(&s, id);
        // SVG y-down imports as x in [5, 50], y in [-35, -5]. Flip X -> x in [-50, -5], y in [-35, -5].
        // Turn +90 -> (x', y') = (-y, x), so x in [5, 35], y in [-50, -5].
        assert!((lo.x - 5.0).abs() < 1e-6 && (hi.x - 35.0).abs() < 1e-6 && (lo.y + 50.0).abs() < 1e-6 && (hi.y + 5.0).abs() < 1e-6, "{lo:?}..{hi:?}");
        s.execute("sketch.finish", &json!({})).unwrap();

        // Grouped SVG keeps the flip and still produces a closed mirrored profile.
        let grouped = s.execute("sketch.insert_svg", &json!({"text": svg, "align": "center", "flip_x": true, "group": true})).unwrap();
        let gid = grouped["sketch"].as_u64().unwrap();
        assert!(grouped["group"]["id"].is_string(), "{grouped}");
        assert!((profile_areas(&s, gid).into_iter().fold(0.0_f64, f64::max) - base_area).abs() < 1e-6);
        let gmid = arc_midpoints(&s, gid);
        assert!(gmid[0].dist(Vec2::new(-base_mid[0].x, base_mid[0].y)) < 1e-6);
        s.execute("sketch.finish", &json!({})).unwrap();

        // Non-boolean and DXF calls are refused.
        assert!(s.execute("sketch.insert_svg", &json!({"text": svg, "flip_x": "yes"})).is_err());
        assert!(s.execute("sketch.insert_svg", &json!({"text": svg, "flip_y": 1})).is_err());
        let dxf = "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n11\n10\n21\n0\n0\nENDSEC\n0\nEOF\n";
        assert!(s.execute("sketch.insert_dxf", &json!({"text": dxf, "flip_x": true})).is_err());
        assert!(s.execute("sketch.insert_dxf", &json!({"text": dxf, "flip_y": true})).is_err());

        // `doc.open` forwards the single-axis text warning for both flips and omits it when both flips are on.
        let dir = std::env::temp_dir().join(format!("solidcraft-svg-flip-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("flipped.svg");
        std::fs::write(&path, svg).unwrap();
        for (fx, fy, want_warn) in [(true, false, true), (false, true, true), (true, true, false)] {
            let mut opened = Session::default();
            let r = opened.execute("doc.open", &json!({"path": path.to_string_lossy(), "svg_placement": {"flip_x": fx, "flip_y": fy}})).unwrap();
            let has_warn = r
                .get("warnings")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|w| w.iter().any(|m| m.as_str().is_some_and(|t| t.contains("without mirroring"))));
            assert_eq!(has_warn, want_warn, "doc.open flip=({fx},{fy}): {r}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A degree-9 SPLINE (solidcraft#5269) with fewer control points than its degree needs still
    /// comes in as one spline over all its points, which the sketch draws at the degree they allow.
    #[test]
    fn a_degree_nine_spline_with_few_control_points_comes_in_whole() {
        let mut s = Session::default();
        for n in 2..=10 {
            let points: String = (0..n).map(|i| format!("10\n{i}\n20\n{}\n", i % 2)).collect();
            let dxf = format!("0\nSECTION\n2\nENTITIES\n0\nSPLINE\n71\n9\n{points}0\nENDSEC\n0\nEOF\n");
            let r = s.execute("sketch.insert_dxf", &json!({"text": dxf})).unwrap();
            assert_eq!(r["curves"], 1, "{n} points: {r}");
            s.execute("sketch.finish", &json!({})).unwrap();
        }
    }

    /// #11119: a closed SPLINE with more control points than a sketch spline holds keeps its
    /// whole loop, ends and all, so it still makes a profile; the tail was cut off before, which
    /// left an outline of open splines that cannot be extruded.
    #[test]
    fn a_closed_spline_with_too_many_control_points_still_closes() {
        let n = solidcraft_sketch::MAX_SPLINE_POINTS * 3;
        let mut points = String::new();
        for i in 0..=n {
            let a = std::f64::consts::TAU * (i % n) as f64 / n as f64;
            points.push_str(&format!(
                "10
{}
20
{}
",
                30.0 * a.det_cos(),
                30.0 * a.det_sin()
            ));
        }
        let dxf = format!(
            "0
SECTION
2
ENTITIES
0
SPLINE
70
11
71
3
{points}0
ENDSEC
0
EOF
"
        );
        let mut s = Session::default();
        let r = s.execute("sketch.insert_dxf", &json!({"text": dxf})).unwrap();
        let sk = s.model.state().sketch(r["sketch"].as_u64().unwrap()).unwrap().clone();
        assert_eq!(sk.profiles.len(), 1, "the loop closes into one profile: {r}");
        let want = std::f64::consts::PI * 900.0;
        assert!((sk.profiles[0].area - want).abs() < want * 0.01, "{} vs {want}", sk.profiles[0].area);
    }

    /// A DXF SPLINE of `degree` over `ctrl` with `knots` and `weights` (none: no 41 codes).
    fn spline_dxf(flags: u32, degree: u8, ctrl: &[(f64, f64)], knots: &[f64], weights: &[f64]) -> String {
        let mut e = format!("0\nSPLINE\n70\n{flags}\n71\n{degree}\n72\n{}\n73\n{}\n", knots.len(), ctrl.len());
        for k in knots {
            e.push_str(&format!("40\n{k}\n"));
        }
        for w in weights {
            e.push_str(&format!("41\n{w}\n"));
        }
        for (x, y) in ctrl {
            e.push_str(&format!("10\n{x}\n20\n{y}\n30\n0\n"));
        }
        e
    }

    /// The splines `sketch.insert_dxf` makes of `entities`: points, degree and knots and weights.
    fn imported_splines(entities: &str) -> Vec<(Vec<Vec2>, u8, Option<solidcraft_sketch::Nurbs>)> {
        let mut s = Session::default();
        let dxf = format!("0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n");
        let r = s.execute("sketch.insert_dxf", &json!({"text": dxf})).unwrap();
        let sk = s.model.state().sketch(r["sketch"].as_u64().unwrap()).unwrap().clone();
        sk.sketch
            .curves
            .iter()
            .filter_map(|c| match &c.kind {
                solidcraft_sketch::CurveKind::Spline { pts, control: true, degree, nurbs, .. } => {
                    Some((pts.iter().map(|i| sk.sketch.point(*i).unwrap()).collect(), *degree, nurbs.clone()))
                }
                _ => None,
            })
            .collect()
    }

    /// The point at `t` in [0, 1] of an imported spline, as the sketch draws it.
    fn at(spline: &(Vec<Vec2>, u8, Option<solidcraft_sketch::Nurbs>), t: f64) -> Vec2 {
        solidcraft_sketch::spline_point_mode(&spline.0, true, spline.1, false, spline.2.as_ref(), t)
    }

    /// #9355: a SPLINE keeps its own knots and weights, so it comes in as the file's curve, not
    /// the evenly spaced, unweighted spline over its points it used to become.
    #[test]
    fn a_spline_keeps_its_knots_and_weights() {
        // A rational quadratic quarter circle of radius 10: every point lies on the circle.
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let quarter = imported_splines(&spline_dxf(8, 2, &[(10.0, 0.0), (10.0, 10.0), (0.0, 10.0)], &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], &[1.0, w, 1.0]));
        let [arc] = &quarter[..] else { panic!("{quarter:?}") };
        assert_eq!(arc.2.as_ref().map(|n| n.weights.clone()), Some(vec![1.0, w, 1.0]));
        for i in 0..=20 {
            let r = at(arc, f64::from(i) / 20.0).len();
            assert!((r - 10.0).abs() < 1e-9, "t {i}/20: radius {r}");
        }
        // A cubic with a triple knot in the middle passes through its fourth control point there,
        // a sharp corner (a font's, in a logo); two of its control points coincide, and all seven
        // stay. Evenly spaced knots would round the corner off.
        let ctrl = [(0.0, 0.0), (10.0, 0.0), (20.0, 0.0), (20.0, 0.0), (20.0, 10.0), (20.0, 20.0), (10.0, 30.0)];
        let knots = [0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0];
        let cornered = imported_splines(&spline_dxf(8, 3, &ctrl, &knots, &[]));
        let [corner] = &cornered[..] else { panic!("{cornered:?}") };
        assert_eq!(corner.0.len(), 7, "every control point is kept");
        assert_eq!(corner.2.as_ref().map(|n| n.knots.clone()), Some(knots.to_vec()));
        assert!(at(corner, 0.5).dist(Vec2::new(20.0, 0.0)) < 1e-9, "{:?}", at(corner, 0.5));
        // Evenly spaced, unweighted knots are the spline the sketch draws anyway: stored as before.
        let plain = imported_splines(&spline_dxf(8, 3, &ctrl[3..], &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], &[]));
        assert!(matches!(&plain[..], [(pts, 3, None)] if pts.len() == 4), "{plain:?}");
    }

    /// #9355: a periodic SPLINE (open knots, its first control points repeated at the end) comes
    /// in as the same closed curve with clamped knots, and closes into a profile.
    #[test]
    fn a_periodic_spline_comes_in_closed_with_clamped_knots() {
        let ring: Vec<(f64, f64)> = (0..6)
            .map(|i| {
                let a = std::f64::consts::TAU * f64::from(i) / 6.0;
                (20.0 * a.det_cos(), 20.0 * a.det_sin())
            })
            .collect();
        let ctrl: Vec<(f64, f64)> = ring.iter().chain(&ring[..3]).copied().collect();
        let knots: Vec<f64> = (0..13).map(f64::from).collect();
        let mut s = Session::default();
        let dxf = format!("0\nSECTION\n2\nENTITIES\n{}0\nENDSEC\n0\nEOF\n", spline_dxf(11, 3, &ctrl, &knots, &[]));
        let r = s.execute("sketch.insert_dxf", &json!({"text": dxf})).unwrap();
        let sk = s.model.state().sketch(r["sketch"].as_u64().unwrap()).unwrap().clone();
        assert_eq!(sk.profiles.len(), 1, "{r}");
        let spline = &imported_splines(&spline_dxf(11, 3, &ctrl, &knots, &[]))[0];
        let nurbs = spline.2.as_ref().unwrap();
        assert!(nurbs.knots[..4].iter().all(|k| *k == 3.0) && nurbs.knots[nurbs.knots.len() - 4..].iter().all(|k| *k == 9.0), "{:?}", nurbs.knots);
        // The same curve: the uniform cubic B-spline over the ring, at its knots.
        for i in 0..6 {
            let (p0, p1, p2) = (ring[i], ring[(i + 1) % 6], ring[(i + 2) % 6]);
            let want = Vec2::new((p0.0 + 4.0 * p1.0 + p2.0) / 6.0, (p0.1 + 4.0 * p1.1 + p2.1) / 6.0);
            let got = at(spline, f64::from(i as u32) / 6.0);
            assert!(got.dist(want) < 1e-9, "knot {i}: {got:?} vs {want:?}");
        }
    }

    /// #9355: a knot repeated more than the degree breaks the curve (here it jumps from the third
    /// control point to the fourth), so it comes in as two splines;
    /// knots that aren't a spline (decreasing) come in as before, evenly spaced over the points.
    #[test]
    fn a_broken_or_invalid_knotted_spline_still_comes_in() {
        let ctrl = [(0.0, 0.0), (10.0, 5.0), (20.0, 0.0), (30.0, 10.0), (40.0, 0.0), (50.0, 5.0)];
        let broken = imported_splines(&spline_dxf(8, 2, &ctrl, &[0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0], &[]));
        assert_eq!(broken.len(), 2, "{broken:?}");
        assert!(broken.iter().all(|(pts, degree, nurbs)| pts.len() == 3 && *degree == 2 && nurbs.is_some()), "{broken:?}");
        assert!(broken[0].0[2].dist(Vec2::new(20.0, 0.0)) < 1e-9 && broken[1].0[0].dist(Vec2::new(30.0, 10.0)) < 1e-9, "{broken:?}");
        let decreasing = imported_splines(&spline_dxf(8, 2, &ctrl, &[0.0, 0.0, 0.0, 0.7, 0.3, 0.5, 1.0, 1.0, 1.0], &[]));
        assert!(matches!(&decreasing[..], [(pts, 2, None)] if pts.len() == 6), "{decreasing:?}");
    }

    /// #10875: a SPLINE with more control points than a sketch spline holds comes in whole, on
    /// the file's own curve, as several splines that each fit. A drawing program writes an
    /// outline as one SPLINE of Bézier pieces (each interior knot three times); here a 600-sided
    /// polygon, 1801 control points. It was thinned to 500 of its points over evenly spaced
    /// knots, which pulled the outline off its sides and rounded its corners.
    #[test]
    fn a_spline_past_the_point_cap_comes_in_on_its_own_curve() {
        let cap = solidcraft_sketch::MAX_SPLINE_POINTS;
        let sides = 600usize;
        let corner = |i: usize| {
            let a = std::f64::consts::TAU * (i % sides) as f64 / sides as f64;
            Vec2::new(40.0 * a.det_cos(), 40.0 * a.det_sin())
        };
        let mut ctrl = vec![corner(0)];
        for i in 0..sides {
            let (a, b) = (corner(i), corner(i + 1));
            ctrl.extend([a + (b - a) / 3.0, a + (b - a) * (2.0 / 3.0), b]);
        }
        let mut knots = vec![0.0; 4];
        for i in 1..sides {
            knots.extend([i as f64; 3]);
        }
        knots.extend([sides as f64; 4]);
        let ctrl_xy: Vec<(f64, f64)> = ctrl.iter().map(|q| (q.x, q.y)).collect();
        let entity = spline_dxf(9, 3, &ctrl_xy, &knots, &[]);
        let splines = imported_splines(&entity);
        assert!(splines.len() >= 4, "{} splines", splines.len());
        for spline in &splines {
            assert!(spline.0.len() <= cap && spline.2.is_some(), "{} points, knots kept: {}", spline.0.len(), spline.2.is_some());
            for s in 0..=200 {
                // Every point drawn lies on the side of the polygon it is beside.
                let q = at(spline, f64::from(s) / 200.0);
                let side = ((q.y.det_atan2(q.x).rem_euclid(std::f64::consts::TAU)) / std::f64::consts::TAU * sides as f64) as usize;
                let off = (0..2)
                    .map(|d| {
                        let (a, b) = (corner(side + sides - 1 + d), corner(side + d));
                        ((q - a).cross(b - a) / (b - a).len()).abs()
                    })
                    .fold(f64::INFINITY, f64::min);
                assert!(off < 1e-9, "{q:?} is {off} off the polygon");
            }
        }
        // And all of it: one closed profile with the polygon's area.
        let mut s = Session::default();
        let r = s.execute("sketch.insert_dxf", &json!({"text": format!("0\nSECTION\n2\nENTITIES\n{entity}0\nENDSEC\n0\nEOF\n")})).unwrap();
        let sk = s.model.state().sketch(r["sketch"].as_u64().unwrap()).unwrap().clone();
        let want = 0.5 * sides as f64 * 1600.0 * (std::f64::consts::TAU / sides as f64).det_sin();
        assert_eq!(sk.profiles.len(), 1, "{r}");
        assert!((sk.profiles[0].area - want).abs() < want * 1e-6, "{} vs {want}", sk.profiles[0].area);

        // With no knots of its own, past the cap, it is the evenly spaced spline over its points:
        // split into pieces on that same curve.
        let ctrl: Vec<(f64, f64)> = (0..1200).map(|i| (f64::from(i), f64::from(i % 7) * 3.0)).collect();
        let all: Vec<Vec2> = ctrl.iter().map(|(x, y)| Vec2::new(*x, *y)).collect();
        // Weights that come without valid knots describe no curve: they are left out, and so are
        // broken ones (a zero weight, a wrong count) rather than sending the spline back to thinning.
        let weights: Vec<f64> = (0..1200).map(|i| 1.0 + f64::from(i % 5)).collect();
        let splines = imported_splines(&spline_dxf(8, 3, &ctrl, &[], &weights));
        assert_eq!(splines.len(), imported_splines(&spline_dxf(8, 3, &ctrl, &[], &[])).len());
        let broken = imported_splines(&spline_dxf(8, 3, &ctrl, &[], &[0.0; 7]));
        assert!(broken.len() >= 3, "{} pieces with broken weights", broken.len());
        assert!(splines.len() >= 3, "{} splines", splines.len());
        let mut from = 0.0;
        for spline in &splines {
            let nurbs = spline.2.as_ref().unwrap();
            assert!(spline.0.len() <= cap);
            let (lo, hi) = (nurbs.knots[3], nurbs.knots[nurbs.knots.len() - 4]);
            assert!((lo - from).abs() < 1e-12, "pieces follow on: {lo} after {from}");
            from = hi;
            for s in 0..=20 {
                let t = f64::from(s) / 20.0;
                let want = solidcraft_sketch::spline_point(&all, true, 3, lo + (hi - lo) * t);
                assert!(at(spline, t).dist(want) < 1e-9, "{:?} vs {want:?}", at(spline, t));
            }
        }
        assert!((from - 1.0).abs() < 1e-12, "the last piece ends at the end: {from}");
    }

    /// #10875 (rational): a circle written as 300 rational quadratic arcs (601 control points, inner knots
    /// doubled) is past the point cap: it comes in as pieces that keep their weights and stay on the circle.
    #[test]
    fn a_rational_spline_past_the_point_cap_stays_on_its_circle() {
        let (arcs, r) = (300usize, 20.0f64);
        let th = std::f64::consts::TAU / arcs as f64;
        let mut ctrl: Vec<(f64, f64)> = Vec::new();
        let mut weights: Vec<f64> = Vec::new();
        for k in 0..arcs {
            let (a, m) = (th * k as f64, th * (k as f64 + 0.5));
            let rm = r / (th / 2.0).det_cos();
            ctrl.push((r * a.det_cos(), r * a.det_sin()));
            weights.push(1.0);
            ctrl.push((rm * m.det_cos(), rm * m.det_sin()));
            weights.push((th / 2.0).det_cos());
        }
        ctrl.push((r, 0.0));
        weights.push(1.0);
        let mut knots = vec![0.0; 3];
        for i in 1..arcs {
            knots.extend([i as f64; 2]);
        }
        knots.extend([arcs as f64; 3]);
        let entity = spline_dxf(8, 2, &ctrl, &knots, &weights);
        let splines = imported_splines(&entity);
        assert!(splines.len() >= 2, "{} splines", splines.len());
        for spline in &splines {
            assert!(spline.0.len() <= solidcraft_sketch::MAX_SPLINE_POINTS && spline.2.is_some());
            for s in 0..=50 {
                let q = at(spline, f64::from(s) / 50.0);
                assert!((q.len() - r).abs() < 1e-9, "{q:?} is {} from the circle", (q.len() - r).abs());
            }
        }
    }

    /// The sketch limit is process-wide: the tests that depend on it take turns.
    static SKETCH_LIMIT: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// A cubic SPLINE of `pieces` straight Bezier pieces along a wavy line (3 * pieces + 1 control
    /// points, inner knots tripled).
    fn bezier_chain(pieces: usize) -> String {
        let at = |i: usize| (i as f64 * 0.5, f64::from((i % 7) as u32) * 0.3);
        let mut ctrl = vec![at(0)];
        for i in 0..pieces {
            let (a, b) = (at(i), at(i + 1));
            ctrl.extend([(a.0 + (b.0 - a.0) / 3.0, a.1 + (b.1 - a.1) / 3.0), (a.0 + (b.0 - a.0) * 2.0 / 3.0, a.1 + (b.1 - a.1) * 2.0 / 3.0), b]);
        }
        let mut knots = vec![0.0; 4];
        for i in 1..pieces {
            knots.extend([i as f64; 3]);
        }
        knots.extend([pieces as f64; 4]);
        spline_dxf(8, 3, &ctrl, &knots, &[])
    }

    fn insert_text(entity: &str, group: bool) -> crate::Result<(serde_json::Value, Vec<usize>)> {
        insert_counting(entity, group).map(|(r, sizes, _)| (r, sizes))
    }

    /// As [`insert_text`], also giving how many points the sketch holds afterwards.
    fn insert_counting(entity: &str, group: bool) -> crate::Result<(serde_json::Value, Vec<usize>, usize)> {
        let mut s = Session::default();
        let dxf = format!("0\nSECTION\n2\nENTITIES\n{entity}0\nENDSEC\n0\nEOF\n");
        let r = s.execute("sketch.insert_dxf", &json!({"text": dxf, "group": group}))?;
        let sk = s.model.state().sketch(r["sketch"].as_u64().unwrap()).unwrap().clone();
        let sizes = sk
            .sketch
            .curves
            .iter()
            .filter_map(|c| match &c.kind {
                solidcraft_sketch::CurveKind::Spline { pts, .. } => Some(pts.len()),
                _ => None,
            })
            .collect();
        Ok((r, sizes, sk.sketch.points.len()))
    }

    /// #10875: a drawing whose split splines would pass the sketch's size limit is not refused (main
    /// imports it): its long SPLINEs come in thinned to the point cap, as before, and the reply says so.
    #[test]
    fn splines_that_kept_whole_pass_the_sketch_limit_come_in_thinned_as_before() {
        let _turn = SKETCH_LIMIT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // 6,667 pieces: 20,002 control points, two past the default limit of 20,000.
        let (reply, sizes) = insert_text(&bezier_chain(6667), false).unwrap();
        assert_eq!(sizes, vec![solidcraft_sketch::MAX_SPLINE_POINTS], "{reply}");
        let warnings = reply["warnings"].to_string();
        assert!(warnings.contains("thinned to 500"), "{warnings}");
        // The reason the whole import failed is in the warning, not hidden behind a general sentence.
        assert!(warnings.contains("sketch is too large"), "{warnings}");
    }

    /// #10875: a drawing that fits the sketch with its splines whole keeps their full shape, with no warning.
    #[test]
    fn splines_that_fit_the_sketch_limit_keep_their_full_shape() {
        let _turn = SKETCH_LIMIT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // 6,333 pieces: 19,000 control points, comfortably inside 20,000.
        let (reply, sizes) = insert_text(&bezier_chain(6333), false).unwrap();
        assert!(sizes.len() >= 38 && sizes.iter().all(|n| *n <= solidcraft_sketch::MAX_SPLINE_POINTS), "{} splines", sizes.len());
        assert!(sizes.iter().sum::<usize>() >= 19_000, "{} points", sizes.iter().sum::<usize>());
        assert!(reply.get("warnings").is_none(), "{reply}");
    }

    /// #10875: whatever main imports, the head imports, with or without Insert as group. A chain of 19,990
    /// control points plus `m` loose points is 19,990 + `m` sketch points kept whole; main's thinned
    /// import of it is about 500 + `m`, which always fits. Around the limit (20,000 points) the
    /// drawing must therefore always come in: whole when the sketch has room for it (and for a group's two
    /// axis points), otherwise thinned with a warning.
    #[test]
    fn the_drawing_comes_in_around_the_sketch_limit_whatever_main_imports() {
        let _turn = SKETCH_LIMIT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let limit = solidcraft_sketch::limits::max_points();
        let loose = |m: usize| -> String { (0..m).map(|i| format!("0\nPOINT\n10\n{}\n20\n-50\n", 1000 + i * 10)).collect() };
        // The points the sketch holds with no loose point: its own and the chain's.
        let (_, _, held) = insert_counting(&format!("{}{}", bezier_chain(6663), loose(6)), false).unwrap();
        let base = held - 6;
        assert!((19_990..limit).contains(&base), "{base} points");
        for group in [false, true] {
            for m in 6..=11usize {
                let (reply, sizes, _) = insert_counting(&format!("{}{}", bezier_chain(6663), loose(m)), group)
                    .unwrap_or_else(|e| panic!("group {group}, {m} points: refused: {e}"));
                let whole_fits = base + m + if group { 2 } else { 0 } <= limit;
                let warned = reply.get("warnings").is_some_and(|w| w.to_string().contains("thinned to 500"));
                assert_eq!(!warned, whole_fits, "group {group}, {m} points: {reply}");
                // Room for the points but not for a group's axis: the warning says that, not that the sketch is full.
                if group && !whole_fits && base + m <= limit {
                    assert!(reply["warnings"].to_string().contains("no room for a group's axis"), "{m} points: {reply}");
                }
                assert_eq!(sizes.len() == 1, !whole_fits, "group {group}, {m} points: {} splines", sizes.len());
                assert_eq!(reply["group"].is_object(), group, "group {group}, {m} points");
            }
        }
    }

    /// #32879: a sketch with room for one more curve takes a long spline thinned to one, with the
    /// warning; it does not keep the first of its pieces and drop the others. With no room at all the
    /// insert is refused and the sketch stays as it was.
    #[test]
    fn a_long_spline_into_a_nearly_full_sketch_comes_in_whole_or_not_at_all() {
        let _turn = SKETCH_LIMIT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let ctrl: Vec<(f64, f64)> = (0..1200).map(|i| (f64::from(i), f64::from(i % 7) * 3.0)).collect();
        let dxf = format!("0\nSECTION\n2\nENTITIES\n{}0\nENDSEC\n0\nEOF\n", spline_dxf(8, 3, &ctrl, &[], &[]));
        for room in [0usize, 1, 2, 3] {
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
            let id = s.active_sketch.unwrap();
            let full = solidcraft_sketch::limits::max_curves();
            {
                let sk = s.doc_mut().sketch_mut(id).unwrap();
                let c = sk.add_point(Vec2::new(-50.0, -50.0), None).unwrap();
                let mut batch = sk.batch();
                while batch.sketch().curves.len() + room < full {
                    batch.add_curve(solidcraft_sketch::CurveKind::Circle { c, r: 1.0 }, None).unwrap();
                }
            }
            let before = super::sketch_store::read(&s.doc, id).unwrap().points.len();
            let r = s.execute("sketch.insert_dxf", &json!({"text": dxf}));
            let sk = super::sketch_store::read(&s.doc, id).unwrap();
            let splines: Vec<usize> = sk
                .curves
                .iter()
                .filter_map(|c| if let solidcraft_sketch::CurveKind::Spline { pts, .. } = &c.kind { Some(pts.len()) } else { None })
                .collect();
            if room == 0 {
                let e = r.unwrap_err().to_string();
                assert!(e.contains("sketch is too large"), "{e}");
                assert_eq!((splines.len(), sk.points.len()), (0, before), "nothing is left of a refused insert");
                continue;
            }
            let reply = r.unwrap();
            let warned = reply.get("warnings").is_some_and(|w| w.to_string().contains("thinned to 500"));
            if room < 3 {
                assert!(warned, "room for {room}: {reply}");
                assert_eq!(splines, vec![solidcraft_sketch::MAX_SPLINE_POINTS], "room for {room}: one spline over the whole drawing");
            } else {
                assert!(!warned && splines.len() == 3, "room for {room}: {} splines, {reply}", splines.len());
            }
        }
    }

    /// #32879: a long spline with evenly spaced knots and fit points is drawn through its fit points,
    /// as a short one is. Knots that never rise are no knots: without fit points the spline is the
    /// evenly spaced one, split, not thinned.
    #[test]
    fn a_long_spline_with_fit_points_uses_them_and_flat_knots_count_as_none() {
        let n = 601usize;
        let ctrl: Vec<(f64, f64)> = (0..n).map(|i| (i as f64, f64::from((i % 5) as u32))).collect();
        let mut even = vec![0.0; 4];
        even.extend((1..n - 3).map(|i| i as f64));
        even.extend([(n - 3) as f64; 4]);
        let fit = "11\n0\n21\n0\n11\n300\n21\n40\n11\n600\n21\n0\n";
        for knots in [&even[..], &[], &[0.0; 605]] {
            let entity = format!("{}{fit}", spline_dxf(8, 3, &ctrl, knots, &[]));
            let mut s = Session::default();
            s.execute("sketch.insert_dxf", &json!({"text": format!("0\nSECTION\n2\nENTITIES\n{entity}0\nENDSEC\n0\nEOF\n")})).unwrap();
            let sk = super::sketch_store::read(&s.doc, s.active_sketch.unwrap()).unwrap();
            let drawn: Vec<(usize, bool)> = sk
                .curves
                .iter()
                .filter_map(
                    |c| if let solidcraft_sketch::CurveKind::Spline { pts, control, .. } = &c.kind { Some((pts.len(), *control)) } else { None },
                )
                .collect();
            assert_eq!(drawn, vec![(3, false)], "{} knots, the first {:?}: through its 3 fit points", knots.len(), knots.get(4));
        }
        let flat = imported_splines(&spline_dxf(8, 3, &ctrl, &[0.0; 605], &[]));
        assert!(flat.len() >= 2 && flat.iter().all(|sp| sp.2.is_some()), "{} splines", flat.len());
        assert_eq!(flat.len(), imported_splines(&spline_dxf(8, 3, &ctrl, &[], &[])).len());
    }

    /// #32879: an INSERT array of a block with a long spline can pass the reader's work limit with
    /// the spline kept whole and not with it thinned: it is read thinned, with the warning. `zero`
    /// spacing puts every copy on the same points, so the sketch takes them.
    #[test]
    fn a_drawing_only_readable_thinned_is_read_thinned() {
        let _turn = SKETCH_LIMIT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // A long spline in few copies: past the reader's limit whole, and little to draw once thinned.
        let ctrl: Vec<(f64, f64)> = (0..12_000).map(|i| (f64::from(i), f64::from(i % 7) * 3.0)).collect();
        let dxf = format!(
            "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nB\n10\n0\n20\n0\n{}0\nENDBLK\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nINSERT\n2\nB\n10\n0\n20\n0\n70\n200\n71\n1\n44\n0\n45\n0\n0\nENDSEC\n0\nEOF\n",
            spline_dxf(8, 3, &ctrl, &[], &[])
        );
        assert!(solidcraft_io::read_dxf(&dxf).is_err() && solidcraft_io::read_dxf_thinned(&dxf).is_ok(), "the case this test is about");
        let mut s = Session::default();
        let reply = s.execute("sketch.insert_dxf", &json!({"text": dxf})).unwrap();
        let warnings = reply["warnings"].to_string();
        assert!(warnings.contains("could not be read") && warnings.contains("thinned to 500"), "{warnings}");
        assert!(s.execute("sketch.drawing_bounds", &json!({"text": dxf, "format": "dxf"})).is_ok());
    }

    /// #10875: valid knots with weights that are wrong (the wrong count, a zero, a negative one) are no
    /// curve: the SPLINE comes in thinned as before, with no error.
    #[test]
    fn valid_knots_with_broken_weights_come_in_thinned() {
        let n = 601usize;
        let ctrl: Vec<(f64, f64)> = (0..n).map(|i| (i as f64, f64::from((i % 5) as u32))).collect();
        let mut knots = vec![0.0; 4];
        knots.extend((1..n - 3).map(|i| i as f64));
        knots.extend([(n - 3) as f64; 4]);
        let good: Vec<f64> = vec![1.0; n];
        let mut zero = good.clone();
        zero[17] = 0.0;
        let mut negative = good.clone();
        negative[n - 1] = -2.0;
        for weights in [vec![1.0; n - 1], zero, negative, vec![1.0; n + 3]] {
            let splines = imported_splines(&spline_dxf(8, 3, &ctrl, &knots, &weights));
            assert_eq!(splines.len(), 1, "{} weights", weights.len());
            assert!(splines[0].0.len() <= solidcraft_sketch::MAX_SPLINE_POINTS && splines[0].2.is_none());
        }
        // The same SPLINE with sound weights is split on its own knots.
        let splines = imported_splines(&spline_dxf(8, 3, &ctrl, &knots, &good));
        assert!(splines.len() >= 2 && splines.iter().all(|sp| sp.2.is_some()), "{} splines", splines.len());
    }

    /// #10874: a drawing with more entities than a sketch can hold is refused with the point
    /// cap and that scale alone does not help (a floorplan SVG often hits this).
    #[test]
    fn a_drawing_with_too_many_entities_names_the_sketch_cap() {
        let _turn = SKETCH_LIMIT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let n = solidcraft_sketch::MAX_POINTS + 1;
        let mut dxf = String::from("0\nSECTION\n2\nENTITIES\n");
        for i in 0..n {
            dxf.push_str(&format!("0\nLINE\n10\n{i}\n20\n0\n11\n{}\n21\n1\n", i + 1));
        }
        dxf.push_str("0\nENDSEC\n0\nEOF\n");
        let mut s = Session::default();
        let e = s.execute("sketch.insert_dxf", &json!({"text": dxf})).unwrap_err().to_string();
        assert!(e.contains("20000") && e.contains("scale") && e.contains("Largest sketch"), "{e}");
        assert!(s.active_sketch.is_none(), "a refused insert leaves no empty sketch behind");
    }

    /// #10874: with Preferences › Sketch › Largest sketch raised, a drawing past the default
    /// limit goes into one sketch; back at the default it is refused again.
    #[test]
    fn a_raised_sketch_limit_takes_a_denser_drawing() {
        use solidcraft_sketch::limits;
        let _turn = SKETCH_LIMIT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let n = limits::DEFAULT_POINTS + 1;
        let mut dxf = String::from("0\nSECTION\n2\nENTITIES\n");
        for i in 0..n {
            dxf.push_str(&format!("0\nPOINT\n10\n{}\n20\n{}\n", i % 200, i / 200));
        }
        dxf.push_str("0\nENDSEC\n0\nEOF\n");
        let mut s = Session::default();
        limits::set_max_points(limits::DEFAULT_POINTS + 1000).unwrap();
        let raised = s.execute("sketch.insert_dxf", &json!({"text": dxf}));
        limits::set_max_points(limits::DEFAULT_POINTS).unwrap();
        raised.unwrap();
        let id = s.active_sketch.unwrap();
        assert!(super::sketch_store::read(&s.doc, id).unwrap().points.len() > limits::DEFAULT_POINTS, "every point went in");
        s.execute("sketch.finish", &json!({})).unwrap();
        let e = s.execute("sketch.insert_dxf", &json!({"text": dxf})).unwrap_err().to_string();
        assert!(e.contains("at most 20000"), "{e}");
    }

    /// #28869: an insert's texts go into one copy of the design and the sketch.
    mod texts_on_one_copy {
        use super::*;
        use crate::cmd::{sketch::design_copies, sketch_project, sketch_store};
        use solidcraft_sketch::{CurveKind, LinkKind, LinkSource};

        /// The text loop before #28869: each text linked on its own copy of the design and the
        /// sketch, kept before the next.
        fn one_copy_each(s: &mut Session, id: u64, texts: Vec<Geom2>, angle: f64) -> usize {
            let mut n = 0;
            for t in texts {
                let Geom2::Text { text, at, height, angle: own } = t else { continue };
                design_copies::record();
                let mut doc = (*s.doc).clone();
                let mut sk = sketch_store::read(&doc, id).unwrap().clone();
                let source = LinkSource::Text {
                    text,
                    at,
                    height,
                    angle: own + angle,
                    font: None,
                    color: None,
                    style: Default::default(),
                    exprs: Default::default(),
                };
                if sketch_project::add_link(s, &doc, id, &mut sk, LinkKind::Text, source, None).is_ok() {
                    sketch_store::write(&mut doc, id, sk).unwrap();
                    *s.doc_mut() = doc;
                    n += 1;
                }
            }
            n
        }

        /// A sketch with a rectangle, then (given `room`) circles until it has room for only
        /// `room` more curves.
        fn sketch_with_room(room: Option<usize>) -> (Session, u64) {
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
            s.execute("sketch.insert_dxf", &json!({"text": RECT_DXF})).unwrap();
            let id = s.active_sketch.unwrap();
            if let Some(room) = room {
                let sk = s.doc_mut().sketch_mut(id).unwrap();
                let c = sk.add_point(Vec2::new(-50.0, -50.0), None).unwrap();
                let mut batch = sk.batch();
                while batch.sketch().curves.len() + room < solidcraft_sketch::limits::max_curves() {
                    batch.add_curve(CurveKind::Circle { c, r: 1.0 }, None).unwrap();
                }
            }
            (s, id)
        }

        /// The same count, ids and sketch as one copy a text gave, with texts skipped before
        /// anything is made (no height, nothing to draw, not finite) and, once the sketch has no
        /// room for their curves, partway; the design is copied once instead of once a text.
        #[test]
        fn texts_go_into_one_copy_as_they_went_one_copy_each() {
            let _turn = SKETCH_LIMIT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let text = |t: &str, x: f64, height: f64| Geom2::Text { text: t.into(), at: Vec2::new(x, 40.0), height, angle: 0.3 };
            let mut texts = vec![text("Ab", 0.0, 5.0), text("", 10.0, 5.0), text("C", 20.0, 0.0), text("D", f64::NAN, 5.0), text("e9", 30.0, 4.0)];
            texts.extend((0..8).map(|i| text("WM", 40.0 + 12.0 * f64::from(i), 5.0)));
            for room in [None, Some(60)] {
                let ((mut one, id), (mut each, _)) = (sketch_with_room(room), sketch_with_room(room));
                design_copies::take();
                let n = super::super::add_texts(&mut one, id, texts.clone(), 0.5).unwrap();
                let copies = design_copies::take();
                let n_each = one_copy_each(&mut each, id, texts.clone(), 0.5);
                assert_eq!((n, copies), (n_each, 1), "room {room:?}");
                assert_eq!(design_copies::take(), texts.len(), "room {room:?}");
                assert_eq!(sketch_store::read(&one.doc, id).unwrap(), sketch_store::read(&each.doc, id).unwrap(), "room {room:?}");
                match room {
                    None => assert_eq!(n, texts.len() - 3),
                    Some(_) => assert!(n > 0 && n < texts.len() - 3, "{n} texts had room"),
                }
            }
        }
    }

    /// A dense outline is simplified by the distance asked: the curves kept follow the drawing
    /// within it, no removed vertex lying further away.
    #[test]
    fn simplify_follows_a_dense_outline_within_its_distance() {
        let n = 2000;
        let mut path = String::from("M 20 0");
        // The file's own coordinates, and where they land: the root maps the viewBox "-20 0 40 20"
        // to 40 x 20 mm with the y axis turned over.
        let mut original = vec![Vec2::new(40.0, 0.0)];
        for k in 1..=n {
            let a = std::f64::consts::PI * k as f64 / n as f64;
            let p = Vec2::new(20.0 * a.det_cos(), 20.0 * a.det_sin());
            path.push_str(&format!(" L {:.6} {:.6}", p.x, p.y));
            original.push(Vec2::new(p.x + 20.0, -p.y));
        }
        let svg =
            format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40mm\" height=\"20mm\" viewBox=\"-20 0 40 20\"><path d=\"{path}\"/></svg>");
        let mut s = Session::default();
        let r = s.execute("sketch.insert_svg", &json!({"text": svg, "simplify": 0.05})).unwrap();
        let curves = r["curves"].as_u64().unwrap() as usize;
        assert!(curves > 1 && curves < n / 4, "most of the dense half circle's edges go: {curves} of {n}");
        let id = s.active_sketch.unwrap();
        let sk = super::sketch_store::read(&s.doc, id).unwrap();
        let lines: Vec<(Vec2, Vec2)> = (0..sk.curves.len())
            .filter_map(|i| match sk.shape(i)? {
                solidcraft_sketch::Shape::Line { a, b } => Some((a, b)),
                _ => None,
            })
            .collect();
        let worst = original
            .iter()
            .map(|p| lines.iter().map(|(a, b)| super::point_segment_distance(*p, *a, *b)).fold(f64::INFINITY, f64::min))
            .fold(0.0_f64, f64::max);
        assert!(worst <= 0.05 + 1e-9, "no point of the drawing is further than 0.05 mm from the curves kept: {worst}");
    }

    /// A Simplify distance past a hundredth of the drawing is brought down to it, in the file's
    /// own units however the drawing is scaled: 100 mm on a 40 mm drawing simplifies exactly as
    /// 0.4 mm does.
    #[test]
    fn simplify_never_takes_more_than_a_hundredth_of_the_drawing() {
        let n = 400;
        let mut path = String::from("M 20 0");
        for k in 1..=n {
            let a = std::f64::consts::PI * k as f64 / n as f64;
            path.push_str(&format!(" L {:.5} {:.5}", 20.0 * a.det_cos(), 20.0 * a.det_sin()));
        }
        let svg =
            format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40mm\" height=\"20mm\" viewBox=\"-20 0 40 20\"><path d=\"{path}\"/></svg>");
        let curves = |simplify: f64| {
            let mut s = Session::default();
            s.execute("sketch.insert_svg", &json!({"text": svg, "simplify": simplify})).unwrap()["curves"].as_u64().unwrap()
        };
        // 1% of the 40 mm span, and the same at any size factor: the window's preview imports at
        // scale 1 and the confirmed command at the window's scale, and both must keep the same
        // edges.
        let at_clamp = curves(0.4);
        assert_eq!(curves(100.0), at_clamp, "a distance past the clamp is the clamp");
        assert_eq!(curves(500.0), at_clamp, "a distance past the command's own clamp is the clamp");
        assert!(at_clamp > 1, "most of the outline still comes in: {at_clamp}");
    }

    /// A drawing the sketch takes as drawn needs no Simplify distance; a dense one gets the
    /// smallest distance at which the insert fits, and nothing below it does; more circles than a
    /// sketch takes, which Simplify leaves as drawn, get none.
    #[test]
    fn bounds_fit_finds_the_smallest_distance_that_fits() {
        let mut s = Session::default();
        // As drawn: a rectangle.
        let square = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><rect width="10" height="10"/></svg>"#;
        let b = s.execute("sketch.drawing_bounds", &json!({"text": square, "fit": true})).unwrap();
        assert_eq!(b["auto_simplify"], json!(0.0), "{b}");
        // A dense half circle: at the auto distance the insert fits, below it the sketch refuses.
        let n = 40_000;
        let mut path = String::from("M 10 0");
        for k in 1..=n {
            let a = std::f64::consts::PI * k as f64 / n as f64;
            path.push_str(&format!(" L {:.6} {:.6}", 10.0 * a.det_cos(), 10.0 * a.det_sin()));
        }
        let dense =
            format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20mm\" height=\"10mm\" viewBox=\"-10 0 20 10\"><path d=\"{path}\"/></svg>");
        let b = s.execute("sketch.drawing_bounds", &json!({"text": dense, "fit": true})).unwrap();
        let auto = b["auto_simplify"].as_f64().unwrap_or_else(|| panic!("a distance fits: {b}"));
        assert!(auto > 0.0 && auto <= super::MAX_SIMPLIFY_MM && (auto * 100.0).fract().abs() < 1e-9, "on the 0.01 grid: {auto}");
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let fit = s.execute("sketch.insert_svg", &json!({"text": dense, "simplify": auto}));
        assert!(fit.unwrap()["curves"].as_u64().unwrap() > 0, "the auto distance fits");
        let mut below = Session::default();
        below.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let too_dense = below.execute("sketch.insert_svg", &json!({"text": dense, "simplify": (auto - 0.02).max(0.0)}));
        assert!(too_dense.is_err(), "nothing below it fits: {too_dense:?}");
        // Circles stay as drawn, so no distance fits more of them than a sketch takes.
        let mut circles = String::new();
        for k in 0..25_000 {
            circles.push_str(&format!("<circle cx=\"{:.3}\" cy=\"{:.3}\" r=\"0.1\"/>", (k % 100) as f64 * 0.2, (k / 100) as f64 * 0.2));
        }
        let many = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20mm\" height=\"10mm\" viewBox=\"0 0 20 10\">{circles}</svg>");
        let b = s.execute("sketch.drawing_bounds", &json!({"text": many, "fit": true})).unwrap();
        assert!(b.get("auto_simplify").is_none(), "no distance fits circles that stay as drawn: {b}");
    }

    /// `simplify` is measured on the drawing as drawn, so the window's preview (imported at
    /// scale 1) and the confirmed command (at the window's scale) keep the same edges: the
    /// confirmed geometry is exactly the preview scaled by that factor.
    #[test]
    fn simplify_keeps_the_same_edges_at_any_scale() {
        let n = 1000;
        let mut path = String::from("M 20 0");
        for k in 1..=n {
            let a = std::f64::consts::PI * k as f64 / n as f64;
            path.push_str(&format!(" L {:.6} {:.6}", 20.0 * a.det_cos(), 20.0 * a.det_sin()));
        }
        let svg =
            format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40mm\" height=\"20mm\" viewBox=\"-20 0 40 20\"><path d=\"{path}\"/></svg>");
        // The kept outline at `scale`: how many curves, its box, and the first line's start point.
        let kept = |scale: f64| {
            let mut s = Session::default();
            let r = s.execute("sketch.insert_svg", &json!({"text": svg, "simplify": 0.05, "scale": scale})).unwrap();
            let id = s.active_sketch.unwrap();
            let sk = super::sketch_store::read(&s.doc, id).unwrap();
            let (mut lo, mut hi, mut first) = (Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN), None);
            for i in 0..sk.curves.len() {
                if let Some(solidcraft_sketch::Shape::Line { a, b }) = sk.shape(i) {
                    for q in [a, b] {
                        lo = Vec2::new(lo.x.min(q.x), lo.y.min(q.y));
                        hi = Vec2::new(hi.x.max(q.x), hi.y.max(q.y));
                        first.get_or_insert(q);
                    }
                }
            }
            (r["curves"].as_u64().unwrap(), lo, hi, first.unwrap_or_default())
        };
        let (one, lo1, hi1, start1) = kept(1.0);
        let (two, lo2, hi2, start2) = kept(2.0);
        assert!(one > 1, "the dense half circle keeps some edges: {one}");
        assert_eq!(one, two, "the same edges are kept at twice the size");
        let close = |a: Vec2, b: Vec2| (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9;
        assert!(close(start2, start1 * 2.0), "the same first point, scaled: {start1:?} vs {start2:?}");
        assert!(close(lo2, lo1 * 2.0) && close(hi2, hi1 * 2.0), "the kept outline is twice the size: {lo1:?}..{hi1:?} vs {lo2:?}..{hi2:?}");
    }

    /// An SVG with far more edges than the largest sketch takes is refused with its count and
    /// what reduces it; the same drawing at a Simplify distance goes in, with few enough curves.
    #[test]
    fn simplify_takes_a_drawing_past_the_sketch_limit() {
        let _turn = SKETCH_LIMIT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let n = 60_000;
        let mut path = String::from("M 20 0");
        for k in 1..=n {
            let a = std::f64::consts::TAU * k as f64 / n as f64;
            path.push_str(&format!(" L {:.6} {:.6}", 20.0 * a.det_cos(), 20.0 * a.det_sin()));
        }
        let svg =
            format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40mm\" height=\"40mm\" viewBox=\"-20 -20 40 40\"><path d=\"{path}\"/></svg>");
        let mut s = Session::default();
        let refused = s.execute("sketch.insert_svg", &json!({"text": svg})).unwrap_err().to_string();
        assert!(refused.contains(&format!("{n} curves")) && refused.contains("simplify"), "{refused}");
        assert!(refused.contains("at most 20000") && refused.contains("Largest sketch") && refused.contains("scale"), "{refused}");
        let r = s.execute("sketch.insert_svg", &json!({"text": svg, "simplify": 0.05})).unwrap();
        let curves = r["curves"].as_u64().unwrap();
        assert!(curves > 0 && curves <= 20_000, "the closed outline comes in with {curves} curves");
    }

    /// Simplifying moves lines only: an arc, a circle or a spline is drawn as it was, and lines
    /// meeting it are not followed through it.
    #[test]
    fn simplify_leaves_arcs_circles_and_splines_as_drawn() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="20mm" viewBox="0 0 40 20">
            <path d="M 0 10 L 5 10 L 5.01 10 L 10 10"/>
            <path d="M 10 10 A 5 5 0 0 1 20 10"/>
            <circle cx="30" cy="10" r="4"/>
        </svg>"#;
        let mut s = Session::default();
        let r = s.execute("sketch.insert_svg", &json!({"text": svg, "simplify": 0.05})).unwrap();
        assert_eq!(r["curves"], 3, "one line, one arc and one circle: {r}");
        let kinds = s.execute("sketch.inspect", &json!({})).unwrap();
        let types: Vec<&str> = kinds["curves"].as_array().unwrap().iter().filter_map(|c| c["type"].as_str()).collect();
        assert_eq!(types.iter().filter(|t| **t == "line").count(), 1, "{types:?}");
        assert_eq!(types.iter().filter(|t| **t == "arc").count(), 1, "{types:?}");
        assert_eq!(types.iter().filter(|t| **t == "circle").count(), 1, "{types:?}");
    }

    /// The simplifier keeps runs of lines that meet end to end within the tolerance asked, and
    /// leaves every other entity where it is.
    #[test]
    fn straight_runs_become_one_line_and_gaps_end_a_run() {
        let line = |a: (f64, f64), b: (f64, f64)| Geom2::Line(Vec2::new(a.0, a.1), Vec2::new(b.0, b.1));
        // Three lines along one straight run: one line from its first end to its last.
        let (geom, complete) =
            super::simplify_lines(&[line((0.0, 0.0), (1.0, 0.0)), line((1.0, 0.0), (2.0, 0.0)), line((2.0, 0.0), (3.0, 0.0))], 0.01, 1e-9);
        assert!(complete, "a run of three lines is no work at all");
        assert_eq!(geom, [line((0.0, 0.0), (3.0, 0.0))]);
        // A gap ends the run: two lines that do not meet stay two.
        let gap = [line((0.0, 0.0), (1.0, 0.0)), line((2.0, 0.0), (3.0, 0.0))];
        assert_eq!(super::simplify_lines(&gap, 0.01, 1e-9).0, gap);
        // Other geometry stays, and the lines before and after it are runs of their own.
        let arc = Geom2::Arc { c: Vec2::new(5.0, 0.0), a: Vec2::new(4.0, 0.0), b: Vec2::new(6.0, 0.0) };
        let mixed = [line((0.0, 0.0), (1.0, 0.0)), line((1.0, 0.0), (2.0, 0.0)), arc.clone()];
        assert_eq!(super::simplify_lines(&mixed, 0.01, 1e-9).0, [line((0.0, 0.0), (2.0, 0.0)), arc]);
    }

    /// Douglas-Peucker drops a zigzag's middle only where the tolerance reaches past it, and
    /// always keeps the run's ends.
    #[test]
    fn douglas_peucker_keeps_the_ends_and_what_the_tolerance_cannot_reach() {
        let points = [Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.1), Vec2::new(2.0, 0.0), Vec2::new(3.0, 0.1), Vec2::new(4.0, 0.0)];
        let (kept, complete) = super::douglas_peucker(&points, 0.05);
        assert!(complete);
        assert_eq!(kept, points, "the zigzag is further than 0.05 mm from its chords");
        let (kept, complete) = super::douglas_peucker(&points, 0.2);
        assert!(complete);
        assert_eq!(kept, [points[0], points[4]], "within 0.2 mm the ends are the whole line");
        let (kept, _) = super::douglas_peucker(&points[..2], 0.2);
        assert_eq!(kept, &points[..2], "a two-point run keeps both ends");
    }

    /// #9641: an SVG with nothing SolidCraft can draw (here only an embedded picture) is refused
    /// with a message naming the file and saying why, not "invalid parameters … no geometry"; a
    /// UTF-16 SVG file inserts.
    #[test]
    fn an_svg_with_nothing_to_import_says_why() {
        let dir = std::env::temp_dir().join(format!("solidcraft-9641-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let picture = dir.join("logo.svg");
        std::fs::write(
            &picture,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><image width="64" height="64" href="data:image/png;base64,iVBORw0KGgo="/></svg>"#,
        )
        .unwrap();
        let mut s = Session::default();
        for cmd in ["sketch.insert_svg", "sketch.drawing_bounds"] {
            let e = s.execute(cmd, &json!({"path": picture.to_string_lossy(), "align": "center"})).unwrap_err().to_string();
            assert!(e.starts_with("logo.svg: ") && e.contains("embedded picture") && !e.contains("invalid parameters"), "{cmd}: {e}");
        }
        assert!(s.active_sketch.is_none(), "a refused insert leaves no empty sketch behind");
        let square = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><rect width="10" height="10"/></svg>"#;
        let utf16 = dir.join("square.svg");
        std::fs::write(&utf16, [0xFF, 0xFE].into_iter().chain(square.encode_utf16().flat_map(u16::to_le_bytes)).collect::<Vec<u8>>()).unwrap();
        let r = s.execute("sketch.insert_svg", &json!({"path": utf16.to_string_lossy()})).unwrap();
        assert_eq!(r["curves"], 4, "{r}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A binary DXF file inserts like its ASCII twin: here one 10 mm line, written with the
    /// two-byte group codes of release 13 and later (DXF reference, "Binary DXF Files").
    #[test]
    fn a_binary_dxf_file_inserts_its_drawing() {
        let mut bytes = b"AutoCAD Binary DXF\r\n\x1a\0".to_vec();
        let text = |b: &mut Vec<u8>, code: i16, v: &str| {
            b.extend(code.to_le_bytes());
            b.extend(v.as_bytes());
            b.push(0);
        };
        let double = |b: &mut Vec<u8>, code: i16, v: f64| {
            b.extend(code.to_le_bytes());
            b.extend(v.to_le_bytes());
        };
        for (code, v) in [(0, "SECTION"), (2, "ENTITIES"), (0, "LINE"), (8, "0")] {
            text(&mut bytes, code, v);
        }
        for (code, v) in [(10, 0.0), (20, 0.0), (11, 10.0), (21, 0.0)] {
            double(&mut bytes, code, v);
        }
        for (code, v) in [(0, "ENDSEC"), (0, "EOF")] {
            text(&mut bytes, code, v);
        }
        let file = std::env::temp_dir().join(format!("solidcraft-binary-dxf-{}.dxf", std::process::id()));
        std::fs::write(&file, &bytes).unwrap();
        let mut s = Session::default();
        let r = s.execute("sketch.insert_dxf", &json!({"path": file.to_string_lossy()}));
        let _ = std::fs::remove_file(&file);
        assert_eq!(r.unwrap()["curves"], 1);
    }

    /// #8155: an elliptical arc of a DXF (as Fusion writes one) comes into the sketch as exact
    /// conics, and the drawing's size is the arc's own, not the box round the conics' apexes.
    #[test]
    fn an_elliptical_arc_comes_in_as_conics_at_its_own_size() {
        // Centre (0, 0), major radius 10 along X, minor 5, from -45° to 45°: one quarter turn,
        // whose apex is at x = 10 / cos 45° = 14.1, past the arc's end at x = 10.
        let dxf = format!(
            "0\nSECTION\n2\nENTITIES\n0\nELLIPSE\n10\n0\n20\n0\n11\n10\n21\n0\n40\n0.5\n41\n{}\n42\n{}\n0\nENDSEC\n0\nEOF\n",
            -std::f64::consts::FRAC_PI_4,
            std::f64::consts::FRAC_PI_4
        );
        let mut s = Session::default();
        let b = s.execute("sketch.drawing_bounds", &json!({"text": dxf, "format": "dxf"})).unwrap();
        let (w, h) = (b["width"].as_f64().unwrap(), b["height"].as_f64().unwrap());
        let half = std::f64::consts::FRAC_1_SQRT_2;
        assert!((w - 10.0 * (1.0 - half)).abs() < 1e-3 && (h - 10.0 * half).abs() < 1e-3, "{b}");
        let r = s.execute("sketch.insert_dxf", &json!({"text": dxf})).unwrap();
        assert_eq!(r["curves"], 1, "{r}");
        let st = s.model.state();
        let sk = &st.sketch(r["sketch"].as_u64().unwrap()).unwrap().sketch;
        assert!(matches!(sk.curves[0].kind, solidcraft_sketch::CurveKind::Conic { .. }), "{:?}", sk.curves[0].kind);
        // Every point the sketch draws it with lies on the ellipse.
        let worst = sk.polyline(0).iter().map(|p| ((p.x / 10.0).det_powi(2) + (p.y / 5.0).det_powi(2) - 1.0).abs()).fold(0.0, f64::max);
        assert!(worst < 1e-9, "{worst}");
    }

    /// A drawing's size is the size of its curves: a Bézier is not measured by the box round its control
    /// points, nor an ellipse by the square round its longer radius.
    #[test]
    fn a_curved_drawing_is_measured_by_its_curves_not_by_their_control_points() {
        let near = |got: f64, want: f64, what: &str| assert!((got - want).abs() < 0.05, "{what}: {got} vs {want}");
        // One cubic from (0, 0) to (100, 0) with both handles at height 100: the curve peaks at 75.
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="M0 0 C 0 100 100 100 100 0" fill="none"/></svg>"#;
        let b = Session::default().execute("sketch.drawing_bounds", &json!({"text": svg})).unwrap();
        near(b["width"].as_f64().unwrap(), 100.0, "bezier width");
        near(b["height"].as_f64().unwrap(), 75.0, "bezier height");
        // Sized to a height of 30, the curve is 30 high.
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.insert_svg", &json!({"text": svg, "height": 30})).unwrap();
        let (x0, y0, x1, y1) = span(&s);
        near(y1 - y0, 30.0, "bezier inserted at height 30");
        near(x1 - x0, 40.0, "bezier inserted at height 30, width");
        // A whole ellipse, 20 long and 4 wide.
        let dxf = "0\nSECTION\n2\nENTITIES\n0\nELLIPSE\n10\n0\n20\n0\n11\n10\n21\n0\n40\n0.2\n0\nENDSEC\n0\nEOF\n";
        let b = Session::default().execute("sketch.drawing_bounds", &json!({"text": dxf, "format": "dxf"})).unwrap();
        near(b["width"].as_f64().unwrap(), 20.0, "ellipse width");
        near(b["height"].as_f64().unwrap(), 4.0, "ellipse height");
    }

    /// A drawing whose curve starts far out (a DXF accepts the coordinate) is measured, not a panic
    /// in the sketch's welding: the curve is measured by its control points when the sketch takes
    /// no part of it, and by its drawn points where it does.
    #[test]
    fn a_curve_starting_very_far_out_is_measured_without_a_panic() {
        use super::bounds_of;
        for x in [-1e10, 1e10, -1e300] {
            let spline = Geom2::Spline {
                pts: vec![Vec2::new(x, 0.0), Vec2::new(0.0, 5.0), Vec2::new(5.0, 5.0), Vec2::new(10.0, 0.0)],
                control: true,
                degree: 3,
            };
            let (lo, hi) = bounds_of(std::slice::from_ref(&spline)).unwrap_or_else(|| panic!("no bounds for x = {x}"));
            assert!(lo.x <= hi.x && lo.y <= hi.y, "{lo:?} {hi:?}");
            assert!(hi.x - lo.x >= 10.0, "{lo:?} {hi:?}");
        }
    }

    /// Bounds count source geometry records, including text and edges collapsed by welding.
    #[test]
    fn dxf_block_ellipse_arcs_text_and_welded_lines_account_for_bounds() {
        // A quarter ellipse needs one exact conic; a whole ellipse stays an ellipse.
        // The isolated 0.00001 mm line collapses at the default 0.0001 mm weld tolerance.
        let dxf = format!(
            "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nPROFILE\n10\n0\n20\n0\n\
             0\nELLIPSE\n10\n0\n20\n0\n11\n10\n21\n0\n40\n0.5\n41\n0\n42\n{}\n\
             0\nELLIPSE\n10\n30\n20\n0\n11\n10\n21\n0\n40\n0.5\n41\n0\n42\n{}\n\
             0\nLINE\n10\n50\n20\n0\n11\n50.00001\n21\n0\n\
             0\nTEXT\n10\n60\n20\n0\n40\n2\n1\nNote\n\
             0\nENDBLK\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
             0\nINSERT\n2\nPROFILE\n10\n7\n20\n9\n0\nENDSEC\n0\nEOF\n",
            std::f64::consts::FRAC_PI_2,
            std::f64::consts::TAU,
        );
        let mut s = Session::default();
        let bounds = s.execute("sketch.drawing_bounds", &json!({"text": dxf, "format": "dxf"})).unwrap();
        assert_eq!(bounds["edges"], 4);
        let inserted = s.execute("sketch.insert_dxf", &json!({"text": dxf})).unwrap();
        assert_eq!(inserted["curves"], 2);
        assert_eq!(inserted["texts"], 1);
        let state = s.model.state();
        let sk = &state.sketch(inserted["sketch"].as_u64().unwrap()).unwrap().sketch;
        assert!(sk.curves.iter().any(|c| matches!(c.kind, solidcraft_sketch::CurveKind::Conic { .. })));
        assert!(sk.curves.iter().any(|c| matches!(c.kind, solidcraft_sketch::CurveKind::Ellipse { .. })));
    }

    const PLATE: &str =
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="10mm" viewBox="0 0 20 10"><rect x="0" y="0" width="20" height="10"/></svg>"#;

    fn span(s: &Session) -> (f64, f64, f64, f64) {
        let st = s.model.state();
        let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
        let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
        for p in (0..sk.curves.len()).flat_map(|i| sk.polyline(i)) {
            lo = (lo.0.min(p.x), lo.1.min(p.y));
            hi = (hi.0.max(p.x), hi.1.max(p.y));
        }
        (lo.0, lo.1, hi.0, hi.1)
    }

    fn inserted(params: serde_json::Value) -> (f64, f64, f64, f64) {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let mut p = json!({"text": PLATE});
        p.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
        s.execute("sketch.insert_svg", &p).unwrap();
        span(&s)
    }

    /// An SVG's pixels are read at 96 dpi unless `dpi` says otherwise (#20240): a file drawn at 72
    /// dpi comes in at the size it was drawn at. A length with its own unit keeps it, and a DXF has
    /// no pixels to read.
    #[test]
    fn an_svg_is_read_at_the_dpi_it_was_drawn_at() {
        let size = |svg: &str, params: serde_json::Value| {
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
            let mut p = json!({"text": svg});
            p.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
            s.execute("sketch.insert_svg", &p).unwrap();
            let b = span(&s);
            (b.2 - b.0, b.3 - b.1)
        };
        let near = |a: (f64, f64), e: (f64, f64)| assert!((a.0 - e.0).abs() < 1e-6 && (a.1 - e.1).abs() < 1e-6, "{a:?} vs {e:?}");
        let px = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 144 72"><rect x="0" y="0" width="72" height="36"/></svg>"#;
        near(size(px, json!({})), (72.0 * 25.4 / 96.0, 36.0 * 25.4 / 96.0));
        near(size(px, json!({"dpi": 96})), (72.0 * 25.4 / 96.0, 36.0 * 25.4 / 96.0));
        near(size(px, json!({"dpi": 72})), (25.4, 12.7));
        near(size(px, json!({"dpi": 72, "scale": 2})), (50.8, 25.4));
        near(size(px, json!({"dpi": 72, "width": 10})), (10.0, 5.0));
        // The sheet is read at the same dpi.
        near(size(px, json!({"dpi": 72, "size_from": "viewbox"})), (25.4, 12.7));
        // Measuring takes the same `dpi`, for the drawing and for its sheet.
        let b = Session::default().execute("sketch.drawing_bounds", &json!({"text": px, "dpi": 72})).unwrap();
        near((b["width"].as_f64().unwrap(), b["height"].as_f64().unwrap()), (25.4, 12.7));
        near((b["sheet"]["width"].as_f64().unwrap(), b["sheet"]["height"].as_f64().unwrap()), (50.8, 25.4));
        // A file with its own size in millimetres is not a matter of pixels.
        let mm =
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="50mm" viewBox="0 0 200 100"><rect width="200" height="100"/></svg>"#;
        near(size(mm, json!({"dpi": 72})), (100.0, 50.0));
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        for bad in [json!(0), json!(0.5), json!(20000), json!("72")] {
            let e = s.execute("sketch.insert_svg", &json!({"text": px, "dpi": bad})).unwrap_err().to_string();
            assert!(e.contains("dpi"), "{bad}: {e}");
        }
        let dxf = json!({"text": "0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n10\n21\n0\n0\nENDSEC\n0\nEOF\n", "dpi": 72});
        assert!(s.execute("sketch.insert_dxf", &dxf).unwrap_err().to_string().contains("DXF"));
    }

    /// A drawing can be given a size in millimetres (its aspect kept), turned about its origin and
    /// placed; the size of the file itself is read without inserting anything.
    #[test]
    fn an_inserted_drawing_takes_a_width_a_height_and_an_angle() {
        let mut s = Session::default();
        let b = s.execute("sketch.drawing_bounds", &json!({"text": PLATE, "format": "svg"})).unwrap();
        assert_eq!((b["width"].as_f64(), b["height"].as_f64()), (Some(20.0), Some(10.0)));
        let near = |a: (f64, f64, f64, f64), e: (f64, f64, f64, f64)| {
            assert!((a.0 - e.0).abs() < 1e-6 && (a.1 - e.1).abs() < 1e-6 && (a.2 - e.2).abs() < 1e-6 && (a.3 - e.3).abs() < 1e-6, "{a:?} vs {e:?}")
        };
        near(inserted(json!({"width": 40})), (0.0, -20.0, 40.0, 0.0));
        near(inserted(json!({"height": 5, "at": [3, 4]})), (3.0, -1.0, 13.0, 4.0));
        near(inserted(json!({"width": 40, "scale": 9})), (0.0, -20.0, 40.0, 0.0));
        // Turned 90 degrees about the origin, then placed.
        near(inserted(json!({"angle": 90, "at": [100, 0]})), (100.0, 0.0, 110.0, 20.0));
        // About its centre: the middle lands on `at` whatever the size and angle.
        near(inserted(json!({"align": "center", "at": [50, 50]})), (40.0, 45.0, 60.0, 55.0));
        near(inserted(json!({"align": "center", "at": [50, 50], "width": 40})), (30.0, 40.0, 70.0, 60.0));
        near(inserted(json!({"align": "center", "at": [50, 50], "angle": 90})), (45.0, 40.0, 55.0, 60.0));
        for bad in [json!({"width": 0}), json!({"height": -1}), json!({"angle": "x"}), json!({"align": "left"})] {
            s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
            let mut p = json!({"text": PLATE});
            p.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
            assert!(s.execute("sketch.insert_svg", &p).is_err(), "{bad}");
        }
        // An angle that a design file cannot hold as radians (1e9) was taken into the group's axis, and
        // the design then saved but did not open again: "damaged design: the number 1.7e298 is out of
        // range". It is refused, naming the parameter and the number, and the design is as it was.
        let before = s.doc.to_json();
        for (angle, said) in [(1e300, "1e300"), (-1e12, "-1e12")] {
            for (id, text) in [("sketch.insert_svg", PLATE), ("sketch.insert_dxf", RECT_DXF)] {
                let e = s.execute(id, &json!({"text": text, "group": true, "angle": angle})).unwrap_err().to_string();
                assert!(e.contains("`angle`") && e.contains(said) && e.contains("1e9"), "{id}: {e}");
                assert_eq!(s.doc.to_json(), before, "{id} {said}: the refused insert changed the design");
            }
        }
        s.execute("sketch.insert_svg", &json!({"text": PLATE, "group": true, "angle": 5.0e10})).unwrap();
        assert!(solidcraft_doc::Document::from_json(&s.doc.to_json()).is_ok(), "an angle near the limit opens again");
    }

    /// A drawing's text keeps its own turn on top of the insert's `angle`, and the design stores the
    /// sum: an angle that is within 1e9 radians by itself but not with the text's quarter turn was
    /// accepted, and the saved design did not open again. One of the two signs adds to the quarter
    /// turn, so it is refused; the other, and any angle of a drawing without text, stays accepted.
    #[test]
    fn an_insert_angle_that_with_a_texts_own_turn_passes_the_file_limit_is_refused() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><text x="5" y="20" font-size="10" transform="rotate(90 5 20)">Hi</text></svg>"#;
        let edge = solidcraft_doc::format::MAX_REAL.to_degrees();
        let mut refused = 0;
        for angle in [edge, -edge] {
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
            let before = s.doc.to_json();
            match s.execute("sketch.insert_svg", &json!({"text": svg, "angle": angle})) {
                Ok(_) => {
                    assert!(solidcraft_doc::Document::from_json(&s.doc.to_json()).is_ok(), "angle {angle:e}: the saved design does not open again")
                }
                Err(e) => {
                    refused += 1;
                    let e = e.to_string();
                    assert!(e.contains("`angle`") && e.contains("radians"), "{e}");
                    assert_eq!(s.doc.to_json(), before, "the refused insert changed the design");
                }
            }
        }
        assert_eq!(refused, 1, "exactly the sign that adds to the text's own turn is refused");
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.insert_svg", &json!({"text": PLATE, "angle": edge})).unwrap();
        assert!(solidcraft_doc::Document::from_json(&s.doc.to_json()).is_ok());
    }

    /// A 20 × 10 rectangle drawn at (10, 10) on a 100 × 50 sheet.
    const ON_SHEET: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="50mm" viewBox="0 0 100 50"><rect x="10" y="10" width="20" height="10"/></svg>"#;

    /// `width` and `height` size the drawn geometry unless `size_from: viewbox` makes them the
    /// sheet's, so a drawing that does not fill its sheet keeps its place and size on it.
    #[test]
    fn an_svg_can_be_sized_by_its_sheet() {
        let near = |a: (f64, f64, f64, f64), e: (f64, f64, f64, f64)| {
            assert!((a.0 - e.0).abs() < 1e-6 && (a.1 - e.1).abs() < 1e-6 && (a.2 - e.2).abs() < 1e-6 && (a.3 - e.3).abs() < 1e-6, "{a:?} vs {e:?}")
        };
        let inserted = |params: serde_json::Value| {
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
            let mut p = json!({"text": ON_SHEET});
            p.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
            s.execute("sketch.insert_svg", &p).unwrap();
            span(&s)
        };
        // By the geometry (as before): the rectangle itself becomes 200 wide, placed at the origin.
        near(inserted(json!({"width": 200})), (100.0, -200.0, 300.0, -100.0));
        // By the sheet: the sheet becomes 200 wide, so the rectangle is 40 × 20 at (20, −40).
        near(inserted(json!({"width": 200, "size_from": "viewbox"})), (20.0, -40.0, 60.0, -20.0));
        near(inserted(json!({"size_from": "viewbox"})), (10.0, -20.0, 30.0, -10.0));
        // Centred on `at` by the sheet's middle (50, −25): the rectangle sits above and left of it.
        near(inserted(json!({"size_from": "viewbox", "align": "center", "at": [50, 50]})), (10.0, 55.0, 30.0, 65.0));
        let mut s = Session::default();
        let b = s.execute("sketch.drawing_bounds", &json!({"text": ON_SHEET})).unwrap();
        assert_eq!((b["width"].as_f64(), b["sheet"]["width"].as_f64(), b["sheet"]["height"].as_f64()), (Some(20.0), Some(100.0), Some(50.0)), "{b}");
        let b = s.execute("sketch.drawing_bounds", &json!({"text": r#"<svg><rect width="20" height="10"/></svg>"#})).unwrap();
        assert!(b.get("sheet").is_none(), "no viewBox, no width: {b}");
        // No sheet to size by, a DXF, and a wrong word are refused.
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let bare = json!({"text": r#"<svg><rect width="20" height="10"/></svg>"#, "size_from": "viewbox", "width": 50});
        assert!(s.execute("sketch.insert_svg", &bare).unwrap_err().to_string().contains("viewBox"));
        let dxf = json!({"text": "0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n10\n21\n0\n0\nENDSEC\n0\nEOF\n", "size_from": "viewbox"});
        assert!(s.execute("sketch.insert_dxf", &dxf).unwrap_err().to_string().contains("DXF"));
        let word = json!({"text": ON_SHEET, "size_from": "sheet"});
        assert!(s.execute("sketch.insert_svg", &word).unwrap_err().to_string().contains("size_from"));
    }

    /// `fixed: true` fixes every point the drawing adds, so the sketch has nothing left to move.
    #[test]
    fn an_inserted_drawing_can_come_in_fixed() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let r = s.execute("sketch.insert_svg", &json!({"text": PLATE, "fixed": true})).unwrap();
        assert_eq!((r["curves"].as_u64(), r["fixed"].as_u64()), (Some(4), Some(4)), "{r}");
        assert_eq!(r["created"]["constraints"].as_array().map(Vec::len), Some(4), "{r}");
        let solved = s.execute("sketch.solve", &json!({})).unwrap();
        assert_eq!(solved["dof"], json!(0), "{solved}");
        // Without it, as before: nothing fixed, four free points.
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let r = s.execute("sketch.insert_svg", &json!({"text": PLATE})).unwrap();
        assert!(r.get("fixed").is_none() && r["created"]["constraints"].as_array().is_some_and(Vec::is_empty), "{r}");
        // A circle: its centre is fixed, its radius stays free.
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let circle = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><circle cx="10" cy="10" r="5"/></svg>"#;
        let r = s.execute("sketch.insert_svg", &json!({"text": circle, "fixed": true})).unwrap();
        assert_eq!(r["fixed"], json!(1), "{r}");
        assert_eq!(s.execute("sketch.solve", &json!({})).unwrap()["dof"], json!(1), "the radius");
    }

    /// The active sketch as the model solved it.
    fn solved_sketch(s: &Session) -> solidcraft_sketch::Sketch {
        s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone()
    }

    fn at_point(sk: &solidcraft_sketch::Sketch, id: &str) -> Vec2 {
        sk.point(sk.resolve_point(id).unwrap_or_else(|| panic!("no point {id}"))).unwrap()
    }

    /// The group's member curves' starts, by "<curve>.start".
    fn member_starts(sk: &solidcraft_sketch::Sketch) -> Vec<String> {
        sk.groups[0].curves.iter().map(|c| format!("{c}.start")).collect()
    }

    /// Every distance between the points `ids`.
    fn spans_between(sk: &solidcraft_sketch::Sketch, ids: &[String]) -> Vec<f64> {
        ids.iter().flat_map(|a| ids.iter().map(move |b| at_point(sk, a).dist(at_point(sk, b)))).collect()
    }

    /// #22102: `group: true` makes the curves the drawing adds one rigid group, its origin where
    /// the placement puts the file's origin (or the drawing's middle) and its axis along the
    /// insert angle; the drawing lands where it would without it.
    #[test]
    fn an_inserted_drawing_can_come_in_as_a_group() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let r = s.execute("sketch.insert_svg", &json!({"text": PLATE, "group": true, "at": [50, 30], "angle": 30})).unwrap();
        assert_eq!(r["curves"], json!(4), "{r}");
        assert_eq!(r["info"]["dof"], json!(3), "a rigid group moves and turns: {r}");
        assert!(r.get("fixed").is_none() && r.get("warnings").is_none(), "{r}");
        let sk = solved_sketch(&s);
        assert_eq!(sk.groups.len(), 1);
        let b = &sk.groups[0];
        assert_eq!((r["group"]["id"].as_str(), r["group"]["axis"].as_str()), (Some(b.id.as_str()), Some(b.axis.as_str())), "{r}");
        assert_eq!(b.scale, solidcraft_sketch::GroupScale::Fixed);
        // Its members are the four lines the drawing added; its axis is a construction line.
        let mut lines: Vec<&str> = sk.curves.iter().filter(|c| c.id != b.axis).map(|c| c.id.as_str()).collect();
        let mut members: Vec<&str> = b.curves.iter().map(String::as_str).collect();
        lines.sort_unstable();
        members.sort_unstable();
        assert_eq!(members, lines);
        assert!(sk.curves[sk.curve_index(&b.axis).unwrap()].construction);
        // The origin is where `at` put the file's origin, the axis turned by the insert angle.
        let origin = at_point(&sk, r["group"]["origin"].as_str().unwrap());
        assert!(origin.dist(Vec2::new(50.0, 30.0)) < 1e-9, "{origin:?}");
        let end = at_point(&sk, &format!("{}.end", b.axis));
        assert!(((end - origin).angle() - 30f64.to_radians()).abs() < 1e-9, "{:?}", end - origin);
        // The drawing itself: the plate's corners (0, 0) to (20, -10), turned 30° and moved.
        let turn = Vec2::from_angle(30f64.to_radians());
        for (x, y) in [(0.0, 0.0), (20.0, 0.0), (20.0, -10.0), (0.0, -10.0)] {
            let want = Vec2::new(50.0, 30.0) + turn * x + turn.perp() * y;
            assert!(member_starts(&sk).iter().any(|p| at_point(&sk, p).dist(want) < 1e-9), "corner {want:?}");
        }
        // With `align: center` the origin is where the drawing's middle went.
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let r = s.execute("sketch.insert_dxf", &json!({"text": RECT_DXF, "group": true, "align": "center", "at": [-5, 7]})).unwrap();
        let sk = solved_sketch(&s);
        assert!(at_point(&sk, r["group"]["origin"].as_str().unwrap()).dist(Vec2::new(-5.0, 7.0)) < 1e-9, "{r}");
        let b = &sk.groups[0];
        let (o, x) = (at_point(&sk, &format!("{}.start", b.axis)), at_point(&sk, &format!("{}.end", b.axis)));
        assert!((x.y - o.y).abs() < 1e-12 && x.x > o.x, "along +X at angle 0: {o:?} {x:?}");
        // Without `group`, as before: no group, no axis.
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let r = s.execute("sketch.insert_svg", &json!({"text": PLATE, "group": false})).unwrap();
        assert!(r.get("group").is_none() && solved_sketch(&s).groups.is_empty(), "{r}");
        assert_eq!(solved_sketch(&s).curves.len(), 4);
    }

    /// A 30 x 20 rectangle as DXF lines, from the origin.
    const RECT_DXF: &str = "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n11\n30\n21\n0\n0\nLINE\n10\n30\n20\n0\n11\n30\n21\n20\n0\nLINE\n10\n30\n20\n20\n11\n0\n21\n20\n0\nLINE\n10\n0\n20\n20\n11\n0\n21\n0\n0\nENDSEC\n0\nEOF\n";

    /// An inserted group keeps the drawing's shape when one of its curves is dragged or moved.
    #[test]
    fn an_inserted_group_keeps_the_drawings_shape_when_dragged_and_moved() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.insert_dxf", &json!({"text": RECT_DXF, "group": true, "angle": 20, "at": [10, 10]})).unwrap();
        let sk = solved_sketch(&s);
        let starts = member_starts(&sk);
        let shape = spans_between(&sk, &starts);
        let line = sk.groups[0].curves[0].clone();
        let from = at_point(&sk, &format!("{line}.start"));
        let dragged = s.execute("sketch.drag", &json!({"entity": line, "from": [from.x, from.y], "to": [from.x - 12.0, from.y + 7.0]})).unwrap();
        assert!(dragged["reached"].as_f64().unwrap() > 0.0, "{dragged}");
        let sk = solved_sketch(&s);
        assert!(at_point(&sk, &format!("{line}.start")).dist(from) > 1.0, "the group moved");
        for (a, b) in spans_between(&sk, &starts).iter().zip(&shape) {
            assert!((a - b).abs() < 1e-9, "{a} != {b}");
        }
        let before: Vec<Vec2> = starts.iter().map(|p| at_point(&sk, p)).collect();
        let moved = s.execute("sketch.move", &json!({"entities": [line], "translate": [10, 5]})).unwrap();
        assert!(moved["sketch"]["solved"].as_bool().unwrap(), "{moved}");
        let sk = solved_sketch(&s);
        for (p, was) in starts.iter().zip(before) {
            assert!(at_point(&sk, p).dist(was + Vec2::new(10.0, 5.0)) < 1e-6, "{p} moved with the group");
        }
    }

    /// `group` with `fixed` fixes only the group's axis ends (and a point no curve holds), which
    /// holds the whole drawing: nothing is left to move and nothing is redundant.
    #[test]
    fn a_fixed_inserted_group_is_held_by_its_axis_alone() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let r = s.execute("sketch.insert_svg", &json!({"text": PLATE, "group": true, "fixed": true, "at": [5, 5], "angle": 15})).unwrap();
        assert_eq!(r["fixed"], json!(2), "{r}");
        assert_eq!(r["created"]["constraints"].as_array().map(Vec::len), Some(2), "{r}");
        assert_eq!(r["info"]["dof"], json!(0), "{r}");
        assert_eq!(s.execute("sketch.solve", &json!({})).unwrap()["dof"], json!(0));
        let st = s.model.state();
        let solved = st.sketch(s.active_sketch.unwrap()).unwrap();
        assert!(solved.report.ok() && solved.report.redundant.is_empty(), "{:?}", solved.report);
        let sk = &solved.sketch;
        let (o, x) = match sk.curves[sk.curve_index(&sk.groups[0].axis).unwrap()].kind {
            solidcraft_sketch::CurveKind::Line { a, b } => (a, b),
            ref other => panic!("{other:?}"),
        };
        let mut fixed: Vec<usize> = sk
            .constraints
            .iter()
            .map(|c| match c.kind {
                solidcraft_sketch::ConstraintKind::Fix { p } => p,
                ref other => panic!("only Fix constraints: {other:?}"),
            })
            .collect();
        fixed.sort_unstable();
        assert_eq!(fixed, [o.min(x), o.max(x)], "the axis ends");
        // A point the drawing adds outside any curve is fixed on its own.
        let with_point = RECT_DXF.replace("0\nENDSEC", "0\nPOINT\n10\n50\n20\n50\n0\nENDSEC");
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let r = s.execute("sketch.insert_dxf", &json!({"text": with_point, "group": true, "fixed": true})).unwrap();
        assert_eq!((r["fixed"].as_u64(), r["info"]["dof"].as_u64()), (Some(3), Some(0)), "{r}");
        // Fixed without a group, as before: one Fix per point.
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let r = s.execute("sketch.insert_dxf", &json!({"text": RECT_DXF, "fixed": true})).unwrap();
        assert_eq!(r["fixed"], json!(4), "{r}");
    }

    /// #28858: `fixed` adds its Fix constraints through a batch, with the ids, order and reply
    /// that adding them one at a time gives, after constraints the sketch already holds, with
    /// and without a group.
    #[test]
    fn a_fixed_insert_adds_its_fixes_as_one_at_a_time_would() {
        for group in [false, true] {
            let insert = |fixed: bool| {
                let mut s = Session::default();
                s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
                s.execute("sketch.insert_dxf", &json!({"text": RECT_DXF, "fixed": true})).unwrap();
                let r = s.execute("sketch.insert_dxf", &json!({"text": zigzag_dxf(40), "at": [50, 50], "group": group, "fixed": fixed})).unwrap();
                (s.doc.sketch(s.active_sketch.unwrap()).unwrap().clone(), r)
            };
            let ((fixed, r), (mut one_by_one, _)) = (insert(true), insert(false));
            let fixes: Vec<_> = fixed.constraints.iter().skip(one_by_one.constraints.len()).map(|c| c.kind.clone()).collect();
            let ids: Vec<String> = fixes.into_iter().map(|k| one_by_one.add_constraint(k, None).unwrap()).collect();
            assert_eq!(fixed.constraints, one_by_one.constraints, "group={group}");
            assert_eq!(r["created"]["constraints"], json!(ids), "group={group}: {r}");
            assert_eq!(r["fixed"], json!(if group { 2 } else { 41 }), "group={group}: {r}");
        }
    }

    /// Simplify and group together: the simplified outline is the group, every curve a member.
    #[test]
    fn a_simplified_drawing_comes_in_as_one_group() {
        let n = 2000;
        let mut path = String::from("M 20 0");
        for k in 1..=n {
            let a = std::f64::consts::PI * k as f64 / n as f64;
            path.push_str(&format!(" L {:.6} {:.6}", 20.0 * a.det_cos(), 20.0 * a.det_sin()));
        }
        let svg =
            format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40mm\" height=\"20mm\" viewBox=\"-20 0 40 20\"><path d=\"{path}\"/></svg>");
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let r = s.execute("sketch.insert_svg", &json!({"text": svg, "simplify": 0.05, "group": true, "align": "center"})).unwrap();
        let curves = r["curves"].as_u64().unwrap() as usize;
        assert!(curves > 1 && curves < 100, "simplified: {r}");
        let sk = solved_sketch(&s);
        assert_eq!(sk.groups[0].curves.len(), curves, "every curve kept is a member");
        assert_eq!(sk.curves.len(), curves + 1, "and the axis");
        assert_eq!(r["info"]["dof"], json!(3), "{r}");
    }

    /// The drawing's text joins its group alongside the outline curves, and a text-only drawing
    /// inserted with `group: true` makes a text group on its own (#34470).
    #[test]
    fn an_inserted_groups_text_joins_it() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><path d="M0 0 H40 V40 H0 Z"/><text x="5" y="20" font-size="10">Hi</text></svg>"#;
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let r = s.execute("sketch.insert_svg", &json!({"text": svg, "group": true})).unwrap();
        assert_eq!((r["curves"].as_u64(), r["texts"].as_u64()), (Some(4), Some(1)), "{r}");
        assert!(r["group"]["id"].is_string(), "{r}");
        let warnings = r.get("warnings").and_then(serde_json::Value::as_array).cloned().unwrap_or_default();
        assert!(!warnings.iter().any(|w| w.as_str().is_some_and(|s| s.contains("not supported yet"))), "{r}");
        let sk = solved_sketch(&s);
        assert_eq!(sk.groups.len(), 1);
        assert_eq!(sk.groups[0].texts.len(), 1, "drawing text is tracked in the group");
        assert!(sk.groups[0].curves.len() > 4, "outline and text curves join together");
        assert!(sk.curves.iter().filter(|c| sk.is_text_curve(sk.curve_index(&c.id).unwrap())).all(|c| sk.groups[0].curves.contains(&c.id)));
        assert_eq!(r["info"]["dof"], json!(3), "{r}");
        // Text-only SVG inserted with `group: true` forms a group on its own.
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let only = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><text x="5" y="20" font-size="10">Hi</text></svg>"#;
        let r = s.execute("sketch.insert_svg", &json!({"text": only, "group": true})).unwrap();
        assert!(r["group"]["id"].is_string(), "text-only drawing makes a group: {r}");
        let sk = solved_sketch(&s);
        assert_eq!(sk.groups.len(), 1);
        assert_eq!(sk.groups[0].texts.len(), 1);
        assert_eq!(r["info"]["dof"], json!(3), "{r}");
    }

    /// What an SVG holds that is not outlines is named in the reply, with a count, instead of
    /// vanishing: pictures, `use` of another file, `use` of an id the file lacks. Pictures in
    /// `defs` are not drawn where they are defined, so only the one a `use` draws is counted: two
    /// drawn in place and one by `use` make three.
    #[test]
    fn an_svg_says_which_pictures_and_references_it_left_out() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="40mm" height="40mm" viewBox="0 0 40 40">
            <defs><image id="d" width="4" height="4" xlink:href="data:image/png;base64,iVBORw0KGgo="/></defs>
            <path d="M0 0 H40 V40 H0 Z"/>
            <image x="1" y="1" width="4" height="4" xlink:href="logo.png"/>
            <image x="9" y="1" width="4" height="4" xlink:href="data:image/png;base64,iVBORw0KGgo="/>
            <use xlink:href="parts.svg#bolt"/><use href="#nothing"/><use href="#d"/></svg>"##;
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let r = s.execute("sketch.insert_svg", &json!({"text": svg})).unwrap();
        assert_eq!(r["curves"], 4, "{r}");
        let words: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).collect();
        assert!(words.iter().any(|w| w.starts_with("3 <image> picture(s)")), "{words:?}");
        assert!(words.iter().any(|w| w.starts_with("1 <use> element(s) point into another file")), "{words:?}");
        assert!(words.iter().any(|w| w.starts_with("1 <use> element(s) point at an id the file does not hold")), "{words:?}");
        // A file of outlines alone says nothing.
        let plain = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><path d="M0 0 H40 V40 H0 Z"/></svg>"#;
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let r = s.execute("sketch.insert_svg", &json!({"text": plain})).unwrap();
        assert!(r.get("warnings").is_none(), "{r}");
    }

    /// `group` must be true or false: anything else is refused before the drawing is read, and
    /// leaves no sketch behind.
    #[test]
    fn a_group_that_is_not_true_or_false_is_refused() {
        for bad in [json!("yes"), json!(1), json!(0.5), json!([true]), json!({"on": true}), json!(f64::MAX)] {
            let mut s = Session::default();
            let e = s.execute("sketch.insert_svg", &json!({"text": PLATE, "group": bad})).unwrap_err().to_string();
            assert!(e.contains("`group` must be true or false"), "{bad}: {e}");
            assert!(s.active_sketch.is_none(), "{bad}: no sketch made");
            let e = s.execute("sketch.insert_dxf", &json!({"path": "/nonexistent.dxf", "group": bad})).unwrap_err().to_string();
            assert!(e.contains("`group` must be true or false"), "{bad}: {e}");
        }
        let mut s = Session::default();
        let r = s.execute("sketch.insert_svg", &json!({"text": PLATE, "group": null})).unwrap();
        assert!(r.get("group").is_none(), "null reads as left out: {r}");
    }

    /// A zigzag of `n` DXF lines end to end: `n + 1` points.
    fn zigzag_dxf(n: usize) -> String {
        let mut dxf = String::from("0\nSECTION\n2\nENTITIES\n");
        for i in 0..n {
            let (x0, x1) = (i as f64 * 0.01, (i + 1) as f64 * 0.01);
            dxf.push_str(&format!("0\nLINE\n10\n{x0}\n20\n{}\n11\n{x1}\n21\n{}\n", (i % 2) as f64, ((i + 1) % 2) as f64));
        }
        dxf.push_str("0\nENDSEC\n0\nEOF\n");
        dxf
    }

    /// A dense drawing comes in as a fixed group in about the time it comes in without one:
    /// making the group looks each curve up once, and the fixed group is constructed, not
    /// iterated.
    #[test]
    fn a_dense_drawing_comes_in_as_a_group_in_reasonable_time() {
        let n = 15_000;
        let dxf = zigzag_dxf(n);
        let timed = |group: bool| {
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
            let t = std::time::Instant::now();
            let r = s.execute("sketch.insert_dxf", &json!({"text": dxf, "group": group, "fixed": group})).unwrap();
            (t.elapsed().as_secs_f64(), r, s)
        };
        let (plain, _, _) = timed(false);
        let (as_group, r, s) = timed(true);
        eprintln!("{n} lines: {:.0} ms as drawn, {:.0} ms as a fixed group", plain * 1e3, as_group * 1e3);
        assert_eq!(r["curves"], json!(n), "{r}");
        assert_eq!((r["fixed"].as_u64(), r["info"]["dof"].as_u64(), r["info"]["solved"].as_bool()), (Some(2), Some(0), Some(true)), "{r}");
        assert_eq!(solved_sketch(&s).groups[0].curves.len(), n);
        assert!(as_group < 3.0 * plain + 2.0, "{as_group} s as a group, {plain} s without");
    }

    /// A drawing of any size comes in as a group without being fixed: its members follow the
    /// group's axis outside the solver, which takes at most `MAX_COMPONENT_VARS` unknowns at once
    /// (a group that size was the most an unfixed group could be). It solves with the group's
    /// three freedoms, and a fixed group that loses one of its axis Fixes still solves.
    #[test]
    fn a_large_drawing_comes_in_as_an_unfixed_group() {
        // n lines, n + 1 points, and the axis's two: 2 (n + 3) unknowns, five times the most.
        let n = 5 * solidcraft_sketch::MAX_COMPONENT_VARS / 2;
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let r = s.execute("sketch.insert_dxf", &json!({"text": zigzag_dxf(n), "group": true})).unwrap();
        assert_eq!((r["curves"].as_u64(), r["info"]["dof"].as_u64(), r["info"]["solved"].as_bool()), (Some(n as u64), Some(3), Some(true)), "{r}");
        let sk = solved_sketch(&s);
        assert_eq!(sk.groups[0].points.len(), n + 1);
        // Placed by its origin and axis, it is fully constrained.
        let origin = r["group"]["origin"].as_str().unwrap().to_string();
        let axis = r["group"]["axis"].as_str().unwrap().to_string();
        s.execute("sketch.constraint.fix", &json!({"entity": origin, "fixed": true})).unwrap();
        s.execute("sketch.constraint.horizontal_vertical", &json!({"line": axis, "mode": "horizontal"})).unwrap();
        let st = s.model.state();
        let report = &st.sketch(s.active_sketch.unwrap()).unwrap().report;
        assert!(report.ok() && report.dof == 0, "{:?} dof {}", report.status, report.dof);
        // A drawing of circles: its radii follow the group as well.
        let circles: String = (0..2500).map(|i| format!("0\nCIRCLE\n10\n{}\n20\n0\n40\n1\n", i * 3)).collect();
        let circles = format!("0\nSECTION\n2\nENTITIES\n{circles}0\nENDSEC\n0\nEOF\n");
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let r = s.execute("sketch.insert_dxf", &json!({"text": circles, "group": true})).unwrap();
        assert_eq!((r["info"]["dof"].as_u64(), r["info"]["solved"].as_bool()), (Some(3), Some(true)), "{r}");
        // A fixed group that loses one of its axis Fixes turns about the other end.
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.insert_dxf", &json!({"text": zigzag_dxf(n), "group": true, "fixed": true})).unwrap();
        let sk = solved_sketch(&s);
        let fix = sk.constraints.last().map(|c| c.id.clone()).unwrap();
        let deleted = s.execute("sketch.delete", &json!({"entities": [fix]})).unwrap();
        assert_eq!(deleted["sketch"]["solved"], json!(true), "{deleted}");
        let st = s.model.state();
        let report = &st.sketch(s.active_sketch.unwrap()).unwrap().report;
        assert!(report.ok() && report.dof == 1 && report.oversized.is_none(), "{:?} dof {} {:?}", report.status, report.dof, report.oversized);
    }

    /// A file origin far from its drawing still places the group's origin there, but the axis
    /// is about the drawing's own size, and the group solves and moves as one.
    #[test]
    fn a_group_placed_by_a_far_file_origin_keeps_a_short_axis() {
        let far = RECT_DXF
            .replace("\n10\n0\n", "\n10\n100000\n")
            .replace("\n11\n0\n", "\n11\n100000\n")
            .replace("\n10\n30\n", "\n10\n100030\n")
            .replace("\n11\n30\n", "\n11\n100030\n");
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let r = s.execute("sketch.insert_dxf", &json!({"text": far, "group": true, "align": "origin", "at": [5, 5]})).unwrap();
        assert_eq!((r["info"]["dof"].as_u64(), r["info"]["solved"].as_bool()), (Some(3), Some(true)), "{r}");
        let sk = solved_sketch(&s);
        let b = &sk.groups[0];
        let (o, x) = (at_point(&sk, &format!("{}.start", b.axis)), at_point(&sk, &format!("{}.end", b.axis)));
        assert!(o.dist(Vec2::new(5.0, 5.0)) < 1e-9, "the origin is where the file's origin went: {o:?}");
        // Half the 30 x 20 rectangle's diagonal (18.03), rounded to a tidy 20.
        assert!((o.dist(x) - 20.0).abs() < 1e-9, "{}", o.dist(x));
        let starts = member_starts(&sk);
        assert!(starts.iter().all(|p| at_point(&sk, p).x > 100_000.0), "the drawing stays where it was drawn");
        let shape = spans_between(&sk, &starts);
        let moved = s.execute("sketch.move", &json!({"entities": [b.curves[0]], "translate": [10, 5]})).unwrap();
        assert!(moved["sketch"]["solved"].as_bool().unwrap(), "{moved}");
        let sk = solved_sketch(&s);
        for (a, b) in spans_between(&sk, &starts).iter().zip(&shape) {
            assert!((a - b).abs() < 1e-6, "{a} != {b}");
        }
    }

    /// A drawing that fills the sketch to its limit comes in as drawn, but has no room for a
    /// group's axis: that is refused as the drawing's size, not as a bad parameter.
    #[test]
    fn a_drawing_that_fills_the_sketch_has_no_room_for_a_group() {
        let _turn = SKETCH_LIMIT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        // Separate lines, two points each, and a lone point when the room left is odd.
        let room = solidcraft_sketch::limits::max_points() - solved_sketch(&s).points.len();
        let mut dxf = String::from("0\nSECTION\n2\nENTITIES\n");
        for i in 0..room / 2 {
            dxf.push_str(&format!("0\nLINE\n10\n{i}\n20\n0\n11\n{i}\n21\n1\n"));
        }
        if room % 2 == 1 {
            dxf.push_str("0\nPOINT\n10\n-5\n20\n-5\n");
        }
        dxf.push_str("0\nENDSEC\n0\nEOF\n");
        s.execute("sketch.insert_dxf", &json!({"text": dxf})).unwrap();
        assert_eq!(solved_sketch(&s).points.len(), solidcraft_sketch::limits::max_points(), "as drawn, it fills the sketch");
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let e = s.execute("sketch.insert_dxf", &json!({"text": dxf, "group": true, "fixed": true})).unwrap_err();
        assert!(matches!(e, crate::EngineError::Other(_)), "{e:?}");
        assert!(e.to_string().contains("axis"), "{e}");
    }

    /// An insert that fixes nothing is not refused for the constraints a sketch already holds,
    /// even past the limit in force (a limit lowered since they were added).
    #[test]
    fn a_plain_insert_ignores_the_constraint_limit() {
        let _turn = SKETCH_LIMIT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        use solidcraft_sketch::limits;
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let id = s.active_sketch.unwrap();
        let mut doc = (*s.doc).clone();
        let sk = doc.sketch_mut(id).unwrap();
        let p = sk.add_point(Vec2::new(-50.0, -50.0), None).unwrap();
        for i in 0..=limits::max_constraints() {
            sk.constraints.push(solidcraft_sketch::Constraint {
                id: format!("kx{i}"),
                kind: solidcraft_sketch::ConstraintKind::Fix { p },
                param: None,
                driven: false,
                driven_param: None,
                text: None,
                tolerance: None,
                role: Default::default(),
                count: None,
            });
        }
        *s.doc_mut() = doc;
        let r = s.execute("sketch.insert_svg", &json!({"text": PLATE}));
        assert!(r.is_ok(), "{r:?}");
        let e = s.execute("sketch.insert_svg", &json!({"text": PLATE, "fixed": true})).unwrap_err().to_string();
        assert!(e.contains("fixing the drawing's points"), "{e}");
    }

    /// A NACA 00xx section (the public four-digit formula), `n` points per side on a cosine
    /// spacing, as a Selig file. The formula's trailing edge is open; `closed` uses the -0.1036
    /// last term that brings the sides together at x = 1.
    fn naca_00(thickness: f64, n: usize, closed: bool) -> String {
        let k4 = if closed { 0.1036 } else { 0.1015 };
        let yt = |x: f64| 5.0 * thickness * (0.2969 * x.sqrt() - 0.1260 * x - 0.3516 * x * x + 0.2843 * x.det_powi(3) - k4 * x.det_powi(4));
        let xs: Vec<f64> = (0..=n).map(|i| 0.5 * (1.0 - (std::f64::consts::PI * i as f64 / n as f64).det_cos())).collect();
        let mut text = format!("NACA 00{:02}\n", (thickness * 100.0).round() as usize);
        for &x in xs.iter().rev() {
            text.push_str(&format!("{x:.7} {:.7}\n", yt(x)));
        }
        for &x in xs.iter().skip(1) {
            text.push_str(&format!("{x:.7} {:.7}\n", -yt(x)));
        }
        text
    }

    /// The area of that section at chord `c`, in closed form: 2 ∫ y_t dx.
    fn naca_00_area(thickness: f64, c: f64, closed: bool) -> f64 {
        let k4 = if closed { 0.1036 } else { 0.1015 };
        10.0 * thickness * c * c * (0.2969 * 2.0 / 3.0 - 0.1260 / 2.0 - 0.3516 / 3.0 + 0.2843 / 4.0 - k4 / 5.0)
    }

    fn total_volume(s: &Session) -> f64 {
        s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum()
    }

    fn profile_areas(s: &Session, id: u64) -> Vec<f64> {
        s.model.state().sketch(id).unwrap().profiles.iter().map(|p| p.area).collect()
    }

    /// #14202: a NACA 0012 at a 100 mm chord comes in as one spline through its 121 points and a
    /// line across the open trailing edge, one profile whose area is the formula's (0.685083 t c²
    /// = 822.1 mm²), and extruded 10 mm it is 8221 mm³. The spline bows between the file's points
    /// (most at the nose), so the area is within a quarter of a percent, not exact.
    #[test]
    fn a_naca_0012_section_extrudes_to_its_area_times_the_depth() {
        let mut s = Session::default();
        let r = s.execute("sketch.insert_airfoil", &json!({"text": naca_00(0.12, 60, false), "chord": 100})).unwrap();
        assert_eq!(r["format"], "selig", "{r}");
        assert_eq!(r["name"], "NACA 0012", "{r}");
        assert_eq!(r["points"], 121, "{r}");
        assert_eq!(r["merged"], 0, "{r}");
        assert_eq!(r["curves"], 2, "{r}");
        assert_eq!(r["trailing_edge"], "open", "{r}");
        assert_eq!(r["created_sketch"], r["sketch"], "{r}");
        // y_t(1) = 5 t · 0.0021 = 0.00126 each side.
        assert!((r["te_gap"].as_f64().unwrap() - 0.252).abs() < 1e-6, "{r}");
        assert!(r["deviation"].as_f64().unwrap() < 1e-9, "{r}");
        let bulge = r["bulge"].as_f64().unwrap();
        assert!(bulge > 0.0 && bulge < 0.05, "{r}");
        let id = r["sketch"].as_u64().unwrap();
        let areas = profile_areas(&s, id);
        let expected = naca_00_area(0.12, 100.0, false);
        assert!((expected - 822.1).abs() < 1e-3, "{expected}");
        assert_eq!(areas.len(), 1, "{areas:?}");
        assert!((areas[0] - expected).abs() < 2.5e-3 * expected, "area {} vs {expected}", areas[0]);
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"distance": 10})).unwrap();
        let v = total_volume(&s);
        assert!((v - 8221.0).abs() < 2.5e-3 * 8221.0, "volume {v} vs 8221.0");
    }

    /// #15529: a section drawn from its NACA number. 0012 has the area of the thickness formula, and
    /// a camber line leaves the area of a thin section nearly as it was; extruded, both are solids.
    #[test]
    fn a_naca_number_draws_its_section() {
        for (number, sharp, curves) in [("0012", false, 2), ("0012", true, 1), ("NACA 2412", false, 2), ("23012", true, 1), ("24112", false, 2)] {
            let mut s = Session::default();
            let r = s.execute("sketch.insert_airfoil", &json!({"naca": number, "sharp": sharp, "chord": 100})).unwrap();
            assert_eq!((&r["format"], &r["curves"], &r["merged"]), (&json!("naca"), &json!(curves), &json!(0)), "{r}");
            assert_eq!(r["name"], format!("NACA {}", number.trim_start_matches("NACA ")), "{r}");
            assert_eq!(r["trailing_edge"], if sharp { "closed" } else { "open" }, "{r}");
            assert!((r["te_gap"].as_f64().unwrap() - if sharp { 0.0 } else { 0.252 }).abs() < 1e-9, "{r}");
            let areas = profile_areas(&s, r["sketch"].as_u64().unwrap());
            let expected = naca_00_area(0.12, 100.0, sharp);
            assert_eq!(areas.len(), 1, "{number}: {areas:?}");
            assert!((areas[0] - expected).abs() < 3e-3 * expected, "{number}: area {} vs {expected}", areas[0]);
            s.execute("sketch.finish", &json!({})).unwrap();
            s.execute("solid.extrude", &json!({"distance": 10})).unwrap();
            let v = total_volume(&s);
            assert!((v - 10.0 * areas[0]).abs() < 1e-3 * v, "{number}: volume {v} vs {}", 10.0 * areas[0]);
        }
    }

    #[test]
    fn a_naca_number_is_refused_with_the_reason() {
        for (p, why) in [
            (json!({"naca": "2612345", "chord": 100}), "airfoil: a NACA number has 4 or 5 digits, such as 2412 or 23012"),
            (json!({"naca": "26012", "chord": 100}), "airfoil: the second digit of a 5-digit number is 1 to 5"),
            (json!({"naca": "2412", "path": "a.dat", "chord": 100}), "give `naca` or a file (`path` or `text`), not both"),
            (json!({"naca": "2412", "text": "x", "chord": 100}), "give `naca` or a file (`path` or `text`), not both"),
            (json!({"text": "x", "sharp": true, "chord": 100}), "`sharp` goes with `naca`"),
        ] {
            let mut s = Session::default();
            let e = s.execute("sketch.insert_airfoil", &p).unwrap_err().to_string();
            assert!(e.contains(why), "{p}: {e}");
            assert!(s.active_sketch.is_none(), "{p}: a refusal adds no sketch");
        }
    }

    /// #14202: two sections, 100 mm and 60 mm chords 300 mm apart, loft to the volume of the
    /// linear taper: 0.685083 t · 300 · (100² + 100·60 + 60²) / 3 = 161 131.6 mm³.
    #[test]
    fn two_sections_loft_to_the_volume_of_the_linear_taper() {
        let mut s = Session::default();
        for (name, chord, z) in [("Root", 100.0, 0.0), ("Tip", 60.0, 300.0)] {
            let plane = json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
            let r =
                s.execute("sketch.insert_airfoil", &json!({"text": naca_00(0.12, 60, false), "chord": chord, "plane": plane, "name": name})).unwrap();
            assert_eq!(r["curves"], 2, "{r}");
            s.execute("sketch.finish", &json!({})).unwrap();
        }
        s.execute("solid.loft", &json!({"sections": [{"sketch": "Root"}, {"sketch": "Tip"}], "body_name": "Wing"})).unwrap();
        let expected = naca_00_area(0.12, 1.0, false) * 300.0 * (100.0f64.det_powi(2) + 100.0 * 60.0 + 60.0f64.det_powi(2)) / 3.0;
        assert!((expected - 161_131.6).abs() < 0.1, "{expected}");
        let v = total_volume(&s);
        assert!((v - expected).abs() < 3e-3 * expected, "volume {v} vs {expected}");
    }

    /// #14202: a Lednicer file as the databases write it (CRLF, a comment, counts as `61.0` and
    /// `61.`, the nose on both sides) with a closed trailing edge comes in as one spline that ends
    /// where it starts, placed by its quarter-chord point, turned and mirrored.
    #[test]
    fn a_lednicer_section_is_placed_by_its_pivot_turned_and_flipped() {
        let selig = naca_00(0.12, 60, true);
        let pts: Vec<(f64, f64)> =
            selig.lines().skip(1).map(|l| l.split_once(' ').map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap())).unwrap()).collect();
        assert_eq!(pts.len(), 121);
        let mut text = String::from("# a comment\r\nNACA 0012 lednicer\r\n      61.0      61.\r\n   \r\n");
        for (x, y) in pts[..=60].iter().rev() {
            text.push_str(&format!("  {x:.7}  {y:.7}\r\n"));
        }
        text.push_str("\r\n");
        for (x, y) in &pts[60..] {
            text.push_str(&format!("  {x:.7}  {y:.7}\r\n"));
        }
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let r = s
            .execute("sketch.insert_airfoil", &json!({"text": text, "chord": 100, "pivot": 0.25, "at": [10, 5], "angle": 90, "flip": true}))
            .unwrap();
        assert_eq!(r["format"], "lednicer", "{r}");
        assert_eq!(r["name"], "NACA 0012 lednicer", "{r}");
        assert_eq!(r["points"], 121, "{r}");
        assert_eq!(r["trailing_edge"], "closed", "{r}");
        assert_eq!(r["te_gap"], 0.0, "{r}");
        assert_eq!(r["curves"], 1, "{r}");
        assert_eq!(r["created_sketch"], serde_json::Value::Null, "{r}");
        let id = r["sketch"].as_u64().unwrap();
        let areas = profile_areas(&s, id);
        let expected = naca_00_area(0.12, 100.0, true);
        assert_eq!(areas.len(), 1, "{areas:?}");
        assert!((areas[0] - expected).abs() < 2.5e-3 * expected, "area {} vs {expected}", areas[0]);
        // The quarter-chord point sits at `at`; turned 90°, the chord runs up the sketch's y: the
        // nose 25 mm below `at`, the trailing edge 75 mm above it. Mirrored, the upper side is on
        // the +x side. The sketch's points are the file's, so the nose and tail are exact.
        let st = s.model.state();
        let sk = &st.sketch(id).unwrap().sketch;
        let has = |x: f64, y: f64| sk.points.iter().any(|p| (p.pos.x - x).abs() < 1e-9 && (p.pos.y - y).abs() < 1e-9);
        assert!(has(10.0, -20.0) && has(10.0, 80.0), "{:?}", sk.points);
        let (lo, hi) = (span(&s).0, span(&s).2);
        assert!((lo - 4.0).abs() < 0.02 && (hi - 16.0).abs() < 0.02, "{lo} {hi}");
        // The thickest point of the upper side (0.06 c at 0.3 c; the nearest file point is at
        // 0.2966 c) lands 6 mm to the +x side of `at`, 5 mm up the chord from it.
        let widest = sk.points.iter().map(|p| p.pos).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        assert!((widest.x - 16.0).abs() < 0.005 && (widest.y - 9.66).abs() < 0.05, "{widest:?}");
    }

    #[test]
    fn airfoil_rejects_binary_files_before_reporting_size_or_printing_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        let max = solidcraft_io::MAX_AIRFOIL_BYTES;
        let hint = "Insert Airfoil needs a Selig or Lednicer .dat coordinate file. This file contains binary data.";
        let jpeg = b"\xff\xd8\xff\xe0\0\x10JFIF\0\n\x01BIN\0\xfe 0\n";
        for (name, size, data) in [("small.jpeg", 3072, jpeg.as_slice()), ("renamed.dat", 65536, b"\xff\xfe"), ("large.jpeg", max + 1, jpeg)] {
            let path = dir.path().join(name);
            let mut bytes = data.to_vec();
            bytes.resize(size, 0xff);
            std::fs::write(&path, bytes).unwrap();
            let e = s.execute("sketch.insert_airfoil", &json!({"path": path, "chord": 100})).unwrap_err().to_string();
            assert_eq!(e, format!("{name}: {hint}"));
        }
        let e = s.execute("sketch.insert_airfoil", &json!({"text": "Wing\n0 \0BIN", "chord": 100})).unwrap_err().to_string();
        assert_eq!(e, format!("airfoil: {hint}"));
        assert!(s.active_sketch.is_none());
    }

    #[test]
    fn airfoil_still_recognizes_coordinate_text_by_content_and_limits_its_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wing.jpeg");
        let params = json!({"path": path, "chord": 100});
        let mut s = Session::default();
        // The 4 KiB prefix ends between the two bytes of é.
        let mut large = "#".repeat(4095);
        large.push('é');
        large.push_str(&" ".repeat(solidcraft_io::MAX_AIRFOIL_BYTES));
        std::fs::write(&path, large).unwrap();
        let e = s.execute("sketch.insert_airfoil", &params).unwrap_err().to_string();
        assert!(e.contains("file too large"), "{e}");
        let mut long_name = b"Fl\xfcgel".to_vec();
        long_name.resize(solidcraft_io::MAX_AIRFOIL_BYTES, b' ');
        long_name.extend_from_slice(b"\n1 0\n");
        std::fs::write(&path, long_name).unwrap();
        let e = s.execute("sketch.insert_airfoil", &params).unwrap_err().to_string();
        assert!(e.contains("file too large"), "{e}");
        std::fs::write(&path, b"Fl\xfcgel\n1 0\n0.5 ......\n").unwrap();
        let e = s.execute("sketch.insert_airfoil", &params).unwrap_err().to_string();
        assert_eq!(e, "wing.jpeg: line 3: not a number: `......`");
        for name in ["\u{feff}Flügel".as_bytes(), b"Fl\xfcgel"] {
            std::fs::write(&path, [name, b"\r\n1\t0\r\n0.5\x0b0.05\r\n0 0\r\n0.5 -0.05\r\n1 0\r\n"].concat()).unwrap();
            let r = Session::default().execute("sketch.insert_airfoil", &params).unwrap();
            assert_eq!(r["format"], "selig");
            assert_eq!(r["points"], 5);
        }
    }

    /// #14202: errors name the file and the line, a placeholder is never read as 0, more points
    /// than a spline takes is said with both numbers, and a refused insert leaves no sketch.
    #[test]
    fn airfoil_errors_name_the_file_and_the_line() {
        let dir = std::env::temp_dir().join(format!("solidcraft-14202-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let junk = dir.join("junk.dat");
        std::fs::write(&junk, "NACA 23015\n  ......\n0.5 0.1\n").unwrap();
        let mut s = Session::default();
        let e = s.execute("sketch.insert_airfoil", &json!({"path": junk.to_string_lossy(), "chord": 100})).unwrap_err().to_string();
        assert_eq!(e, "junk.dat: line 2: expected two numbers, found 1: `......`");
        let e = s.execute("sketch.insert_airfoil", &json!({"text": "Name\n1 0\n0.5 ......\n", "chord": 100})).unwrap_err().to_string();
        assert_eq!(e, "airfoil: line 3: not a number: `......`");
        let e = s.execute("sketch.insert_airfoil", &json!({"text": naca_00(0.12, 300, false), "chord": 100})).unwrap_err().to_string();
        assert_eq!(e, "airfoil: 601 points; a spline takes at most 500");
        let good = naca_00(0.12, 20, false);
        for (p, part) in [
            (json!({"text": good, "chord": 0}), "`chord` must be a positive number (mm)"),
            (json!({"text": good}), "`chord` must be a positive number (mm)"),
            (json!({"text": good, "chord": 100, "pivot": "x"}), "`pivot` must be a number"),
            (json!({"text": good, "chord": 100, "angle": "x"}), "`angle` must be a number (degrees)"),
            (json!({"text": good, "chord": 100, "flip": "yes"}), "`flip` must be true or false"),
            (json!({"text": good, "chord": 100, "format": "csv"}), "`format` must be \"selig\" or \"lednicer\""),
            (json!({"chord": 100}), "give `path` or `text`"),
            (json!({"text": "hello", "chord": 100}), "airfoil: no coordinates"),
            (json!({"text": good, "chord": 10, "tolerance": 1000}), "points left within a tolerance of 10 mm; an airfoil needs at least four"),
            (json!({"path": dir.join("missing.dat").to_string_lossy(), "chord": 100}), "missing.dat"),
        ] {
            let e = s.execute("sketch.insert_airfoil", &p).unwrap_err().to_string();
            assert!(e.contains(part), "{p}: {e}");
        }
        assert!(s.active_sketch.is_none(), "a refused insert leaves no empty sketch behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #14202: two points of the file within the tolerance become one sketch point, counted and
    /// measured; a trailing edge within it is closed; with a tighter tolerance both stay apart.
    #[test]
    fn points_within_the_tolerance_merge_and_the_reply_measures_it() {
        // The upper side has a point 7e-7 chords (7e-5 mm at 100 mm) after another; the trailing
        // edge is 0.002 chords (0.2 mm) open.
        let text = "Tiny\n1 0.001\n0.5 0.05\n0.5000005 0.0500005\n0 0\n0.5 -0.05\n1 -0.001\n";
        let mut s = Session::default();
        let r = s.execute("sketch.insert_airfoil", &json!({"text": text, "chord": 100})).unwrap();
        assert_eq!((r["points"].as_u64(), r["merged"].as_u64(), r["curves"].as_u64()), (Some(6), Some(1), Some(2)), "{r}");
        assert_eq!(r["trailing_edge"], "open", "{r}");
        assert!((r["te_gap"].as_f64().unwrap() - 0.2).abs() < 1e-9, "{r}");
        let d = r["deviation"].as_f64().unwrap();
        assert!(d > 0.0 && d <= 1e-4, "{r}");
        s.execute("sketch.finish", &json!({})).unwrap();
        let r = s.execute("sketch.insert_airfoil", &json!({"text": text, "chord": 100, "tolerance": 1e-6})).unwrap();
        assert_eq!((r["merged"].as_u64(), r["deviation"].as_f64()), (Some(0), Some(0.0)), "{r}");
        s.execute("sketch.finish", &json!({})).unwrap();
        let r = s.execute("sketch.insert_airfoil", &json!({"text": text, "chord": 100, "tolerance": 0.5})).unwrap();
        assert_eq!((r["trailing_edge"].as_str(), r["curves"].as_u64()), (Some("closed"), Some(1)), "{r}");
        assert!(r["deviation"].as_f64().unwrap() > 0.05, "the last point is 0.2 mm from where the spline ends: {r}");
        assert_eq!(profile_areas(&s, r["sketch"].as_u64().unwrap()).len(), 1);
    }

    /// The entity names in DXF text, in order.
    fn dxf_entity_names(text: &str) -> Vec<String> {
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        let start = lines.windows(2).position(|w| w == ["2", "ENTITIES"]).unwrap();
        let mut names = Vec::new();
        for w in lines[start + 2..].chunks(2) {
            match w {
                ["0", "ENDSEC"] => break,
                ["0", name] => names.push((*name).to_string()),
                _ => {}
            }
        }
        names
    }

    /// A fit spline, a turned ellipse away from the origin and a line.
    fn dxf_curves_sketch() -> Session {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.spline.fit_point", &json!({"points": [[0, 0], [10, 5], [20, -3], [30, 4], [40, 0]]})).unwrap();
        let major = [50.0 + 20.0 * 30f64.to_radians().det_cos(), 30.0 + 20.0 * 30f64.to_radians().det_sin()];
        s.execute("sketch.ellipse", &json!({"center": [50, 30], "major": major, "minor_radius": 10})).unwrap();
        s.execute("sketch.line", &json!({"points": [[0, -10], [40, -10]]})).unwrap();
        s
    }

    /// A flat export cannot hold 3D curves: one with nothing else says so rather than writing
    /// an empty drawing or claiming the sketch has no curves, and one with flat curves too
    /// writes them and warns of what it left out.
    #[test]
    fn a_flat_export_says_it_leaves_3d_curves_out() {
        let mut s = Session::default();
        s.execute("sketch.create3d", &json!({})).unwrap();
        s.execute("sketch.line3d", &json!({"points": [[0, 0, 0], [10, 0, 5]]})).unwrap();
        let path = std::env::temp_dir().join(format!("solidcraft-3d-only-{}", std::process::id()));
        for cmd in ["sketch.export_dxf", "sketch.export_svg"] {
            for params in [json!({}), json!({"path": path})] {
                let err = s.execute(cmd, &params).unwrap_err().to_string();
                assert!(err.contains("leaves out the sketch's 1 3D curve, and there is nothing else"), "{cmd}: {err}");
                assert!(!path.exists(), "{cmd}: no file is written");
            }
        }
        s.execute("sketch.line", &json!({"points": [[0, 0], [40, 10]]})).unwrap();
        for (cmd, count) in [("sketch.export_dxf", "entities"), ("sketch.export_svg", "elements")] {
            let out = s.execute(cmd, &json!({})).unwrap();
            assert_eq!(out[count], 1, "{cmd}: {out}");
            assert!(out["warnings"][0].as_str().unwrap().contains("leaves out the sketch's 1 3D curve"), "{cmd}: {out}");
        }
    }

    #[test]
    fn export_dxf_refuses_to_write_a_file_with_no_curves() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.line", &json!({"points": [[0, 0], [40, 0]], "construction": true})).unwrap();
        let path = std::env::temp_dir().join(format!("solidcraft-empty-{}.dxf", std::process::id()));
        for params in [json!({"path": path}), json!({"path": path, "layers": "roles"})] {
            let err = s.execute("sketch.export_dxf", &params).unwrap_err().to_string();
            assert!(err.contains("no curves to export"), "{err}");
            assert!(!path.exists(), "no file is written");
        }
        // Asked for the text, the count already says there is nothing in it.
        assert_eq!(s.execute("sketch.export_dxf", &json!({})).unwrap()["entities"], 0);
    }

    /// A sketch that is not built has no curves to export (#35227). With the history marker
    /// before the sketch, or the sketch suppressed, Save As DXF and Save As SVG say which, and
    /// what builds it again; once it is built again, both export it.
    #[test]
    fn a_flat_export_of_a_sketch_not_built_says_why_and_what_builds_it() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY", "name": "Plate"})).unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [20, 10]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"sketch": "Plate", "distance": 5})).unwrap();
        let exports = [("sketch.export_dxf", "entities"), ("sketch.export_svg", "elements")];
        let plate = json!({"sketch": "Plate"});
        s.execute("timeline.roll_to_start", &json!({})).unwrap();
        for (cmd, _) in exports {
            let err = s.execute(cmd, &plate).unwrap_err().to_string();
            assert!(err.contains("`Plate` is after the history marker, so it is not built: move the marker past it"), "{cmd}: {err}");
        }
        s.execute("timeline.roll_to_end", &json!({})).unwrap();
        s.execute("timeline.suppress", &json!({"feature": "Plate", "suppressed": true})).unwrap();
        for (cmd, _) in exports {
            let err = s.execute(cmd, &plate).unwrap_err().to_string();
            assert!(err.contains("`Plate` is suppressed, so it is not built: unsuppress it"), "{cmd}: {err}");
            assert!(!err.contains("history marker"), "{cmd}: {err}");
        }
        s.execute("timeline.suppress", &json!({"feature": "Plate", "suppressed": false})).unwrap();
        for (cmd, count) in exports {
            let out = s.execute(cmd, &plate).unwrap();
            assert!(out[count].as_u64().is_some_and(|n| n > 0), "{cmd}: {out}");
        }
    }

    /// `curves: exact` writes the spline as SPLINE and the ellipse as one ELLIPSE (the flat
    /// pattern's exact path), and they read back as those curves.
    #[test]
    fn export_dxf_curves_exact_writes_spline_and_ellipse() {
        let mut s = dxf_curves_sketch();
        for params in [json!({"curves": "exact"}), json!({"curves": "exact", "layers": "roles"}), json!({"curves": "exact", "join": true})] {
            let out = s.execute("sketch.export_dxf", &params).unwrap();
            let text = out["dxf"].as_str().unwrap();
            let names = dxf_entity_names(text);
            assert_eq!(names.iter().filter(|n| *n == "ELLIPSE").count(), 1, "{params}: {names:?}");
            assert!(names.iter().any(|n| n == "SPLINE"), "{params}: {names:?}");
            assert_eq!(names.iter().filter(|n| *n == "LINE").count(), 1, "{params}: {names:?}");
            let read = solidcraft_io::read_dxf(text).unwrap();
            let ellipse = read.iter().find_map(|g| match g {
                Geom2::Ellipse { c, major, minor } => Some((*c, *major, *minor)),
                _ => None,
            });
            let (c, major, minor) = ellipse.unwrap_or_else(|| panic!("{params}: no ellipse read back: {read:?}"));
            assert!(
                c.dist(Vec2::new(50.0, 30.0)) < 1e-9 && (major.dist(c) - 20.0).abs() < 1e-9 && (minor - 10.0).abs() < 1e-9,
                "{c:?} {major:?} {minor}"
            );
        }
    }

    /// `curves: arcs` writes only lines and arcs (for laser software that reads nothing else),
    /// far fewer than the sampled lines, within the flat pattern's 0.001 mm of the ellipse.
    #[test]
    fn export_dxf_curves_arcs_writes_lines_and_arcs() {
        let mut s = dxf_curves_sketch();
        let sampled = s.execute("sketch.export_dxf", &json!({"layer": "0"})).unwrap()["entities"].as_u64().unwrap();
        let out = s.execute("sketch.export_dxf", &json!({"curves": "arcs"})).unwrap();
        let names = dxf_entity_names(out["dxf"].as_str().unwrap());
        assert!(names.iter().all(|n| n == "LINE" || n == "ARC"), "{names:?}");
        assert!(names.iter().any(|n| n == "ARC"), "{names:?}");
        assert!((names.len() as u64) < sampled, "{} entities, sampled {sampled}", names.len());
        let (c, turn) = (Vec2::new(50.0, 30.0), 30f64.to_radians());
        let on_ellipse = |p: Vec2| {
            let q = p - c;
            let (x, y) = (q.x * turn.det_cos() + q.y * turn.det_sin(), -q.x * turn.det_sin() + q.y * turn.det_cos());
            ((x * x / 400.0 + y * y / 100.0).sqrt() - 1.0).abs() * 10.0
        };
        // Every arc of the ellipse (the spline is over 25 mm from its centre) ends on it, within
        // the fit's 0.001 mm and the file's digits.
        for g in solidcraft_io::read_dxf(out["dxf"].as_str().unwrap()).unwrap() {
            if let Geom2::Arc { a, b, .. } = g
                && a.dist(c) < 21.0
            {
                assert!(on_ellipse(a) < 2e-3 && on_ellipse(b) < 2e-3, "{a:?} {b:?}");
            }
        }
        let err = s.execute("sketch.export_dxf", &json!({"curves": "bezier"})).unwrap_err().to_string();
        assert!(err.contains("exact or arcs"), "{err}");
    }

    #[test]
    fn export_dxf_default_is_byte_identical_to_before() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [40, 30]})).unwrap();
        s.execute("sketch.circle.center", &json!({"center": [15, 15], "radius": 5})).unwrap();

        let out = s.execute("sketch.export_dxf", &json!({})).unwrap();
        let text = out["dxf"].as_str().unwrap();

        // Build expected R12 DXF exactly as before
        let st = s.model.state();
        let ss = st.sketch(1).unwrap();
        let sk = &ss.sketch;
        let mut geom = Vec::new();
        for (i, c) in sk.curves.iter().enumerate() {
            if c.construction {
                continue;
            }
            let pt = |k: usize| sk.point(k).unwrap_or_default();
            match &c.kind {
                solidcraft_sketch::CurveKind::Line { a, b } => geom.push(Geom2::Line(pt(*a), pt(*b))),
                solidcraft_sketch::CurveKind::Circle { c, r } => geom.push(Geom2::Circle(pt(*c), *r)),
                solidcraft_sketch::CurveKind::Arc { c, a, b } => geom.push(Geom2::Arc { c: pt(*c), a: pt(*a), b: pt(*b) }),
                _ => {
                    let poly = sk.polyline(i);
                    geom.extend(poly.windows(2).map(|w| Geom2::Line(w[0], w[1])));
                }
            }
        }
        let expected = solidcraft_io::write_dxf(&geom);
        assert_eq!(text, expected, "default output must be byte-identical to previous write_dxf output");

        // Null options must be treated as omitted (default behavior)
        for null_params in [
            json!({"units": null}),
            json!({"layer": null}),
            json!({"layers": null}),
            json!({"join": null}),
            json!({"path": null}),
            json!({"curves": null}),
            json!({"units": null, "layer": null, "layers": null, "join": null, "path": null}),
        ] {
            let out_null = s.execute("sketch.export_dxf", &null_params).unwrap();
            assert_eq!(out_null["dxf"].as_str().unwrap(), expected, "null options must behave identically to default options");
            assert_eq!(out_null["entities"], out["entities"]);
        }

        // Hostile inputs
        assert!(s.execute("sketch.export_dxf", &json!({"units": 123})).is_err());
        assert!(s.execute("sketch.export_dxf", &json!({"units": "unknown_unit"})).is_err());
        assert!(s.execute("sketch.export_dxf", &json!({"layer": 456})).is_err());
        // A line break in a layer name ends its group value early (the rest is read as the next
        // group code), and a character DXF keeps for itself makes a layer DXF readers refuse.
        for layer in ["CUT\nOUTER", "CUT/OUTER", "A:B", "Laser*", "CUT,OUTER"] {
            let e = s.execute("sketch.export_dxf", &json!({"layer": layer})).unwrap_err().to_string();
            assert!(e.contains("cannot be a DXF layer name"), "{layer:?}: {e}");
        }
        assert!(s.execute("sketch.export_dxf", &json!({"layer": "Laser cut (3 mm)"})).is_ok());
        assert!(s.execute("sketch.export_dxf", &json!({"layers": 123})).is_err());
        assert!(s.execute("sketch.export_dxf", &json!({"layers": "all"})).is_err());
        assert!(s.execute("sketch.export_dxf", &json!({"join": "true"})).is_err());
        assert!(s.execute("sketch.export_dxf", &json!({"path": 123})).is_err());
    }

    #[test]
    fn export_dxf_layers_present() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [50, 50]})).unwrap();
        s.execute("sketch.circle.center", &json!({"center": [25, 25], "radius": 10})).unwrap();

        // 1. Single custom layer
        let out_cut = s.execute("sketch.export_dxf", &json!({"layer": "CUT"})).unwrap();
        let dxf_cut = out_cut["dxf"].as_str().unwrap();
        assert!(dxf_cut.contains("\n8\nCUT\n"));
        assert!(!dxf_cut.contains("\n8\n0\n"));

        // 2. Roles layers (OUTLINE for outer profile, CUT for holes)
        let out_roles = s.execute("sketch.export_dxf", &json!({"layers": "roles"})).unwrap();
        let dxf_roles = out_roles["dxf"].as_str().unwrap();
        assert!(dxf_roles.contains("\n8\nOUTLINE\n"));
        assert!(dxf_roles.contains("\n8\nCUT\n"));

        // 3. Roles layers with join: true
        let out_joined_roles = s.execute("sketch.export_dxf", &json!({"join": true, "layers": "roles"})).unwrap();
        assert_eq!(out_joined_roles["entities"], 2);
        let dxf_joined = out_joined_roles["dxf"].as_str().unwrap();
        assert!(dxf_joined.contains("AcDbPolyline"));
        assert!(dxf_joined.contains("\n  8\nOUTLINE\n") || dxf_joined.contains("\n8\nOUTLINE\n"));
        assert!(dxf_joined.contains("\n  8\nCUT\n") || dxf_joined.contains("\n8\nCUT\n"));
    }

    #[test]
    fn export_dxf_join_does_not_duplicate_holes() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [100, 80]})).unwrap();
        s.execute("sketch.circle.center", &json!({"center": [30, 40], "radius": 5})).unwrap();
        s.execute("sketch.circle.center", &json!({"center": [70, 40], "radius": 8})).unwrap();

        // With join: true, layers: "roles": exactly 3 entities (1 outer outline, 2 hole cuts)
        let out_roles = s.execute("sketch.export_dxf", &json!({"join": true, "layers": "roles"})).unwrap();
        assert_eq!(out_roles["entities"], 3, "expected 1 outer outline and 2 hole cuts, got {}", out_roles["entities"]);
        let dxf_roles = out_roles["dxf"].as_str().unwrap();
        let lwpolyline_count = dxf_roles.lines().filter(|l| l.trim() == "LWPOLYLINE").count();
        assert_eq!(lwpolyline_count, 3, "expected exactly 3 LWPOLYLINE entities in DXF");

        // Without roles (single layer): still exactly 3 entities
        let out_single = s.execute("sketch.export_dxf", &json!({"join": true})).unwrap();
        assert_eq!(out_single["entities"], 3, "entities without roles must also be exactly 3");
    }

    #[test]
    fn export_dxf_join_closed_lwpolyline_with_bulge() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        // Quarter-pie shape: center at (0, 0), arc from (10, 0) to (0, 10), and lines to (0, 0)
        s.execute("sketch.line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
        s.execute("sketch.arc.center_point", &json!({"center": [0, 0], "start": [10, 0], "end": [0, 10]})).unwrap();
        s.execute("sketch.line", &json!({"points": [[0, 10], [0, 0]]})).unwrap();

        let out = s.execute("sketch.export_dxf", &json!({"join": true})).unwrap();
        let dxf = out["dxf"].as_str().unwrap();
        assert!(dxf.contains("LWPOLYLINE"));
        // 70: bit 1 (closed) + bit 128 (plinegen) = 129
        assert!(dxf.contains("\n 70\n129\n") || dxf.contains("\n70\n129\n"));
        // Bulge: 90° arc has sweep = pi/2, bulge = tan(sweep / 4) = tan(pi / 8) = sqrt(2) - 1 ≈ 0.414213562373
        let expected_bulge = (std::f64::consts::FRAC_PI_2 / 4.0).det_tan();
        let has_bulge = dxf
            .lines()
            .zip(dxf.lines().skip(1))
            .any(|(k, v)| k.trim() == "42" && (v.trim().parse::<f64>().unwrap_or(0.0).abs() - expected_bulge).abs() < 1e-6);
        assert!(has_bulge, "DXF must contain group 42 bulge approx {expected_bulge}");

        // Re-import the joined DXF into a new sketch and verify round-trip profile area
        s.execute("sketch.finish", &json!({})).unwrap();
        let r = s.execute("sketch.insert_dxf", &json!({"text": dxf, "at": [100, 0]})).unwrap();
        let id = r["sketch"].as_u64().unwrap();
        let ss = s.model.state().sketch(id).unwrap().clone();
        assert_eq!(ss.profiles.len(), 1);
        let expected_area = std::f64::consts::PI * 100.0 / 4.0; // quarter circle of radius 10
        assert!((ss.profiles[0].area - expected_area).abs() < 1e-4, "area was {}", ss.profiles[0].area);
    }

    #[test]
    fn export_dxf_inch_design_round_trip() {
        let mut s = Session::default();
        s.doc_mut().units = "in".to_string();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        // A 2 in by 3 in rectangle in an inch design (stored internally as 50.8 mm by 76.2 mm)
        s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [50.8, 76.2]})).unwrap();

        // 1. Export with units: "design"
        let out = s.execute("sketch.export_dxf", &json!({"units": "design"})).unwrap();
        let dxf = out["dxf"].as_str().unwrap();
        // $INSUNITS must be 1 (inches)
        assert!(dxf.contains("\n$INSUNITS\n70\n1\n"));
        // Sizes in inches: 2.0 and 3.0
        assert!(dxf.contains("2.000000000"));
        assert!(dxf.contains("3.000000000"));

        // Round-trip through read_dxf: reads $INSUNITS=1, scales by 25.4 to mm
        let geom = solidcraft_io::read_dxf(dxf).unwrap();
        let mut widths = Vec::new();
        let mut heights = Vec::new();
        for g in &geom {
            if let Geom2::Line(a, b) = g {
                let dx = (b.x - a.x).abs() / 25.4;
                let dy = (b.y - a.y).abs() / 25.4;
                if dx > 0.1 {
                    widths.push(dx);
                }
                if dy > 0.1 {
                    heights.push(dy);
                }
            }
        }
        for w in widths {
            assert!((w - 2.0).abs() < 1e-8, "width in inches was {w}");
        }
        for h in heights {
            assert!((h - 3.0).abs() < 1e-8, "height in inches was {h}");
        }

        // 2. Export with join: true and explicit units: "in"
        let out_join = s.execute("sketch.export_dxf", &json!({"join": true, "units": "in"})).unwrap();
        let dxf_join = out_join["dxf"].as_str().unwrap();
        assert!(dxf_join.contains("LWPOLYLINE"));
        assert!(dxf_join.contains("\n$INSUNITS\n 70\n1\n") || dxf_join.contains("\n$INSUNITS\n70\n1\n"));

        let geom_join = solidcraft_io::read_dxf(dxf_join).unwrap();
        assert_eq!(geom_join.len(), 4);
        for g in &geom_join {
            if let Geom2::Line(a, b) = g {
                let len_in = a.dist(*b) / 25.4;
                assert!((len_in - 2.0).abs() < 1e-8 || (len_in - 3.0).abs() < 1e-8, "edge length {len_in}");
            }
        }
    }

    /// A 30 x 20 rectangle with a 4 mm circle in it, on the sketch being edited.
    fn rectangle_with_a_round_hole() -> Session {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [30, 20]})).unwrap();
        s.execute("sketch.circle.center", &json!({"center": [10, 10], "radius": 4})).unwrap();
        s
    }

    /// A line or arc that runs on past the outline it helps to close keeps that end in the two
    /// writers that draw outlines.
    #[test]
    fn export_keeps_the_ends_that_run_past_an_outline() {
        let line = |a: [f64; 2], b: [f64; 2]| ("sketch.line", json!({"points": [a, b]}));
        let rectangle = ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
        // Each case: what is drawn, and the length that runs on past the outlines.
        let cases = [
            // A line through the rectangle, 5 mm out below and 10 mm above, and three quarters of
            // a circle about a point of the top side, whose last quarter ends inside.
            (
                vec![
                    rectangle.clone(),
                    line([5.0, -5.0], [5.0, 30.0]),
                    ("sketch.arc.center_point", json!({"center": [25, 20], "start": [25, 12], "end": [17, 20]})),
                ],
                15.0 + 4.0 * std::f64::consts::PI,
            ),
            // Four lines crossing 2 mm before their ends.
            (
                vec![
                    line([-2.0, 0.0], [42.0, 0.0]),
                    line([40.0, -2.0], [40.0, 22.0]),
                    line([42.0, 20.0], [-2.0, 20.0]),
                    line([0.0, 22.0], [0.0, -2.0]),
                ],
                16.0,
            ),
            // Nothing runs on: a line from side to side, and a circle beside.
            (vec![rectangle, line([10.0, 0.0], [10.0, 20.0]), ("sketch.circle.center", json!({"center": [60, 10], "radius": 4}))], 0.0),
        ];
        for (draw, past) in cases {
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
            for (cmd, params) in &draw {
                s.execute(cmd, params).unwrap();
            }
            // The outlines of the parts, each written whole.
            let outlines: f64 = s.model.state().sketches[0]
                .profiles
                .iter()
                .flat_map(|p| std::iter::once(&p.region.outer).chain(&p.region.holes))
                .flat_map(|lp| &lp.segs)
                .map(|seg| seg.length())
                .sum();
            let exports = [
                ("dxf", json!({"join": true})),
                ("dxf", json!({"join": true, "layers": "roles"})),
                ("dxf", json!({"join": true, "curves": "exact"})),
                ("dxf", json!({"join": true, "units": "in"})),
                ("svg", json!({})),
            ];
            for (format, params) in exports {
                let out = s.execute(&format!("sketch.export_{format}"), &params).unwrap();
                let mut read = Session::default();
                let r = read.execute(&format!("sketch.insert_{format}"), &json!({"text": out[format]})).unwrap();
                let state = read.model.state();
                let sk = &state.sketch(r["sketch"].as_u64().unwrap()).unwrap().sketch;
                let length: f64 = (0..sk.curves.len()).flat_map(|i| sk.segs(i)).map(|seg| seg.length()).sum();
                // SVG coordinates are written to four decimals.
                assert!((length - outlines - past).abs() < 0.01, "{format} {params}: {length} for {outlines} and {past} past them");
            }
        }
    }

    /// A spline or a conic that runs on past the outline it helps to close keeps that end, as a line
    /// or an arc does; a curve from side to side has none.
    #[test]
    fn export_keeps_the_ends_of_splines_and_conics_that_run_past_an_outline() {
        use super::{drawn_profiles, past_outlines};
        use cad_values::Seg2;
        use solidcraft_geom::Seg2Geom;
        use std::collections::HashSet;
        let (width, height) = (40.0, 20.0);
        let cases = [
            ("sketch.spline.fit_point", json!({"points": [[10, -10], [15, 10], [30, 30]]})),
            ("sketch.spline.control_point", json!({"points": [[10, -10], [12, 12], [28, 8], [30, 30]]})),
            ("sketch.conic", json!({"start": [10, -10], "end": [30, 30], "apex": [30, -10], "rho": 0.5, "connect": false})),
            // From side to side: nothing runs past.
            ("sketch.spline.fit_point", json!({"points": [[0, 5], [20, 12], [40, 5]]})),
        ];
        for (cmd, params) in cases {
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
            s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [width, height]})).unwrap();
            s.execute(cmd, &params).unwrap();
            let state = s.model.state();
            let ss = &state.sketches[0];
            // The curve's own length outside the rectangle, from the chords it is sampled in.
            let poly = ss.sketch.polyline(4);
            let outside = |p: Vec2| p.x < -1e-9 || p.x > width + 1e-9 || p.y < -1e-9 || p.y > height + 1e-9;
            let expected: f64 = poly.windows(2).filter(|w| outside((w[0] + w[1]) * 0.5)).map(|w| w[0].dist(w[1])).sum();
            let drawn = drawn_profiles(&ss.profiles);
            let mut in_profile = HashSet::new();
            for prof in &ss.profiles {
                in_profile.extend(prof.outer_curves.iter().chain(prof.hole_curves.iter().flatten()).map(String::as_str));
            }
            let past = past_outlines(&ss.sketch, &drawn, &in_profile);
            let length: f64 = past.iter().map(|seg| seg.length()).sum();
            // The chords it is sampled in straddle each crossing, so they are off by up to a chord there.
            assert!((length - expected).abs() < 2.5, "{cmd} {params}: {length} past the outlines, {expected} outside them");
            // The pieces reach both writers: the ends outside are in the DXF, and the SVG draws them.
            let svg = s.execute("sketch.export_svg", &json!({})).unwrap();
            assert_eq!(svg["elements"].as_u64(), Some((drawn.len() + past.len()) as u64), "{cmd} {params}");
            let dxf = s.execute("sketch.export_dxf", &json!({"join": true})).unwrap();
            let mut read = Session::default();
            let r = read.execute("sketch.insert_dxf", &json!({"text": dxf["dxf"]})).unwrap();
            let state = read.model.state();
            let sk = &state.sketch(r["sketch"].as_u64().unwrap()).unwrap().sketch;
            let written: Vec<Seg2> = (0..sk.curves.len()).flat_map(|i| sk.segs(i)).collect();
            for end in [poly.first(), poly.last()].into_iter().flatten().filter(|p| outside(**p)) {
                let near = written.iter().map(|seg| seg.distance_to(*end)).fold(f64::INFINITY, f64::min);
                assert!(near < 0.05, "{cmd} {params}: the end {end:?} is {near} from the file");
            }
        }
    }

    /// A spline that ends where it starts, though not periodic, is its own outline: the export does
    /// not draw it a second time as an end running past one.
    #[test]
    fn export_draws_a_closed_spline_once() {
        use super::{drawn_profiles, past_outlines};
        use std::collections::HashSet;
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.spline.control_point", &json!({"points": [[0, 0], [30, 30], [-30, 30], [0, 0]]})).unwrap();
        let state = s.model.state();
        let ss = &state.sketches[0];
        assert!(!ss.profiles.is_empty(), "the closed spline bounds a region");
        let drawn = drawn_profiles(&ss.profiles);
        let mut in_profile = HashSet::new();
        for prof in &ss.profiles {
            in_profile.extend(prof.outer_curves.iter().chain(prof.hole_curves.iter().flatten()).map(String::as_str));
        }
        assert!(past_outlines(&ss.sketch, &drawn, &in_profile).is_empty());
        let svg = s.execute("sketch.export_svg", &json!({})).unwrap();
        assert_eq!(svg["elements"].as_u64(), Some(drawn.len() as u64), "{svg}");
    }

    /// Outlines nested two deep and more, and crossing circles in a hole, all reach the file.
    #[test]
    fn export_keeps_every_outline_of_nested_and_crossing_profiles() {
        let areas = |s: &Session, id: u64| {
            let mut a: Vec<f64> = s.model.state().sketch(id).unwrap().profiles.iter().map(|p| p.area).collect();
            a.sort_by(f64::total_cmp);
            a
        };
        let circle = |x: f64, r: f64| ("sketch.circle.center", json!({"center": [x, 0], "radius": r}));
        let pi = std::f64::consts::PI;
        // Two circles of radius 10, 12 apart: the lens they share and the two crescents.
        let lens = 200.0 * 0.6_f64.det_acos() - 6.0 * 256.0_f64.sqrt();
        let crescent = 100.0 * pi - lens;
        let cases = [
            (vec![circle(0.0, 30.0), circle(0.0, 20.0), circle(0.0, 10.0)], vec![100.0 * pi, 300.0 * pi, 500.0 * pi]),
            (vec![circle(0.0, 40.0), circle(0.0, 30.0), circle(0.0, 20.0), circle(0.0, 10.0)], vec![100.0 * pi, 300.0 * pi, 500.0 * pi, 700.0 * pi]),
            (
                vec![("sketch.rectangle.two_point", json!({"p0": [-20, -15], "p1": [35, 15]})), circle(0.0, 10.0), circle(12.0, 10.0)],
                vec![lens, crescent, crescent, 55.0 * 30.0 - (lens + 2.0 * crescent)],
            ),
        ];
        for (draw, expected) in cases {
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
            for (cmd, params) in &draw {
                s.execute(cmd, params).unwrap();
            }
            let exports = [
                ("dxf", json!({"join": true})),
                ("dxf", json!({"join": true, "layers": "roles"})),
                ("dxf", json!({"join": true, "curves": "exact"})),
                ("svg", json!({})),
            ];
            for (format, params) in exports {
                let out = s.execute(&format!("sketch.export_{format}"), &params).unwrap();
                let mut read = Session::default();
                let r = read.execute(&format!("sketch.insert_{format}"), &json!({"text": out[format]})).unwrap();
                let got = areas(&read, r["sketch"].as_u64().unwrap());
                assert_eq!(got.len(), expected.len(), "{format} {params}: {got:?} for {expected:?}");
                for (g, e) in got.iter().zip(&expected) {
                    // SVG coordinates are written to four decimals.
                    assert!((g - e).abs() < 0.05, "{format} {params}: {got:?} for {expected:?}");
                }
            }
        }
    }

    #[test]
    fn export_svg_is_one_closed_path_with_the_hole_at_its_real_size() {
        let mut s = rectangle_with_a_round_hole();
        let out = s.execute("sketch.export_svg", &json!({})).unwrap();
        let svg = out["svg"].as_str().unwrap();
        assert!(svg.contains("width=\"30mm\" height=\"20mm\" viewBox=\"0 0 30 20\""), "{svg}");
        // The profile with its hole is one element: the outline and the hole are sub-paths of it.
        assert_eq!(out["elements"], 1, "{out}");
        let path = svg.lines().find(|l| l.starts_with("<path")).unwrap();
        assert_eq!((path.matches('M').count(), path.matches('Z').count()), (2, 2), "{path}");
    }

    #[test]
    fn export_svg_reads_back_into_a_sketch_with_the_same_profiles() {
        let mut s = rectangle_with_a_round_hole();
        let svg = s.execute("sketch.export_svg", &json!({})).unwrap()["svg"].as_str().unwrap().to_string();
        s.execute("sketch.finish", &json!({})).unwrap();
        let r = s.execute("sketch.insert_svg", &json!({"text": svg, "at": [100, 0]})).unwrap();
        let ss = s.model.state().sketch(r["sketch"].as_u64().unwrap()).unwrap().clone();
        let mut areas: Vec<f64> = ss.profiles.iter().map(|p| p.area).collect();
        areas.sort_by(|a, b| a.total_cmp(b));
        assert_eq!(areas.len(), 2, "{areas:?}");
        assert!((areas[1] - (600.0 - std::f64::consts::PI * 16.0)).abs() < 1e-3, "{areas:?}");
    }

    #[test]
    fn export_svg_units_change_the_size_and_a_bad_one_is_refused() {
        let mut s = rectangle_with_a_round_hole();
        let cm = s.execute("sketch.export_svg", &json!({"units": "CM"})).unwrap();
        assert!(cm["svg"].as_str().unwrap().contains("width=\"3cm\" height=\"2cm\" viewBox=\"0 0 3 2\""), "{cm}");
        let inch = s.execute("sketch.export_svg", &json!({"units": "in"})).unwrap();
        assert!(inch["svg"].as_str().unwrap().contains("width=\"1.1811in\""), "{inch}");
        assert!(s.execute("sketch.export_svg", &json!({"units": "furlong"})).is_err());
        assert!(s.execute("sketch.export_svg", &json!({"units": 5})).is_err());
        assert!(s.execute("sketch.export_svg", &json!({"path": 5})).is_err());
    }

    /// A spline goes as SVG cubics, one per span: the exact curve, not hundreds of sampled lines.
    #[test]
    fn export_svg_writes_a_spline_as_cubics() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.spline.fit_point", &json!({"points": [[0, 0], [20, 8], [40, 0], [60, 10]]})).unwrap();
        let out = s.execute("sketch.export_svg", &json!({})).unwrap();
        let svg = out["svg"].as_str().unwrap();
        assert_eq!(out["elements"], 1, "{out}");
        let path = svg.lines().find(|l| l.starts_with("<path")).unwrap();
        assert!(!path.contains('L'), "the spline was sampled into lines: {path}");
        assert_eq!(path.matches('C').count(), 3, "one cubic per fit span: {path}");
        // It reads back as a curve through the same ends.
        s.execute("sketch.finish", &json!({})).unwrap();
        let r = s.execute("sketch.insert_svg", &json!({"text": svg})).unwrap();
        assert!(r["curves"].as_u64().is_some_and(|n| n >= 1), "{r}");
    }

    #[test]
    fn export_svg_draws_loose_curves_and_leaves_construction_ones_out() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.line", &json!({"points": [[0, 0], [40, 10]]})).unwrap();
        s.execute("sketch.line", &json!({"points": [[0, 0], [100, 50]], "construction": true})).unwrap();
        let out = s.execute("sketch.export_svg", &json!({})).unwrap();
        let svg = out["svg"].as_str().unwrap();
        assert_eq!(out["elements"], 1, "{out}");
        assert!(svg.contains("width=\"40mm\" height=\"10mm\""), "the construction line is not in the bounds: {svg}");
        assert!(svg.contains("<path d=\"M0 10L40 0\"/>"), "{svg}");
    }

    #[test]
    fn export_svg_of_an_empty_sketch_is_refused_and_a_path_writes_the_file() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        assert!(s.execute("sketch.export_svg", &json!({})).is_err());
        s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [12, 8]})).unwrap();
        let file = std::env::temp_dir().join(format!("solidcraft-export-svg-{}.svg", std::process::id()));
        let out = s.execute("sketch.export_svg", &json!({"path": file.to_str().unwrap()})).unwrap();
        assert_eq!(out["elements"], 1, "{out}");
        let written = std::fs::read_to_string(&file).unwrap();
        let _ = std::fs::remove_file(&file);
        assert!(written.contains("width=\"12mm\" height=\"8mm\""), "{written}");
    }

    /// #27979: `sketch.insert_dxf` with `fixed: true` must keep arc centres out of the endpoint
    /// weld map and refit each arc's centre onto the perpendicular bisector of its welded ends,
    /// so every arc keeps equal endpoint radii and extrudes cleanly into a closed solid.
    #[test]
    fn fixed_dxf_import_with_close_arc_centres_and_welded_ends_extrudes() {
        let dxf = concat!(
            "0\nSECTION\n2\nENTITIES\n",
            "0\nLINE\n8\n0\n10\n-7.26568\n20\n11.63431\n30\n0\n11\n15.0\n21\n6.3\n31\n0\n",
            "0\nLINE\n8\n0\n10\n15.0\n20\n6.3\n30\n0\n11\n-13.5\n21\n-15.0\n31\n0\n",
            "0\nLINE\n8\n0\n10\n-13.5\n20\n-15.0\n30\n0\n11\n-13.5\n21\n15.0\n31\n0\n",
            "0\nLINE\n8\n0\n10\n-13.5\n20\n15.0\n30\n0\n11\n-7.26568\n21\n11.63431\n31\n0\n",
            "0\nLINE\n8\n0\n10\n-5.58516\n20\n7.83247\n30\n0\n11\n-13.2\n21\n-13.0\n31\n0\n",
            "0\nLINE\n8\n0\n10\n-13.2\n20\n-13.0\n30\n0\n11\n-5.627781297906303\n21\n-7.087353703686732\n31\n0\n",
            "0\nARC\n8\n0\n10\n-2e-05\n20\n-1e-05\n30\n0\n40\n9.04998\n50\n206.90713\n51\n231.54839\n",
            "0\nLINE\n8\n0\n10\n-8.070260213697678\n20\n-4.0955393789224415\n30\n0\n11\n-5.58516\n21\n7.83247\n31\n0\n",
            "0\nLINE\n8\n0\n10\n5.69513\n20\n2.8667\n30\n0\n11\n-6.25326\n21\n3.42484\n31\n0\n",
            "0\nLINE\n8\n0\n10\n-6.25326\n20\n3.42484\n30\n0\n11\n-2.8667036374200174\n21\n5.695126856233642\n31\n0\n",
            "0\nARC\n8\n0\n10\n-2.51315\n20\n6.04868\n30\n0\n40\n0.5\n50\n224.99996\n51\n270.0\n",
            "0\nARC\n8\n0\n10\n-2.51316\n20\n6.04868\n30\n0\n40\n0.50001\n50\n270.00089\n51\n292.56303\n",
            "0\nARC\n8\n0\n10\n0.0\n20\n1e-05\n30\n0\n40\n6.04999\n50\n90.0\n51\n112.56229\n",
            "0\nLINE\n8\n0\n10\n3.704550444186748e-16\n20\n6.05\n30\n0\n11\n5.69513\n21\n2.8667\n31\n0\n",
            "0\nENDSEC\n0\nEOF\n",
        );

        let run_case = |fixed: bool| -> Vec<f64> {
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
            let ins = s.execute("sketch.insert_dxf", &json!({"text": dxf, "fixed": fixed})).unwrap();
            assert_eq!(ins["info"]["solved"], json!(true), "fixed={fixed}: {ins}");
            if fixed {
                assert_eq!(ins["info"]["dof"], json!(0), "{ins}");
            }
            let sk = solved_sketch(&s);
            let mut arc_centres = Vec::new();
            for curve in &sk.curves {
                if let solidcraft_sketch::CurveKind::Arc { c, a, b } = curve.kind {
                    arc_centres.push(c);
                    let (cp, ap, bp) = (sk.point(c).unwrap(), sk.point(a).unwrap(), sk.point(b).unwrap());
                    assert!((cp.dist(ap) - cp.dist(bp)).abs() < 1e-12, "arc {} radii mismatch", curve.id);
                }
            }
            arc_centres.sort_unstable();
            arc_centres.dedup();
            assert_eq!(arc_centres.len(), 4, "each arc keeps its own centre point");
            let fin = s.execute("sketch.finish", &json!({})).unwrap();
            assert_eq!(fin["profiles"], json!(3), "{fin}");
            (0..3)
                .map(|profile| {
                    s.execute("solid.extrude", &json!({"sketch": 1, "profiles": [profile], "distance": 10.0, "operation": "new"})).unwrap();
                    let body = &s.model.state().bodies[profile];
                    let m = solidcraft_kernel::measure(&body.body).unwrap();
                    assert!(m.shells >= 1 && m.volume > 0.0, "fixed={fixed} profile={profile}: {m:?}");
                    m.volume
                })
                .collect()
        };

        let free_vols = run_case(false);
        let fixed_vols = run_case(true);
        assert!((fixed_vols[0] - 3491.3585).abs() < 0.01, "fixed={fixed_vols:?}");
        for (a, b) in fixed_vols.iter().zip(&free_vols) {
            assert!((a - b).abs() < 1e-3, "fixed={fixed_vols:?} vs free={free_vols:?}");
        }

        // Also check an arc whose endpoint welds by 5e-5 mm (within default 1e-4 mm tolerance,
        // well above the 1e-5 mm kernel tolerance) when inserted with `fixed: true`.
        let welded_arc_dxf = concat!(
            "0\nSECTION\n2\nENTITIES\n",
            "0\nLINE\n8\n0\n10\n0\n20\n0\n11\n10.00005\n21\n0\n",
            "0\nARC\n8\n0\n10\n0\n20\n0\n40\n10\n50\n0\n51\n90\n",
            "0\nLINE\n8\n0\n10\n0\n20\n10\n11\n0\n21\n0\n",
            "0\nENDSEC\n0\nEOF\n",
        );
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let ins = s.execute("sketch.insert_dxf", &json!({"text": welded_arc_dxf, "fixed": true})).unwrap();
        assert_eq!(ins["info"]["solved"], json!(true), "{ins}");
        assert_eq!(ins["info"]["dof"], json!(0), "{ins}");
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"sketch": 1, "profiles": [0], "distance": 5.0})).unwrap();
        let m = solidcraft_kernel::measure(&s.model.state().bodies[0].body).unwrap();
        let expected_vol = std::f64::consts::FRAC_PI_4 * 100.0 * 5.0;
        assert!(m.shells >= 1 && (m.volume - expected_vol).abs() < 0.05, "got {m:?} vs expected {expected_vol}");
    }

    /// A polyline segment with a bulge so small that its arc's centre is farther than a sketch
    /// reaches cannot be drawn as an arc. The drawing is refused saying how far a sketch reaches,
    /// not with the bare position of the centre.
    #[test]
    fn a_bulge_whose_arc_centre_is_out_of_reach_names_the_range() {
        let dxf = "0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n90\n2\n70\n0\n10\n0\n20\n0\n42\n1e-9\n10\n10\n20\n0\n0\nENDSEC\n0\nEOF\n";
        let e = Session::default().execute("sketch.insert_dxf", &json!({"text": dxf})).unwrap_err().to_string();
        assert!(e.contains("[5.0, 2500000000.0]") && e.contains("outside the range of a sketch (±1000000000 mm)"), "{e}");
    }
}
