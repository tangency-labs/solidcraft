//! A mesh's own precision. The default tolerance assumes a mesh exact to a few parts in a million of its diagonal;
//! a mesher that places a seam's vertices a few micrometres off its surfaces splits each face it crosses into the face
//! and a sliver, the sliver lying on the face's surface but for those micrometres. The slivers are the evidence: a
//! small group (at most a fifth of its neighbour's facets) lying on an exact neighbour's surface within EVIDENCE_REACH
//! times the tolerance, its facets facing along it; each connected piece of a group is a sliver of its own. Up to
//! NEAR_REACH times the tolerance one sliver is enough; farther, a mesher's error repeats wherever it meshed alike,
//! so AGREE slivers must lie as far within AGREE_SPREAD (one alone is as likely a small real feature). Painted again at just above the farthest of them, a mesh that
//! is that coarse joins its slivers to their faces; one whose offsets are real small features (a narrow land, a
//! shallow step) merges what it should not, and the outline shows it. The paint at the raised tolerance is kept
//! only when its outline is better: fewer groups, no more distinct surfaces (a supergroup's members counted once: a
//! supergroup whose members join into one group is no loss), a boundary no longer and turning no more. Otherwise the first paint and the tolerance stand.

use super::mesh::Mesh;
use super::paint::{Group, Painted};
use super::supergroup::{faces_along_coarse, worst_distance};
use super::watch::{Error, Watch};

/// How far past the tolerance (as a multiple of it) a sliver may lie and still be evidence.
const EVIDENCE_REACH: f64 = 20.0;
/// Up to this multiple of the tolerance one sliver is evidence; past it AGREE must agree within AGREE_SPREAD.
const NEAR_REACH: f64 = 3.0;
const AGREE: usize = 2;
const AGREE_SPREAD: f64 = 1.1;
/// A sliver has at most 1/SLIVER_SHARE of its neighbour's facets.
const SLIVER_SHARE: usize = 5;
/// The raised tolerance's margin over the farthest sliver.
const MARGIN: f64 = 1.05;

/// The farthest sliver's distance from its neighbour's surface (model units), past the tolerance, that the evidence
/// supports (see the module): None without any.
pub fn evidence(mesh: &Mesh, groups: &[Group], owner: &[i64]) -> Option<f64> {
    let tol = mesh.exact();
    let reach = EVIDENCE_REACH * tol;
    let mut found: Vec<f64> = Vec::new();
    // each connected piece of a group a sliver of its own: one group may hold the same seam's slivers at two faces
    for (gi, g) in groups.iter().enumerate() {
        for piece in mesh.parts(&g.tris) {
            for h in super::refine::next_to(mesh, owner, &piece, gi) {
                let hg = &groups[h];
                let Some(s) = hg.fit.map(|f| f.surface) else { continue };
                if hg.max_deviation > tol || hg.tris.len() < SLIVER_SHARE * piece.len() {
                    continue;
                }
                let d = worst_distance(&piece, mesh, &s, reach);
                if d > tol && d <= reach && faces_along_coarse(&piece, mesh, &s) {
                    found.push(d);
                }
            }
        }
    }
    solidcraft_math::sort_f64(&mut found);
    found.iter().rev().copied().find(|&d| d <= NEAR_REACH * tol || found.iter().filter(|&&e| e <= d && e * AGREE_SPREAD >= d).count() >= AGREE)
}

/// The distinct surfaces a paint found: its groups, those of one supergroup counted once.
fn surfaces(p: &Painted) -> usize {
    p.groups.len().saturating_sub(p.supergroups.iter().map(|s| s.members.len().saturating_sub(1)).sum())
}

/// Whether paint `b` has a better outline than `a` on `mesh` (see the module).
fn better(mesh: &Mesh, a: &Painted, b: &Painted) -> bool {
    let (oa, ob) = (super::smooth::outline(mesh, &a.owner), super::smooth::outline(mesh, &b.owner));
    b.groups.len() < a.groups.len() && surfaces(b) <= surfaces(a) && ob.length <= oa.length && ob.turns <= oa.turns
}

/// `--tol auto`: paints `mesh` (paint::auto_paint), and again at the precision its slivers show when that gives a better outline,
/// then leaving the mesh's tolerance raised to it. Returns the paint and the raised tolerance (model units), if any.
pub fn auto_paint_calibrated(mesh: &mut Mesh, progress: &mut dyn FnMut(usize, usize)) -> (Painted, Option<f64>) {
    // painting unwatched never fails
    calibrated(mesh, &mut |m: &Mesh| Ok(super::paint::auto_paint(m, progress))).unwrap_or_default()
}

/// [`auto_paint_calibrated`], watched (paint::auto_paint_watched): stopped when the watch says to. Its progress is the
/// first paint's; a second paint is not told (progress never goes backwards).
///
/// # Errors
/// [`Error::Cancelled`] when the watch said to stop (the mesh's tolerance is then as it was).
pub fn auto_paint_calibrated_watched(mesh: &mut Mesh, watch: &Watch) -> Result<(Painted, Option<f64>), Error> {
    calibrated(mesh, &mut |m: &Mesh| super::paint::auto_paint_watched(m, watch))
}

/// auto_paint_calibrated with `paint` painting.
fn calibrated(mesh: &mut Mesh, paint: &mut dyn FnMut(&Mesh) -> Result<Painted, Error>) -> Result<(Painted, Option<f64>), Error> {
    let first = paint(mesh)?;
    let Some(far) = evidence(mesh, &first.groups, &first.owner) else { return Ok((first, None)) };
    let kept = mesh.on_rel;
    if mesh.set_tolerance(MARGIN * far).is_err() || mesh.on_rel <= kept {
        mesh.on_rel = kept;
        return Ok((first, None));
    }
    let second = match paint(mesh) {
        Ok(p) => p,
        Err(e) => {
            mesh.on_rel = kept;
            return Err(e);
        }
    };
    if better(mesh, &first, &second) {
        let tol = mesh.exact();
        Ok((second, Some(tol)))
    } else {
        mesh.on_rel = kept;
        Ok((first, None))
    }
}
