//! Split Face and Split Body: faces cut where tool surfaces meet them, and a solid cut in two by
//! a surface or by a sheet.
//!
//! A face is cut the way the kernel's plane cutter cuts a subset of faces: the face's surface is
//! intersected with the tool over the face's UV domain (the planar section for a plane that
//! reaches over the face, the kernel's one surface/surface intersection otherwise) and the
//! curves go to the kernel's merge of curves on a surface, with the tool as the intersecting
//! surface. A failed merge fails the call. A body is split by slicing copies of it with a
//! one-face sheet on the tool surface, once with the surface turned over; or with a sheet of
//! several faces as it is, its surfaces first turned to agree.
//!
//! A tool is a record surface over a box of its record parameters ([`Tool`]), made into the
//! kernel's by [`from_parameters`]; faces are record indices ([`Order`]). Ops chooses the
//! intersection, sequences the kernel's calls and compares the numbers they return; it computes
//! nothing. Every operation works on copies: its operands are unchanged.

use std::collections::HashSet;

use solidcore::boolean::api_brep::boolean_with_options;
use solidcore::boolean::merge::MergeOptions;
use solidcore::geom::a_object::BooleanOperation;
use solidcore::geom::extent2d::Extent2d;
use solidcore::geom::object::ObjectRef;
use solidcore::geom::tol::approx_tol3d;
use solidcore::geom::vector3d::{Point3, Vec3};
use solidcore::kernel::Kernel;
use solidcore::query::api_queries::brep_is_closed_touching_solids;
use solidcore::query::brep::BrepFaceServices;
use solidcore::query::face::p1::calculate_bounding_box;
use solidcore::query::plane_touch;
use solidcore::surface::from_parameters::from_parameters;
use solidcore::surface::plane::Plane;
use solidcore::surface::surface::p2::TsectCurveType;
use solidcore::surface::surface::{Surface, SurfaceKind};
use solidcore::topology::brep::p1 as brep_p1;
use solidcore::topology::brep::p10::merge_curves_on_surface_through_surface;
use solidcore::topology::brep::p2::{is_manifold_solid, is_sheet};
use solidcore::topology::brep::p3::{brep_copy, brep_copy_mapped, with_kernel_callbacks};
use solidcore::topology::brep::p9::{orient_sheet_surfaces, OrientSheetNote};
use solidcore::topology::brep::planar_section::face_plane_section_curves;
use solidcore::topology::brep::sheet::sheet_on;
use solidcore::topology::brep_cache::CacheObject;
use solidcore::topology::edge::{is_embedded, NotifyEnv};
use solidcore::topology::face::p2 as face_p2;
use solidcore::topology::proto_topology::p1::CopyBrepMap;
use solidcore::topology::{Brep, EdgeId, FaceId, NamingScheme};
use solidcore::EntityRef;
use solidcore::SolidError;
use solidcore_convert::brep::Order;
use solidcore_record::brep::Surface as RecordSurface;

use crate::body::{finish, Body, Expect};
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

/// What one tool did to one face: the faces it was split into besides itself, and whether
/// the tool ran into the face and ended inside it (its curve on the face a crack, an edge with
/// the face on both sides, which cuts nothing off).
struct Cut {
    made: Vec<FaceId>,
    stops_inside: bool,
}

impl Cut {
    const NONE: Cut = Cut {
        made: Vec::new(),
        stops_inside: false,
    };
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
                    for e in edges {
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
                Ok(Ok(Cut { made, stops_inside }))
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

/// A copy of `body` with record faces `faces` (indices into `order`, distinct) cut where each
/// tool meets them, the tools in turn, each cutting the pieces the earlier ones left; and for
/// each face how many faces it became besides itself. `None` when no face is split. `body` is
/// unchanged. A plane tool reaching over a face sections it exactly; one the kernel cannot decide
/// reaches over it is intersected over its own domain, as any other tool is.
///
/// # Errors
/// - [`Error::Argument`]: no face or tool, too many ([`MAX_FACES`], [`MAX_TOOLS`]), a face
///   twice or past the record's list;
/// - [`Error::ToolStopsShort`]: no face split, but a tool ran into a face and ended inside it;
/// - the kernel's errors (a tool it refuses is its status).
pub fn split_faces(
    body: &Body,
    order: &Order,
    faces: &[usize],
    tools: &[Tool],
) -> Result<Option<(Body, Vec<usize>)>> {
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
        let cut = with_kernel_callbacks(k, &mut a, |k, a, env| {
            let (mut total, mut stops_inside) = (0usize, false);
            for t in &built {
                for (list, m) in pieces.iter_mut().zip(made.iter_mut()) {
                    let now = list.clone();
                    for f in now {
                        let cut = match cut_face(k, a, env, f, t, tol)? {
                            Ok(c) => c,
                            Err(e) => return Ok(Err(e)),
                        };
                        stops_inside |= cut.stops_inside;
                        *m += cut.made.len();
                        total += cut.made.len();
                        list.extend(cut.made);
                    }
                }
            }
            Ok(Ok((total, stops_inside)))
        });
        a.set_editing_enabled(editing);
        k.context.set_doing_boolean(doing);
        a.refresh_cached_topology();
        // the cut's new edges own their curves under the kernel's identities (it records
        // them), and the check reads the owners by the body's naming
        a.set_naming(NamingScheme::Caller);
        Ok(match cut? {
            Err(e) => Err(e),
            Ok((0, true)) => Err(Error::ToolStopsShort),
            Ok((0, false)) => Ok(None),
            Ok(_) => Ok(Some((a, made))),
        })
    })??;
    Ok(r.map(|(b, made)| (Body::new(b), made)))
}

/// A copy of `body` sliced by `sheet` (the slice reads the side from the surfaces, not the
/// faces' uses). `None` when nothing is left.
fn slice(k: &mut Kernel, body: &Body, sheet: Brep) -> solidcore::Result<Result<Option<Brep>>> {
    let a = brep_copy(k, &body.lock())?;
    let options = MergeOptions::new(false, false, false, false, false);
    let r = match boolean_with_options(k, a, sheet, BooleanOperation::Slice, options) {
        Ok(r) => r.result,
        Err(e) => return Ok(Err(status(e))),
    };
    Ok(Ok((!r.face_list().is_empty()).then_some(r)))
}

/// Chamfer the edge nearest `at` within `reach` by slicing off its wedge.
/// `profile` gives a normalized position and two distances per station, starting at the
/// end nearest `start`;
/// the first distance is on the face that faces `facing` most, swapped by `flip`.
///
/// Supports independent, positive setbacks on a convex polyhedral edge with square ends.
/// The kernel checks that the cut reaches no other corner.
///
/// # Errors
/// [`Error::Argument`] for an invalid input or missing edge; [`Error::Unsupported`] for
/// geometry outside the supported subset; [`Error::NotSolid`] for a non-manifold operand
/// or result; other errors of the plane cutter and slice.
pub fn planar_variable_chamfer(
    body: &Body,
    at: [f64; 3],
    reach: f64,
    start: [f64; 3],
    facing: [f64; 3],
    flip: bool,
    profile: &[(f64, f64, f64)],
    smooth: bool,
) -> Result<Body> {
    let points = crate::pick::checked(&[at], reach)?;
    let result = run_on("planar_variable_chamfer", &[("brep", body)], |k| {
        let mut b = brep_copy(k, &body.lock())?;
        if !is_manifold_solid(&b)? {
            return Ok(Err(Error::NotSolid));
        }
        let Ok(edges) = crate::pick::edges_of(k, &b, &points, reach)? else {
            return Ok(Err(Error::Argument));
        };
        let Some(edge) = edges.first().and_then(|i| b.edge_list().get(*i)).copied() else {
            return Ok(Err(Error::Argument));
        };
        let linear = solidcore::blend::band_room::linear_chamfer_profile(profile);
        let profile = linear.as_ref().map_or(profile, |ends| ends.as_slice());
        let sheet = (|| {
            if let &[(0.0, a, b0), (1.0, c, d)] = profile {
                if solidcore::blend::band_room::proportional_setbacks([a, b0], [c, d]) {
                    let mut cutter = solidcore::blend::band_room::planar_chamfer_cutter(
                        k,
                        &mut b,
                        edge,
                        start.into(),
                        facing.into(),
                        flip,
                        [[a, b0], [c, d]],
                    )?;
                    // Like split_body's back half, turn the sheet over to keep what's behind it.
                    cutter.swap_uv(k)?;
                    return Ok(sheet_on(k, cutter, b.tolerance())?.0);
                }
            }
            solidcore::blend::band_room::variable_chamfer_sheet(
                k,
                &mut b,
                edge,
                start.into(),
                facing.into(),
                flip,
                profile,
                smooth && linear.is_none(),
            )
        })();
        let sheet = match sheet {
            Ok(sheet) => sheet,
            Err(SolidError::FilletRefused { fit, entity, .. }) => {
                let point = |v| b.vertex(v).map(|v| [v.point.x, v.point.y, v.point.z]);
                let face = match entity {
                    Some(EntityRef::Vertex(v)) => Some(point(v)?),
                    Some(EntityRef::Edge(e)) => solidcore::topology::edge::vertices(&b, e, None)?
                        .into_iter()
                        .flatten()
                        .next()
                        .map(point)
                        .transpose()?,
                    _ => None,
                };
                return Ok(Err(Error::TooLarge {
                    size: fit.size,
                    kind: crate::FitKind::Scale,
                    at: Some(at),
                    face,
                    why: None,
                    builds: false,
                    below: None,
                }));
            }
            Err(e) => return Err(e),
        };
        let part = match slice(k, body, sheet)? {
            Ok(Some(part)) => part,
            Ok(_) => return Ok(Err(Error::NotSolid)),
            Err(e) => return Ok(Err(e)),
        };
        finish(k, part, Expect::SOLID)
    })??;
    Ok(Body::new(result))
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
    let closed = |b: &Brep| Ok(is_manifold_solid(b)? || brep_is_closed_touching_solids(b)?);
    if whole && !(closed(&back)? && closed(&front)?) {
        return Ok(Ok(None));
    }
    Ok(Ok(Some((back, front))))
}

/// The manifold solid `body` cut in two by `tool`: the part behind the surface (its normal
/// points away) and the part in front, each closed by the tool's piece inside the body and
/// each possibly several solids (which may touch along an edge or at a vertex where the tool
/// is tangent to a face of the body). A tool that closes on itself (a sphere, a whole torus)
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
/// continued straight past each side of its box whose iso-curve meets the target's inside,
/// until that side has left the target's box ([`solidcore::query::tool_reach`] for the sides,
/// [`solidcore::surface::reach`] for the kernel's one Ruled extension). After a side is
/// continued, the sides beside it run along the new strip: they are asked again on the
/// continued surface, and the run is made again from the face's own surface with every side
/// that needs it, [`MAX_SIDE_ROUNDS`] times at most. Only a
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
) -> Result<Reached> {
    use solidcore::query::tool_reach::{faces_box, sides_meeting, Target};
    use solidcore::surface::reach::continued_across;
    use solidcore::surface::side::BoxSide;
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
        let mut sides = sides_meeting(
            k,
            &m.surface,
            &mut Target {
                brep: &mut a,
                faces: &picked,
                solid,
            },
            tol,
        )?;
        if sides.is_empty() {
            return Ok(Ok(Reached::AsItIs));
        }
        let mut rounds = 0;
        let c = loop {
            let c = match continued_across(k, &m.surface, &sides, &region, tol)? {
                Ok(c) => c,
                Err(why) => return Ok(Ok(Reached::Refused(why))),
            };
            rounds += 1;
            // the sides of the continued surface that still meet the target's inside: a side
            // beside a strip runs along it now
            let more = sides_meeting(
                k,
                &c.surface,
                &mut Target {
                    brep: &mut a,
                    faces: &picked,
                    solid,
                },
                tol,
            )?;
            let new: Vec<BoxSide> = more.into_iter().filter(|s| !sides.contains(s)).collect();
            if new.is_empty() || rounds >= MAX_SIDE_ROUNDS {
                break c;
            }
            sides.extend(new);
        };
        // every side asked was left (closed in its direction, a seam, or unbounded): nothing
        // was continued, so the tool is as it is, not "continued" past no side
        if c.reach.iter().all(Option::is_none) {
            return Ok(Ok(Reached::AsItIs));
        }
        let record = |k: &Kernel, s: &Surface| -> solidcore::Result<Result<Tool>> {
            let dom = s.natural_uv_domain_with_nurb(k)?;
            let rf = solidcore::surface::face_surface::record_face(k, s, &dom)?;
            Ok(match solidcore_convert::record_surface(rf.surface) {
                Ok(surface) => Ok(Tool {
                    surface,
                    domain: rf.domain,
                }),
                Err(_) => Err(Error::Argument),
            })
        };
        let whole = match record(k, &c.surface)? {
            Ok(t) => t,
            Err(e) => return Ok(Err(e)),
        };
        let mut pieces = vec![tool.clone()];
        for p in &c.pieces {
            match record(k, p)? {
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

#[cfg(test)]
mod tests;
