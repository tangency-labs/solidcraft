//! Where a measured value stands on the model (#44972): the points a view needs to draw it, from
//! the exact shape it was measured on. The view only chooses line widths and where the label goes.

use cad_geom::reading_marks::{self, AngleSide, ArcMark, RimArc, Slope};
use cad_geom::round_reach::Round;
use solidcraft_doc::measure_sel::{angle_between, face_surface_of, farthest};
use solidcraft_doc::{ModelBody, ModelState};
use solidcraft_kernel::FaceSurface;
use solidcraft_kernel::api::{Plane, Region2};

use super::*;

/// A value of a measurement that has a place on the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    Diameter,
    Radius,
    /// The length of an edge or a curve: a straight one's, an arc's or a circumference.
    Length,
    /// How far an arc turns, or the angle between two items.
    Angle,
    /// A face's or sketch region's area, or the area inside the edges of a loop.
    Area,
    /// All the edges round a face, or the edges of a loop.
    Perimeter,
    OuterPerimeter,
    InnerPerimeter,
    SlotWidth,
    SlotCentres,
    SlotLength,
}

/// How a value is drawn, in the model's coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum MeasureDrawing {
    /// A line between two points, the value beside its middle.
    Span { from: Vec3, to: Vec3 },
    /// A line across something round or out from its centre, the value past its end `to`.
    Across { from: Vec3, to: Vec3 },
    /// A dimension line beside the straight edge from `from` to `to`, on the side `out` points to.
    Beside { from: Vec3, to: Vec3, out: Option<Vec3> },
    /// Edges lit up, the value on a leader to `at` on one of them.
    Edges { lines: Vec<Vec<Vec3>>, at: Vec3 },
    /// The arc of an angle. `radius`: the measured arc's own, which its two sides reach; an angle
    /// between two items has none. `meets`: the two items meet at its centre.
    Arc { mark: ArcMark, radius: Option<f64>, meets: bool },
    /// A face lit up (`fill`: its triangles, only to paint it), the value on a leader to `at`
    /// inside it.
    Face { fill: Vec<[Vec3; 3]>, at: Vec3 },
    /// A place of its own, such as a centre of mass (#44982), the value on a leader to it. It is
    /// often inside a body, so it shows through it.
    Point { at: Vec3 },
}

impl Session {
    /// How `reading` of the measured `items` is drawn on the model: a value of one item, the angle
    /// between two, or the area and perimeter of the loop several edges make. `None` for a value
    /// that has no place on the model.
    pub fn measure_drawing(&self, items: &[Sel], reading: Reading) -> Option<MeasureDrawing> {
        let st = self.world_state().ok()?;
        let list: Vec<Value> = items.iter().map(serde_json::to_value).collect::<std::result::Result<_, _>>().ok()?;
        let (sels, st) = picked(self, &st, &list).ok()?;
        match (sels.as_slice(), reading) {
            ([sel], _) => of_one(self, &st, sel, reading),
            ([first, second], Reading::Angle) => between(&st, [first, second], [&describe(self, &st, first)?, &describe(self, &st, second)?]),
            (_, Reading::Area) => {
                let (plane, inside) = super::super::measure_loop::region(&st, &sels)?.ok()?;
                flat_region(&plane, &inside)
            }
            (_, Reading::Perimeter) => {
                let edges = sels.iter().map(|sel| if let Sel::Edge { index, .. } = sel { Some(*index) } else { None }).collect::<Option<Vec<_>>>()?;
                let Some(Sel::Edge { body, .. }) = sels.first() else { return None };
                lit_edges(st.body(body)?, &edges)
            }
            _ => None,
        }
    }
}

fn of_one(s: &Session, st: &ModelState, sel: &Sel, reading: Reading) -> Option<MeasureDrawing> {
    // Only a slot, the edges of a perimeter and a sketch's spline or conic have to be measured to
    // be found. An edge or a face is not, for its other values: that costs more.
    let measured = match (reading, sel) {
        (Reading::Length, Sel::SketchCurve { .. } | Sel::ExternalSketchCurve { .. }) => true,
        _ => !matches!(reading, Reading::Diameter | Reading::Radius | Reading::Length | Reading::Angle | Reading::Area),
    };
    let item = describe_as(s, st, sel, measured)?;
    match reading {
        Reading::Diameter | Reading::Radius => {
            let [from, to] = across(st, sel, &item)?;
            let from = if reading == Reading::Radius { from.lerp(to, 0.5) } else { from };
            Some(MeasureDrawing::Across { from, to })
        }
        Reading::Length => match (sel, &item.exact) {
            (Sel::Face { point, .. }, Some(Exact::Faces { body, faces })) => round_the_wall(st.body(body)?, faces, &item, *point),
            _ => length(st, &item),
        },
        Reading::Angle => {
            let (mark, radius) = sweep(st, sel, &item)?;
            Some(MeasureDrawing::Arc { mark, radius: Some(radius), meets: true })
        }
        Reading::Area => area(st, sel, item),
        Reading::Perimeter | Reading::OuterPerimeter | Reading::InnerPerimeter => perimeter(st, &item, reading),
        Reading::SlotWidth | Reading::SlotCentres | Reading::SlotLength => {
            let slot = item.slot?;
            let normal = match item.shape {
                Shape::Round { axis, .. } => axis.vec(),
                _ => item.dir?,
            };
            let [across, overall] = reading_marks::slot_lines([slot.centres.0, slot.centres.1], normal, slot.width)?;
            let [from, to] = match reading {
                Reading::SlotWidth => across,
                Reading::SlotLength => overall,
                _ => [slot.centres.0, slot.centres.1],
            };
            Some(MeasureDrawing::Span { from, to })
        }
    }
}

/// The two ends of a round item's diameter.
fn across(st: &ModelState, sel: &Sel, item: &Item) -> Option<[Vec3; 2]> {
    if let Shape::Round { center, axis, radius, planar, lo, hi, .. } = item.shape {
        // A whole circle's line may stand anywhere on it; an arc's ends on its middle and a
        // wall's where it was picked.
        let toward = match (sel, planar) {
            (Sel::Face { point, .. }, false) => Some(*point),
            _ if item.shape.full() => None,
            _ => sweep(st, sel, item).map(|(mark, radius)| mark.at(0.5, radius)),
        };
        return reading_marks::across_round(&Round { center, axis: axis.vec(), radius, lo, hi }, toward);
    }
    let Sel::Face { body, index, point } = sel else { return None };
    match face_surface_of(st.body(body)?, *index)? {
        FaceSurface::Sphere { center, radius } => reading_marks::across_ball(center, radius, *point),
        FaceSurface::Torus { center, axis, major, minor } => {
            reading_marks::across_ball(reading_marks::tube_centre(center, axis.vec(), major, *point)?, minor, *point)
        }
        _ => None,
    }
}

/// The arc an item turns through, with its radius.
fn sweep(st: &ModelState, sel: &Sel, item: &Item) -> Option<(ArcMark, f64)> {
    let Shape::Round { center, axis, radius, angle, .. } = item.shape else { return None };
    let (center, axis, start, angle) = match (&item.exact, sel) {
        (Some(Exact::Arc { center, axis, start, angle, .. }), _) => (*center, *axis, *center + *start, *angle),
        (Some(Exact::Faces { body, faces }), Sel::Face { point, .. }) => {
            // A round wall turns as far as the rims that end it: the one nearest the pick.
            let (_, arcs) = rim_arcs(st.body(body)?, faces);
            return Some((reading_marks::wall_sweep(&arcs, radius, (angle, ARC_OF_WALL), *point)?, radius));
        }
        (Some(Exact::Edges { body, edges }), _) => {
            let arc = edges.first().and_then(|&edge| solidcraft_kernel::edge_circle(&st.body(body)?.body, edge));
            match (arc, &item.geo) {
                (Some(arc), _) => (arc.center, arc.axis.vec(), arc.start, arc.angle),
                // A mesh body's arc: the circle through its own points.
                (None, Geo::Points(points)) => (center, axis.vec(), *points.first()?, angle),
                _ => return None,
            }
        }
        _ => return None,
    };
    Some((reading_marks::sweep_mark(center, axis, start, angle)?, radius))
}

/// How far (radians) the angle a round wall was measured to cover, from its drawn points, may be
/// from its arc's and still be that arc's.
const ARC_OF_WALL: f64 = 1e-3;

fn length(st: &ModelState, item: &Item) -> Option<MeasureDrawing> {
    if let Shape::Line { a, b } = item.shape {
        let out = match &item.exact {
            Some(Exact::Edges { body, edges }) => edges.first().and_then(|&edge| off_edge(&st.body(body)?.body, edge, a, b)),
            _ => None,
        };
        return Some(MeasureDrawing::Beside { from: a, to: b, out });
    }
    if let Some(Exact::Edges { body, edges }) = &item.exact
        && let Some(lit) = lit_edges(st.body(body)?, edges)
    {
        return Some(lit);
    }
    // A sketch curve's own points, all of them on it, or a mesh body's edge.
    let Geo::Points(points) = &item.geo else { return None };
    let at = *points.get(points.len() / 2).filter(|_| points.len() > 1)?;
    Some(MeasureDrawing::Edges { at, lines: vec![points.clone()] })
}

/// The arcs among the edges of `faces`, each with its edge, once.
fn rim_arcs(body: &ModelBody, faces: &[usize]) -> (Vec<usize>, Vec<RimArc>) {
    let mut edges: Vec<usize> = faces.iter().flat_map(|&face| solidcraft_kernel::face_edge_indices(&body.body, face)).collect();
    edges.sort_unstable();
    edges.dedup();
    let arc = |edge: usize| {
        let arc = solidcraft_kernel::edge_circle(&body.body, edge)?;
        Some((edge, RimArc { centre: arc.center, axis: arc.axis.vec(), start: arc.start, angle: arc.angle }))
    };
    edges.into_iter().filter_map(arc).unzip()
}

/// The circumference of a round wall: its rim nearest the pick, or the circle through the pick on
/// a whole wall that has none.
fn round_the_wall(body: &ModelBody, faces: &[usize], item: &Item, point: Vec3) -> Option<MeasureDrawing> {
    let Shape::Round { center, axis, radius, lo, hi, .. } = item.shape else { return None };
    let (edges, arcs) = rim_arcs(body, faces);
    let rim: Vec<usize> = reading_marks::nearest_rim(&arcs, radius, point).into_iter().filter_map(|i| edges.get(i).copied()).collect();
    if !rim.is_empty() {
        return lit_edges(body, &rim);
    }
    let [far, at] = reading_marks::across_round(&Round { center, axis: axis.vec(), radius, lo, hi }, Some(point)).filter(|_| item.shape.full())?;
    let mark = reading_marks::sweep_mark(far.lerp(at, 0.5), axis.vec(), at, std::f64::consts::TAU)?;
    Some(MeasureDrawing::Edges { lines: vec![mark.points(radius, CURVE_STEPS)], at })
}

/// The way off a straight edge, away from the faces beside it.
fn off_edge(body: &solidcraft_kernel::Body, edge: usize, a: Vec3, b: Vec3) -> Option<Vec3> {
    let middle = a.lerp(b, 0.5);
    let faces = body.topology().edge_faces(edge);
    let normals: Vec<Vec3> = faces.into_iter().filter_map(|face| body.face_normal_at(face, middle).ok().flatten()).collect();
    reading_marks::off_edge(a, b, &normals)
}

/// Edges of a body lit along their exact curves, the value at the middle of the longest. `None`
/// when one has none, such as a mesh body's.
fn lit_edges(body: &ModelBody, edges: &[usize]) -> Option<MeasureDrawing> {
    lit(edges.iter().map(|&edge| lit_edge(body, edge)).collect::<Option<_>>()?)
}

/// The length, the middle and the points of an edge's exact curve.
fn lit_edge(body: &ModelBody, edge: usize) -> Option<(f64, Vec3, Vec<Vec3>)> {
    let edge = body.body.edge_exact(edge)?;
    let curve = edge.parameters();
    let (length, middle) = solidcraft_kernel::curves::length_and_midpoint(curve, Some(edge.interval))?;
    let [t0, t1] = edge.interval;
    let steps = if matches!(edge.curve, Curve::Line { .. }) { 1 } else { CURVE_STEPS };
    let at = |i: u32| solidcraft_kernel::curves::curve_point(curve, t0 + (t1 - t0) * f64::from(i) / f64::from(steps));
    Some((length, Vec3::from(middle), (0..=steps).map(at).collect::<Option<_>>()?))
}

fn lit(edges: Vec<(f64, Vec3, Vec<Vec3>)>) -> Option<MeasureDrawing> {
    let at = edges.iter().max_by(|a, b| a.0.total_cmp(&b.0))?.1;
    Some(MeasureDrawing::Edges { lines: edges.into_iter().map(|(.., points)| points).collect(), at })
}

/// How many pieces a curved edge is painted in.
const CURVE_STEPS: u32 = 64;

/// The edges the measured perimeter counts.
fn perimeter(st: &ModelState, item: &Item, reading: Reading) -> Option<MeasureDrawing> {
    let Some(Exact::Faces { body, .. }) = &item.exact else { return None };
    let body = st.body(body)?;
    let counted = item.border.iter().filter(|edge| match reading {
        Reading::OuterPerimeter => edge.outer == Some(true),
        Reading::InnerPerimeter => edge.outer == Some(false),
        _ => true,
    });
    let on_mesh = |points: &[Vec3]| Some((polyline_len(points), *points.get(points.len() / 2)?, points.to_vec()));
    lit(counted.map(|edge| lit_edge(body, edge.edge).or_else(|| on_mesh(&edge.points))).collect::<Option<_>>()?)
}

fn area(st: &ModelState, sel: &Sel, item: Item) -> Option<MeasureDrawing> {
    match (sel, item.geo) {
        (Sel::Face { body, index, point }, Geo::Tris(fill)) => {
            Some(MeasureDrawing::Face { fill, at: st.body(body)?.body.point_inside_face(*index).unwrap_or(*point) })
        }
        (Sel::Profile { sketch, index }, _) => {
            let sketch = st.sketch(*sketch)?;
            flat_region(&sketch.plane, &sketch.profiles.get(*index)?.region)
        }
        _ => None,
    }
}

/// A flat region lit up, filled between its curves.
fn flat_region(plane: &Plane, region: &Region2) -> Option<MeasureDrawing> {
    let at = solidcraft_kernel::patch_region(plane, region).ok()?.point_inside_face(0).ok()?;
    let loops: Vec<Vec<[f64; 2]>> = region.loops().map(|l| l.polyline(FILL_SAG).into_iter().map(Into::into).collect()).collect();
    let (points, fill) = solidcraft_kernel::tessellate::triangulate_planar(&loops).ok()?;
    let corner = |i: u32| points.get(i as usize).map(|p| plane.to_world((*p).into()));
    let fill = fill.into_iter().map(|[a, b, c]| Some([corner(a)?, corner(b)?, corner(c)?])).collect::<Option<_>>()?;
    Some(MeasureDrawing::Face { fill, at })
}

/// How far (mm) the painted fill of a region may be from its curves.
const FILL_SAG: f64 = 0.01;

/// The arc of the angle between two items.
fn between(st: &ModelState, sels: [&Sel; 2], items: [&Item; 2]) -> Option<MeasureDrawing> {
    let angle = angle_between(items[0], items[1])?.to_radians();
    let side = |sel: &Sel, item: &Item| {
        let dir = item.dir?;
        let slope = if item.picked.flat() { Slope::Plane(dir) } else { Slope::Line(dir) };
        let through = match item.shape {
            Shape::Plane { point, .. } => point,
            Shape::Line { a, b } => a.lerp(b, 0.5),
            _ => match &item.geo {
                Geo::Points(points) => *points.first()?,
                Geo::Tris(tris) => tris.first()?[0],
            },
        };
        let picked = match sel {
            Sel::Face { point, .. } | Sel::Edge { point, .. } => *point,
            // A region's plane goes through its sketch's origin, which may lie far from it.
            Sel::Profile { sketch, index } => {
                let sketch = st.sketch(*sketch)?;
                match flat_region(&sketch.plane, &sketch.profiles.get(*index)?.region)? {
                    MeasureDrawing::Face { at, .. } => at,
                    _ => return None,
                }
            }
            _ => through,
        };
        Some(AngleSide { slope, through, picked })
    };
    let (a, b) = (side(sels[0], items[0])?, side(sels[1], items[1])?);
    // The two meet for the eye no farther off than they reach themselves. An axis runs on for ever.
    let endless = sels.iter().any(|sel| matches!(sel, Sel::Axis { .. }));
    let reach = if endless { None } else { farthest(&items[0].geo, &items[1].geo).map(|(p, q, _)| p.dist(q)) };
    let (mark, meets) = reading_marks::angle_mark(&a, &b, angle, reach)?;
    Some(MeasureDrawing::Arc { mark, radius: None, meets })
}
