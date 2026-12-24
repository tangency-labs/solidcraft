//! A sheet's side extended across its curved faces and the plane faces beside them, so the edges
//! they share stay one edge each ([`extended_side`]): an arch on straight legs, whose legs the
//! skin makes planes (`sweep::skin_flat_walls`) and whose top is a B-spline or, a loft's, the
//! cylinder or cone it is (`sweep::skin_round_walls::ruled`); an arch of two arcs, each its own
//! cylinder.
//!
//! Not upstream. The picked curved face is extended past the side as one face is
//! ([`Surface::extended_by_distance`]: a cylinder or cone as itself). Each seam it shares with a
//! face beside it runs on with it to a new corner. A curved face there is extended past its own
//! side by the length that seam ran on, so that both end at that corner, and hands on to the face
//! beside it in turn; two that end apart are refused. A plane's trim grows in its plane until its
//! edge on that side passes through the corner ([`crate::topology::brep::trim_extend`],
//! `Move::Through`). Curved faces away from the grown edges stay as they are. The faces are built
//! again in a new body and stitched, and every edge two faces shared must be shared again.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::error::{Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::USE_DEFAULT;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3};
use crate::query::api_queries::edge_closest_point;
use crate::surface::extend::{Continuity, Extended};
use crate::surface::implicit::AnalyticSupport;
use crate::surface::side::BoxSide;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1::{edges as brep_edges, faces as brep_faces};
use crate::topology::brep::p3::new_brep;
use crate::topology::brep::p4::stitch_faces;
use crate::topology::brep::sheet::face_on;
use crate::topology::brep::trim_extend::{build_into, grown, is_straight, Built, Move};
use crate::topology::brep::validation::{check_brep_with_keys, CheckLevel};
use crate::topology::face::p2 as fp2;
use crate::topology::face::p4::edges as face_edges;
use crate::topology::loopuse::notify_ref;
use crate::topology::{Brep, EdgeId, FaceId};

const OP: &str = "topology::brep::side_extend::extended_side";

/// The relative accuracy the length a curved seam ran on is measured to.
const SEAM_REL: f64 = 5e-10;

/// The sheet with a side extended by [`extended_side`]: a new body, each old face and its new
/// one, and each old edge and the edge it is now (`None` for an edge with no counterpart).
#[derive(Debug)]
pub struct SideExtension {
    /// The new body.
    pub brep: Brep,
    /// Each face of the sheet and its face in `brep`.
    pub faces: Vec<(FaceId, FaceId)>,
    /// Each edge of the sheet and its edge in `brep` (a moved or lengthened edge's is the new
    /// one; a seam's the one the stitch kept).
    pub edges: Vec<(EdgeId, Option<EdgeId>)>,
}

fn unsupported(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason,
    }
}

/// How near a point must be to an edge to be on it: ten of the body's tolerance.
fn near(b: &Brep) -> f64 {
    10.0 * b.tolerance().max(1e-9)
}

/// Whether `p` lies on edge `e` of `b` within `on`.
pub fn on_edge(k: &Kernel, b: &Brep, e: EdgeId, p: Point3, on: f64) -> bool {
    edge_closest_point(k, b, e, p).is_ok_and(|c| c.closest.distance <= on)
}

/// The faces edge `e` bounds, each once.
pub fn faces_of(b: &Brep, e: EdgeId) -> Result<Vec<FaceId>> {
    let mut out = Vec::new();
    for eu in crate::topology::edge::edgeuses(b, e, None, None)? {
        if let Some(f) = crate::topology::edgeuse::p1::face(b, eu)? {
            if !out.contains(&f) {
                out.push(f);
            }
        }
    }
    Ok(out)
}

/// Whether face `f` is on a surface that reaches past its trims (a plane).
pub fn is_plane(b: &Brep, f: FaceId) -> Result<bool> {
    Ok(fp2::surface(b, f)?.is_some_and(Surface::reaches_past_trims))
}

/// The edge of `edges` whose middle side `t` of `dom` on `surf` passes through.
fn side_edge(
    k: &Kernel,
    b: &Brep,
    surf: &Surface,
    dom: &Extent2d,
    t: BoxSide,
    edges: &[EdgeId],
    on: f64,
) -> Result<Option<EdgeId>> {
    let m = surf.evaluate_point(k, t.point(dom, 0.5))?;
    Ok(edges.iter().copied().find(|&e| on_edge(k, b, e, m, on)))
}

/// The corner of `dom` where side `s` meets side `t` (one of the sides across it).
fn corner(dom: &Extent2d, s: BoxSide, t: BoxSide) -> Point2 {
    if s.is_u() {
        Point2::new(s.at(dom), t.at(dom))
    } else {
        Point2::new(t.at(dom), s.at(dom))
    }
}

/// The two sides at the ends of side `s`.
fn across(s: BoxSide) -> [BoxSide; 2] {
    if s.is_u() {
        [BoxSide::VMin, BoxSide::VMax]
    } else {
        [BoxSide::UMin, BoxSide::UMax]
    }
}

/// The ends of edge `e`.
fn ends(b: &Brep, e: EdgeId) -> Result<[Point3; 2]> {
    let [a, z] = b.edge(e)?.vertices;
    Ok([b.vertex(a)?.point, b.vertex(z)?.point])
}

/// The point at the middle of edge `e`'s interval.
fn middle(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Point3> {
    let r = b.edge(e)?;
    let c = r
        .curve
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "an edge without a curve"))?;
    c.evaluate_point(k, r.interval.mid())
}

/// The curved face and its edge on the side to grow, for edge `e` of face `f` picked: `f`
/// itself where it is curved; for a plane, the curved face across the seam that shares a
/// vertex with `e`, and its edge at that vertex.
fn curved_of(b: &Brep, f: FaceId, e: EdgeId, on: f64) -> Result<(FaceId, EdgeId)> {
    if !is_plane(b, f)? {
        return Ok((f, e));
    }
    let picked = ends(b, e)?;
    let shares = |q: [Point3; 2]| {
        q.iter()
            .any(|&x| picked.iter().any(|&y| (x - y).length() <= on))
    };
    let mut found = None;
    for seam in face_edges(b, f, None, false, None)? {
        if seam == e {
            continue;
        }
        for g in faces_of(b, seam)? {
            if g == f || is_plane(b, g)? || !shares(ends(b, seam)?) {
                continue;
            }
            if found.is_some() {
                return Err(unsupported(
                    "a plane face's side that runs on into two curved faces",
                ));
            }
            // the shared vertex: the end of the seam on the picked edge
            let at = ends(b, seam)?
                .into_iter()
                .find(|&x| picked.iter().any(|&y| (x - y).length() <= on))
                .ok_or_else(|| unsupported("a seam without the picked edge's vertex"))?;
            found = Some((g, seam, at));
        }
    }
    let (g, seam, at) = found.ok_or_else(|| {
        unsupported("a side of a plane face that does not run on into a curved face")
    })?;
    // the curved face's edge at that vertex, other than the seam
    let mut edge = None;
    for c in face_edges(b, g, None, false, None)? {
        if c != seam && ends(b, c)?.iter().any(|&x| (x - at).length() <= on) {
            if edge.is_some() {
                return Err(unsupported("a corner of the curved face with three edges"));
            }
            edge = Some(c);
        }
    }
    let edge = edge.ok_or_else(|| unsupported("a curved face without its side at the seam"))?;
    Ok((g, edge))
}

/// A curved face with what its sides are found on: its surface, its whole box and its edges.
struct Curved {
    face: FaceId,
    surf: Surface,
    dom: Extent2d,
    edges: Vec<EdgeId>,
}

impl Curved {
    /// Face `f` of `b`: a B-spline, a cylinder or a cone on its surface's whole box, one loop.
    fn of(k: &Kernel, b: &Brep, f: FaceId) -> Result<Self> {
        let surf = fp2::surface(b, f)?
            .cloned()
            .ok_or_else(|| SolidError::invalid_input(OP, "a face without a surface"))?;
        if !matches!(surf.kind(), SurfaceKind::BSpline(_) | SurfaceKind::Cone(_)) {
            return Err(unsupported(
                "a curved face that is not a B-spline, a cylinder or a cone (not supported yet)",
            ));
        }
        let dom = fp2::uv_domain(b, f)?;
        if !surf.is_whole_box(k, &dom)? || fp2::loops(b, f, false, None)?.len() != 1 {
            return Err(unsupported(
                "a curved face that is not its surface's whole box with one loop",
            ));
        }
        Ok(Self {
            face: f,
            surf,
            dom,
            edges: face_edges(b, f, None, false, None)?,
        })
    }

    /// The side of its box edge `e` runs along all of; `e` bounds this face alone.
    fn side_along(&self, k: &Kernel, b: &Brep, e: EdgeId, on: f64) -> Result<BoxSide> {
        if faces_of(b, e)?.len() > 1 {
            return Err(unsupported("an edge between two faces"));
        }
        for s in BoxSide::ALL {
            let mut all = true;
            for t in [0.0, 0.5, 1.0] {
                let p = self.surf.evaluate_point(k, s.point(&self.dom, t))?;
                all = all && on_edge(k, b, e, p, on);
            }
            if all {
                return Ok(s);
            }
        }
        Err(unsupported("an edge that is not all of one side"))
    }

    /// Each of its edges and the edge of `made` on the side `to` says its side went to, `made`
    /// on the box `new_dom` of `new`.
    fn edges_on(
        &self,
        k: &Kernel,
        (b, on): (&Brep, f64),
        (nb, nb_on): (&Brep, f64),
        (new, new_dom, made): (&Surface, &Extent2d, FaceId),
        to: impl Fn(BoxSide) -> BoxSide,
    ) -> Result<Vec<(EdgeId, EdgeId)>> {
        let made_edges = face_edges(nb, made, None, false, None)?;
        let mut out = Vec::new();
        for t in BoxSide::ALL {
            if let (Some(old), Some(now)) = (
                side_edge(k, b, &self.surf, &self.dom, t, &self.edges, on)?,
                side_edge(k, nb, new, new_dom, to(t), &made_edges, nb_on)?,
            ) {
                out.push((old, now));
            }
        }
        Ok(out)
    }
}

/// A curved face extended past the side `side`, which its edge `edge` runs along.
struct Wall {
    was: Curved,
    edge: EdgeId,
    side: BoxSide,
    ext: Extended,
    /// The extension's whole box.
    new_dom: Extent2d,
}

impl Wall {
    /// `was` extended `distance` past `side` as `how` says, the distance met at the middle of
    /// `at`'s side; `None` where it is below the side's resolution.
    fn grown(
        k: &Kernel,
        was: Curved,
        (edge, side): (EdgeId, BoxSide),
        at: &Extent2d,
        how: Continuity,
        distance: f64,
    ) -> Result<Option<Self>> {
        let made = was
            .surf
            .extended_by_distance_at(k, &was.dom, at, side, how, distance)?;
        let Some(mut ext) = made else {
            return Ok(None);
        };
        // on the same parameters, so the sides and lengths read on it hold
        ext.surface = AnalyticSupport::framed_at_its_start(k, ext.surface)?;
        let new_dom = ext.surface.natural_uv_domain_with_nurb(k)?;
        Ok(Some(Self {
            was,
            edge,
            side,
            ext,
            new_dom,
        }))
    }

    /// The corner at the end `t` of the grown side: where it was, and where it is now.
    fn corners(&self, k: &Kernel, t: BoxSide) -> Result<[Point3; 2]> {
        let to = |x| self.ext.side_of(x);
        Ok([
            self.was
                .surf
                .evaluate_point(k, corner(&self.was.dom, self.side, t))?,
            self.ext
                .surface
                .evaluate_point(k, corner(&self.new_dom, to(self.side), to(t)))?,
        ])
    }

    /// How far its edge `seam`, on the side `t` across the grown one, ran on: the new part's
    /// length, a straight seam's between its corners.
    fn ran_on(&self, k: &Kernel, b: &Brep, seam: EdgeId, t: BoxSide) -> Result<f64> {
        let curve = b
            .edge(seam)?
            .curve
            .as_ref()
            .ok_or_else(|| SolidError::invalid_input(OP, "an edge without a curve"))?;
        if is_straight(curve, b.tolerance())? {
            let [was, now] = self.corners(k, t)?;
            return Ok((now - was).length());
        }
        let (s, t) = (self.ext.side_of(self.side), self.ext.side_of(t));
        let at = end_of(&self.ext.dom, s, t);
        let across = self.ext.surface.length_across_side(k, &at, s, SEAM_REL)?;
        Ok(across.enclosure.mid())
    }
}

/// `dom` narrowed to the end `t` of its side `s`: a length across `s` there is the length along
/// the side `t`.
fn end_of(dom: &Extent2d, s: BoxSide, t: BoxSide) -> Extent2d {
    let (lo, hi, at) = (dom.min(), dom.max(), t.at(dom));
    if s.is_u() {
        Extent2d::from_bounds(lo.x, at, hi.x, at)
    } else {
        Extent2d::from_bounds(at, lo.y, at, hi.y)
    }
}

/// The one edge of face `f`, besides `seam`, that ends at `at`.
fn edge_at(
    b: &Brep,
    f: FaceId,
    seam: EdgeId,
    at: Point3,
    on: f64,
    [none, three]: [&'static str; 2],
) -> Result<EdgeId> {
    let mut found = None;
    for e in face_edges(b, f, None, false, None)? {
        if e != seam && ends(b, e)?.iter().any(|&x| (x - at).length() <= on) {
            if found.is_some() {
                return Err(unsupported(three));
            }
            found = Some(e);
        }
    }
    found.ok_or_else(|| unsupported(none))
}

/// The sheet `b` with the side its edge `e` (of face `f`) runs along extended `distance` as
/// `how` says, across the curved faces that share seams along it and the plane faces beside
/// them, the seams they share kept one edge each (module docs): `None` where the distance is
/// below the side's resolution (no extension), as [`Surface::extended_by_distance`]. `b` is
/// unchanged.
///
/// The edge may be a curved face's (all of one side of its whole box) or a plane's beside it
/// (the edge that meets the seam). Either way the distance is met on that curved face, at the
/// middle of its side, as a one-face extension meets it, and the faces beside it follow: a
/// curved one is extended by the length the seam they share ran on; a plane grows until its edge
/// on that side passes through the corner the seam has run on to.
/// Where the walls stand square to the section (an arch's walls ruled straight across) every
/// corner moves by exactly the distance. On a tapered wall a leg moves by its seam's own
/// extension, which may differ a little from the distance met at the curved face's middle.
/// A curved face that touches none of the grown edges (an arch's other arc, its end extended)
/// stays as it is.
///
/// # Errors
///
/// - `InvalidInput`: a distance not finite and positive; `e` not an edge of `f`;
/// - `Unsupported`: a plane's edge that does not run on into a curved face; a curved face that
///   is not a B-spline, a cylinder or a cone on its whole box with one loop; an edge that is not
///   all of one side, or lies between two faces; two curved faces whose shared seam runs on to
///   two corners; a plane already met (a ring); faces beyond the curved faces and the planes
///   beside them (not supported yet); a plane's edge on the side that is not straight
///   or that its carried neighbour does not take through the corner
///   (`trim_extend::extend_trim_through`'s refusals); a result that is not valid, or whose
///   faces no longer share an edge they shared;
/// - those of the extension, the trim, the face constructors and the stitch.
pub fn extended_side(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    e: EdgeId,
    how: Continuity,
    distance: f64,
) -> Result<Option<SideExtension>> {
    if !(distance.is_finite() && distance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a distance not finite and positive",
        ));
    }
    if !face_edges(b, f, None, false, None)?.contains(&e) {
        return Err(SolidError::invalid_input(OP, "an edge not of the face"));
    }
    let on = near(b);
    let (c, ce) = curved_of(b, f, e, on)?;

    // the picked curved face extended, the distance met at the middle of its side
    let first = Curved::of(k, b, c)?;
    let side = first.side_along(k, b, ce, on)?;
    let at = first.dom;
    let Some(first) = Wall::grown(k, first, (ce, side), &at, how, distance)? else {
        return Ok(None);
    };

    // the faces beside it, across the side's ends: a curved one extended to the corner the seam
    // ran on to, and the faces beside that in turn; a plane with its edge on the side and that
    // corner. Each face is met once, so the walk ends.
    let mut walls = vec![first];
    let mut legs: Vec<(FaceId, EdgeId, Point3)> = Vec::new();
    let mut next = 0;
    while let Some(wall) = walls.get(next) {
        let mut met = Vec::new();
        for t in across(wall.side) {
            let was = &wall.was;
            let Some(seam) = side_edge(k, b, &was.surf, &was.dom, t, &was.edges, on)? else {
                continue;
            };
            let others: Vec<FaceId> = faces_of(b, seam)?
                .into_iter()
                .filter(|&g| g != was.face)
                .collect();
            let beside = match others.as_slice() {
                [] => continue,
                [g] => *g,
                _ => return Err(unsupported("an edge of more than two faces")),
            };
            met.push((
                beside,
                seam,
                wall.corners(k, t)?,
                wall.ran_on(k, b, seam, t)?,
            ));
        }
        for (g, seam, [was, now], ran_on) in met {
            if is_plane(b, g)? {
                if legs.iter().any(|&(l, _, _)| l == g) {
                    return Err(unsupported("a ring of faces round the side"));
                }
                let le = edge_at(
                    b,
                    g,
                    seam,
                    was,
                    on,
                    [
                        "a plane without its edge at the corner",
                        "a plane's corner at the seam with three edges",
                    ],
                )?;
                legs.push((g, le, now));
                continue;
            }
            if !walls.iter().any(|w| w.was.face == g) {
                let curved = Curved::of(k, b, g)?;
                let edge = edge_at(
                    b,
                    g,
                    seam,
                    was,
                    on,
                    [
                        "a curved face without its side at the seam",
                        "a corner of the curved face with three edges",
                    ],
                )?;
                let side = curved.side_along(k, b, edge, on)?;
                // the length met on the seam (a cylinder's or cone's rulings all run on alike)
                let mut at = curved.dom;
                if matches!(curved.surf.kind(), SurfaceKind::BSpline(_)) {
                    for t in across(side) {
                        let own = &curved.edges;
                        if side_edge(k, b, &curved.surf, &curved.dom, t, own, on)? == Some(seam) {
                            at = end_of(&curved.dom, side, t);
                        }
                    }
                }
                let Some(made) = Wall::grown(k, curved, (edge, side), &at, how, ran_on)? else {
                    return Ok(None);
                };
                walls.push(made);
            }
            // the two end at one corner, a ring's last seam too
            let mut meet = false;
            for w in walls.iter().filter(|w| w.was.face == g) {
                for t in across(w.side) {
                    let [old, new] = w.corners(k, t)?;
                    meet |= (old - was).length() <= on && (new - now).length() <= b.tolerance();
                }
            }
            if !meet {
                return Err(unsupported(
                    "a seam between two curved faces that run on to two corners (not supported yet)",
                ));
            }
        }
        next += 1;
    }

    // the other faces: curved ones clear of every grown edge stay as they are
    let mut grown_ends = Vec::new();
    for edge in walls
        .iter()
        .map(|w| w.edge)
        .chain(legs.iter().map(|&(_, le, _)| le))
    {
        grown_ends.extend(ends(b, edge)?);
    }
    let mut kept = Vec::new();
    for g in brep_faces(b, None)? {
        if walls.iter().any(|w| w.was.face == g) || legs.iter().any(|&(l, _, _)| l == g) {
            continue;
        }
        let mut clear = !is_plane(b, g)?;
        for x in face_edges(b, g, None, false, None)? {
            let own = ends(b, x)?;
            clear = clear
                && !own
                    .iter()
                    .any(|&p| grown_ends.iter().any(|&q| (p - q).length() <= on));
        }
        if !clear {
            return Err(unsupported(
                "faces beyond the curved faces and the planes beside them (not supported yet)",
            ));
        }
        kept.push(Curved::of(k, b, g)?);
    }

    // each plane's trim grown through its seam's new corner
    let mut grown_legs = Vec::new();
    for &(leg, le, q) in &legs {
        grown_legs.push((leg, grown(k, b, leg, le, Move::Through(q))?));
    }

    // the new body: the curved faces, then the planes
    let mut nb = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    nb.set_tolerance(b.tolerance());
    let nb_on = near(&nb);
    // each old edge and its new edge before the stitch: a curved face's side by side
    let mut pre: Vec<(EdgeId, EdgeId)> = Vec::new();
    let mut face_map = Vec::new();
    for w in &walls {
        let (new, bx) = (&w.ext.surface, &w.new_dom);
        let own = new.copy(k)?;
        let nf = face_on(k, &mut nb, own, bx)?;
        nb.refresh_cached_topology();
        let to = |t| w.ext.side_of(t);
        pre.extend(
            w.was
                .edges_on(k, (b, on), (&nb, nb_on), (new, bx, nf), to)?,
        );
        face_map.push((w.was.face, nf));
    }
    for c in &kept {
        let own = c.surf.copy(k)?;
        let nf = face_on(k, &mut nb, own, &c.dom)?;
        nb.refresh_cached_topology();
        let new = (&c.surf, &c.dom, nf);
        pre.extend(c.edges_on(k, (b, on), (&nb, nb_on), new, |t| t)?);
        face_map.push((c.face, nf));
    }
    for (leg, g) in grown_legs {
        let Built {
            face: nf, edges, ..
        } = build_into(k, &mut nb, g)?;
        face_map.push((leg, nf));
        pre.extend(edges);
    }
    // each new edge's middle, before the stitch keeps one edge of each seam
    let mut middles: Vec<(EdgeId, EdgeId, Point3)> = Vec::new();
    for (old, new) in pre {
        if middles.iter().any(|&(o, _, _)| o == old) {
            continue;
        }
        middles.push((old, new, middle(k, &nb, new)?));
    }
    let _stitched = stitch_faces(k, &mut nb, b.tolerance(), None, false)?;
    nb.refresh_cached_topology();
    let check = check_brep_with_keys(k, &mut nb, CheckLevel::Level2, &notify_ref)?;
    if !check.is_valid() {
        return Err(unsupported("the extended sheet is not valid"));
    }

    // each old edge: its new edge where it survived the stitch, else the edge through its middle
    let live = brep_edges(&nb, None)?;
    let mut edge_map = Vec::new();
    for old in brep_edges(b, None)? {
        let now = match middles.iter().find(|&&(o, _, _)| o == old) {
            Some(&(_, new, _)) if live.contains(&new) => Some(new),
            Some(&(_, _, m)) => live.iter().copied().find(|&x| on_edge(k, &nb, x, m, nb_on)),
            None => None,
        };
        // a seam the stitch left open is no extension of this sheet
        if faces_of(b, old)?.len() > 1 {
            let shared = match now {
                Some(x) => faces_of(&nb, x)?.len() > 1,
                None => false,
            };
            if !shared {
                return Err(unsupported("an extended sheet whose faces come apart"));
            }
        }
        edge_map.push((old, now));
    }
    Ok(Some(SideExtension {
        brep: nb,
        faces: face_map,
        edges: edge_map,
    }))
}
