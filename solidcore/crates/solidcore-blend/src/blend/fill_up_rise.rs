//! A round or chamfer that ends on a flat face from which another flat face rises within the
//! blend's width: a concave one's fill carried on up to that rising face (tangency-labs/solidcraft
//! #41953), a convex one's cut carried on through the material under it (#46616).
//!
//! Not upstream (solidcore's). The End of a blend lies on the one end face E at the edge's vertex,
//! carried on as far as the rails need. Where E stops at an inside edge N short of a rail, and
//! a face Q rises from there (an arm's top, level beside the corner and then sloping up), the
//! fill stops on E's plane beside Q with an open ledge between them. A top that falls away
//! instead trims the fill already. What is missing is the blend's own section, along the edge,
//! between E's plane and Q's. A convex blend stops on E's plane the same way, and the part keeps
//! that piece of its section, hanging over the blend's end.
//!
//! The line the two planes meet in cuts the section's triangle of the corner and its two contacts
//! in two, the corner on E's side. Either it leaves one contact on Q's side, where N runs on past
//! the blend's own face, or both, where N cuts the corner off from one wall to the other.
//!
//! [`plan`] finds such ends before the blends are made and measures each one's piece; the
//! application makes the blends and joins it on, or cuts it off. It is planned only where all the
//! faces are flat, three edges meet at the edge's end and at each end of N on a wall, and the rail
//! meets Q's plane on Q's own edge with the wall: a second bend within the width leaves the blend
//! as it is made.

use crate::blend::carried_face::plane_normal;
use crate::blend::fill_past_flat::{across, normal_on, of_face_first, others_at};
use crate::blend::fillet_section::section::{GnSectionFsg, GN_THUMBWEIGHT_EQUAL_AREA};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::straight_wedge::{flat_wedge, StraightWedge, CORNER};
use crate::curve::curve::p2::CurveKind;
use crate::geom::extent3d::Extent3d;
use crate::math::det;
use crate::query::api_queries::edge_closest_point;
use crate::query::api_queries::{closest_on_faces, face_reach_box};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::query::face::p1::linear_face_surface_box;
use crate::surface::surface::SurfaceKind;
use crate::topology::{edge, face, BrepId, EdgeId, FaceId, VertexId};
use crate::{Brep, Kernel, Point3, Result, Vec3};

const OP: &str = "blend::fill_up_rise::plan";

/// How far the piece's wedge between the two planes may open: the least cosine of half its
/// angle. A face that rises back over the end face further than this is not planned.
const OPENS: f64 = 0.1;

/// The arc of a round's section: about `axis` from `reference`, `radius` from `centre`, as far as
/// `end` (radians).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SectionArc {
    /// Its centre.
    pub centre: Point3,
    /// The unit axis it turns about.
    pub axis: Vec3,
    /// The unit direction from the centre to its start.
    pub reference: Vec3,
    /// Its radius.
    pub radius: f64,
    /// How far it turns.
    pub end: f64,
}

/// The blend whose ends [`plan`] looks at, its sizes as the application gives them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Across {
    /// Rounds by their radii.
    Round,
    /// Circular rounds by the widths of their chords.
    Chord,
    /// Curvature-continuous rounds of the equal-area section, by the radii of the balls whose area
    /// they take off.
    Curvature,
    /// Chamfers at equal distances.
    Chamfer,
}

/// How a blend's section runs from its contact with one face to the one with the other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SectionCurve {
    /// A chamfer's: straight.
    Chord,
    /// A circular round's.
    Arc(SectionArc),
    /// A curvature-continuous round's of this size: the application makes that round on a block, so
    /// that the piece's face is the blend's own, fitted alike.
    Smooth(f64),
}

/// What a blend lacks under a face that rises beside its end: the part of the prism of `section`
/// along `along` that lies in the prism of `wedge` along `crease`. A concave blend's fill lacks
/// it; a convex one leaves it on the part. Where that one's end stands level at the edge between the
/// two faces instead of on the end face, the part keeps what hangs over that step, and it is cut off
/// below both planes (`below`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FillUpRise {
    /// Whether the piece is cut off (the blend is convex), not joined on.
    pub cut_off: bool,
    /// The blend's section where its prism starts: the corner, then its contacts with the two
    /// faces.
    pub section: [Point3; 3],
    /// The section from the first contact to the second.
    pub curve: SectionCurve,
    /// The unit direction of the edge, out past its end.
    pub along: Vec3,
    /// How far along it the section's prism runs.
    pub length: f64,
    /// The section of the wedge between the end face's plane and the rising one's, where its
    /// prism starts: a point on the edge between them, then one on each plane.
    pub wedge: [Point3; 3],
    /// For a piece that is cut off, the sections of two prisms in place of the wedge's, which hold
    /// all of the blend's section below the rising face's plane and below the end face's, down into
    /// what the blend has taken off already; `None` where the edge blended is too short for it or
    /// something else of the part stands there.
    pub below: Option<[[Point3; 3]; 2]>,
    /// The unit direction of that edge.
    pub crease: Vec3,
    /// How far along it the wedge's prism runs.
    pub width: f64,
    /// Points of the piece's faces on the end face's plane and on the blend's own face, and of
    /// the blend's edge on the end face's plane: on the blended body's boundary.
    pub on_body: [Point3; 3],
    /// A point inside it: open air in the blended body, or its material where the piece is cut
    /// off.
    pub inside: Point3,
    /// A point of its face that carries the blend on.
    pub on_blend: Point3,
}

/// The share of a piece's volume under which what a body holds of it is nothing but the joins'
/// tolerance.
const LEFTOVER: f64 = 1e-7;

/// Whether `left`, the volume a body still holds of a piece of volume `whole`, is more than the
/// joins' tolerance leaves.
pub fn anything_left(left: f64, whole: f64) -> bool {
    left > LEFTOVER * whole
}

impl FillUpRise {
    /// The section of a block that a round between flat faces is made on to have the piece's own:
    /// the corner and, round it, one and a half times as far as each contact.
    pub fn block(&self) -> [Point3; 4] {
        let [corner, one, two] = self.section;
        let (a, b) = ((one - corner) * 1.5, (two - corner) * 1.5);
        [corner, corner + a, corner + a + b, corner + b]
    }

    /// The ends of that block's edge at the corner, and how near to them an edge of it ends that is
    /// that one.
    pub fn block_edge(&self) -> ([Point3; 2], f64) {
        let [corner, ..] = self.section;
        (
            [corner, corner + self.along * self.length],
            1e-6 * self.length,
        )
    }
}

/// How a section runs between its contacts.
#[derive(Debug, Clone, Copy)]
enum Shape {
    Chord,
    /// A ball's radius and centre.
    Ball(f64, Point3),
    /// The size of a curvature-continuous round and the thumbweight of its section of contact order
    /// 2.
    Smooth(f64, f64),
}

/// The section of a blend of an edge at its corner.
#[derive(Debug, Clone, Copy)]
struct Section {
    corner: Point3,
    into: [Vec3; 2],
    /// From the corner to each contact.
    leg: f64,
    shape: Shape,
}

impl Section {
    /// The section at `corner` of the blend `across` of size `size` in `w`; `None` where its faces
    /// are too nearly one plane or back to back.
    ///
    /// # Errors
    /// Those of a curvature-continuous round's thumbweight.
    fn of(
        k: &Kernel,
        w: &StraightWedge,
        corner: Point3,
        size: f64,
        across: Across,
    ) -> Result<Option<Self>> {
        let into = w.into;
        let [i0, i1] = into;
        let cos = i0.dot(i1);
        let (more, less) = (1.0 + cos, 1.0 - cos);
        if !(more > CORNER && less > CORNER) {
            return Ok(None);
        }
        let half_tangent = (less / more).sqrt();
        let leg = match across {
            Across::Round | Across::Curvature => size / half_tangent,
            // the chord's two ends are a leg from the corner
            Across::Chord => size / (2.0 * less).sqrt(),
            Across::Chamfer => size,
        };
        let shape = match across {
            Across::Round => Shape::Ball(size, corner + (i0 + i1) * (leg / more)),
            Across::Chord => Shape::Ball(leg * half_tangent, corner + (i0 + i1) * (leg / more)),
            // the ball's radii to its contacts stand square to the walls
            Across::Curvature => Shape::Smooth(
                size,
                GnSectionFsg::new(2, GN_THUMBWEIGHT_EQUAL_AREA).thumbweight_at(k, -cos)?,
            ),
            Across::Chamfer => Shape::Chord,
        };
        Ok(leg.is_finite().then_some(Self {
            corner,
            into,
            leg,
            shape,
        }))
    }

    /// The section's curve from its contact on side 0 to the one on side 1, `by` from the section.
    fn curve(&self, by: Vec3) -> Option<SectionCurve> {
        let (radius, centre) = match self.shape {
            Shape::Chord => return Some(SectionCurve::Chord),
            Shape::Smooth(size, _) => return Some(SectionCurve::Smooth(size)),
            Shape::Ball(radius, centre) => (radius, centre),
        };
        let [a, b] = self.into.map(|i| self.corner + i * self.leg - centre);
        let turn = a.cross(b);
        let sine = turn.length();
        (sine > 0.0 && radius > 0.0).then(|| {
            SectionCurve::Arc(SectionArc {
                centre: centre + by,
                axis: turn * (1.0 / sine),
                reference: a * (1.0 / radius),
                radius,
                end: det::atan2(sine, a.dot(b)),
            })
        })
    }

    /// How deep the section is at `at` along its leg on side `side`, along its other leg.
    fn depth(&self, side: usize, at: f64) -> Option<f64> {
        let (&along, &across) = (self.into.get(side)?, self.into.get(1 - side)?);
        let (r, centre) = match self.shape {
            Shape::Chord => return Some(self.leg - at),
            Shape::Smooth(_, w) => {
                return (at >= 0.0 && at <= self.leg)
                    .then(|| self.leg * smooth_depth(w, at / self.leg));
            }
            Shape::Ball(r, centre) => (r, centre),
        };
        let from = self.corner + along * at - centre;
        let half = from.dot(across);
        let disc = half * half - from.dot(from) + r * r;
        (disc >= 0.0).then(|| -half - disc.sqrt())
    }
}

/// How far along its leg, in parts of it, the curvature-continuous section of contact order 2 and
/// thumbweight `w` lies at its parameter `t` from the contact there, and by its symmetry along the
/// other leg at `1 - t` ([`crate::blend::fillet_section`], between two planes): with `q = 1 - t`
///
/// ```text
/// q^3 / (q^3 + t^3) * q (1 - w) / (1 - w q)
/// ```
///
/// It falls from 1 to 0.
fn smooth_part(w: f64, t: f64) -> f64 {
    let q = 1.0 - t;
    let (near, far) = (q * q * q, t * t * t);
    near / (near + far) * q * (1.0 - w) / (1.0 - w * q)
}

/// How far along one leg, in parts of it, that section lies where it is `x` along the other.
fn smooth_depth(w: f64, x: f64) -> f64 {
    let (mut low, mut high) = (0.0, 1.0);
    loop {
        let t = 0.5 * (low + high);
        if t <= low || t >= high {
            return smooth_part(w, 1.0 - t);
        }
        if smooth_part(w, t) > x {
            low = t;
        } else {
            high = t;
        }
    }
}

/// The plane through `at` square to `normal`: how far `p` lies from it along `along`, or `None`
/// where that direction runs in it.
fn up_to(p: Point3, along: Vec3, at: Point3, normal: Vec3) -> Option<f64> {
    let rate = along.dot(normal);
    (rate > CORNER).then(|| (at - p).dot(normal) / rate)
}

/// The pieces the blends `across` of `edges`, of sizes `each`, lack under a face that rises beside
/// their ends; empty where there is none.
///
/// # Errors
/// The kernel's errors from the topology walks and evaluations; a cancel.
pub fn plan(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
    across: Across,
) -> Result<Vec<FillUpRise>> {
    let mut found = Vec::new();
    if edges.len() != each.len() {
        return Ok(found);
    }
    let mut beside_a_rise = Vec::new();
    for (&e, &size) in edges.iter().zip(each) {
        k.check_cancelled(OP)?;
        if may_rise(k, b, e)? {
            beside_a_rise.push((e, size));
        }
    }
    if beside_a_rise.is_empty() {
        return Ok(found);
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(found);
    }
    let tol = (size * 1e-9).max(1e-9);
    for (e, size) in beside_a_rise {
        let Some(w) = flat_wedge(k, b, e, tol)? else {
            continue;
        };
        for at_end in [false, true] {
            let corner = if at_end { w.end } else { w.start };
            let Some(section) = Section::of(k, &w, corner, size, across)? else {
                continue;
            };
            for side in [0, 1] {
                if let Some(p) =
                    past_end(k, b, &w, &section, at_end, side, (edges, each, across), tol)?
                {
                    found.push(p);
                }
            }
        }
    }
    Ok(found)
}

/// Whether an inside edge runs from the far end of one of the end face's edges beside an end of `e`,
/// three edges meeting at both: read from the topology and the edges' convexity alone.
///
/// # Errors
/// The kernel's errors from the topology walks and evaluations.
fn may_rise(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<bool> {
    let (start, end) = edge::start_end_vertices(b, e)?;
    for v in [start, end].into_iter().flatten() {
        let Some(beside) = others_at(b, v, e)? else {
            continue;
        };
        for low in beside {
            let (from, to) = edge::start_end_vertices(b, low)?;
            let Some(far) = [from, to].into_iter().flatten().find(|&o| o != v) else {
                continue;
            };
            for inner in others_at(b, far, low)?.into_iter().flatten() {
                if is_concave_edge(k, b, inner)? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// The piece `w`'s blend of section `section` lacks past its end (`at_end`) or its start, under a
/// face that rises along its face `side`.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one decision, in order
fn past_end(
    k: &mut Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    section: &Section,
    at_end: bool,
    side: usize,
    (edges, each, kind): (&[EdgeId], &[f64], Across),
    tol: f64,
) -> Result<Option<FillUpRise>> {
    let [first, last] = w.vertices;
    let (v, along) = if at_end {
        (last, w.along)
    } else {
        (first, -w.along)
    };
    let at = section.corner;
    let (Some(&wall), Some(&other), Some(&into), Some(&across_it)) = (
        w.faces.get(side),
        w.faces.get(1 - side),
        w.into.get(side),
        w.into.get(1 - side),
    ) else {
        return Ok(None);
    };
    // the end face, between the edge's two faces at its vertex
    let Some(others) = others_at(b, v, w.edge)? else {
        return Ok(None);
    };
    let Some([low, beside]) = of_face_first(b, others, wall)? else {
        return Ok(None);
    };
    let Some(end) = across(b, low, wall)? else {
        return Ok(None);
    };
    if end == other || across(b, beside, other)? != Some(end) {
        return Ok(None);
    }
    let Some(wl) = flat_wedge(k, b, low, tol)?.filter(|wl| !wl.concave) else {
        return Ok(None);
    };
    let [low_first, low_last] = wl.vertices;
    let (far, bend) = if low_first == v {
        (low_last, wl.end)
    } else {
        (low_first, wl.start)
    };
    // the end face stops short of the rail
    let bend_at = (bend - at).dot(into);
    if !(bend_at > tol && bend_at < section.leg - tol) {
        return Ok(None);
    }
    // the rising face, across an inside edge from the end face
    let Some(others) = others_at(b, far, low)? else {
        return Ok(None);
    };
    let Some([up, inner]) = of_face_first(b, others, wall)? else {
        return Ok(None);
    };
    let Some(rising) = across(b, up, wall)? else {
        return Ok(None);
    };
    if [end, other].contains(&rising) || across(b, inner, end)? != Some(rising) {
        return Ok(None);
    }
    if [low, beside, up, inner].iter().any(|e| edges.contains(e)) {
        return Ok(None);
    }
    let Some(wn) = flat_wedge(k, b, inner, tol)?.filter(|wn| wn.concave) else {
        return Ok(None);
    };
    let Some(wu) = flat_wedge(k, b, up, tol)?.filter(|wu| !wu.concave) else {
        return Ok(None);
    };
    let (Some(end_normal), Some(rising_normal)) = (normal_on(&wl, end), normal_on(&wn, rising))
    else {
        return Ok(None);
    };
    let carried = |face: FaceId| {
        let faces = wn.faces.iter().zip(&wn.into);
        faces.into_iter().find(|(&f, _)| f == face).map(|(_, &i)| i)
    };
    let (Some(back), Some(rise)) = (carried(end), carried(rising)) else {
        return Ok(None);
    };
    // the heights, from the section, of the two planes over a point of it
    let heights = |p: Point3| {
        Some([
            up_to(p, along, at, end_normal)?,
            up_to(p, along, bend, rising_normal)?,
        ])
    };
    let contact = at + into * section.leg;
    let past = at + across_it * section.leg;
    let (Some([on_end, on_rising]), Some([past_end, past_rising]), Some([_, corner_rising])) =
        (heights(contact), heights(past), heights(at))
    else {
        return Ok(None);
    };
    // the rising face stands over the end face at the contact on this side
    if on_rising <= on_end + tol {
        return Ok(None);
    }
    // and its edge with the wall runs on past where the rail meets it
    let rail = contact + along * on_rising;
    let top = if wu.vertices.first() == Some(&far) {
        wu.end
    } else {
        wu.start
    };
    if (top - bend).dot(into) <= (rail - bend).dot(into) + tol {
        return Ok(None);
    }
    // and at the other one it lies under it, or stands over it there too: then the edge between
    // the two runs on to the other wall, as it does from this one. Each side finds that end; side
    // 0 plans it
    let bend_past = if past_rising < past_end - tol {
        None
    } else if past_rising > past_end + tol && side == 0 {
        let past_rail = past + along * past_rising;
        let ends = (w, inner, beside, other, rising);
        let Some(bend_past) = bend_on_the_other_wall(k, b, ends, far, past_rail, edges, tol)?
        else {
            return Ok(None);
        };
        let at_bend = (bend_past - at).dot(across_it);
        if !(at_bend > tol && at_bend < section.leg - tol) {
            return Ok(None);
        }
        Some((bend_past, past_rail))
    } else {
        return Ok(None);
    };
    // a point of the section past the bend, half as deep as it is there, and the one on its curve:
    // nearer the contact where the rising face stands over the end face only there
    let mut found = None;
    for share in [0.5, 0.25, 0.1, 0.03, 0.01] {
        let middle = section.leg - (section.leg - bend_at) * share;
        let Some(depth) = section.depth(side, middle) else {
            return Ok(None);
        };
        let within = at + into * middle + across_it * (depth * 0.5);
        let rib = at + into * middle + across_it * depth;
        let (Some(inner), Some(outer)) = (heights(within), heights(rib)) else {
            return Ok(None);
        };
        if depth > tol && [inner, outer].iter().all(|[low, high]| *high > low + tol) {
            found = Some((within, rib, inner, outer));
            break;
        }
    }
    let Some((within, rib, [low_in, high_in], [low_rib, high_rib])) = found else {
        return Ok(None);
    };
    let on_edge = contact + along * on_end;
    // the section's triangle where the rising plane is the higher, the heights over it running
    // straight, in tetrahedra
    let hull: Vec<[Point3; 4]> = if let Some((bend_past, past_rail)) = bend_past {
        let past_edge = past + along * past_end;
        vec![
            [bend, on_edge, rail, past_rail],
            [bend, on_edge, past_edge, past_rail],
            [bend, bend_past, past_edge, past_rail],
        ]
    } else {
        // cut on the line from contact to contact at the share of it where the two are level
        let (over, under) = (on_rising - on_end, past_end - past_rising);
        let share = over / (over + under);
        let cut = contact + (past - contact) * share;
        let level = cut + along * (on_end + (past_end - on_end) * share);
        vec![[bend, on_edge, rail, level]]
    };
    let mut reach = 0.0_f64;
    let mut span = [f64::INFINITY, f64::NEG_INFINITY];
    for (p, h) in [
        (at, 0.0),
        (at, corner_rising),
        (contact, on_end),
        (contact, on_rising),
        (past, past_end),
        (past, past_rising),
    ] {
        reach = reach.max((p + along * h - bend).length());
        let [from, to] = span;
        span = [h.min(from), h.max(to)];
    }
    let open = -back;
    let half = ((1.0 + open.dot(rise)) * 0.5).max(0.0).sqrt();
    if half.is_nan() || half < OPENS || !reach.is_finite() {
        return Ok(None);
    }
    let leg = 2.0 * reach / half;
    let [from, to] = span;
    let inside = within + along * ((low_in + high_in) * 0.5);
    // a piece that is cut off reaches down into what the blend has taken off already, not past the
    // other end of its edge
    if !w.concave && !what_stands_is_square(k, b, w, section.leg, [end, rising], tol)? {
        return Ok(None);
    }
    let (length, below, start, wide) = if w.concave {
        (to - from + 2.0 * reach, None, from - reach, 2.0 * reach)
    } else {
        let floor = hull
            .iter()
            .flatten()
            .fold(0.0_f64, |low, &p| low.min((p - at).dot(along)));
        let edge = (w.end - w.start).length();
        // as deep as nothing stands in the way, such as the foot of a boss the blend went round or
        // another blend's fill
        let mut free = None;
        for share in [1.0, 0.25, 0.05, 0.01] {
            let start = floor - (section.leg * share).min(0.25 * edge);
            let ground = [at, contact, past].map(|p| p + along * start);
            let tops = [
                (at, 0.0, corner_rising),
                (contact, on_end, on_rising),
                (past, past_end, past_rising),
            ];
            let cap = tops.map(|(p, low, high)| p + along * low.max(high).max(start));
            let prism = [ground, cap];
            let mut alone = true;
            for (&e, &size) in edges.iter().zip(each) {
                alone = alone
                    && (e == w.edge
                        || apart(
                            k,
                            b,
                            (w, section.leg),
                            (e, size, kind),
                            prism.as_flattened(),
                            tol,
                        )?);
            }
            if alone && prism_stands_clear(k, b, ground, cap, [wall, other, end, rising], tol)? {
                free = Some(start);
                break;
            }
        }
        let start = free.unwrap_or(floor);
        // all of it lies within this of the bend: a triangle four times as wide and as deep, square
        // to the edge between the faces, its top in one of their planes, holds what is below that
        let all = reach - start;
        let down = wn.along * along.dot(wn.along) - along;
        let under = |up: Vec3| {
            let (_, down) = down.length_and_unit()?;
            let lean = up.cross(down).length();
            let far = 4.0 * all / lean;
            (lean > OPENS).then(|| [bend + up * far, bend - up * far, bend + down * far])
        };
        let below = match (under(rise), under(back)) {
            (Some(rising), Some(end)) if free.is_some() && start > -0.75 * edge => {
                Some([rising, end])
            }
            _ => None,
        };
        (to - start + reach, below, start, 2.0 * all)
    };
    let by = along * start;
    let Some(curve) = section.curve(by) else {
        return Ok(None);
    };
    let made = FillUpRise {
        cut_off: !w.concave,
        section: {
            let [one, two] = section.into.map(|i| at + i * section.leg + by);
            [at + by, one, two]
        },
        curve,
        along,
        length,
        wedge: [bend, bend + open * leg, bend + rise * leg].map(|p| p - wn.along * wide),
        below: below.map(|both| both.map(|corners| corners.map(|p| p - wn.along * wide))),
        crease: wn.along,
        width: 2.0 * wide,
        on_body: [
            within + along * low_in,
            (bend + on_edge + rail) * (1.0 / 3.0),
            rib + along * low_rib,
        ],
        inside,
        on_blend: rib + along * ((low_rib + high_rib) * 0.5),
    };
    for (&e, &size) in edges.iter().zip(each) {
        if e != w.edge
            && !apart(
                k,
                b,
                (w, section.leg),
                (e, size, kind),
                hull.as_flattened(),
                tol,
            )?
        {
            return Ok(None);
        }
    }
    for corners in hull {
        if !stands_clear(k, b, corners, [wall, other, end, rising], tol)? {
            return Ok(None);
        }
    }
    Ok(Some(made))
}

/// Where the inside edge `inner` between the end face and the rising one, from its vertex `far`,
/// ends on the blend's other face: at the far end of the end face's edge `beside` with that face,
/// three edges meeting there, the rising face's own edge with it running on past `rail`. `None`
/// where it is not so, or one of `edges` is among them. The ends given are the blend's wedge,
/// `inner`, `beside`, that other face and the rising one.
///
/// # Errors
/// The kernel's errors from the topology walks and evaluations.
fn bend_on_the_other_wall(
    k: &Kernel,
    b: &mut Brep,
    (w, inner, beside, other, rising): (&StraightWedge, EdgeId, EdgeId, FaceId, FaceId),
    far: VertexId,
    rail: Point3,
    edges: &[EdgeId],
    tol: f64,
) -> Result<Option<Point3>> {
    let (Some(from), Some(to)) = edge::start_end_vertices(b, inner)? else {
        return Ok(None);
    };
    let bend = if from == far { to } else { from };
    let Some(others) = others_at(b, bend, inner)? else {
        return Ok(None);
    };
    let [x, y] = others;
    let up = match (x == beside, y == beside) {
        (true, false) => y,
        (false, true) => x,
        _ => return Ok(None),
    };
    if up == w.edge || edges.contains(&up) || across(b, up, rising)? != Some(other) {
        return Ok(None);
    }
    let Some(wu) = flat_wedge(k, b, up, tol)?.filter(|wu| !wu.concave) else {
        return Ok(None);
    };
    let (at, top) = if wu.vertices.first() == Some(&bend) {
        (wu.start, wu.end)
    } else {
        (wu.end, wu.start)
    };
    let run = top - at;
    let runs_past = run.dot(rail - at) + tol * run.length() < run.dot(run);
    Ok(runs_past.then_some(at))
}

/// Whether all that stands on the two faces of the convex edge of `w`, within the blend's width `leg`
/// of it, stands square to them. The blend keeps a boss there and carries its faces on into the part:
/// one that leans, or a top that does, comes to lie elsewhere there than where the boss stands, so
/// where the boss keeps off the piece says nothing of what the piece would take. `rest` are the two
/// faces at the edge's end.
///
/// # Errors
/// The kernel's errors from the topology walks and evaluations.
fn what_stands_is_square(
    k: &Kernel,
    b: &Brep,
    w: &StraightWedge,
    leg: f64,
    rest: [FaceId; 2],
    tol: f64,
) -> Result<bool> {
    for ((&wall, &out), &into) in w.faces.iter().zip(&w.normals).zip(&w.into) {
        for foot in face::p4::edges(b, wall, None, false, None)? {
            if foot == w.edge {
                continue;
            }
            let Some(beside) = across(b, foot, wall)? else {
                return Ok(false);
            };
            if w.faces.contains(&beside) || rest.contains(&beside) {
                continue;
            }
            // a bent edge comes no nearer between two of its points than they are apart
            let points = points_on(k, b, foot)?;
            let pairs = points.iter().zip(points.iter().skip(1));
            let apart = pairs.fold(0.0_f64, |most, (&p, &q)| most.max((q - p).length()));
            let straight = match edge::curve(b, foot)? {
                Some(c) => matches!(c.kind(), CurveKind::Line(_)),
                None => false,
            };
            let off = points
                .iter()
                .fold(f64::INFINITY, |off, &p| off.min((p - w.start).dot(into)));
            if off - if straight { 0.0 } else { apart } >= leg - tol {
                continue;
            }
            let edges = face::p4::edges(b, beside, None, false, None)?;
            // (a dome has no edge but its foot)
            let mut stands = edges.len() == 1;
            for &e in &edges {
                stands = stands
                    || points_on(k, b, e)?
                        .iter()
                        .any(|&p| (p - w.start).dot(out) > tol);
            }
            if stands && !runs_along(k, b, beside, out, tol)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// How many spans of an edge [`points_on`] gives the ends of.
const SPANS: u32 = 32;

/// Points along the edge `e`, its ends among them.
fn points_on(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Vec<Point3>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(Vec::new());
    };
    let interval = b.edge(e)?.interval;
    (0..=SPANS)
        .map(|i| curve.evaluate_point(k, interval.evaluate(f64::from(i) / f64::from(SPANS))))
        .collect()
}

/// Whether the face `f` is a flat or a cylinder that runs along `way`.
fn runs_along(k: &Kernel, b: &Brep, f: FaceId, way: Vec3, tol: f64) -> Result<bool> {
    if let Some(normal) = plane_normal(k, b, f, tol)? {
        return Ok(normal.dot(way).abs() <= CORNER);
    }
    let Some(surface) = face::p2::surface(b, f)? else {
        return Ok(false);
    };
    let SurfaceKind::Cone(cone) = surface.kind() else {
        return Ok(false);
    };
    let axis = cone.rev().position().z_axis().unitize();
    Ok(cone.is_cylinder() && axis.is_ok_and(|axis| axis.cross(way).length() <= CORNER))
}

/// Whether the blend `size` of the picked edge `e` keeps off the hull of `corners`. Between flat
/// faces what it takes or fills lies in the prism of its corner and two contacts, run on past the
/// edge's ends by the length of a leg: it keeps off where one side of that prism has all the
/// corners beyond it. Of any other edge, where the edge is further off than four sizes, the
/// contacts of a round between faces 28 degrees apart. The fill of a concave edge on a face that the
/// blend of the convex edge of `own`, `own_leg` wide, takes off under it follows that one down
/// behind the face ([`fill_keeps_off`]).
///
/// # Errors
/// The kernel's errors from the topology walks, evaluations and distances.
fn apart(
    k: &Kernel,
    b: &mut Brep,
    (own, own_leg): (&StraightWedge, f64),
    (e, size, kind): (EdgeId, f64, Across),
    corners: &[Point3],
    tol: f64,
) -> Result<bool> {
    let flat = flat_wedge(k, b, e, tol)?;
    let section = match &flat {
        Some(w) => Section::of(k, w, w.start, size, kind)?,
        None => None,
    };
    let (Some(w), Some(section)) = (flat, section) else {
        for &c in corners {
            let off = edge_closest_point(k, b, e, c)?.closest.distance;
            let spread = corners
                .iter()
                .fold(0.0_f64, |r, &o| r.max((o - c).length()));
            if off <= 4.0 * size + spread {
                return Ok(false);
            }
        }
        return Ok(true);
    };
    if w.concave && !own.concave {
        for (side, (face, into)) in w.faces.iter().zip(&w.into).enumerate() {
            let shared = own.faces.iter().zip(&own.into).find(|(f, _)| *f == face);
            let Some((_, &own_into)) = shared else {
                continue;
            };
            let past = w.along * section.leg;
            let stays = [w.start - past, w.end + past].iter().all(|&end| {
                [end, end + *into * section.leg]
                    .iter()
                    .all(|&p| (p - own.start).dot(own_into) >= own_leg - tol)
            });
            if !stays {
                return fill_keeps_off(k, b, &w, &section, side, corners, tol);
            }
        }
    }
    let ([i0, i1], [n0, n1]) = (w.into, w.normals);
    let length = (w.end - w.start).length();
    // on the side of each face the blend lies on: out of a concave edge's, into a convex one's
    let side = if w.concave { -1.0 } else { 1.0 };
    let beyond = |direction: Vec3, reach: f64| {
        corners
            .iter()
            .all(|&c| (c - w.start).dot(direction) >= reach - tol)
    };
    Ok(beyond(n0 * side, 0.0)
        || beyond(n1 * side, 0.0)
        || beyond(i0 + i1, section.leg * (1.0 + i0.dot(i1)))
        || beyond(w.along, length + section.leg)
        || beyond(-w.along, section.leg))
}

/// Whether the fill of `w`'s blend of section `section` keeps off the hull of `corners` also where
/// its face `side` is taken off beside it. The ball that rolls in `w` touches the other face, so
/// its fill stays within the ball's width of that one (a chamfer's within twice its leg), and no
/// further behind the face `side`. Past an end of the edge it runs on to the one flat face that
/// bounds it there, however that leans; where that is not one flat face, nothing is known of it.
///
/// # Errors
/// The kernel's errors from the topology walks and evaluations.
fn fill_keeps_off(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    section: &Section,
    side: usize,
    corners: &[Point3],
    tol: f64,
) -> Result<bool> {
    let (Some(&wall), Some(&out), Some(&into), Some(&up), Some(&off)) = (
        w.faces.get(side),
        w.normals.get(side),
        w.into.get(side),
        w.into.get(1 - side),
        w.normals.get(1 - side),
    ) else {
        return Ok(false);
    };
    let wide = 2.0
        * match section.shape {
            Shape::Chord => section.leg,
            Shape::Ball(radius, _) | Shape::Smooth(radius, _) => radius,
        };
    let beyond = |from: Point3, direction: Vec3, reach: f64| {
        corners
            .iter()
            .all(|&c| (c - from).dot(direction) >= reach - tol)
    };
    if beyond(w.start, off, wide) {
        return Ok(true);
    }
    // the fill's section lies within these four, and the same behind the wall
    let along_wall = into * (wide / into.dot(off));
    let along_side = up * wide.max(section.leg);
    let around = [Vec3::ZERO, along_wall, along_side, along_wall + along_side];
    let [first, last] = w.vertices;
    for (v, at, along) in [(first, w.start, -w.along), (last, w.end, w.along)] {
        let Some(others) = others_at(b, v, w.edge)? else {
            continue;
        };
        let Some([_, turn]) = of_face_first(b, others, wall)? else {
            continue;
        };
        let Some(t) = flat_wedge(k, b, turn, tol)? else {
            continue;
        };
        let end = t.faces.iter().zip(&t.normals);
        let end = end.into_iter().find(|(f, _)| !w.faces.contains(f));
        let Some(&normal) = end.map(|(_, normal)| normal) else {
            continue;
        };
        let rate = along.dot(normal);
        if rate.abs() <= CORNER {
            continue;
        }
        let past = around
            .iter()
            .flat_map(|&by| [by, by - out * wide])
            .fold(0.0_f64, |past, by| past.max(-by.dot(normal) / rate));
        if beyond(at, along, past) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// How many times the piece is halved at most, and how many parts of it are measured at once,
/// before [`stands_clear`] leaves the piece out.
const HALVINGS: usize = 24;
const PARTS: usize = 2048;

/// [`stands_clear`] of the prism between the triangles `ground` and `cap`, in three tetrahedra.
///
/// # Errors
/// Those of [`stands_clear`].
fn prism_stands_clear(
    k: &mut Kernel,
    b: &mut Brep,
    ground: [Point3; 3],
    cap: [Point3; 3],
    own: [FaceId; 4],
    tol: f64,
) -> Result<bool> {
    let ([p, q, r], [u, v, w]) = (ground, cap);
    for corners in [[p, q, r, w], [p, q, v, w], [p, u, v, w]] {
        if !stands_clear(k, b, corners, own, tol)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether no face of the body but `own` reaches the tetrahedron `corners`, so nothing stands in
/// it and no opening of the four lies beside it. A face is clear of a part of it when it is
/// further from the part's middle than its corners are; a part that is not known to be clear is
/// halved across its longest edge.
///
/// # Errors
/// The kernel's errors from the boxes and the distances; a cancel.
fn stands_clear(
    k: &mut Kernel,
    b: &mut Brep,
    corners: [Point3; 4],
    own: [FaceId; 4],
    tol: f64,
) -> Result<bool> {
    let bounds = corners.iter().fold(Extent3d::new(), |mut all, &c| {
        all.add_point(c);
        all
    });
    let mut parts: Vec<(FaceId, [Point3; 4])> = Vec::new();
    for f in b.face_list().to_vec() {
        k.check_cancelled(OP)?;
        if own.contains(&f) {
            continue;
        }
        let mut reach = face_reach_box(k, b, f)?;
        // a face straight one way can bulge between its edges, out of the box they give
        if let Some(surface) = linear_face_surface_box(k, b, f)? {
            reach = reach.union(&surface);
        }
        if reach.min_distance_squared(&bounds) <= tol * tol {
            parts.push((f, corners));
        }
    }
    for _ in 0..HALVINGS {
        if parts.is_empty() {
            return Ok(true);
        }
        if parts.len() > PARTS {
            return Ok(false);
        }
        k.check_cancelled(OP)?;
        let middle = |[p, q, r, s]: [Point3; 4]| (p + q + r + s) * 0.25;
        let asked: Vec<_> = parts.iter().map(|&(f, part)| (f, middle(part))).collect();
        let measured = closest_on_faces(k, b, BrepId::from_index(0), &asked)?;
        if measured.len() != parts.len() {
            return Ok(false);
        }
        let mut left = Vec::new();
        for (&(f, part), m) in parts.iter().zip(&measured) {
            let Ok(m) = m else {
                return Ok(false);
            };
            if m.distance <= tol {
                return Ok(false);
            }
            let at = middle(part);
            let reach = part.iter().fold(0.0_f64, |r, &c| r.max((c - at).length()));
            if m.distance <= reach + tol {
                left.extend(halves(part).map(|half| (f, half)));
            }
        }
        parts = left;
    }
    Ok(parts.is_empty())
}

/// The tetrahedron cut in two through the middle of its longest edge.
fn halves(part: [Point3; 4]) -> [[Point3; 4]; 2] {
    let [p, q, r, s] = part;
    let turned = [
        [p, q, r, s],
        [p, r, q, s],
        [p, s, q, r],
        [q, r, p, s],
        [q, s, p, r],
        [r, s, p, q],
    ];
    let [mut longest, ..] = turned;
    let length = |[a, b, ..]: [Point3; 4]| (b - a).length();
    for t in turned {
        if length(t) > length(longest) {
            longest = t;
        }
    }
    let [a, b, c, d] = longest;
    let m = (a + b) * 0.5;
    [[a, m, c, d], [m, b, c, d]]
}

/// The faces of `piece`, `fill`'s piece as a body, that carry the blend on.
///
/// # Errors
/// The kernel's errors from the distances.
pub fn on_blend(k: &mut Kernel, piece: &mut Brep, fill: &FillUpRise) -> Result<Vec<FaceId>> {
    let faces = piece.face_list().to_vec();
    let asked: Vec<_> = faces.iter().map(|&f| (f, fill.on_blend)).collect();
    let measured = closest_on_faces(k, piece, BrepId::from_index(0), &asked)?;
    let near = 1e-6 * fill.width;
    Ok(faces
        .into_iter()
        .zip(measured)
        .filter(|(_, m)| m.as_ref().is_ok_and(|m| m.distance <= near))
        .map(|(f, _)| f)
        .collect())
}
