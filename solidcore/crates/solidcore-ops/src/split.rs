//! Split Face and Split Body: faces cut where tool surfaces meet them, and a solid cut in two by
//! a surface or by a sheet.
//!
//! A face is cut the way the kernel's plane cutter cuts a subset of faces: the face's surface is
//! intersected with the tool over the face's UV domain (the planar section for a plane that
//! reaches over the face, the kernel's one surface/surface intersection otherwise) and the
//! curves go to the kernel's merge of curves on a surface, with the tool as the intersecting
//! surface. A face partition joins away new edges where the target lies on the same side of
//! the tool on both sides of the edge; an undecided side keeps the merge's result. A failed
//! merge fails the call. A body is split by slicing copies of it with a
//! one-face sheet on the tool surface, once with the surface turned over; or with a sheet of
//! several faces as it is, its surfaces first turned to agree.
//!
//! A tool is a record surface over a box of its record parameters ([`Tool`]), made into the
//! kernel's by [`from_parameters`]; faces are record indices ([`Order`]). Ops chooses the
//! intersection, sequences the kernel's calls and compares the numbers they return; it computes
//! nothing. Every operation works on copies: its operands are unchanged.

use std::collections::{BTreeMap, HashMap, HashSet};

use solidcore::boolean::api_brep::{boolean_with_options, glue_touching_edges};
use solidcore::boolean::merge::MergeOptions;
use solidcore::geom::a_object::BooleanOperation;
use solidcore::geom::attribute::{ids, Attribute, Behavior};
use solidcore::geom::extent2d::Extent2d;
use solidcore::geom::object::ObjectRef;
use solidcore::geom::tol::approx_tol3d;
use solidcore::geom::vector3d::{Point3, Vec3};
use solidcore::kernel::Kernel;
use solidcore::query::api_queries::brep_is_closed_touching_solids;
use solidcore::query::brep::BrepFaceServices;
use solidcore::query::continuity::{edge_partition, partition_reach, EdgePartition};
use solidcore::query::face::p1::calculate_bounding_box;
use solidcore::query::plane_touch;
use solidcore::query::tool_reach::{sides_meeting, sides_to_continue, Target};
use solidcore::surface::from_parameters::from_parameters;
use solidcore::surface::plane::Plane;
use solidcore::surface::side::BoxSide;
use solidcore::surface::surface::p2::TsectCurveType;
use solidcore::surface::surface::{Surface, SurfaceKind};
use solidcore::topology::brep::p1 as brep_p1;
use solidcore::topology::brep::p10::merge_curves_on_surface_through_surface;
use solidcore::topology::brep::p2::{is_manifold_solid, is_sheet};
use solidcore::topology::brep::p3::{
    brep_copy, brep_copy_mapped, edit_brep, with_kernel_callbacks,
};
use solidcore::topology::brep::p4::{delete_edge, DeleteEnv};
use solidcore::topology::brep::p5::{remove_faces_notified, remove_topological_joins};
use solidcore::topology::brep::p9::{orient_sheet_surfaces, OrientSheetNote};
use solidcore::topology::brep::planar_section::face_plane_section_curves;
use solidcore::topology::brep::sheet::sheet_on;
use solidcore::topology::brep_cache::CacheObject;
use solidcore::topology::edge::{is_embedded, NotifyEnv};
use solidcore::topology::face::p2 as face_p2;
use solidcore::topology::face::p4 as face_p4;
use solidcore::topology::proto_topology::p1::CopyBrepMap;
use solidcore::topology::{Brep, EdgeId, FaceId, NamingScheme, RegionId};
use solidcore::EntityRef;
use solidcore::SolidError;
use solidcore_convert::brep::Order;
use solidcore_record::brep::Surface as RecordSurface;

use crate::body::Body;
use crate::error::status;
use crate::session::{run_on, with_body};
use crate::{Error, Result};

/// The most faces one call splits.
pub const MAX_FACES: usize = 100_000;
/// The most tools one call takes.
pub const MAX_TOOLS: usize = 4096;

/// A tool surface: a record surface over `domain`, `[[u0, u1], [v0, v1]]` in the record's
/// parameters (radians for angles; a spline's own knots), as [`from_parameters`] takes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    /// The surface.
    pub surface: RecordSurface,
    /// The box of its parameters the tool covers.
    pub domain: [[f64; 2]; 2],
}

/// A tool as the kernel holds it: its surface over its natural UV domain, and a plane's own
/// kernel plane for its section.
struct Made {
    surface: Surface,
    domain: Extent2d,
    plane: Option<Plane>,
}

/// The kernel's surface of `tool`.
fn made(k: &Kernel, tool: &Tool) -> solidcore::Result<Made> {
    let kernel_surface = solidcore_convert::surface(&tool.surface)
        .map_err(|e| SolidError::invalid_input("ops::split::made", e.0))?;
    let (surface, domain) = from_parameters(k, &kernel_surface, tool.domain)?;
    let plane = match surface.kind() {
        SurfaceKind::Plane(p) => Some(p.clone()),
        _ => None,
    };
    Ok(Made {
        surface,
        domain,
        plane,
    })
}

/// Each tool made, or the first refusal.
fn made_all(k: &Kernel, tools: &[Tool]) -> solidcore::Result<Result<Vec<Made>>> {
    let mut out = Vec::new();
    for t in tools {
        match made(k, t) {
            Ok(m) => out.push(m),
            Err(e) if e.is_unported() || e.is_cancelled() => return Err(e),
            Err(e) => return Ok(Err(status(e))),
        }
    }
    Ok(Ok(out))
}

/// The copies of `ids` (a body's own entities) in a copy of the body, through the copy's map;
/// `None` when one has no copy.
pub(crate) fn copies_of<T: Copy>(
    map: &CopyBrepMap<EntityRef>,
    ids: &[T],
    wrap: fn(T) -> EntityRef,
    unwrap: fn(EntityRef) -> Option<T>,
) -> Option<Vec<T>> {
    ids.iter()
        .map(|&x| map.get_at(Some(wrap(x))).ok().flatten().and_then(unwrap))
        .collect()
}

/// The name of each edge curve a merge makes.
pub(crate) fn curve_ref(e: EdgeId, _type_code: i64) -> ObjectRef {
    solidcore::topology::loopuse::notify_ref(EntityRef::Edge(e))
}

/// What one tool did to one face: the faces it was split into besides itself, the edges of its
/// curves on it, and whether the tool ran into the face and ended inside it (its curve on the face
/// a crack, an edge with the face on both sides, which cuts nothing off), and whether the tool
/// touched the face along a line without passing through it ([`partition_face`] sets it).
struct Cut {
    made: Vec<FaceId>,
    edges: Vec<EdgeId>,
    stops_inside: bool,
    touches: bool,
}

impl Cut {
    const NONE: Cut = Cut {
        made: Vec::new(),
        edges: Vec::new(),
        stops_inside: false,
        touches: false,
    };
}

/// Remember the target's own edges and vertices, including the pieces a merge splits from
/// them, without changing any of its history or application attributes.
pub(crate) fn tag_partition_boundaries(b: &mut Brep) -> solidcore::Result<()> {
    let entities: Vec<_> = b
        .edge_list()
        .iter()
        .map(|&e| (EntityRef::Edge(e), 1))
        .chain(b.vertex_list().iter().map(|&v| (EntityRef::Vertex(v), 2)))
        .collect();
    for (e, role) in entities {
        b.add_attribute(
            e,
            Attribute::long(ids::PARTITION_BOUNDARY, role, Behavior::Copy),
        )?;
    }
    Ok(())
}

/// The candidate edges that do not descend from an original boundary.
pub(crate) fn new_partition_edges(b: &Brep, candidates: &[EdgeId]) -> Vec<EdgeId> {
    candidates
        .iter()
        .copied()
        .filter(|&e| {
            !b.entity_attributes(EntityRef::Edge(e))
                .iter()
                .any(|(_, a)| a.attribute_id() == ids::PARTITION_BOUNDARY)
        })
        .collect()
}

/// Remove the temporary boundary tags after a partition.
pub(crate) fn clear_partition_boundaries(b: &mut Brep) -> solidcore::Result<()> {
    let entities: Vec<_> = b
        .edge_list()
        .iter()
        .map(|&e| EntityRef::Edge(e))
        .chain(b.vertex_list().iter().map(|&v| EntityRef::Vertex(v)))
        .collect();
    for e in entities {
        let marks: Vec<_> = b
            .entity_attributes(e)
            .iter()
            .filter(|(_, a)| a.attribute_id() == ids::PARTITION_BOUNDARY)
            .map(|(h, _)| *h)
            .collect();
        for h in marks {
            b.remove_attribute(e, h)?;
        }
    }
    Ok(())
}

/// Remove only new contact edges of a partition. An undecided relation keeps the edge;
/// several cutting faces must all agree that it is a contact or lie away from it. A tool that
/// names a face is trimmed by that face's boundary in `sheet`. Ordinary
/// imprints never call this: their contact edges are part of their result.
pub(crate) fn remove_partition_contacts(
    k: &mut Kernel,
    b: &mut Brep,
    new_edges: &[EdgeId],
    tools: &[(Surface, Extent2d, Option<FaceId>)],
    mut sheet: Option<&mut Brep>,
    keep_face: Option<FaceId>,
) -> solidcore::Result<Vec<EdgeId>> {
    let mut contacts = Vec::new();
    // A tool of many faces has only a few near each edge: their boxes leave out the rest.
    let mut reaches = Vec::new();
    if !new_edges.is_empty() {
        for (surface, domain, _) in tools {
            reaches.push(partition_reach(k, surface, domain)?);
        }
    }
    for &e in new_edges {
        if contacts.contains(&e) {
            continue;
        }
        let mut contact = false;
        let mut keep = false;
        for ((surface, domain, face), reach) in tools.iter().zip(&reaches) {
            let trimmed = sheet.as_deref_mut().zip(*face);
            match edge_partition(k, b, e, surface, domain, trimmed, reach.as_ref())? {
                EdgePartition::Contact => contact = true,
                EdgePartition::Away => {}
                EdgePartition::Cut | EdgePartition::Undecided => {
                    keep = true;
                    break;
                }
            }
        }
        if contact && !keep {
            contacts.push(e);
        }
    }
    if !contacts.is_empty() {
        let mut ends = Vec::new();
        for &e in &contacts {
            let (start, end) = solidcore::topology::edge::start_end_vertices(b, e)?;
            for v in [start, end].into_iter().flatten() {
                let original = b
                    .entity_attributes(EntityRef::Vertex(v))
                    .iter()
                    .any(|(_, a)| {
                        a.attribute_id() == ids::PARTITION_BOUNDARY && a.long_value() == Some(2)
                    });
                if !original && !ends.contains(&v) {
                    ends.push(v);
                }
            }
        }
        edit_brep(k, b, |k, b, scope| {
            for &e in &contacts {
                let faces = solidcore::topology::edge::faces(b, e, None)?;
                let keep = keep_face.filter(|f| faces.contains(f));
                // The imprint gave each piece its own part of the one surface's domain. The face
                // that is left needs both: a trim rebuilt on it over one piece's part ends
                // where that piece did.
                let domain = face_p2::common_uv_domain(b, &faces)?;
                delete_edge(k, b, &mut DeleteEnv::from_notify(scope.env), e, keep)?;
                if let Some(domain) = domain {
                    for &f in &faces {
                        if b.face(f).is_ok() {
                            face_p2::set_uv_domain(b, f, &domain)?;
                        }
                    }
                }
            }
            Ok(())
        })?;
        // A removed contact may have split a boundary edge at each end. Join only those
        // new vertices, using the kernel's join that preserves every tolerance; original
        // vertices and the edges of real cuts keep their meaning.
        remove_topological_joins(k, b, &[], &ends)?;
        b.refresh_cached_topology();
    }
    Ok(contacts)
}

/// A face partition, with contact edges joined away after the notification scope has
/// returned the merge's attributes. The raw cut also serves ordinary imprints, which keep
/// contacts. Marking boundaries separately from ops history preserves the caller's provenance.
fn partition_face(
    k: &mut Kernel,
    b: &mut Brep,
    face: FaceId,
    tool: &Made,
    tol: f64,
) -> solidcore::Result<Result<Cut>> {
    tag_partition_boundaries(b)?;
    let mut cut =
        match with_kernel_callbacks(k, b, |k, b, env| cut_face(k, b, env, face, tool, tol))? {
            Ok(cut) => cut,
            Err(e) => return Ok(Err(e)),
        };
    let candidates = new_partition_edges(b, &cut.edges);
    let contacts = remove_partition_contacts(
        k,
        b,
        &candidates,
        &[(tool.surface.clone(), tool.domain, None)],
        None,
        Some(face),
    )?;
    cut.touches = !contacts.is_empty();
    cut.made.retain(|f| b.face_list().contains(f));
    cut.edges.retain(|e| b.edge_list().contains(e));
    clear_partition_boundaries(b)?;
    Ok(Ok(cut))
}

/// Cuts `face` where `tool` meets it ([`Cut`]).
#[allow(deprecated)] // a face without a surface is the kernel's bare `SM_ERR`
fn cut_face(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    face: FaceId,
    tool: &Made,
    tol: f64,
) -> solidcore::Result<Result<Cut>> {
    let Some(surface) = face_p2::surface(b, face)? else {
        return Ok(Err(Error::Status(solidcore::error::SM_ERR)));
    };
    let surface = surface.clone_for_evaluation()?;
    let domain = face_p2::uv_domain(b, face)?;
    // the intersection's accuracy: a quarter of the body's, as the kernel's plane cutter asks
    #[allow(
        clippy::float_arithmetic,
        reason = "a tolerance ops chooses: a quarter of the body's"
    )]
    let approx = approx_tol3d(k, approx_tol3d(k, tol) / 4.0);
    let bx = match calculate_bounding_box(k, &mut *b, face, false) {
        Ok(bx) => bx,
        Err(e) => return Ok(Err(status(e))),
    };
    let merge = |k: &mut Kernel,
                 b: &mut Brep,
                 env: &mut NotifyEnv<'_>,
                 mut c3: Vec<_>,
                 uv: Option<Vec<_>>|
     -> solidcore::Result<Result<Cut>> {
        match merge_curves_on_surface_through_surface(
            k,
            b,
            env,
            &curve_ref,
            face,
            tol,
            &mut c3,
            uv.as_deref(),
            Some(tool.surface.clone()),
        ) {
            Ok((made, edges)) => {
                // only a cut that split nothing is asked: did its curve stop inside the face?
                let mut stops_inside = false;
                if made.is_empty() {
                    for &e in &edges {
                        match is_embedded(k, b, e, Some(face), true) {
                            Ok(true) => {
                                stops_inside = true;
                                break;
                            }
                            Ok(false) => {}
                            Err(e) => return Ok(Err(status(e))),
                        }
                    }
                }
                Ok(Ok(Cut {
                    made,
                    edges,
                    stops_inside,
                    touches: false,
                }))
            }
            Err(e) => Ok(Err(status(e))),
        }
    };
    // A plane reaching over the face sections it exactly (the plane cutter's way); a plane
    // strip, like any other tool, is intersected over its own domain.
    if let Some(plane) = &tool.plane {
        let margin = plane.box_margin(&bx);
        #[allow(
            clippy::float_arithmetic,
            reason = "the tolerance as a lower bound: a sign, not geometry"
        )]
        let below = -tol;
        // a plane the kernel cannot decide reaches over the face is intersected over its own
        // domain, as a strip is: that intersection is right either way
        let covers = margin.lower >= below;
        if covers {
            // as the plane cutter: a face farther from the plane than the tolerance is not cut
            let section = match face_plane_section_curves(
                k,
                b,
                face,
                &surface,
                &domain,
                plane,
                &bx,
                tol,
                Some(approx),
                None,
            ) {
                Ok(Some(s)) => s,
                Ok(None) => return Ok(Ok(Cut::NONE)),
                Err(e) => return Ok(Err(status(e))),
            };
            if section.curves_3d.is_empty() {
                return Ok(Ok(Cut::NONE));
            }
            let uv =
                (section.uv_curves.len() == section.curves_3d.len()).then_some(section.uv_curves);
            return merge(k, b, env, section.curves_3d, uv);
        }
    }
    // the face's surface reaches its face's trimmed cache: the solve runs through the body's
    // face services, as the kernel's own face intersections do
    let mut services = BrepFaceServices::new(&mut *b);
    let found = match surface.global_surface_intersect_with_context(
        k,
        [Some(CacheObject::Surface(face)), None],
        &mut services,
        &domain,
        &tool.surface,
        &tool.domain,
        [true, true],
        Some(approx),
        None,
    ) {
        Ok(f) => f,
        Err(e) => return Ok(Err(status(e))),
    };
    // a single point of contact cuts nothing
    let (mut c3, mut uv1) = (Vec::new(), Vec::new());
    for (i, c) in found.curves_3d.into_iter().enumerate() {
        if found.curve_types.get(i) == Some(&TsectCurveType::Touching) {
            continue;
        }
        c3.push(c);
        uv1.push(found.surface1_uv_curves.get(i).cloned().flatten());
    }
    if c3.is_empty() {
        return Ok(Ok(Cut::NONE));
    }
    let all_uv = uv1.iter().all(Option::is_some);
    merge(k, b, env, c3, all_uv.then_some(uv1))
}

/// What [`split_faces_or_why`] made of the faces it was given.
pub struct FacesSplit {
    /// The split body, and for each face how many faces it became besides itself; `None` when no
    /// face is split.
    pub split: Option<(Body, Vec<usize>)>,
    /// No face is split, and a tool touches one along a line without passing through it.
    pub only_touched: bool,
}

/// A copy of `body` with record faces `faces` (indices into `order`, distinct) cut where each
/// tool meets them, the tools in turn, each cutting the pieces the earlier ones left; and for
/// each face how many faces it became besides itself. `None` when no face is split. `body` is
/// unchanged. A plane tool reaching over a face sections it exactly; one the kernel cannot decide
/// reaches over it is intersected over its own domain, as any other tool is.
/// [`split_faces_or_why`] also tells a tool that only touches a face from one that misses it.
///
/// # Errors
/// As [`split_faces_or_why`].
pub fn split_faces(
    body: &Body,
    order: &Order,
    faces: &[usize],
    tools: &[Tool],
) -> Result<Option<(Body, Vec<usize>)>> {
    split_faces_or_why(body, order, faces, tools).map(|made| made.split)
}

/// [`split_faces`], with why no face is split where none is.
///
/// # Errors
/// - [`Error::Argument`]: no face or tool, too many ([`MAX_FACES`], [`MAX_TOOLS`]), a face
///   twice or past the record's list;
/// - [`Error::ToolStopsShort`]: no face split, but a tool ran into a face and ended inside it;
/// - the kernel's errors (a tool it refuses is its status).
pub fn split_faces_or_why(
    body: &Body,
    order: &Order,
    faces: &[usize],
    tools: &[Tool],
) -> Result<FacesSplit> {
    if faces.is_empty() || faces.len() > MAX_FACES || tools.is_empty() || tools.len() > MAX_TOOLS {
        return Err(Error::Argument);
    }
    let mut seen = HashSet::new();
    let mut picked = Vec::new();
    for &f in faces {
        if !seen.insert(f) {
            return Err(Error::Argument);
        }
        picked.push(*order.faces.get(f).ok_or(Error::Argument)?);
    }
    let mut only_touched = false;
    let r = run_on("split_faces", &[("brep", body)], |k| {
        // the record's faces are the body's own: looked up in it, then mapped to their
        // copies (the copy numbers its entities as it builds them)
        let (mut a, picked) = {
            let g = body.lock();
            let all = brep_p1::faces(&g, None)?;
            if picked.iter().any(|f| !all.contains(f)) {
                return Ok(Err(Error::Argument));
            }
            let (a, map) = brep_copy_mapped(k, &g)?;
            let Some(picked) = copies_of(&map, &picked, EntityRef::Face, |e| match e {
                EntityRef::Face(f) => Some(f),
                _ => None,
            }) else {
                return Ok(Err(Error::Argument));
            };
            (a, picked)
        };
        // each chosen face and, as tools cut it, its pieces
        let mut pieces: Vec<Vec<FaceId>> = picked.iter().map(|&f| vec![f]).collect();
        let mut made = vec![0usize; picked.len()];
        let built = match made_all(k, tools)? {
            Ok(b) => b,
            Err(e) => return Ok(Err(e)),
        };
        let editing = a.editing_enabled();
        let doing = k.context.doing_boolean();
        a.set_editing_enabled(true);
        k.context.set_doing_boolean(true);
        let tol = a.tolerance();
        // the edits notify through the kernel's callbacks with the body's own attributes, so
        // what an application attached follows each cut
        let cut: solidcore::Result<Result<(usize, bool, bool)>> = (|| {
            let (mut total, mut stops_inside, mut touches) = (0usize, false, false);
            for t in &built {
                for (list, m) in pieces.iter_mut().zip(made.iter_mut()) {
                    let now = list.clone();
                    for f in now {
                        let cut = match partition_face(k, &mut a, f, t, tol)? {
                            Ok(c) => c,
                            Err(e) => return Ok(Err(e)),
                        };
                        stops_inside |= cut.stops_inside;
                        touches |= cut.touches;
                        *m += cut.made.len();
                        total += cut.made.len();
                        list.extend(cut.made);
                    }
                }
            }
            Ok(Ok((total, stops_inside, touches)))
        })();
        a.set_editing_enabled(editing);
        k.context.set_doing_boolean(doing);
        a.refresh_cached_topology();
        // the cut's new edges own their curves under the kernel's identities (it records
        // them), and the check reads the owners by the body's naming
        a.set_naming(NamingScheme::Caller);
        Ok(match cut? {
            Err(e) => Err(e),
            Ok((0, true, _)) => Err(Error::ToolStopsShort),
            Ok((0, false, touches)) => {
                only_touched = touches;
                Ok(None)
            }
            Ok(_) => Ok(Some((a, made))),
        })
    })??;
    Ok(FacesSplit {
        split: r.map(|(b, made)| (Body::new(b), made)),
        only_touched,
    })
}

/// One side of a slice. Its faces are named by the body's own, not by their ids in the part.
struct Sliced {
    part: Brep,
    /// The part's id of each face of the body that was there before the slice.
    ids: HashMap<FaceId, FaceId>,
    /// The faces of each shell of the body that bounds no material in the part, with those of
    /// what is inside it ([`empty_shells`]).
    empty: Vec<Vec<FaceId>>,
    /// The faces of each solid of the body that is whole in the part, ascending.
    solids: Vec<Vec<FaceId>>,
}

/// A copy of `body` sliced by `sheet` (the slice reads the side from the surfaces, not the
/// faces' uses). `None` when nothing is left.
fn slice(k: &mut Kernel, body: &Body, sheet: Brep) -> solidcore::Result<Result<Option<Sliced>>> {
    let (mut a, own, copies) = {
        let g = body.lock();
        let own = brep_p1::faces(&g, None)?;
        let (a, map) = brep_copy_mapped(k, &g)?;
        let Some(copies) = copies_of(&map, &own, EntityRef::Face, |e| match e {
            EntityRef::Face(f) => Some(f),
            _ => None,
        }) else {
            return Ok(Err(Error::Argument));
        };
        (a, own, copies)
    };
    // a line the body touches itself along is one edge, not a copy for each pair of its faces: the
    // sheet can part the solid there (#41061)
    glue_touching_edges(k, &mut a)?;
    let (shells, solids) = (joined_faces(&a)?, solid_faces(&a)?);
    let options = MergeOptions::new(false, false, false, false, false);
    let part = match boolean_with_options(k, a, sheet, BooleanOperation::Slice, options) {
        Ok(r) => r.result,
        Err(e) => return Ok(Err(status(e))),
    };
    if part.face_list().is_empty() {
        return Ok(Ok(None));
    }
    let own_of: HashMap<FaceId, FaceId> = copies.iter().copied().zip(own.iter().copied()).collect();
    let named = |sets: Vec<Vec<FaceId>>| -> Vec<Vec<FaceId>> {
        sets.into_iter()
            .map(|set| {
                let mut named: Vec<FaceId> =
                    set.iter().filter_map(|f| own_of.get(f).copied()).collect();
                named.sort_unstable();
                named
            })
            .collect()
    };
    let empty = named(empty_shells(&part, &shells)?);
    // a solid the sheet cut has a face more, the sheet's piece
    let mut whole = solid_faces(&part)?;
    whole.retain(|faces| solids.contains(faces));
    Ok(Ok(Some(Sliced {
        part,
        empty,
        solids: named(whole),
        ids: own.into_iter().zip(copies).collect(),
    })))
}

/// The faces round each material region of `b`, each set ascending.
fn solid_faces(b: &Brep) -> solidcore::Result<Vec<Vec<FaceId>>> {
    let mut solids: BTreeMap<RegionId, Vec<FaceId>> = BTreeMap::new();
    for f in brep_p1::faces(b, None)? {
        for r in face_p2::face_side_regions(b, f)?.into_iter().flatten() {
            if b.region(r)?.is_void() == 0 {
                solids.entry(r).or_default().push(f);
            }
        }
    }
    let mut sets: Vec<Vec<FaceId>> = solids.into_values().collect();
    for set in &mut sets {
        set.sort_unstable();
        set.dedup();
    }
    Ok(sets)
}

/// The faces of `b` in the sets joined through edges, each set ascending: a solid's outer
/// boundary is one, and so is each cavity's.
fn joined_faces(b: &Brep) -> solidcore::Result<Vec<Vec<FaceId>>> {
    let mut at_edge: HashMap<EdgeId, Vec<FaceId>> = HashMap::new();
    let mut edges_of: HashMap<FaceId, Vec<EdgeId>> = HashMap::new();
    let faces = brep_p1::faces(b, None)?;
    for &f in &faces {
        let edges = face_p4::edges(b, f, None, false, None)?;
        for &e in &edges {
            at_edge.entry(e).or_default().push(f);
        }
        edges_of.insert(f, edges);
    }
    let (mut seen, mut sets) = (HashSet::new(), Vec::new());
    for &first in &faces {
        if !seen.insert(first) {
            continue;
        }
        let (mut set, mut next) = (vec![first], vec![first]);
        while let Some(f) = next.pop() {
            for e in edges_of.get(&f).into_iter().flatten() {
                for &g in at_edge.get(e).into_iter().flatten() {
                    if seen.insert(g) {
                        set.push(g);
                        next.push(g);
                    }
                }
            }
        }
        set.sort_unstable();
        sets.push(set);
    }
    Ok(sets)
}

/// The shells of `part` that are one of `shells` (the body's before the slice) whole, with
/// nothing cut from it or added, and have empty space on both sides of every face, each with the
/// whole shells inside it (a solid loose in a cavity). A slice leaves a shell its sheet does not
/// meet on both sides, and a cavity's is left so where the material round it went to the other
/// part. One side of such a shell is then the space outside the part, the other its inside.
fn empty_shells(part: &Brep, shells: &[Vec<FaceId>]) -> solidcore::Result<Vec<Vec<FaceId>>> {
    let outside = part.infinite_region();
    let mut whole = Vec::new();
    for set in joined_faces(part)? {
        if shells.contains(&set) {
            let mut sides = HashSet::new();
            for &f in &set {
                sides.insert(face_p2::face_side_regions(part, f)?);
            }
            whole.push((set, sides));
        }
    }
    // the region inside a shell that has void on both sides, one of them the outside
    let inside = |sides: &HashSet<[Option<RegionId>; 2]>| -> solidcore::Result<Option<RegionId>> {
        let mut found = None;
        for &[x, y] in sides {
            let inner = match (x == outside, y == outside) {
                (true, false) => y,
                (false, true) => x,
                _ => return Ok(None),
            };
            let Some(r) = inner else { return Ok(None) };
            if part.region(r)?.is_void() != 1 || found.is_some_and(|f| f != r) {
                return Ok(None);
            }
            found = Some(r);
        }
        Ok(found)
    };
    let mut out = Vec::new();
    for (set, sides) in &whole {
        let Some(first) = inside(sides)? else {
            continue;
        };
        let (mut within, mut next) = (vec![first], vec![first]);
        let mut faces = set.clone();
        while let Some(r) = next.pop() {
            for (other, sides) in &whole {
                if other == set || !sides.iter().flatten().any(|&x| x == Some(r)) {
                    continue;
                }
                faces.extend(other);
                for &x in sides.iter().flatten().flatten() {
                    if !within.contains(&x) {
                        within.push(x);
                        next.push(x);
                    }
                }
            }
        }
        faces.sort_unstable();
        faces.dedup();
        out.push(faces);
    }
    Ok(out)
}

/// The faces to take out of the two parts of a slice.
///
/// A shell of the body that bounds no material in one part and does in the other goes from the
/// first: a cavity stays with the material round it, and so does what is loose in it. One that
/// bounds material in neither part is left, for the checks to refuse.
///
/// Where such a shell goes, a solid of the body that is whole in both parts (the tool passes by
/// it) goes from the front. Without such a shell it stays in both, as designs were saved with it.
fn left_over(back: &Sliced, front: &Sliced) -> [HashSet<FaceId>; 2] {
    let gone = |side: &Sliced, other: &Sliced| -> HashSet<FaceId> {
        let others: HashSet<FaceId> = other.empty.iter().flatten().copied().collect();
        let shells = side.empty.iter();
        shells
            .filter(|shell| !shell.iter().any(|f| others.contains(f)))
            .flatten()
            .copied()
            .collect()
    };
    let (from_back, mut from_front) = (gone(back, front), gone(front, back));
    if !(from_back.is_empty() && from_front.is_empty()) {
        for solid in front.solids.iter().filter(|s| back.solids.contains(s)) {
            if !solid
                .iter()
                .any(|f| from_back.contains(f) || from_front.contains(f))
            {
                from_front.extend(solid);
            }
        }
    }
    [from_back, from_front]
}

/// `side.part` without the body's faces `gone`.
fn without(k: &mut Kernel, side: Sliced, gone: &HashSet<FaceId>) -> solidcore::Result<Brep> {
    let Sliced { mut part, ids, .. } = side;
    let mut faces: Vec<FaceId> = gone.iter().filter_map(|f| ids.get(f).copied()).collect();
    faces.sort_unstable();
    if !faces.is_empty() {
        edit_brep(k, &mut part, |k, b, scope| {
            remove_faces_notified(k, b, true, &faces, scope.env)
        })?;
    }
    Ok(part)
}

/// Both parts, `side` making each side's sheet (`true`: turned over, for the back). A body
/// that is no manifold solid is [`Error::NotSolid`]; a side left empty is `None`, and with
/// `whole` so is a part that is neither a manifold solid nor closed solids touching along
/// edges or at vertices (as when a tool is tangent to a face of the body and pinches one side
/// into two wedges sharing the tangent line): a slice with a sheet that only nicks a region
/// behaves as a difference, leaving the sheet's piece as a slit in the body and a lamina on
/// the other side, which is no cut.
fn both_sides(
    k: &mut Kernel,
    body: &Body,
    whole: bool,
    mut side: impl FnMut(&mut Kernel, bool) -> solidcore::Result<Result<Brep>>,
) -> solidcore::Result<Result<Option<(Brep, Brep)>>> {
    if !is_manifold_solid(&body.lock())? {
        return Ok(Err(Error::NotSolid));
    }
    let mut parts = [None, None];
    for (part, flip) in parts.iter_mut().zip([true, false]) {
        let sheet = match side(k, flip)? {
            Ok(s) => s,
            Err(e) => return Ok(Err(e)),
        };
        *part = match slice(k, body, sheet)? {
            Ok(p) => p,
            Err(e) => return Ok(Err(e)),
        };
    }
    let [Some(back), Some(front)] = parts else {
        return Ok(Ok(None));
    };
    let [from_back, from_front] = left_over(&back, &front);
    let back = without(k, back, &from_back)?;
    let front = without(k, front, &from_front)?;
    let closed = |b: &Brep| Ok(is_manifold_solid(b)? || brep_is_closed_touching_solids(b)?);
    if whole && !(closed(&back)? && closed(&front)?) {
        return Ok(Ok(None));
    }
    Ok(Ok(Some((back, front))))
}

/// The manifold solid `body` cut in two by `tool`: the part behind the surface (its normal
/// points away) and the part in front, each closed by the tool's piece inside the body and
/// each possibly several solids (which may touch along an edge or at a vertex where the tool
/// is tangent to a face of the body). A cavity the tool passes by stays with the material round
/// it, with what is loose in it. A tool that closes on itself (a sphere, a whole torus)
/// cuts the body into the part inside it and the part outside. An open tool that misses leaves
/// both parts the whole body; a closed tool that misses leaves nothing inside it, so it gives
/// `None`. `None` when a side is left empty, or when the tool ends inside the body: it only
/// nicks it, and a part that is neither a manifold solid nor closed touching solids is no cut.
/// `body` is unchanged.
///
/// # Errors
/// [`Error::NotSolid`] for a body that is no manifold solid; the kernel's errors (a tool it
/// refuses is its status).
pub fn split_body(body: &Body, tool: &Tool) -> Result<Option<(Body, Body)>> {
    let r = run_on("split_body", &[("brep", body)], |k| {
        let tolerance = body.lock().tolerance();
        let t = match made_all(k, std::slice::from_ref(tool))? {
            Ok(mut t) => match t.pop() {
                Some(t) => t,
                None => return Ok(Err(Error::Argument)),
            },
            Err(e) => return Ok(Err(e)),
        };
        // a tool whose surface closes on itself both ways (a sphere, a whole torus): its
        // one-face sheet is a closed shell, which a slice does not take
        match by_closed_tool(k, body, &t, tolerance)? {
            Ok(Some(parts)) => return Ok(Ok(parts)),
            Ok(None) => {}
            Err(e) => return Ok(Err(e)),
        }
        both_sides(k, body, true, |k, flip| {
            let mut surface = t.surface.copy(k)?;
            if flip {
                if let Err(e) = surface.swap_uv(k) {
                    return Ok(Err(status(e)));
                }
            }
            Ok(Ok(sheet_on(k, surface, tolerance)?.0))
        })
    })??;
    Ok(r.map(|(b, f)| (Body::new(b), Body::new(f))))
}

/// Where the plane through `origin` with normal `normal` crosses a place at which `body` touches
/// itself, so that it has no thickness there, or no gap, and a cut through it pinches its own
/// face: the first such point, or `None` ([`solidcore::query::plane_touch::touch_on_plane`]).
///
/// # Errors
/// [`Error::Refused`] for an origin or normal that is not finite, or a normal of no direction;
/// the kernel's error; [`Error::Internal`] for a body a panic left unfinished.
pub fn touch_on_plane(body: &Body, origin: [f64; 3], normal: [f64; 3]) -> Result<Option<[f64; 3]>> {
    let origin = Point3::new(origin[0], origin[1], origin[2]);
    let normal = Vec3::new(normal[0], normal[1], normal[2]);
    let at = with_body("touch_on_plane", body, |k, b| {
        plane_touch::touch_on_plane(k, b, origin, normal)
    })?;
    Ok(at.map(|p| [p.x, p.y, p.z]))
}

/// A body's two parts behind and in front of a tool, `None` where a side is left empty.
type Parts = Option<(Brep, Brep)>;

/// [`split_body`] by a tool whose surface closes on itself both ways (a sphere, a whole torus):
/// its one-face sheet is then a closed shell, the solid the surface bounds, which a slice does
/// not take; the part behind the surface (inside it, its normal pointing out) is the body's
/// intersection with that solid and the part in front their difference. `None` for a tool whose
/// sheet is open; `Some(None)` where a side is left empty; [`Error::NotSolid`] for a body that
/// is no manifold solid.
fn by_closed_tool(
    k: &mut Kernel,
    body: &Body,
    tool: &Made,
    tolerance: f64,
) -> solidcore::Result<Result<Option<Parts>>> {
    if !is_manifold_solid(&body.lock())? {
        return Ok(Err(Error::NotSolid));
    }
    let surface = tool.surface.copy(k)?;
    let sheet = sheet_on(k, surface, tolerance)?.0;
    if !is_manifold_solid(&sheet)? {
        return Ok(Ok(None));
    }
    let mut parts = [None, None];
    for (part, op) in parts
        .iter_mut()
        .zip([BooleanOperation::Intersection, BooleanOperation::Difference])
    {
        let a = brep_copy(k, &body.lock())?;
        let t = brep_copy(k, &sheet)?;
        let options = MergeOptions::new(false, false, false, false, false);
        let r = match boolean_with_options(k, a, t, op, options) {
            Ok(r) => r.result,
            Err(e) => return Ok(Err(status(e))),
        };
        *part = (!r.face_list().is_empty()).then_some(r);
    }
    let [Some(back), Some(front)] = parts else {
        return Ok(Ok(Some(None)));
    };
    Ok(Ok(Some(Some((back, front)))))
}

/// The manifold solid `body` cut in two by `sheet` as it is (its faces joined edge to edge; it
/// must cross the body to cut it), as [`split_body`] cuts it: the sheet's surfaces turned to
/// agree with record face `face`'s (an index into `sheet_order`), the part behind that normal
/// and the part in front. `None` when the sheet does not divide the body. Both operands are
/// unchanged.
///
/// # Errors
/// - [`Error::Argument`]: `sheet` no sheet, or `body` itself, or `face` past its list;
/// - [`Error::NotSolid`]: a body that is no manifold solid;
/// - the kernel's errors.
pub fn split_body_by_sheet(
    body: &Body,
    sheet: &Body,
    sheet_order: &Order,
    face: usize,
) -> Result<Option<(Body, Body)>> {
    if std::ptr::eq(body, sheet) {
        return Err(Error::Argument);
    }
    let picked = *sheet_order.faces.get(face).ok_or(Error::Argument)?;
    let r = run_on(
        "split_body_by_sheet",
        &[("brep", body), ("sheet", sheet)],
        |k| {
            {
                let g = sheet.lock();
                if !is_sheet(k, &g)? || !g.face_list().contains(&picked) {
                    return Ok(Err(Error::Argument));
                }
            }
            both_sides(k, body, true, |k, flip| {
                let (mut copy, map) = brep_copy_mapped(k, &sheet.lock())?;
                let Some([picked]) = copies_of(&map, &[picked], EntityRef::Face, |e| match e {
                    EntityRef::Face(f) => Some(f),
                    _ => None,
                })
                .and_then(|v| <[FaceId; 1]>::try_from(v).ok()) else {
                    return Ok(Err(Error::Argument));
                };
                // the UV swaps notify through the kernel's callbacks with the sheet's own
                // attributes, so what is attached to its faces sees each swap
                let turned = with_kernel_callbacks(k, &mut copy, |k, b, env| {
                    orient_sheet_surfaces(k, b, Some(picked), !flip, env)
                });
                copy.refresh_cached_topology();
                // the orientation's note fails the side as its status 1 did
                Ok(match OrientSheetNote::stop_on_note(turned) {
                    Ok(()) => Ok(copy),
                    Err(e) => Err(status(e)),
                })
            })
        },
    )??;
    Ok(r.map(|(b, f)| (Body::new(b), Body::new(f))))
}

/// Why a face tool's side can't be continued ([`Reached::Refused`]).
pub use solidcore::surface::reach::NotContinued;

/// The most times [`face_tool`] adds the sides a continuation runs along: a box has four.
const MAX_SIDE_ROUNDS: usize = 4;

/// A face tool as a split takes it ([`face_tool`]): the face's own surface over its own box,
/// continued straight past the sides where a cut by it ends inside what it cuts.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceTool {
    /// The tool as chained pieces, for cutting faces: the face's own surface over its own box
    /// (the tool as given, first), then each strip and corner of the continuation as its own
    /// surface. A cut inside the box is made by the face's surface itself, and its edges end
    /// where the box does.
    pub pieces: Vec<Tool>,
    /// The tool as one surface, for slicing a solid: the continued surface over its whole box,
    /// which over the face's box is the face's surface within [`FaceTool::source`] (its net
    /// kept bit for bit where that is 0).
    pub whole: Tool,
    /// How far each side of the face's box was continued, in
    /// [`solidcore::surface::side::BoxSide::ALL`]'s order (`None`: not continued).
    pub reach: [Option<f64>; 4],
    /// How far [`FaceTool::whole`] over the face's box is from the face's surface: 0 where the
    /// net is kept bit for bit; a rational net whose end weights differ in ratio may move, by at
    /// most a quarter of the target's tolerance ([`solidcore::surface::reach::Continued::source`]).
    /// [`FaceTool::pieces`] start with the face's own surface either way.
    pub source: f64,
}

/// What [`face_tool`] makes of a face tool.
#[derive(Clone, Debug, PartialEq)]
pub enum Reached {
    /// No side needs continuing: the tool as given (an unbounded surface runs on by itself;
    /// a bounded one whose sides meet the target only on its rim, or not at all, or only
    /// where its surface closes on itself, as along a closed tube's seam).
    AsItIs,
    /// Continued past the sides that needed it: at least one ([`FaceTool::reach`]).
    Continued(Box<FaceTool>),
    /// A side needs continuing and can't be: why.
    Refused(NotContinued),
}

/// `tool` (a face's surface over its own box) as a split of record faces `faces` of `target`
/// takes it (every face where `faces` is empty), with `solid` a solid whose inside counts:
/// continued straight past each side of its box whose iso-curve meets the target's inside, or
/// ends on a sheet's rim where its cut parts nothing (`sides_past`),
/// until that side has left the target's box ([`solidcore::query::tool_reach`] for the sides,
/// [`solidcore::surface::reach`] for the kernel's one Ruled extension). After a side is
/// continued, the sides beside it run along the new strip: they are asked again on the
/// continued surface, and the run is made again from the face's own surface with every side
/// that needs it, [`MAX_SIDE_ROUNDS`] times at most. With `apart`, the tool has to part that too. Only a
/// spline, whose box is bounded, is asked; any other kind is [`Reached::AsItIs`], and so is a
/// spline the kernel can't make (the split refuses it as before).
/// `target` is unchanged: the questions are asked of a copy.
///
/// # Errors
/// [`Error::Argument`] for a face past the record's list; the kernel's errors.
pub fn face_tool(
    tool: &Tool,
    target: &Body,
    order: &Order,
    faces: &[usize],
    solid: bool,
    apart: Option<&FarPoints>,
) -> Result<Reached> {
    use solidcore::query::tool_reach::faces_box;
    use solidcore::surface::reach::{continued_across, Continued};
    // A placed revolution is made from its face's form, not from its record alone, so it is
    // taken as it reaches (a follow-up: continue it on its face's NURBS form).
    if !matches!(
        tool.surface,
        RecordSurface::Spline { .. } | RecordSurface::RationalSpline { .. }
    ) {
        return Ok(Reached::AsItIs);
    }
    let listed: Vec<FaceId> = faces
        .iter()
        .map(|f| order.faces.get(*f).copied().ok_or(Error::Argument))
        .collect::<Result<_>>()?;
    run_on("face_tool", &[("brep", target)], |k| {
        let (mut a, picked) = {
            let g = target.lock();
            let listed = if listed.is_empty() {
                brep_p1::faces(&g, None)?
            } else {
                listed
            };
            let (a, map) = brep_copy_mapped(k, &g)?;
            let Some(picked) = copies_of(&map, &listed, EntityRef::Face, |e| match e {
                EntityRef::Face(f) => Some(f),
                _ => None,
            }) else {
                return Ok(Err(Error::Argument));
            };
            (a, picked)
        };
        let tol = a.tolerance();
        // a tool the split can't make is refused there, as before: here it is left as it is
        let m = match made(k, tool) {
            Ok(m) => m,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => return Ok(Ok(Reached::AsItIs)),
        };
        // the target's box: where a continuation has to leave
        let region = match faces_box(k, &mut a, &picked) {
            Ok(Some(region)) => region,
            Ok(None) => return Ok(Ok(Reached::AsItIs)),
            Err(e) => return Ok(Err(status(e))),
        };
        let ask = Ask {
            faces: &picked,
            solid,
            apart,
        };
        let mut sides: Vec<BoxSide> = Vec::new();
        let mut continued: Option<Continued> = None;
        for _ in 0..MAX_SIDE_ROUNDS {
            // a side beside a strip runs along it now, and one on the rim may part the sheet now
            let surface = continued.as_ref().map_or(&m.surface, |c| &c.surface);
            let new = match sides_past(k, &mut a, surface, &ask, &sides, tol)? {
                Ok(new) => new,
                Err(e) => return Ok(Err(e)),
            };
            if new.is_empty() {
                break;
            }
            sides.extend(new);
            continued = match continued_across(k, &m.surface, &sides, &region, tol)? {
                Ok(c) => Some(c),
                Err(why) => return Ok(Ok(Reached::Refused(why))),
            };
        }
        let Some(c) = continued else {
            return Ok(Ok(Reached::AsItIs));
        };
        // every side asked was left (closed in its direction, a seam, or unbounded): nothing
        // was continued, so the tool is as it is, not "continued" past no side
        if c.reach.iter().all(Option::is_none) {
            return Ok(Ok(Reached::AsItIs));
        }
        let whole = match tool_on(k, &c.surface)? {
            Ok(t) => t,
            Err(e) => return Ok(Err(e)),
        };
        let mut pieces = vec![tool.clone()];
        for p in &c.pieces {
            match tool_on(k, p)? {
                Ok(t) => pieces.push(t),
                Err(e) => return Ok(Err(e)),
            }
        }
        Ok(Ok(Reached::Continued(Box::new(FaceTool {
            pieces,
            whole,
            reach: c.reach,
            source: c.source,
        }))))
    })?
}

/// `surface` over its own box as a tool; [`Error::Argument`] where a record can't carry it.
fn tool_on(k: &Kernel, surface: &Surface) -> solidcore::Result<Result<Tool>> {
    let dom = surface.natural_uv_domain_with_nurb(k)?;
    let rf = solidcore::surface::face_surface::record_face(k, surface, &dom)?;
    Ok(match solidcore_convert::record_surface(rf.surface) {
        Ok(surface) => Ok(Tool {
            surface,
            domain: rf.domain,
        }),
        Err(_) => Err(Error::Argument),
    })
}

/// `tool` put onto the solid `target` where it lies a hair off it: each side of its box that runs
/// along the solid's edges put on them, and the tool kept behind the planes of the solid that such
/// a side lies in and it passes by a hair ([`solidcore::query::tool_fit::onto_solid`]). Nothing
/// moves farther than `within` at each step. For a tool that was fitted to the solid's own edges,
/// so it is off them by its fit's error, more than a cut takes for touching. `None` where nothing
/// of the tool moves, and for a tool the kernel does not hold as a polynomial spline over its
/// whole box, or that covers only a part of that box. `target` is unchanged.
///
/// # Errors
/// [`Error::Argument`] for a `within` that is negative or not finite; the kernel's errors.
pub fn fitted_tool(tool: &Tool, target: &Body, within: f64) -> Result<Option<Tool>> {
    use solidcore::query::tool_fit::onto_solid;
    if !(within.is_finite() && within >= 0.0) {
        return Err(Error::Argument);
    }
    if !matches!(tool.surface, RecordSurface::Spline { .. }) {
        return Ok(None);
    }
    run_on("fitted_tool", &[("brep", target)], |k| {
        let m = made(k, tool)?;
        match onto_solid(k, &m.surface, &m.domain, &target.lock(), within)? {
            Some(surface) => Ok(tool_on(k, &surface)?.map(Some)),
            None => Ok(Ok(None)),
        }
    })?
}

/// What a tool has to part of the faces it cuts ([`face_tool`]): the vertices at `far` from the
/// pieces the points `near` are on, as the far corners of an extension from the surface it
/// extends.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FarPoints {
    /// Points on the faces, or on their edges.
    pub near: Vec<[f64; 3]>,
    /// Vertices of the faces.
    pub far: Vec<[f64; 3]>,
}

/// What [`sides_past`] asks about.
struct Ask<'a> {
    faces: &'a [FaceId],
    solid: bool,
    apart: Option<&'a FarPoints>,
}

/// The sides of `surface`, besides `had`, a cut of the faces `ask` of `a` by it has to be continued past
/// next: those that end inside; where there are none, those that end on the rim of a sheet where the
/// cut parts nothing ([`solidcore::query::tool_reach::sides_to_continue`]), read from the cut as far
/// as the surface reaches on a copy of `a`. Where the kernel can't make that cut, every side on the
/// rim: the split by the surface as it reaches would make the same cut and be refused, so a continued
/// one is all there is to try. A question that fails otherwise is an error.
fn sides_past(
    k: &mut Kernel,
    a: &mut Brep,
    surface: &Surface,
    ask: &Ask<'_>,
    had: &[BoxSide],
    tol: f64,
) -> solidcore::Result<Result<Vec<BoxSide>>> {
    let mut target = Target {
        brep: &mut *a,
        faces: ask.faces,
        solid: ask.solid,
    };
    let mut met = sides_meeting(k, surface, &mut target, tol)?;
    met.inside.retain(|s| !had.contains(s));
    met.on_rim.retain(|r| !had.contains(&r.side));
    if !met.inside.is_empty() || met.on_rim.is_empty() {
        return Ok(Ok(met.inside));
    }
    let (mut cut, faces, made) = match imprinted(k, a, ask.faces, surface, tol)? {
        Ok(Some(cut)) => cut,
        Ok(None) => return Ok(Ok(met.on_rim.iter().map(|r| r.side).collect())),
        Err(e) => return Ok(Err(e)),
    };
    let points = |p: &[[f64; 3]]| p.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
    let named: Option<[Vec<Vec3>; 2]> = ask.apart.map(|p| [points(&p.near), points(&p.far)]);
    let apart = named
        .as_ref()
        .map(|[near, far]| solidcore::query::tool_reach::Apart { near, far });
    let mut cut = Target {
        brep: &mut cut,
        faces: &faces,
        solid: false,
    };
    sides_to_continue(k, &mut cut, &made, &met.on_rim, apart, tol).map(Ok)
}

/// A copy of `a` with its faces `faces` cut where `surface` meets them, over its own box: the copy,
/// the faces with those the cut made, and the edges of the cut. `None` where the kernel can't cut one
/// of them ([`cut_face`]'s refusal, not a call stopped part way).
#[allow(clippy::type_complexity)] // the copy and what of it is asked about, used once
fn imprinted(
    k: &mut Kernel,
    a: &Brep,
    faces: &[FaceId],
    surface: &Surface,
    tol: f64,
) -> solidcore::Result<Result<Option<(Brep, Vec<FaceId>, Vec<EdgeId>)>>> {
    let tool = Made {
        surface: surface.copy(k)?,
        domain: surface.natural_uv_domain_with_nurb(k)?,
        plane: None,
    };
    let (mut b, map) = brep_copy_mapped(k, a)?;
    let Some(mut faces) = copies_of(&map, faces, EntityRef::Face, |e| match e {
        EntityRef::Face(f) => Some(f),
        _ => None,
    }) else {
        return Ok(Err(Error::Argument));
    };
    let (editing, doing) = (b.editing_enabled(), k.context.doing_boolean());
    b.set_editing_enabled(true);
    k.context.set_doing_boolean(true);
    let cut = with_kernel_callbacks(k, &mut b, |k, b, env| {
        let (mut pieces, mut edges) = (Vec::new(), Vec::new());
        for &f in &faces {
            match cut_face(k, b, env, f, &tool, tol)? {
                Ok(c) => {
                    pieces.extend(c.made);
                    edges.extend(c.edges);
                }
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Ok(Err(e)),
                Err(_) => return Ok(Ok(None)),
            }
        }
        Ok(Ok(Some((pieces, edges))))
    });
    b.set_editing_enabled(editing);
    k.context.set_doing_boolean(doing);
    let (pieces, edges) = match cut? {
        Ok(Some(made)) => made,
        Ok(None) => return Ok(Ok(None)),
        Err(e) => return Ok(Err(e)),
    };
    b.refresh_cached_topology();
    faces.extend(pieces);
    Ok(Ok(Some((b, faces, edges))))
}

#[cfg(test)]
mod tests;
