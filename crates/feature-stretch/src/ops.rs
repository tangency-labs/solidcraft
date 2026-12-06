//! Stretch's recipe: the body cut by the plan's planes, the band behind the cut doubled and
//! scaled, the part ahead moved, and the pieces joined, all with the SolidCraft kernel
//! (`half_space`, `transform_matrix`, `union_all`). Whether a band or slab is a prism is the
//! kernel's `prism_band`.

use solidcraft_kernel::{Body, KernelError, Result};
use solidcraft_math::{Plane, Vec3};

use crate::plan::{CutPlane, Refusal, Stretch};

/// Why a stretch did not build.
#[derive(Clone, Debug, PartialEq)]
pub enum Refused {
    /// The plan's refusal: a bad argument, a plane that misses, a face crossing the band, or a
    /// shrink deeper than the body in front of the plane.
    Stretch(Refusal),
    /// A shrink whose slab is no prism: why, and the longest shrink found that builds.
    Shrink {
        /// What crosses the slab.
        why: Refusal,
        /// The longest shrink that builds at this plane.
        most: f64,
    },
}

fn empty() -> KernelError {
    KernelError::Failed("Stretch: a cut left no part where the plan has one".into())
}

/// `body` stretched by `distance` along `normal` at the plane through `at`: the part on the
/// normal's side of the plane moves by the distance (a negative distance shrinks it), the rest
/// stays where it is. `body` is unchanged.
///
/// # Errors
/// The kernel's, from the cuts, maps and unions, and when a cut leaves no part where the plan
/// has one.
pub fn stretch(body: &Body, at: [f64; 3], normal: [f64; 3], distance: f64) -> Result<std::result::Result<Body, Refused>> {
    let b = body.exact_bounds()?;
    let s = match Stretch::of_box(b.min.into(), b.max.into(), at, normal, distance) {
        Ok(s) => s,
        Err(why) => return Ok(Err(Refused::Stretch(why))),
    };
    if s.is_nothing() {
        return Ok(Ok(body.clone()));
    }
    if s.grows() { lengthen(body, &s) } else { shrink(body, &s) }
}

/// The lengthening: the deepest band behind the cut that is a prism, doubled and scaled.
fn lengthen(body: &Body, s: &Stretch) -> Result<std::result::Result<Body, Refused>> {
    let cut = s.cut();
    let mut found = None;
    let mut why = Refusal::Misses;
    for (depth, base) in s.band_depths() {
        match prism(body, s, &base, &cut)? {
            Ok(()) => {
                found = Some(depth);
                break;
            }
            Err(w) => why = w,
        }
    }
    let Some(depth) = found else {
        return Ok(Err(Refused::Stretch(why)));
    };
    // The body is cut once; the band is doubled by joining it to a moved copy of itself, then
    // scaled once. Lengthening a pass's result again compounds what each scale does to the
    // band's edges, and a thin band near the side that stays would take thousands of passes.
    let Some(plan) = s.lengthen(depth) else {
        return Ok(Ok(body.clone()));
    };
    let mut band = slab(body, &plan.base, &plan.cut)?.ok_or_else(empty)?;
    let behind = side(body, &plan.base, false)?;
    let ahead = side(body, &plan.cut, true)?.ok_or_else(empty)?;
    for doubling in &plan.doublings {
        let copy = solidcraft_kernel::ops::transform_matrix(&band, *doubling)?;
        band = solidcraft_kernel::ops::union_all(&[&band, &copy])?;
    }
    let band = solidcraft_kernel::ops::transform_matrix(&band, plan.scale)?;
    let ahead = solidcraft_kernel::ops::transform_matrix(&ahead, plan.shift)?;
    let pieces: Vec<&Body> = behind.iter().chain([&band, &ahead]).collect();
    Ok(Ok(solidcraft_kernel::ops::union_all(&pieces)?))
}

/// The shrink: the slab in front of the cut taken out, the part ahead moved back.
fn shrink(body: &Body, s: &Stretch) -> Result<std::result::Result<Body, Refused>> {
    let plan = match s.shrink() {
        Ok(plan) => plan,
        Err(why) => return Ok(Err(Refused::Stretch(why))),
    };
    let checked = if s.is_thin_shrink() { Ok(()) } else { prism(body, s, &plan.cut, &plan.far)? };
    if let Err(why) = checked {
        let mut search = s.shrink_search();
        while let Some((_, far)) = search.next(s) {
            let fits = prism(body, s, &plan.cut, &far)?.is_ok();
            search.found(fits);
        }
        return Ok(Err(Refused::Shrink { why, most: search.most() }));
    }
    let behind = side(body, &plan.cut, false)?.ok_or_else(empty)?;
    let ahead = side(body, &plan.far, true)?.ok_or_else(empty)?;
    let ahead = solidcraft_kernel::ops::transform_matrix(&ahead, plan.shift)?;
    Ok(Ok(solidcraft_kernel::ops::union_all(&[&behind, &ahead])?))
}

/// Whether the slab of `body` from `from` to `to` is a prism along the stretch's direction.
fn prism(body: &Body, s: &Stretch, from: &CutPlane, to: &CutPlane) -> Result<std::result::Result<(), Refusal>> {
    let Some(piece) = slab(body, from, to)? else {
        return Ok(Err(Refusal::Misses));
    };
    Ok(match solidcraft_kernel::prism_band(&piece, s.direction().into(), from.level, to.level, s.eps())? {
        None => Ok(()),
        Some((crossing, at)) => Err(Refusal::Crosses { crossing, at: at.into() }),
    })
}

/// The part of `body` between the planes `from` and `to`, `None` when the planes leave none.
fn slab(body: &Body, from: &CutPlane, to: &CutPlane) -> Result<Option<Body>> {
    let Some(ahead) = side(body, from, true)? else {
        return Ok(None);
    };
    side(&ahead, to, false)
}

/// The part of `body` on one side of `plane`: ahead of it (on its normal's side, the part that
/// moves) or behind it (the part that stays). `None` when nothing is there.
fn side(body: &Body, plane: &CutPlane, ahead: bool) -> Result<Option<Body>> {
    let p = Plane { origin: Vec3::from(plane.origin), x: Vec3::from(plane.u), y: Vec3::from(plane.v) };
    Ok(solidcraft_kernel::half_space(body, &p, ahead)?.0)
}

#[cfg(test)]
#[path = "ops_tests.rs"]
mod tests;
