//! The face, width, depth and ends of a weld that fills the corner two walls of one part leave open
//! ([`super::notch_pair`]), laid on its flush fill (#24180 W112 step 4): the skin over each wall's
//! end rises (Convex, Blended) or dips (Concave) from the wall's end to the crease between them.

use cad_geom::det::DetMath;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, Contour, FillNote, FillOptions, extrude_planar_regions};

use super::{
    BLEND_OVERLAP, BuiltWeld, FACE_HEIGHT, Result, WeldNotice, contour, cross, dot, edge_end_of, end_shapes, lengths, lowered_face, passes_of, size,
    vadd, vscale, vsub, vunit, wants_passes,
};
use crate::weld::WeldSettings;
use crate::weld_edge::{EdgeEnd, EdgeNotice, EdgeRefusal, FLUSH_MARK, end_tool, proposed_height};
use crate::weld_groove::{ALLOWANCE, GrooveRefusal, fill_from_root, lowest, weld_note, zone_tolerance};

type P2 = [f64; 2];
type P3 = [f64; 3];

/// Widths and depths told as different from these on (mm).
const SAME: f64 = 1e-3;

/// The open corner: its seam runs along `axes[2]`, the section lies in the first two.
pub(super) struct Corner {
    pub axes: [P3; 3],
    /// The two wall ends' outward normals, and their points.
    pub normals: [P3; 2],
    pub ends: [Vec<P3>; 2],
    /// Each wall end's edge on the inside of the corner, where the groove between the ends has its root.
    pub inner: [P3; 2],
    /// The way each wall runs on past its end.
    pub ways: [P3; 2],
    /// The stretches of the seam where both ends stand, in order.
    pub stretches: Vec<[f64; 2]>,
    /// The thinner wall's sheet, and a length past the corner every way.
    pub sheet: f64,
    pub past: f64,
}

/// A wall in the section: its end's outer and inner edge, the way it runs on from there, the way out of it.
#[derive(Clone, Copy)]
struct Side {
    toe: P2,
    inner: P2,
    along: P2,
    out: P2,
}

/// The two walls in the section, and where their outer faces meet.
struct Section {
    sides: [Side; 2],
    tip: P2,
    /// From the tip, how a face raised by 1 on both walls moves it.
    lift: P2,
    /// The stretch of the seam where both ends' outer edges stand.
    stands: [f64; 2],
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Flat,
    Convex,
    Concave,
    Blended,
}

fn dot2(a: P2, b: P2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

/// `a + b k`
fn on(a: P2, b: P2, k: f64) -> P2 {
    [a[0] + b[0] * k, a[1] + b[1] * k]
}

fn unit2(a: P2) -> Option<P2> {
    let l = dot2(a, a).sqrt();
    (l > 1e-9).then(|| [a[0] / l, a[1] / l])
}

fn line(a: P2, b: P2) -> Seg2 {
    Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) }
}

/// The arc about `centre` from `a` to `b`, the short way round.
fn arc(centre: P2, a: P2, b: P2) -> Seg2 {
    use std::f64::consts::{PI, TAU};
    let (u, v) = (on(a, centre, -1.0), on(b, centre, -1.0));
    let (start, end) = (u[1].det_atan2(u[0]), v[1].det_atan2(v[0]));
    let turn = end - start;
    let sweep = if turn > PI {
        turn - TAU
    } else if turn < -PI {
        turn + TAU
    } else {
        turn
    };
    Seg2::Arc { center: Vec2::new(centre[0], centre[1]), radius: dot2(u, u).sqrt(), start, sweep }
}

fn backwards(seg: Seg2) -> Seg2 {
    match seg {
        Seg2::Line { a, b } => Seg2::Line { a: b, b: a },
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center, radius, start: start + sweep, sweep: -sweep },
        other => other,
    }
}

/// Over a side, its toe moved `back` onto the wall: the face from there to the crease `rise` out
/// (inwards below 0), level at the crease, at an angle at the toe (Blended: level there too, ISO
/// 2553:2019 Table 3 No. 4).
fn skin(side: Side, back: f64, crease: P2, rise: f64, blended: bool) -> Vec<Seg2> {
    let toe = on(side.toe, side.along, -back);
    let run = dot2(on(crease, toe, -1.0), side.along);
    let (h, way) = (rise.abs(), if rise < 0.0 { on([0.0; 2], side.out, -1.0) } else { side.out });
    let chord = run * run + h * h;
    if blended {
        let radius = chord / (4.0 * h);
        let middle = on(on(toe, side.along, run / 2.0), way, h / 2.0);
        return vec![arc(on(toe, way, radius), toe, middle), arc(on(crease, way, -radius), middle, crease)];
    }
    vec![arc(on(crease, way, -chord / (2.0 * h)), toe, crease)]
}

impl Corner {
    fn section(&self) -> Option<Section> {
        let [x, y, d] = self.axes;
        let flat = |p: P3| [dot(p, x), dot(p, y)];
        let long = self.stretches.iter().map(|[a, b]| b - a).fold(0.0, f64::max);
        let side = |k: usize| -> Option<(Side, [f64; 2])> {
            let along = unit2(flat(self.ways[k]))?;
            let out = [-along[1], along[0]];
            let out = if dot2(out, flat(self.normals[1 - k])) < 0.0 { on([0.0; 2], out, -1.0) } else { out };
            let level = |p: &P3| dot2(flat(*p), out);
            let top = self.ends[k].iter().map(level).fold(f64::NEG_INFINITY, f64::max);
            let edge: Vec<&P3> = self.ends[k].iter().filter(|p| top - level(p) < 1e-6).collect();
            let ts = edge.iter().map(|p| dot(**p, d));
            let stands = [ts.clone().fold(f64::INFINITY, f64::min), ts.fold(f64::NEG_INFINITY, f64::max)];
            // (an outer edge that does not run along the seam has no one toe)
            (stands[1] - stands[0] > long / 2.0).then_some(())?;
            Some((Side { toe: flat(**edge.first()?), inner: flat(self.inner[k]), along, out }, stands))
        };
        let ((p, on_p), (q, on_q)) = (side(0)?, side(1)?);
        let turn = dot2(p.along, q.out);
        if turn < 1e-6 {
            return None;
        }
        let tip = on(p.toe, p.along, dot2(on(q.toe, p.toe, -1.0), q.out) / turn);
        let lift = on([0.0; 2], on(p.out, q.out, 1.0), 1.0 / (1.0 + dot2(p.out, q.out)));
        let short = |s: Side| dot2(on(tip, s.toe, -1.0), s.along) < 1e-6;
        (!short(p) && !short(q)).then_some(Section { sides: [p, q], tip, lift, stands: [on_p[0].max(on_q[0]), on_p[1].min(on_q[1])] })
    }

    fn prism(&self, segs: Vec<Seg2>, [t0, t1]: [f64; 2]) -> Option<Body> {
        let [x, y, d] = self.axes;
        let frame = Plane { origin: Vec3::from(vscale(d, t0)), x: Vec3::from(x), y: Vec3::from(y) };
        extrude_planar_regions(&frame, &[Region2 { outer: Loop2 { segs }, holes: Vec::new() }], 0.0, t1 - t0).ok()
    }

    /// The flush fill `fill` with the face, width and depth `s` asks for. What cannot be laid is
    /// told, the fill kept as it was. `beyond`: a body with what stands past a plane cut off.
    pub(super) fn faced(
        &self,
        s: &WeldSettings,
        mut fill: Body,
        beyond: &dyn Fn(Body, P3, P3) -> Option<Body>,
        told: &mut Vec<WeldNotice>,
    ) -> Result<Body> {
        let edge = s.weld_type == "edge";
        let shape = match s.face.as_str() {
            _ if s.blend_toes => Shape::Blended,
            "convex" => Shape::Convex,
            "concave" => Shape::Concave,
            _ => Shape::Flat,
        };
        let depth = if !edge && s.penetration == "partial" { Some(size(s, "s")?) } else { None };
        let width = s.size.get("w").copied().filter(|_| edge);
        // (a butt weld's are laid once its face is: [`in_passes`])
        if edge && wants_passes(s) {
            told.push(WeldNotice::PassesNotShown);
        }
        // (a flush fill is one from either side, as a relief's)
        if ((shape != Shape::Flat || depth.is_some()) && (s.both_sides || s.side == "other")) || (!edge && s.root != "as_welded") {
            told.push(WeldNotice::OtherSideNotBuilt { why: "a filled corner is flush on its inside for now".to_owned() });
        }
        if shape == Shape::Flat && depth.is_none() && width.is_none() {
            return Ok(fill);
        }
        let flush = |what: &str| WeldNotice::Curved(format!("{what} could not be laid on this corner: the weld is drawn without it."));
        let Some(section) = self.section() else {
            told.push(flush("The weld's face, width or depth"));
            return Ok(fill);
        };
        let Section { sides, tip, lift, stands } = section;
        let raised = matches!(shape, Shape::Convex | Shape::Blended);

        // how far each toe lies back on its wall: a butt weld's blended toes by its overlap (T142),
        // an edge weld asked wider than the opening by what makes it as wide
        let across = on(sides[0].toe, sides[1].toe, -1.0);
        let open = dot2(across, across).sqrt();
        let mut back = if !edge && shape == Shape::Blended { s.overlap.unwrap_or(BLEND_OVERLAP).max(0.0) } else { 0.0 };
        if let Some(asked) = width {
            if asked > open + SAME && raised {
                let apart = on(sides[0].along, sides[1].along, -1.0);
                let (a, b) = (dot2(apart, apart), dot2(across, apart));
                back = (b + (b * b + a * (asked * asked - open * open)).sqrt()) / a;
            } else if asked > open + SAME {
                told.push(WeldNotice::Edge(EdgeNotice::Wider { asked, spans: open }));
            } else if asked < open - SAME {
                told.push(WeldNotice::Curved(format!(
                    "The weld is asked {asked:.2} mm wide, but the walls' ends stand {open:.2} mm apart round the corner: it is as wide as that."
                )));
            }
        }

        let (h, c) = (s.size.get("h").copied(), s.size.get("c").copied().filter(|_| edge));
        let asked = match shape {
            Shape::Flat => 0.0,
            Shape::Concave => c.or(h).unwrap_or(FACE_HEIGHT),
            _ => h.or(c).unwrap_or_else(|| {
                let toes = [0, 1].map(|k| on(sides[k].toe, sides[k].along, -back));
                let wide = on(toes[0], toes[1], -1.0);
                if edge { proposed_height(dot2(wide, wide).sqrt()) } else { FACE_HEIGHT }
            }),
        };
        if shape != Shape::Flat && h.zip(c).is_some_and(|(h, c)| (h - c).abs() > SAME) {
            told.push(WeldNotice::Curved(format!(
                "The weld's face starts flush with both walls at this corner: its height and its bulge or dip are one size there, {asked:.2} mm."
            )));
        }
        // the most that fits: no arc steeper than a quarter circle, and a dip leaves the edge
        // weld's flush mark over the sheet
        let run = sides.map(|side| dot2(on(tip, side.toe, -1.0), side.along)).into_iter().fold(f64::INFINITY, f64::min);
        let slope = dot2(lift, sides[0].along);
        let most = if shape == Shape::Concave {
            (run / (1.0 + slope)).min(self.sheet - FLUSH_MARK).max(0.0)
        } else if slope < 1.0 - 1e-9 {
            (run + back) / (1.0 - slope)
        } else {
            f64::INFINITY
        };
        let height = asked.min(most);
        let lower = asked > most + 1e-9;

        let d = self.axes[2];
        let far = self.past;
        let ts = self.ends.iter().flatten().map(|p| dot(*p, d));
        let whole = [ts.clone().fold(f64::INFINITY, f64::min) - far, ts.fold(f64::NEG_INFINITY, f64::max) + far];
        // the two walls in the order that makes a loop from the first's toe over the crease to the
        // second's counter-clockwise, its inside behind the skin (`within`) or in front of it
        let ordered = |within: bool| {
            let [p, q] = sides;
            let left = p.along[0] * p.out[1] - p.along[1] * p.out[0] > 0.0;
            if left == within { [q, p] } else { [p, q] }
        };
        // a depth is the lowest part of the groove between the walls' ends, from its root up, the face on that, as
        // between two sheets ([`lowest`]; w566)
        if let Some(depth) = depth {
            let [right, left] = ordered(true).map(|side| [line(side.toe, side.inner)]);
            let options = |face: Contour| FillOptions { face, second_face: None, depth: Some(depth), run_out: None };
            let filled = |face: Contour| fill_from_root([&left, &right], None, &options(face), true);
            let face = if s.blend_toes { Contour::ConvexBlended { height: asked, overlap: back } } else { contour(s) };
            let tol = zone_tolerance()? * ALLOWANCE;
            if lowest([&left, &right], None, &options(face), tol).is_none() {
                told.push(WeldNotice::Curved(format!(
                    "The depth asked, {depth:.2} mm, reaches the walls' outer edges: the corner is filled right through."
                )));
            } else {
                let mut low = filled(face);
                if let Err(GrooveRefusal::Fill { why, fit }) = &low
                    && let Some((lower, notice)) = lowered_face(face, why, *fit)
                {
                    low = filled(lower);
                    told.extend(notice);
                }
                let low = low?;
                // (a dip is told where it is lowered alone, as on the whole corner)
                let notes = low.notes.iter().filter(|note| !matches!(note, FillNote::BelowToes { .. }));
                told.extend(notes.map(|note| WeldNotice::Groove(weld_note(note, tol))));
                let part = self.prism(low.region.outer.segs, whole);
                match part.and_then(|part| solidcraft_kernel::boolean(&fill, &part, BoolOp::Intersect).ok().flatten()) {
                    Some(part) => return Ok(part),
                    None => told.push(flush("The partial penetration")),
                }
            }
        }
        // from one toe over the crease to the other
        let face = |[p, q]: [Side; 2], rise: f64| {
            let crease = on(tip, lift, rise);
            let mut segs = skin(p, back, crease, rise, shape == Shape::Blended);
            segs.extend(skin(q, back, crease, rise, shape == Shape::Blended).into_iter().rev().map(backwards));
            segs
        };
        if shape == Shape::Concave && height > 1e-6 {
            let [p, q] = ordered(false);
            let mut segs = face([p, q], -height);
            let corners = [q.toe, on(q.toe, q.out, far), on(tip, lift, far), on(p.toe, p.out, far), p.toe];
            segs.extend(corners.windows(2).map(|w| line(w[0], w[1])));
            match self.prism(segs, whole).and_then(|tool| solidcraft_kernel::boolean(&fill, &tool, BoolOp::Cut).ok().flatten()) {
                Some(dipped) => {
                    fill = dipped;
                    if lower {
                        told.push(WeldNotice::Curved(format!(
                            "A concave face {asked:.2} mm deep does not fit on this corner of a {:.2} mm sheet: it dips {height:.2} mm, the most that fits.",
                            self.sheet
                        )));
                    }
                }
                None => told.push(flush("The concave face")),
            }
        } else if shape == Shape::Concave {
            told.push(flush("The concave face"));
        }
        if raised && height > 1e-6 {
            let order = ordered(true);
            let mut segs = face(order, height);
            // back along the walls' faces and under the flush fill's corner
            let [p, q] = order;
            let mut corners = vec![on(q.toe, q.along, -back), q.toe, p.toe, on(p.toe, p.along, -back)];
            if back <= 1e-9 {
                corners = vec![q.toe, p.toe];
            }
            segs.extend(corners.windows(2).map(|w| line(w[0], w[1])));
            match self.capped(&fill, &segs, stands, whole, beyond) {
                Some(proud) => {
                    fill = proud;
                    if lower {
                        told.push(WeldNotice::FaceHeightReduced { asked, height });
                    }
                }
                None => told.push(flush("The weld's raised face")),
            }
        }
        Ok(fill)
    }

    /// `fill` joined with the section `segs` run along each stretch of the seam: at the seam's ends
    /// cut by the planes the fill itself ends in (a leaning wall's rim and foot, a slanted relief),
    /// else as far as both ends' outer edges stand.
    fn capped(&self, fill: &Body, segs: &[Seg2], stands: [f64; 2], whole: [f64; 2], beyond: &dyn Fn(Body, P3, P3) -> Option<Body>) -> Option<Body> {
        let d = self.axes[2];
        let edges = fill.edge_faces_and_points();
        let points: Vec<P3> = edges.iter().flat_map(|(_, ps)| ps.iter().map(|v| [v.x, v.y, v.z])).collect();
        let mut stop = stands;
        let mut planes: Vec<(P3, P3)> = Vec::new();
        for (k, sign) in [(0, -1.0), (1, 1.0)] {
            let last = points.iter().map(|p| sign * dot(*p, d)).fold(f64::NEG_INFINITY, f64::max);
            let mut level = f64::INFINITY;
            let mut slanted = Vec::new();
            for f in 0..fill.face_count() {
                let Some(n) = fill.face_plane_normal(f).ok().flatten().map(|n| n.value) else { continue };
                let square = sign * dot(n, d);
                let of_face = edges.iter().filter(|(fs, _)| fs.contains(&(f as u32))).flat_map(|(_, ps)| ps.iter().map(|v| [v.x, v.y, v.z]));
                let Some(at) = of_face.max_by(|p, q| (sign * dot(*p, d)).total_cmp(&(sign * dot(*q, d)))) else { continue };
                let t = sign * dot(at, d);
                if square <= 0.3 || t < last - self.past {
                    continue;
                }
                if square > 1.0 - 1e-9 { level = level.min(t) } else { slanted.push((at, n)) }
            }
            if level.is_finite() {
                stop[k] = sign * level;
            } else if !slanted.is_empty() {
                stop[k] = whole[k];
            }
            planes.extend(slanted);
        }
        let mut out = fill.clone();
        let n = self.stretches.len();
        for (i, &[t0, t1]) in self.stretches.iter().enumerate() {
            let t0 = if i == 0 { stop[0] } else { t0 };
            let t1 = if i + 1 == n { stop[1] } else { t1 };
            if t1 - t0 < 1e-6 {
                continue;
            }
            let mut cap = self.prism(segs.to_vec(), [t0, t1])?;
            for &(at, normal) in &planes {
                cap = beyond(cap, at, normal)?;
            }
            out = solidcraft_kernel::boolean(&out, &cap, BoolOp::Union).ok().flatten()?;
        }
        Some(out)
    }
}

/// `s` as it is laid across a cutout too wide for a weld to bridge, where the walls of `sheet` themselves are carried on:
/// all through them, in no passes, its face as high as over one sheet where no height is asked.
pub(super) fn across_wide(s: &WeldSettings, sheet: f64, told: &mut Vec<WeldNotice>) -> WeldSettings {
    let mut own = s.clone();
    if s.weld_type == "butt" && s.penetration == "partial" {
        own.penetration = WeldSettings::default().penetration;
        let text = "Partial penetration is not laid across so wide a cutout: the walls are carried on as thick as they are.";
        told.push(WeldNotice::Curved(text.to_owned()));
    }
    if s.weld_type == "edge" && !s.size.contains_key("h") && !s.size.contains_key("c") {
        own.size.insert("h".to_owned(), proposed_height(sheet));
    }
    if wants_passes(s) && s.weld_type == "butt" {
        told.push(WeldNotice::PassesNotShown);
    }
    own
}

/// The butt weld `built` in the corner, whose seam runs along the unit `d` and whose walls' ends face
/// `normals`, in its passes, as any groove: the two ends are the groove's sides, its root is where they come
/// nearest, inside, and it is built up out of the corner. Each run of a seam that a cutout parts by itself.
pub(super) fn in_passes(s: &WeldSettings, mut built: BuiltWeld, d: P3, normals: [P3; 2]) -> Result<BuiltWeld> {
    if s.weld_type != "butt" {
        return Ok(built);
    }
    let (Some(fill), Some(y)) = (built.bodies.first().cloned(), vunit(vadd(normals[0], normals[1]))) else { return Ok(built) };
    // (x × y = d, the way the weld runs)
    let x = cross(y, d);
    let (mut bodies, mut any) = (Vec::new(), false);
    for run in fill.lumps().ok().filter(|l| !l.is_empty()).unwrap_or_else(|| vec![fill.clone()]) {
        let origin = run.edge_faces_and_points().iter().find_map(|(_, ps)| ps.first().copied()).unwrap_or_else(|| Vec3::from([0.0; 3]));
        let frame = Plane { origin, x: Vec3::from(x), y: Vec3::from(y) };
        let section = |frame: &Plane| crate::weld_passes::Section::straight(&run, frame);
        let laid = passes_of(s, &frame, &section, None, &mut built.notices)?.filter(|passes| !passes.is_empty());
        any |= laid.is_some();
        bodies.extend(laid.unwrap_or_else(|| vec![run.clone()]));
    }
    if any {
        built.bodies = bodies;
    }
    Ok(built)
}

/// The corner weld `built`, whose seam runs along the unit `d` and whose walls' ends face `normals`,
/// with the ends an edge weld or a fillet asks for: tapered or rounded over its whole depth.
pub(super) fn ended(s: &WeldSettings, parts: &[(&str, &Body)], built: BuiltWeld, d: P3, normals: [P3; 2]) -> Result<BuiltWeld> {
    ended_where(s, parts, built, d, normals, [true; 2])
}

/// [`ended`], but only where the seam really ends, at its end back along `d` and on along it: at the other it runs on into the weld of
/// the corner under it.
pub(super) fn ended_where(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    mut built: BuiltWeld,
    d: P3,
    normals: [P3; 2],
    really: [bool; 2],
) -> Result<BuiltWeld> {
    let ends = end_shapes(s).map(edge_end_of);
    if !matches!(s.weld_type.as_str(), "edge" | "fillet") || ends == [EdgeEnd::Square; 2] || built.bodies.len() != 1 {
        return Ok(built);
    }
    let (Some(mut bead), Some(up)) = (built.bodies.first().cloned(), vunit(vadd(normals[0], normals[1]))) else { return Ok(built) };
    let points: Vec<P3> = bead.edge_faces_and_points().iter().flat_map(|(_, ps)| ps.iter().map(|v| [v.x, v.y, v.z])).collect();
    let Some(&first) = points.first() else { return Ok(built) };
    let range = |way: P3| {
        let ts = points.iter().map(|p| dot(*p, way));
        (ts.clone().fold(f64::INFINITY, f64::min), ts.fold(f64::NEG_INFINITY, f64::max))
    };
    let ((base, top), (t0, t1)) = (range(up), range(d));
    let height = top - base;
    // the fill's innermost line, at each end of the seam
    let inner = vadd(first, vscale(up, base - dot(first, up)));
    let at = [t0, t1].map(|t| vadd(inner, vscale(d, t - dot(inner, d))));
    // (which end is the start matters only where the two differ)
    let from_far = ends[0] != ends[1]
        && lengths::starts_at(s, parts, at).is_some_and(|p| dot(vsub(p, at[1]), vsub(p, at[1])) < dot(vsub(p, at[0]), vsub(p, at[0])));
    let [low, high] = if from_far { [ends[1], ends[0]] } else { ends };
    let ends = [if really[0] { low } else { EdgeEnd::Square }, if really[1] { high } else { EdgeEnd::Square }];
    let needs = height * ends.iter().filter(|e| **e != EdgeEnd::Square).count() as f64;
    if needs > t1 - t0 {
        return Err(EdgeRefusal::EndTooShort { needs, has: t1 - t0 }.into());
    }
    for ((end, at), out) in ends.into_iter().zip(at).zip([vscale(d, -1.0), d]) {
        if end == EdgeEnd::Square {
            continue;
        }
        let across = cross(up, out);
        let (lo, hi) = range(across);
        let mid = dot(at, across);
        let tool = end_tool(end, [height, height], [at, out, across, up], [lo - mid, hi - mid], height + 1.0)?;
        match solidcraft_kernel::boolean(&bead, &tool, BoolOp::Cut).ok().flatten() {
            Some(shaped) => bead = shaped,
            None => {
                built.notices.push(WeldNotice::Curved("A tapered or rounded end could not be cut on this corner: it is drawn square.".to_owned()));
            }
        }
    }
    built.bodies = vec![bead];
    Ok(built)
}
