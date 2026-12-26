//! Not upstream: a second try at a refused shell, held to a count of work (solidcraft#38871).
//!
//! Upstream: none (solidcore-native).
//!
//! Most shells that are refused stay refused, and each try is a whole shell. So a second try
//! - comes only after what it is made for, which its caller checks;
//! - starts no other second try inside itself, which its caller sees to;
//! - ends after [`SECOND_TRY_POLLS`] checks of the kernel for a cancellation, and at once on one.
//!
//! The checks are counted, not timed, so a shell builds or is refused alike on every machine
//! ([`CancelToken::with_fuel`]).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::error::Result;
use crate::kernel::{CancelToken, Kernel};

const OP: &str = "offset::offset_executive::second_try";

/// The most checks of the kernel a second try runs for: twice what the largest of 104 blocks with
/// slots that one built took, 999,120 with 40 cuts. The 99 with two or three slots took up to
/// 206,421.
pub(super) const SECOND_TRY_POLLS: u64 = 2_000_000;

/// `run`'s result, a second try at a shell that was refused, within [`SECOND_TRY_POLLS`] checks;
/// `None` where it fails or its work is spent, and then the caller's first refusal stands.
///
/// # Errors
///
/// A cancellation of the caller's, or the caller's own work budget spent.
pub(super) fn within_its_work<T>(
    kernel: &mut Kernel,
    run: impl FnOnce(&mut Kernel) -> Result<T>,
) -> Result<Option<T>> {
    let caller = kernel.cancel_token().cloned();
    let work = CancelToken::with_fuel(SECOND_TRY_POLLS);
    kernel.set_cancel_token(match &caller {
        Some(caller) => work.either(caller),
        None => work.clone(),
    });
    let made = run(kernel);
    match caller {
        Some(caller) => kernel.set_cancel_token(caller),
        None => kernel.clear_cancel_token(),
    }
    match made {
        Ok(made) => Ok(Some(made)),
        // (the try's own work spent is no stop of the caller's: that one is asked for beside it)
        Err(e) if e.is_cancelled() && work.out_of_fuel().is_none() => Err(e),
        Err(e) if e.is_cancelled() => kernel.check_cancelled(OP).map(|()| None),
        Err(_) => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::super::p2::{shell_brep_simple, OffsetOptions, ShellOptions};
    use super::*;
    use crate::boolean::api_brep::boolean_difference;
    use crate::error::SolidError;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::math::Point3;
    use crate::primitive::api_primitives::create_box;
    use crate::topology::brep::{p1 as bp1, p5 as bp5};
    use crate::topology::{vertex, Brep, FaceId};

    /// Checks until one stops it, counting them.
    fn until_stopped(kernel: &Kernel, checks: &mut u64) -> Result<()> {
        loop {
            kernel.check_cancelled(OP)?;
            *checks += 1;
        }
    }

    /// It spends its work and no more, and the first refusal stands. Twice the same.
    #[test]
    fn a_second_try_ends_with_its_work() {
        let mut k = Kernel::default();
        for _ in 0..2 {
            let mut checks = 0;
            let made = within_its_work(&mut k, |k| until_stopped(k, &mut checks));
            assert!(matches!(made, Ok(None)), "{made:?}");
            assert_eq!(checks, SECOND_TRY_POLLS);
            assert!(k.cancel_token().is_none());
        }
    }

    /// A try that takes just the limit is made; with one check more the first refusal stands.
    #[test]
    fn a_second_try_is_made_up_to_its_limit() {
        let mut k = Kernel::default();
        for (checks, made) in [(SECOND_TRY_POLLS, true), (SECOND_TRY_POLLS + 1, false)] {
            let got = within_its_work(&mut k, |k| {
                for _ in 0..checks {
                    k.check_cancelled(OP)?;
                }
                Ok(())
            });
            assert_eq!(got.unwrap().is_some(), made, "{checks}");
        }
    }

    /// A cancellation of the caller's ends it at once and is the answer, also where the try's
    /// work is spent by then; so is the caller's own budget spent.
    #[test]
    fn a_second_try_ends_with_a_cancellation() {
        for spent in [false, true] {
            let mut k = Kernel::default();
            let caller = CancelToken::new();
            k.set_cancel_token(caller.clone());
            let mut checks = 0;
            let made = within_its_work(&mut k, |k| {
                if spent {
                    let _ = until_stopped(k, &mut 0);
                }
                caller.cancel();
                until_stopped(k, &mut checks)
            });
            assert!(
                matches!(made, Err(SolidError::Cancelled { .. })),
                "{made:?}"
            );
            assert_eq!(checks, 0);
        }
        let mut k = Kernel::default();
        k.set_cancel_token(CancelToken::with_fuel(5));
        let mut checks = 0;
        let made = within_its_work(&mut k, |k| until_stopped(k, &mut checks));
        assert!(
            matches!(made, Err(SolidError::OutOfFuel { .. })),
            "{made:?}"
        );
        assert_eq!(checks, 5);
    }

    /// A slot's box: a corner of its plan, the two corners beside it, its floor and its height.
    type Slot = ([[f64; 2]; 3], f64, f64);

    /// A block 30 x 24 x 20 with `slots` cut into it.
    fn slotted(k: &mut Kernel, slots: [Slot; 3]) -> Brep {
        let mut block = create_box(k, Point3::ZERO, 30.0, 24.0, 20.0).unwrap();
        for ([at, x, y], z, height) in slots {
            let [at, x, y] = [at, x, y].map(|[u, v]| Point3::new(u, v, z));
            let (long, wide) = (at.distance(x), at.distance(y));
            let mut slot = create_box(k, Point3::ZERO, long, wide, height).unwrap();
            let [x, y] = [x, y].map(|p| (p - at).unitize().unwrap());
            let place = Axis2Placement::from_stored(at, x, y);
            bp5::transform(k, &mut slot, &place, None, false).unwrap();
            block = boolean_difference(k, block, slot).unwrap();
        }
        block
    }

    /// The faces of `b` flat at the height `z`.
    fn flat_at(b: &Brep, z: f64) -> Vec<FaceId> {
        let mut flat = Vec::new();
        for f in bp1::faces(b, None).unwrap() {
            let mut corners = crate::topology::topology_traverser::face_edges(b, f)
                .unwrap()
                .into_iter()
                .flat_map(|e| {
                    let (v, w) = crate::topology::edge::start_end_vertices(b, e).unwrap();
                    [v, w]
                })
                .flatten();
            if corners.all(|v| (vertex::point(b, v).unwrap().z - z).abs() < 1e-9) {
                flat.push(f);
            }
        }
        flat
    }

    /// The shell of `b`, 2 thick, and how many shells it took.
    fn shelled(k: &mut Kernel, b: &Brep, open: &[FaceId], touching: bool) -> (Result<Brep>, u64) {
        let options = ShellOptions {
            offset: OffsetOptions {
                distance: -2.0,
                extend_convex_edges: true,
                merge_results: true,
            },
            create_offset_solid: true,
            merge_sheet_side_walls: true,
        };
        let before = k.work_counters.shells();
        let made = if touching {
            k.with_touching_wall_rules(|k| shell_brep_simple(k, b, options, open))
        } else {
            shell_brep_simple(k, b, options, open)
        };
        (made, k.work_counters.shells() - before)
    }

    /// Beside slots that cross at different heights a shell gets one second try, which makes the
    /// shell once, or twice where its short walls are left alone too: the block of
    /// solidcraft#38871, which it builds, and one with the floor of its lower slots open too, which
    /// it does not. By the rules for a touching wall, a second try themselves, there is none.
    #[test]
    fn a_second_try_starts_no_other() {
        let first: [Slot; 3] = [
            ([[25.0, 2.0], [35.0, 2.0], [25.0, 22.0]], 9.0, 3.0),
            (
                [
                    [18.839_745_962_155_61, 12.669_872_981_077_805],
                    [36.160_254_037_844_39, 2.669_872_981_077_807],
                    [23.839_745_962_155_61, 21.330_127_018_922_195],
                ],
                9.0,
                3.0,
            ),
            (
                [
                    [20.035_494_925_742_91, 29.904_143_758_586_955],
                    [32.714_042_777_963_9, 2.714_910_147_487_451],
                    [27.285_957_222_036_11, 33.285_089_852_512_55],
                ],
                9.0,
                2.0,
            ),
        ];
        let second: [Slot; 3] = [
            (
                [
                    [25.150_395, 1.208_177],
                    [34.278_727, 1.208_177],
                    [25.150_395, 21.321_973],
                ],
                9.0,
                3.0,
            ),
            (
                [
                    [18.807_669_660_063_69, 11.374_907_804_820_976],
                    [35.559_438_017_922_02, 3.455_192_712_608_841_5],
                    [23.210_829_982_077_986, 20.688_465_287_391_153],
                ],
                9.0,
                3.0,
            ),
            (
                [
                    [21.948_428_553_317_882, 30.741_760_747_200_38],
                    [32.264_938_295_629_236, 2.571_392_862_900_487_4],
                    [29.598_403_704_370_767, 33.543_323_137_099_51],
                ],
                10.0,
                1.0,
            ),
        ];
        for (slots, floor_open) in [(first, false), (second, true)] {
            let mut k = Kernel::default();
            let block = slotted(&mut k, slots);
            let mut open = flat_at(&block, 0.0);
            assert_eq!(open.len(), 1);
            if floor_open {
                open.extend(flat_at(&block, 9.0));
                assert_eq!(open.len(), 2);
            }
            let (made, tries) = shelled(&mut k, &block, &open, false);
            assert_eq!(made.is_ok(), !floor_open, "{:?}", made.err());
            let (thin, first_try) = shelled(&mut k, &block, &open, true);
            assert!(thin.is_err(), "the first try's wall is too thin");
            let more = tries - first_try;
            assert!((1..=2).contains(&more), "{tries} shells, {first_try} first");
        }
    }
}
