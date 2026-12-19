//! Not upstream (tangency-labs/solidcraft#12993): the equal chamfer of a bore's rim (or a
//! boss's) that a thread's groove crosses, which the blend executives refuse where the flat
//! face narrows to a point beside the groove, built as the cut by the chamfer's cone. The
//! kernel decides where that applies and lays out the cone's section
//! ([`solidcore::blend::rim_cone`]); this turns the section about the axis, checks that the
//! part's material within it is the ring the chamfer takes off the bore as it was before it
//! was threaded and nothing else, and cuts it.

use solidcore::blend::rim_cone::{plan, threaded_rim, RimCone};
use solidcore::math::{Point3, Vec3};
use solidcore::topology::{Brep, EdgeId};

use super::done;
use crate::body::{Body, Contract, Expect, Proof};
use crate::boolean::boolean;
use crate::session::{read_body, with_body};
use crate::sweep::{revolve, Curve};
use crate::{BooleanOp, Error, FitKind, Result, RoomReason};

/// The equal chamfer of `body`'s edges `edges` (through `order`, or the body's own edge order),
/// `each` its distance on every one, as the cut by its cone ([`RimCone`]), where the geometry
/// is that construction's event: a rim a modelled thread's groove crosses ([`plan`]). The
/// blend's executives refuse every such rim (the flat face narrows to a point where the
/// groove's curves leave the crest's arc tangentially), so the event is read before they run,
/// and where it holds this is the one construction tried. A cheap read of `body`'s topology
/// ([`crosses_a_screw_wall`]) comes first, so a chamfer of any other edge costs no copy. The
/// plan, the cut and the result's checks then read one copy of `body`, taken once. The part's
/// material within the cone's section must be the ring the chamfer takes off the bore as it
/// was before it was threaded: some, no more than that ring ([`RimCone::takes_only_the_ring`]),
/// and bounded by the cone and the rim's faces alone ([`RimCone::holds_only_the_ring`]: no
/// material in the section's margins, no other face of the part where the chamfer would run
/// off the flat face). Under `contract` the result is held to what the blend's own passes hold
/// theirs to. `body` takes the result only if nothing has opened it to change since the copy
/// ([`Body::take_from_unchanged`]), and the faces the cut made (those on the cone,
/// [`RimCone::cone_faces`]) are returned by index in its native face list. `None`, `body`
/// untouched, only where the construction does not apply: the sizes differ, an index is past
/// the edge list, or there is no plan.
///
/// # Errors
/// Once the plan applies, `body` untouched: [`Error::TooLarge`] (no size named, why
/// [`RoomReason::RunsIntoMaterial`], at the middle of the crest's arc) where the material
/// within the section is not the ring's alone; [`Error::Unsupported`] where a boolean gives
/// nothing or the cut made no face on the cone. The kernel's errors from the topology read,
/// the plan, the revolve, the booleans, the volume and the faces' checks; the contract's
/// refusals; [`Error::ChangedMeanwhile`], `body` as the other call left it, where another call
/// changed `body` while the cut was built.
pub(super) fn chamfer_by_cone(
    body: &Body,
    selected: &super::Content,
    order: Option<&crate::Order>,
    edges: &[usize],
    each: &[f64],
    contract: Contract,
) -> Result<Option<Vec<usize>>> {
    let Some((&d, rest)) = each.split_first() else {
        return Ok(None);
    };
    if rest.iter().any(|&x| x != d) {
        return Ok(None);
    }
    // the picks on the rim: a tangent chain from it runs on along the thread's crest, whose
    // edges the rim's chamfer trims whichever are picked
    let threaded = crate::session::read_held("chamfer_by_cone", body, |_, b| {
        if b.content() != *selected {
            return Ok(Err(Error::ChangedMeanwhile));
        }
        let edge_order = order.map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let Some(picked) = picked(b, &edge_order, edges) else {
            return Ok(Ok(None));
        };
        let Some(rim) = threaded_rim(b, &picked)? else {
            return Ok(Ok(None));
        };
        let on_rim: Vec<usize> = edges
            .iter()
            .zip(&picked)
            .filter(|(_, e)| rim.contains(e))
            .map(|(&i, _)| i)
            .collect();
        Ok(Ok::<_, Error>(Some(on_rim)))
    })??;
    let Some(edges) = threaded else {
        return Ok(None);
    };
    let edges = &edges[..];
    let (snapshot, copied_order, seen) = super::copy_for_picks(body, selected, order)?;
    let planned = with_body("chamfer_by_cone", &snapshot, |k, b| {
        let edge_order = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let Some(picked) = picked(b, &edge_order, edges) else {
            return Ok(Ok(None));
        };
        let Some(cone) = plan(k, b, &picked, d)? else {
            return Ok(Ok(None));
        };
        let expect = Expect::under(k, b, Proof::default(), contract)?;
        Ok(Ok::<_, Error>(Some((cone, expect))))
    })??;
    let Some((cone, expect)) = planned else {
        return Ok(None);
    };
    // from here the plan applies: this is the rim's one construction, and where it does not
    // build that is the answer, refused or failed with its own reason
    cut_by_cone(
        body,
        snapshot,
        seen,
        &cone,
        expect,
        contract,
        Within::OnlyTheRing,
    )
    .map(Some)
}

/// The chamfer of a thread's end on `body`, the cut by its cone ([`RimCone::at_end`]): the
/// crest's circle about `axis` (the end's flat face's outward normal) through `centre` on that
/// face, of `radius`, the chamfer's foot `distance` in from it along the face (out from it in a
/// bore) and `depth` down the crest's wall, which runs on `wall` from the end face
/// ([`RimCone::at_end`]). The same cut and refusals as a chamfer of a threaded rim picked by
/// its edges ([`chamfer_by_cone`]), so a thread's own chamfered end and a chamfer of its rim
/// after it are one construction; it builds on a threaded end and on a plain one alike. What
/// lies within the section is the thread's own end, laid out from the thread, so it is not
/// read for material the chamfer would run into.
/// The faces the cut made are returned by index in `body`'s native face list.
///
/// # Errors
/// [`Error::Argument`] where the numbers make no section ([`RimCone::at_end`]);
/// [`Error::Unsupported`] where the cut leaves none of the part. The kernel's errors from the
/// revolve, the boolean and the faces' checks; the contract's refusals;
/// [`Error::ChangedMeanwhile`] as for [`chamfer_by_cone`].
#[allow(clippy::too_many_arguments)]
pub fn chamfer_end_by_cone(
    body: &Body,
    centre: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    distance: f64,
    depth: f64,
    bore: bool,
    wall: f64,
    contract: Contract,
) -> Result<Vec<usize>> {
    let (snapshot, seen) = body.copy_counted()?;
    let planned = with_body("chamfer_end_by_cone", &snapshot, |k, b| {
        let [x, y, z] = centre;
        let [ax, ay, az] = axis;
        let Some(cone) = RimCone::at_end(
            k,
            b,
            Point3::new(x, y, z),
            Vec3::new(ax, ay, az),
            radius,
            distance,
            depth,
            bore,
            wall,
        )?
        else {
            return Ok(Ok(None));
        };
        let expect = Expect::under(k, b, Proof::default(), contract)?;
        Ok(Ok::<_, Error>(Some((cone, expect))))
    })??;
    let Some((cone, expect)) = planned else {
        return Err(Error::Argument);
    };
    cut_by_cone(
        body,
        snapshot,
        seen,
        &cone,
        expect,
        contract,
        Within::TheThreadsOwn,
    )
}

/// What the part's material within a cone's section must be for its cut to be taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Within {
    /// The ring the chamfer takes off, by its volume, and bounded by the rim's own faces alone
    /// ([`RimCone::holds_only_the_ring`]): a rim found by its edges, where nothing but those
    /// faces says the material is the thread's.
    OnlyTheRing,
    /// Whatever the thread left there: a thread's end laid out from the thread itself (its
    /// crest, its free end, the wall's length), where what lies within the section is the
    /// thread's and its end's, whatever surfaces they are (a taper's flanks, a runout's, a
    /// boss's extruded side, the end a part was made with).
    TheThreadsOwn,
}

/// The cut of `snapshot` (a copy of `body`, `seen` its count when copied) by `cone`'s section
/// turned about its axis, its checks (the material within it `held` to the ring for a rim found
/// by its edges), and `body`
/// given the result: the construction a threaded rim's chamfer and a thread's chamfered end
/// share. The faces the cut made are returned.
///
/// # Errors
/// As [`chamfer_by_cone`] once its plan applies.
fn cut_by_cone(
    body: &Body,
    snapshot: Body,
    seen: u64,
    cone: &RimCone,
    expect: Expect,
    contract: Contract,
    held: Within,
) -> Result<Vec<usize>> {
    let cutter = tool(cone)?;
    if held == Within::OnlyTheRing {
        let Some(within) = boolean(snapshot.copy()?, cutter.copy()?, BooleanOp::Intersect)? else {
            return Err(Error::Unsupported(
                "the cone of a threaded rim's chamfer holds none of the part",
            ));
        };
        let alone = cone.takes_only_the_ring(within.volume(1e-8)?)
            && read_body("chamfer_by_cone", &within, |_, b| {
                Ok(Ok::<_, Error>(cone.holds_only_the_ring(b)?))
            })??;
        if !alone {
            let p = cone.at([cone.radius, 0.0]);
            return Err(Error::TooLarge {
                size: 0.0,
                kind: FitKind::Distance,
                at: Some([p.x, p.y, p.z]),
                face: None,
                why: Some(RoomReason::RunsIntoMaterial),
                builds: false,
                below: None,
            });
        }
    }
    let Some(out) = boolean(snapshot, cutter, BooleanOp::Subtract)? else {
        return Err(Error::Unsupported(
            "the cut of a threaded rim's chamfer leaves none of the part",
        ));
    };
    let made: Vec<usize> = with_body("chamfer_by_cone", &out, |k, b| {
        if let Err(e) = done(k, b, expect, contract)? {
            return Ok(Err(e));
        }
        Ok(Ok(cone.cone_faces(b)?))
    })??;
    // a thread's end whose cone the part's own end already clears takes nothing more
    if made.is_empty() && held == Within::OnlyTheRing {
        return Err(Error::Unsupported(
            "the cut of a threaded rim's chamfer made no face on its cone",
        ));
    }
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(made)
}

/// The edges of `b` at the indices `edges` of `edge_order`; `None` where an index is past it or
/// names an edge `b` does not hold.
fn picked(b: &Brep, edge_order: &[EdgeId], edges: &[usize]) -> Option<Vec<EdgeId>> {
    let mut picked = Vec::with_capacity(edges.len());
    for &i in edges {
        match edge_order.get(i) {
            Some(&e) if b.edge_list().contains(&e) => picked.push(e),
            _ => return None,
        }
    }
    Some(picked)
}

/// The cone's section turned a whole turn about its axis: the ring the cut takes off, with its
/// margins in the air.
///
/// # Errors
/// The kernel's errors from the revolve.
fn tool(cone: &RimCone) -> Result<Body> {
    let [a, b, c] = cone.section.map(|p| {
        let q = cone.at(p);
        [q.x, q.y, q.z]
    });
    let line = |start: [f64; 3], end: [f64; 3]| Curve::Line { start, end };
    let (o, n) = (cone.centre, cone.axis);
    revolve(
        &[line(a, b), line(b, c), line(c, a)],
        [o.x, o.y, o.z],
        [n.x, n.y, n.z],
        std::f64::consts::TAU,
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::{blend, Blend, Corners};
    use crate::session;

    /// A rod of radius 6, 3.5 long, threaded M12 x 1.75 as in `stitch`'s
    /// `a_thread_s_root_merged_across_its_seam_stays_valid`: the screw sweep of a 60-degree
    /// groove, root flat P/4 wide at 6 - 5H/8 (H = sqrt(3)/2 P), flanks out past the crest, the
    /// groove past both ends, so it crosses both rims.
    fn threaded_rod() -> Body {
        session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
        let pitch = 1.75;
        let (root, out) = (5.0527847146107705, 6.0875);
        let flank = 0.5973931485540923;
        let (low, high) = (-pitch - pitch / 8.0, -pitch + pitch / 8.0);
        let corners = [
            [0.0, root, low],
            [0.0, out, low - flank],
            [0.0, out, high + flank],
            [0.0, root, high],
        ];
        let groove: Vec<Curve> = (0..4)
            .map(|i| Curve::Line {
                start: corners[i],
                end: corners[(i + 1) % 4],
            })
            .collect();
        let tool = crate::sweep::screw_sweep(
            &groove,
            [0.0, 0.0, -pitch],
            [0.0, 0.0, 1.0],
            pitch,
            3.5,
            None,
            pitch / 1e4,
        )
        .unwrap();
        let rod = crate::make_cylinder([0.0; 3], 6.0, 2.0 * pitch).unwrap();
        boolean(rod, tool, BooleanOp::Subtract).unwrap().unwrap()
    }

    /// A rim's edge picked twice is refused as [`blend`] promises ([`Error::Argument`]), the
    /// body left as it was, also on a threaded rim whose chamfer is the cone's cut: there the
    /// one pick of the edge builds (the cone's whole rim), the same edge twice does not.
    #[test]
    fn a_threaded_rims_edge_picked_twice_is_refused() {
        let rod = threaded_rod();
        let d = 0.3;
        let edges = rod.counts().unwrap()[1];
        let rim = (0..edges)
            .find(|&i| {
                let copy = rod.copy().unwrap();
                matches!(
                    chamfer_by_cone(&copy, &copy.content(), None, &[i], &[d], Contract::Closed),
                    Ok(Some(_))
                )
            })
            .expect("an edge of the rod's rim takes the cone's chamfer");
        let before = rod.volume(1e-8).unwrap();
        // the cone's helper alone takes the edge twice (the whole rim): `blend` must refuse
        // the repeat before it reaches the helper
        let helper = rod.copy().unwrap();
        assert!(matches!(
            chamfer_by_cone(
                &helper,
                &helper.content(),
                None,
                &[rim, rim],
                &[d, d],
                Contract::Closed
            ),
            Ok(Some(_))
        ));
        let twice = rod.copy().unwrap();
        assert_eq!(
            blend(
                &twice,
                Blend::Chamfer,
                &[rim, rim],
                &[d],
                &[],
                Corners::Filled
            )
            .unwrap_err(),
            Error::Argument
        );
        assert_eq!(twice.volume(1e-8).unwrap(), before);
        let once = rod.copy().unwrap();
        blend(&once, Blend::Chamfer, &[rim], &[d], &[], Corners::Filled).unwrap();
        assert!(once.volume(1e-8).unwrap() < before);
    }
}
