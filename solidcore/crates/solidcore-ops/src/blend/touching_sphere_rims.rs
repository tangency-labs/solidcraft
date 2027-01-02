//! (not upstream, tangency-labs/solidcraft#44267) Circular rims of a convex sphere cut by planes
//! that touch at a point (or a rim opened by an earlier round of another touching rim of the same
//! sphere): each rim's rounded sphere-and-plane solid is revolved from the kernel's exact
//! meridional profile ([`solidcore::blend::touching_sphere_rims`]) and intersected with the body.
//!
//! No geometry maths lives here: the kernel plans the rims, places each revolve seam maximally
//! away from touch points, and lists any unrelated faces that must remain untouched.

use std::collections::{BTreeMap, BTreeSet};

use solidcore::blend::touching_sphere_rims::{
    is_rim_round_face, plan, protected_face_area_matches, SphereRim,
};
use solidcore::geom::attribute::{ids, Attribute, AttributeHandle, AttributeHandlers, Behavior};
use solidcore::mass::integrator::properties::face_area;
use solidcore::topology::face::p4 as face4;
use solidcore::topology::{edge, vertex, FaceId};
use solidcore::{EntityRef, Vec3};

use super::{
    blend_expect, done, solids_and_shells, Asked, BlendOptions, Blended, TurnMade, TURN_MADE_ID,
};
use crate::body::Body;
use crate::boolean::boolean;
use crate::session::{measure_body, read_held, with_body};
use crate::sweep::{revolve, Curve};
use crate::{BooleanOp, Error, Result};

/// Temporary attribute tagging each unrelated ("protected") face before the intersection so we
/// verify that none of them is trimmed, split, or dropped.
const PROTECTED_FACE_ID: u64 = ids::USER_1 - 14;

/// Payload of [`PROTECTED_FACE_ID`]: index into the pre-cut table of `(area, edge_count)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ProtectedFace(usize);

impl AttributeHandlers for ProtectedFace {}

fn xyz(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// Revolves the exact sphere-cut-by-plane-and-rounded solid for `rim`, tagging its fillet torus
/// face with [`TURN_MADE_ID`].
fn build_rounded_sphere(rim: &SphereRim) -> Result<Body> {
    let profile = [
        Curve::Line {
            start: xyz(rim.plane_center),
            end: xyz(rim.plane_contact),
        },
        Curve::Arc {
            center: xyz(rim.arc_center),
            axis: xyz(rim.arc_axis),
            reference: xyz(rim.normal),
            radius: rim.fillet_radius,
            start: 0.0,
            end: rim.contact_angle,
        },
        Curve::Arc {
            center: xyz(rim.center),
            axis: xyz(rim.arc_axis),
            reference: xyz(rim.normal),
            radius: rim.sphere_radius,
            start: rim.contact_angle,
            end: std::f64::consts::PI,
        },
        Curve::Line {
            start: xyz(rim.south_pole),
            end: xyz(rim.plane_center),
        },
    ];
    let body = revolve(
        &profile,
        xyz(rim.center),
        xyz(rim.normal),
        std::f64::consts::TAU,
        true,
    )?;
    let marked = with_body("touching_sphere_rims", &body, |k, b| {
        let mut count = 0usize;
        for f in b.face_list().to_vec() {
            if is_rim_round_face(k, b, f, rim)? {
                b.add_attribute(
                    EntityRef::Face(f),
                    Attribute::application(TURN_MADE_ID, Behavior::Copy, TurnMade),
                )?;
                count = count.saturating_add(1);
            }
        }
        Ok(Ok::<_, Error>(count))
    })??;
    if marked == 0 {
        return Err(Error::Exception);
    }
    Ok(body)
}

/// Strips temporary [`TURN_MADE_ID`] and [`PROTECTED_FACE_ID`] attributes from every face of `b`.
fn strip_marks(b: &mut solidcore::Brep) -> solidcore::Result<()> {
    for f in b.face_list().to_vec() {
        let marks: Vec<AttributeHandle> = b
            .entity_attributes(EntityRef::Face(f))
            .iter()
            .filter(|(_, a)| {
                let id = a.attribute_id();
                id == TURN_MADE_ID || id == PROTECTED_FACE_ID
            })
            .map(|&(h, _)| h)
            .collect();
        for h in marks {
            b.remove_attribute(EntityRef::Face(f), h)?;
        }
    }
    Ok(())
}

/// Rounds touching circular rims of a convex sphere (`asked.edges`, constant circular round).
/// Returns `Ok(None)` (leaving `body` untouched) when the plan does not apply or when any
/// unrelated face would be modified.
///
/// # Errors
/// Cancellation, out-of-fuel, concurrent modification, or a contract failure on the built body.
pub(super) fn round_touching_sphere_rims(
    body: &Body,
    asked: Asked<'_>,
    options: BlendOptions,
) -> Result<Option<Blended>> {
    if options.paired_riser {
        return Ok(None);
    }
    let Asked {
        order, edges, each, ..
    } = asked;
    let stop = |e: &Error| matches!(e, Error::Cancelled | Error::OutOfFuel { .. });
    let picked = read_held("touching_sphere_rims", body, |_, held| {
        let native = held.edge_list();
        let edge_order = order.map_or(native, |o| o.edges.as_slice());
        let places: Option<Vec<usize>> = edges
            .iter()
            .map(|&i| {
                let e = edge_order.get(i)?;
                native.iter().position(|n| n == e)
            })
            .collect();
        Ok(places.map(|places| (places, held.edits())))
    })?;
    let Some((places, seen)) = picked else {
        return Ok(None);
    };

    let planned = measure_body("touching_sphere_rims", body, |k, b| {
        let native = b.edge_list().to_vec();
        let picked_edges: Option<Vec<solidcore::EdgeId>> =
            places.iter().map(|&p| native.get(p).copied()).collect();
        let Some(picked_edges) = picked_edges else {
            return Ok(Ok::<_, Error>(None));
        };
        let Some(rim_plan) = plan(k, b, &picked_edges, each)? else {
            return Ok(Ok(None));
        };
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        let protected_indices: Vec<usize> = rim_plan
            .protected_faces
            .iter()
            .filter_map(|f| b.face_list().iter().position(|n| n == f))
            .collect();
        Ok(Ok(Some((
            rim_plan.rims,
            protected_indices,
            rim_plan.rims_touch,
            expect,
        ))))
    });
    let Some((rims, protected_indices, rims_touch, expect)) = planned?? else {
        return Ok(None);
    };

    let (mut out, copy_seen) = body.copy_counted()?;
    if copy_seen != seen {
        return Err(Error::ChangedMeanwhile);
    }
    let before_topology = solids_and_shells(&out)?;

    // Record areas and edge counts of all protected faces before intersecting.
    let protected_before: Vec<(f64, usize)> = if protected_indices.is_empty() {
        Vec::new()
    } else {
        with_body("touching_sphere_rims", &out, |k, b| {
            let native = b.face_list().to_vec();
            let mut info = Vec::new();
            for (tag_idx, &face_idx) in protected_indices.iter().enumerate() {
                let Some(&f) = native.get(face_idx) else {
                    return Ok(Err(Error::Exception));
                };
                let area = face_area(k, b, f, 1e-6)?;
                let edge_count = face4::edges(b, f, None, false, None)?.len();
                b.add_attribute(
                    EntityRef::Face(f),
                    Attribute::application(
                        PROTECTED_FACE_ID,
                        Behavior::Copy,
                        ProtectedFace(tag_idx),
                    ),
                )?;
                info.push((area, edge_count));
            }
            Ok(Ok::<_, Error>(info))
        })??
    };

    let not_built = |rim: &SphereRim, reason: &str, cause: Option<&Error>| {
        let mut why = String::from(reason);
        if let Some(cause) = cause {
            why.push_str(" (");
            why.push_str(&cause.to_string());
            why.push(')');
        }
        Error::CornerUnsupported {
            why: Some(why),
            at: Some(xyz(rim.plane_contact)),
        }
    };
    let refuse_or_yield = |rim: &SphereRim, reason: &str, cause: Option<&Error>| {
        if !rims_touch {
            return Ok(None);
        }
        Err(not_built(rim, reason, cause))
    };
    let Some(first_rim) = rims.first() else {
        return Ok(None);
    };

    for rim in &rims {
        let revolved = match build_rounded_sphere(rim) {
            Ok(r) => r,
            Err(e) if stop(&e) => return Err(e),
            Err(e) => {
                return refuse_or_yield(
                    rim,
                    "a touching circular rim on the sphere could not be revolved",
                    Some(&e),
                );
            }
        };
        let next = match boolean(out, revolved, BooleanOp::Intersect) {
            Ok(Some(b)) => b,
            Ok(None) => {
                return refuse_or_yield(
                    rim,
                    "rounding a touching circular rim left no material on the sphere",
                    None,
                );
            }
            Err(e) if stop(&e) => return Err(e),
            Err(e) => {
                return refuse_or_yield(
                    rim,
                    "rounding a touching circular rim on the sphere failed to intersect",
                    Some(&e),
                );
            }
        };
        out = next;
    }

    if solids_and_shells(&out)? != before_topology {
        return refuse_or_yield(
            first_rim,
            "rounding the touching circular rims changed the body's shells",
            None,
        );
    }

    let made = match with_body("touching_sphere_rims", &out, |k, b| {
        let face_list = b.face_list().to_vec();
        let made_faces: BTreeSet<FaceId> = face_list
            .iter()
            .copied()
            .filter(|&f| {
                b.entity_attributes(EntityRef::Face(f))
                    .iter()
                    .any(|(_, a)| a.attribute_id() == TURN_MADE_ID)
            })
            .collect();

        // Verify every protected face survived intact with identical area and edge count and no
        // edge or vertex contact with any newly made fillet face.
        if !protected_before.is_empty() {
            let mut seen_protected: BTreeMap<usize, (f64, usize)> = BTreeMap::new();
            let mut protected_ids: Vec<FaceId> = Vec::new();
            for &f in &face_list {
                let tag = b
                    .entity_attributes(EntityRef::Face(f))
                    .iter()
                    .find_map(|(_, a)| {
                        (a.attribute_id() == PROTECTED_FACE_ID)
                            .then(|| a.application_value::<ProtectedFace>().map(|p| p.0))
                            .flatten()
                    });
                let Some(tag_idx) = tag else { continue };
                // A protected face split into two faces is a modification -> refuse.
                if seen_protected.contains_key(&tag_idx) {
                    return Ok(Err(not_built(
                        first_rim,
                        "a round on a touching rim of the sphere split another face of the body",
                        None,
                    )));
                }
                let area = face_area(k, b, f, 1e-6)?;
                let edge_count = face4::edges(b, f, None, false, None)?.len();
                seen_protected.insert(tag_idx, (area, edge_count));
                protected_ids.push(f);
            }
            if seen_protected.len() != protected_before.len() {
                return Ok(Err(not_built(
                    first_rim,
                    "a round on a touching rim of the sphere removed another face of the body",
                    None,
                )));
            }
            for (tag_idx, &(want_area, want_edges)) in protected_before.iter().enumerate() {
                let Some(&(got_area, got_edges)) = seen_protected.get(&tag_idx) else {
                    return Ok(Err(not_built(
                        first_rim,
                        "a round on a touching rim of the sphere lost another face of the body",
                        None,
                    )));
                };
                if got_edges != want_edges || !protected_face_area_matches(want_area, got_area) {
                    return Ok(Err(not_built(
                        first_rim,
                        "a round on a touching rim of the sphere trimmed another face of the body",
                        None,
                    )));
                }
            }
            // Refuse if any newly made fillet face contacts a protected face at an edge or vertex.
            for &pf in &protected_ids {
                for e in face4::edges(b, pf, None, false, None)? {
                    if edge::faces(b, e, None)?
                        .into_iter()
                        .any(|of| made_faces.contains(&of))
                    {
                        return Ok(Err(not_built(
                            first_rim,
                            "a round on a touching rim of the sphere meets another face of the body",
                            None,
                        )));
                    }
                    let (sv, ev) = edge::start_end_vertices(b, e)?;
                    for v in sv.into_iter().chain(ev) {
                        if vertex::faces(b, v)?
                            .into_iter()
                            .any(|of| made_faces.contains(&of))
                        {
                            return Ok(Err(not_built(
                                first_rim,
                                "a round on a touching rim of the sphere meets another face of the body",
                                None,
                            )));
                        }
                    }
                }
            }
        }

        if let Err(e) = done(k, b, expect, options.contract)? {
            return Ok(Err(e));
        }

        let mut made = Vec::new();
        for (i, &f) in face_list.iter().enumerate() {
            if made_faces.contains(&f) {
                made.push(i);
            }
        }
        strip_marks(b)?;
        Ok(Ok::<_, Error>(made))
    })? {
        Ok(made) => made,
        Err(e) if stop(&e) => return Err(e),
        Err(_) if !rims_touch => return Ok(None),
        Err(e) => return Err(e),
    };

    if made.is_empty() {
        return refuse_or_yield(
            first_rim,
            "rounding the touching circular rims produced no fillet face",
            None,
        );
    }

    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }

    Ok(Some(Blended {
        dropped: vec![false; edges.len()],
        holes: Vec::new(),
        made,
    }))
}
