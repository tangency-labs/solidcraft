//! Compatible retained affine screw supports and their connected turn covers.
//!
//! Zero radial coefficients and no radial law define the same motion. All other
//! coefficients, signed offsets and charts are compared literally, but for a move along
//! the axis, which is carried apart ([`Shift`]). A shared
//! station is an exact chart endpoint, not a snapped trim coordinate.
//! Deviations: new construction; iteration is bounded by the input members.

use super::{bad, Result, Surface, Vec3};
use crate::kernel::Kernel;
use crate::surface::procedural_sweep::section_order::{along_and_across, coaxial_drift};
use crate::surface::procedural_sweep::{ProceduralSweep, ScrewMotion};
use crate::sweep::screw::verified_screw_definition;
use crate::topology::{Brep, FaceId};
use solidcore_kernel::blend::fillet_section::interval::Ivl;

type Source = ([Vec3; 2], [f64; 2], f64);
pub(super) type Member<'a> = (FaceId, &'a ProceduralSweep, Source, Source);

/// How far a family's flanks move along the axis, and how far off it at most they and their
/// motions' axes are for rounding.
#[derive(Clone, Copy)]
pub(super) struct Shift {
    pub along: Ivl,
    pub across: f64,
}

pub(super) struct Family<'a> {
    pub members: Vec<Member<'a>>,
    pub turns: [f64; 2],
    pub shift: Shift,
}

impl<'a> Family<'a> {
    pub fn first(&self) -> Result<&Member<'a>> {
        self.members
            .first()
            .ok_or_else(|| bad("empty thread family"))
    }

    fn cover(&mut self) -> Result<()> {
        self.members.sort_by(|a, b| {
            a.1.stations()
                .first()
                .copied()
                .unwrap_or(f64::NAN)
                .total_cmp(&b.1.stations().first().copied().unwrap_or(f64::NAN))
                .then(a.0.cmp(&b.0))
        });
        let mut previous: Option<&ProceduralSweep> = None;
        for (_, member, _, _) in &self.members {
            let (Some(&start), Some(&end)) = (member.stations().first(), member.stations().last())
            else {
                return Err(bad("thread member has no turn chart"));
            };
            if !start.is_finite() || !end.is_finite() || start >= end {
                return Err(bad("thread member has an invalid turn chart"));
            }
            if let Some(prior) = previous {
                if start > self.turns[1] {
                    return Err(bad("thread family has a gap in its turn cover"));
                }
                if start < self.turns[1] && !prior.same_affine_screw_chart(member)? {
                    return Err(bad("overlapping thread members have different charts"));
                }
                self.turns[1] = self.turns[1].max(end);
            } else {
                self.turns = [start, end];
            }
            if previous.is_none() || end >= self.turns[1] {
                previous = Some(member);
            }
        }
        Ok(())
    }
}

pub(super) fn same_motion(a: Option<&ScrewMotion>, b: Option<&ScrewMotion>) -> bool {
    matches!((a, b), (Some(a), Some(b))
        if a.invariant_motion().is_some_and(|a| Some(a) == b.invariant_motion()))
}

/// Whether two motions are the same wherever along the axis their origins stand, their axes no
/// more than `slack` apart: how far apart at most. A flank moved along the axis has its motion's
/// origin moved with it, and the other flank's stays where it was.
pub(super) fn coaxial(
    a: Option<&ScrewMotion>,
    b: Option<&ScrewMotion>,
    slack: f64,
) -> Result<Option<f64>> {
    let (Some(a), Some(b)) = (a, b) else {
        return Ok(None);
    };
    Ok(coaxial_drift(a, b)?.filter(|&drift| drift <= slack))
}

/// Pick the motion from a moved flank. A second edited motion needs its own
/// envelope and is not included in this single-thread certificate.
pub(super) fn edited_motion<'a>(
    body: &'a Brep,
    moved: &[FaceId],
) -> Result<Option<&'a ScrewMotion>> {
    motion_of(body, moved, |a, b| Ok(same_motion(Some(a), Some(b))))
}

/// [`edited_motion`] where a flank may have been carried along the axis before: its motion then
/// starts elsewhere on the same axis, no more than `slack` beside it ([`coaxial`]).
pub(super) fn edited_motion_along<'a>(
    body: &'a Brep,
    moved: &[FaceId],
    slack: f64,
) -> Result<Option<&'a ScrewMotion>> {
    motion_of(body, moved, |a, b| {
        Ok(coaxial(Some(a), Some(b), slack)?.is_some())
    })
}

/// The first motion of the flanks among `moved`; `None` where another is not `alike`.
fn motion_of<'a>(
    body: &'a Brep,
    moved: &[FaceId],
    alike: impl Fn(&ScrewMotion, &ScrewMotion) -> Result<bool>,
) -> Result<Option<&'a ScrewMotion>> {
    let mut motion = None;
    for &id in moved {
        let Some(next) = body
            .face(id)?
            .surface
            .as_ref()
            .and_then(Surface::kept_sweep)
            .and_then(ProceduralSweep::screw)
        else {
            continue;
        };
        if let Some(first) = motion {
            if !alike(first, next)? {
                return Ok(None);
            }
        } else {
            motion = Some(next);
        }
    }
    Ok(motion)
}

pub(super) fn collect<'a>(
    k: &Kernel,
    body: &Brep,
    faces: &[FaceId],
    replacements: &'a [Surface],
    motion: &ScrewMotion,
    slack: f64,
) -> Result<Option<Vec<Family<'a>>>> {
    let mut families: Vec<Family<'a>> = Vec::new();
    for (&id, new) in faces.iter().zip(replacements) {
        let screw = new.kept_sweep().and_then(ProceduralSweep::screw);
        let Some(off_new) = coaxial(screw, Some(motion), slack)? else {
            continue;
        };
        let Some(new) = verified_screw_definition(k, new)? else {
            return Ok(None);
        };
        let Some(old) = body.face(id)?.surface.as_ref() else {
            return Ok(None);
        };
        let Some(old) = verified_screw_definition(k, old)? else {
            return Ok(None);
        };
        let (Some(source), Some(target)) = (old.affine_screw_source()?, new.affine_screw_source()?)
        else {
            return Ok(None);
        };
        let source = (source.points, source.parameters, source.distance);
        let target = (target.points, target.parameters, target.distance);
        let Some(off_old) = coaxial(old.screw(), Some(motion), slack)? else {
            return Ok(None);
        };
        if source.1 != target.1 {
            return Ok(None);
        }
        let ([a, b], [c, d]) = (source.0, target.0);
        let (first, off_first) = along_and_across(a, c, motion.axis())?;
        let (second, off_second) = along_and_across(b, d, motion.axis())?;
        let across = [off_new, off_old, off_first, off_second]
            .into_iter()
            .fold(0.0, f64::max);
        // (a flank moved any other way is not this operation's)
        if across.is_nan() || across > slack || !first.is_finite() || !second.is_finite() {
            return Ok(None);
        }
        let shift = Shift {
            along: first.hull(second),
            across,
        };
        if old.definition_map() != new.definition_map() || old.stations() != new.stations() {
            return Err(bad("thread replacement changes its retained chart"));
        }
        let (a, b, _) = new.definition_map();
        if a.into_iter().chain(b).any(|v| !v.is_finite()) || b.contains(&0.0) {
            return Err(bad("thread member has a singular parameter map"));
        }
        let mut group = None;
        for (i, family) in families.iter().enumerate() {
            let first = family.first()?;
            if first.2 == source && first.3 == target {
                if !same_motion(first.1.screw(), new.screw())
                    || first.1.definition_map() != new.definition_map()
                    || first.1.profile().natural_interval() != new.profile().natural_interval()
                {
                    return Err(bad("thread family has incompatible source charts"));
                }
                group = Some(i);
                break;
            }
        }
        let member = (id, new, source, target);
        if let Some(i) = group {
            families
                .get_mut(i)
                .ok_or_else(|| bad("missing thread family"))?
                .members
                .push(member);
        } else {
            if families.len() == 2 {
                return Ok(None);
            }
            families.push(Family {
                members: vec![member],
                turns: [0.0, 0.0],
                shift,
            });
        }
    }
    for family in &mut families {
        family.cover()?;
    }
    Ok(Some(families))
}
