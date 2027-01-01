//! Sections as releases up to 0.68.0 read them.
//!
//! An `Intersect` link of a body or a face takes its curves from the exact faces since 0.69.0
//! (#33583). Before, a face without a simple exact section (a cylinder cut at a slant, a lofted
//! wall) was cut from the display mesh, and lines, arcs and circles were fitted to the cut. The same
//! section is other curves now, a circle two splines, so offsets and profiles that name the old
//! curves had nothing left to follow (#40999). A link made before goes on being read the way it was
//! made ([`SectionReading::Sampled`]) and keeps its curves and their ids; only its arcs' open
//! ends are joined ([`join_ends`]). One made since is exact.

use super::{
    CacheKind, CacheLookup, CacheQueryRef, LinkGeom, LinkKind, LinkSource, ModelState, Plane, Resolved, SectionFaces, Sketch,
    axial_pieces_to_link_geom, axial_section, cache_get, cache_insert, intersect_face_names, link_of_piece, merge_split_circles, outline_piece,
    plane_bits, revolved_section, section_with_faces, stitch_ends,
};
use solidcraft_geom::Vec2Geom;
use solidcraft_sketch::{CurveKind, ENDPOINT_JOIN_TOL, Link, SectionReading};

/// The last format in which every section was sampled: 0.68.0's. The exact sections came before
/// format 97 was fixed, so a file of 97 or later may hold links of either kind.
const LAST_SAMPLED_FORMAT: u32 = 96;

/// Marks the section links of `doc`, just read from a file of format `version` that says nothing
/// about how its sections were read. Only a link that holds nothing but lines, arcs and circles, all
/// a sampled section ever gave, can be an old one. In a later file than [`LAST_SAMPLED_FORMAT`] it
/// can also be one made since: what is built on it tells, when it is next read ([`read`]).
pub(crate) fn mark(doc: &mut crate::Document, version: u32) {
    for feature in &mut doc.features {
        let crate::FeatureKind::Sketch { sketch, .. } = &mut feature.kind else { continue };
        let readings: Vec<SectionReading> = sketch
            .links
            .iter()
            .map(|link| {
                if link.kind != LinkKind::Intersect || !matches!(link.source, LinkSource::Body { .. } | LinkSource::Face { .. }) {
                    return SectionReading::Exact;
                }
                let held = tally(&held_curves(sketch, link));
                if held.free > 0 {
                    // Also in an older format: a nightly build could save an exact section in one.
                    SectionReading::Exact
                } else if version <= LAST_SAMPLED_FORMAT {
                    SectionReading::Sampled
                } else if held == Tally::default() {
                    SectionReading::Exact
                } else {
                    SectionReading::Unsettled
                }
            })
            .collect();
        for (link, reading) in sketch.links.iter_mut().zip(readings) {
            link.section = reading;
        }
    }
}

/// How `link` of `sk` is read, and its sampled section when that is how. `exact` is its exact
/// reading; `by_name` says that its face was found by name, and `sketch_id` is `sk`'s feature.
///
/// An unsettled link is read exactly, as the release that saved it did, whatever its curves look
/// like: a circle made since 0.69.0 whose cylinder was tilted after that is still a circle in the
/// file. It is an old one only where the exact reading leaves something unbuilt that the sampled one
/// builds: an offset of the sketch, or a profile a step picked, needs one of its curves that the exact
/// section no longer has and the sampled one does. Nothing else tells: a design keeps its shape
/// without a constraint on the curve, a projection of it, or a face or edge named after it.
pub(super) fn read(
    doc: &crate::Document,
    sketch_id: Option<u64>,
    st: &ModelState,
    plane: &Plane,
    sk: &Sketch,
    link: &Link,
    exact: &Resolved,
    by_name: bool,
) -> (SectionReading, Option<Resolved>) {
    let sampled = || sampled_section(st, plane, exact, by_name);
    match link.section {
        SectionReading::Exact => (SectionReading::Exact, None),
        SectionReading::Sampled => (SectionReading::Sampled, sampled()),
        SectionReading::Unsettled => {
            if tally(&exact.geom) == tally(&held_curves(sk, link)) {
                return (SectionReading::Exact, None);
            }
            let mut needed = sk.offset_sources();
            needed.extend(sketch_id.map(|id| picked_curves(doc, id)).unwrap_or_default());
            let kept = kept_curves(sk, link, exact);
            let gone: Vec<String> = curve_ids(sk, link).into_iter().filter(|id| needed.contains(id) && !kept.contains(id)).collect();
            if gone.is_empty() {
                return (SectionReading::Exact, None);
            }
            match sampled() {
                Some(old) if kept_curves(sk, link, &old).iter().any(|id| gone.contains(id)) => (SectionReading::Sampled, Some(old)),
                _ => (SectionReading::Exact, None),
            }
        }
    }
}

/// The curves of sketch `id` that a profile some step picked must have to be found again.
fn picked_curves(doc: &crate::Document, id: u64) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    let picks = doc.features.iter().flat_map(|f| f.kind.profile_sels());
    for (_, pick) in picks.filter(|(sketch, _)| *sketch == id) {
        match pick {
            // A hole of a picked profile is only a hint, so it isn't needed.
            crate::ProfileSel::Curves { loops, .. } => out.extend(loops.iter().flatten().cloned()),
            crate::ProfileSel::WholeBoundaries { profiles } => {
                out.extend(profiles.iter().flat_map(|p| p.outer.iter().chain(p.holes.iter().flatten())).cloned())
            }
            _ => {}
        }
    }
    out
}

fn curve_ids(sk: &Sketch, link: &Link) -> Vec<String> {
    sk.link_curves(&link.id).into_iter().filter_map(|curve| sk.curves.get(curve)).map(|curve| curve.id.clone()).collect()
}

/// The ids of the curves `link` has once it is read as `section`: a held one keeps its id.
fn kept_curves(sk: &Sketch, link: &Link, section: &Resolved) -> Vec<String> {
    let mut read = sk.clone();
    match read.update_link_named_pieces(&link.id, &section.geom, &section.edge_names, &[]) {
        Ok(_) => curve_ids(&read, link),
        Err(_) => Vec::new(),
    }
}

fn held_curves(sk: &Sketch, link: &Link) -> Vec<LinkGeom> {
    sk.link_curves(&link.id).into_iter().filter_map(|curve| sk.curve_link_geom(curve)).collect()
}

/// How many curves of each kind a section has.
#[derive(Default, PartialEq)]
struct Tally {
    lines: usize,
    arcs: usize,
    circles: usize,
    /// Conics, ellipses and splines, which no sampled section has.
    free: usize,
}

fn tally(geom: &[LinkGeom]) -> Tally {
    let mut out = Tally::default();
    for g in geom {
        match g {
            LinkGeom::Point(_) => {}
            LinkGeom::Line(..) => out.lines += 1,
            LinkGeom::Arc { .. } => out.arcs += 1,
            LinkGeom::Circle(..) => out.circles += 1,
            LinkGeom::Conic { .. } | LinkGeom::Ellipse { .. } | LinkGeom::Spline { .. } => out.free += 1,
        }
    }
    out
}

/// The section `exact` is of, read as 0.68.0 read it. `None` for a mesh body, whose section never
/// changed, and where the old reading finds nothing.
fn sampled_section(st: &ModelState, plane: &Plane, exact: &Resolved, by_name: bool) -> Option<Resolved> {
    let (body, face) = match &exact.source {
        LinkSource::Body { body } => (st.body(body)?, None),
        LinkSource::Face { body, .. } => (st.body(body)?, Some(exact.face_index?)),
        _ => return None,
    };
    if body.body.is_mesh() {
        return None;
    }
    let lookup = CacheLookup {
        plane: plane_bits(plane),
        kind: CacheKind::from(LinkKind::Intersect),
        in_space: false,
        scan_fit: false,
        first: body,
        second: None,
        query: CacheQueryRef::Sampled { face, by_name },
    };
    let (geom, edge_names) = if let Some(hit) = cache_get(&lookup) {
        (hit.geom, hit.edge_names)
    } else {
        let geom = match face {
            Some(face) => face_section(body, plane, u32::try_from(face).ok()?)?,
            None => body_section(body, plane)?,
        };
        // A face found by name kept no names of its curves.
        let (geom, names) = if by_name {
            (geom, Vec::new())
        } else {
            let names = intersect_face_names(body, plane, &geom);
            (merge_split_circles(geom), names)
        };
        cache_insert(&lookup, Resolved { geom: geom.clone(), edge_names: names.clone(), source: exact.source.clone(), ..Default::default() });
        (geom, names)
    };
    (!geom.is_empty()).then(|| Resolved { geom, edge_names, section_mesh_faces: 0, ..exact.clone() })
}

fn face_section(body: &crate::ModelBody, plane: &Plane, face: u32) -> Option<Vec<LinkGeom>> {
    match axial_section(body, plane, face).ok()? {
        Some(pieces) => Some(pieces),
        None => Some(section_with_faces(plane, &body.mesh(), SectionFaces::Only(face), false, false)),
    }
}

/// The widest gap [`join_ends`] closes, as a part of the section's size. The widest one seen in made-up
/// sections is 0.012 mm, in one 40 mm wide.
const WIDEST_GAP: f64 = 5e-4;

/// How far, in mm, a centre may be from the one its arc's ends ask for: well inside the 1e-6 that the
/// solver lets their distances from it differ by.
const SAME_CENTRE: f64 = 2e-7;

/// Joins the open ends of the arcs in the sampled section `link`, each to the open end beside it.
///
/// A section of exact lines and of arcs fitted to the display mesh can have ends 0.001 mm apart, more
/// than a sketch joins ([`ENDPOINT_JOIN_TOL`]). Its outline then bounds no area, and an extrude round it
/// fills the hole without a word (#42694). This is done once the curves are matched to the held ones, so
/// each keeps the id it has without it. An arc's end moves onto the line's, and two arcs meet halfway.
/// Lines stay as they are, and so do ends that meet another one already, as those of a wall 0.05 mm
/// thick. A moved arc takes a new centre, as the solver wants both its ends equally far from it. An
/// arc that shares its centre point with another curve, as the corners of a tube do, is joined only
/// where the centre can stay: in a square cut the end moves along the arc's own circle.
pub(super) fn join_ends(sk: &mut Sketch, link: &str) {
    let curves = sk.link_curves(link);
    let held: Vec<(usize, LinkGeom)> = curves.into_iter().filter_map(|curve| Some((curve, sk.curve_link_geom(curve)?))).collect();
    let ends = |geom: &LinkGeom| match geom {
        LinkGeom::Line(a, b) | LinkGeom::Arc { a, b, .. } => Some((*a, *b)),
        _ => None,
    };
    let Some((first, _)) = held.iter().find_map(|(_, geom)| ends(geom)) else { return };
    let size = held.iter().filter_map(|(_, geom)| ends(geom)).fold(0.0_f64, |size, (a, b)| size.max(first.dist(a)).max(first.dist(b)));
    let is_line = |geom: &LinkGeom| matches!(geom, LinkGeom::Line(..));
    let joined = stitch_ends(held.iter().map(|(_, geom)| geom.clone()).collect(), size * WIDEST_GAP, |(own, p), (other, q)| {
        if is_line(own) || p.dist(q) <= ENDPOINT_JOIN_TOL {
            p
        } else if is_line(other) {
            q
        } else {
            p.lerp(q, 0.5)
        }
    });
    for ((curve, was), now) in held.into_iter().zip(joined) {
        let (LinkGeom::Arc { c: was_c, a: was_a, b: was_b }, LinkGeom::Arc { c: at_c, a: at_a, b: at_b }) = (was, now) else { continue };
        let step = was_a.dist(at_a).max(was_b.dist(at_b));
        // An arc hardly longer than the gap would turn, not only grow a hair.
        if step <= 0.0 || was_a.dist(was_b) < 4.0 * step {
            continue;
        }
        let Some(CurveKind::Arc { c, a, b }) = sk.curves.get(curve).map(|curve| curve.kind.clone()) else { continue };
        let shared = sk.curves.iter().enumerate().any(|(other, held)| other != curve && held.kind.point_ids().contains(&c));
        if shared && was_c.dist(at_c) > SAME_CENTRE {
            continue;
        }
        for (point, at) in [(c, if shared { was_c } else { at_c }), (a, at_a), (b, at_b)] {
            if let Some(point) = sk.points.get_mut(point) {
                point.pos = at;
            }
        }
    }
}

/// The faces with a section by their axis exactly, and every other one from the display mesh.
fn body_section(body: &crate::ModelBody, plane: &Plane) -> Option<Vec<LinkGeom>> {
    let mut exact = Vec::new();
    let mut rest = std::collections::BTreeSet::new();
    for face in 0..u32::try_from(body.body.face_count()).ok()? {
        match revolved_section(body, plane, face).ok()? {
            Some(pieces) => exact.extend(pieces),
            None => {
                rest.insert(face);
            }
        }
    }
    if rest.len() == body.body.face_count() {
        return Some(section_with_faces(plane, &body.mesh(), SectionFaces::All, false, false));
    }
    solidcraft_kernel::weld_section_ends(&body.body, &mut exact);
    let exact = axial_pieces_to_link_geom(exact, plane).into_iter().map(outline_piece).collect();
    let tolerance = (body.body.size().max(1e-9) * 1e-9).max(1e-7);
    let mut out: Vec<LinkGeom> = solidcraft_kernel::projection::drop_coincident(exact, tolerance).into_iter().map(link_of_piece).collect();
    if !rest.is_empty() {
        out.extend(section_with_faces(plane, &body.mesh(), SectionFaces::Within(&rest), false, false));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;
    use cad_values::Vec2;
    use solidcraft_sketch::{SolveStatus, find_profiles, solve};

    fn at(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    fn section(geom: &[LinkGeom]) -> (Sketch, String) {
        let mut sk = Sketch::default();
        let id = sk.add_link(LinkKind::Intersect, LinkSource::Body { body: "Rod".into() }, geom).unwrap();
        (sk, id)
    }

    /// A plate 10 by 10 with a half circle at one side: three lines, and the arc from `gap` below the
    /// first line's end.
    fn plate(gap: f64) -> [LinkGeom; 4] {
        [
            LinkGeom::Arc { c: at(10.0, 5.0 - gap / 2.0), a: at(10.0, -gap), b: at(10.0, 10.0) },
            LinkGeom::Line(at(0.0, 0.0), at(10.0, 0.0)),
            LinkGeom::Line(at(10.0, 10.0), at(0.0, 10.0)),
            LinkGeom::Line(at(0.0, 10.0), at(0.0, 0.0)),
        ]
    }

    fn ids(sk: &Sketch) -> Vec<String> {
        sk.curves.iter().map(|c| c.id.clone()).collect()
    }

    fn places(sk: &Sketch) -> Vec<Vec2> {
        sk.points.iter().map(|p| p.pos).collect()
    }

    /// The arc's end moves onto the line's and the outline is a profile. Every curve keeps its id, and
    /// the arc is a circle's still, or the sketch would not solve.
    #[test]
    fn an_arc_s_open_end_joins_the_line_beside_it() {
        let (mut sk, link) = section(&plate(2e-3));
        let before = ids(&sk);
        assert_eq!(find_profiles(&sk).len(), 0);
        join_ends(&mut sk, &link);
        assert_eq!(ids(&sk), before);
        assert_eq!(find_profiles(&sk).len(), 1);
        assert!(!places(&sk).contains(&at(10.0, -2e-3)) && places(&sk).contains(&at(10.0, 0.0)));
        assert_eq!(solve(&mut sk).status, SolveStatus::Solved);
    }

    /// An arc round the centre of a hole, its end 0.002 mm from a line's along its own circle: it joins the
    /// line, and the centre stays. A line that ends 0.002 mm inside the circle would need another
    /// centre, so that arc stays open.
    #[test]
    fn an_arc_with_a_shared_centre_joins_where_the_centre_can_stay() {
        let turn = 4e-4_f64;
        let along = at(10.0 + 5.0 * turn.det_sin(), 5.0 - 5.0 * turn.det_cos());
        for (arc_end, line_end, closed) in [(along, at(10.0, 0.0), true), (at(10.0, 0.0), at(10.0, 2e-3), false)] {
            let mut geom = plate(0.0).to_vec();
            geom[0] = LinkGeom::Arc { c: at(10.0, 5.0), a: arc_end, b: at(10.0, 10.0) };
            geom[1] = LinkGeom::Line(at(0.0, 0.0), line_end);
            geom.push(LinkGeom::Circle(at(10.0, 5.0), 2.0));
            let (mut sk, link) = section(&geom);
            join_ends(&mut sk, &link);
            assert!(places(&sk).contains(&at(10.0, 5.0)));
            assert_eq!(find_profiles(&sk).iter().any(|p| p.hole_curves.len() == 1), closed);
            assert_eq!(solve(&mut sk).status, SolveStatus::Solved);
        }
    }

    /// Two arcs whose ends part by 0.002 meet halfway, and the sketch solves.
    #[test]
    fn two_arcs_open_ends_meet() {
        let half = |c: Vec2, a: Vec2, b: Vec2| LinkGeom::Arc { c, a, b };
        let (mut sk, link) = section(&[half(at(0.0, 0.0), at(5.0, 0.0), at(-5.0, 0.0)), half(at(1e-3, 0.0), at(-4.998, 0.0), at(5.0, 0.0))]);
        join_ends(&mut sk, &link);
        assert_eq!(places(&sk).iter().filter(|p| p.dist(at(-4.999, 0.0)) < 1e-9).count(), 2);
        assert_eq!(find_profiles(&sk).len(), 1);
        assert_eq!(solve(&mut sk).status, SolveStatus::Solved);
    }

    /// A closed outline, one with a gap too wide to be a fit's, and one with another outline 0.005 mm
    /// below it, whose line ends beside the arc's end, stay as they are.
    #[test]
    fn ends_that_meet_or_lie_far_apart_stay() {
        let p = [at(0.0, -10.0), at(10.0, -10.0), at(10.0, -5e-3), at(0.0, -5e-3)];
        let below = [LinkGeom::Line(p[0], p[1]), LinkGeom::Line(p[1], p[2]), LinkGeom::Line(p[2], p[3]), LinkGeom::Line(p[3], p[0])];
        let slit = [&plate(0.0)[..], &below].concat();
        for geom in [&plate(0.0)[..], &plate(5e-5), &plate(0.1), &slit] {
            let (mut sk, link) = section(geom);
            let before = places(&sk);
            join_ends(&mut sk, &link);
            assert_eq!(places(&sk), before);
        }
    }
}
