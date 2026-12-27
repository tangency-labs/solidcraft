//! Constant rounds and chamfers along a tangent chain round a plane cap, in closed form: the
//! chain's links
//! are lines and arcs on the cap's plane, each between the cap and a face square to it (a plane
//! along a line; along an arc, the cylinder about the arc's axis through it, or a net that is
//! that cylinder), each meeting the next tangentially, the chain closed or each end on a plane.
//! A chamfer's section is the line between its two feet, one distance back on the cap and one
//! down the side, the same at every link: a plane along a line, a cone about an arc's axis.
//! The round along a line is a cylinder, along an arc a torus about the arc's axis; at each
//! vertex both share the section, the quarter circle between the contact on the cap and the one
//! down the side, so the chain's rounds meet smoothly with no corner to fill. Two links that
//! are pieces of one line or one arc are not such a chain: their rounds are one. An open end on a
//! plane square to the chain ends on that section; a line's end on a plane at another angle
//! ends on the ellipse the plane cuts from its cylinder. solidcore-ops' rounds (its
//! `blend::exact_round::chain`) put these together into the body's record.
//!
//! Not upstream (fillet speed: the easy cases the fillet sessions trace, built directly). A
//! convex chain only: the round takes material away. Every arc is a rational quadratic (Piegl &
//! Tiller, *The NURBS Book*, §7.3), a torus's net the section turned about the axis (§8.5).
//! [`clear_of_the_rest`] keeps the rest of the body out of the rounds' reach.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::{add, at_most, cross, dot, exceeds, norm, scale, sub, unit, V3};
use crate::eval::{Curve, Frame, Surface, SurfaceEval};
use crate::math::{det, Vec3};
use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};

/// How far from square, as one less the cosine, a side face or an arc's axis may be.
const SQUARE: f64 = 1e-12;

/// One link of a chain: an edge in the chain's direction and the face beside the cap.
#[derive(Clone, Copy)]
pub struct ChainLink<'a> {
    /// The chain's vertices at the link's start and end.
    pub from: V3,
    /// See `from`.
    pub to: V3,
    /// The edge's curve, a line or a circle, and its NURBS form where it has one.
    pub curve: &'a Curve,
    /// See `curve`.
    pub form: Option<&'a Curve>,
    /// The face beside the cap: its surface, the net it is held as (where it is one), and
    /// whether its outward normal is the surface's natural one.
    pub side: &'a Surface,
    /// See `side`.
    pub side_net: Option<&'a Surface>,
    /// See `side`.
    pub side_outward: bool,
    /// The cap's loop runs along the chain on this link.
    pub cap_along: bool,
}

/// An open end of a chain: the plane it ends on, and the far end of the side face's edge on
/// that plane (which runs down from the chain's end).
#[derive(Clone, Copy)]
pub struct ChainEnd<'a> {
    /// The plane.
    pub plane: &'a Surface,
    /// The far end.
    pub down_to: V3,
}

/// What a chain is blended with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChainSize {
    /// A round of this radius.
    Round(f64),
    /// A chamfer of these sizes, the first along the cap or down the side.
    Chamfer {
        /// The sizes.
        size: ChamferSize,
        /// The first is along the cap.
        on_cap: bool,
    },
}

/// The angle between the cap and every side.
pub const WEDGE: f64 = std::f64::consts::FRAC_PI_2;

impl ChainSize {
    /// How far from the chain the contacts are on the cap and down the side; `None` for a size
    /// that is none at a square edge.
    #[must_use]
    pub fn setbacks(self) -> Option<[f64; 2]> {
        let back = match self {
            ChainSize::Round(r) => [r; 2],
            ChainSize::Chamfer { size, on_cap } => {
                let [a, b] = ChamferDefinition::new(size, WEDGE).ok()?.setbacks();
                if on_cap {
                    [a, b]
                } else {
                    [b, a]
                }
            }
        };
        back.iter()
            .all(|s| *s > 0.0 && s.is_finite())
            .then_some(back)
    }
}

/// A chain to blend.
pub struct Chain<'a> {
    /// The cap: a plane, and whether its outward normal is its natural one.
    pub cap: &'a Surface,
    /// See `cap`.
    pub cap_outward: bool,
    /// The links in order.
    pub links: Vec<ChainLink<'a>>,
    /// Whether the chain closes on itself (the last link ends where the first starts).
    pub closed: bool,
    /// At each vertex between two links (the k-th the start of link k, from 1 on an open
    /// chain), the far end of the seam running down from it between the two side faces.
    pub seams: Vec<V3>,
    /// An open chain's ends at its first link's start and its last link's end.
    pub ends: Option<[ChainEnd<'a>; 2]>,
    /// What it is blended with.
    pub size: ChainSize,
    /// The body's tolerance.
    pub tolerance: f64,
}

/// A chain vertex's section: its contact on the cap (`a`), down the side (`b`), and the arc
/// between them (a circle, or at a slanted end an ellipse) with its rational quadratic from `a`
/// to `b` over [0, 1]; a chamfer's is the line from `a` to `b`.
#[derive(Clone, Debug)]
pub struct ChainSection {
    /// The contact on the cap.
    pub a: V3,
    /// The contact down the side.
    pub b: V3,
    /// The section's curve.
    pub curve: Curve,
    /// An arc's rational quadratic.
    pub form: Option<Curve>,
}

/// A link's round: its contact curve on the cap and down the side (each with its NURBS form
/// where it is an arc, each over [0, 1] from the link's start), its face's label and net (u
/// across from the cap's contact to the side's, v along the chain over [0, 1]), and what its
/// definition is read with.
#[derive(Clone, Debug)]
pub struct ChainFace {
    /// The contact on the cap.
    pub cap_contact: (Curve, Option<Curve>),
    /// The contact down the side.
    pub side_contact: (Curve, Option<Curve>),
    /// A cylinder along a line, a torus along an arc; a chamfer's plane or cone.
    pub label: Surface,
    /// The net the face is held as: u across from the cap's contact to the side's, v along
    /// the link over [0, 1] (a torus's net its section turned about the arc's axis); `None` for
    /// a chamfer's plane, whose own (u, v) run the same ways.
    pub net: Option<Surface>,
    /// The face's box in its (u, v).
    pub domain: [[f64; 2]; 2],
    /// The round runs along an arc (a torus).
    pub arc: bool,
    /// The section's centre at the link's start, a point of the round's spine (a chamfer's:
    /// where the faces' normals at its feet meet).
    pub centre: V3,
    /// The net's natural normal, du x dv, points out of the material.
    pub forward: bool,
    /// The face's u at the contact on the cap and at the one down the side.
    pub u_span: [f64; 2],
    /// The face's v at the link's start and at its end (the sections' rows): the face's
    /// contacts run along v between them, at `u_span`, and its sections along u at them.
    pub v_span: [f64; 2],
}

/// A chain's rounds: each vertex's section (in chain order: link k starts at section k) and
/// each link's face.
#[derive(Clone, Debug)]
pub struct ChainRound {
    /// The sections.
    pub sections: Vec<ChainSection>,
    /// The faces.
    pub faces: Vec<ChainFace>,
}

/// The unit normal out of the material of `surface` (held as `net` where given) at `p`, a
/// point on it.
fn outward_at(
    surface: &Surface,
    net: Option<&Surface>,
    outward: bool,
    p: V3,
    accept: f64,
) -> Option<V3> {
    let eval = SurfaceEval::new(net.unwrap_or(surface)).ok()?;
    let uv = eval.project(Vec3::new(p[0], p[1], p[2]), None, accept)?;
    let (_, du, dv) = eval.derivs(uv[0], uv[1])?;
    let n = unit(cross([du.x, du.y, du.z], [dv.x, dv.y, dv.z]))?;
    Some(if outward { n } else { scale(n, -1.0) })
}

/// A plane's unit natural normal and a point of it.
fn plane_of(s: &Surface) -> Option<(V3, V3)> {
    match s {
        Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } => Some((unit(cross(*u_axis, *v_axis))?, *origin)),
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => Some((
            unit(cross(sub(*u_point, *origin), sub(*v_point, *origin)))?,
            *origin,
        )),
        _ => None,
    }
}

/// The arc about `c` from `x` turning `phi` (in (0, pi)) toward `y` (both unit, square), of
/// radius `r`: its rational quadratic's homogeneous control points.
fn arc_net(c: V3, x: V3, y: V3, r: f64, phi: f64) -> [[f64; 4]; 3] {
    let h = phi / 2.0;
    let w = det::cos(h);
    let p0 = add(c, scale(x, r));
    let p2 = add(
        c,
        add(scale(x, r * det::cos(phi)), scale(y, r * det::sin(phi))),
    );
    let p1 = add(
        c,
        scale(add(scale(x, det::cos(h)), scale(y, det::sin(h))), r / w),
    );
    [
        [p0[0], p0[1], p0[2], 1.0],
        [p1[0] * w, p1[1] * w, p1[2] * w, w],
        [p2[0], p2[1], p2[2], 1.0],
    ]
}

fn net_point(h: &[f64; 4]) -> V3 {
    [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
}

fn quadratic(net: &[[f64; 4]; 3]) -> Curve {
    Curve::RationalSpline {
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        homogeneous: net.to_vec(),
    }
}

/// The arc about `centre` (axis `axis`, unit) from `start` turning `angle` (signed about the
/// axis, 0 < |angle| < pi): its circle and its rational quadratic.
fn circle_arc(centre: V3, axis: V3, start: V3, angle: f64) -> Option<(Curve, Curve)> {
    if !(angle.abs() > 1e-12 && angle.abs() < std::f64::consts::PI - 1e-9) {
        return None;
    }
    let rad = norm(sub(start, centre));
    let x = unit(sub(start, centre))?;
    let y0 = cross(axis, x);
    let y = if angle > 0.0 { y0 } else { scale(y0, -1.0) };
    let net = arc_net(centre, x, y, rad, angle.abs());
    Some((
        Curve::Circle {
            frame: Frame {
                origin: centre,
                x_axis: x,
                y_axis: y,
            },
            radius: rad,
        },
        quadratic(&net),
    ))
}

/// The rational quadratic `net` carried along `dir` onto the plane through `on` with normal `n`
/// (an affine map: the weights stay).
fn project_net(net: &[[f64; 4]; 3], dir: V3, on: V3, n: V3) -> Option<[[f64; 4]; 3]> {
    let dn = dot(dir, n);
    if dn.abs() < 1e-9 {
        return None;
    }
    let mut out = *net;
    for (o, h) in out.iter_mut().zip(net) {
        let w = h[3];
        let p = net_point(h);
        let q = add(p, scale(dir, -dot(sub(p, on), n) / dn));
        *o = [q[0] * w, q[1] * w, q[2] * w, w];
    }
    Some(out)
}

/// The unit direction of `curve` (a line, or a circle) at its point `p`, either way along it.
#[must_use]
pub fn direction_at(curve: &Curve, p: V3) -> Option<V3> {
    match curve {
        Curve::Line { start, end } => unit(sub(*end, *start)),
        Curve::Circle { frame, .. } => {
            let axis = unit(cross(frame.x_axis, frame.y_axis))?;
            unit(cross(axis, sub(p, frame.origin)))
        }
        _ => None,
    }
}

/// Whether the curves `a` and `b` (lines or circles) run on one into the other at their common
/// point `p`: tangent there.
#[must_use]
pub fn run_on(a: &Curve, b: &Curve, p: V3) -> bool {
    match (direction_at(a, p), direction_at(b, p)) {
        (Some(d0), Some(d1)) => dot(d0, d1).abs() > 1.0 - 1e-9,
        _ => false,
    }
}

/// How a link runs.
#[derive(Clone, Copy)]
enum Run {
    /// Along a line.
    Straight,
    /// About an arc's centre, turning its signed angle about the cap's outward normal.
    About(V3, f64),
}

/// A link as the chain runs it; `None` where it is not one of the chain's.
fn link_turn(l: &ChainLink<'_>, nc: V3, tol: f64) -> Option<Run> {
    match l.curve {
        Curve::Line { .. } => {
            if l.form.is_some() {
                return None;
            }
            let (ns, _) = plane_of(l.side)?;
            (dot(ns, nc).abs() <= SQUARE).then_some(Run::Straight)
        }
        Curve::Circle { frame, radius } => {
            let axis = unit(cross(frame.x_axis, frame.y_axis))?;
            if 1.0 - dot(axis, nc).abs() > SQUARE {
                return None;
            }
            let c = frame.origin;
            // the side: the cylinder about the arc's axis through it, as its label or its net
            let coaxial = |origin: V3, ax: V3, r: f64| {
                let off = sub(origin, c);
                1.0 - dot(ax, nc).abs() <= SQUARE
                    && norm(sub(off, scale(nc, dot(off, nc)))) <= tol
                    && (r - radius).abs() <= tol
            };
            let held = match (l.side, l.side_net) {
                (
                    Surface::Cylinder {
                        frame: cf,
                        radius: cr,
                    },
                    _,
                ) => coaxial(cf.origin, unit(cross(cf.x_axis, cf.y_axis))?, *cr),
                (_, Some(net)) | (net, None) => net_turns_about(net, c, nc, *radius, tol),
            };
            if !held {
                return None;
            }
            let (a0, a1) = (sub(l.from, c), sub(l.to, c));
            let angle = det::atan2(dot(cross(a0, a1), nc), dot(a0, a1));
            // the arc runs the short way, as its form does
            let mid = match l.form? {
                Curve::RationalSpline { homogeneous, .. } => net_point(homogeneous.get(1)?),
                _ => return None,
            };
            (dot(cross(a0, sub(mid, c)), nc) * angle > 0.0).then_some(Run::About(c, angle))
        }
        _ => None,
    }
}

/// Whether the net `net` is the cylinder of `radius` about the line through `c` along `axis`:
/// every point of a grid over its box is that far from the line.
fn net_turns_about(net: &Surface, c: V3, axis: V3, radius: f64, tol: f64) -> bool {
    let Ok(eval) = SurfaceEval::new(net) else {
        return false;
    };
    let [Some((u0, u1)), Some((v0, v1))] = eval.domain().range else {
        return false;
    };
    for i in 0..=6 {
        for j in 0..=6 {
            let (u, v) = (
                u0 + (u1 - u0) * f64::from(i) / 6.0,
                v0 + (v1 - v0) * f64::from(j) / 6.0,
            );
            let Some(p) = eval.point([u, v]) else {
                return false;
            };
            let d = sub([p.x, p.y, p.z], c);
            if (norm(sub(d, scale(axis, dot(d, axis)))) - radius).abs() > tol {
                return false;
            }
        }
    }
    true
}

/// The rounds or chamfers of `chain.size` along `chain`, `None` where it is not such a chain (see
/// the module docs) or they have no room on its faces: an arc whose round closes on its
/// axis, a seam or an end's side edge no longer than the radius, an end too slanted. Chamfers
/// are built round a closed chain only.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn chain_round(chain: &Chain<'_>) -> Option<ChainRound> {
    let [back, deep] = chain.size.setbacks()?;
    let tol = chain.tolerance.max(1e-7);
    let n_links = chain.links.len();
    if n_links == 0 {
        return None;
    }
    let (n_nat, cap_origin) = plane_of(chain.cap)?;
    let nc = if chain.cap_outward {
        n_nat
    } else {
        scale(n_nat, -1.0)
    };
    let down = scale(nc, -1.0);
    let mut turns = Vec::new();
    for l in &chain.links {
        for p in [l.from, l.to] {
            if dot(sub(p, cap_origin), nc).abs() > tol {
                return None;
            }
        }
        turns.push(link_turn(l, nc, tol)?);
    }
    let tangent = |k: usize, at_end: bool| -> Option<V3> {
        let l = chain.links.get(k)?;
        match turns.get(k)? {
            Run::Straight => unit(sub(l.to, l.from)),
            Run::About(c, angle) => {
                let t = cross(nc, sub(if at_end { l.to } else { l.from }, *c));
                unit(if *angle > 0.0 { t } else { scale(t, -1.0) })
            }
        }
    };
    // the cap lies to the left of its loop seen from its natural normal
    let inward = |k: usize, at_end: bool| -> Option<V3> {
        let t = tangent(k, at_end)?;
        let along = if chain.links.get(k)?.cap_along {
            t
        } else {
            scale(t, -1.0)
        };
        unit(cross(n_nat, along))
    };
    for (k, l) in chain.links.iter().enumerate() {
        // convex and square: the side's outward normal against the cap's interior, at both ends
        for (p, at_end) in [(l.from, false), (l.to, true)] {
            let ns = outward_at(l.side, l.side_net, l.side_outward, p, 100.0 * tol)?;
            if dot(ns, inward(k, at_end)?) > -1.0 + 1e-9 {
                return None;
            }
        }
        // an arc's blend that closes toward its axis has room past its contact
        if let Run::About(c, _) = turns.get(k)? {
            let towards = dot(sub(*c, l.from), inward(k, false)?) > 0.0;
            if towards && !exceeds(norm(sub(l.from, *c)), back + 10.0 * tol) {
                return None;
            }
        }
        let next = if k + 1 < n_links {
            Some(k + 1)
        } else if chain.closed {
            Some(0)
        } else {
            None
        };
        if let Some(next) = next {
            if dot(tangent(k, true)?, tangent(next, false)?) < 1.0 - 1e-9 {
                return None;
            }
            // two pieces of one line or one arc (a side split in two): the general way makes
            // one round of theirs where it can, two here would add faces to the body
            let one_curve = match (turns.get(k)?, turns.get(next)?) {
                (Run::Straight, Run::Straight) => true,
                (Run::About(c, _), Run::About(d, _)) => at_most(norm(sub(*c, *d)), tol),
                _ => false,
            };
            if one_curve {
                return None;
            }
        }
    }
    // each vertex's section; an open chain's ends on their planes
    let n_vertices = if chain.closed { n_links } else { n_links + 1 };
    if chain.closed != chain.ends.is_none() {
        return None;
    }
    let seam_vertices = if chain.closed { n_links } else { n_links - 1 };
    if chain.seams.len() != seam_vertices {
        return None;
    }
    let mut sections = Vec::new();
    for v in 0..n_vertices {
        let (k, at_end) = if v < n_links {
            (v, false)
        } else {
            (v - 1, true)
        };
        let l = chain.links.get(k)?;
        let p = if at_end { l.to } else { l.from };
        let n_in = inward(k, at_end)?;
        let t = tangent(k, at_end)?;
        let a = add(p, scale(n_in, back));
        if matches!(chain.size, ChainSize::Chamfer { .. }) {
            // (a chamfer is not run on to an open end)
            let seam = *chain.seams.get(v).filter(|_| chain.closed)?;
            if !runs_down(sub(seam, p), down, deep + 10.0 * tol) {
                return None;
            }
            let b = add(p, scale(down, deep));
            sections.push(ChainSection {
                a,
                b,
                curve: Curve::Line { start: a, end: b },
                form: None,
            });
            continue;
        }
        let r = back;
        let c = add(a, scale(down, r));
        let mut net = arc_net(c, nc, scale(n_in, -1.0), r, std::f64::consts::FRAC_PI_2);
        let mut curve = Curve::Circle {
            frame: Frame {
                origin: c,
                x_axis: nc,
                y_axis: scale(n_in, -1.0),
            },
            radius: r,
        };
        let end = match chain.ends {
            Some([first, _]) if v == 0 => Some(first),
            Some([_, last]) if v == n_vertices - 1 => Some(last),
            _ => None,
        };
        if let Some(end) = end {
            // room down the side's edge on the end plane
            if !exceeds(dot(sub(end.down_to, p), down), r + 10.0 * tol) {
                return None;
            }
            let (ne, _) = plane_of(end.plane)?;
            let cosg = dot(ne, t).abs();
            if cosg < 0.2 {
                return None;
            }
            if cosg < 1.0 - SQUARE {
                // a line ends on a slanted plane in its cylinder's ellipse; an arc ends square
                if matches!(turns.get(k)?, Run::About(..)) {
                    return None;
                }
                net = project_net(&net, t, p, ne)?;
                let (ea, eb) = (net_point(&net[0]), net_point(&net[2]));
                let centre = add(c, scale(t, -dot(sub(c, p), ne) / dot(t, ne)));
                let u1 = unit(cross(ne, t))?;
                // the frame turns from a toward b, so the form runs anticlockwise in it
                let y = cross(ne, u1);
                let turn = dot(cross(sub(ea, centre), sub(eb, centre)), cross(u1, y));
                let u2 = if turn < 0.0 { scale(y, -1.0) } else { y };
                curve = Curve::Ellipse {
                    frame: Frame {
                        origin: centre,
                        x_axis: u1,
                        y_axis: u2,
                    },
                    radii: [r, r / cosg],
                };
            }
        } else {
            // the seam runs straight down, longer than the radius
            let seam = *chain
                .seams
                .get(if chain.closed { v } else { v.checked_sub(1)? })?;
            if !runs_down(sub(seam, p), down, r + 10.0 * tol) {
                return None;
            }
        }
        sections.push(ChainSection {
            a: net_point(&net[0]),
            b: net_point(&net[2]),
            curve,
            form: Some(quadratic(&net)),
        });
    }
    let nets: Vec<Vec<[f64; 4]>> = sections
        .iter()
        .map(|s| match &s.form {
            Some(Curve::RationalSpline { homogeneous, .. }) => homogeneous.clone(),
            _ => [s.a, s.b].map(|[x, y, z]| [x, y, z, 1.0]).to_vec(),
        })
        .collect();
    let mut faces = Vec::new();
    for (k, l) in chain.links.iter().enumerate() {
        // the next section: the first again past a loop's last link
        let k1 = if chain.closed && k + 1 == n_links {
            0
        } else {
            k + 1
        };
        let (s0, s1) = (sections.get(k)?, sections.get(k1)?);
        let (net0, net1) = (nets.get(k)?, nets.get(k1)?);
        let n_in = inward(k, false)?;
        let centre = add(add(l.from, scale(n_in, back)), scale(down, deep));
        // u runs from the cap down the side, v along the chain
        let forward = dot(cross(scale(n_in, -1.0), tangent(k, false)?), nc) > 0.0;
        let face = match (*turns.get(k)?, chain.size) {
            (Run::Straight, ChainSize::Chamfer { .. }) => {
                let (across, along) = (sub(s0.b, s0.a), sub(s1.a, s0.a));
                let (u_span, v_span) = ([0.0, norm(across)], [0.0, norm(along)]);
                let line = |start: V3, end: V3| (Curve::Line { start, end }, None);
                ChainFace {
                    cap_contact: line(s0.a, s1.a),
                    side_contact: line(s0.b, s1.b),
                    label: Surface::Plane {
                        origin: s0.a,
                        u_axis: unit(across)?,
                        v_axis: unit(along)?,
                    },
                    net: None,
                    domain: [u_span, v_span],
                    arc: false,
                    centre,
                    forward,
                    u_span,
                    v_span,
                }
            }
            (Run::Straight, ChainSize::Round(r)) => {
                let t = tangent(k, false)?;
                let base = arc_net(
                    centre,
                    nc,
                    scale(n_in, -1.0),
                    r,
                    std::f64::consts::FRAC_PI_2,
                );
                // the net along the line, past both sections (a slanted end's ellipse leans)
                let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                for h in net0.iter().chain(net1.iter()) {
                    let s = dot(sub(net_point(h), l.from), t);
                    lo = lo.min(s);
                    hi = hi.max(s);
                }
                let shift = |by: f64| -> [[f64; 4]; 3] {
                    let mut o = base;
                    for (oh, h) in o.iter_mut().zip(&base) {
                        let p = add(net_point(h), scale(t, by));
                        *oh = [p[0] * h[3], p[1] * h[3], p[2] * h[3], h[3]];
                    }
                    o
                };
                let (r0, r1) = (shift(lo - 1e-6), shift(hi + 1e-6));
                // the sections' rows in the net's v, linear along the line
                let v_at = |s: f64| (s - (lo - 1e-6)) / ((hi + 1e-6) - (lo - 1e-6));
                let v_span = [v_at(0.0), v_at(dot(sub(l.to, l.from), t))];
                ChainFace {
                    cap_contact: (
                        Curve::Line {
                            start: s0.a,
                            end: s1.a,
                        },
                        None,
                    ),
                    side_contact: (
                        Curve::Line {
                            start: s0.b,
                            end: s1.b,
                        },
                        None,
                    ),
                    label: Surface::Cylinder {
                        frame: Frame {
                            origin: sub(net_point(&r0[0]), scale(nc, r)),
                            x_axis: nc,
                            y_axis: scale(n_in, -1.0),
                        },
                        radius: r,
                    },
                    net: Some(tensor(&[&r0, &r1], &[1.0, 1.0])?),
                    domain: [[0.0, 1.0], [0.0, 1.0]],
                    arc: false,
                    centre,
                    forward,
                    u_span: [0.0, 1.0],
                    v_span,
                }
            }
            (Run::About(c, angle), size) => {
                let from = sub(s0.a, c);
                let major = norm(from);
                let label = match (size, &s0.form) {
                    (ChainSize::Round(r), Some(form)) => {
                        // a ring torus: its tube clear of its axis
                        if !exceeds(major, r + 10.0 * tol) {
                            return None;
                        }
                        Surface::PlacedRevolution {
                            profile: Box::new(form.clone()),
                            origin: c,
                            axis: if angle > 0.0 { nc } else { scale(nc, -1.0) },
                            matrix: [
                                [1.0, 0.0, 0.0, 0.0],
                                [0.0, 1.0, 0.0, 0.0],
                                [0.0, 0.0, 1.0, 0.0],
                                [0.0, 0.0, 0.0, 1.0],
                            ],
                            forward: true,
                        }
                    }
                    (ChainSize::Chamfer { .. }, None) => {
                        chamfer_cone(c, from, norm(sub(l.from, c)), nc, deep, angle)?
                    }
                    _ => return None,
                };
                let wmid = det::cos(angle.abs() / 2.0);
                // the start's section turned half way about the axis, pushed out to where the
                // tangents at both ends cross
                let mut mid = net0.clone();
                for (oh, h) in mid.iter_mut().zip(net0) {
                    let d = sub(net_point(h), c);
                    let ax = scale(nc, dot(d, nc));
                    let rad = sub(d, ax);
                    let (sin, cos) = det::sin_cos(angle / 2.0);
                    let turned = add(scale(rad, cos), scale(cross(nc, rad), sin));
                    let p = add(add(c, ax), scale(turned, 1.0 / wmid));
                    *oh = [p[0] * h[3], p[1] * h[3], p[2] * h[3], h[3]];
                }
                ChainFace {
                    cap_contact: {
                        let (curve, form) = circle_arc(c, nc, s0.a, angle)?;
                        (curve, Some(form))
                    },
                    side_contact: {
                        let (curve, form) = circle_arc(add(c, scale(down, deep)), nc, s0.b, angle)?;
                        (curve, Some(form))
                    },
                    label,
                    net: Some(tensor(&[net0, &mid, net1], &[1.0, wmid, 1.0])?),
                    domain: [[0.0, 1.0], [0.0, 1.0]],
                    arc: true,
                    centre,
                    forward,
                    u_span: [0.0, 1.0],
                    // the contact arcs and the net turn alike, at the same weights
                    v_span: [0.0, 1.0],
                }
            }
        };
        faces.push(face);
    }
    Some(ChainRound { sections, faces })
}

/// The cone through both contact circles of a chamfer along an arc about `c` of radius `rim`:
/// `from` is the way from `c` to the cap's contact at the link's start, the side's contact lies
/// `deep` under it. The arc turns right-handed about the cone's axis, as a rim's does: the kernel
/// proves a cone on its net only so, and without its cone the face has no definition.
fn chamfer_cone(c: V3, from: V3, rim: f64, nc: V3, deep: f64, angle: f64) -> Option<Surface> {
    let up = if angle > 0.0 { 1.0 } else { -1.0 };
    let x_axis = unit(from)?;
    let major = norm(from);
    Some(Surface::Cone {
        frame: Frame {
            origin: c,
            x_axis,
            y_axis: cross(scale(nc, up), x_axis),
        },
        radius_at_origin: major,
        // (the side's contact is at the height `-up * deep`)
        half_angle: det::atan2(up * (major - rim), deep),
    })
}

/// Whether the way `along` from a chain's vertex runs straight `down`, more than `least`.
fn runs_down(along: V3, down: V3, least: f64) -> bool {
    unit(along).is_some_and(|d| dot(d, down) >= 1.0 - 1e-9) && exceeds(norm(along), least)
}

/// The net whose rows along v are `rows` (each a section's control points, u across) with
/// the weights `v_weights`: one span each way, of degree 1 on two points and 2 on three.
fn tensor(rows: &[&[[f64; 4]]], v_weights: &[f64]) -> Option<Surface> {
    let mut homogeneous: Vec<Vec<[f64; 4]>> = vec![Vec::new(); rows.first()?.len()];
    for (row, wv) in rows.iter().zip(v_weights) {
        for (column, h) in homogeneous.iter_mut().zip(*row) {
            column.push([h[0] * wv, h[1] * wv, h[2] * wv, h[3] * wv]);
        }
    }
    let span = |points: usize| match points {
        2 => Some(vec![0.0, 0.0, 1.0, 1.0]),
        3 => Some(vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
        _ => None,
    };
    Some(Surface::RationalSpline {
        u_knots: span(homogeneous.len())?,
        v_knots: span(rows.len())?,
        homogeneous,
    })
}

// ---- room: nothing else of the body within the rounds' reach ---------------------------------

/// An edge of a body as [`clear_of_the_rest`] reads it: its curve, the NURBS form it is
/// parameterised on where it has one, its interval and its vertices.
#[derive(Clone, Copy)]
pub struct EdgeShape<'a> {
    /// The curve.
    pub curve: &'a Curve,
    /// Its form.
    pub form: Option<&'a Curve>,
    /// The interval.
    pub interval: [f64; 2],
    /// The vertices.
    pub vertices: [u32; 2],
}

/// A face of a body as [`clear_of_the_rest`] reads it: its surface, the net it is held as where
/// it is one, its box in that surface's (u, v), and the vertices of its loops.
#[derive(Clone)]
pub struct FaceShape<'a> {
    /// The surface.
    pub surface: &'a Surface,
    /// Its net.
    pub net: Option<&'a Surface>,
    /// The (u, v) box.
    pub domain: [[f64; 2]; 2],
    /// The vertices.
    pub vertices: Vec<u32>,
}

/// Whether every edge of `edges` that touches none of `reach`'s (each an edge's place in
/// `edges` and how far the round on it reaches: the width of the band it takes from either
/// face) keeps farther from each than that round reaches, and every two rounded edges that
/// share no vertex farther apart than both reach. The material a round takes lies within its
/// reach of its edge, as do its bands and its face. A face of the rest can come within reach
/// with every edge of its own out of it (a slot's ceiling just under the cap, a curved
/// undercut bulging toward the rim), so every face that touches none of the rounded edges'
/// vertices (`faces`) is kept farther than the reach too: its surface over its (u, v) box,
/// sampled finer until it is clear or its points are a step apart (a step of slack, so the
/// whole box, which holds the face, is clear). A void's faces are another shell's, which
/// these rounds do not read. Conservative: an edge or face whose geometry is not read here
/// counts as in reach. `tol` is the body's tolerance.
#[must_use]
pub fn clear_of_the_rest(
    edges: &[EdgeShape<'_>],
    faces: &[FaceShape<'_>],
    reach: &[(usize, f64)],
    tol: f64,
) -> bool {
    let tol = tol.max(1e-7);
    let Some(least) = reach.iter().map(|&(_, w)| w).reduce(f64::min) else {
        return false;
    };
    if !exceeds(least, 0.0) {
        return false;
    }
    let step = (least / 4.0).max(10.0 * tol);
    let mut at: Vec<u32> = Vec::new();
    let mut links = Vec::new();
    for &(e, w) in reach {
        let Some(edge) = edges.get(e) else {
            return false;
        };
        at.extend(edge.vertices);
        let (Some(bounds), Some(path)) = (edge_bounds(edge), edge_path(edge, step)) else {
            return false;
        };
        links.push((e, w, bounds, path));
    }
    for (j, edge) in edges.iter().enumerate() {
        // another rounded edge: kept from each it shares no vertex with by both reaches; any
        // other edge at a rounded edge's vertex runs from the round's own corner
        let own = links.iter().find(|l| l.0 == j).map(|l| l.1);
        if own.is_none() && edge.vertices.iter().any(|v| at.contains(v)) {
            continue;
        }
        let Some(bounds) = edge_bounds(edge) else {
            return false;
        };
        let mut path = None;
        for (e, w, link_bounds, link) in &links {
            if own.is_some() {
                let shares = edges
                    .get(*e)
                    .is_some_and(|l| l.vertices.iter().any(|v| edge.vertices.contains(v)));
                if *e == j || shares {
                    continue;
                }
            }
            let need = w + own.unwrap_or(0.0) + 10.0 * tol;
            if box_gap(link_bounds, &bounds) > need {
                continue;
            }
            if path.is_none() {
                path = edge_path(edge, step);
            }
            let Some(other) = &path else {
                return false;
            };
            if !exceeds(path_gap(link, other), need) {
                return false;
            }
        }
    }
    for face in faces {
        if face.vertices.iter().any(|v| at.contains(v)) {
            continue;
        }
        // the box of the control points holds the whole surface, so the face too
        let hull = super::surface_points(face.surface, face.net).and_then(|p| super::bounds(&p));
        for (_, w, link_bounds, link) in &links {
            if hull
                .as_ref()
                .is_some_and(|h| exceeds(box_gap(link_bounds, h), w + 10.0 * tol))
            {
                continue;
            }
            if !face_clear(face, link, w + 10.0 * tol, step) {
                return false;
            }
        }
    }
    true
}

/// Whether `face` keeps farther than `need` from `link`: its surface over its (u, v) box at a
/// grid made finer (from 8 by 8 to at most 128 by 128) until the least distance less the
/// grid's widest step clears `need`; `false` once the grid is a `step` fine and does not.
fn face_clear(face: &FaceShape<'_>, link: &Path, need: f64, step: f64) -> bool {
    let Ok(eval) = SurfaceEval::new(face.net.unwrap_or(face.surface)) else {
        return false;
    };
    let [[u0, u1], [v0, v1]] = face.domain;
    let mut n = 8u32;
    loop {
        let at = |i: u32, j: u32| {
            let (u, v) = (
                u0 + (u1 - u0) * f64::from(i) / f64::from(n),
                v0 + (v1 - v0) * f64::from(j) / f64::from(n),
            );
            eval.point([u, v]).map(|p| [p.x, p.y, p.z])
        };
        let mut grid: Vec<V3> = Vec::new();
        for i in 0..=n {
            for j in 0..=n {
                let Some(p) = at(i, j) else {
                    return false;
                };
                grid.push(p);
            }
        }
        // the widest step between neighbours along u and along v
        let row = n as usize + 1;
        let mut widest: f64 = 0.0;
        for i in 0..row {
            for j in 0..row {
                let Some(p) = grid.get(i * row + j) else {
                    return false;
                };
                let along_u = if i + 1 < row {
                    grid.get((i + 1) * row + j)
                } else {
                    None
                };
                let along_v = if j + 1 < row {
                    grid.get(i * row + j + 1)
                } else {
                    None
                };
                for q in [along_u, along_v].into_iter().flatten() {
                    widest = widest.max(norm(sub(*q, *p)));
                }
            }
        }
        let gap = path_gap(link, &Path::Points(grid, widest));
        if exceeds(gap, need) {
            return true;
        }
        if at_most(widest, step) || n >= 128 {
            return false;
        }
        n *= 2;
    }
}

/// A curve as a straight segment, or as points along it no farther apart than the step (its
/// ends among them) with the widest gap between two of them.
enum Path {
    Segment(V3, V3),
    Points(Vec<V3>, f64),
}

/// The edge's curve on its interval ([`Path`]); `None` for a curve not read here.
fn edge_path(edge: &EdgeShape<'_>, step: f64) -> Option<Path> {
    let curve = edge.form.unwrap_or(edge.curve);
    let [t0, t1] = edge.interval;
    if let Curve::Line { .. } = curve {
        return Some(Path::Segment(curve_at(curve, t0)?, curve_at(curve, t1)?));
    }
    let mut n = 16u32;
    loop {
        let points: Vec<V3> = (0..=n)
            .map(|i| curve_at(curve, t0 + (t1 - t0) * f64::from(i) / f64::from(n)))
            .collect::<Option<_>>()?;
        let widest = points
            .windows(2)
            .map(|w| match w {
                [a, b] => norm(sub(*b, *a)),
                _ => 0.0,
            })
            .fold(0.0, f64::max);
        if widest <= step || n >= 4096 {
            // between two points the curve keeps within its length between them of either,
            // near the chord's where the points are close beside its turn: the widest chord of
            // slack each side
            return Some(Path::Points(points, widest));
        }
        n *= 2;
    }
}

/// A point of `curve` at parameter `t`.
pub(super) fn curve_at(curve: &Curve, t: f64) -> Option<V3> {
    match curve {
        Curve::Line { start, end } => Some(add(*start, scale(sub(*end, *start), t))),
        Curve::Circle { frame, radius } => Some(add(
            frame.origin,
            add(
                scale(frame.x_axis, radius * det::cos(t)),
                scale(frame.y_axis, radius * det::sin(t)),
            ),
        )),
        Curve::Ellipse { frame, radii } => Some(add(
            frame.origin,
            add(
                scale(frame.x_axis, radii[0] * det::cos(t)),
                scale(frame.y_axis, radii[1] * det::sin(t)),
            ),
        )),
        Curve::Spline { knots, points } => {
            let h: Vec<[f64; 4]> = points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect();
            spline_at(knots, &h, t)
        }
        Curve::RationalSpline { knots, homogeneous } => spline_at(knots, homogeneous, t),
        _ => None,
    }
}

/// The point at `t` of the B-spline on `knots` with homogeneous coefficients `h` (de Boor).
fn spline_at(knots: &[f64], h: &[[f64; 4]], t: f64) -> Option<V3> {
    let n = h.len();
    let p = knots.len().checked_sub(n + 1)?;
    if n == 0 || n <= p {
        return None;
    }
    let (lo, hi) = (*knots.get(p)?, *knots.get(n)?);
    // knots out of order (or not numbers) are no spline read here
    if !at_most(lo, hi) {
        return None;
    }
    let t = t.max(lo).min(hi);
    let mut k = p;
    while k + 1 < n && at_most(*knots.get(k + 1)?, t) {
        k += 1;
    }
    let mut d: Vec<[f64; 4]> = h.get(k - p..=k)?.to_vec();
    for r in 1..=p {
        for j in (r..=p).rev() {
            let i = j + k - p;
            let (lo, hi) = (*knots.get(i)?, *knots.get(i + p + 1 - r)?);
            let a = if hi > lo { (t - lo) / (hi - lo) } else { 0.0 };
            let prev = *d.get(j - 1)?;
            let cur = d.get_mut(j)?;
            for (c, q) in cur.iter_mut().zip(prev) {
                *c = (1.0 - a) * q + a * *c;
            }
        }
    }
    let q = *d.get(p)?;
    (q[3].abs() > 1e-300).then(|| [q[0] / q[3], q[1] / q[3], q[2] / q[3]])
}

/// A box holding the edge's curve: its ends, its circle's or ellipse's square, or its control
/// points (a positive-weight NURBS lies in their hull). `None` for a curve not read here.
fn edge_bounds(edge: &EdgeShape<'_>) -> Option<[V3; 2]> {
    let mut points: Vec<V3> = Vec::new();
    match edge.form.unwrap_or(edge.curve) {
        Curve::Line { .. } => {
            points.push(curve_at(edge.curve, edge.interval[0])?);
            points.push(curve_at(edge.curve, edge.interval[1])?);
        }
        Curve::Circle { frame, radius } => {
            let r = radius.abs();
            points.push(sub(frame.origin, [r; 3]));
            points.push(add(frame.origin, [r; 3]));
        }
        Curve::Ellipse { frame, radii } => {
            let r = radii[0].abs().max(radii[1].abs());
            points.push(sub(frame.origin, [r; 3]));
            points.push(add(frame.origin, [r; 3]));
        }
        Curve::Spline { points: p, .. } => points.extend(p.iter().copied()),
        Curve::RationalSpline { homogeneous, .. } => {
            for q in homogeneous {
                if !exceeds(q[3], 0.0) {
                    return None;
                }
                points.push(net_point(q));
            }
        }
        _ => return None,
    }
    super::bounds(&points)
}

/// The gap between two boxes (0 where they meet).
fn box_gap(a: &[V3; 2], b: &[V3; 2]) -> f64 {
    let mut g = [0.0; 3];
    for (((gc, (alo, ahi)), blo), bhi) in g
        .iter_mut()
        .zip(a[0].iter().zip(&a[1]))
        .zip(&b[0])
        .zip(&b[1])
    {
        *gc = (alo - bhi).max(blo - ahi).max(0.0);
    }
    norm(g)
}

/// A distance no greater than the least between the two curves.
fn path_gap(a: &Path, b: &Path) -> f64 {
    match (a, b) {
        (Path::Segment(p, q), Path::Segment(r, s)) => segment_gap(*p, *q, *r, *s),
        (Path::Segment(p, q), Path::Points(pts, slack))
        | (Path::Points(pts, slack), Path::Segment(p, q)) => {
            pts.iter()
                .map(|&x| point_segment(x, *p, *q))
                .fold(f64::INFINITY, f64::min)
                - slack
        }
        (Path::Points(a, sa), Path::Points(b, sb)) => {
            let mut least = f64::INFINITY;
            for &x in a {
                for &y in b {
                    least = least.min(norm(sub(x, y)));
                }
            }
            least - sa - sb
        }
    }
}

/// The distance from `x` to the segment `p`..`q`.
fn point_segment(x: V3, p: V3, q: V3) -> f64 {
    let d = sub(q, p);
    let dd = dot(d, d);
    let t = if dd > 0.0 {
        (dot(sub(x, p), d) / dd).clamp(0.0, 1.0)
    } else {
        0.0
    };
    norm(sub(x, add(p, scale(d, t))))
}

/// The least distance between the segments `p`..`q` and `r`..`s` (Ericson, *Real-Time
/// Collision Detection*, §5.1.9).
fn segment_gap(p: V3, q: V3, r: V3, s: V3) -> f64 {
    let (d1, d2, w) = (sub(q, p), sub(s, r), sub(p, r));
    let (a, e, f) = (dot(d1, d1), dot(d2, d2), dot(d2, w));
    if a <= 0.0 && e <= 0.0 {
        return norm(w);
    }
    if a <= 0.0 {
        return point_segment(p, r, s);
    }
    if e <= 0.0 {
        return point_segment(r, p, q);
    }
    let (b, c) = (dot(d1, d2), dot(d1, w));
    let denom = a * e - b * b;
    let mut sc = if denom > 0.0 {
        ((b * f - c * e) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut tc = (b * sc + f) / e;
    if tc < 0.0 {
        tc = 0.0;
        sc = (-c / a).clamp(0.0, 1.0);
    } else if tc > 1.0 {
        tc = 1.0;
        sc = ((b - c) / a).clamp(0.0, 1.0);
    }
    norm(sub(add(p, scale(d1, sc)), add(r, scale(d2, tc))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(start: V3, end: V3) -> Curve {
        Curve::Line { start, end }
    }

    /// A round along a 10 mm line reaching 1 mm: an edge 5 mm away leaves the body clear, and
    /// so does a face 3 mm under the line; a face 0.5 mm under it, whose own edges (not given:
    /// a slot's ceiling whose walls run far to either side) stay out of reach, does not.
    #[test]
    fn a_face_within_reach_with_its_edges_out_of_it_is_not_clear() {
        let rounded = line([0.0; 3], [10.0, 0.0, 0.0]);
        let far = line([0.0, 5.0, 0.0], [10.0, 5.0, 0.0]);
        let edges = [
            EdgeShape {
                curve: &rounded,
                form: None,
                interval: [0.0, 1.0],
                vertices: [0, 1],
            },
            EdgeShape {
                curve: &far,
                form: None,
                interval: [0.0, 1.0],
                vertices: [2, 3],
            },
        ];
        let under = |depth: f64| Surface::Plane {
            origin: [-2.0, -3.0, -depth],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        };
        let face = |s| FaceShape {
            surface: s,
            net: None,
            domain: [[0.0, 14.0], [0.0, 6.0]],
            vertices: vec![4, 5, 6, 7],
        };
        let reach = [(0, 1.0)];
        assert!(clear_of_the_rest(&edges, &[], &reach, 1e-7));
        let deep = under(3.0);
        assert!(clear_of_the_rest(&edges, &[face(&deep)], &reach, 1e-7));
        let shallow = under(0.5);
        assert!(!clear_of_the_rest(&edges, &[face(&shallow)], &reach, 1e-7));
        // a face at a rounded edge's vertex is the round's own (its cap, its sides)
        let mut own = face(&shallow);
        own.vertices.push(1);
        assert!(clear_of_the_rest(&edges, &[own], &reach, 1e-7));
    }

    /// The chamfer of an arc of radius 4, 1 back and 1 down, whichever way the chain runs along
    /// it: the arc turns right-handed about the cone's axis, and the cone goes through both
    /// contacts.
    #[test]
    fn a_chamfer_s_cone_has_its_axis_on_the_side_its_arc_turns_about() {
        let up = [0.0, 0.0, 1.0];
        for angle in [1.5, -1.5] {
            let made = chamfer_cone([0.0; 3], [3.0, 0.0, 0.0], 4.0, up, 1.0, angle);
            let Some(Surface::Cone {
                frame,
                radius_at_origin,
                half_angle,
            }) = made
            else {
                panic!("{made:?}");
            };
            let axis = cross(frame.x_axis, frame.y_axis);
            assert!(dot(axis, up) * angle > 0.0);
            assert_eq!(radius_at_origin, 3.0);
            let height = dot([0.0, 0.0, -1.0], axis);
            let side = radius_at_origin + height * det::tan(half_angle);
            assert!((side - 4.0).abs() < 1e-12, "{side}");
        }
    }

    /// Knots out of order are no spline: no point, not a panic.
    #[test]
    fn a_spline_on_knots_out_of_order_has_no_point() {
        let h = [[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]];
        assert!(spline_at(&[1.0, 1.0, 0.0, 0.0], &h, 0.5).is_none());
        assert!(spline_at(&[0.0, 0.0, 1.0, 1.0], &h, 0.5).is_some());
    }
}
