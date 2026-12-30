//! A round at the foot of a wall lower than itself whose top edge a hole cuts, made as it is
//! without the hole and then opened over it (solidcraft#41110). The same for a short floor that runs
//! on into a rounded front edge, with a hole across the two or in the rounded edge (solidcraft#39988).
//!
//! The application supplies the operations on its own bodies ([`CarryOnOps`]) and the blend; the
//! kernel says what closes the holes and what opens them ([`solidcore::blend::bitten_end`]).

use solidcore::blend::bitten_end::{bitten_end, covered_holes, BittenEnd, Prism};
use solidcore_record::{Plane, Region2, Vec3};

use super::carry_on::{failed, nothing};
use super::{CarryOnBool, CarryOnOps, StepCause, StepFailure};
use crate::{Body, Error, Result};

/// A solid as a region of a plane swept along its normal (the kernel's [`Prism`]).
#[derive(Debug, Clone, PartialEq)]
pub struct PrismOf {
    /// The region's plane.
    pub plane: Plane,
    /// The region.
    pub region: Region2,
    /// Where along the normal the prism starts and ends.
    pub depth: [f64; 2],
}

/// The holes of a wall lower than its foot's round, one of which cuts its top edge (the kernel's
/// [`BittenEnd`]): each solid is what its prisms have in common.
#[derive(Debug, Clone, PartialEq)]
pub struct Bites {
    /// The thin solids under the wall that close its holes.
    pub plugs: Vec<Vec<PrismOf>>,
    /// The holes carried on out of the wall; `None` where one can't be read.
    pub holes: Option<Vec<Vec<PrismOf>>>,
}

fn prism_of(p: &Prism) -> PrismOf {
    let r = |a: solidcore::Vec3| Vec3::new(a.x, a.y, a.z);
    PrismOf {
        plane: Plane {
            origin: Vec3::new(p.origin.x, p.origin.y, p.origin.z),
            x: r(p.x),
            y: r(p.y),
        },
        region: solidcore_convert::record_region2(&p.region),
        depth: p.depth,
    }
}

fn bites_of(b: &BittenEnd) -> Bites {
    let solids = |all: &Vec<Vec<Prism>>| -> Vec<Vec<PrismOf>> {
        all.iter()
            .map(|solid| solid.iter().map(prism_of).collect())
            .collect()
    };
    Bites {
        plugs: solids(&b.plugs),
        holes: b.holes.as_ref().map(solids),
    }
}

/// For each flat face beside `body`'s straight concave edge `edge` that ends before a round of
/// `radius` touches it and whose end a hole cuts, what closes and opens its holes (the kernel's
/// [`bitten_end`]), and with them the holes the round covers in the face beside: the edge indexed by
/// `order`. Empty where there is none.
///
/// # Errors
/// [`Error::Argument`] for an index past the edges; the kernel's refusals; those of
/// [`Body::copy_with_order`].
pub fn bites_ordered(
    body: &Body,
    order: &crate::Order,
    edge: usize,
    radius: f64,
) -> Result<Vec<Bites>> {
    if !super::size_ok(radius) {
        return Err(Error::Argument);
    }
    let (copy, mapped) = body.copy_with_order(order)?;
    super::with_body("bites", &copy, |k, b| {
        let Some(&e) = mapped.edges.get(edge) else {
            return Ok(Err(Error::Argument));
        };
        let faces = solidcore::blend::carried_face::carried_faces(k, b, e, radius)?;
        let mut out = Vec::new();
        let mut whole = Vec::new();
        for c in &faces {
            match bitten_end(k, b, c, e, radius)? {
                Some(bites) => out.push(bites_of(&bites)),
                None => whole.push(c),
            }
        }
        if out.is_empty() {
            return Ok(Ok(out));
        }
        // the holes in the face beside, which the round covers too
        for c in whole {
            let Some(holes) = covered_holes(k, b, c, radius)? else {
                return Ok(Ok(Vec::new()));
            };
            out.push(bites_of(&holes));
        }
        Ok(Ok(out))
    })?
}

/// What became of a round made with the holes in its wall closed ([`blend_over_bites`]).
#[derive(Debug)]
pub enum OverBites<B> {
    /// The round fails without the holes too.
    No,
    /// The round builds without the holes, but they can't be opened in it here: whatever else
    /// builds on the body with its holes is not that round.
    Refused,
    /// The body with the round, open over the holes.
    Built(B),
}

/// What all of `prisms` have in common.
fn common<O: CarryOnOps>(
    ops: &O,
    prisms: &[PrismOf],
    what: &'static str,
) -> std::result::Result<O::Body, StepFailure<O::Error>> {
    let mut out: Option<O::Body> = None;
    for p in prisms {
        let one = ops
            .extrude(
                &p.plane,
                std::slice::from_ref(&p.region),
                p.depth[0],
                p.depth[1],
            )
            .map_err(failed(what))?;
        let one = one.into_iter().next().ok_or_else(nothing(what))?;
        out = Some(match out {
            None => one,
            Some(before) => ops
                .boolean(&before, &one, CarryOnBool::Intersect)
                .map_err(failed(what))?
                .ok_or_else(nothing(what))?,
        });
    }
    out.ok_or_else(nothing(what))
}

/// A concave round on one straight edge of `body` beside a wall that ends before the round touches
/// it, where a hole cuts the wall's end (`bites`, not empty, as [`bites_ordered`] gives them). The round
/// rolls on over the wall's top edge, and the hole leaves that edge in pieces it can't roll along.
/// With the wall carried on instead ([`super::carry_on`]) it runs on past the wall's end and is cut
/// off there in a ledge (solidcraft#41110). So the holes are closed with thin plugs under the
/// wall's face, `blend` made on that body, and what it adds, less the holes carried on through it,
/// joined to `body`: the body the round made before the holes gives.
///
/// # Errors
/// The step that failed before or after the blend.
pub fn blend_over_bites<O: CarryOnOps>(
    ops: &O,
    body: &O::Body,
    bites: &[Bites],
    blend: impl Fn(&O::Body) -> std::result::Result<O::Body, O::Error>,
) -> std::result::Result<OverBites<O::Body>, StepFailure<O::Error>> {
    let what = "closing the holes in the wall";
    let mut closed: Option<O::Body> = None;
    for plug in bites.iter().flat_map(|b| &b.plugs) {
        let plug = common(ops, plug, what)?;
        let next = ops
            .boolean(closed.as_ref().unwrap_or(body), &plug, CarryOnBool::Union)
            .map_err(failed(what))?;
        closed = Some(next.ok_or_else(nothing(what))?);
    }
    let closed = closed.ok_or_else(nothing(what))?;
    let Ok(rounded) = blend(&closed) else {
        return Ok(OverBites::No);
    };
    let what = "taking the material the round adds without the holes";
    let mut added = ops
        .boolean(&rounded, &closed, CarryOnBool::Cut)
        .map_err(failed(what))?
        .ok_or_else(nothing(what))?;
    let what = "opening the holes through the round";
    for wall in bites {
        let Some(holes) = &wall.holes else {
            return Ok(OverBites::Refused);
        };
        for hole in holes {
            let hole = common(ops, hole, what)?;
            added = ops
                .boolean(&added, &hole, CarryOnBool::Cut)
                .map_err(failed(what))?
                .ok_or_else(nothing(what))?;
        }
    }
    let what = "joining the round to the body";
    let joined = ops
        .boolean(body, &added, CarryOnBool::Union)
        .map_err(failed(what))?
        .ok_or_else(nothing(what))?;
    if !ops
        .keeps_features(&joined)
        .map_err(failed("checking the holes in the bosses beside the edge"))?
    {
        return Ok(OverBites::Refused);
    }
    let joined = ops
        .closed(joined)
        .map_err(failed("checking that the result is closed"))?;
    let what = "measuring the result";
    if ops.volume(&joined).map_err(failed(what))? > ops.volume(body).map_err(failed(what))? {
        Ok(OverBites::Built(joined))
    } else {
        Err(StepFailure {
            what: "checking that the result adds material",
            cause: StepCause::AddsNone,
        })
    }
}
