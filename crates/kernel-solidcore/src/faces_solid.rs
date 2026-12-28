//! A closed solid given as its faces ([`faces::Solid`], made by Convert Mesh's Reconstruct fitting
//! in `solidcraft-feature-mesh-fit`) built into a body. For now its faces are written as STEP entities with
//! solidcore-step's writer and read back with SolidCraft's own STEP import, so the body is made and
//! checked like any imported part; the kernel layer's own builder will replace that round trip.

use std::collections::HashMap;

use cad_geom::rim_starts::{Band, Rim, line_up_starts};
use solidcore_step::geom::{BSplineCurve, Curve, CurveForm, KnotSpec, Logical, Placement, Surface};
use solidcore_step::p21::Param;
use solidcore_step::topology::MAX_FACES;
use solidcore_step::write::{GeomWriter, Writer};
use solidcraft_kernel_api::faces::{self, Frame};

use crate::body::Body;
use crate::{KernelError, Result};

/// The body of `solid`.
///
/// # Errors
/// A solid that names an edge or vertex it does not have, has a coordinate that is not finite, does
/// not close, is too large for the round trip ([`few_enough`], [`fits_the_reader`]), that the STEP import does
/// not accept as one body, or that SMLib's check fails beyond its warnings ([`usable`]).
pub fn solid_from_faces(solid: &faces::Solid) -> Result<Body> {
    few_enough(solid.faces.len() + solid.voids.iter().map(|v| v.faces.len()).sum::<usize>())?;
    let step = crate::guard("building a solid from its faces", || step_text(solid))?;
    fits_the_reader(step.len(), crate::step_max_bytes())?;
    let read = crate::step_in::step_import(&step)?;
    let mut bodies = read.bodies.into_iter();
    match (bodies.next(), bodies.next()) {
        (Some(one), None) if one.closed => usable(one.body),
        (Some(_), None) => Err(KernelError::Invalid("the solid's faces do not close: an edge is used by one face only".into())),
        (None, _) => Err(KernelError::Failed(format!("the solid's faces did not make a body: {}", read.warnings.join("; ")))),
        (Some(_), Some(_)) => Err(KernelError::Failed("the solid's faces made several bodies".into())),
    }
}

/// `body` when SMLib's check passes it, fails only warning tests of its curves, or does not run
/// on it (a check that cannot run is no failure: the import keeps such a part too). A body that
/// fails any other test (a face whose edges partly coincide, an edge beside a face's seam) is
/// refused here, naming the tests, with the Standard method as the way round: the modelling
/// features after Convert Mesh (a split, a cut), and Repair Part, refuse it anyway (#31225). The
/// import has run this check and keeps it with the body ([`crate::step_import`] waits for it),
/// so it is not run again here. Work that was stopped stops here too.
fn usable(body: Body) -> Result<Body> {
    match crate::validation::failing_check(&body) {
        Ok(crate::validation::Checked::Failed(failure)) if crate::validation::fails_beyond_warnings(&failure) => Err(KernelError::Invalid(format!(
            "the reconstructed solid fails SMLib's check, so modelling features would refuse it ({failure}): convert the mesh with the Standard method instead"
        ))),
        Err(stopped) if crate::watch::cancelled() || solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) => Err(stopped),
        _ => Ok(body),
    }
}

/// The most faces the STEP reader takes in one solid ([`MAX_FACES`]). More are refused here, before
/// they are written out and read back, naming the limit and the way round (#36314): the reader left
/// the whole shell out, and the refusal then spoke of a STEP import with no bodies.
fn few_enough(faces: usize) -> Result<()> {
    if faces <= MAX_FACES {
        return Ok(());
    }
    Err(KernelError::Failed(format!(
        "the reconstructed solid has too many faces to build ({faces} faces, at most {MAX_FACES}): reduce the mesh first (Reduce Mesh), then convert it"
    )))
}

/// The faces written out (`bytes` of STEP text) must fit what the STEP reader takes now, `limit`
/// ([`crate::step_max_bytes`]: the parser's default, or the larger Largest file to open). A dense
/// mesh's Reconstruct can fit more faces than that (#29105): the refusal says so in Convert Mesh's
/// terms, with the way round, rather than the reader's "STEP file too large", since the user
/// opened no STEP file. The reader's limit is kept: it bounds the memory the read takes.
fn fits_the_reader(bytes: usize, limit: usize) -> Result<()> {
    if bytes <= limit {
        return Ok(());
    }
    let mb = |b: usize| b.div_ceil(1 << 20);
    Err(KernelError::Failed(format!(
        "the reconstructed solid has too many faces to build ({} MB of faces, at most {} MB): reduce the mesh first (Reduce Mesh), then convert it",
        mb(bytes),
        mb(limit)
    )))
}

fn s(text: &str) -> Param {
    Param::Str(text.to_string())
}

fn r(id: u64) -> Param {
    Param::Ref(id)
}

fn refs(ids: &[u64]) -> Param {
    Param::List(ids.iter().map(|i| r(*i)).collect())
}

fn logical(v: bool) -> Param {
    Param::Enum(if v { "T" } else { "F" }.into())
}

fn placement(f: &Frame) -> Placement {
    Placement { origin: f.origin, axis: f.axis, ref_direction: f.ref_dir }
}

fn curve(c: &faces::Curve) -> Curve {
    match c {
        faces::Curve::Line { origin, dir, length } => Curve::Line { origin: *origin, direction: *dir, magnitude: *length },
        faces::Curve::Circle { frame, radius } => Curve::Circle { position: placement(frame), radius: *radius },
        faces::Curve::BSpline { degree, control, knots } => {
            // STEP lists each distinct knot once, with how many times it counts.
            let (mut distinct, mut multiplicities): (Vec<f64>, Vec<usize>) = (Vec::new(), Vec::new());
            for &k in knots {
                match (distinct.last(), multiplicities.last_mut()) {
                    (Some(&last), Some(m)) if last == k => *m += 1,
                    _ => {
                        distinct.push(k);
                        multiplicities.push(1);
                    }
                }
            }
            Curve::BSpline(Box::new(BSplineCurve {
                degree: *degree,
                points: control.clone(),
                weights: None,
                knots: distinct,
                multiplicities,
                form: CurveForm::Unspecified,
                closed: Logical::False,
                self_intersect: Logical::False,
                knot_spec: KnotSpec::Unspecified,
            }))
        }
    }
}

fn surface(f: &faces::Surface) -> Surface {
    match f {
        faces::Surface::Plane { frame } => Surface::Plane { position: placement(frame) },
        faces::Surface::Cylinder { frame, radius } => Surface::Cylinder { position: placement(frame), radius: *radius },
        faces::Surface::Cone { frame, radius, half_angle } => Surface::Cone { position: placement(frame), radius: *radius, semi_angle: *half_angle },
        faces::Surface::Sphere { frame, radius } => Surface::Sphere { position: placement(frame), radius: *radius },
        faces::Surface::Torus { frame, major, minor } => Surface::Torus { position: placement(frame), major_radius: *major, minor_radius: *minor },
    }
}

/// What is wrong with a solid's faces.
fn broken(what: &str) -> KernelError {
    KernelError::Invalid(format!("the solid's faces {what}"))
}

/// The solid as an AP214 exchange file: one MANIFOLD_SOLID_BREP (a BREP_WITH_VOIDS when it has
/// hollows, each an ORIENTED_CLOSED_SHELL turned round), every face an ADVANCED_FACE on its
/// surface, every edge an EDGE_CURVE on its line, circle or B-spline, in millimetres and radians,
/// with the coarsest tolerance of its shells as the context's accuracy.
fn step_text(b: &faces::Solid) -> Result<String> {
    let tolerance = b.voids.iter().fold(b.tolerance, |t, v| t.max(v.tolerance));
    let mut w = Writer::new();
    let app = w.add_distinct("APPLICATION_CONTEXT", &[s("automotive design")]);
    w.add_distinct("APPLICATION_PROTOCOL_DEFINITION", &[s("international standard"), s("automotive_design"), Param::Int(2000), r(app)]);
    let pctx = w.add_distinct("PRODUCT_CONTEXT", &[s(""), r(app), s("mechanical")]);
    let pdctx = w.add_distinct("PRODUCT_DEFINITION_CONTEXT", &[s("part definition"), r(app), s("design")]);
    let prod = w.add_distinct("PRODUCT", &[s("Solid"), s("Solid"), s(""), refs(&[pctx])]);
    let pdf = w.add_distinct("PRODUCT_DEFINITION_FORMATION", &[s(""), s(""), r(prod)]);
    let pd = w.add_distinct("PRODUCT_DEFINITION", &[s("design"), s(""), r(pdf), r(pdctx)]);
    let pds = w.add_distinct("PRODUCT_DEFINITION_SHAPE", &[s(""), s(""), r(pd)]);
    let mm = w.add_complex(&[
        ("LENGTH_UNIT", vec![]),
        ("NAMED_UNIT", vec![Param::Derived]),
        ("SI_UNIT", vec![Param::Enum("MILLI".into()), Param::Enum("METRE".into())]),
    ]);
    let rad = w.add_complex(&[
        ("NAMED_UNIT", vec![Param::Derived]),
        ("PLANE_ANGLE_UNIT", vec![]),
        ("SI_UNIT", vec![Param::Null, Param::Enum("RADIAN".into())]),
    ]);
    let sr = w.add_complex(&[
        ("NAMED_UNIT", vec![Param::Derived]),
        ("SI_UNIT", vec![Param::Null, Param::Enum("STERADIAN".into())]),
        ("SOLID_ANGLE_UNIT", vec![]),
    ]);
    let unc = w.add_distinct(
        "UNCERTAINTY_MEASURE_WITH_UNIT",
        &[Param::Typed("LENGTH_MEASURE".into(), vec![Param::Real(tolerance)]), r(mm), s("distance_accuracy_value"), s("confusion accuracy")],
    );
    let ctx = w.add_complex(&[
        ("GEOMETRIC_REPRESENTATION_CONTEXT", vec![Param::Int(3)]),
        ("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT", vec![refs(&[unc])]),
        ("GLOBAL_UNIT_ASSIGNED_CONTEXT", vec![refs(&[mm, rad, sr])]),
        ("REPRESENTATION_CONTEXT", vec![s("3D"), s("3D")]),
    ]);
    let outside = closed_shell(&mut w, b)?;
    let solid = if b.voids.is_empty() {
        w.add_distinct("MANIFOLD_SOLID_BREP", &[s(""), r(outside)])
    } else {
        let mut hollows = Vec::with_capacity(b.voids.len());
        for v in &b.voids {
            // A solid inside a hollow is a body of its own, which this file has no place for.
            if !v.voids.is_empty() {
                return Err(broken("have a hollow with a hollow of its own"));
            }
            let shell = closed_shell(&mut w, v)?;
            hollows.push(w.add_distinct("ORIENTED_CLOSED_SHELL", &[s(""), Param::Derived, r(shell), logical(false)]));
        }
        w.add_distinct("BREP_WITH_VOIDS", &[s(""), r(outside), refs(&hollows)])
    };
    let origin = GeomWriter::new(&mut w).placement(&Placement { origin: [0.0; 3], axis: [0.0, 0.0, 1.0], ref_direction: [1.0, 0.0, 0.0] });
    let rep = w.add_distinct("ADVANCED_BREP_SHAPE_REPRESENTATION", &[s(""), refs(&[solid, origin]), r(ctx)]);
    w.add_distinct("SHAPE_DEFINITION_REPRESENTATION", &[r(pds), r(rep)]);
    if w.non_finite() > 0 {
        return Err(broken("have a coordinate that is not a finite number"));
    }
    Ok(w.file("Solid.step", "AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }"))
}

/// How many times the solid's tolerance the start of a closed circle may move along it
/// ([`lined_up`]): past the fit's own error, so that no seam ends beside a start it just missed.
const START_ROOM: f64 = 10.0;

/// The closed circular edges of `b` that start elsewhere on their circles than given, so that the
/// seam of every cylinder, cone and torus lies in its face ([`line_up_starts`]). A fit puts the
/// circles and the surfaces of a turned part a little beside each other, and a seam from one given
/// start to the next then fails SMLib's check ("Face Near missing Seam", #36008). Only a start
/// that nothing but its own circle uses may move.
/// Pinned by `a_disc_whose_rims_the_fit_put_beside_its_axis_is_built`.
fn lined_up(b: &faces::Solid) -> HashMap<usize, Rim> {
    let mut ends = vec![0_usize; b.vertices.len()];
    for v in b.edges.iter().flat_map(|e| [e.start, e.end]) {
        if let Some(n) = ends.get_mut(v) {
            *n += 1;
        }
    }
    let mut rims = Vec::new();
    // The edge each rim is, and the rim each edge is.
    let (mut edge_of, mut rim_of) = (Vec::new(), HashMap::new());
    for (i, e) in b.edges.iter().enumerate() {
        if let faces::Curve::Circle { frame, radius } = &e.curve
            && e.start == e.end
            && ends.get(e.start) == Some(&2)
        {
            rim_of.insert(i, rims.len());
            edge_of.push(i);
            rims.push(Rim { centre: frame.origin, axis: frame.axis, radius: *radius, start: frame.ref_dir });
        }
    }
    let bands: Vec<Band> = b
        .faces
        .iter()
        .filter_map(|f| {
            let (faces::Surface::Cylinder { frame, .. } | faces::Surface::Cone { frame, .. } | faces::Surface::Torus { frame, .. }) = &f.surface
            else {
                return None;
            };
            let on = |l: &Vec<(usize, bool)>| if let [(e, _)] = l.as_slice() { rim_of.get(e).copied() } else { None };
            let rims: Vec<usize> = f.loops.iter().filter_map(on).collect();
            (rims.len() > 1).then_some(Band { origin: frame.origin, axis: frame.axis, rims })
        })
        .collect();
    let given = rims.clone();
    line_up_starts(&mut rims, &bands, START_ROOM * b.tolerance);
    edge_of.into_iter().zip(rims.into_iter().zip(given)).filter(|(_, (now, was))| now != was).map(|(i, (now, _))| (i, now)).collect()
}

/// The faces of `b` as a CLOSED_SHELL, normals out of it: its entity.
fn closed_shell(w: &mut Writer, b: &faces::Solid) -> Result<u64> {
    let moved = lined_up(b);
    // Each vertex's entity, written when an edge first reaches it.
    let mut vertex = vec![None; b.vertices.len()];
    let mut edges = Vec::with_capacity(b.edges.len());
    for (i, e) in b.edges.iter().enumerate() {
        let rim = moved.get(&i);
        let mut ends = [0; 2];
        for (end, v) in ends.iter_mut().zip([e.start, e.end]) {
            let slot = vertex.get_mut(v).ok_or_else(|| broken("name a vertex they do not have"))?;
            *end = match *slot {
                Some(id) => id,
                None => {
                    let given = b.vertices.get(v).copied().ok_or_else(|| broken("name a vertex they do not have"))?;
                    let p = rim.map_or(given, Rim::point);
                    let pt = GeomWriter::new(w).point(p);
                    let id = w.add_distinct("VERTEX_POINT", &[s(""), r(pt)]);
                    *slot = Some(id);
                    id
                }
            };
        }
        let mut on = curve(&e.curve);
        if let (Some(rim), Curve::Circle { position, .. }) = (rim, &mut on) {
            position.ref_direction = rim.start;
        }
        let c = GeomWriter::new(w).curve(&on);
        edges.push(w.add_distinct("EDGE_CURVE", &[s(""), r(ends[0]), r(ends[1]), r(c), logical(true)]));
    }
    let mut shell = Vec::with_capacity(b.faces.len());
    for f in &b.faces {
        let sf = GeomWriter::new(w).surface(&surface(&f.surface));
        let mut bounds = Vec::with_capacity(f.loops.len());
        for lp in &f.loops {
            let mut oriented = Vec::with_capacity(lp.len());
            for &(e, forward) in lp {
                let edge = edges.get(e).copied().ok_or_else(|| broken("name an edge they do not have"))?;
                oriented.push(w.add_distinct("ORIENTED_EDGE", &[s(""), Param::Derived, Param::Derived, r(edge), logical(forward)]));
            }
            let lid = w.add_distinct("EDGE_LOOP", &[s(""), refs(&oriented)]);
            bounds.push(w.add_distinct("FACE_BOUND", &[s(""), r(lid), logical(true)]));
        }
        shell.push(w.add_distinct("ADVANCED_FACE", &[s(""), refs(&bounds), r(sf), logical(f.same_sense)]));
    }
    Ok(w.add_distinct("CLOSED_SHELL", &[s(""), refs(&shell)]))
}

#[cfg(test)]
#[path = "faces_solid_tests.rs"]
mod tests;
