//! Not upstream (tangency-labs/solidcraft#34666): a round or chamfer refused because its band
//! would break through into a void (a closed hollow inside the part, a shell of its own: a
//! ball subtracted wholly inside it), built as the part is drawn: the blend on the part before
//! the void was cut, the void then cut again. Where the blend's band reaches into the void, the
//! void opens into the blend's face; elsewhere the cut gives the void back as it was.
//!
//! A hollow open to the outside (a pocket behind a wall) is not a void shell, so its refusal
//! stands.

use solidcore::geom::attribute::{ids, Attribute, AttributeHandle, AttributeHandlers, Behavior};
use solidcore::EntityRef;
use solidcore_record::brep as rec;

use super::{
    blend_expect, blend_impl_in, done, edge_point, Blend, BlendOptions, Corners, InTurn, SplitEnds,
};
use crate::session::with_body;
use crate::{Body, BooleanOp, Error, Result};

/// The attribute id of the faces the blend on the filled part made, carried through the cuts
/// that give the voids back; below [`super::FIRST_PASS_FACE_ID`] and apart from
/// `past_opening`'s.
const VOID_MADE_ID: u64 = ids::USER_1 - 9;

/// The mark of [`VOID_MADE_ID`].
#[derive(Debug, Clone, PartialEq)]
struct VoidMade;

impl AttributeHandlers for VoidMade {}

/// Each void of `b` (a bounded region that is empty space, its outer shell a closed shell of
/// faces) as a solid of its own: that shell's faces, edges and vertices, each face used the
/// other way round (a void's shell faces out of the material around it, into the void).
///
/// None at all where a void holds material (a region of more than one shell: a ball floating
/// in a hollow, its shell an inner shell of the void's region): the solid of the void's outer
/// shell would take that material into the filled part and the cut would take it away again,
/// so the retry is not made and the refusal stands.
fn void_solids(b: &rec::Brep) -> Vec<rec::Brep> {
    let mut out = Vec::new();
    for region in b.regions.iter().skip(1) {
        if !region.void {
            continue;
        }
        if region.shells.len() > 1 {
            return Vec::new();
        }
        let Some(&s) = region.shells.first() else {
            continue;
        };
        let Some(rec::Shell::Faces { faces, wires }) = b.shells.get(s as usize) else {
            continue;
        };
        if !wires.is_empty() || faces.is_empty() {
            continue;
        }
        if let Some(solid) = shell_solid(b, faces) {
            out.push(solid);
        }
    }
    out
}

/// The closed shell `faces` of `b` as a solid's one shell, each face used the other way, in
/// the record's canonical order: faces as in `b`; edges as first met walking the faces' loops'
/// uses (backwards in a face its shell uses reversed), each edge's uses in that walk's order (a
/// closed shell's edge has two: the primary, then the other); vertices as first met walking the
/// edges' ends, then the vertex loops. `None` for an edge of more than two uses.
fn shell_solid(b: &rec::Brep, faces: &[rec::OrientedFace]) -> Option<rec::Brep> {
    let mut out_faces = Vec::with_capacity(faces.len());
    let mut used = Vec::with_capacity(faces.len());
    for (n, of) in faces.iter().enumerate() {
        out_faces.push(b.faces.get(of.face as usize)?.clone());
        used.push(rec::OrientedFace {
            face: u32::try_from(n).ok()?,
            forward: !of.forward,
        });
    }
    // edges in first appearance, with their uses in walk order
    let mut edge_at: Vec<Option<u32>> = vec![None; b.edges.len()];
    let mut old_edges: Vec<usize> = Vec::new();
    let mut walked: Vec<Vec<rec::EdgeUseRef>> = Vec::new();
    for (fi, (face, of)) in out_faces.iter().zip(&used).enumerate() {
        for (li, l) in face.loops.iter().enumerate() {
            let rec::Loop::Edges { edges } = l else {
                continue;
            };
            let n = edges.len();
            for step in 0..n {
                let p = if of.forward { step } else { n - 1 - step };
                let u = edges.get(p)?;
                let old = u.edge as usize;
                let e = if let Some(e) = *edge_at.get(old)? {
                    e
                } else {
                    let e = u32::try_from(old_edges.len()).ok()?;
                    *edge_at.get_mut(old)? = Some(e);
                    old_edges.push(old);
                    walked.push(Vec::new());
                    e
                };
                walked.get_mut(e as usize)?.push(rec::EdgeUseRef {
                    face: u32::try_from(fi).ok()?,
                    r#loop: u32::try_from(li).ok()?,
                    position: u32::try_from(p).ok()?,
                    upper: !u.forward,
                });
            }
        }
    }
    // vertices in first appearance: the edges' ends, then the vertex loops
    let mut vertex_at: Vec<Option<u32>> = vec![None; b.vertices.len()];
    let mut vertices = Vec::new();
    let mut vertex = |old: u32| -> Option<u32> {
        let slot = vertex_at.get_mut(old as usize)?;
        if let Some(v) = *slot {
            return Some(v);
        }
        let v = u32::try_from(vertices.len()).ok()?;
        *slot = Some(v);
        vertices.push(b.vertices.get(old as usize)?.clone());
        Some(v)
    };
    let mut edges = Vec::with_capacity(old_edges.len());
    for (&old, uses) in old_edges.iter().zip(walked) {
        if uses.len() > 2 {
            return None;
        }
        let mut edge = b.edges.get(old)?.clone();
        for v in &mut edge.vertices {
            *v = vertex(*v)?;
        }
        edge.uses = uses;
        edges.push(edge);
    }
    for face in &mut out_faces {
        for l in &mut face.loops {
            match l {
                rec::Loop::Edges { edges } => {
                    for oe in edges {
                        oe.edge = (*edge_at.get(oe.edge as usize)?)?;
                    }
                }
                rec::Loop::Vertex { vertex: v } => *v = vertex(*v)?,
            }
        }
    }
    Some(rec::Brep {
        version: b.version,
        tolerance: b.tolerance,
        // the shell bounds the solid and is an inner shell of the infinite region
        regions: vec![
            rec::Region {
                shells: vec![0],
                void: false,
            },
            rec::Region {
                shells: vec![0],
                void: false,
            },
        ],
        shells: vec![rec::Shell::Faces {
            faces: used,
            wires: Vec::new(),
        }],
        faces: out_faces,
        edges,
        vertices,
    })
}

/// The void's solid `v` ([`void_solids`]) read back as a body; `None` where it is refused.
///
/// # Errors
/// A cancellation, the session running out of fuel, or [`Error::ChangedMeanwhile`], passed up
/// as they are, never taken for a refusal.
fn void_tool(v: &rec::Brep) -> Result<Option<Body>> {
    match Body::from_record(v, false) {
        Ok((solid, _)) => Ok(Some(solid)),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Err(_) => Ok(None),
    }
}

/// The blend of `kind` and sizes `each` on the edges at `edges` of `body` (through `order`),
/// refused as breaking through into a void, built as the module says. `body` takes the result;
/// the faces the blend made, by index in its face list. `None`, `body` untouched, where `body`
/// has no void, a boolean gives nothing, the edges are not found again on the filled part, or
/// the blend there is refused.
///
/// # Errors
/// A cancellation, the session running out of fuel, or [`Error::ChangedMeanwhile`], from any
/// step (the copies, the void solids' import, the booleans, the blend, the checks), passed up
/// as they are; [`Error::ChangedMeanwhile`] also where `body` changed while this was built.
pub(super) fn blend_past_voids(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    each: &[f64],
    options: BlendOptions,
) -> Result<Option<Vec<usize>>> {
    if each.len() != 1 && each.len() != edges.len() {
        return Ok(None);
    }
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let (record, _) = snapshot.to_record()?;
    let voids = void_solids(&record);
    if voids.is_empty() {
        return Ok(None);
    }
    let found = with_body("blend_past_voids", &snapshot, |k, b| {
        let edge_order = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let mut mids = Vec::with_capacity(edges.len());
        for &i in edges {
            let Some(&e) = edge_order.get(i).filter(|e| b.edge_list().contains(e)) else {
                return Ok(Ok(None));
            };
            match edge_point(k, b, e)? {
                Some(p) => mids.push(p),
                None => return Ok(Ok(None)),
            }
        }
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(Some((mids, expect))))
    })??;
    let Some((mids, expect)) = found else {
        return Ok(None);
    };
    // the part filled: each void's solid joined to it
    let mut filled = snapshot.copy()?;
    let mut tools = Vec::with_capacity(voids.len());
    for v in &voids {
        let Some(solid) = void_tool(v)? else {
            return Ok(None);
        };
        let Some(joined) = crate::boolean::boolean(filled, solid.copy()?, BooleanOp::Union)? else {
            return Ok(None);
        };
        filled = joined;
        tools.push(solid);
    }
    // the picked edges on the filled part, by their middles
    let tolerance = record.tolerance.max(1e-9);
    let at = with_body("blend_past_voids", &filled, |k, b| {
        let native = b.edge_list().to_vec();
        let mut at = Vec::with_capacity(mids.len());
        for m in &mids {
            let through = solidcore::blend::past_opening::edges_through(
                k,
                b,
                solidcore::Vec3::new(m[0], m[1], m[2]),
                tolerance,
            )?;
            let [e] = through.as_slice() else {
                return Ok(Ok::<_, Error>(None));
            };
            match native.iter().position(|n| n == e) {
                Some(i) => at.push(i),
                None => return Ok(Ok(None)),
            }
        }
        Ok(Ok(Some(at)))
    })??;
    let Some(at) = at else {
        return Ok(None);
    };
    // the caller's judge is asked of the body it keeps, the voids cut again ([`done`] below)
    let inner = BlendOptions {
        judge: None,
        ..options
    };
    let made = match blend_impl_in(
        &filled,
        None,
        kind,
        &at,
        each,
        &[],
        &[],
        Corners::Filled,
        inner,
        InTurn::Yes,
        SplitEnds::No,
    ) {
        Ok(made) => made.made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e)
        }
        Err(_) => return Ok(None),
    };
    with_body("blend_past_voids", &filled, |_, b| {
        let faces = b.face_list().to_vec();
        for i in &made {
            if let Some(&f) = faces.get(*i) {
                b.add_attribute(
                    EntityRef::Face(f),
                    Attribute::application(VOID_MADE_ID, Behavior::Copy, VoidMade),
                )?;
            }
        }
        Ok(Ok::<_, Error>(()))
    })??;
    // the voids cut again
    let mut out = filled;
    for tool in tools {
        let Some(cut) = crate::boolean::boolean(out, tool, BooleanOp::Subtract)? else {
            return Ok(None);
        };
        out = cut;
    }
    let made = with_body("blend_past_voids", &out, |k, b| {
        if let Err(e) = done(k, b, expect, options.contract)? {
            return Ok(Err(e));
        }
        let mut made = Vec::new();
        for (i, f) in b.face_list().to_vec().into_iter().enumerate() {
            let marks: Vec<AttributeHandle> = b
                .entity_attributes(EntityRef::Face(f))
                .iter()
                .filter(|(_, a)| a.attribute_id() == VOID_MADE_ID)
                .map(|&(h, _)| h)
                .collect();
            if !marks.is_empty() {
                made.push(i);
            }
            for h in marks {
                b.remove_attribute(EntityRef::Face(f), h)?;
            }
        }
        if made.is_empty() {
            return Ok(Ok(None));
        }
        Ok(Ok(Some(made)))
    })??;
    let Some(made) = made else {
        return Ok(None);
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

#[cfg(test)]
mod tests {
    use super::{void_solids, void_tool};
    use crate::cancel::{self, CancelToken};
    use crate::fuel::{self, Fuel};
    use crate::{make_box, make_sphere, Body, BooleanOp, Error};

    /// A box 10 x 10 x 10 less a ball of radius 2 at its middle: one void.
    fn voided() -> Body {
        let b = make_box([0.0; 3], [10.0; 3]).unwrap();
        let ball = make_sphere([5.0; 3], 2.0).unwrap();
        crate::boolean::boolean(b, ball, BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    }

    /// tangency-labs/solidcraft#34856 review: the void's solid read back is the ball (its
    /// volume 32 pi / 3); a cancel or the session's fuel running out while it is read back is
    /// passed up as it is, never taken for a refusal that would give the blend's refusal back;
    /// a record that is refused is `None`.
    #[test]
    fn a_void_tool_stopped_while_read_back_is_a_stop() {
        let (record, _) = voided().to_record().unwrap();
        let voids = void_solids(&record);
        let [v] = voids.as_slice() else {
            panic!("{} voids", voids.len());
        };
        let tool = void_tool(v).unwrap().unwrap();
        let want = 32.0 * std::f64::consts::PI / 3.0;
        assert!((tool.volume(1e-10).unwrap() - want).abs() < 1e-6);
        let token = CancelToken::new();
        token.cancel();
        assert!(matches!(
            cancel::within(&token, || void_tool(v)),
            Err(Error::Cancelled)
        ));
        assert!(matches!(
            fuel::within(Fuel::Limit(1), || void_tool(v)),
            Err(Error::OutOfFuel { .. })
        ));
        let mut broken = v.clone();
        broken.vertices.clear();
        assert!(matches!(void_tool(&broken), Ok(None)));
    }

    /// tangency-labs/solidcraft#34856 review: a void that holds material (a ball floating in the
    /// hollow, a second shell of the void's region) gives no void solids at all, so the retry
    /// is not made; the void alone gives its one.
    #[test]
    fn a_void_holding_material_gives_no_void_solids() {
        let b = voided();
        let (record, _) = b.to_record().unwrap();
        assert_eq!(void_solids(&record).len(), 1);
        let island = make_sphere([5.0; 3], 1.0).unwrap();
        let b = crate::boolean::boolean(b, island, BooleanOp::Union)
            .unwrap()
            .unwrap();
        let (record, _) = b.to_record().unwrap();
        assert!(record.regions.iter().any(|r| r.void && r.shells.len() == 2));
        assert!(void_solids(&record).is_empty());
    }
}
