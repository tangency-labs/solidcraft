//! Not upstream (tangency-labs/solidcraft#34666): a round or chamfer refused because its band
//! would break through into a void (a closed hollow inside the part, a shell of its own: a
//! ball subtracted wholly inside it), built as the part is drawn: the blend on the part before
//! the void was cut, the void then cut again. Where the blend's band reaches into the void, the
//! void opens into the blend's face; elsewhere the cut gives the void back as it was. Each face,
//! edge and vertex of a void keeps the attributes it had (an application's names among them).
//!
//! A hollow open to the outside (a pocket behind a wall) is not a void shell, so its refusal
//! stands.
//!
//! (tangency-labs/solidcraft#36428) The kernel judges no break-through for a chord-length or
//! variable-radius round or a chamfer of two sizes: it builds them straight through a void they
//! reach. Such a blend of a part with a void is built as above first, and kept where it opened a
//! void ([`blend_opening_voids`]); else it is built as for any part.

use solidcore::blend::void_reach::out_of_reach;
use solidcore::geom::attribute::{ids, Attribute, AttributeHandle, AttributeHandlers, Behavior};
use solidcore::topology::EdgeId;
use solidcore::EntityRef;
use solidcore_record::brep as rec;

use super::{
    blend_expect, blend_impl_in, done, edge_point, Blend, BlendOptions, Corners, InTurn, SplitEnds,
};
use crate::body::attribute_copies;
use crate::session::{measure_body, with_body};
use crate::{Body, BooleanOp, Error, Result};

/// The attribute id of the faces the blend on the filled part made, carried through the cuts
/// that give the voids back; below [`super::FIRST_PASS_FACE_ID`] and apart from
/// `past_opening`'s.
const VOID_MADE_ID: u64 = ids::USER_1 - 9;

/// The mark of [`VOID_MADE_ID`].
#[derive(Debug, Clone, PartialEq)]
struct VoidMade;

impl AttributeHandlers for VoidMade {}

/// A void as a solid of its own, and the record index in the part of the entity that each of the
/// solid's faces, edges and vertices is.
struct VoidSolid {
    record: rec::Brep,
    faces: Vec<usize>,
    edges: Vec<usize>,
    vertices: Vec<usize>,
}

/// Each void of `b` (a bounded region that is empty space, its outer shell a closed shell of
/// faces) as a solid of its own: that shell's faces, edges and vertices, each face used the
/// other way round (a void's shell faces out of the material around it, into the void).
///
/// None at all where a void holds material (a region of more than one shell: a ball floating
/// in a hollow, its shell an inner shell of the void's region): the solid of the void's outer
/// shell would take that material into the filled part and the cut would take it away again,
/// so the retry is not made and the refusal stands.
fn void_solids(b: &rec::Brep) -> Vec<VoidSolid> {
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
fn shell_solid(b: &rec::Brep, faces: &[rec::OrientedFace]) -> Option<VoidSolid> {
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
    let mut old_vertices: Vec<usize> = Vec::new();
    let mut vertex = |old: u32| -> Option<u32> {
        let slot = vertex_at.get_mut(old as usize)?;
        if let Some(v) = *slot {
            return Some(v);
        }
        let v = u32::try_from(vertices.len()).ok()?;
        *slot = Some(v);
        vertices.push(b.vertices.get(old as usize)?.clone());
        old_vertices.push(old as usize);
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
    let record = rec::Brep {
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
    };
    Some(VoidSolid {
        record,
        faces: faces.iter().map(|of| of.face as usize).collect(),
        edges: old_edges,
        vertices: old_vertices,
    })
}

/// The void's solid of record `v` ([`void_solids`]) read back as a body, with the entity each of
/// its record's is; `None` where it is refused.
///
/// # Errors
/// A cancellation, the session running out of fuel, or [`Error::ChangedMeanwhile`], passed up
/// as they are, never taken for a refusal.
fn void_tool(v: &rec::Brep) -> Result<Option<(Body, crate::Order)>> {
    match Body::from_record(v, false) {
        Ok(made) => Ok(Some(made)),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Err(_) => Ok(None),
    }
}

/// The attributes that the entities void `v` was read from carry in `part` (its record order
/// `from`), each with the entity of the void's solid (its record order `to`) that stands for it.
///
/// # Errors
/// The kernel's, from reading `part`.
fn void_attributes(
    part: &Body,
    from: &crate::Order,
    v: &VoidSolid,
    to: &crate::Order,
) -> Result<Vec<(EntityRef, Attribute)>> {
    let mut pairs: Vec<(EntityRef, EntityRef)> = Vec::new();
    pairs.extend(v.faces.iter().zip(&to.faces).filter_map(|(&i, &t)| {
        let f = *from.faces.get(i)?;
        Some((EntityRef::Face(f), EntityRef::Face(t)))
    }));
    pairs.extend(v.edges.iter().zip(&to.edges).filter_map(|(&i, &t)| {
        let e = *from.edges.get(i)?;
        Some((EntityRef::Edge(e), EntityRef::Edge(t)))
    }));
    pairs.extend(v.vertices.iter().zip(&to.vertices).filter_map(|(&i, &t)| {
        let p = *from.vertices.get(i)?;
        Some((EntityRef::Vertex(p), EntityRef::Vertex(t)))
    }));
    with_body("blend_past_voids", part, |_, b| {
        Ok(Ok(pairs
            .into_iter()
            .flat_map(|(from, to)| attribute_copies(b, from).into_iter().map(move |a| (to, a)))
            .collect()))
    })?
}

thread_local! {
    /// [`with_voids_kept`] is running on this thread.
    static VOIDS_KEPT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// [`with_blends_through_voids`] is running on this thread.
    static THROUGH_VOIDS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether [`with_voids_kept`] is running on this thread.
pub(super) fn voids_kept() -> bool {
    VOIDS_KEPT.with(std::cell::Cell::get)
}

/// `f`, with a blend it makes on this thread refused where it reaches a void, as before a void
/// opened into a blend: for a caller that answers the refusal with a smaller or a tapered blend,
/// which keeps the void closed and its walls whole for the features after it.
pub fn with_voids_kept<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            VOIDS_KEPT.with(|c| c.set(before));
        }
    }
    let _restore = Restore(VOIDS_KEPT.with(|c| c.replace(true)));
    f()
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
    // the caller's judge is asked of the body it keeps, the voids cut again
    let inner = BlendOptions {
        judge: None,
        ..options
    };
    past_voids(body, order, edges, options, Keep::Refused, |filled, at| {
        blend_impl_in(
            filled,
            None,
            kind,
            at,
            each,
            &[],
            &[],
            Corners::Filled,
            inner,
            InTurn::Yes,
            SplitEnds::No,
        )
        .map(|made| made.made)
    })
}

/// (tangency-labs/solidcraft#36428) For a blend the kernel builds straight through a void: the
/// blend `blend` makes of the edges at `edges` of `body` (through `order`), built on the part
/// with its voids filled and the voids cut again, where that opened a void. `blend` is given
/// the filled part and the same edges in its native edge list, and gives the faces it made
/// where its caller reports them. `None`, `body` untouched, where it opened none (the blend is
/// then built as for any part), where [`with_blends_through_voids`] is running, or where the
/// blend of the filled part is not built. [`with_voids_kept`] does not hold it off: a tapered
/// round is built as a variable one, at the full radius where its faces have the room.
///
/// `size` is the most the blend may measure, as [`out_of_reach`] takes it: where all voids lie out
/// of its reach, the filled part is not built at all. `None` for a blend whose size does not say
/// how far it goes along the faces: a chamfer by an angle.
///
/// # Errors
/// As [`blend_past_voids`].
pub(super) fn blend_opening_voids(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    options: BlendOptions,
    size: Option<f64>,
    blend: impl Fn(&Body, &[usize]) -> Result<Vec<usize>>,
) -> Result<Option<Vec<usize>>> {
    if THROUGH_VOIDS.with(std::cell::Cell::get) {
        return Ok(None);
    }
    let note = crate::session::note();
    // a body that cannot be read as a record has no void to open: the blend goes on as before
    match body.to_record() {
        Ok((record, order_in_part)) => {
            let voids = void_solids(&record);
            if voids.is_empty() {
                return Ok(None);
            }
            if let Some(size) = size {
                match voids_out_of_reach(body, order, edges, size, &order_in_part, &voids) {
                    Ok(true) => return Ok(None),
                    Err(
                        e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile),
                    ) => return Err(e),
                    // near, or not told: what the blend opens says
                    Ok(false) | Err(_) => {}
                }
            }
        }
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e)
        }
        Err(_) => return Ok(None),
    }
    crate::session::note_back(note);
    // the filled part has no void, so its blend does not come back here
    let made = past_voids(body, order, edges, options, Keep::Opened, |filled, at| {
        with_voids_kept(|| blend(filled, at))
    });
    match made {
        Ok(Some(made)) => Ok(Some(made)),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Ok(None) | Err(_) => {
            crate::session::note_back(note);
            Ok(None)
        }
    }
}

/// Whether every one of `voids`, read from `body` in the record order `order_in_part`, lies out of
/// reach of a blend of the edges at `edges` (through `order`) that measures at most `size`
/// ([`out_of_reach`]).
///
/// # Errors
/// Those of the boxes and of [`out_of_reach`].
fn voids_out_of_reach(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    size: f64,
    order_in_part: &crate::Order,
    voids: &[VoidSolid],
) -> Result<bool> {
    let boxes = body.face_boxes(order_in_part)?;
    let walls: Vec<[[f64; 3]; 2]> = voids
        .iter()
        .flat_map(|v| &v.faces)
        .map(|&f| boxes.get(f).copied().ok_or(Error::Argument))
        .collect::<Result<_>>()?;
    let picked = |list: &[EdgeId]| -> Option<Vec<EdgeId>> {
        edges.iter().map(|&i| list.get(i).copied()).collect()
    };
    match order {
        Some(order) => {
            let (copy, mapped) = body.copy_with_order(order)?;
            with_body("voids_out_of_reach", &copy, |k, b| {
                match picked(&mapped.edges) {
                    Some(at) => out_of_reach(k, b, &at, size, &walls),
                    None => Ok(false),
                }
            })
        }
        None => measure_body("voids_out_of_reach", body, |k, b| {
            match picked(b.edge_list()) {
                Some(at) => out_of_reach(k, b, &at, size, &walls),
                None => Ok(false),
            }
        }),
    }
}

/// How many voids (bounded regions of empty space) `b` has.
fn void_count(b: &rec::Brep) -> usize {
    b.regions.iter().skip(1).filter(|r| r.void).count()
}

/// Which result [`past_voids`] keeps.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keep {
    /// A blend that was refused: the result, its made faces found again.
    Refused,
    /// A blend that may be built as it is: the result only where a void opened.
    Opened,
}

/// [`blend_past_voids`] and [`blend_opening_voids`]: `blend` on `body` with its voids filled,
/// the voids cut again, `body` taking the result `keep` says.
fn past_voids(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    options: BlendOptions,
    keep: Keep,
    blend: impl Fn(&Body, &[usize]) -> Result<Vec<usize>>,
) -> Result<Option<Vec<usize>>> {
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let (record, order_in_part) = snapshot.to_record()?;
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
        let Some((solid, order_in_void)) = void_tool(&v.record)? else {
            return Ok(None);
        };
        let Some(joined) = crate::boolean::boolean(filled, solid.copy()?, BooleanOp::Union)? else {
            return Ok(None);
        };
        filled = joined;
        // the walls the cut gives back are the part's own: they carry what the part's did
        let kept = void_attributes(&snapshot, &order_in_part, v, &order_in_void)?;
        with_body("blend_past_voids", &solid, |_, s| {
            for (to, a) in kept {
                s.add_attribute(to, a)?;
            }
            Ok(Ok::<_, Error>(()))
        })??;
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
    let made = match blend(&filled, &at) {
        Ok(made) => made,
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
        if keep == Keep::Refused && made.is_empty() {
            return Ok(Ok(None));
        }
        Ok(Ok(Some(made)))
    })??;
    let Some(made) = made else {
        return Ok(None);
    };
    // a void the blend reaches is no void any more: its walls are part of the outer shell
    if keep == Keep::Opened && void_count(&out.to_record()?.0) >= void_count(&record) {
        return Ok(None);
    }
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

/// `f`, with a chord-length or variable-radius round or a chamfer of two sizes it makes on this
/// thread built straight through a void it reaches, as before such a blend opened it: for a
/// design saved then, whose later features are on the void's walls.
pub fn with_blends_through_voids<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            THROUGH_VOIDS.with(|c| c.set(before));
        }
    }
    let _restore = Restore(THROUGH_VOIDS.with(|c| c.replace(true)));
    f()
}

#[cfg(test)]
mod tests {
    use super::super::edge_point;
    use super::{blend_past_voids, void_solids, void_tool, voids_out_of_reach};
    use crate::blend::{Blend, BlendOptions};
    use crate::cancel::{self, CancelToken};
    use crate::fuel::{self, Fuel};
    use crate::session::with_body;
    use crate::{make_box, make_sphere, Body, BooleanOp, Error};
    use solidcore::geom::attribute::{ids, Attribute, AttributeHandlers, Behavior};
    use solidcore::EntityRef;

    /// A box 10 x 10 x 10 less a ball of radius 2 at its middle: one void.
    fn voided() -> Body {
        let b = make_box([0.0; 3], [10.0; 3]).unwrap();
        let ball = make_sphere([5.0; 3], 2.0).unwrap();
        crate::boolean::boolean(b, ball, BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    }

    /// The hollow ball of radius 2 is boxed from 3 to 7, 3 and 3 from each edge of the box around
    /// it: 4.243. A blend of size 0.2 is taken to reach `8 · 0.2 / sin(45°)` = 2.263, one of 0.5
    /// 5.657.
    #[test]
    fn a_void_is_out_of_reach_of_a_small_blend_only() {
        let b = voided();
        let (record, order) = b.to_record().unwrap();
        let voids = void_solids(&record);
        let far = |size| voids_out_of_reach(&b, None, &[0], size, &order, &voids).unwrap();
        assert!(far(0.2));
        assert!(!far(0.5));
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
        let (tool, _) = void_tool(&v.record).unwrap().unwrap();
        let want = 32.0 * std::f64::consts::PI / 3.0;
        assert!((tool.volume(1e-10).unwrap() - want).abs() < 1e-6);
        let token = CancelToken::new();
        token.cancel();
        assert!(matches!(
            cancel::within(&token, || void_tool(&v.record)),
            Err(Error::Cancelled)
        ));
        assert!(matches!(
            fuel::within(Fuel::Limit(1), || void_tool(&v.record)),
            Err(Error::OutOfFuel { .. })
        ));
        let mut broken = v.record.clone();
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
    /// The mark an application puts on an entity, as SolidCraft's names are.
    #[derive(Debug, Clone, PartialEq)]
    struct Named(EntityRef);

    impl AttributeHandlers for Named {}

    /// tangency-labs/solidcraft#34856 review: a block 40 x 20 x 20 with two hollows, a box
    /// [30, 38] x [2, 18] x [10, 18] and a cube of 4 at [5, 9]^3, its top edge at x = 40 rounded 7,
    /// so the round reaches into the first hollow only. Every wall of both hollows is still
    /// there and carries the attribute it had (six and six), as do the hollows' edges that the
    /// round leaves; the first hollow's top and side, which the round cuts, too.
    #[test]
    fn a_void_s_walls_keep_their_attributes() {
        const NAME: u64 = ids::USER_1 + 40;
        let b = make_box([0.0; 3], [40.0, 20.0, 20.0]).unwrap();
        let cut = |b, corner, size| {
            let t = make_box(corner, size).unwrap();
            crate::boolean::boolean(b, t, BooleanOp::Subtract)
                .unwrap()
                .unwrap()
        };
        let b = cut(b, [30.0, 2.0, 10.0], [8.0, 16.0, 8.0]);
        let b = cut(b, [5.0; 3], [4.0; 3]);
        let named = |b: &Body| {
            with_body("a test's names", b, |_, b| {
                let mut out = Vec::new();
                let faces = b.face_list().to_vec().into_iter().map(EntityRef::Face);
                let edges = b.edge_list().to_vec().into_iter().map(EntityRef::Edge);
                for e in faces.chain(edges) {
                    for (_, a) in b.entity_attributes(e) {
                        if a.attribute_id() == NAME {
                            let name = a.application_value::<Named>().unwrap().0;
                            out.push((matches!(e, EntityRef::Face(_)), name));
                        }
                    }
                }
                Ok(Ok::<_, Error>(out))
            })
            .unwrap()
            .unwrap()
        };
        with_body("a test's names", &b, |_, b| {
            let faces = b.face_list().to_vec().into_iter().map(EntityRef::Face);
            let edges = b.edge_list().to_vec().into_iter().map(EntityRef::Edge);
            for e in faces.chain(edges).collect::<Vec<_>>() {
                b.add_attribute(e, Attribute::application(NAME, Behavior::Copy, Named(e)))?;
            }
            Ok(Ok::<_, Error>(()))
        })
        .unwrap()
        .unwrap();
        let before = named(&b);
        assert_eq!(before.iter().filter(|(face, _)| *face).count(), 18);
        let (record, order) = b.to_record().unwrap();
        let voids = void_solids(&record);
        assert_eq!(voids.len(), 2);
        let walls: Vec<EntityRef> = voids
            .iter()
            .flat_map(|v| v.faces.iter().map(|&f| EntityRef::Face(order.faces[f])))
            .collect();
        assert_eq!(walls.len(), 12);
        let edge = with_body("a test's edge", &b, |k, b| {
            for (i, e) in b.edge_list().to_vec().into_iter().enumerate() {
                if edge_point(k, b, e)?
                    .is_some_and(|p| p[0] > 39.9 && p[2] > 19.9 && p[1] > 0.1 && p[1] < 19.9)
                {
                    return Ok(Ok::<_, Error>(i));
                }
            }
            panic!("no edge there")
        })
        .unwrap()
        .unwrap();
        blend_past_voids(
            &b,
            None,
            Blend::Round,
            &[edge],
            &[7.0],
            BlendOptions::default(),
        )
        .unwrap()
        .unwrap();
        let after = named(&b);
        for w in &walls {
            assert!(
                after.contains(&(true, *w)),
                "{w:?} lost its name: {after:?}"
            );
        }
        // the small hollow's twelve edges, and the first one's but the one the round took
        let lost: Vec<_> = before
            .iter()
            .filter(|(face, e)| {
                !face
                    && !after.contains(&(false, *e))
                    && voids.iter().any(|v| {
                        v.edges
                            .iter()
                            .any(|&i| EntityRef::Edge(order.edges[i]) == *e)
                    })
            })
            .collect();
        assert_eq!(lost.len(), 1, "{lost:?}");
    }
}
