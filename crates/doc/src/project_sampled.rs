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
    axial_pieces_to_link_geom, axial_section, cache_get, cache_insert, intersect_face_names, link_of_piece, merge_split_circles, outline_piece,
    plane_bits, revolved_section, section_with_faces,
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
///
/// A sampled link is there to keep its curves, so it is read exactly where that keeps more of them
/// ([`exact_keeps_more`]).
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
        SectionReading::Sampled => match sampled() {
            Some(old) if exact_keeps_more(sk, link, exact, &old) => (SectionReading::Exact, None),
            old => (SectionReading::Sampled, old),
        },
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

/// Whether the exact section `exact` keeps every curve of `link` that the sampled one `old` keeps, and
/// others that `old` loses. The arcs that 0.68.0 fitted to the round corners of a swept rod can end
/// 0.001 mm beside the exact lines between them, though the release that made the link closed the
/// outline: the arcs are new curves then, the outline bounds no area, and a hole with that outline is
/// filled without a word (#42694).
fn exact_keeps_more(sk: &Sketch, link: &Link, exact: &Resolved, old: &Resolved) -> bool {
    let by_old = kept_held_curves(sk, link, old);
    if by_old.len() == sk.link_curves(&link.id).len() {
        return false;
    }
    let by_exact = kept_held_curves(sk, link, exact);
    by_exact.len() > by_old.len() && by_old.is_subset(&by_exact)
}

/// The ids of the curves `link` holds that it still has once it is read as `section`.
fn kept_held_curves(sk: &Sketch, link: &Link, section: &Resolved) -> std::collections::BTreeSet<String> {
    let kept = kept_curves(sk, link, section);
    curve_ids(sk, link).into_iter().filter(|id| kept.contains(id)).collect()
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
    let exact = axial_pieces_to_link_geom(exact, plane).into_iter().map(outline_piece).collect();
    let tolerance = (body.body.size().max(1e-9) * 1e-9).max(1e-7);
    let mut out: Vec<LinkGeom> = solidcraft_kernel::projection::drop_coincident(exact, tolerance).into_iter().map(link_of_piece).collect();
    if !rest.is_empty() {
        out.extend(section_with_faces(plane, &body.mesh(), SectionFaces::Within(&rest), false, false));
    }
    Some(out)
}
