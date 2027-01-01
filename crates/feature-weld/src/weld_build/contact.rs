//! The joints the curved bead builder ([`super::curved`])
//! takes, read from a fillet's picks as the edges of one part lying on another, and the open weld
//! editor's hold on the work behind its preview.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use cad_geom::about_line::lean;
use solidcraft_geom::Vec3Geom as _;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, EdgeCurveKind, edge_circle};

use super::{BuiltWeld, Picked, Result, TOUCH, WeldNotice, arr, curved, distance_within, dot, lengths, picked, run_length, to_segment, vsub};
use crate::weld::WeldSettings;
use crate::weld_contact::{ContactEdge, Root, contact_roots};

/// What an open weld editor keeps between its previews. Nothing here outlives the dialog or enters
/// a weld record.
#[derive(Clone)]
pub struct WeldEdit {
    /// Every joint the curved builder can take is built with curved beads ([`curved`]), not only
    /// the ones [`curved::chosen`] gives it (tests).
    pub(super) curved: bool,
    /// The last joint read for curved beads.
    pub(super) joint: Arc<Mutex<Option<Arc<curved::JointRead>>>>,
    /// The last joint's curved beads before their cuts.
    pub(super) sewn: Arc<Mutex<Option<Arc<curved::SewnJoint>>>>,
    /// The last welds built whole, which a dragged From/To arrow only cuts again.
    pub(super) whole: Arc<Mutex<Vec<Arc<lengths::Whole>>>>,
    revision: Arc<AtomicUsize>,
}

impl Default for WeldEdit {
    fn default() -> Self {
        Self::with_curved(false)
    }
}

impl WeldEdit {
    /// An editor that builds every joint the curved builder can take with curved beads, or (`false`,
    /// as the app does) the ones chosen for it up front.
    pub fn with_curved(curved: bool) -> Self {
        Self { curved, joint: Default::default(), sewn: Default::default(), whole: Default::default(), revision: Default::default() }
    }

    /// The editor's next request; the ones before it are superseded.
    pub fn next_task(&self) -> WeldTask {
        let revision = self.revision.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        WeldTask { edit: self.clone(), revision }
    }
}

/// One request of an open weld editor. A newer one supersedes it, and its build then stops where it
/// next asks.
#[derive(Clone)]
pub struct WeldTask {
    pub(super) edit: WeldEdit,
    revision: usize,
}

impl WeldTask {
    pub fn current(&self) -> bool {
        self.revision == self.edit.revision.load(Ordering::Relaxed)
    }

    /// What can be shown before the weld is built, and what to say about it: a joint's curved beads
    /// before their cuts (kept, so that the build cuts these). `None` for every other weld.
    pub fn draft_beads(&self, s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(Vec<Body>, Vec<String>)> {
        let _asking = super::Asking::start(parts);
        if !self.current() || !(self.edit.curved || curved::chosen(s, parts)) {
            return None;
        }
        let joint = curved::joint(s, parts, Some(self))?;
        let beads = curved::sewn(s, parts, &joint, Some(self)).ok()?.bodies();
        (!beads.is_empty()).then(|| (beads, vec!["Curved beads, not cut yet. Cutting them off at the other parts…".into()]))
    }

    /// [`super::build_weld`] for this request.
    ///
    /// # Errors
    /// As [`super::build_weld`]'s, and for a request that a newer one superseded.
    pub fn build(&self, s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
        Ok(super::build_with(s, parts, Some(self), self.edit.curved)?.0)
    }

    /// [`super::build_saving_start`] for this request.
    ///
    /// # Errors
    /// As [`WeldTask::build`]'s; `settings` is then left as it was.
    pub fn build_saving_start(&self, settings: &mut WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
        let (built, start) = super::build_with(settings, parts, Some(self), self.edit.curved)?;
        if let Some(start) = start {
            settings.picks.insert("start".to_owned(), vec![start]);
        }
        Ok(built)
    }
}

/// [`super::build_weld`] with every joint the curved bead builder can take built by it, or (`false`)
/// only the ones chosen for it up front.
///
/// # Errors
/// As [`super::build_weld`]'s.
#[doc(hidden)]
pub fn build_weld_with(settings: &WeldSettings, parts: &[(&str, &Body)], curved: bool) -> Result<BuiltWeld> {
    Ok(super::build_with(settings, parts, None, curved)?.0)
}

/// The roots the curved builder lays the beads of `settings` along; `None` for a weld it is not for.
#[doc(hidden)]
pub fn curved_joint_roots(settings: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<Root>> {
    Some(curved::joint(settings, parts, None)?.roots.clone())
}

/// How the curved builder ends the bead along each of those `roots`.
#[doc(hidden)]
pub fn curved_joint_ends(settings: &WeldSettings, parts: &[(&str, &Body)], roots: &[Root]) -> Vec<solidcraft_weld_curved::Ends> {
    let parents: Vec<&Body> = parts.iter().map(|p| p.1).collect();
    curved::ends_of(&parents, roots, super::end_shapes(settings), curved::begin_of(settings, parts))
}

/// The parts a joint was read from, to see whether they are still the same.
pub(super) type ModelSnapshot = Arc<Vec<(String, Body)>>;

pub(super) fn snapshot(parts: &[(&str, &Body)]) -> ModelSnapshot {
    Arc::new(parts.iter().map(|&(name, body)| (name.to_owned(), body.clone())).collect())
}

/// A bead's corners and the middles of its edges: an edge can run through a part with both its
/// ends on the part's boundary.
#[cfg(test)]
pub(crate) fn boundary_points(bead: &Body) -> impl Iterator<Item = Vec3> + '_ {
    let vertices = (0..bead.topology().vertex_count()).filter_map(move |i| bead.vertex_point(i));
    let middles = (0..bead.edge_count()).filter_map(move |i| {
        let curve = bead.edge_curve(i)?;
        let [a, b] = curve.interval();
        curve.point(0.5 * (a + b))
    });
    vertices.chain(middles)
}

/// Whether edge `i` of `a` and edge `j` of `b` are the same trim, in either direction.
fn same_trim(a: &Body, i: usize, b: &Body, j: usize) -> bool {
    let (Some(a), Some(b)) = (a.edge_curve(i), b.edge_curve(j)) else { return false };
    let ([s, t], [u, v]) = (a.interval(), b.interval());
    [false, true].into_iter().any(|reverse| {
        (0..=4).all(|k| {
            let f = f64::from(k) / 4.0;
            let g = if reverse { 1.0 - f } else { f };
            matches!((a.point(s + f * (t - s)), b.point(u + g * (v - u))), (Some(p), Some(q)) if (p - q).len() <= TOUCH)
        })
    })
}

/// Look for the selected contact edges using the edge curves and trimmed support faces.
/// A sampled point at an edge's middle establishes which support to use there. The points
/// to either side can be on another support when the edge crosses a joint between parts.
fn contact_candidate<'a>(parts: &'a [(&str, &Body)]) -> impl Fn(usize, usize, Option<&Picked>) -> Option<(ContactEdge, bool)> + 'a {
    let bounds: Vec<_> = parts.iter().map(|(_, body)| body.exact_bounds().ok()).collect();
    let touches: Vec<_> = parts.iter().map(|(_, body)| crate::weld_touch::Touch::new(body)).collect();
    move |part: usize, edge: usize, selected: Option<&Picked>| {
        let body = parts.get(part)?.1;
        let faces = body.topology().edge_face_pair(edge)?;
        let curve = body.edge_curve(edge)?;
        let [a, b] = curve.interval();
        let quarter = curve.point(a + (b - a) * 0.25)?;
        let middle = curve.point(a + (b - a) * 0.50)?;
        let three_quarters = curve.point(a + (b - a) * 0.75)?;
        // The named face anchors the pick. An adjacent radius or another member can
        // carry the rest of this same edge. Do not extend a pick across empty space.
        let on_selected = |p: Vec3| {
            let s = selected?;
            parts.get(s.part)?.1.point_lies_on_face(s.index, p, TOUCH).ok().flatten()?;
            Some((0.0, s.part, s.index))
        };
        if selected.is_some() && [middle, quarter, three_quarters].into_iter().all(|p| on_selected(p).is_none()) {
            return None;
        }
        let support = |p: Vec3| {
            if let Some(hit) = on_selected(p) {
                return Some(hit);
            }
            let mut candidates = parts
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != part)
                .filter_map(|(other, _)| {
                    if bounds[other].is_some_and(|b| {
                        p.x < b.min.x - TOUCH
                            || p.x > b.max.x + TOUCH
                            || p.y < b.min.y - TOUCH
                            || p.y > b.max.y + TOUCH
                            || p.z < b.min.z - TOUCH
                            || p.z > b.max.z + TOUCH
                    }) {
                        return None;
                    }
                    touches[other].near(p, TOUCH).map(|(d, face)| (d, other, face))
                })
                .collect::<Vec<_>>();
            // A third member can cover the middle of a seam and be
            // numerically nearer there than the continuous seat. Rank
            // tied seats by how much of this same trim they support.
            if p == middle && candidates.len() > 1 {
                let nearest = candidates.iter().map(|x| x.0).fold(f64::INFINITY, f64::min);
                candidates.retain(|x| x.0 <= nearest + 0.001);
                let probes = [0.0625, 0.25, 0.75, 0.9375].map(|s| curve.point(a + s * (b - a)));
                let mut coverage = vec![0; parts.len()];
                for &(_, i, _) in &candidates {
                    coverage[i] = probes.iter().flatten().filter(|&&q| touches[i].near(q, TOUCH).is_some()).count();
                }
                candidates.sort_by(|x, y| coverage[y.1].cmp(&coverage[x.1]).then_with(|| x.0.total_cmp(&y.0)).then_with(|| x.1.cmp(&y.1)));
                return candidates.first().copied();
            }
            candidates.into_iter().min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)))
        };
        // The middle over an open groove or a slot, or past the seat's end (B46-7, a boss over the
        // plate's edge): what carries the edge at two of its quarters, a closed edge's start one of them.
        let round_it = || {
            let first = support(quarter);
            let start = curve.point(a).filter(|p| curve.point(b).is_some_and(|q| (q - *p).len() <= TOUCH));
            if first.is_none() && start.is_none() {
                return None;
            }
            let found = [first, support(three_quarters), start.and_then(support)];
            if found.iter().flatten().count() < 2 {
                return None;
            }
            found.into_iter().flatten().next()
        };
        let (_, on, face) = support(middle).or_else(round_it)?;
        let shoulders = [support(quarter), support(three_quarters)];
        if shoulders.iter().all(Option::is_none) {
            return None;
        }
        let changes_support = shoulders.into_iter().flatten().any(|(_, p, f)| (p, f) != (on, face));
        let curved = changes_support
            || !matches!(curve.kind(), EdgeCurveKind::Line)
            || parts[on].1.planar_face(face).is_none()
            || faces.iter().any(|&f| body.planar_face(f as usize).is_none());
        Some((ContactEdge { part, edge, on }, curved))
    }
}

/// An edge no longer than this (mm) between two picked edges of one foot is taken with them: the
/// kernel splits a foot where the parts under it meet, and no weld stops for a stretch that short.
const SLIVER: f64 = 3.0;

/// The slivers ([`SLIVER`]) between two edges of `picked` along one wall of a part.
fn slivers(picked: &[(ContactEdge, bool)], parts: &[(&str, &Body)]) -> Vec<(usize, usize)> {
    let ends = |body: &Body, edge: usize| -> Option<[Vec3; 2]> {
        let curve = body.edge_curve(edge)?;
        let [a, b] = curve.interval();
        Some([curve.point(a)?, curve.point(b)?])
    };
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (e, _) in picked {
        let Some(&(_, body)) = parts.get(e.part) else { continue };
        let top = body.topology();
        let near: Vec<[Vec3; 2]> = picked.iter().filter(|(o, _)| o.part == e.part).filter_map(|(o, _)| ends(body, o.edge)).collect();
        for face in top.edge_faces(e.edge) {
            for (edge, _) in top.face_edge_loops(face).into_iter().flatten().flatten() {
                let edge = edge as usize;
                if out.contains(&(e.part, edge)) || picked.iter().any(|(o, _)| (o.part, o.edge) == (e.part, edge)) {
                    continue;
                }
                let Some([p, q]) = ends(body, edge) else { continue };
                // (its two ends at two picked edges, and the edge itself short: not the long way round)
                let meets = |p: Vec3| near.iter().position(|n| n.iter().any(|r| (*r - p).len() <= TOUCH));
                let short = body.edge_curve(edge).is_some_and(|c| {
                    let [a, b] = c.interval();
                    let points: Vec<Vec3> = (0..=8).filter_map(|k| c.point(a + (b - a) * f64::from(k) / 8.0)).collect();
                    points.windows(2).map(|w| (w[1] - w[0]).len()).sum::<f64>() <= SLIVER
                });
                if short && (p - q).len() > TOUCH && meets(p).zip(meets(q)).is_some_and(|(i, j)| i != j) {
                    out.push((e.part, edge));
                }
            }
        }
    }
    out
}

/// The contact edges that `edges`, of one part round its wall (the faces `walls`), run on into with no corner,
/// whichever part lies under them (`contact`: an edge's contact, where it has one): a round tube's
/// foot on a box section also stands on the member that ends flush at the section's edge, and the
/// arc there was left bare because it lies on neither picked face (W115). Not past a gap.
fn run_on(
    body: &Body,
    edges: &[(ContactEdge, bool)],
    walls: &[usize],
    contact: impl Fn(usize) -> Option<(ContactEdge, bool)>,
) -> Vec<(ContactEdge, bool)> {
    let top = body.topology();
    let named: Vec<usize> = edges.iter().map(|(e, _)| e.edge).collect();
    let mut next: Vec<(ContactEdge, bool)> = solidcraft_kernel::curve_chain_of_edges(body, &named, solidcraft_geom::TANGENT_CHAIN)
        .unwrap_or_default()
        .into_iter()
        .filter(|&e| !named.contains(&e) && top.edge_face_pair(e).is_some_and(|pair| pair.iter().any(|&f| walls.contains(&(f as usize)))))
        .filter_map(contact)
        .collect();
    let meet = |a: usize, b: usize| top.edge_vertices(a).zip(top.edge_vertices(b)).is_some_and(|(a, b)| a.iter().any(|v| b.contains(v)));
    let mut out: Vec<(ContactEdge, bool)> = Vec::new();
    while let Some(i) = next.iter().position(|(e, _)| edges.iter().chain(&out).any(|(o, _)| meet(o.edge, e.edge))) {
        out.push(next.swap_remove(i));
    }
    out
}

/// The rest of the arc that `picked` is a piece of, on the same part below: the foot of a tube rolled of
/// sheet is one arc to the eye and stored as two edges, its flat end being two faces (B6-9), and so is the
/// ring round a ball or on one, split where the ball's seam or the post's comes down to it: with one piece
/// picked the bead ran all round and its lengths were laid along that piece (B44-9, B44-11). Only along the
/// one circle: any other edge is what a tangent chain asks for.
fn rest_of_arc(
    picked: &(ContactEdge, bool),
    parts: &[(&str, &Body)],
    contact: impl Fn(usize) -> Option<(ContactEdge, bool)>,
) -> Vec<(ContactEdge, bool)> {
    let e = picked.0;
    let Some(&(_, body)) = parts.get(e.part) else { return Vec::new() };
    let top = body.topology();
    let ends = |edge: usize| top.edge_vertices(edge);
    // (an edge that comes back to its start is the whole ring)
    if ends(e.edge).is_none_or(|[a, b]| a == b) {
        return Vec::new();
    }
    let Some(own) = edge_circle(body, e.edge) else { return Vec::new() };
    let same = |edge: usize| {
        edge_circle(body, edge).is_some_and(|c| {
            (c.center - own.center).len() <= TOUCH && (c.radius - own.radius).abs() <= TOUCH && lean(c.axis.vec(), own.axis.vec()).abs() > 1.0 - 1e-6
        })
    };
    let meet = |a: usize, b: usize| ends(a).zip(ends(b)).is_some_and(|(a, b)| a.iter().any(|v| b.contains(v)));
    let mut out: Vec<(ContactEdge, bool)> = Vec::new();
    let mut from = vec![e.edge];
    while let Some(at) = from.pop() {
        for edge in 0..top.edge_count() {
            if edge == e.edge || out.iter().any(|(o, _)| o.edge == edge) || !meet(at, edge) || !same(edge) {
                continue;
            }
            if let Some(found) = contact(edge).filter(|(o, _)| o.on == e.on) {
                out.push(found);
                from.push(edge);
            }
        }
    }
    out
}

/// The edges picked in `line` that none of `roots` runs along, by part and edge: a weld names them,
/// never drops them unsaid (W117).
pub(super) fn lost_picks(line: &[Picked], parts: &[(&str, &Body)], roots: &[Root]) -> Vec<String> {
    line.iter()
        .filter(|p| p.edge)
        .filter_map(|p| {
            let &(name, body) = parts.get(p.part)?;
            let welded = roots.iter().any(|r| {
                (r.rest, r.edge) == (p.part, p.index)
                    || (r.rest != p.part && parts.get(r.rest).is_some_and(|(_, other)| same_trim(body, p.index, other, r.edge)))
            });
            (!welded).then(|| format!("{name} edge {}", p.index))
        })
        .collect()
}

/// Whether the stretch `ends` lies on the line through `near`, drawn on that many times its length: pieces past a notch
/// are in line with it.
fn in_line(ends: &[[f64; 3]; 2], near: [[f64; 3]; 2]) -> bool {
    const ON: f64 = 1e5;
    let through = [-ON, ON].map(|t| crate::weld_fillet::openings::between(near, t));
    ends.iter().all(|&p| to_segment(p, through) <= TOUCH)
}

/// Tells in `built`, the fillet `s` on a round side and a flat face, of the other straight edge that side stands on there and
/// that has no bead (a half-round bar, a half pipe on both its rims): one click welds the edge it is nearest
/// ([`side_clicked`]) and names the other, as of one face on two feet (AlexanderMech, 22 Dec 2026).
/// shortcut: for two faces picked; upgrade when a round side clicked alone, read as the edges of its foot, is to tell it too.
pub(super) fn far_rim_told(s: &WeldSettings, parts: &[(&str, &Body)], built: &mut BuiltWeld) {
    if s.weld_type != "fillet" || s.all_around || s.path.is_some() || s.stretch.is_some() {
        return;
    }
    let Ok(line) = picked(s, "line", parts) else { return };
    let [a, b] = line[..] else { return };
    if a.edge || b.edge || a.part == b.part {
        return;
    }
    for (side, floor) in [(a, b), (b, a)] {
        let ((name, body), (under_name, under)) = (parts[side.part], parts[floor.part]);
        if body.planar_face(side.index).is_some() || under.planar_face(floor.index).is_none() {
            continue;
        }
        let walls = crate::weld_surfacing::whole_face(body, side.index);
        let of_wall = |f: &u32| walls.contains(&(*f as usize));
        let on_floor = |p: [f64; 3]| under.point_lies_on_face(floor.index, p.into(), TOUCH).ok().flatten().is_some();
        let edges = body.edge_faces_and_points();
        // (a straight edge's points are its two ends; one with the side on both hands is the line it closes on)
        let rims = edges.iter().filter(|(faces, _)| faces.iter().any(of_wall) && !faces.iter().all(of_wall));
        let straight = rims.filter_map(|(_, points)| if let [p, q] = points[..] { Some([arr(p), arr(q)]) } else { None });
        let beaded = |path: &[[f64; 3]; 2]| {
            let mut places = (1..8).map(|k| crate::weld_fillet::openings::between(*path, f64::from(k) / 8.0));
            places.any(|p| built.bodies.iter().any(|bead| distance_within(bead, p, TOUCH) <= TOUCH))
        };
        let (laid, bare): (Vec<_>, Vec<_>) = straight.filter(|path| path.iter().all(|&p| on_floor(p))).partition(beaded);
        let other = bare.iter().filter(|path| !laid.iter().any(|&one| in_line(path, one))).map(|&path| run_length(path)).reduce(f64::max);
        if let Some(length) = other.filter(|_| !laid.is_empty()) {
            built.notices.push(WeldNotice::Curved(format!(
                "The round side of {name} stands on {under_name} along another edge too, {length:.2} mm long, which has no bead. Weld it on its own."
            )));
        }
    }
}

/// Of the `edges` of one wall of `body` on one flat face, those in line with the one nearest the click `at`: a bar
/// lying with a flat side down meets the plate along both edges of its one round side, and the arrow side is the one
/// clicked (W441). All of them where one is not straight (a post's foot, a ring in pieces).
fn side_clicked(body: &Body, edges: Vec<(ContactEdge, bool)>, at: [f64; 3]) -> Vec<(ContactEdge, bool)> {
    let line = |(e, _): &(ContactEdge, bool)| -> Option<[[f64; 3]; 2]> {
        let curve = body.edge_curve(e.edge).filter(|c| matches!(c.kind(), EdgeCurveKind::Line))?;
        let [a, b] = curve.interval();
        Some([arr(curve.point(a)?), arr(curve.point(b)?)])
    };
    let Some(lines) = edges.iter().map(line).collect::<Option<Vec<_>>>() else { return edges };
    let Some(&near) = lines.iter().min_by(|a, b| to_segment(at, **a).total_cmp(&to_segment(at, **b))) else { return edges };
    edges.into_iter().zip(&lines).filter(|(_, ends)| in_line(ends, near)).map(|(edge, _)| edge).collect()
}

/// The contact edges the picks `line` name, with `all_around` every edge they run on into. `None`
/// where a pick names none, or all of them are straight edges between flat faces of two parts,
/// which another builder takes, unless `straight_too`; that one takes them too beside a bar picked that lies along
/// a face picked, where no edge names the joint (W964).
pub(super) fn contact_edges(line: &[Picked], parts: &[(&str, &Body)], all_around: bool, straight_too: bool) -> Option<Vec<ContactEdge>> {
    let candidate = contact_candidate(parts);

    // (the edge clicked, a tube's bore edge too: the bead goes there, W117)
    let named = |p: &Picked| candidate(p.part, p.index, None);
    let picks: Vec<&Picked> = line.iter().filter(|p| p.edge).collect();
    let mut seeds: Vec<_> = if picks.len() >= 8 {
        let workers = crate::weld_contact::contact_workers();
        solidcraft_kernel::map_on_threads(&picks, workers, |p| named(p))
            .into_iter()
            .zip(&picks)
            .map(|(result, p)| result.unwrap_or_else(|| named(p)))
            .collect::<Option<_>>()?
    } else {
        picks.iter().map(|p| named(p)).collect::<Option<_>>()?
    };
    let between: Vec<_> = slivers(&seeds, parts).into_iter().filter_map(|(part, edge)| candidate(part, edge, None)).collect();
    seeds.extend(between);
    let arcs: Vec<_> = seeds.iter().flat_map(|seed| rest_of_arc(seed, parts, |edge| candidate(seed.0.part, edge, None))).collect();
    seeds.extend(arcs);
    let faces: Vec<_> = line.iter().filter(|p| !p.edge).collect();
    // two faces of two parts name their joint; more faces name the joints between each two of them
    // on different parts (item 26: a round tube's face and the faces of the four tubes it stands
    // on and under, in one weld), and a pair that meets nowhere names none
    let pairs: Vec<(&Picked, &Picked)> =
        faces.iter().enumerate().flat_map(|(i, a)| faces.iter().skip(i + 1).map(move |b| (*a, *b))).filter(|(a, b)| a.part != b.part).collect();
    // (a face of a picked edge's own joint, its wall or the face it lies on, only names it again, W348)
    let again = faces.iter().all(|p| {
        picks.iter().any(|e| {
            if e.part == p.part {
                parts.get(e.part).is_some_and(|(_, body)| body.topology().edge_faces(e.index).contains(&p.index))
            } else {
                candidate(e.part, e.index, Some(*p)).is_some()
            }
        })
    });
    if pairs.is_empty() && !again {
        return None;
    }
    let lies = |bar: &Picked, on: &Picked| bar.at.zip(on.at).is_some_and(|(at, q)| !super::lies_on(bar, at, &[(on, q)], parts).is_empty());
    let mut lying = false;
    let mut paired = again;
    let mut further: Vec<(ContactEdge, bool)> = Vec::new();
    for (a, b) in pairs {
        {
            // At a cope both parts can have a coincident trim. Only the edge
            // whose rising wall is the picked face identifies this fillet.
            let bodies: Vec<_> = parts.iter().map(|(_, body)| *body).collect();
            let edges = [(a, b), (b, a)].into_iter().find_map(|(rest, below)| {
                let body = parts.get(rest.part)?.1;
                let top = body.topology();
                // (a round wall in pieces is one wall: the bead stopped where half a shaft's cylinder closes, W567)
                let walls = crate::weld_surfacing::whole_face(body, rest.index);
                // The face picked below, and the faces running on from it smoothly: a round tube on a
                // box section's top also sits on the rounded edges beside it (item 18, the frame's
                // north arc on its rounded edge).
                let seats: Vec<Picked> =
                    solidcraft_kernel::tangent_face_chain_of_faces(parts.get(below.part)?.1, &[below.index], solidcraft_geom::TANGENT_CHAIN)
                        .unwrap_or_else(|_| vec![below.index])
                        .into_iter()
                        .map(|index| Picked { index, ..*below })
                        .collect();
                let welds = |e: &ContactEdge| {
                    let (runs, _) = contact_roots(&bodies, std::slice::from_ref(e), false);
                    runs.iter().any(|(run, _)| run.iter().any(|root| walls.contains(&root.wall)))
                };
                // Use the same incidence query as the edge picker. A trimmed
                // cylinder can have several loops and repeated seam uses.
                let edges: Vec<_> = (0..top.edge_count())
                    .filter(|&edge| top.edge_face_pair(edge).is_some_and(|pair| pair.iter().any(|&f| walls.contains(&(f as usize)))))
                    .filter_map(|edge| seats.iter().find_map(|seat| candidate(rest.part, edge, Some(seat))))
                    .filter(|(e, _)| welds(e))
                    .collect();
                let flat = parts.get(below.part)?.1.planar_face(below.index).is_some();
                let edges = match rest.at {
                    Some(at) if flat && !all_around => side_clicked(body, edges, at),
                    _ => edges,
                };
                if edges.is_empty() {
                    return None;
                }
                let on = run_on(body, &edges, &walls, |edge| candidate(rest.part, edge, None).filter(|(e, _)| welds(e)));
                Some((edges, on))
            });
            paired |= edges.is_some();
            lying |= edges.is_none() && (lies(a, b) || lies(b, a));
            if let Some((edges, on)) = edges {
                seeds.extend(edges);
                further.extend(on);
            }
        }
    }
    if !paired {
        return None;
    }
    // (after the edges on the picked faces: of an edge named twice the first is kept)
    seeds.extend(further);
    seeds.sort_by_key(|(e, _)| (e.part, e.edge));
    seeds.dedup_by_key(|(e, _)| (e.part, e.edge));
    if all_around {
        let touches: Vec<_> = parts.iter().map(|(_, body)| crate::weld_touch::Touch::new(body)).collect();
        let mut by_part: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (e, _) in &seeds {
            by_part.entry(e.part).or_default().push(e.edge);
        }
        for (part, selected) in by_part {
            let body = parts.get(part)?.1;
            let top = body.topology();
            let points: Vec<_> = (0..top.vertex_count()).map(|v| body.vertex_point(v)).collect();
            let mut ordered: Vec<_> = points.iter().enumerate().filter_map(|(v, &p)| p.map(|point| (point, v))).collect();
            ordered.sort_by(|(a, _), (b, _)| a.x.total_cmp(&b.x));
            // Some bounded faces keep separate vertex records at the same seam endpoint.
            // Match the root builder's positional tolerance as well as topological identity.
            let connected_vertices = |vertex: usize| {
                let mut connected = vec![vertex];
                if let Some(p) = points.get(vertex).copied().flatten() {
                    let start = ordered.partition_point(|(q, _)| q.x < p.x - TOUCH);
                    let end = ordered.partition_point(|(q, _)| q.x <= p.x + TOUCH);
                    if let Some(near) = ordered.get(start..end) {
                        connected.extend(near.iter().filter_map(|&(q, other)| {
                            let d = arr(p - q);
                            (other != vertex && dot(d, d) <= TOUCH * TOUCH).then_some(other)
                        }));
                    }
                }
                connected
            };
            let mut incident = vec![Vec::new(); top.vertex_count()];
            for edge in 0..top.edge_count() {
                for v in top.edge_vertices(edge).into_iter().flatten() {
                    if let Some(edges) = incident.get_mut(v as usize) {
                        edges.push(edge);
                    }
                }
            }
            let mut seen = vec![false; top.edge_count()];
            for &edge in &selected {
                *seen.get_mut(edge)? = true;
            }
            let mut pending = selected;
            while let Some(edge) = pending.pop() {
                for v in top.edge_vertices(edge).into_iter().flatten().flat_map(|v| connected_vertices(v as usize)) {
                    for &next in incident.get(v).into_iter().flatten() {
                        if let Some(walked) = seen.get_mut(next)
                            && !std::mem::replace(walked, true)
                            && let Some(contact) = candidate(part, next, None)
                            // an edge inside the contact leads through the part to its other side
                            && !crate::weld_contact::inside_contact(body, next, |p| {
                                touches.iter().enumerate().any(|(i, t)| i != part && t.near(p, TOUCH).is_some())
                            })
                            // nor the wall of an opening in a round side: the bead stops there (B35-10)
                            && !super::open_foot::opens_round_side(body, next)
                        {
                            seeds.push(contact);
                            pending.push(next);
                        }
                    }
                }
            }
        }
    }
    seeds.sort_by_key(|(e, _)| (e.part, e.edge));
    // A flat seed can be part of a curved run. Classify the whole connected selection so an
    // All around pick takes the same path wherever it starts. A junction with multiple
    // owners needs joint trimming even when all of its roots are straight.
    let junction = all_around && seeds.first().zip(seeds.last()).is_some_and(|(a, b)| a.0.part != b.0.part);
    ((straight_too && !lying) || junction || seeds.iter().any(|(_, curved)| *curved)).then(|| seeds.into_iter().map(|(edge, _)| edge).collect())
}

/// Find the exterior fillet runs of every member in a local joint. A window
/// selects whole runs, never clipped lengths. Keep separate wall owners so a
/// brace landing on a post cannot steal part of its rim. A mitre may appear
/// on both members with opposite parameter directions.
#[doc(hidden)]
pub fn fillet_joint_roots(parts: &[(&str, &Body)], centre: [f64; 3], radius: f64) -> Vec<Root> {
    let candidate = contact_candidate(parts);
    let bodies: Vec<_> = parts.iter().map(|p| p.1).collect();
    let near = |p| dot(vsub(p, centre), vsub(p, centre)) <= radius * radius;
    let mut roots: Vec<Root> = Vec::new();
    for (part, body) in bodies.iter().enumerate() {
        let edges: Vec<_> = (0..body.edge_count()).filter_map(|edge| Some(candidate(part, edge, None)?.0)).collect();
        let (runs, _) = contact_roots(&bodies, &edges, true);
        for (run, _) in runs {
            let reaches = |r: &Root| {
                near(r.out.0)
                    || near(r.start)
                    || body.edge_curve(r.edge).is_some_and(|c| c.interval().into_iter().any(|t| c.point(t).is_some_and(|p| near([p.x, p.y, p.z]))))
            };
            if !run.iter().any(reaches) {
                continue;
            }
            for root in run {
                if !roots
                    .iter()
                    .any(|other| other.rest == root.below && other.below == root.rest && same_trim(bodies[other.rest], other.edge, body, root.edge))
                {
                    roots.push(root);
                }
            }
        }
    }
    roots
}

/// The runs of a weld all around one part, along its edges `group`: round its outside. Where one of
/// the picks `line` names a root round its bore, by its edge or by the wall it rises up, the runs
/// round the bore: the bead goes where clicked (W117), round the outside too where a pick names that.
fn runs_around(parents: &[&Body], group: &[ContactEdge], line: &[Picked]) -> Vec<(Vec<Root>, bool)> {
    let (outside, _) = contact_roots(parents, group, true);
    let laid = |edge: usize| outside.iter().flat_map(|(run, _)| run).any(|r| r.edge == edge);
    let named = |part: usize, edge: usize, walls: &[usize]| {
        line.iter().any(|p| p.part == part && if p.edge { p.index == edge } else { walls.contains(&p.index) })
    };
    let faces = |e: &ContactEdge| parents.get(e.part).map_or_else(Vec::new, |b| b.topology().edge_faces(e.edge));
    if !group.iter().any(|e| !laid(e.edge) && named(e.part, e.edge, &faces(e))) {
        return outside;
    }
    let (every, _) = contact_roots(parents, group, false);
    let picked = |out: bool| every.iter().flat_map(|(run, _)| run).any(|r| laid(r.edge) == out && named(r.rest, r.edge, &[r.wall]));
    let [bore, skin] = [picked(false), picked(true)];
    if !bore {
        return outside;
    }
    if skin {
        return every;
    }
    // (the walk along the rim's edges leads across the wall to its outside as well)
    every.into_iter().filter(|(run, _)| run.iter().any(|r| !laid(r.edge))).collect()
}

/// One run of a joint's roots along one member's rim.
pub(super) struct JointRun {
    pub(super) roots: Vec<Root>,
    /// The edges of the run that were asked for and that no member before it has already.
    pub(super) selected: Vec<ContactEdge>,
}

/// The runs along `edges`, which the picks `line` gave: every one of them, but all around only the
/// ones round the outside of a part, unless a pick names a root round its bore ([`runs_around`]).
pub(super) fn joint_runs(parents: &[&Body], edges: &[ContactEdge], line: &[Picked], all_around: bool) -> Vec<JointRun> {
    let runs_of = |group: &[ContactEdge]| if all_around { runs_around(parents, group, line) } else { contact_roots(parents, group, false).0 };
    let mut used: Vec<ContactEdge> = Vec::new();
    let mut out = Vec::new();
    let groups: Vec<_> = edges.chunk_by(|a, b| a.part == b.part).collect();
    let read = solidcraft_kernel::map_on_threads(&groups, crate::weld_contact::contact_workers(), |group| runs_of(group));
    for (group, read) in groups.into_iter().zip(read) {
        let owner = group[0].part;
        let runs = read.unwrap_or_else(|| runs_of(group));
        for (run, _) in runs {
            let selected: Vec<_> = run
                .iter()
                .filter_map(|r| {
                    let e = group.iter().find(|e| e.edge == r.edge)?;
                    (!used.iter().any(|u| u.part == e.on && u.on == owner && same_trim(parents[owner], e.edge, parents[u.part], u.edge)))
                        .then_some(*e)
                })
                .collect();
            if selected.is_empty() {
                continue;
            }
            used.extend_from_slice(&selected);
            out.push(JointRun { roots: run, selected });
        }
    }
    out
}
