//! The loop and loop-use checks.
//!
//! Upstream: `source/SMLib/src/SmLoop.cpp`, `SmLoopuse.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | `loop_` | `SmLoop::AssertValid` |
//! | `loopuse` | `SmLoopuse::AssertValid` |
//! | `c_fixed` | `smos_sprintf("%W.Plf")` |
//!
//! Deviations: the single-use edge search counts edges with one map instead of
//! comparing every pair (same first index). A mate loop use with fewer edge uses than
//! the primary returns [`crate::SolidError::InvalidInput`] at test 6 (upstream reads
//! past the array). The test 5 message names the edge by its report identity in place
//! of its address.

use std::collections::{BTreeMap, BTreeSet};

use super::{base, class, seams, Cx};
use crate::error::{EntityRef, Result};
use crate::kernel::Kernel;
use crate::topology::loopuse as tlu;
use crate::topology::{Brep, EdgeuseId, LoopId, LoopuseId, LoopuseStart};

/// `printf("%W.Plf", x)`: fixed notation with `precision` digits, right-aligned in
/// `width` (glibc spells infinities `inf` and NaNs `nan`).
pub(super) fn c_fixed(x: f64, width: usize, precision: usize) -> String {
    let body = if x.is_nan() {
        if x.is_sign_negative() {
            "-nan".to_string()
        } else {
            "nan".to_string()
        }
    } else if x.is_infinite() {
        if x < 0.0 {
            "-inf".to_string()
        } else {
            "inf".to_string()
        }
    } else {
        format!("{x:.precision$}")
    };
    format!("{body:>width$}")
}

/// The edge of each edge use.
fn edges_of(b: &Brep, eus: &[EdgeuseId]) -> Result<Vec<Option<crate::topology::EdgeId>>> {
    eus.iter().map(|&eu| Ok(b.edgeuse(eu)?.edge)).collect()
}

/// Results of the read-only geometric loop tests (`is_loopuse_side_in_surface` and
/// `is_closed_3d`), precomputed in parallel on `&Brep` via [`precompute_loops_readonly`].
pub(super) struct LoopReadonly {
    side_in_surface: Option<bool>,
    closed_3d: Option<tlu::Closed3d>,
}

/// Precomputes [`LoopReadonly`] across dirty face loops directly on `&Brep` via
/// [`crate::beside::work_beside`] without cloning the body.
pub(super) fn precompute_loops_readonly(
    k: &mut Kernel,
    b: &Brep,
    loops: &[LoopId],
    cx: &Cx<'_>,
) -> Result<BTreeMap<LoopId, Result<LoopReadonly>>> {
    let need = cx.rep.need(0);
    if loops.len() < 4 || crate::beside::declines(k) {
        return Ok(BTreeMap::new());
    }
    let mut work: Vec<(LoopId, LoopuseId)> = Vec::new();
    for &l in loops {
        if crate::geom::check_memo::loop_clean(k, l) {
            continue;
        }
        if let Ok(Some(lu)) = b.loop_(l).map(|r| r.loopuse) {
            work.push((l, lu));
        }
    }
    super::precompute(k, &work, |wk, &(l, lu)| {
        let res = (|| -> Result<LoopReadonly> {
            let side_in_surface = if need {
                Some(tlu::is_loopuse_side_in_surface(wk, b, lu, None, None)?.in_surface)
            } else {
                None
            };
            // (as the walk's loop use check: only where the loop use's loop names it back)
            let back = match b.loopuse(lu)?.loop_ {
                Some(owner) => b.loop_(owner)?.loopuse == Some(lu),
                None => false,
            };
            let closed_3d = if back {
                Some(tlu::is_closed_3d(wk, b, lu, true)?)
            } else {
                None
            };
            Ok(LoopReadonly {
                side_in_surface,
                closed_3d,
            })
        })();
        (l, res)
    })
}

/// `SmLoop::AssertValid(SM_NO_WALK)`.
pub(super) fn loop_(
    k: &mut Kernel,
    b: &mut Brep,
    cx: &mut Cx<'_>,
    l: LoopId,
    pre: Option<Result<LoopReadonly>>,
) -> Result<bool> {
    const C: i64 = class::LOOP;
    let this = EntityRef::Loop(l);
    let mut rtn = true;

    // call the base class AssertValid
    if cx.bases() {
        rtn &= base::topology(b, cx, this)?;
    }

    // not upstream: the geometric tests of a loop whose face's neighbourhood passed them on
    // a body before are skipped ([`crate::geom::check_memo`]); the structural ones run
    let geo = !crate::geom::check_memo::loop_clean(k, l);
    // (a precomputed failure is the walk's to meet: it tests the loop itself, so the failure
    // comes where a walk on one thread meets it, after the reports before it, or not at all
    // where the walk does not evaluate what failed)
    let pre = pre.and_then(Result::ok);

    // 0: Loop and the objects it attaches to need to share common contexts
    let primary = b.loop_(l)?.loopuse;
    if let Some(lu) = primary {
        rtn &= cx.rep.this_bool(b, C, this, 0, true)?;
        let ok = if !cx.rep.need(0) || !geo {
            true
        } else if let Some(in_surface) = pre.as_ref().and_then(|p| p.side_in_surface) {
            in_surface
        } else {
            seams::is_loopuse_side_in_surface(k, b, lu)?
        };
        rtn &= cx.rep.this_bool(b, C, this, 2, ok)?;
    }

    // the trimming checks of the loop on its face's surface (status ignored)
    let face = b.loop_(l)?.face;
    if let Some(surface) = b.face(face)?.surface.clone().filter(|_| geo) {
        let tol = b.face(face)?.tolerance;
        crate::error::ignored(crate::topology::trimming_tools::check_loop(
            k,
            b,
            &surface,
            l,
            tol,
            cx.rep.array.as_deref_mut(),
        ))?;
    }

    // GetLoopuses
    let mate = match primary {
        Some(lu) => tlu::other_loopuse(b, lu)?,
        None => None,
    };
    if let (Some(lu1), Some(lu2)) = (primary, mate) {
        // the edgeuses in CCW order
        let edgeuses1 = tlu::edgeuses(b, lu1, None, None)?;
        let edgeuses2 = tlu::edgeuses(b, lu2, None, None)?;
        let n1 = edgeuses1.len();
        let need = cx.rep.need(0);
        rtn &= cx
            .rep
            .this_bool(b, C, this, 5, !need || n1 == edgeuses2.len())?;
        let ok = !need
            || (tlu::is_edge_loopuse(b, lu1)? && n1 > 0)
            || (tlu::is_vertex_loopuse(b, lu1)? && n1 == 0);
        rtn &= cx.rep.this_bool(b, C, this, 3, ok)?;

        if n1 >= 1 {
            let edges1 = edges_of(b, &edgeuses1)?;
            let edges2 = edges_of(b, &edgeuses2)?;

            // look for an edge used just once in the loop
            let mut count: BTreeMap<Option<crate::topology::EdgeId>, usize> = BTreeMap::new();
            for &e in &edges1 {
                *count.entry(e).or_default() += 1;
            }
            let single = edges1.iter().position(|e| count.get(e) == Some(&1));
            let has_single_use_edge = single.is_some();
            let idx1 = single.unwrap_or(n1);
            let edge1 = edges1
                .get(if has_single_use_edge { idx1 } else { 0 })
                .copied()
                .flatten();

            // look for the common edge
            let idx2 = edges2
                .iter()
                .position(|&e| e == edge1)
                .unwrap_or(edges2.len());

            // every primary loopuse edge is an edge of the mate
            let loop_edges2: BTreeSet<Option<crate::topology::EdgeId>> =
                tlu::edges(b, lu2, None)?.into_iter().collect();
            let remaining = tlu::edges(b, lu1, None)?
                .into_iter()
                .filter(|e| !loop_edges2.contains(e))
                .count();
            rtn &= cx.rep.this_bool(b, C, this, 4, !need || remaining == 0)?;

            if n1 > 1 {
                let off = (idx1 + idx2) % n1;
                for i1 in 1..n1 {
                    let i2 = (n1 - i1 + off) % n1;
                    if has_single_use_edge {
                        let (Some(&a), Some(&c)) = (edges1.get(i1), edges2.get(i2)) else {
                            return Err(super::super::invalid(
                                "loop mate has fewer edge uses than the loop use",
                            ));
                        };
                        rtn &= cx.rep.this_bool(b, C, this, 6, !need || a == c)?;
                    }
                }
            }
        }
    }

    let pre_closed = pre.and_then(|p| p.closed_3d);
    if let Some(lu) = primary {
        rtn &= loopuse_with(k, b, cx, lu, pre_closed)?;
    }
    if let Some(lu) = mate {
        rtn &= loopuse_with(k, b, cx, lu, None)?;
    }

    // all done
    Ok(rtn)
}

/// `SmLoopuse::AssertValid(SM_NO_WALK)`.
fn loopuse_with(
    k: &mut Kernel,
    b: &mut Brep,
    cx: &mut Cx<'_>,
    lu: LoopuseId,
    pre_closed: Option<tlu::Closed3d>,
) -> Result<bool> {
    const C: i64 = class::LOOPUSE;
    let this = EntityRef::Loopuse(lu);
    let mut rtn = true;

    // call the base class AssertValid
    if cx.bases() {
        rtn &= base::topology(b, cx, this)?;
    }

    // 0, 1, 2: SmLoopuse and the objects it attaches to need to share common contexts
    let record = *b.loopuse(lu)?;
    let has_start = match record.start {
        LoopuseStart::Edgeuse(eu) => eu.is_some(),
        LoopuseStart::Vertexuse(vu) => vu.is_some(),
        LoopuseStart::Unknown => false,
    };
    if record.loop_.is_some() {
        rtn &= cx.rep.this_bool(b, C, this, 0, true)?;
    }
    if record.mate.is_some() {
        rtn &= cx.rep.this_bool(b, C, this, 1, true)?;
    }
    if has_start {
        rtn &= cx.rep.this_bool(b, C, this, 2, true)?;
    }

    // 3: When Loopuse is used in a Faceuse, it must have a Vertexuse or Edgeuse
    let ok = !cx.rep.need(0) || record.faceuse.is_none() || has_start;
    rtn &= cx.rep.this_bool(b, C, this, 3, ok)?;

    // 5: a Loopuse should form a closed loop in 3d (owned by the primary loopuse); not
    // upstream: skipped for a loop whose face's neighbourhood passed it on a body before
    if let Some(l) = record.loop_ {
        if b.loop_(l)?.loopuse == Some(lu) && !crate::geom::check_memo::loop_clean(k, l) {
            let closed = match pre_closed {
                Some(c) => c,
                None => tlu::is_closed_3d(k, b, lu, true)?,
            };
            let message = if closed.closed {
                String::new()
            } else {
                let eu = super::super::required(closed.edgeuse)?;
                let e = super::super::required(b.edgeuse(eu)?.edge)?;
                let (key, _, _) = super::super::object_info(b, EntityRef::Edge(e).into())?;
                format!(
                    "SmLoopuse::AssertValid - found loop with out of tol of Gap/XSectTol3d:[{}/{}] starting on Edge:[0x{:#x}] ",
                    c_fixed(closed.max_gap, 16, 16),
                    c_fixed(closed.xsect_tol_3d, 16, 16),
                    key.0
                )
            };
            let ok = !cx.rep.need(0) || closed.closed;
            rtn &= cx.rep.add(
                b,
                ok,
                super::Test {
                    class: C,
                    list: 0,
                    index: 5,
                    reporter: this.into(),
                    owner: this.into(),
                    owner_type: C,
                    tol: closed.xsect_tol_3d,
                    message: Some(message.into()),
                },
                || closed.max_gap,
            )?;
        }
    }

    // all done
    Ok(rtn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::assert_array::AssertArray;
    use crate::math::Point3;
    use crate::primitive::api_primitives::create_box;

    /// [`loop_`] of loop `l` on a copy of `b` at level 2 with `pre` precomputed: its result and
    /// its reports, as text.
    fn loop_checked(
        k: &mut Kernel,
        b: &Brep,
        l: LoopId,
        pre: Option<Result<LoopReadonly>>,
    ) -> (String, Vec<String>) {
        let mut b = b.clone_standing_for_self().unwrap();
        let keys = |x: EntityRef| {
            crate::topology::owner_identity_of(crate::topology::NamingScheme::Notify, None, x)
        };
        let index = base::Index::new(&b);
        let given = BTreeSet::new();
        let mut reports = AssertArray::new();
        let got = {
            let mut cx = Cx {
                rep: super::super::Rep {
                    array: Some(&mut reports),
                    level: 2,
                    stitched: false,
                },
                keys: &keys,
                given: &given,
                index: &index,
                edge_sets: super::super::edge::EdgeSets::default(),
                net_gaps: super::super::NetGapCache::default(),
            };
            format!("{:?}", loop_(k, &mut b, &mut cx, l, pre))
        };
        let lines = reports.reports().iter().map(|r| format!("{r:?}")).collect();
        (got, lines)
    }

    /// A loop whose precomputed tests failed is tested by the walk itself (F33): the same
    /// result and reports as with nothing precomputed, not the failure (of a closure the walk
    /// may not even evaluate) ahead of the loop's reports.
    #[test]
    fn a_precomputed_loop_failure_is_left_to_the_walk() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 10.0, 20.0, 30.0).unwrap();
        let loops: Vec<LoopId> = b.loops().ids().collect();
        assert!(!loops.is_empty());
        for l in loops {
            let want = loop_checked(&mut k, &b, l, None);
            let failed = Err(crate::SolidError::invalid_input("test", "closure failed"));
            assert_eq!(loop_checked(&mut k, &b, l, Some(failed)), want, "{l:?}");
        }
    }
}
