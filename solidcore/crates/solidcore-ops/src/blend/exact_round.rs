//! Constant rounds between planes built in closed form, in front of the fillet sessions.
//!
//! A round on a straight edge between two planes, that ends square on a plane at each end, at
//! a corner where three rounds of one radius and convexity meet, or at a vertex of four or more
//! such rounds ([`apex`]: where their planes' offsets share one point, one ball touching every
//! plane, its polygon between the contacts fanned into triangles; where they do not, balls
//! joined by ridges, each the round of two planes that share no round along the line where they
//! meet), is put together here from the
//! kernel's closed forms ([`solidcore::blend::exact_round`]): the result's record is the input's
//! with the rounded edges' faces cut back to the rounds' contact lines, the edges running from
//! a square end cut back to where those lines meet them, each round's face and each corner's
//! patch put in, and nothing traced, intersected or stitched. Every face, edge and vertex the
//! rounds leave keeps its place in the input, so the kernel's attributes (the history's tags
//! among them) carry over to it as the sessions' edits carry them.
//!
//! Which rounds these are is read off the topology and the closed forms before anything is
//! built; the rest go to the fillet sessions as before. [`round`] answers `None` for another
//! surface or curve, a vertex where more edges meet, rounds meeting at a corner of another kind,
//! a round wider than its faces (a contact line crossing another edge, a loop leaving its face)
//! and a round reaching another face of the body (one whose box meets the round's, unless the
//! face is a plane with the round and its corners all on one side of it).

use solidcore::blend::exact_round::{
    self as x, arc, ball_centre, corner_face, curve_points, grown, interval_has_length,
    keep_curvature, keep_definitions, keep_revolutions, line_parameter, overlap, plane_loops_hold,
    plane_pcurve, round_face, same_point, surface_points, End, KeptCorner, KeptCurvature,
    KeptRound, PlaneEdge, Round, RoundFace, Side,
};
use solidcore::curve::curve::CurveKind;
use solidcore::eval as k;
use solidcore::surface::procedural_blend::chamfer::ChamferDefinition;
use solidcore::surface::surface::SurfaceKind;
use solidcore::topology::brep::p3::brep_copy;
use solidcore::topology::{edge, face, vertex, EdgeId, FaceId, VertexId};
use solidcore::{Brep, EntityRef, Kernel};
use solidcore_convert::brep::{to_kernel_with_bare_uses_unchecked, to_record, Unsupported};
use solidcore_convert::{record_curve, record_curve2, record_surface};
use solidcore_record::brep::{self as r, Curve2, Loop, OrientedEdge, OrientedFace, Shell};

/// The rounded body, and what each of its entities stands for in the input.
#[derive(Debug)]
pub(crate) struct Rounded {
    /// The result, in canonical order.
    pub record: r::Brep,
    /// Per result face, the input face it is; `None` for a face the rounds made.
    pub faces: Vec<Option<u32>>,
    /// Per result edge, the input edge it is (whole, or cut back); `None` for a new edge.
    pub edges: Vec<Option<u32>>,
    /// Per result vertex, the input vertex it is; `None` for a new vertex.
    pub vertices: Vec<Option<u32>>,
    /// The result faces the rounds made: each round's face, then each corner's patch.
    pub made: Vec<u32>,
    /// What each face of `made` is, its definition's inputs.
    pub made_as: Vec<Made>,
    /// The uses (each `(face, loop, position)`, sorted) whose pcurves the kernel makes.
    pub bare: Vec<(u32, u32, u32)>,
}

/// What a face the rounds made is.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Made {
    /// A round of `radius` on the input faces `supports` (side 0's, side 1's), its spine
    /// through `centre`: a line, or with `arc` a circle about the supports' common axis.
    Round {
        supports: [u32; 2],
        radius: f64,
        centre: x::V3,
        arc: bool,
    },
    /// A corner's patch on the ball of `radius` about `centre`.
    Corner { centre: x::V3, radius: f64 },
    /// A rim's round or chamfer, or a straight edge's or a chain's chamfer ([`rim`]), on the
    /// input faces
    /// `supports` at the angle `wedge` to each other (a chamfer's first size along the first);
    /// `centre`, `arc` and `uv` as [`KeptRound`]'s.
    Blend {
        supports: [u32; 2],
        size: x::rim::RimSize,
        wedge: f64,
        centre: x::V3,
        arc: bool,
        uv: [Option<[f64; 2]>; 2],
    },
}

/// One use of an edge on a face.
#[derive(Clone, Copy, Debug)]
struct Use {
    face: u32,
    forward: bool,
}

/// A picked edge and its round.
#[derive(Clone, Copy)]
struct Picked {
    edge: u32,
    /// Its vertices at its start and end.
    va: u32,
    vb: u32,
    /// Its uses: side 0 and side 1.
    uses: [Use; 2],
    round: Round,
    /// A ridge's round (rounds at a vertex whose offset planes share no point, [`apex`]):
    /// the ends of the line, where its two planes meet, that it rolls along. It
    /// rounds no edge of the input (`edge` names none); `va` and `vb` are both the vertex.
    ridge: Option<[x::V3; 2]>,
}

impl Picked {
    /// The end of the edge the round runs along: the input edge's, or a ridge's line's.
    fn far_end(&self, input: &Input<'_>) -> Option<x::V3> {
        match self.ridge {
            Some([_, b]) => Some(b),
            None => input.point(self.vb),
        }
    }
}

/// How rounds end at a vertex.
enum EndAt {
    /// The one round `round` ends on the plane `face` square to it, cutting back `edges[k]`
    /// (the edge from the vertex along side k's face).
    Open {
        round: usize,
        face: u32,
        edges: [u32; 2],
    },
    /// Three rounds or more end at the ball centred at `ball`, which touches all their
    /// planes, each at its end `which` (0 at its start, 1 at its end).
    Corner {
        rounds: Vec<usize>,
        ball: x::V3,
        which: Vec<usize>,
    },
}

/// A vertex where rounds end, and how.
struct Ending {
    vertex: u32,
    end: EndAt,
}

/// The input record as the rounds read it: each face's surface and each edge's curve in the
/// kernel's terms, each face's outward side, each edge's uses and each vertex's edges.
struct Input<'a> {
    rec: &'a r::Brep,
    surfaces: Vec<Option<k::Surface>>,
    nets: Vec<Option<k::Surface>>,
    curves: Vec<Option<k::Curve>>,
    forms: Vec<Option<k::Curve>>,
    outward: Vec<bool>,
    uses: Vec<Vec<Use>>,
    at_vertex: Vec<Vec<u32>>,
}

impl Input<'_> {
    fn point(&self, v: u32) -> Option<x::V3> {
        self.rec.vertices.get(v as usize).map(|v| v.point)
    }

    /// Face `f`'s plane and whether its outward normal is the plane's natural one; `None` for a
    /// face on another surface.
    fn plane(&self, f: u32) -> Option<(&k::Surface, bool)> {
        let s = self.surfaces.get(f as usize)?.as_ref()?;
        if self.nets.get(f as usize)?.is_some() || !x::is_plane(s) {
            return None;
        }
        Some((s, *self.outward.get(f as usize)?))
    }

    fn faces_of(&self, e: u32) -> Option<[u32; 2]> {
        match self.uses.get(e as usize)?.as_slice() {
            [a, b] => Some([a.face, b.face]),
            _ => None,
        }
    }

    /// A box round face `f`, `None` where its surface and edges give none.
    fn face_box(&self, f: usize) -> Option<x::Bounds> {
        // a face on its NURBS form (a blend's net among them) lies in its net's box
        if let Some(net) = self.nets.get(f)?.as_ref() {
            return x::bounds(&surface_points(net, None)?);
        }
        let surface = self.surfaces.get(f)?.as_ref()?;
        if let Some(points) = surface_points(surface, None) {
            return x::bounds(&points);
        }
        if !x::is_plane(surface) {
            return None;
        }
        x::bounds(&self.boundary_points(f)?)
    }

    /// Points whose hull holds the boundary of face `f`.
    fn boundary_points(&self, f: usize) -> Option<Vec<x::V3>> {
        let mut points = Vec::new();
        for l in &self.rec.faces.get(f)?.loops {
            match l {
                Loop::Edges { edges } => {
                    for u in edges {
                        let e = self.rec.edges.get(u.edge as usize)?;
                        points.extend(curve_points(
                            self.curves.get(u.edge as usize)?.as_ref()?,
                            self.forms.get(u.edge as usize)?.as_ref(),
                            e.interval,
                        )?);
                    }
                }
                Loop::Vertex { vertex } => points.push(self.point(*vertex)?),
            }
        }
        Some(points)
    }
}

/// The record with the edges `picked` (record indices) rounded with `radii` (one, or one per
/// edge), or `None` where this construction does not cover the rounds (they are left to the
/// fillet sessions).
pub(crate) fn round(k: &Kernel, rec: &r::Brep, picked: &[u32], radii: &[f64]) -> Option<Rounded> {
    if picked.is_empty() || !(radii.len() == 1 || radii.len() == picked.len()) {
        return None;
    }
    let input = read(rec)?;
    let (mut rounds, round_of) = picked_rounds(&input, picked, radii)?;
    let (endings, ending_at) = endings(&input, &mut rounds, &round_of, false)?;
    if !clear(&input, &rounds, &endings, &ending_at) {
        return None;
    }
    build(k, &input, &rounds, &round_of, &endings, &ending_at)
}

/// The picked edges' rounds, and each input edge's place among them.
fn picked_rounds(
    input: &Input<'_>,
    picked: &[u32],
    radii: &[f64],
) -> Option<(Vec<Picked>, Vec<Option<usize>>)> {
    let mut rounds: Vec<Picked> = Vec::with_capacity(picked.len());
    let mut round_of: Vec<Option<usize>> = vec![None; input.rec.edges.len()];
    for (i, &e) in picked.iter().enumerate() {
        let radius = *radii.get(if radii.len() == 1 { 0 } else { i })?;
        let slot = round_of.get_mut(e as usize)?;
        if slot.is_some() {
            return None;
        }
        *slot = Some(i);
        let edge = input.rec.edges.get(e as usize)?;
        if !matches!(edge.curve, r::Curve::Line { .. }) || edge.nurbs.is_some() {
            return None;
        }
        let [va, vb] = edge.vertices;
        if va == vb {
            return None;
        }
        let &[u0, u1] = input.uses.get(e as usize)?.as_slice() else {
            return None;
        };
        if u0.face == u1.face {
            return None;
        }
        let side = |u: Use| -> Option<Side<'_>> {
            let (plane, outward) = input.plane(u.face)?;
            Some(Side {
                plane,
                outward,
                forward: u.forward,
            })
        };
        let round = Round::new(
            input.point(va)?,
            input.point(vb)?,
            [side(u0)?, side(u1)?],
            radius,
        )?;
        rounds.push(Picked {
            edge: e,
            va,
            vb,
            uses: [u0, u1],
            round,
            ridge: None,
        });
    }
    Some((rounds, round_of))
}

/// (#23551) The places in `picked` of the rounds that have no length at `radii`: both ends are
/// corners of three rounds whose balls are one ball (a plate's upright edge at half its
/// thickness). `None` unless every round is one [`round`] reads, at least one is such a short
/// round, each short is convex, no corner holds two, and each short's edge is square to the
/// plane at each of its corners that it does not lie on (its own two planes may meet at any
/// angle, solidcore#3577).
pub(crate) fn full_round_shorts(
    rec: &r::Brep,
    picked: &[u32],
    radii: &[f64],
) -> Option<Vec<usize>> {
    if picked.is_empty() || !(radii.len() == 1 || radii.len() == picked.len()) {
        return None;
    }
    let input = read(rec)?;
    let (mut rounds, round_of) = picked_rounds(&input, picked, radii)?;
    // only the corners at the shorts' ends are read: the turns are the fillet sessions', so
    // a vertex [`round`] does not build (two rounds and a sharp edge, #30470) is theirs too
    let (endings, ending_at) = endings(&input, &mut rounds, &round_of, true)?;
    // a ridge's round is not a picked edge's: not the plate's full round
    if rounds.len() != picked.len() {
        return None;
    }
    let corner_at = |v: u32| -> Option<(&[usize], x::V3)> {
        match &endings
            .get(ending_at.get(v as usize).copied().flatten()?)?
            .end
        {
            EndAt::Corner { rounds, ball, .. } => Some((rounds.as_slice(), *ball)),
            EndAt::Open { .. } => None,
        }
    };
    let mut shorts = Vec::new();
    for (i, rd) in rounds.iter().enumerate() {
        if let (Some((_, a)), Some((_, b))) = (corner_at(rd.va), corner_at(rd.vb)) {
            if same_point(a, b, rd.round.radius()) {
                shorts.push(i);
            }
        }
    }
    if shorts.is_empty() {
        return None;
    }
    for &i in &shorts {
        let rd = rounds.get(i)?;
        if !rd.round.convex() {
            return None;
        }
        for v in [rd.va, rd.vb] {
            let (three, _) = corner_at(v)?;
            if three.len() != 3 || three.iter().filter(|q| shorts.contains(q)).count() > 1 {
                return None;
            }
            // the short's edge is square to the cap, the corner's plane it does not lie on:
            // rounded first, it leaves a cylinder whose axis is square to the cap, so the
            // ball touching the cap and that cylinder stands still on the axis, and the cap's
            // rounds over the cylinder's arc are that ball's sphere whatever angle the short's
            // own two planes make (solidcore#3577)
            let at = input.point(v)?;
            let own = rd.uses.map(|u| u.face);
            let cap = three
                .iter()
                .filter_map(|o| rounds.get(*o))
                .flat_map(|o| o.uses)
                .map(|u| u.face)
                .find(|f| !own.contains(f))?;
            let (plane, outward) = input.plane(cap)?;
            rd.round.open_end(at, plane, outward)?;
        }
    }
    Some(shorts)
}

/// `None`, with the reason in the log of tries: a closed form that declines says why.
fn left<T>(why: &dyn std::fmt::Debug) -> Option<T> {
    crate::attempts::begin("ops.exact_rims.left").failed(why);
    None
}

/// The record read for the rounds, `None` for anything but one solid of faces.
fn read(rec: &r::Brep) -> Option<Input<'_>> {
    let [outer, inside] = rec.regions.as_slice() else {
        return None;
    };
    if outer.shells.len() != 1 || inside.shells.len() != 1 || inside.void {
        return None;
    }
    let shell = *inside.shells.first()?;
    if outer.shells.first() != Some(&shell) || rec.shells.len() != 1 {
        return None;
    }
    let Shell::Faces {
        faces: shell_faces,
        wires,
    } = rec.shells.get(shell as usize)?
    else {
        return None;
    };
    if !wires.is_empty() {
        return None;
    }
    let mut outward = vec![None::<bool>; rec.faces.len()];
    for f in shell_faces {
        let slot = outward.get_mut(f.face as usize)?;
        if slot.is_some() {
            return None;
        }
        *slot = Some(f.forward);
    }
    let outward: Vec<bool> = outward.into_iter().collect::<Option<_>>()?;
    let mut uses: Vec<Vec<Use>> = vec![Vec::new(); rec.edges.len()];
    for (fi, f) in rec.faces.iter().enumerate() {
        for l in &f.loops {
            if let Loop::Edges { edges } = l {
                for u in edges {
                    uses.get_mut(u.edge as usize)?.push(Use {
                        face: u32::try_from(fi).ok()?,
                        forward: u.forward,
                    });
                }
            }
        }
    }
    let mut at_vertex: Vec<Vec<u32>> = vec![Vec::new(); rec.vertices.len()];
    for (ei, e) in rec.edges.iter().enumerate() {
        let ei = u32::try_from(ei).ok()?;
        let [s, t] = e.vertices;
        at_vertex.get_mut(s as usize)?.push(ei);
        if t != s {
            at_vertex.get_mut(t as usize)?.push(ei);
        }
    }
    let surfaces = rec
        .faces
        .iter()
        .map(|f| solidcore_convert::surface(&f.surface).ok())
        .collect();
    let nets = rec
        .faces
        .iter()
        .map(|f| {
            f.nurbs
                .as_ref()
                .and_then(|n| solidcore_convert::surface(n).ok())
        })
        .collect();
    let curves = rec
        .edges
        .iter()
        .map(|e| solidcore_convert::curve(&e.curve).ok())
        .collect();
    let forms = rec
        .edges
        .iter()
        .map(|e| {
            e.nurbs
                .as_ref()
                .and_then(|n| solidcore_convert::curve(n).ok())
        })
        .collect();
    Some(Input {
        rec,
        surfaces,
        nets,
        curves,
        forms,
        outward,
        uses,
        at_vertex,
    })
}

/// How the rounds end at each of their vertices, and each vertex's ending (the first of a
/// ridge's). A ridge ([`apex`]) adds its own round to `rounds`.
/// With `skip`, a vertex whose ending is not read here has none, instead of `None` for all.
fn endings(
    input: &Input<'_>,
    rounds: &mut Vec<Picked>,
    round_of: &[Option<usize>],
    skip: bool,
) -> Option<(Vec<Ending>, Vec<Option<usize>>)> {
    let mut endings: Vec<Ending> = Vec::new();
    let mut ending_at: Vec<Option<usize>> = vec![None; input.rec.vertices.len()];
    let mut ri = 0;
    while ri < rounds.len() {
        let rd = *rounds.get(ri)?;
        ri += 1;
        if rd.ridge.is_some() {
            continue;
        }
        for v in [rd.va, rd.vb] {
            if ending_at.get(v as usize).copied().flatten().is_some() {
                continue;
            }
            let here = input.at_vertex.get(v as usize)?;
            let rounded: Vec<usize> = here
                .iter()
                .filter_map(|e| round_of.get(*e as usize).copied().flatten())
                .collect();
            let made = match (here.len(), rounded.as_slice()) {
                (3, [only]) if *only == ri - 1 => {
                    open_end(input, &rd, here, v, ri - 1).map(|e| vec![e])
                }
                (3, [a, b, c]) => corner(input, rounds, [*a, *b, *c], v).map(|e| vec![e]),
                (n, all) if n > 3 && all.len() == n => apex(input, rounds, all, v),
                _ => None,
            };
            let made = match made {
                Some(made) => made,
                None if skip => continue,
                None => return None,
            };
            *ending_at.get_mut(v as usize)? = Some(endings.len());
            endings.extend(made.into_iter().map(|end| Ending { vertex: v, end }));
        }
    }
    Some((endings, ending_at))
}

/// The open end of round `ri` (`rd`) at its vertex `v`, where `here` are the vertex's three
/// edges: the two others run from it along the round's faces to one plane square to the edge.
fn open_end(input: &Input<'_>, rd: &Picked, here: &[u32], v: u32, ri: usize) -> Option<EndAt> {
    let others: Vec<u32> = here.iter().copied().filter(|e| *e != rd.edge).collect();
    let [g, h] = others.as_slice() else {
        return None;
    };
    let (fg, fh) = (input.faces_of(*g)?, input.faces_of(*h)?);
    // the face across `faces` from side k's face, where that is one of them
    let across = |faces: [u32; 2], side: usize| -> Option<u32> {
        let f = rd.uses.get(side)?.face;
        if faces.contains(&f) {
            faces.iter().copied().find(|x| *x != f)
        } else {
            None
        }
    };
    let (e0, e1, end0, end1) = match (across(fg, 0), across(fh, 1)) {
        (Some(a), Some(b)) => (*g, *h, a, b),
        _ => match (across(fh, 0), across(fg, 1)) {
            (Some(a), Some(b)) => (*h, *g, a, b),
            _ => return None,
        },
    };
    if end0 != end1 || rd.uses.iter().any(|u| u.face == end0) {
        return None;
    }
    let (plane, outward) = input.plane(end0)?;
    rd.round.open_end(input.point(v)?, plane, outward)?;
    Some(EndAt::Open {
        round: ri,
        face: end0,
        edges: [e0, e1],
    })
}

/// The corner at vertex `v` of the three rounds `three`: one radius and one convexity, between
/// three planes each two of the rounds share.
fn corner(input: &Input<'_>, rounds: &[Picked], three: [usize; 3], v: u32) -> Option<EndAt> {
    let rs: Vec<&Picked> = three
        .iter()
        .map(|i| rounds.get(*i))
        .collect::<Option<_>>()?;
    let first = rs.first()?.round;
    if rs
        .iter()
        .any(|q| q.round.radius() != first.radius() || q.round.convex() != first.convex())
    {
        return None;
    }
    let mut faces: Vec<u32> = Vec::new();
    for q in &rs {
        for u in &q.uses {
            if !faces.contains(&u.face) {
                faces.push(u.face);
            }
        }
    }
    let [f0, f1, f2] = faces.as_slice() else {
        return None;
    };
    let ball = ball_centre(
        input.point(v)?,
        [input.plane(*f0)?, input.plane(*f1)?, input.plane(*f2)?],
        first.convex(),
        first.radius(),
    )?;
    let which = [
        usize::from(rs.first()?.vb == v),
        usize::from(rs.get(1)?.vb == v),
        usize::from(rs.get(2)?.vb == v),
    ];
    Some(EndAt::Corner {
        rounds: three.to_vec(),
        ball,
        which: which.to_vec(),
    })
}

/// The corners at vertex `v` of the rounds `ring` (four or more, every edge at the vertex), of
/// one radius, all convex or all concave, between as many planes round the vertex, each two of
/// the rounds share. The rounded solid near the vertex is `(K ⊖ B) ⊕ B` ([`x::apex`]): balls
/// where three or more of the planes' offsets by the radius meet, joined by ridges, the rounds
/// of two planes that share no round along the line where they meet, which no edge of the input
/// lies on. One ball touching every plane (`fillet/octahedron-all-edges`): one corner, the
/// ball's polygon between the rounds' contacts, fanned into triangles in [`build`]; two balls
/// and a ridge (`fillet/rectangular-pyramid-all-edges`, a pyramid on a rectangle) or a tree of
/// them (more planes): a corner at each ball, between the rounds and ridges that end there.
/// The ridges' rounds go into `rounds`. `None` where the offsets are not such a tree
/// ([`x::apex`]), and for concave rounds anywhere but at one ball.
fn apex(input: &Input<'_>, rounds: &mut Vec<Picked>, ring: &[usize], v: u32) -> Option<Vec<EndAt>> {
    let rs: Vec<Picked> = ring
        .iter()
        .map(|i| rounds.get(*i).copied())
        .collect::<Option<_>>()?;
    let first = rs.first()?.round;
    let (radius, convex) = (first.radius(), first.convex());
    if rs
        .iter()
        .any(|q| q.round.radius() != radius || q.round.convex() != convex)
    {
        return None;
    }
    // as many planes as rounds, each on exactly two of them: one ring round the vertex
    let mut faces: Vec<u32> = Vec::new();
    for q in &rs {
        for u in &q.uses {
            if !faces.contains(&u.face) {
                faces.push(u.face);
            }
        }
    }
    if faces.len() != rs.len()
        || faces.iter().any(|f| {
            rs.iter()
                .filter(|q| q.uses.iter().any(|u| u.face == *f))
                .count()
                != 2
        })
    {
        return None;
    }
    let index = |f: u32| faces.iter().position(|g| *g == f);
    let pairs: Vec<[usize; 2]> = rs
        .iter()
        .map(|q| Some([index(q.uses[0].face)?, index(q.uses[1].face)?]))
        .collect::<Option<_>>()?;
    let planes: Vec<(&k::Surface, bool)> = faces
        .iter()
        .map(|f| input.plane(*f))
        .collect::<Option<_>>()?;
    let at = input.point(v)?;
    let margin = x::margin(radius, input.rec.tolerance);
    let found = x::apex(at, &planes, &pairs, convex, radius, margin)?;
    if !convex && !found.ridges.is_empty() {
        return None;
    }
    // each ridge's round, from its first ball's section to its second's
    let mut ridge_round = Vec::with_capacity(found.ridges.len());
    for ridge in &found.ridges {
        let side = |i: usize, forward: bool| -> Option<(Side<'_>, Use)> {
            let f = *faces.get(i)?;
            let (plane, outward) = input.plane(f)?;
            Some((
                Side {
                    plane,
                    outward,
                    forward,
                },
                Use { face: f, forward },
            ))
        };
        let [a, c] = ridge.faces;
        let [fa, fc] = ridge.forward;
        let ((sa, ua), (sc, uc)) = (side(a, fa)?, side(c, fc)?);
        let round = Round::new(ridge.ends[0], ridge.ends[1], [sa, sc], radius)?;
        if !round.convex() {
            return None;
        }
        ridge_round.push(rounds.len());
        rounds.push(Picked {
            edge: u32::MAX,
            va: v,
            vb: v,
            uses: [ua, uc],
            round,
            ridge: Some(ridge.ends),
        });
    }
    // a corner at each ball: the rounds on two of its planes, and the ridges ending there
    let mut corners = Vec::with_capacity(found.balls.len());
    for (b, ball) in found.balls.iter().enumerate() {
        let mut here = Vec::new();
        let mut which = Vec::new();
        for (&ri, (q, [i, j])) in ring.iter().zip(rs.iter().zip(&pairs)) {
            if ball.faces.contains(i) && ball.faces.contains(j) {
                here.push(ri);
                which.push(usize::from(q.vb == v));
            }
        }
        for (&rr, ridge) in ridge_round.iter().zip(&found.ridges) {
            if let Some(end) = ridge.balls.iter().position(|u| *u == b) {
                here.push(rr);
                which.push(end);
            }
        }
        if here.len() < 3 {
            return None;
        }
        corners.push(EndAt::Corner {
            rounds: here,
            ball: ball.centre,
            which,
        });
    }
    Some(corners)
}

/// Whether nothing of the body but the faces each round rounds and ends on reaches into the
/// box round the material it takes away or adds.
fn clear(
    input: &Input<'_>,
    rounds: &[Picked],
    endings: &[Ending],
    ending_at: &[Option<usize>],
) -> bool {
    let boxes: Vec<Option<x::Bounds>> = (0..input.rec.faces.len())
        .map(|f| input.face_box(f))
        .collect();
    rounds.iter().all(|rd| {
        let mut own: Vec<u32> = rd.uses.iter().map(|u| u.face).collect();
        let Some(far) = rd.far_end(input) else {
            return false;
        };
        // the hull of the round's material and of its corners' patches: each patch lies
        // between its vertex (the round's edge's end) and the contacts of its rounds
        let mut hull = rd.round.reach_points(far);
        for v in [rd.va, rd.vb] {
            if ending_at.get(v as usize).copied().flatten().is_none() {
                return false;
            }
            // every ending at the vertex: a ridge's two
            for ending in endings.iter().filter(|e| e.vertex == v) {
                match &ending.end {
                    EndAt::Open { face, .. } => own.push(*face),
                    EndAt::Corner {
                        rounds: three,
                        ball,
                        ..
                    } => {
                        for q in three.iter().filter_map(|q| rounds.get(*q)) {
                            own.extend(q.uses.iter().map(|u| u.face));
                            if let Some(end) = q.round.corner_end(*ball) {
                                hull.extend(end.contacts);
                            }
                        }
                    }
                }
            }
        }
        let Some(reach) = rd.round.reach(far) else {
            return false;
        };
        let margin = x::margin(rd.round.radius(), input.rec.tolerance);
        // a plane face whose plane has the whole hull on one side, past the margin
        let beside = |f: u32| {
            input
                .plane(f)
                .is_some_and(|(plane, _)| x::plane_clear_of(plane, &hull, margin))
        };
        boxes.iter().enumerate().all(|(fi, fb)| {
            u32::try_from(fi).is_ok_and(|f| {
                own.contains(&f)
                    || fb.as_ref().is_some_and(|fb| !overlap(&reach, fb, margin))
                    || beside(f)
            })
        })
    })
}

/// A kernel curve as the record's, `None` where the record cannot hold it.
fn rc(c: k::Curve) -> Option<r::Curve> {
    record_curve(c).ok()
}

/// A pcurve [`replane`] works out: an arc put into its end face's loop before that face's
/// pcurves are, over the arc's [0, 1].
fn placeholder() -> Curve2 {
    Curve2::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![[0.0, 0.0], [1.0, 1.0]],
    }
}

/// Each round's ends (at its start and its end), `None` where one does not hold or a round
/// would not run forward between them.
fn round_ends(input: &Input<'_>, rounds: &[Picked], endings: &[Ending]) -> Option<Vec<[End; 2]>> {
    let mut ends: Vec<[Option<End>; 2]> = vec![[None, None]; rounds.len()];
    for ending in endings {
        let p = input.point(ending.vertex)?;
        match &ending.end {
            EndAt::Open { round, face, .. } => {
                let rd = rounds.get(*round)?;
                let (plane, outward) = input.plane(*face)?;
                let which = usize::from(ending.vertex == rd.vb);
                *ends.get_mut(*round)?.get_mut(which)? =
                    Some(rd.round.open_end(p, plane, outward)?);
            }
            EndAt::Corner {
                rounds: three,
                ball,
                which,
            } => {
                for (&ri, &which) in three.iter().zip(which.iter()) {
                    let rd = rounds.get(ri)?;
                    *ends.get_mut(ri)?.get_mut(which)? = Some(rd.round.corner_end(*ball)?);
                }
            }
        }
    }
    let ends: Vec<[End; 2]> = ends
        .into_iter()
        .map(|[a, b]| Some([a?, b?]))
        .collect::<Option<_>>()?;
    rounds
        .iter()
        .zip(&ends)
        .all(|(rd, [e0, e1])| rd.round.runs_between([e0, e1]))
        .then_some(ends)
}

/// Builds the result record from the rounds and their endings.
#[allow(clippy::too_many_lines)]
fn build(
    k: &Kernel,
    input: &Input<'_>,
    rounds: &[Picked],
    round_of: &[Option<usize>],
    endings: &[Ending],
    ending_at: &[Option<usize>],
) -> Option<Rounded> {
    let rec = input.rec;
    let tolerance = rec.tolerance;
    let made_tolerance = x::made_tolerance(tolerance);
    let ends = round_ends(input, rounds, endings)?;
    // each round's face, between its ends: open ones square on a plane, the rest at corners
    let open = |v: u32| {
        ending_at
            .get(v as usize)
            .copied()
            .flatten()
            .and_then(|i| endings.get(i))
            .is_some_and(|e| matches!(e.end, EndAt::Open { .. }))
    };
    let round_faces: Vec<RoundFace> = rounds
        .iter()
        .zip(&ends)
        .map(|(rd, [e0, e1])| round_face(&rd.round, [e0, e1], [open(rd.va), open(rd.vb)]))
        .collect::<Option<_>>()?;

    // Vertices: the input's but those where rounds end; then the new ones, each round's end
    // contacts, shared at a corner by the two rounds along each face.
    let mut vertices: Vec<r::Vertex> = Vec::new();
    let mut vertex_source: Vec<Option<u32>> = Vec::new();
    let mut new_vertex_of: Vec<Option<u32>> = vec![None; rec.vertices.len()];
    for (vi, v) in rec.vertices.iter().enumerate() {
        if ending_at.get(vi).copied().flatten().is_some() {
            continue;
        }
        *new_vertex_of.get_mut(vi)? = Some(u32::try_from(vertices.len()).ok()?);
        vertices.push(v.clone());
        vertex_source.push(Some(u32::try_from(vi).ok()?));
    }
    // end_vertex[round][end][side]; cut[edge]: (its end, the new vertex, the new point)
    let mut end_vertex: Vec<[[u32; 2]; 2]> = vec![[[0; 2]; 2]; rounds.len()];
    let mut cut: Vec<Vec<(usize, u32, x::V3)>> = vec![Vec::new(); rec.edges.len()];
    // each corner's contact vertex on each of its faces: (face, vertex, point)
    let mut corner_vertex: Vec<Vec<(u32, u32, x::V3)>> = vec![Vec::new(); endings.len()];
    for (ei, ending) in endings.iter().enumerate() {
        match &ending.end {
            EndAt::Open { round, edges, .. } => {
                let rd = rounds.get(*round)?;
                let which = usize::from(ending.vertex == rd.vb);
                let end = ends.get(*round)?.get(which)?;
                for (side, (&edge, &q)) in edges.iter().zip(&end.contacts).enumerate() {
                    let e = rec.edges.get(edge as usize)?;
                    let at = usize::from(e.vertices.get(1) == Some(&ending.vertex));
                    if e.vertices.get(at) != Some(&ending.vertex) {
                        return None;
                    }
                    let nv = u32::try_from(vertices.len()).ok()?;
                    vertices.push(r::Vertex {
                        point: q,
                        tolerance: made_tolerance,
                    });
                    vertex_source.push(None);
                    cut.get_mut(edge as usize)?.push((at, nv, q));
                    *end_vertex.get_mut(*round)?.get_mut(which)?.get_mut(side)? = nv;
                }
            }
            EndAt::Corner {
                rounds: three,
                which,
                ..
            } => {
                for (&ri, &which) in three.iter().zip(which.iter()) {
                    let rd = rounds.get(ri)?;
                    let end = ends.get(ri)?.get(which)?;
                    for (side, &q) in end.contacts.iter().enumerate() {
                        let face = rd.uses.get(side)?.face;
                        let made = corner_vertex.get(ei)?.iter().find(|(f, _, _)| *f == face);
                        let nv = if let Some(&(_, nv, at)) = made {
                            if !same_point(at, q, rd.round.radius()) {
                                return None;
                            }
                            nv
                        } else {
                            let nv = u32::try_from(vertices.len()).ok()?;
                            vertices.push(r::Vertex {
                                point: q,
                                tolerance: made_tolerance,
                            });
                            vertex_source.push(None);
                            corner_vertex.get_mut(ei)?.push((face, nv, q));
                            nv
                        };
                        *end_vertex.get_mut(ri)?.get_mut(which)?.get_mut(side)? = nv;
                    }
                }
            }
        }
    }

    // Edges: the input's, less the picked ones, the cut-back ones moved; then each round's two
    // contact lines and its two end arcs.
    let mut edges: Vec<r::Edge> = Vec::new();
    let mut edge_source: Vec<Option<u32>> = Vec::new();
    let mut new_edge_of: Vec<Option<u32>> = vec![None; rec.edges.len()];
    for (ei, e) in rec.edges.iter().enumerate() {
        if round_of.get(ei).copied().flatten().is_some() {
            continue;
        }
        let mut e = e.clone();
        e.uses = Vec::new();
        let cuts = cut.get(ei)?;
        for &(at, nv, q) in cuts {
            if e.nurbs.is_some() {
                return None;
            }
            let t = line_parameter(input.curves.get(ei)?.as_ref()?, q)?;
            *e.interval.get_mut(at)? = t;
            *e.vertices.get_mut(at)? = nv;
        }
        if !cuts.is_empty() && !interval_has_length(e.interval) {
            return None;
        }
        for at in 0..2 {
            if cuts.iter().any(|(c, _, _)| *c == at) {
                continue;
            }
            let v = e.vertices.get_mut(at)?;
            *v = new_vertex_of.get(*v as usize).copied().flatten()?;
        }
        *new_edge_of.get_mut(ei)? = Some(u32::try_from(edges.len()).ok()?);
        edges.push(e);
        edge_source.push(Some(u32::try_from(ei).ok()?));
    }
    // contact_edge[round][side], arc_edge[round][end]
    let mut contact_edge: Vec<[u32; 2]> = vec![[0; 2]; rounds.len()];
    let mut arc_edge: Vec<[u32; 2]> = vec![[0; 2]; rounds.len()];
    for (ri, rd) in rounds.iter().enumerate() {
        // a ridge's round rounds no edge of the input
        let tol = rec
            .edges
            .get(rd.edge as usize)
            .map_or(made_tolerance, |e| e.tolerance.max(made_tolerance));
        let [e0, e1] = ends.get(ri)?;
        let [v0, v1] = *end_vertex.get(ri)?;
        let rf = round_faces.get(ri)?;
        for (side, curve) in rf.lines.iter().enumerate() {
            *contact_edge.get_mut(ri)?.get_mut(side)? = u32::try_from(edges.len()).ok()?;
            edges.push(r::Edge {
                curve: rc(curve.clone())?,
                nurbs: None,
                interval: rf.interval,
                vertices: [*v0.get(side)?, *v1.get(side)?],
                tolerance: tol,
                uses: Vec::new(),
            });
            edge_source.push(None);
        }
        // each end arc runs the way the face's loop does: the start's the way u does
        for (which, (end, vs)) in [(e0, v0), (e1, v1)].into_iter().enumerate() {
            let [mut p0, mut p1] = end.contacts;
            let [mut s0, mut s1] = vs;
            if (rf.u0_side == 1) != (which == 1) {
                (p0, p1, s0, s1) = (p1, p0, s1, s0);
            }
            let (circle, form) = arc(end.centre, rd.round.radius(), p0, p1)?;
            *arc_edge.get_mut(ri)?.get_mut(which)? = u32::try_from(edges.len()).ok()?;
            edges.push(r::Edge {
                curve: rc(circle)?,
                nurbs: Some(rc(form)?),
                interval: [0.0, 1.0],
                vertices: [s0, s1],
                tolerance: tol,
                uses: Vec::new(),
            });
            edge_source.push(None);
        }
    }
    // the edges the rounds made or cut back
    let changed: Vec<bool> = edge_source
        .iter()
        .zip(&edges)
        .map(|(src, e)| match src {
            None => true,
            Some(old) => rec
                .edges
                .get(*old as usize)
                .is_none_or(|o| o.interval != e.interval),
        })
        .collect();

    // Faces: the input's, their loops with the edges replaced and the end arcs put in; then each
    // round's face and each corner's patch.
    let mut faces: Vec<r::Face> = Vec::new();
    let mut face_source: Vec<Option<u32>> = Vec::new();
    let mut shell: Vec<OrientedFace> = Vec::new();
    let Shell::Faces {
        faces: input_shell, ..
    } = rec.shells.first()?
    else {
        return None;
    };
    // the arc that goes in at an open end on its end face: (end face, arc edge)
    let open_arc = |vertex: u32| -> Option<(u32, u32)> {
        let ei = ending_at.get(vertex as usize).copied().flatten()?;
        let EndAt::Open { round, face, .. } = endings.get(ei)?.end else {
            return None;
        };
        let rd = rounds.get(round)?;
        let which = usize::from(vertex == rd.vb);
        Some((face, *arc_edge.get(round)?.get(which)?))
    };
    // a ridge's contact line on the face `face`, its round's at the vertex `vertex`
    // the ridges' contact lines on the face `face` at the vertex `vertex`
    let ridge_lines = |vertex: u32, face: u32| -> Option<Vec<u32>> {
        let mut lines = Vec::new();
        for (ri, rd) in rounds.iter().enumerate() {
            if rd.ridge.is_none() || rd.va != vertex {
                continue;
            }
            if let Some(side) = rd.uses.iter().position(|u| u.face == face) {
                lines.push(*contact_edge.get(ri)?.get(side)?);
            }
        }
        Some(lines)
    };
    for of in input_shell {
        let fi = of.face;
        let f = rec.faces.get(fi as usize)?;
        let mut touched = false;
        let mut loops = Vec::with_capacity(f.loops.len());
        for l in &f.loops {
            let old = match l {
                Loop::Edges { edges } => edges,
                Loop::Vertex { vertex } => {
                    loops.push(Loop::Vertex {
                        vertex: new_vertex_of.get(*vertex as usize).copied().flatten()?,
                    });
                    continue;
                }
            };
            let mut out: Vec<OrientedEdge> = Vec::with_capacity(old.len());
            for u in old {
                let edge = if let Some(ri) = round_of.get(u.edge as usize).copied().flatten() {
                    let rd = rounds.get(ri)?;
                    let side = rd.uses.iter().position(|x| x.face == fi)?;
                    touched = true;
                    *contact_edge.get(ri)?.get(side)?
                } else {
                    touched |= !cut.get(u.edge as usize)?.is_empty();
                    new_edge_of.get(u.edge as usize).copied().flatten()?
                };
                out.push(OrientedEdge {
                    edge,
                    forward: u.forward,
                    pcurve: u.pcurve.clone(),
                });
            }
            // an open end's arc between the two cut-back edges on its end face
            let n = out.len();
            let mut with_arcs: Vec<OrientedEdge> = Vec::with_capacity(n + 1);
            for i in 0..n {
                let cur = out.get(i)?.clone();
                let stop = end_of(&edges, &cur)?;
                let start = start_of(&edges, out.get((i + 1) % n)?)?;
                with_arcs.push(cur);
                if stop != start {
                    // the input's vertex between them was an open end on this face, whose
                    // arc runs between them, or ridges' vertex, whose rounds' contact lines on
                    // this face run from one to the other, one after another
                    let old_u = old.get(i)?;
                    let [s, t] = rec.edges.get(old_u.edge as usize)?.vertices;
                    let between = if old_u.forward { t } else { s };
                    let lines = ridge_lines(between, fi)?;
                    let chain = if lines.is_empty() {
                        let (face, a) = open_arc(between)?;
                        if face != fi {
                            return None;
                        }
                        vec![a]
                    } else {
                        lines
                    };
                    let mut at = stop;
                    let mut left = chain;
                    while at != start {
                        let k = left.iter().position(|a| {
                            edges
                                .get(*a as usize)
                                .is_some_and(|e| e.vertices.contains(&at))
                        })?;
                        let a = left.swap_remove(k);
                        let [v0, v1] = edges.get(a as usize)?.vertices;
                        let forward = v0 == at;
                        at = if forward { v1 } else { v0 };
                        with_arcs.push(OrientedEdge {
                            edge: a,
                            forward,
                            pcurve: placeholder(),
                        });
                    }
                    if !left.is_empty() {
                        return None;
                    }
                    touched = true;
                }
            }
            loops.push(Loop::Edges { edges: with_arcs });
        }
        let mut face = r::Face {
            surface: f.surface.clone(),
            nurbs: f.nurbs.clone(),
            domain: f.domain,
            loops,
        };
        if touched {
            // a plane face the rounds change: its pcurves anew, its domain round its loops,
            // which must still be simple and nested as they were
            let (plane, _) = input.plane(fi)?;
            replane(&mut face, plane, &edges, &vertices, &changed, tolerance)?;
        }
        face_source.push(Some(fi));
        shell.push(OrientedFace {
            face: u32::try_from(faces.len()).ok()?,
            forward: of.forward,
        });
        faces.push(face);
    }
    let mut made = Vec::new();
    let mut made_as = Vec::new();
    for (ri, (rd, rf)) in rounds.iter().zip(round_faces).enumerate() {
        let [k0, k1] = *contact_edge.get(ri)?;
        let [a0, a1] = *arc_edge.get(ri)?;
        let [arc0, arc1] = rf.arcs.clone().map(record_curve2);
        let [line0, line1] = rf.contacts.clone().map(record_curve2);
        // counter-clockwise in (u, v): the start's arc from u = 0 to 1, up the contact at u = 1,
        // the end's arc back, down the contact at u = 0
        let ((k_at0, l_at0), (k_at1, l_at1)) = if rf.u0_side == 0 {
            ((k0, line0), (k1, line1))
        } else {
            ((k1, line1), (k0, line0))
        };
        let uses = vec![
            OrientedEdge {
                edge: a0,
                forward: true,
                pcurve: arc0,
            },
            OrientedEdge {
                edge: k_at1,
                forward: true,
                pcurve: l_at1,
            },
            OrientedEdge {
                edge: a1,
                forward: true,
                pcurve: arc1,
            },
            OrientedEdge {
                edge: k_at0,
                forward: false,
                pcurve: l_at0,
            },
        ];
        let fi = u32::try_from(faces.len()).ok()?;
        faces.push(r::Face {
            surface: record_surface(rf.label).ok()?,
            nurbs: Some(record_surface(rf.net).ok()?),
            domain: rf.domain,
            loops: vec![Loop::Edges { edges: uses }],
        });
        face_source.push(None);
        // the net's normal points away from the axis: out of the material at a convex edge
        shell.push(OrientedFace {
            face: fi,
            forward: rd.round.convex(),
        });
        made.push(fi);
        made_as.push(Made::Round {
            supports: [rd.uses[0].face, rd.uses[1].face],
            radius: rd.round.radius(),
            centre: ends.get(ri)?[0].centre,
            arc: false,
        });
    }
    // each corner's patch: the ball's triangle between its three contacts, bounded by the three
    // rounds' end arcs there; where more rounds meet at the ball, its polygon between their
    // contacts, fanned from one contact into triangles
    for (ei, ending) in endings.iter().enumerate() {
        let EndAt::Corner {
            rounds: three,
            ball,
            which,
        } = &ending.end
        else {
            continue;
        };
        let ball = *ball;
        let first = rounds.get(*three.first()?)?.round;
        // the arcs, in a loop
        let mut arcs: Vec<(u32, u32, u32)> = Vec::with_capacity(three.len());
        for (&ri, &which) in three.iter().zip(which.iter()) {
            let a = *arc_edge.get(ri)?.get(which)?;
            let [v0, v1] = edges.get(a as usize)?.vertices;
            arcs.push((a, v0, v1));
        }
        let &(a0, s0, t0) = arcs.first()?;
        let mut walk = vec![(a0, true, s0, t0)];
        let mut at = t0;
        for _ in 1..arcs.len() {
            let &(a, x0, x1) = arcs
                .iter()
                .find(|(e, x0, x1)| !walk.iter().any(|w| w.0 == *e) && (*x0 == at || *x1 == at))?;
            let forward = x0 == at;
            at = if forward { x1 } else { x0 };
            walk.push((a, forward, x0, x1));
        }
        if at != s0 {
            return None;
        }
        // the loop's corners: where each of its arcs starts
        let corners: Vec<(u32, x::V3)> = walk
            .iter()
            .map(|&(_, forward, x0, x1)| {
                let v = if forward { x0 } else { x1 };
                vertices.get(v as usize).map(|p| (v, p.point))
            })
            .collect::<Option<_>>()?;
        if let [_, _, _] = corners.as_slice() {
            // three rounds: the one triangle, its pole at the first contact made
            let contacts: Vec<x::V3> = corner_vertex.get(ei)?.iter().map(|c| c.2).collect();
            let contacts = <[x::V3; 3]>::try_from(contacts).ok()?;
            let at =
                <[x::V3; 3]>::try_from(corners.iter().map(|c| c.1).collect::<Vec<_>>()).ok()?;
            let patch = corner_face(k, ball, first.radius(), contacts, first.convex()).ok()??;
            corner_patches(
                &mut faces,
                &mut face_source,
                &mut shell,
                &mut made,
                &mut made_as,
                &edges,
                &patch,
                (at, walk.iter().map(|w| (w.0, w.1)).collect()),
                ball,
                first.radius(),
            )?;
            continue;
        }
        // more: the great circles from the first corner to each but its neighbours, then the
        // triangles (0, i, i + 1) between them
        let &(c0, p0) = corners.first()?;
        let n = corners.len();
        let mut diagonal: Vec<u32> = Vec::with_capacity(n.saturating_sub(3));
        for &(ci, pi) in corners.get(2..n.saturating_sub(1))? {
            let (circle, form) = arc(ball, first.radius(), p0, pi)?;
            diagonal.push(u32::try_from(edges.len()).ok()?);
            edges.push(r::Edge {
                curve: rc(circle)?,
                nurbs: Some(rc(form)?),
                interval: [0.0, 1.0],
                vertices: [c0, ci],
                tolerance: made_tolerance,
                uses: Vec::new(),
            });
            edge_source.push(None);
        }
        for i in 1..n.saturating_sub(1) {
            let (&(_, pi), &(_, pj)) = (corners.get(i)?, corners.get(i + 1)?);
            // from corner 0 to i: the first arc, or a great circle out from corner 0
            let out = if i == 1 {
                let w = walk.first()?;
                (w.0, w.1)
            } else {
                (*diagonal.get(i - 2)?, true)
            };
            let side = walk.get(i)?;
            // from corner i + 1 back to 0: the last arc, or a great circle back to corner 0
            let back = if i + 2 == n {
                let w = walk.last()?;
                (w.0, w.1)
            } else {
                (*diagonal.get(i - 1)?, false)
            };
            let patch =
                corner_face(k, ball, first.radius(), [p0, pi, pj], first.convex()).ok()??;
            corner_patches(
                &mut faces,
                &mut face_source,
                &mut shell,
                &mut made,
                &mut made_as,
                &edges,
                &patch,
                ([p0, pi, pj], vec![out, (side.0, side.1), back]),
                ball,
                first.radius(),
            )?;
        }
    }

    let built = r::Brep {
        version: rec.version,
        tolerance: rec.tolerance,
        regions: rec.regions.clone(),
        shells: vec![Shell::Faces {
            faces: shell,
            wires: Vec::new(),
        }],
        faces,
        edges,
        vertices,
    };
    let part = built.canonical().ok()?;
    let source = |list: &[u32], from: &[Option<u32>]| -> Vec<Option<u32>> {
        list.iter()
            .map(|&i| from.get(i as usize).copied().flatten())
            .collect()
    };
    let made = made
        .iter()
        .map(|f| {
            part.faces
                .iter()
                .position(|x| x == f)
                .and_then(|p| u32::try_from(p).ok())
        })
        .collect::<Option<_>>()?;
    Some(Rounded {
        faces: source(&part.faces, &face_source),
        edges: source(&part.edges, &edge_source),
        vertices: source(&part.vertices, &vertex_source),
        made,
        made_as,
        record: part.brep,
        bare: Vec::new(),
    })
}

/// Puts in one triangle of a corner's patch: the face on `patch` bounded by the triangle's
/// loop, its `corners` and its edges `(edge, forward)` running from one corner to the next,
/// turned to run counter-clockwise about the patch's outward normal; each edge's pcurve its
/// arc's along the patch's side.
#[allow(clippy::too_many_arguments)]
fn corner_patches(
    faces: &mut Vec<r::Face>,
    face_source: &mut Vec<Option<u32>>,
    shell: &mut Vec<OrientedFace>,
    made: &mut Vec<u32>,
    made_as: &mut Vec<Made>,
    edges: &[r::Edge],
    patch: &x::CornerFace,
    (corners, mut walk): ([x::V3; 3], Vec<(u32, bool)>),
    centre: x::V3,
    radius: f64,
) -> Option<()> {
    if patch.turns(corners)? {
        walk.reverse();
        for w in &mut walk {
            w.1 = !w.1;
        }
    }
    let mut uses = Vec::with_capacity(walk.len());
    for &(edge, forward) in &walk {
        let form = solidcore_convert::curve(edges.get(edge as usize)?.nurbs.as_ref()?).ok()?;
        uses.push(OrientedEdge {
            edge,
            forward,
            pcurve: record_curve2(patch.pcurve(&form)?),
        });
    }
    let fi = u32::try_from(faces.len()).ok()?;
    faces.push(r::Face {
        surface: record_surface(patch.label.clone()).ok()?,
        nurbs: Some(record_surface(patch.net.clone()).ok()?),
        domain: patch.domain,
        loops: vec![Loop::Edges { edges: uses }],
    });
    face_source.push(None);
    shell.push(OrientedFace {
        face: fi,
        forward: true,
    });
    made.push(fi);
    made_as.push(Made::Corner { centre, radius });
    Some(())
}

/// The vertex a use ends at.
fn end_of(edges: &[r::Edge], u: &OrientedEdge) -> Option<u32> {
    let [s, t] = edges.get(u.edge as usize)?.vertices;
    Some(if u.forward { t } else { s })
}

/// The vertex a use starts at.
fn start_of(edges: &[r::Edge], u: &OrientedEdge) -> Option<u32> {
    let [s, t] = edges.get(u.edge as usize)?.vertices;
    Some(if u.forward { s } else { t })
}

/// A plane face the rounds change: the pcurves of the edges the rounds made or cut back worked
/// out on its plane, its domain grown round its edges, and its loops checked to be simple and
/// nested still (`None` where they are not).
fn replane(
    face: &mut r::Face,
    plane: &k::Surface,
    edges: &[r::Edge],
    vertices: &[r::Vertex],
    changed: &[bool],
    tolerance: f64,
) -> Option<()> {
    // per use: its curve and form, interval, vertices and their points, changed and forward, loop
    type Use = (
        k::Curve,
        Option<k::Curve>,
        [f64; 2],
        [u32; 2],
        [x::V3; 2],
        [bool; 2],
        usize,
    );
    let mut domain = face.domain;
    let mut all: Vec<Use> = Vec::new();
    for (li, l) in face.loops.iter_mut().enumerate() {
        let Loop::Edges { edges: uses } = l else {
            continue;
        };
        for u in uses {
            let e = edges.get(u.edge as usize)?;
            let curve = solidcore_convert::curve(&e.curve).ok()?;
            let form = match &e.nurbs {
                Some(n) => Some(solidcore_convert::curve(n).ok()?),
                None => None,
            };
            let is_changed = changed.get(u.edge as usize).copied().unwrap_or(true);
            match plane_pcurve(plane, &curve, form.as_ref(), e.interval) {
                Some((pcurve, points)) => {
                    if is_changed {
                        u.pcurve = record_curve2(pcurve);
                    }
                    domain = grown(domain, &points);
                }
                None if is_changed => return None,
                None => {}
            }
            let [s, t] = e.vertices;
            let points = [
                vertices.get(s as usize)?.point,
                vertices.get(t as usize)?.point,
            ];
            all.push((
                curve,
                form,
                e.interval,
                e.vertices,
                points,
                [is_changed, u.forward],
                li,
            ));
        }
    }
    let pieces: Vec<PlaneEdge<'_>> = all
        .iter()
        .map(
            |(curve, form, interval, vs, points, [is_changed, forward], li)| PlaneEdge {
                curve,
                nurbs: form.as_ref(),
                interval: *interval,
                vertices: *vs,
                points: *points,
                changed: *is_changed,
                forward: *forward,
                r#loop: *li,
            },
        )
        .collect();
    if !plane_loops_hold(plane, domain, &pieces, tolerance)? {
        return None;
    }
    face.domain = domain;
    Some(())
}

/// A body's copy, its record, the record's order and the picked edges' record indices.
type Recorded = (Brep, r::Brep, solidcore_convert::brep::Order, Vec<u32>);

/// `b`'s record, read off a copy (making it fills in missing trims, which the sessions would
/// otherwise not see), with the copy, its order and `picked`'s record indices.
///
/// # Errors
/// A cancellation, and the kernel's failures copying `b`.
fn record_of(k: &mut Kernel, b: &Brep, picked: &[EdgeId]) -> solidcore::Result<Option<Recorded>> {
    let mut copy = brep_copy(k, b)?;
    if copy.edge_list().len() != b.edge_list().len() {
        return Ok(None);
    }
    let (rec, order) = match to_record(k, &mut copy) {
        Ok(x) => x,
        Err(Unsupported::Kernel(e)) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    // the copy lists its edges as `b` does, each at the place of the one it copies
    let at: Option<Vec<u32>> = picked
        .iter()
        .map(|e| {
            let place = b.edge_list().iter().position(|x| x == e)?;
            let copied = copy.edge_list().get(place)?;
            order
                .edges
                .iter()
                .position(|x| x == copied)
                .and_then(|p| u32::try_from(p).ok())
        })
        .collect();
    Ok(at.map(|at| (copy, rec, order, at)))
}

/// Whether face `f` can be a plane in the body's record ([`Input::plane`]): it is one in the
/// kernel, or an offset surface, which the record holds as what the offset comes to.
fn may_be_plane(b: &Brep, f: FaceId) -> solidcore::Result<bool> {
    let Some(s) = face::p2::surface(b, f)? else {
        return Ok(true);
    };
    Ok(matches!(
        s.kind(),
        SurfaceKind::Plane(_) | SurfaceKind::OffsetSurface(_)
    ))
}

/// Whether [`picked_rounds`] can read every edge of `picked`, asked of the kernel's body before it
/// is copied and recorded: each a line between two faces that can be planes. Only a sieve.
fn may_be_rounds(b: &Brep, picked: &[EdgeId]) -> solidcore::Result<bool> {
    for &e in picked {
        // the record's curve is a line exactly where the kernel's is (`record_of` in solidcore's
        // `curve::from_parameters`)
        let line = edge::curve(b, e)?.is_some_and(|c| matches!(c.kind(), CurveKind::Line(_)));
        if !line {
            return Ok(false);
        }
        match edge::faces(b, e, None)?.as_slice() {
            [] | [_] => return Ok(false),
            &[f, g] if !(may_be_plane(b, f)? && may_be_plane(b, g)?) => return Ok(false),
            _ => {}
        }
    }
    Ok(true)
}

/// Whether [`endings`] can read how the rounds of `picked` end, asked as [`may_be_rounds`] is: at
/// a vertex of three edges one of them is rounded and ends on a plane past its own two faces
/// ([`open_end`]), or all three are ([`corner`]). Only a sieve: a vertex of more edges, or of one
/// that is not between two faces, which the record may divide, is left to the record.
fn may_end(b: &Brep, picked: &[EdgeId]) -> solidcore::Result<bool> {
    for &e in picked {
        let own = edge::faces(b, e, None)?;
        let (start, end) = edge::start_end_vertices(b, e)?;
        for v in [start, end].into_iter().flatten() {
            let here = vertex::edges(b, v, None)?;
            let mut manifold = here.len() == 3;
            for &x in &here {
                manifold = manifold && edge::is_manifold(b, x)?;
            }
            if !manifold {
                continue;
            }
            let others: Vec<EdgeId> = here.into_iter().filter(|x| !picked.contains(x)).collect();
            match others.as_slice() {
                [] => {}
                &[g, h] => {
                    let past = edge::faces(b, h, None)?;
                    let on = edge::faces(b, g, None)?
                        .into_iter()
                        .find(|f| past.contains(f) && !own.contains(f));
                    match on {
                        Some(f) if may_be_plane(b, f)? => {}
                        _ => return Ok(false),
                    }
                }
                _ => return Ok(false),
            }
        }
    }
    Ok(true)
}

/// [`full_round_shorts`] on the kernel's body, `picked` its edges.
///
/// # Errors
/// A cancellation while reading the body.
pub(super) fn full_round_shorts_on(
    k: &mut Kernel,
    b: &Brep,
    picked: &[EdgeId],
    radii: &[f64],
) -> solidcore::Result<Option<Vec<usize>>> {
    if !may_be_rounds(b, picked)? {
        return Ok(None);
    }
    Ok(record_of(k, b, picked)?.and_then(|(_, rec, _, at)| full_round_shorts(&rec, &at, radii)))
}

/// The rounds on the kernel's body `b`: the edges `picked` rounded with `radii` (one, or one per
/// edge) as [`round`] builds them, every entity the result keeps from `b` carrying `b`'s
/// attributes, and the faces the rounds made. `None` where [`round`] does not cover them, `b`
/// untouched.
///
/// # Errors
/// A cancellation, and the kernel's failures copying `b` or putting attributes on the result.
pub(super) fn round_on(
    k: &mut Kernel,
    b: &Brep,
    picked: &[EdgeId],
    radii: &[f64],
) -> solidcore::Result<Option<(Brep, Vec<FaceId>)>> {
    // edges [`round`] is known not to cover are refused before the body is copied and recorded
    if !may_be_rounds(b, picked)? || !may_end(b, picked)? {
        return Ok(None);
    }
    let Some((copy, rec, order, at)) = record_of(k, b, picked)? else {
        return Ok(None);
    };
    let Some(rounded) = round(k, &rec, &at, radii) else {
        return Ok(None);
    };
    on_kernel(k, &copy, &order, &rounded)
}

/// The contacts of the rim's round `made` (a face of `rounded`'s record) with the input faces
/// `supports`: side 0's circle and its form, and both pcurves on the supports.
fn contacts(
    rounded: &Rounded,
    made: u32,
    supports: [u32; 2],
) -> Option<([k::Curve; 2], [k::Curve2; 2])> {
    let rec = &rounded.record;
    let uses = |f: usize| {
        let loops = rec.faces.get(f).map_or(&[][..], |f| f.loops.as_slice());
        loops.iter().flat_map(|l| match l {
            Loop::Edges { edges } => edges.as_slice(),
            Loop::Vertex { .. } => &[],
        })
    };
    let own: Vec<u32> = uses(made as usize).map(|u| u.edge).collect();
    let on = |support: u32| {
        let f = rounded.faces.iter().position(|s| *s == Some(support))?;
        uses(f).find(|u| own.contains(&u.edge))
    };
    let (a, b) = (on(supports[0])?, on(supports[1])?);
    let edge = rec.edges.get(a.edge as usize)?;
    let circle = solidcore_convert::curve(&edge.curve).ok()?;
    let form = solidcore_convert::curve(edge.nurbs.as_ref()?).ok()?;
    let pcurve = |u: &OrientedEdge| solidcore_convert::curve2(&u.pcurve);
    Some(([circle, form], [pcurve(a), pcurve(b)]))
}

/// `rounded` (built on the record of `copy`, whose entities `order` lists) as the kernel's
/// body: every entity it keeps from the input carrying `copy`'s attributes, each round and
/// corner its definition; and the faces the rounds made. `None` where the kernel does not take
/// the record or a definition.
///
/// # Errors
/// A cancellation, and the kernel's failures putting attributes on the result.
fn on_kernel(
    k: &mut Kernel,
    copy: &Brep,
    order: &solidcore_convert::brep::Order,
    rounded: &Rounded,
) -> solidcore::Result<Option<(Brep, Vec<FaceId>)>> {
    // a face built with "Certify geometry" off is carried as the sessions carry it: marked, and
    // not proved here
    let mut unchecked = Vec::new();
    for (i, source) in rounded.faces.iter().enumerate() {
        let Some(&f) = source.and_then(|s| order.faces.get(s as usize)) else {
            continue;
        };
        if crate::blend_definition::is_unchecked(copy, f)? {
            unchecked.push(i);
        }
    }
    let (mut out, made_order) = match to_kernel_with_bare_uses_unchecked(
        k,
        &rounded.record,
        true,
        &rounded.bare,
        &unchecked,
    ) {
        Ok(x) => x,
        Err(Unsupported::Kernel(e)) if e.is_cancelled() => return Err(e),
        Err(e) => return Ok(left(&("record", e))),
    };
    let pairs = |sources: &[Option<u32>], from: &[EntityRef], to: &[EntityRef]| {
        sources
            .iter()
            .zip(to)
            .filter_map(|(s, t)| s.and_then(|s| from.get(s as usize)).map(|f| (*f, *t)))
            .collect::<Vec<_>>()
    };
    let faces = |l: &[FaceId]| l.iter().map(|f| EntityRef::Face(*f)).collect::<Vec<_>>();
    let edges = |l: &[EdgeId]| l.iter().map(|e| EntityRef::Edge(*e)).collect::<Vec<_>>();
    let vertices = |l: &[VertexId]| l.iter().map(|v| EntityRef::Vertex(*v)).collect::<Vec<_>>();
    let mut moves = pairs(
        &rounded.faces,
        &faces(&order.faces),
        &faces(&made_order.faces),
    );
    moves.extend(pairs(
        &rounded.edges,
        &edges(&order.edges),
        &edges(&made_order.edges),
    ));
    moves.extend(pairs(
        &rounded.vertices,
        &vertices(&order.vertices),
        &vertices(&made_order.vertices),
    ));
    for (from, to) in moves {
        for (_, a) in copy.entity_attributes(from) {
            out.add_attribute(to, a.make_copy())?;
        }
    }
    let made: Vec<FaceId> = rounded
        .made
        .iter()
        .filter_map(|f| made_order.faces.get(*f as usize).copied())
        .collect();
    let kept: Vec<(FaceId, FaceId)> = rounded
        .faces
        .iter()
        .zip(&made_order.faces)
        .filter_map(|(s, t)| Some((*order.faces.get((*s)? as usize)?, *t)))
        .collect();
    keep_revolutions(k, &mut out, copy, &kept)?;
    // each round and corner keeps its definition, as the sessions' do
    let result_face = |input: u32| {
        rounded
            .faces
            .iter()
            .position(|f| *f == Some(input))
            .and_then(|i| made_order.faces.get(i).copied())
    };
    let (mut kept_rounds, mut kept_corners) = (Vec::new(), Vec::new());
    let mut kept_curvature = Vec::new();
    for ((&face, made_as), &made) in made.iter().zip(&rounded.made_as).zip(&rounded.made) {
        match *made_as {
            Made::Round {
                supports: [s0, s1],
                radius,
                centre,
                arc,
            } => {
                let (Some(a), Some(b)) = (result_face(s0), result_face(s1)) else {
                    return Ok(None);
                };
                kept_rounds.push(KeptRound {
                    face,
                    supports: [a, b],
                    radius,
                    centre,
                    arc,
                    uv: [None; 2],
                    chamfer: None,
                });
            }
            Made::Blend {
                supports: [s0, s1],
                size,
                wedge,
                centre,
                arc,
                uv,
            } => {
                let (Some(a), Some(b)) = (result_face(s0), result_face(s1)) else {
                    return Ok(None);
                };
                let (radius, chamfer) = match size {
                    x::rim::RimSize::Round(r) => (r, None),
                    x::rim::RimSize::Chamfer(size) => match ChamferDefinition::new(size, wedge) {
                        Ok(c) => (0.0, Some(c)),
                        Err(_) => return Ok(None),
                    },
                    x::rim::RimSize::Curvature(radius) => {
                        let Some((contact, seeds)) = contacts(rounded, made, [s0, s1]) else {
                            return Ok(None);
                        };
                        kept_curvature.push(KeptCurvature {
                            face,
                            supports: [a, b],
                            radius,
                            centre,
                            contact,
                            seeds,
                        });
                        continue;
                    }
                };
                kept_rounds.push(KeptRound {
                    face,
                    supports: [a, b],
                    radius,
                    centre,
                    arc,
                    uv,
                    chamfer,
                });
            }
            Made::Corner { centre, radius } => kept_corners.push(KeptCorner {
                face,
                centre,
                radius,
            }),
        }
    }
    let kept = keep_definitions(k, &mut out, &kept_rounds, &kept_corners)
        .and_then(|()| keep_curvature(k, &mut out, &kept_curvature));
    match kept {
        Ok(()) => {}
        Err(e) if e.is_cancelled() => return Err(e),
        Err(e) => return Ok(left(&("definition", e))),
    }
    Ok(Some((out, made)))
}

pub(crate) mod chain;
pub(super) mod rim;
#[cfg(test)]
mod tests;
mod touch;
