//! Sections as releases up to 0.68.0 read them.
//!
//! An `Intersect` link of a body or a face takes its curves from the exact faces since 0.69.0
//! (#33583). Before, a face without a simple exact section (a cylinder cut at a slant, a lofted
//! wall) was cut from the display mesh, and lines, arcs and circles were fitted to the cut. The same
//! section is other curves now, a circle two splines, so offsets and profiles that name the old
//! curves had nothing left to follow (#40999). A link made before goes on being read the way it was
//! made ([`SectionReading::Sampled`]) and keeps its curves and their ids. One made since is exact.

use super::{
    CacheKind, CacheLookup, CacheQueryRef, LinkGeom, LinkKind, LinkSource, ModelState, Plane, Resolved, SectionFaces, Sketch,
    axial_pieces_to_link_geom, axial_section, cache_get, cache_insert, intersect_face_names, merge_split_circles, outline_drawn_once, plane_bits,
    revolved_section, section_with_faces,
};
use solidcraft_sketch::{Link, SectionReading};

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
        SectionReading::Sampled => {
            (SectionReading::Sampled, held_section(doc, sketch_id, st, plane, sk, link, exact, by_name, &sampled).or_else(sampled))
        }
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

/// The section `link` holds, kept as it was saved, where an offset or a picked profile needs one of
/// its curves that reading the display mesh again does not give: this build draws another mesh of the
/// same faces, so the lines fitted to its cut are others (a lofted wing's 72 are 253 here). Only
/// while the held lines are still the section: their corners and middles on the exact one, and all
/// of that on them, within the mesh's own tolerance ([`crate::ModelBody::display_tol`]), which is as
/// near as the old reading ever was. `None` otherwise, so a body that changed is read again.
#[allow(clippy::too_many_arguments)]
fn held_section(
    doc: &crate::Document,
    sketch_id: Option<u64>,
    st: &ModelState,
    plane: &Plane,
    sk: &Sketch,
    link: &Link,
    exact: &Resolved,
    by_name: bool,
    sampled: &dyn Fn() -> Option<Resolved>,
) -> Option<Resolved> {
    use solidcraft_math::Vec2Geom as _;
    use solidcraft_values::Vec2;
    let mut needed = sk.offset_sources();
    needed.extend(sketch_id.map(|id| picked_curves(doc, id)).unwrap_or_default());
    needed.retain(|id| curve_ids(sk, link).contains(id));
    let gives = |section: &Resolved| {
        let kept = kept_curves(sk, link, section);
        needed.iter().all(|id| kept.contains(id))
    };
    if link.placement.is_some() || needed.is_empty() || sampled().is_some_and(|section| gives(&section)) {
        return None;
    }
    let (LinkSource::Body { body } | LinkSource::Face { body, .. }) = &exact.source else { return None };
    let body = st.body(body)?;
    let reach = body.display_tol();
    let held = held_curves(sk, link);
    let lines: Vec<[Vec2; 2]> = held.iter().map(|g| if let LinkGeom::Line(a, b) = g { Some([*a, *b]) } else { None }).collect::<Option<_>>()?;
    let section: Vec<Vec<Vec2>> = exact.geom.iter().map(crate::project3d::link_polyline).collect();
    let pieces: Vec<[Vec2; 2]> = section.iter().flat_map(|line| line.windows(2)).filter_map(|w| <[Vec2; 2]>::try_from(w).ok()).collect();
    let near = |p: Vec2, of: &[[Vec2; 2]]| {
        of.iter().any(|[a, b]| {
            let along = *b - *a;
            let len2 = along.dot(along);
            let t = if len2 > 0.0 { ((p - *a).dot(along) / len2).clamp(0.0, 1.0) } else { 0.0 };
            (*a + along * t).dist(p) <= reach
        })
    };
    let on_section = lines.iter().all(|[a, b]| near(*a, &pieces) && near((*a + *b) * 0.5, &pieces) && near(*b, &pieces));
    if lines.is_empty() || !on_section || !section.iter().flatten().all(|p| near(*p, &lines)) {
        return None;
    }
    let edge_names = if by_name { Vec::new() } else { intersect_face_names(body, plane, &held) };
    let kept = Resolved { geom: held, edge_names, section_mesh_faces: 0, ..exact.clone() };
    gives(&kept).then_some(kept)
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
    let tolerance = (body.body.size().max(1e-9) * 1e-9).max(1e-7);
    let mut out = outline_drawn_once(axial_pieces_to_link_geom(exact, plane).ok()?, tolerance);
    if !rest.is_empty() {
        out.extend(section_with_faces(plane, &body.mesh(), SectionFaces::Within(&rest), false, false));
    }
    Some(out)
}
