//! A bounded region's shells with the one that encloses the others first.
//!
//! Not upstream in SMLib: the C API's `PutEnclosingShellsFirst` (`smlib_flat.cpp`, after
//! `SmuConvert`), moved here from SolidCraft's flat-array import, as it is, for every caller that
//! builds a body from data (docs/layers.md §1).
//!
//! SMLib takes the first shell of every region but the infinite one as the shell that encloses
//! the region, the others lying inside it (`SmBrep::AssertValid` test 12). Data may list a
//! region's shells in any order, so the one that encloses all the others is put first, decided
//! by `SmShell::IsInnerShellOf` ([`crate::topology::shell::is_inner_shell_of`]). Candidates are the closed face-use
//! shells whose bounding box can be computed, largest box first (a stable sort: equal boxes keep
//! the data's order). Only `SM_TRUE` counts as inside: `SM_FALSE` and `SM_UNSURE` rule the
//! candidate out, as the C API's `== TRUE`, and a region where no candidate is shown to enclose
//! the others keeps its order. An error with no upstream counterpart (an unported call) refuses,
//! as does a body needing more than [`MAX_CONTAINMENT_TESTS`] containment tests.

use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::query::face::p1::calculate_shell_bounding_box;
use crate::topology::brep::p1::regions;
use crate::topology::shell::{is_inner_shell_of_kept, NestingRays, SM_TRUE};
use crate::topology::{Brep, ShellId};

const OP: &str = "topology::brep::enclosing::put_enclosing_shells_first";

/// The most `SmShell::IsInnerShellOf` calls one body takes; a body that would need more is
/// refused instead of ray casting without end.
pub const MAX_CONTAINMENT_TESTS: usize = 1 << 16;

std::thread_local! {
    static CONTAINMENT_TESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Number of `SmShell::IsInnerShellOf` containment tests run by [`put_enclosing_shells_first`] on
/// the current thread.
#[must_use]
pub fn containment_tests() -> usize {
    CONTAINMENT_TESTS.with(std::cell::Cell::get)
}

/// Puts each bounded region's enclosing shell first in its list.
///
/// # Errors
///
/// `InvalidInput` past [`MAX_CONTAINMENT_TESTS`]; an unported bounding box; those of the
/// topology walk and of [`crate::topology::shell::is_inner_shell_of`].
pub fn put_enclosing_shells_first(k: &mut Kernel, b: &mut Brep) -> Result<()> {
    put_enclosing_shells_first_with_bbox(k, b, |k, b, shell| {
        calculate_shell_bounding_box(k, b, shell, false)
    })
}

fn put_enclosing_shells_first_with_bbox(
    k: &mut Kernel,
    b: &mut Brep,
    mut bounding_box: impl FnMut(&mut Kernel, &Brep, ShellId) -> Result<crate::geom::extent3d::Extent3d>,
) -> Result<()> {
    let infinite = b.infinite_region();
    let mut tests = 0usize;
    // the body's search trees, one for all its shells
    let mut rays = None;
    for r in regions(b, None)? {
        if Some(r) == infinite {
            continue;
        }
        let shells = b.region(r)?.shells.clone();
        if shells.len() < 2 {
            continue;
        }
        let mut candidates: Vec<(f64, ShellId)> = Vec::new();
        for &s in &shells {
            let rec = b.shell(s)?;
            if !rec.is_faceuse_shell() || !rec.is_closed(b, s)? {
                continue;
            }
            match bounding_box(k, b, s) {
                Ok(bx) => {
                    let size = bx.size();
                    candidates.push((size.x * size.y * size.z, s));
                }
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                // != SM_SUCCESS: not a candidate
                Err(_) => {}
            }
        }
        // stable: equal boxes keep the data's order; NaN volumes sort last
        candidates.sort_by(|a, c| match (a.0.is_nan(), c.0.is_nan()) {
            (true, false) => core::cmp::Ordering::Greater,
            (false, true) => core::cmp::Ordering::Less,
            (true, true) => core::cmp::Ordering::Equal,
            (false, false) => c.0.total_cmp(&a.0),
        });
        for &(_, candidate) in &candidates {
            let mut encloses = true;
            for &s in &shells {
                if s == candidate {
                    continue;
                }
                tests += 1;
                CONTAINMENT_TESTS.with(|c| c.set(c.get().saturating_add(1)));
                if tests > MAX_CONTAINMENT_TESTS {
                    return Err(SolidError::invalid_input(
                        OP,
                        "too many shells to order (SmShell::IsInnerShellOf)",
                    ));
                }
                let rays = rays.get_or_insert_with(|| NestingRays::new(b));
                if is_inner_shell_of_kept(k, b, s, Some(candidate), rays)? != SM_TRUE {
                    encloses = false;
                    break;
                }
            }
            if encloses {
                // SmRegion::SetList(candidate): the circular list now starts at it
                let list = &mut b.region_mut(r)?.shells;
                if let Some(at) = list.iter().position(|&s| s == candidate) {
                    let (Some(tail), Some(head)) = (list.get(at..), list.get(..at)) else {
                        continue;
                    };
                    *list = tail.iter().chain(head).copied().collect();
                }
                break;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::api_brep::boolean_difference;
    use crate::math::Point3;
    use crate::primitive::api_primitives::create_box;

    #[test]
    fn cancellation_status_enclosing_shell_boxes_do_not_become_missing_candidates() {
        let mut k = Kernel::default();
        let outer = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let inner = create_box(&mut k, Point3::new(2.0, 2.0, 2.0), 2.0, 2.0, 2.0).unwrap();
        let original = boolean_difference(&mut k, outer, inner).unwrap();
        for error in [
            SolidError::cancelled("shell-box"),
            SolidError::unported("shell-box", "unit"),
            SolidError::FaceTrimsUnavailable {
                operation: "shell-box",
                entity: crate::error::EntityRef::Face(crate::topology::FaceId::from_index(0)),
            },
        ] {
            let mut b = original.clone_standing_for_self().unwrap();
            let mut reached = 0;
            let result = put_enclosing_shells_first_with_bbox(&mut k, &mut b, |_, _, _| {
                reached += 1;
                Err(error.clone())
            });
            assert_eq!(reached, 1, "the hollow box must reach a closed-shell box");
            assert_eq!(result, Err(error));
        }
    }

    #[test]
    fn nan_shell_box_volume_does_not_panic_and_places_enclosing_shell_first() {
        let mut k = Kernel::default();
        let outer = create_box(&mut k, Point3::ZERO, 20.0, 20.0, 20.0).unwrap();
        let inner_a = create_box(&mut k, Point3::new(2.0, 2.0, 2.0), 2.0, 2.0, 2.0).unwrap();
        let inner_b = create_box(&mut k, Point3::new(10.0, 10.0, 10.0), 3.0, 3.0, 3.0).unwrap();
        let step = boolean_difference(&mut k, outer, inner_a).unwrap();
        let mut b = boolean_difference(&mut k, step, inner_b).unwrap();
        let infinite = b.infinite_region();
        let r = regions(&b, None)
            .unwrap()
            .into_iter()
            .find(|&r| Some(r) != infinite)
            .unwrap();
        // Rotate the shell list so a smaller/inner shell starts first if needed,
        // and assign a NaN-volume box (0.0 * inf) to one shell plus distinct finite
        // boxes to the others to trigger Rust's sort_by total-order check.
        let shells = b.region(r).unwrap().shells.clone();
        assert!(shells.len() >= 3, "expected outer shell and two voids");
        let outer_shell = shells[0];
        b.region_mut(r).unwrap().shells.rotate_left(1);
        let rotated = b.region(r).unwrap().shells.clone();
        let nan_box = crate::geom::extent3d::Extent3d::from_points(
            Point3::ZERO,
            Point3::new(0.0, f64::INFINITY, 1.0),
        );
        let nan_vol = nan_box.size().x * nan_box.size().y * nan_box.size().z;
        assert!(nan_vol.is_nan(), "expected NaN volume, got {nan_vol}");
        let before = containment_tests();
        let res = put_enclosing_shells_first_with_bbox(&mut k, &mut b, |_, _, s| {
            let idx = rotated.iter().position(|&x| x == s).unwrap_or(0);
            if s == outer_shell {
                Ok(crate::geom::extent3d::Extent3d::from_points(
                    Point3::ZERO,
                    Point3::new(20.0, 20.0, 20.0),
                ))
            } else if idx == 0 {
                Ok(nan_box)
            } else {
                let side = 2.0 + idx as f64;
                Ok(crate::geom::extent3d::Extent3d::from_points(
                    Point3::ZERO,
                    Point3::new(side, side, side),
                ))
            }
        });
        assert_eq!(res, Ok(()));
        assert_eq!(b.region(r).unwrap().shells[0], outer_shell);
        assert_eq!(containment_tests() - before, shells.len() - 1);
    }
}
