//! Constant rounds along the rims of walls pushed out of a plane cap, past tips where a wall
//! bends tighter than the ball, put into the body's record from the kernel's nets
//! ([`solidcore::blend::exact_round::wall_tips`]).
//!
//! Only tried once a round is refused because its ball does not fit, so no round that builds
//! without it is changed. Each picked edge lies between a plane face (the cap) and a wall, and
//! ends at each vertex on a plane square to the cap. The cap and the wall are cut back to the
//! round's contacts, the end planes take the end sections, and every entity left keeps its
//! place in the input, as in [`super::chain`], whose helpers put the record together.
//! `Ok(None)` for anything else: the refusal stands and the body is untouched.

use super::chain::{
    finish, idx, insert_between, move_line_end, open_end, other_face, rc, round_built, use_in, Open,
};
use super::{on_kernel, read, Input, Made, Rounded};
use solidcore::blend::exact_round::chain::{
    clear_of_the_rest_closely, contacts_apart, rims_apart, EdgeShape, FaceShape,
};
use solidcore::blend::exact_round::wall_tips::{wall_round, Flank, WallRim, WallRound, Watch};
use solidcore::blend::fit_search::largest_with_room;
use solidcore::topology::{EdgeId, FaceId};
use solidcore::{Brep, Kernel};
use solidcore_convert::record_surface;
use solidcore_record::brep::{
    self as r, Curve2, Edge, Face, Loop, OrientedEdge, OrientedFace, Shell, Vertex,
};

/// A use's pcurve over its edge's `interval` for the kernel to make ([`Rounded::bare`]).
fn bare_over(interval: [f64; 2]) -> Curve2 {
    let [a, b] = interval;
    Curve2::Spline {
        knots: vec![a, a, b, b],
        points: vec![[0.0, 0.0], [1.0, 0.0]],
    }
}

/// A picked rim, its round and what it ends on.
struct Rim {
    edge: u32,
    cap: u32,
    wall: u32,
    /// The rim's vertices the way the round's t runs, and its ends there.
    at: [u32; 2],
    opens: [Open; 2],
    round: WallRound,
}

/// The rim `edge` rounded at `radius` with `cap` its plane face, or `None`.
fn rim_on(watch: &Watch<'_>, input: &Input<'_>, edge: u32, cap: u32, radius: f64) -> Option<Rim> {
    let rec = input.rec;
    let (cap_plane, cap_outward) = input.plane(cap)?;
    let wall = other_face(input.faces_of(edge)?, cap)?;
    let [s, t] = rec.edges.get(edge as usize)?.vertices;
    if s == t {
        return None;
    }
    let (_, _, cap_along) = use_in(rec, cap, edge)?;
    let opens = [
        open_end(input, edge, s, cap, wall)?,
        open_end(input, edge, t, cap, wall)?,
    ];
    let [first, last] = &opens;
    let wall_net = match input.nets.get(wall as usize)? {
        Some(net) => net,
        None => input.surfaces.get(wall as usize)?.as_ref()?,
    };
    let round = wall_round(
        watch,
        &WallRim {
            cap: cap_plane,
            cap_outward,
            wall: wall_net,
            ends: [input.point(s)?, input.point(t)?],
            cap_along,
            end_planes: [input.plane(first.face)?.0, input.plane(last.face)?.0],
            radius,
            tolerance: rec.tolerance,
        },
    )?;
    let (at, opens) = if round.reversed {
        let [a, b] = opens;
        ([t, s], [b, a])
    } else {
        ([s, t], opens)
    };
    Some(Rim {
        edge,
        cap,
        wall,
        at,
        opens,
        round,
    })
}

/// The curves `rim`'s round meets its cap on.
fn contact(rim: &Rim) -> Option<Vec<EdgeShape<'_>>> {
    let of = |&e: &usize| {
        let edge = rim.round.edges.get(e)?;
        Some(EdgeShape {
            curve: &edge.curve,
            form: None,
            interval: edge.interval,
            vertices: [0, 0],
        })
    };
    rim.round.on_cap.iter().map(of).collect()
}

/// `rim`'s own edge, and it carried on where its round runs on past an end.
fn whole<'a>(input: &'a Input<'_>, rim: &'a Rim) -> Option<Vec<EdgeShape<'a>>> {
    let i = rim.edge as usize;
    let own = input.rec.edges.get(i)?;
    let mut out = vec![EdgeShape {
        curve: input.curves.get(i)?.as_ref()?,
        form: input.forms.get(i).and_then(Option::as_ref),
        interval: own.interval,
        vertices: own.vertices,
    }];
    out.extend(rim.round.run_ons.iter().map(|(curve, interval)| EdgeShape {
        curve,
        form: None,
        interval: *interval,
        vertices: [0, 0],
    }));
    Some(out)
}

/// Whether the rounds of `rims` have room beside each other.
fn clear_of_each_other(
    watch: &Watch<'_>,
    input: &Input<'_>,
    rims: &[Rim],
    radius: f64,
) -> Option<bool> {
    let rec = input.rec;
    let go_on = |work| watch.spend(work).is_some();
    for (i, a) in rims.iter().enumerate() {
        for b in rims.iter().skip(i + 1) {
            watch.go_on()?;
            // rounds on two caps (the top and the bottom of one wall): both balls' reach
            let clear = if a.cap == b.cap {
                contacts_apart(&contact(a)?, &contact(b)?, radius, rec.tolerance, &go_on)
            } else {
                rims_apart(
                    &whole(input, a)?,
                    &whole(input, b)?,
                    radius,
                    rec.tolerance,
                    &go_on,
                )
            };
            if !clear {
                return Some(false);
            }
        }
    }
    Some(true)
}

/// Whether nothing else of the body comes within `radius` of the rims, nor of the rims carried
/// on where their rounds run on past an end, and no two rounds meet: each covers its cap from
/// its rim to its contact there and nothing more, so two on one cap are apart where those
/// contacts are; two on different caps where their rims are farther apart than both balls reach.
fn clear(watch: &Watch<'_>, input: &Input<'_>, rims: &[Rim], radius: f64) -> Option<bool> {
    let rec = input.rec;
    let mut edges: Vec<EdgeShape<'_>> = rec
        .edges
        .iter()
        .enumerate()
        .map(|(i, e)| {
            Some(EdgeShape {
                curve: input.curves.get(i)?.as_ref()?,
                form: input.forms.get(i).and_then(Option::as_ref),
                interval: e.interval,
                vertices: e.vertices,
            })
        })
        .collect::<Option<_>>()?;
    let faces: Vec<FaceShape<'_>> = rec
        .faces
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let mut vertices = Vec::new();
            for l in &f.loops {
                if let Loop::Edges { edges: uses } = l {
                    for u in uses {
                        vertices.extend(rec.edges.get(u.edge as usize)?.vertices);
                    }
                }
            }
            Some(FaceShape {
                surface: input.surfaces.get(i)?.as_ref()?,
                net: input.nets.get(i).and_then(Option::as_ref),
                domain: f.domain,
                vertices,
            })
        })
        .collect::<Option<_>>()?;
    let mut reach: Vec<(usize, f64)> = Vec::new();
    for rim in rims {
        reach.push((rim.edge as usize, radius));
        for (curve, interval) in &rim.round.run_ons {
            reach.push((edges.len(), radius));
            // sharing the rim's vertices, so what meets the rim's end is not in its way
            edges.push(EdgeShape {
                curve,
                form: None,
                interval: *interval,
                vertices: rim.at,
            });
        }
    }
    Some(clear_of_the_rest_closely(
        &edges,
        &faces,
        &reach,
        rec.tolerance,
        &|work| watch.spend(work).is_some(),
    ))
}

/// The edge of `face`'s loops on `edge` in `rec` becomes `new`, a run along the round's t.
/// `along`: the use runs with t.
fn put_run(
    rec: &r::Brep,
    out: &mut r::Brep,
    face: u32,
    edge: u32,
    reversed: bool,
    new: &[u32],
) -> Option<()> {
    let (_, _, forward) = use_in(rec, face, edge)?;
    let along = forward != reversed;
    let (li, at, _) = use_in(out, face, edge)?;
    let Some(Loop::Edges { edges: uses }) = out.faces.get_mut(face as usize)?.loops.get_mut(li)
    else {
        return None;
    };
    let mut run = Vec::new();
    for &edge in new {
        run.push(OrientedEdge {
            edge,
            forward: along,
            pcurve: bare_over(out.edges.get(edge as usize)?.interval).into(),
        });
    }
    if !along {
        run.reverse();
    }
    uses.splice(at..=at, run);
    Some(())
}

/// The faces the rounds make: each, what it is, and the flanks' definitions.
#[derive(Default)]
struct New {
    faces: Vec<u32>,
    made_as: Vec<Made>,
    flanks: Vec<Flank>,
}

/// Puts `rim`'s round into `out`: the faces it makes go to `made`, the uses it changes to
/// `touched`.
fn put(
    rec: &r::Brep,
    out: &mut r::Brep,
    rim: &Rim,
    made: &mut New,
    touched: &mut Vec<(u32, u32)>,
) -> Option<()> {
    let tol = solidcore::blend::exact_round::made_tolerance(rec.tolerance);
    let vertex = |out: &mut r::Brep, point| {
        let i = idx(out.vertices.len())?;
        out.vertices.push(Vertex {
            point,
            tolerance: tol,
        });
        Some(i)
    };
    let edge = |out: &mut r::Brep, curve: &solidcore::eval::Curve, interval, vertices| {
        let i = idx(out.edges.len())?;
        out.edges.push(Edge {
            curve: rc(curve.clone())?,
            nurbs: None,
            interval,
            vertices,
            tolerance: tol,
            uses: Vec::new(),
        });
        Some(i)
    };
    let round = &rim.round;
    let mut at = Vec::new();
    for &p in &round.vertices {
        at.push(vertex(out, p)?);
    }
    let mut made_edges = Vec::new();
    for e in &round.edges {
        let [a, b] = e.vertices;
        made_edges.push(edge(out, &e.curve, e.interval, [*at.get(a)?, *at.get(b)?])?);
    }
    let named = |list: &[usize]| -> Option<Vec<u32>> {
        list.iter().map(|&e| made_edges.get(e).copied()).collect()
    };
    for (((&v, o), corner), section) in rim
        .at
        .iter()
        .zip(&rim.opens)
        .zip(&round.end_vertices)
        .zip(&round.ends)
    {
        move_line_end(out, o.on_cap, v, *at.get(corner[0])?)?;
        move_line_end(out, o.on_side, v, *at.get(corner[1])?)?;
        touched.extend([
            (rim.cap, o.on_cap),
            (o.face, o.on_cap),
            (rim.wall, o.on_side),
            (o.face, o.on_side),
        ]);
        // the section's edges from the cap to the wall, each put in after the one before
        let mut before = o.on_cap;
        for e in named(section)? {
            insert_between(out, o.face, before, o.on_side, e)?;
            touched.push((o.face, e));
            before = e;
        }
    }
    for p in &round.pieces {
        let face = idx(out.faces.len())?;
        let mut uses = Vec::new();
        for u in &p.uses {
            let (edge, interval) = (*made_edges.get(u.edge)?, round.edges.get(u.edge)?.interval);
            let [a, b] = interval;
            // an end's section is no line of the net: its pcurve is left to the kernel
            let pcurve = if let Some([from, to]) = u.line {
                Curve2::Spline {
                    knots: vec![a, a, b, b],
                    points: vec![from, to],
                }
            } else {
                touched.push((face, edge));
                bare_over(interval)
            };
            uses.push(OrientedEdge {
                edge,
                forward: u.forward,
                pcurve: pcurve.into(),
            });
        }
        out.faces.push(Face {
            surface: record_surface(p.net.clone()).ok()?,
            nurbs: None,
            domain: p.domain,
            loops: vec![Loop::Edges { edges: uses }],
        });
        let shell = out.shells.iter_mut().find_map(|s| match s {
            Shell::Faces { faces, .. } if faces.iter().any(|o| o.face == rim.cap) => Some(faces),
            _ => None,
        })?;
        shell.push(OrientedFace {
            face,
            forward: p.forward,
        });
        made.faces.push(face);
        made.made_as.push(match &p.flank {
            Some(flank) => {
                made.flanks.push(flank.clone());
                Made::Flank {
                    cap: rim.cap,
                    flank: made.flanks.len() - 1,
                }
            }
            None => Made::Net,
        });
    }
    let (on_cap, on_wall) = (named(&round.on_cap)?, named(&round.on_wall)?);
    put_run(rec, out, rim.cap, rim.edge, round.reversed, &on_cap)?;
    put_run(rec, out, rim.wall, rim.edge, round.reversed, &on_wall)?;
    touched.extend(on_cap.iter().map(|&e| (rim.cap, e)));
    touched.extend(on_wall.iter().map(|&e| (rim.wall, e)));
    Some(())
}

/// The rounds of the rims `picked` at `radius`, where every one is built, one goes over a tip,
/// and they have room beside each other and the rest.
fn rims_with_room(
    watch: &Watch<'_>,
    input: &Input<'_>,
    picked: &[u32],
    radius: f64,
) -> Option<Vec<Rim>> {
    let rec = input.rec;
    let mut rims = Vec::new();
    let mut seen: Vec<u32> = Vec::new();
    for &e in picked {
        for v in rec.edges.get(e as usize)?.vertices {
            if seen.contains(&v) {
                return None;
            }
            seen.push(v);
        }
        rims.push(
            input
                .faces_of(e)?
                .into_iter()
                .find_map(|cap| rim_on(watch, input, e, cap, radius))?,
        );
    }
    // with no tip the ball fits: whatever refused the round is not this module's to answer
    let tipped = |r: &Rim| {
        r.round
            .pieces
            .iter()
            .any(solidcore::blend::exact_round::wall_tips::Piece::tip)
    };
    if !rims.iter().any(tipped) || !clear_of_each_other(watch, input, &rims, radius)? {
        return None;
    }
    Some(rims)
}

/// The record with the rims `picked` rounded at `radius`, or `None` where one is not of the
/// class, two share a vertex, no rim has a tip, or the rounds have no room.
fn round_rims(
    watch: &Watch<'_>,
    input: &Input<'_>,
    picked: &[u32],
    radius: f64,
) -> Option<Rounded> {
    let rec = input.rec;
    let rims = rims_with_room(watch, input, picked, radius)?;
    watch.go_on()?;
    if !clear(watch, input, &rims, radius)? {
        return None;
    }
    let mut out = rec.clone();
    let (mut made, mut touched) = (New::default(), Vec::new());
    for rim in &rims {
        put(rec, &mut out, rim, &mut made, &mut touched)?;
    }
    let changed: Vec<bool> = (0..out.edges.len())
        .map(|e| e >= rec.edges.len() || touched.iter().any(|&(_, t)| t as usize == e))
        .collect();
    let mut planes: Vec<u32> = touched
        .iter()
        .map(|&(f, _)| f)
        .filter(|&f| (f as usize) < rec.faces.len() && input.plane(f).is_some())
        .collect();
    planes.sort_unstable();
    planes.dedup();
    for &f in &planes {
        watch.go_on()?;
        let (plane, _) = input.plane(f)?;
        let mut face = out.faces.get(f as usize)?.clone();
        super::replane(
            &mut face,
            plane,
            &out.edges,
            &out.vertices,
            &changed,
            rec.tolerance,
            true,
        )?;
        *out.faces.get_mut(f as usize)? = face;
    }
    touched.retain(|(f, _)| !planes.contains(f));
    let mut rounded = finish(rec, out, &touched, &made.faces, made.made_as)?;
    rounded.flanks = made.flanks;
    Some(rounded)
}

/// [`round_rims`] on the kernel's body `b`, a copy the caller owns.
fn rims_on(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    radius: f64,
) -> solidcore::Result<Option<(Brep, Vec<FaceId>)>> {
    let (rec, order) = match solidcore_convert::brep::to_record(k, b) {
        Ok(x) => x,
        Err(solidcore_convert::brep::Unsupported::Kernel(e)) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let at: Option<Vec<u32>> = picked
        .iter()
        .map(|e| order.edges.iter().position(|x| x == e).and_then(idx))
        .collect();
    let (Some(at), Some(input)) = (at, read(&rec)) else {
        return Ok(None);
    };
    let watch = Watch::new(k);
    let rounded = round_rims(&watch, &input, &at, radius);
    let Some(rounded) = watch.finish(rounded)? else {
        return Ok(None);
    };
    on_kernel(k, b, &order, &rounded)
}

/// Whether `edges` (by `order`, else the body's own) can be rims this module rounds, read on
/// the kernel B-rep before anything is copied: each a curve that is no line, between two faces,
/// one of them a plane and the other not. Only a sieve: the build decides.
pub(crate) fn may_be_rims(
    body: &crate::Body,
    order: Option<&crate::Order>,
    edges: &[usize],
) -> bool {
    use solidcore::curve::curve::{Curve, CurveKind};
    use solidcore::surface::surface::SurfaceKind;
    use solidcore::topology::{edge, face};
    crate::session::read_locked(body, |b| {
        let b: &Brep = b;
        let own;
        let ids: &[EdgeId] = if let Some(o) = order {
            &o.edges
        } else {
            own = b.edge_list().to_vec();
            &own
        };
        edges.iter().all(|&i| {
            let Some(&e) = ids.get(i) else {
                return false;
            };
            let curved = edge::curve(b, e)
                .ok()
                .flatten()
                .map(Curve::kind)
                .is_some_and(|k| !matches!(k, CurveKind::Line(_)));
            let planes = solidcore::query::edge::edge_faces(b, e).map_or(0, |faces| {
                let plane = |&f: &FaceId| {
                    face::p2::surface(b, f)
                        .ok()
                        .flatten()
                        .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)))
                };
                if faces.len() == 2 {
                    faces.iter().filter(|f| plane(f)).count()
                } else {
                    0
                }
            });
            curved && planes == 1
        })
    })
}

/// What [`largest`] found on a body, kept with it while nothing has changed it
/// ([`crate::Body::tip_room`]): an application asks for one refused round several times over,
/// turning its corners another way each time, and its rims have the same room every time.
#[derive(Debug, Clone)]
pub(crate) struct TipRoom {
    /// The picked edges in the body's record, and the radii asked for and refused under.
    picked: Vec<u32>,
    sizes: [u64; 2],
    largest: Option<f64>,
}

/// The most work [`largest`] does for one refusal, in distances between two points taken: about
/// two seconds of it. A search that needs more finds nothing, and the refusal is left as it was.
const SEARCH_WORK: usize = 1 << 29;

/// The largest radius under `asked`, and over `fits`, whose round of `edges` has room here, by
/// the geometry alone: the sizes a search for the largest that fits takes
/// ([`crate::fit_step`]), halved between one with room and one without. `None` where none is
/// found, or the edges are not of this module's class. Nothing is built.
///
/// # Errors
/// A stop.
pub(crate) fn largest(
    body: &crate::Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    asked: f64,
    fits: f64,
) -> crate::Result<Option<f64>> {
    let (copy, ids, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped.edges), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    crate::session::with_body("blend_wall_tips_fit", &copy, |k, b| {
        let ids = ids.unwrap_or_else(|| b.edge_list().to_vec());
        let Some(picked) = edges
            .iter()
            .map(|&i| ids.get(i).copied())
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(None);
        };
        let (rec, order) = match solidcore_convert::brep::to_record(k, b) {
            Ok(x) => x,
            Err(solidcore_convert::brep::Unsupported::Kernel(e)) if e.is_cancelled() => {
                return Err(e)
            }
            Err(_) => return Ok(None),
        };
        let at: Option<Vec<u32>> = picked
            .iter()
            .map(|e| order.edges.iter().position(|x| x == e).and_then(idx))
            .collect();
        let (Some(at), Some(input)) = (at, read(&rec)) else {
            return Ok(None);
        };
        let sizes = [asked.to_bits(), fits.to_bits()];
        if let Some(known) = body
            .tip_room(seen)
            .filter(|l| l.sizes == sizes && l.picked == at)
        {
            return Ok(known.largest);
        }
        // the record is made once, for the size found: how the body's other parts leave room for
        // the rounds is told without it
        let watch = Watch::limited(k, SEARCH_WORK);
        let largest = largest_with_room(
            asked,
            fits,
            |r| rims_with_room(&watch, &input, &at, r).is_some(),
            |r| {
                rims_with_room(&watch, &input, &at, r)
                    .and_then(|rims| clear(&watch, &input, &rims, r))
                    == Some(true)
            },
        );
        // (a stop's answer is none, and so is that of a search that ran out of work: the size it
        // was at is not known to be the largest)
        let largest = watch.finish(largest)?;
        let watch = Watch::new(k);
        let made = largest.filter(|&r| round_rims(&watch, &input, &at, r).is_some());
        let largest = watch.finish(made)?;
        body.keep_tip_room(
            seen,
            TipRoom {
                picked: at,
                sizes,
                largest,
            },
        );
        Ok(largest)
    })
}

/// The round of `edges` (indices into `order`'s edges, or the body's own) at `radius` on
/// `body` where they are rims of this module's class. The body takes the result and the
/// round's faces are returned, or `Ok(None)`, the body untouched, as [`super::chain::try_chain`].
///
/// # Errors
/// [`crate::Error::ChangedMeanwhile`] and a stop, as [`super::chain::try_chain`].
pub(crate) fn try_wall_tips(
    body: &crate::Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    radius: f64,
    contract: crate::body::Contract,
    judge: Option<crate::body::FinishJudge>,
) -> crate::Result<Option<Vec<usize>>> {
    super::chain::unless_stopped(round_built(
        body,
        order,
        edges,
        contract,
        judge,
        |k, b, picked| rims_on(k, b, picked, radius),
    ))
}
