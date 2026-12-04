//! scx (<https://github.com/tangency-labs/scx>) behind SolidCraft's kernel interface.
//!
//! [`ScxKernel`] implements [`HeldKernel`]: the router asks it first for each operation it
//! takes, and the bodies it makes stay in scx's own form ([`ScxBody`], an `scx_brep::Brep`),
//! read through [`HeldBody`]. It is built against `solidcraft-kernel-api` and scx's public
//! crates alone, at one pinned commit (`Cargo.toml`).
//!
//! What scx does not build, or what this adapter does not map yet, it refuses with
//! [`BackendError::Unsupported`] naming why, or declines (`None`) where the interface says the
//! router decides. The adapter never runs solidcore itself: where the router then runs an
//! operation on solidcore, it counts that fallback and the CLI reports it (`kernel scx: N
//! fallback(s) to solidcore`), so nothing runs elsewhere unseen.
//!
//! Selection is opt-in: `SOLIDCRAFT_KERNEL=scx` in a binary built with this crate
//! (`solidcraft-cli-scx`, feature `kernel-scx`). No build we ship has it.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use std::sync::Arc;

use scx_brep::op::{Cx, NoTrace, Scratch, Settings};
use scx_brep::{Brep, Document, EdgeId, FaceId};
use scx_num::budget::{Budget, Stop};
use scx_num::frame::{Frame, Sense};
use scx_num::units::Length;
use scx_num::vector2d::Point2;
use scx_num::vector3d::{Point3, Vec3 as SVec3};
use solidcraft_kernel_api::{
    Axis2, BackendError, BackendId, BoolOp, Exported, ExtrudeSides, FilletTurn, HeldBody, HeldEdge, HeldFace, HeldKernel, HeldLoop, HeldMass,
    HeldMesh, HeldRegion, HeldShell, HeldTopology, Plane, Primitive, Region2, RevolveSides, Seg2, StoredBody, Validity, Vec2, Vec3,
};

/// The kernel's name, as `SOLIDCRAFT_KERNEL` spells it.
pub const NAME: &str = "scx";

/// The scx commit this adapter is built against (`Cargo.toml`).
pub const SCX_COMMIT: &str = "8bff8c22166ec73641c0785903f4551a10fbd272";

/// What the model cache tags stored bodies with: a body stored by another scx commit is not
/// read back ([`HeldKernel::restore`]).
const VERSION: &str = "scx 8bff8c22166e";

/// The scx kernel, as the router asks it.
#[derive(Debug, Default)]
pub struct ScxKernel;

/// A body scx holds: its finished `Brep`.
#[derive(Debug)]
pub struct ScxBody {
    body: Brep,
}

impl ScxBody {
    /// The body scx holds.
    pub fn brep(&self) -> &Brep {
        &self.body
    }
}

type Made = Result<Arc<dyn HeldBody>, BackendError>;

fn held(body: Brep) -> Arc<dyn HeldBody> {
    Arc::new(ScxBody { body })
}

/// scx's error, by its kind: input it refuses, input it doesn't build, a limit, a stop, or its
/// own fault. The cause chain is kept in the words.
fn err<E: std::error::Error + ScxErr + 'static>(what: &str, e: E) -> BackendError {
    use scx_num::error::ErrorKind;
    let why = format!("scx {what}: {} ({})", scx_num::error::chain(&e), e.cause_name());
    match e.cause_kind() {
        ErrorKind::Refused => BackendError::Invalid(why),
        ErrorKind::Unsupported => BackendError::Unsupported(why),
        ErrorKind::Exhausted => BackendError::Numerical(why),
        ErrorKind::Cancelled => BackendError::Cancelled(why),
        _ => BackendError::Failed(why),
    }
}

/// The two things every scx error says of itself ([`scx_num::error`]).
trait ScxErr {
    fn cause_kind(&self) -> scx_num::error::ErrorKind;
    fn cause_name(&self) -> &'static str;
}

macro_rules! scx_err {
    ($($t:ty),* $(,)?) => {$(
        impl ScxErr for $t {
            fn cause_kind(&self) -> scx_num::error::ErrorKind { self.kind() }
            fn cause_name(&self) -> &'static str { self.name() }
        }
    )*};
}

scx_err!(
    scx_bodyq::BodyqError,
    scx_make::MakeError,
    scx_boolean::BooleanError,
    scx_blend::InsertError,
    scx_offset::OffsetError,
    scx_tess::TessError,
    scx_mass::MassError,
    scx_check::CheckError,
    scx_planar::PlanarError,
);

fn unsupported(why: impl Into<String>) -> BackendError {
    BackendError::Unsupported(format!("scx adapter: {}", why.into()))
}

/// One operation's context: the standard document, default settings, no trace.
fn with_cx<T>(f: impl FnOnce(&mut Cx<'_>) -> T) -> T {
    let doc = Document::default();
    let (mut scratch, stop, settings) = (Scratch::new(), Stop::new(), Settings::new());
    let mut cx = Cx::new(&doc, &settings, &mut scratch, &stop, &NoTrace);
    f(&mut cx)
}

fn mm(v: f64) -> Length {
    Length::from_mm(v)
}

fn p3(v: Vec3) -> Point3 {
    Point3::new(v.x, v.y, v.z)
}

fn v3(v: Vec3) -> SVec3 {
    SVec3::new(v.x, v.y, v.z)
}

fn cross3(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x)
}

fn len3(a: Vec3) -> f64 {
    (a.x * a.x + a.y * a.y + a.z * a.z).sqrt()
}

/// Any unit direction square to `axis` (unit), for a frame whose x nobody reads.
fn square_to(axis: Vec3) -> Vec3 {
    let pick = if axis.x.abs() < 0.9 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(0.0, 1.0, 0.0) };
    let c = cross3(axis, pick);
    let l = len3(c);
    Vec3::new(c.x / l, c.y / l, c.z / l)
}

fn frame(origin: Vec3, z: Vec3, x: Vec3) -> Result<Frame, BackendError> {
    Frame::new(p3(origin), v3(z), v3(x)).ok_or_else(|| BackendError::Invalid("scx adapter: a frame with a zero or parallel axis".into()))
}

/// A sketch plane as an scx frame: its origin, z its normal, x its x.
fn plane_frame(plane: &Plane) -> Result<Frame, BackendError> {
    frame(plane.origin, cross3(plane.x, plane.y), plane.x)
}

fn pt2(v: Vec2) -> Point2 {
    Point2::new(v.x, v.y)
}

/// One profile segment as scx's, `map` taking a sketch point to the frame's coordinates (a
/// rigid motion of the plane). Lines, circular arcs and cubic Béziers; conics and higher
/// Béziers are refused.
fn segment(s: &Seg2, map: &dyn Fn(Vec2) -> Vec2) -> Result<scx_planar::Segment, BackendError> {
    use scx_planar::Segment;
    Ok(match *s {
        Seg2::Line { a, b } => Segment::line(pt2(map(a)), pt2(map(b))),
        Seg2::Arc { center, radius, start, sweep } => {
            let sense = if sweep >= 0.0 { Sense::Forward } else { Sense::Reversed };
            let at = |t: f64| Vec2::new(center.x + radius * t.cos(), center.y + radius * t.sin());
            if (sweep.abs() - std::f64::consts::TAU).abs() < 1e-12 {
                let c = map(center);
                // A whole circle: scx puts its seam at angle 0 of the frame, which a rigid map
                // of the sketch keeps on the circle.
                Segment::circle(pt2(c), radius, sense)
            } else {
                Segment::arc(pt2(map(center)), pt2(map(at(start))), pt2(map(at(start + sweep))), sense)
            }
        }
        Seg2::Cubic { p0, p1, p2, p3 } => Segment::cubic(pt2(map(p0)), pt2(map(p1)), pt2(map(p2)), pt2(map(p3))),
        Seg2::Conic { .. } => return Err(unsupported("a conic profile segment (scx-planar takes lines, arcs, ellipses and cubics)")),
        Seg2::Bezier { n, .. } => return Err(unsupported(format!("a degree-{n} Bézier profile segment (scx-planar takes cubics)"))),
    })
}

/// A sketch region as scx's, through `map`.
fn region(r: &Region2, map: &dyn Fn(Vec2) -> Vec2) -> Result<scx_planar::Region, BackendError> {
    let segs = |l: &solidcraft_kernel_api::Loop2| l.segs.iter().map(|s| segment(s, map)).collect::<Result<Vec<_>, _>>();
    let outer = segs(&r.outer)?;
    let holes = r.holes.iter().map(segs).collect::<Result<Vec<_>, _>>()?;
    scx_planar::Region::new(outer, holes, Document::default().resolution()).map_err(|e| err("profile", e))
}

/// The edges of `body` nearest each point, one per point, by scx's exact closest point
/// (`scx_bodyq::closest_to_point`): what "the edge nearest each point" is to the interface. The
/// engine has already refused a point where edges meet.
fn nearest_edges(body: &Brep, at: &[Vec3]) -> Result<Vec<EdgeId>, BackendError> {
    let all: Vec<EdgeId> = body.edges().map(|e| e.id()).collect();
    let mut out = Vec::with_capacity(at.len());
    for &q in at {
        let near = scx_bodyq::closest_to_point(body, &[], &all, p3(q), &mut Budget::unlimited(), &Stop::new()).map_err(|e| err("edge pick", e))?;
        match near.map(|n| n.member) {
            Some(scx_brep::Entity::Edge(e)) => {
                if !out.contains(&e) {
                    out.push(e);
                }
            }
            _ => return Err(BackendError::Invalid(format!("scx adapter: no edge near [{}, {}, {}]", q.x, q.y, q.z))),
        }
    }
    Ok(out)
}

/// The faces of `body` nearest each point, by scx's exact closest point.
fn nearest_faces(body: &Brep, at: &[Vec3]) -> Result<Vec<FaceId>, BackendError> {
    let all: Vec<FaceId> = body.faces().map(|f| f.id()).collect();
    let mut out = Vec::with_capacity(at.len());
    for &q in at {
        let near = scx_bodyq::closest_to_point(body, &all, &[], p3(q), &mut Budget::unlimited(), &Stop::new()).map_err(|e| err("face pick", e))?;
        match near.map(|n| n.member) {
            Some(scx_brep::Entity::Face(f)) => {
                if !out.contains(&f) {
                    out.push(f);
                }
            }
            _ => return Err(BackendError::Invalid(format!("scx adapter: no face near [{}, {}, {}]", q.x, q.y, q.z))),
        }
    }
    Ok(out)
}

fn mesh_at(body: &Brep, chord: f64) -> Result<scx_tess::Mesh, BackendError> {
    let res = Document::default().resolution();
    let chord = chord.max(res.zone().mm() * 4.0);
    let spec = scx_tess::TessSpec::new(mm(chord), res).map_err(|e| err("tessellate", e))?;
    scx_tess::tessellate(body, &spec, &mut Budget::unlimited(), &Stop::new()).map_err(|e| err("tessellate", e))
}

fn xyz(p: &Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn of(body: &dyn HeldBody) -> Result<&Brep, BackendError> {
    body.as_any().downcast_ref::<ScxBody>().map(|b| &b.body).ok_or_else(|| BackendError::Invalid("scx adapter: a body another kernel holds".into()))
}

fn fillet_turn(turn: FilletTurn) -> Result<(), BackendError> {
    match turn {
        // scx's blend meets rounds at a corner as its corner rules say; the mitre is what the
        // interface's default asks for, and Auto never refuses where a mitre is made.
        FilletTurn::Mitre | FilletTurn::Auto => Ok(()),
        FilletTurn::Swept => Err(unsupported("swept fillet turns at side edges")),
    }
}

fn blend(body: &Brep, edges: Vec<EdgeId>, size: scx_blend::Size, section: scx_surface::blend::Section) -> Made {
    let ask = scx_blend::BlendAsk { edges, size, section };
    with_cx(|cx| scx_blend::blend(body, std::slice::from_ref(&ask), cx)).map(|b| held(b.done.body)).map_err(|e| err("blend", e))
}

impl HeldKernel for ScxKernel {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }

    fn primitive(&self, p: &Primitive) -> Option<Made> {
        let made = match *p {
            Primitive::Box { a, b } => {
                let lo = Vec3::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z));
                let size = [mm((a.x - b.x).abs()), mm((a.y - b.y).abs()), mm((a.z - b.z).abs())];
                frame(lo, Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 0.0))
                    .and_then(|f| with_cx(|cx| scx_make::block(&f, size, cx)).map(|m| held(m.body)).map_err(|e| err("box", e)))
            }
            Primitive::Cylinder { base, axis, radius, height } => {
                let l = len3(axis);
                if !(l > 0.0 && l.is_finite()) {
                    return Some(Err(BackendError::Invalid("scx adapter: a cylinder with no axis".into())));
                }
                let z = Vec3::new(axis.x / l, axis.y / l, axis.z / l);
                frame(base, z, square_to(z)).and_then(|f| {
                    with_cx(|cx| scx_make::cylinder(&f, mm(radius), mm(height), cx)).map(|m| held(m.body)).map_err(|e| err("cylinder", e))
                })
            }
            Primitive::Sphere { center, radius } => frame(center, Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 0.0))
                .and_then(|f| with_cx(|cx| scx_make::sphere(&f, mm(radius), cx)).map(|m| held(m.body)).map_err(|e| err("sphere", e))),
            Primitive::Torus { center, major, minor } => frame(center, Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 0.0))
                .and_then(|f| with_cx(|cx| scx_make::torus(&f, mm(major), mm(minor), cx)).map(|m| held(m.body)).map_err(|e| err("torus", e))),
        };
        Some(made)
    }

    fn extrude(
        &self,
        plane: &Plane,
        regions: &[Region2],
        start: f64,
        end: f64,
        _sides: ExtrudeSides<'_>,
    ) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        // scx makes a side face per profile segment: `ExtrudeSides::Whole` (runs of one curve as
        // one wall) is a naming choice the router reads from history, which this adapter does not
        // give yet, so both come out as drawn.
        let made = (|| {
            let f = plane_frame(plane)?;
            regions
                .iter()
                .map(|r| {
                    let r = region(r, &|v| v)?;
                    with_cx(|cx| scx_make::extrude(&r, &f, scx_make::Span::new(mm(start), mm(end)), cx))
                        .map(|m| held(m.body))
                        .map_err(|e| err("extrude", e))
                })
                .collect()
        })();
        Some(made)
    }

    fn extrude_material(&self, plane: &Plane, regions: &[Region2], start: f64, end: f64) -> Option<Made> {
        match regions {
            [one] => Some(
                self.extrude(plane, std::slice::from_ref(one), start, end, ExtrudeSides::AsDrawn)?
                    .and_then(|mut v| v.pop().ok_or_else(|| BackendError::Failed("scx extrude made no body".into()))),
            ),
            _ => Some(Err(unsupported("the merged material of several regions"))),
        }
    }

    fn revolve(
        &self,
        plane: &Plane,
        regions: &[Region2],
        axis: Axis2,
        angle: f64,
        whole: bool,
        _sides: RevolveSides<'_>,
    ) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        let made = (|| {
            // scx turns a region about its frame's y axis: put the axis there, the sketch moved
            // rigidly so the axis's origin is the frame's and its direction the frame's y.
            let l = (axis.dir.x * axis.dir.x + axis.dir.y * axis.dir.y).sqrt();
            if !(l > 0.0 && l.is_finite() && angle.is_finite()) {
                return Err(BackendError::Invalid("scx adapter: a revolve axis with no direction".into()));
            }
            let d = Vec2::new(axis.dir.x / l, axis.dir.y / l);
            let xn = Vec2::new(d.y, -d.x);
            let o = axis.origin;
            let map = move |p: Vec2| {
                let (rx, ry) = (p.x - o.x, p.y - o.y);
                Vec2::new(rx * xn.x + ry * xn.y, rx * d.x + ry * d.y)
            };
            let at = |u: f64, v: f64| Vec3::new(plane.x.x * u + plane.y.x * v, plane.x.y * u + plane.y.y * v, plane.x.z * u + plane.y.z * v);
            let origin = {
                let w = at(o.x, o.y);
                Vec3::new(plane.origin.x + w.x, plane.origin.y + w.y, plane.origin.z + w.z)
            };
            let x3 = at(xn.x, xn.y);
            let y3 = at(d.x, d.y);
            let f = frame(origin, cross3(x3, y3), x3)?;
            let full = whole || (angle.abs() - std::f64::consts::TAU).abs() < 1e-12;
            let turn = if full {
                scx_make::Turn::Full
            } else if angle > 0.0 {
                scx_make::Turn::Partial { from: 0.0, to: angle }
            } else {
                scx_make::Turn::Partial { from: angle, to: 0.0 }
            };
            regions
                .iter()
                .map(|r| {
                    let r = region(r, &map)?;
                    with_cx(|cx| scx_make::revolve(&r, &f, turn, cx)).map(|m| held(m.body)).map_err(|e| err("revolve", e))
                })
                .collect()
        })();
        Some(made)
    }

    fn boolean(&self, a: &dyn HeldBody, b: &dyn HeldBody, op: BoolOp) -> Option<Result<Option<Arc<dyn HeldBody>>, BackendError>> {
        let made = (|| {
            let (a, b) = (of(a)?, of(b)?);
            let op = match op {
                BoolOp::Union => scx_boolean::BooleanOp::Union,
                BoolOp::Cut => scx_boolean::BooleanOp::Subtract,
                BoolOp::Intersect => scx_boolean::BooleanOp::Intersect,
            };
            let done = with_cx(|cx| scx_boolean::boolean(a, b, op, cx)).map_err(|e| err("boolean", e))?;
            let empty = done.body.faces().len() == 0;
            Ok((!empty).then(|| held(done.body)))
        })();
        Some(made)
    }

    fn fillet(&self, body: &dyn HeldBody, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Option<Made> {
        Some((|| {
            fillet_turn(turn)?;
            let b = of(body)?;
            let edges = nearest_edges(b, edges)?;
            blend(b, edges, scx_blend::Size::Radius(mm(radius)), scx_surface::blend::Section::Circle)
        })())
    }

    fn fillet_removing(
        &self,
        body: &dyn HeldBody,
        edges: &[Vec3],
        radius: f64,
        turn: FilletTurn,
    ) -> Option<Result<(Arc<dyn HeldBody>, Vec<Vec3>), BackendError>> {
        // scx rounds every pick or refuses: no pick is left out, so none come back.
        Some(self.fillet(body, edges, radius, turn)?.map(|b| (b, Vec::new())))
    }

    fn chamfer(&self, body: &dyn HeldBody, edges: &[Vec3], distance: f64) -> Option<Made> {
        Some((|| {
            let b = of(body)?;
            let edges = nearest_edges(b, edges)?;
            // An equal chamfer: `distance` back along both faces.
            let size = scx_blend::Size::Chamfer(scx_blend::Chamfer::Equal(mm(distance)));
            blend(b, edges, size, scx_surface::blend::Section::Chord)
        })())
    }

    fn shell(&self, body: &dyn HeldBody, open: &[Vec3], thickness: f64) -> Option<Made> {
        Some((|| {
            let b = of(body)?;
            let open = nearest_faces(b, open)?;
            with_cx(|cx| scx_offset::shell(b, &open, mm(thickness), scx_offset::Join::Extend, cx)).map(|d| held(d.body)).map_err(|e| err("shell", e))
        })())
    }

    fn thicken(&self, body: &dyn HeldBody, thickness: f64, symmetric: bool) -> Option<Made> {
        if symmetric {
            return Some(Err(unsupported("a thicken to both sides")));
        }
        Some((|| {
            let b = of(body)?;
            let how = if thickness >= 0.0 { scx_offset::Thicken::Out(mm(thickness)) } else { scx_offset::Thicken::In(mm(-thickness)) };
            with_cx(|cx| scx_offset::thicken(b, how, scx_offset::Join::Extend, cx)).map(|d| held(d.body)).map_err(|e| err("thicken", e))
        })())
    }

    fn offset_faces(&self, body: &dyn HeldBody, at: &[Vec3], distance: f64) -> Option<Made> {
        Some((|| {
            let b = of(body)?;
            let faces = nearest_faces(b, at)?;
            let asks: Vec<(FaceId, Length)> = faces.into_iter().map(|f| (f, mm(distance))).collect();
            with_cx(|cx| scx_offset::offset_faces(b, &asks, scx_offset::Join::Extend, cx)).map(|d| held(d.body)).map_err(|e| err("offset faces", e))
        })())
    }

    fn fillet_each(&self, body: &dyn HeldBody, edges: &[Vec3], radii: &[f64], turn: FilletTurn) -> Option<Made> {
        Some((|| {
            fillet_turn(turn)?;
            if edges.len() != radii.len() {
                return Err(BackendError::Invalid("scx adapter: one radius per edge".into()));
            }
            let b = of(body)?;
            let found = nearest_edges(b, edges)?;
            if found.len() != edges.len() {
                return Err(BackendError::Invalid("scx adapter: two picks name one edge".into()));
            }
            // One ask per edge, each at its own radius, blended together.
            let asks: Vec<scx_blend::BlendAsk> = found
                .into_iter()
                .zip(radii)
                .map(|(e, &r)| scx_blend::BlendAsk {
                    edges: vec![e],
                    size: scx_blend::Size::Radius(mm(r)),
                    section: scx_surface::blend::Section::Circle,
                })
                .collect();
            with_cx(|cx| scx_blend::blend(b, &asks, cx)).map(|d| held(d.done.body)).map_err(|e| err("blend", e))
        })())
    }

    // What follows scx has crates for, or not, but this adapter does not map yet: each refused by
    // name, so the router runs it on solidcore and counts that fallback (never silently).

    fn fillet_setback(&self, _: &dyn HeldBody, _: &[Vec3], _: f64, _: &[(Vec3, f64)]) -> Option<Made> {
        Some(Err(unsupported("fillet setbacks (scx_blend::setbacks exists; not mapped yet)")))
    }

    fn chamfer_sides(&self, _: &dyn HeldBody, _: &[Vec3], _: f64, _: solidcraft_kernel_api::ChamferSide, _: bool) -> Option<Made> {
        Some(Err(unsupported("unequal chamfers (scx_blend::Chamfer::Distances needs the first face; not mapped yet)")))
    }

    fn chamfer_carrying_face(&self, _: &dyn HeldBody, _: &[Vec3], _: f64) -> Option<Made> {
        Some(Err(unsupported("a chamfer carrying a face on")))
    }

    fn chamfer_sides_carrying_face(&self, _: &dyn HeldBody, _: &[Vec3], _: f64, _: solidcraft_kernel_api::ChamferSide, _: bool) -> Option<Made> {
        Some(Err(unsupported("an unequal chamfer carrying a face on")))
    }

    fn transform_face(&self, _: &dyn HeldBody, _: Vec3, _: Vec3, _: Vec3, _: Vec3, _: f64) -> Option<Made> {
        Some(Err(unsupported("moving one face (scx-local; not mapped yet)")))
    }

    fn draft(&self, _: &dyn HeldBody, _: &[Vec3], _: &Plane, _: Vec3, _: f64) -> Option<Made> {
        Some(Err(unsupported("draft (scx-local; not mapped yet)")))
    }

    fn extrude_tapered(&self, _: &Plane, _: &Region2, _: &solidcraft_kernel_api::Taper) -> Option<Made> {
        Some(Err(unsupported("tapered extrude (scx-taper; not mapped yet)")))
    }

    fn sweep(&self, _: &Plane, _: &Region2, _: &[solidcraft_kernel_api::PathSpan], _: &solidcraft_kernel_api::SweepOptions) -> Option<Made> {
        Some(Err(unsupported("sweep along a path (scx_make::sweep; path spans not mapped yet)")))
    }

    fn sweep_helix(&self, _: &Plane, _: &Region2, _: &solidcraft_kernel_api::Helix<'_>) -> Option<Made> {
        Some(Err(unsupported("sweep along a helix (scx-paths; not mapped yet)")))
    }

    fn loft(&self, _: &[(Plane, solidcraft_kernel_api::Loop2)], _: &[Vec<Vec3>], _: solidcraft_kernel_api::RailFit) -> Option<Made> {
        Some(Err(unsupported("loft (scx_make::loft; sections not mapped yet)")))
    }

    fn loft_regions(&self, _: &[(Plane, Region2)]) -> Option<Made> {
        Some(Err(unsupported("loft of regions with holes")))
    }

    fn loft_to_point(
        &self,
        _: &Plane,
        _: &solidcraft_kernel_api::Loop2,
        _: Vec3,
        _: &[Vec<Vec3>],
        _: solidcraft_kernel_api::RailFit,
    ) -> Option<Made> {
        Some(Err(unsupported("loft to a point")))
    }

    fn loft_to_point_tangent(&self, _: &Plane, _: &solidcraft_kernel_api::Loop2, _: Vec3) -> Option<Made> {
        Some(Err(unsupported("loft to a point closing in a dome")))
    }

    fn split_faces(&self, _: &dyn HeldBody, _: &[u64], _: &solidcraft_kernel_api::HeldSplitTool<'_>) -> Option<Made> {
        Some(Err(unsupported("split faces (scx-boolean imprint; not mapped yet)")))
    }

    fn split_body(&self, _: &dyn HeldBody, _: &solidcraft_kernel_api::HeldSplitTool<'_>) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        Some(Err(unsupported("split a body (scx-boolean split; not mapped yet)")))
    }

    fn split_body_by_faces(&self, _: &dyn HeldBody, _: &dyn HeldBody, _: u64, _: &[u64]) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        Some(Err(unsupported("split a body by sheet faces")))
    }

    fn split_body_by_sheet_where_it_cuts(
        &self,
        _: &dyn HeldBody,
        _: &dyn HeldBody,
        _: u64,
    ) -> Option<Result<Option<Vec<Arc<dyn HeldBody>>>, BackendError>> {
        Some(Err(unsupported("split a body by a sheet")))
    }

    fn trim_keep(&self, _: &dyn HeldBody, _: &solidcraft_kernel_api::HeldSplitTool<'_>, _: solidcraft_kernel_api::TrimKeep<'_>) -> Option<Made> {
        Some(Err(unsupported("trim a sheet")))
    }

    fn restore(&self, stored: &StoredBody) -> Option<Made> {
        if stored.version != VERSION {
            return None;
        }
        Some(
            scx_record::decode(&stored.bytes, &Document::default(), scx_record::Limits::DEFAULT)
                .map(held)
                .map_err(|e| BackendError::Exchange(format!("scx record: {e}"))),
        )
    }
}

// ---- The exchange: an scx body as an exact body, for the router to assemble into the record. ----

use solidcraft_kernel_api::record::brep::{Curve as RCurve, Frame as RFrame, Surface as RSurface};
use solidcraft_kernel_api::{ExactBody, ExactBound, ExactEdge, ExactExported, ExactFace, ExactKind, ExactUse};

fn a3(v: SVec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn norm(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

fn unit(a: [f64; 3]) -> Result<[f64; 3], BackendError> {
    let l = norm(a);
    if l > 0.0 && l.is_finite() { Ok(scale(a, 1.0 / l)) } else { Err(BackendError::Exchange("scx exchange: a zero direction".into())) }
}

fn exchange(why: impl Into<String>) -> BackendError {
    BackendError::Exchange(format!("scx exchange: {}", why.into()))
}

/// A NURBS curve as the record's spline: its knots as they are, its points homogeneous where it
/// is rational.
fn spline_curve(n: &scx_nurbs::NurbsCurve<3>) -> RCurve {
    let knots = n.knots().to_vec();
    match n.weights() {
        Some(w) => RCurve::RationalSpline { knots, homogeneous: n.points().iter().zip(w).map(|(p, &w)| [p[0] * w, p[1] * w, p[2] * w, w]).collect() },
        None => RCurve::Spline { knots, points: n.points().to_vec() },
    }
}

/// An edge's curve as the record's, with its interval in that curve's parameter. Lines and
/// conics are read from their points (so the record's parameter runs as scx's does), NURBS
/// curves taken whole.
fn curve_of(curve: &scx_curve::Curve, t0: f64, t1: f64) -> Result<(RCurve, Option<[f64; 2]>), BackendError> {
    let at = |t: f64| xyz(&curve.point(t));
    Ok(match curve {
        scx_curve::Curve::Line(_) => (RCurve::Line { start: at(t0), end: at(t1) }, Some([0.0, 1.0])),
        scx_curve::Curve::Circle(_) | scx_curve::Curve::Ellipse(_) => {
            // scx's conics run by their angle: the centre halves a diameter, and the points at
            // 0 and a quarter turn are the record's axes, so its parameter is scx's.
            let c = scale(add(at(0.0), at(std::f64::consts::PI)), 0.5);
            let (x, y) = (sub(at(0.0), c), sub(at(std::f64::consts::FRAC_PI_2), c));
            let frame = RFrame { origin: c, x_axis: unit(x)?, y_axis: unit(y)? };
            let made = if matches!(curve, scx_curve::Curve::Circle(_)) {
                RCurve::Circle { frame, radius: norm(x) }
            } else {
                RCurve::Ellipse { frame, radii: [norm(x), norm(y)] }
            };
            (made, Some([t0, t1]))
        }
        scx_curve::Curve::Nurbs(n) => (spline_curve(n), Some([t0, t1])),
        _ => return Err(exchange("a parabola or hyperbola edge (no record form taken yet)")),
    })
}

/// A NURBS surface as the record's spline, `points[i][j]` with `i` along u.
fn spline_surface(n: &scx_nurbs_surface::NurbsSurface<3>) -> Result<RSurface, BackendError> {
    use scx_nurbs_surface::ParamAxis;
    let (uk, vk) = (n.knots(ParamAxis::U).to_vec(), n.knots(ParamAxis::V).to_vec());
    let (nu, nv) = (uk.len() - n.degree(ParamAxis::U) - 1, vk.len() - n.degree(ParamAxis::V) - 1);
    let net = n.points();
    let w = n.weights();
    // scx's net is `P[i][j]` with row `i` along v; take it by (u, v) whichever way it is laid out.
    let get = |iu: usize, iv: usize| -> Option<([f64; 3], f64)> {
        let (r, c) = if net.nrows() == nv && net.ncols() == nu { (iv, iu) } else { (iu, iv) };
        let p = *net.get(r, c)?;
        let wt = match w {
            Some(w) => *w.get(r, c)?,
            None => 1.0,
        };
        Some((p, wt))
    };
    if !((net.nrows() == nu && net.ncols() == nv) || (net.nrows() == nv && net.ncols() == nu)) {
        return Err(exchange("a NURBS net whose size does not match its knots"));
    }
    let rational = w.is_some();
    let mut points = Vec::with_capacity(nu);
    let mut homogeneous = Vec::with_capacity(nu);
    for iu in 0..nu {
        let mut row = Vec::with_capacity(nv);
        let mut hrow = Vec::with_capacity(nv);
        for iv in 0..nv {
            let (p, wt) = get(iu, iv).ok_or_else(|| exchange("a NURBS net index"))?;
            row.push(p);
            hrow.push([p[0] * wt, p[1] * wt, p[2] * wt, wt]);
        }
        points.push(row);
        homogeneous.push(hrow);
    }
    Ok(if rational {
        RSurface::RationalSpline { u_knots: uk, v_knots: vk, homogeneous }
    } else {
        RSurface::Spline { u_knots: uk, v_knots: vk, points }
    })
}

/// A face's surface as the record's, and the record surface's natural normal at `p` (a point
/// of the face): analytic surfaces are read from their points, so their record frames are
/// right-handed whatever scx's sense; a NURBS surface keeps scx's (u, v), and so its normal.
/// The record surface's natural normal at a point of the face, given scx's normal there.
type RecordNormal = Box<dyn Fn([f64; 3], [f64; 3]) -> [f64; 3]>;

fn surface_of(face: scx_brep::Face<'_>) -> Result<(RSurface, RecordNormal), BackendError> {
    use scx_surface::Surface as S;
    let s = face.surface();
    let pt = |u: f64, v: f64| xyz(&s.point(Point2::new(u, v)));
    let same = |_: [f64; 3], n_scx: [f64; 3]| n_scx;
    Ok(match s {
        S::Plane(p) => {
            let f = p.frame();
            let (x, y) = (a3(f.x().as_vec()), a3(f.y().as_vec()));
            let n = cross(x, y);
            (RSurface::Plane { origin: xyz(&f.origin()), u_axis: x, v_axis: y }, Box::new(move |_, _| n))
        }
        S::Cylinder(_) | S::Cone(_) => {
            use std::f64::consts::PI;
            let o0 = scale(add(pt(0.0, 0.0), pt(PI, 0.0)), 0.5);
            let o1 = scale(add(pt(0.0, 1.0), pt(PI, 1.0)), 0.5);
            let x = sub(pt(0.0, 0.0), o0);
            let (r0, r1) = (norm(x), norm(sub(pt(0.0, 1.0), o1)));
            let axis = sub(o1, o0);
            let (z, dz) = (unit(axis)?, norm(axis));
            let x = unit(sub(x, scale(z, dot(x, z))))?;
            let frame = RFrame { origin: o0, x_axis: x, y_axis: cross(z, x) };
            let surface = if matches!(s, S::Cylinder(_)) {
                RSurface::Cylinder { frame, radius: r0 }
            } else {
                RSurface::Cone { frame, radius_at_origin: r0, half_angle: ((r1 - r0) / dz).atan() }
            };
            // Outward from the axis: the record's natural normal on every cylinder and cone.
            (
                surface,
                Box::new(move |p, _| {
                    let q = sub(p, o0);
                    sub(q, scale(z, dot(q, z)))
                }),
            )
        }
        S::Sphere(sp) => {
            let f = sp.frame();
            let c = xyz(&f.origin());
            let frame = RFrame { origin: c, x_axis: a3(f.x().as_vec()), y_axis: a3(f.y().as_vec()) };
            (RSurface::Sphere { frame, radius: sp.radius().mm() }, Box::new(move |p, _| sub(p, c)))
        }
        S::Torus(t) => {
            let f = t.frame();
            let c = xyz(&f.origin());
            let z = a3(f.z().as_vec());
            let major = t.major().mm();
            let frame = RFrame { origin: c, x_axis: a3(f.x().as_vec()), y_axis: a3(f.y().as_vec()) };
            (
                RSurface::Torus { frame, major_radius: major, minor_radius: t.minor().mm(), tube_start: 0.0 },
                Box::new(move |p, _| {
                    let q = sub(p, c);
                    let flat = sub(q, scale(z, dot(q, z)));
                    let l = norm(flat);
                    let ring = if l > 0.0 { add(c, scale(flat, major / l)) } else { c };
                    sub(p, ring)
                }),
            )
        }
        S::Nurbs(n) => (spline_surface(n)?, Box::new(same)),
        _ => {
            // A procedural face (a blend held by its definition): its NURBS form over the face.
            let over = face.uv_box().ok_or_else(|| exchange("a procedural face with no uv box"))?;
            let n = s.to_nurbs(&over).map_err(|e| exchange(format!("a procedural face's NURBS form: {e}")))?;
            (spline_surface(&n)?, Box::new(same))
        }
    })
}

/// `body` as an exact body: every vertex, every edge on its curve, every face on its surface
/// with its loops, the solid's shells. Ids are scx's indices.
fn exact_of(body: &Brep) -> Result<ExactBody, BackendError> {
    use std::collections::HashMap;
    let tolerance = body.resolution().zone().mm();
    let mut vix: HashMap<usize, u32> = HashMap::new();
    let mut vertices = Vec::new();
    for v in body.vertices() {
        vix.insert(v.id().index(), vertices.len() as u32);
        vertices.push(xyz(&v.point()));
    }
    let vi = |id: scx_brep::VertexId| vix.get(&id.index()).copied().ok_or_else(|| exchange("an edge's vertex is not the body's"));
    // Per scx edge: its index in the exact body and whether it runs against scx's sense.
    let mut eix: HashMap<usize, (u32, bool)> = HashMap::new();
    let mut edges = Vec::new();
    for e in body.edges() {
        let scx_brep::EdgeShape::Curve { curve, interval } = e.shape() else { continue };
        let (t0, t1) = (interval.min(), interval.max());
        let [a, b] = e.ends();
        let (va, vb) = (vi(a)?, vi(b)?);
        // The record's edge starts at its interval's min: where scx's runs the other way, the
        // ends swap and every use's sense with them.
        let p0 = xyz(&curve.point(t0));
        let pa = vertices.get(va as usize).copied().unwrap_or(p0);
        let pb = vertices.get(vb as usize).copied().unwrap_or(p0);
        let flipped = va != vb && norm(sub(p0, pb)) < norm(sub(p0, pa));
        let (c, iv) = curve_of(curve, t0, t1)?;
        eix.insert(e.id().index(), (edges.len() as u32, flipped));
        edges.push(ExactEdge { id: e.id().index() as u64, curve: c, interval: iv, vertices: if flipped { [vb, va] } else { [va, vb] } });
    }
    // Which side of each face the material is on, from the solid regions' shells.
    let mut material_front: HashMap<usize, bool> = HashMap::new();
    let mut shells_out: Vec<Vec<u32>> = Vec::new();
    let mut solids = 0usize;
    let mut fix: HashMap<usize, u32> = HashMap::new();
    for (i, f) in body.faces().enumerate() {
        fix.insert(f.id().index(), i as u32);
    }
    for r in body.regions().filter(|r| r.is_solid()) {
        solids += 1;
        if r.shells().count() > 1 {
            return Err(exchange("a solid with cavities (several shells to one region)"));
        }
        for s in r.shells() {
            let mut list = Vec::new();
            for (f, side) in s.faces() {
                material_front.insert(f.id().index(), side == scx_brep::FaceSide::Front);
                if let Some(&k) = fix.get(&f.id().index()) {
                    list.push(k);
                }
            }
            shells_out.push(list);
        }
    }
    if solids == 0 {
        for s in body.outside().shells() {
            shells_out.push(s.faces().filter_map(|(f, _)| fix.get(&f.id().index()).copied()).collect());
        }
    }
    let mut faces = Vec::new();
    for f in body.faces() {
        let (surface, rec_normal) = surface_of(f)?;
        let uv = f
            .uv_box()
            .map(|b| Point2::new((b.min().x + b.max().x) / 2.0, (b.min().y + b.max().y) / 2.0))
            .ok_or_else(|| exchange("a face with no uv box"))?;
        let s = f.surface();
        let p = xyz(&s.point(uv));
        let n_scx = s
            .normal(uv, [scx_nurbs::Approach::Above; 2])
            .map(|n| a3(n.as_vec()))
            .ok_or_else(|| exchange("a face whose normal is not defined at its middle"))?;
        // The record surface's normal against scx's: loops scx runs about its own normal run
        // the other way about a record normal that is opposite.
        let same = dot(rec_normal(p, n_scx), n_scx) > 0.0;
        let outward_is_scx_normal = !material_front.get(&f.id().index()).copied().unwrap_or(false);
        let forward = same == outward_is_scx_normal;
        let mut bounds = Vec::new();
        for l in f.loops() {
            let mut uses = Vec::new();
            let mut lone = None;
            for u in l.uses() {
                let e = u.edge();
                match eix.get(&e.id().index()) {
                    Some(&(k, flipped)) => uses.push(ExactUse { edge: k, forward: (u.sense() == Sense::Forward) != flipped, pcurve: None }),
                    None => lone = Some(vi(e.ends()[0])?),
                }
            }
            if uses.is_empty() {
                if let Some(vertex) = lone {
                    bounds.push(ExactBound::Vertex { vertex });
                }
                continue;
            }
            if !same {
                uses.reverse();
                for u in &mut uses {
                    u.forward = !u.forward;
                }
            }
            bounds.push(ExactBound::Edges { uses });
        }
        faces.push(ExactFace { id: f.id().index() as u64, surface, forward, bounds, outer: None });
    }
    let kind = if solids == 1 { ExactKind::Solid } else { ExactKind::Shells };
    Ok(ExactBody { tolerance, vertices, edges, faces, shells: shells_out, kind })
}

impl HeldBody for ScxBody {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }

    fn export(&self) -> Result<Exported, BackendError> {
        // The router reads the exact body (`export_exact`) and never asks this.
        Err(unsupported("an scx body crosses as an exact body, not as a record"))
    }

    fn export_exact(&self) -> Option<Result<ExactExported, BackendError>> {
        Some(exact_of(&self.body).map(|body| ExactExported { body, history: None }))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn bounds(&self) -> Option<[[f64; 3]; 2]> {
        let b = self.body.bounding_box()?;
        Some([xyz(&b.min()), xyz(&b.max())])
    }

    fn tolerance(&self) -> Option<f64> {
        Some(self.body.resolution().zone().mm())
    }

    fn counts(&self) -> Option<(usize, usize)> {
        Some((self.body.faces().len(), self.body.edges().len()))
    }

    fn is_sheet(&self) -> Option<bool> {
        Some(self.body.edges().any(|e| e.fins().len() == 1))
    }

    fn topology(&self) -> Option<Result<solidcraft_kernel_api::HeldTopology, BackendError>> {
        let b = &self.body;
        let id = |i: usize| i as u64;
        let mut regions = vec![HeldRegion::default()];
        for r in b.regions() {
            let shells: Vec<HeldShell> = r
                .shells()
                .map(|s| HeldShell::Faces {
                    faces: s.faces().map(|(f, side)| (id(f.id().index()), side == scx_brep::FaceSide::Front)).collect(),
                    wires: s.wires().map(|e| id(e.id().index())).collect(),
                })
                .collect();
            if r.is_outside() {
                if let Some(first) = regions.first_mut() {
                    first.shells.extend(shells);
                }
            } else {
                regions.push(HeldRegion { shells, void: !r.is_solid() });
            }
        }
        let faces = b
            .faces()
            .map(|f| HeldFace {
                id: id(f.id().index()),
                loops: f
                    .loops()
                    .map(|l| HeldLoop::Edges(l.uses().map(|u| (id(u.edge().id().index()), u.sense() == Sense::Forward)).collect()))
                    .collect(),
            })
            .collect();
        let edges = b.edges().map(|e| HeldEdge { id: id(e.id().index()), vertices: e.ends().map(|v| id(v.index())) }).collect();
        Some(Ok(HeldTopology { regions, faces, edges }))
    }

    fn tessellate(&self, chord: f64, _angle: Option<f64>) -> Option<Result<HeldMesh, BackendError>> {
        Some((|| {
            let m = mesh_at(&self.body, chord)?;
            let mut out = HeldMesh::default();
            // Each triangle's corners carry their own face's normal, so corners are not shared.
            for (t, (ns, f)) in m.triangles.iter().zip(m.normals.iter().zip(&m.face_of)) {
                let base = out.positions.len() as u32;
                for (k, &i) in t.iter().enumerate() {
                    let p = m.positions.get(i as usize).ok_or_else(|| BackendError::Failed("scx mesh index".into()))?;
                    out.positions.push(xyz(p));
                    let n = ns[k];
                    out.normals.push([n.x, n.y, n.z]);
                }
                out.triangles.push([base, base + 1, base + 2]);
                out.tri_face.push(f.index() as u64);
            }
            for e in &m.edges {
                let pts = e.points.iter().filter_map(|&i| m.positions.get(i as usize).map(xyz)).collect();
                out.edges.push(pts);
                let faces = self.body.edge(e.edge).map(|x| x.fins().map(|fin| fin.face.index() as u64).collect()).unwrap_or_default();
                out.edge_faces.push(faces);
                out.edge_ids.push(e.edge.index() as u64);
            }
            Ok(out)
        })())
    }

    fn mass(&self) -> Option<Result<HeldMass, BackendError>> {
        Some((|| {
            let acc = scx_mass::RelAccuracy::new(1e-9).map_err(|e| BackendError::Invalid(format!("scx mass: {e}")))?;
            let m = scx_mass::mass(&self.body, &scx_mass::MassSpec::new(acc), &mut Scratch::new(), &mut Budget::unlimited(), &Stop::new())
                .map_err(|e| err("mass", e))?;
            let c = if m.volume.abs() > 0.0 {
                [m.about.x + m.first.x / m.volume, m.about.y + m.first.y / m.volume, m.about.z + m.first.z / m.volume]
            } else if m.area > 0.0 {
                [m.about.x + m.area_first.x / m.area, m.about.y + m.area_first.y / m.area, m.about.z + m.area_first.z / m.area]
            } else {
                xyz(&m.about)
            };
            Ok(HeldMass { volume: m.volume, area: m.area, centroid: c })
        })())
    }

    fn check(&self, _faces: Option<&[u64]>, _rigor: solidcraft_kernel_api::Rigor) -> Option<Result<Validity, BackendError>> {
        Some(with_cx(|cx| scx_check::check(&self.body, cx, scx_check::Scope::default())).map_err(|e| err("check", e)).map(|f| {
            if f.is_clean() {
                Validity::Valid
            } else {
                Validity::Invalid(format!("scx check: {} defect(s), {} undecided; first: {:?}", f.list.len(), f.undecided.len(), f.list.first()))
            }
        }))
    }

    fn store(&self) -> Option<Result<StoredBody, BackendError>> {
        Some(
            scx_record::encode(&self.body)
                .map(|bytes| StoredBody { version: VERSION.into(), bytes })
                .map_err(|e| BackendError::Exchange(format!("scx record: {e}"))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    #[test]
    fn a_box_is_held_by_scx_and_measured_there() {
        let k = ScxKernel;
        let Some(Ok(b)) = k.primitive(&Primitive::Box { a: v(0.0, 0.0, 0.0), b: v(10.0, 20.0, 30.0) }) else { panic!("box") };
        assert_eq!(b.backend().0, NAME);
        assert_eq!(b.counts(), Some((6, 12)));
        let Some(Ok(m)) = b.mass() else { panic!("mass") };
        assert!((m.volume - 6000.0).abs() < 1e-6, "{}", m.volume);
        assert!((m.area - 2200.0).abs() < 1e-6, "{}", m.area);
        assert_eq!(b.check(None, solidcraft_kernel_api::Rigor::Certified), Some(Ok(Validity::Valid)));
    }

    #[test]
    fn a_box_edge_rounds_at_its_radius() {
        let k = ScxKernel;
        let Some(Ok(b)) = k.primitive(&Primitive::Box { a: v(0.0, 0.0, 0.0), b: v(10.0, 10.0, 10.0) }) else { panic!("box") };
        let Some(Ok(r)) = k.fillet(&*b, &[v(5.0, 0.0, 10.0)], 2.0, FilletTurn::Mitre) else { panic!("fillet") };
        let Some(Ok(m)) = r.mass() else { panic!("mass") };
        // The round takes (1 - π/4) r² off along the 10 mm edge.
        let want = 1000.0 - (1.0 - std::f64::consts::FRAC_PI_4) * 4.0 * 10.0;
        assert!((m.volume - want).abs() < 1e-6, "{} vs {want}", m.volume);
        assert_eq!(r.counts().map(|c| c.0), Some(7));
    }

    #[test]
    fn a_square_extrudes_and_cuts_a_box() {
        let k = ScxKernel;
        let plane = Plane { origin: v(0.0, 0.0, 0.0), x: v(1.0, 0.0, 0.0), y: v(0.0, 1.0, 0.0) };
        let sq = |a: f64, b: f64| solidcraft_kernel_api::Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(a, a), b: Vec2::new(b, a) },
                Seg2::Line { a: Vec2::new(b, a), b: Vec2::new(b, b) },
                Seg2::Line { a: Vec2::new(b, b), b: Vec2::new(a, b) },
                Seg2::Line { a: Vec2::new(a, b), b: Vec2::new(a, a) },
            ],
        };
        let r = Region2 { outer: sq(0.0, 10.0), holes: vec![] };
        let Some(Ok(mut bodies)) = k.extrude(&plane, &[r], 0.0, 5.0, ExtrudeSides::AsDrawn) else { panic!("extrude") };
        let Some(slab) = bodies.pop() else { panic!("no body") };
        let Some(Ok(tool)) = k.primitive(&Primitive::Box { a: v(2.0, 2.0, -1.0), b: v(4.0, 4.0, 6.0) }) else { panic!("box") };
        let Some(Ok(Some(cut))) = k.boolean(&*slab, &*tool, BoolOp::Cut) else { panic!("cut") };
        let Some(Ok(m)) = cut.mass() else { panic!("mass") };
        assert!((m.volume - (500.0 - 20.0)).abs() < 1e-6, "{}", m.volume);
    }

    /// A box crosses with every face facing out of the material and its loop running
    /// counter-clockwise about its surface's natural normal, as the record wants.
    #[test]
    fn a_box_crosses_as_an_exact_body_facing_out() {
        let Some(Ok(b)) = ScxKernel.primitive(&Primitive::Box { a: v(0.0, 0.0, 0.0), b: v(10.0, 20.0, 30.0) }) else { panic!("box") };
        let Some(Ok(x)) = b.export_exact() else { panic!("exact") };
        let e = x.body;
        assert_eq!((e.vertices.len(), e.edges.len(), e.faces.len(), e.shells.len()), (8, 12, 6, 1));
        assert_eq!(e.kind, ExactKind::Solid);
        let centre = [5.0, 10.0, 15.0];
        for f in &e.faces {
            let RSurface::Plane { origin, u_axis, v_axis } = &f.surface else { panic!("a box face is a plane") };
            let natural = cross(*u_axis, *v_axis);
            let out = if f.forward { natural } else { scale(natural, -1.0) };
            assert!(dot(sub(*origin, centre), out) > 0.0, "a face faces into the box");
            let [ExactBound::Edges { uses }] = f.bounds.as_slice() else { panic!("one loop of edges") };
            let corners: Vec<[f64; 3]> = uses
                .iter()
                .map(|u| {
                    let ed = &e.edges[u.edge as usize];
                    e.vertices[ed.vertices[if u.forward { 0 } else { 1 }] as usize]
                })
                .collect();
            let mut newell = [0.0; 3];
            for (i, a) in corners.iter().enumerate() {
                let b = corners[(i + 1) % corners.len()];
                newell = add(newell, cross(*a, b));
            }
            assert!(dot(newell, natural) > 0.0, "the loop runs clockwise about the natural normal");
        }
    }

    #[test]
    fn a_body_of_another_kernel_is_refused_not_guessed() {
        #[derive(Debug)]
        struct Other;
        impl HeldBody for Other {
            fn backend(&self) -> BackendId {
                BackendId("other")
            }
            fn export(&self) -> Result<Exported, BackendError> {
                Err(BackendError::Unsupported("none".into()))
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
        }
        assert!(matches!(ScxKernel.fillet(&Other, &[v(0.0, 0.0, 0.0)], 1.0, FilletTurn::Mitre), Some(Err(BackendError::Invalid(_)))));
    }
}
