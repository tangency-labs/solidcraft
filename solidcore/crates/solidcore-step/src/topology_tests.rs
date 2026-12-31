//! STEP topology into schema 4: small solids written here entity by entity (boxes, a cylinder
//! with its seam, a plate with a through hole, sheets, a void, faces and edges written against
//! their geometry's sense), each read, validated, spot-checked and its faces' sides checked
//! against the material; hostile files are errors, never panics. Expected values are analytic.

use std::fmt::Write as _;

use super::*;
use crate::assembly::{OPEN_DOMAIN_SPAN, face_domain, onto_form, onto_knots, onto_seam, seams};
use crate::p21;
use crate::write::{GeomWriter, Writer};
use solidcore::math::det;
use solidcore_ops::pcurve::TrimFace;
use solidcore_record::brep::{Curve2, EdgeUseRef, Face, Loop, Region, Shell};

type V = [f64; 3];

fn real(x: f64) -> String {
    format!("{x:.17E}")
}
fn sub3(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn len3(a: V) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}
fn neg(a: V) -> V {
    [-a[0], -a[1], -a[2]]
}

/// Writes a STEP data section one entity at a time.
#[derive(Default)]
struct W {
    s: String,
    n: u64,
}

impl W {
    fn add(&mut self, body: impl AsRef<str>) -> u64 {
        self.n += 1;
        let _ = writeln!(self.s, "#{}={};", self.n, body.as_ref());
        self.n
    }
    fn pt(&mut self, p: V) -> u64 {
        self.add(format!("CARTESIAN_POINT('',({},{},{}))", real(p[0]), real(p[1]), real(p[2])))
    }
    fn dir(&mut self, d: V) -> u64 {
        self.add(format!("DIRECTION('',({},{},{}))", real(d[0]), real(d[1]), real(d[2])))
    }
    fn axis(&mut self, o: V, z: V, x: V) -> u64 {
        let (o, z, x) = (self.pt(o), self.dir(z), self.dir(x));
        self.add(format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})"))
    }
    fn vertex(&mut self, p: V) -> u64 {
        let p = self.pt(p);
        self.add(format!("VERTEX_POINT('',#{p})"))
    }
    /// A line edge from `a` to `b`; with `same_sense` false its LINE runs from b to a.
    fn line_edge(&mut self, (va, pa): (u64, V), (vb, pb): (u64, V), same_sense: bool, magnitude: f64) -> u64 {
        let (o, d) = if same_sense { (pa, sub3(pb, pa)) } else { (pb, sub3(pa, pb)) };
        let (o, d) = (self.pt(o), self.dir(d));
        let v = self.add(format!("VECTOR('',#{d},{})", real(magnitude)));
        let l = self.add(format!("LINE('',#{o},#{v})"));
        self.add(format!("EDGE_CURVE('',#{va},#{vb},#{l},{})", b(same_sense)))
    }
    fn circle(&mut self, c: V, z: V, x: V, r: f64) -> u64 {
        let a = self.axis(c, z, x);
        self.add(format!("CIRCLE('',#{a},{})", real(r)))
    }
    fn oe(&mut self, edge: u64, orientation: bool) -> u64 {
        self.add(format!("ORIENTED_EDGE('',*,*,#{edge},{})", b(orientation)))
    }
    fn bound(&mut self, oes: &[u64], outer: bool, orientation: bool) -> u64 {
        let l = self.add(format!("EDGE_LOOP('',({}))", list(oes)));
        self.add(format!("{}('',#{l},{})", if outer { "FACE_OUTER_BOUND" } else { "FACE_BOUND" }, b(orientation)))
    }
    fn plane(&mut self, o: V, z: V, x: V) -> u64 {
        let a = self.axis(o, z, x);
        self.add(format!("PLANE('',#{a})"))
    }
    fn face(&mut self, bounds: &[u64], surface: u64, same_sense: bool) -> u64 {
        self.add(format!("ADVANCED_FACE('',({}),#{surface},{})", list(bounds), b(same_sense)))
    }
    /// The file: millimetres, radians, an uncertainty of 1e-7 mm, every item in one
    /// representation.
    fn file(self, items: &[u64]) -> p21::Exchange {
        self.file_with_uncertainty(items, 1e-7)
    }

    /// [`W::file`] with the file's uncertainty `uncertainty` (mm).
    fn file_with_uncertainty(self, items: &[u64], uncertainty: f64) -> p21::Exchange {
        parse(&self.data_with_uncertainty(items, uncertainty))
    }

    fn data_with_uncertainty(mut self, items: &[u64], uncertainty: f64) -> String {
        let l = self.add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
        let a = self.add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))");
        let s = self.add("(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT())");
        let u = self.add(format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE({}),#{l},'distance_accuracy_value','')", real(uncertainty)));
        let c = self.add(format!(
            "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{u}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{l},#{a},#{s}))REPRESENTATION_CONTEXT('',''))"
        ));
        self.add(format!("ADVANCED_BREP_SHAPE_REPRESENTATION('',({}),#{c})", list(items)));
        self.s
    }
}

fn parse(data: &str) -> p21::Exchange {
    let t = format!("ISO-10303-21;\nHEADER;FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;\nDATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n");
    match p21::parse(&t) {
        Ok(ex) => ex,
        Err(e) => panic!("{e}\n{t}"),
    }
}

fn b(x: bool) -> &'static str {
    if x { ".T." } else { ".F." }
}
fn list(ids: &[u64]) -> String {
    ids.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(",")
}

/// How a box is written.
#[derive(Clone, Copy, Default)]
struct BoxStyle {
    /// Every other face on a plane facing into the box, with same_sense .F.
    flip_faces: bool,
    /// Every other edge with same_sense .F. (its line running from its end to its start).
    flip_edges: bool,
    /// Every face's bound written the other way round with orientation .F.
    flip_bounds: bool,
    /// One face's same_sense written wrong (its plane facing in, same_sense .T.).
    wrong_face: bool,
    /// One edge's same_sense written wrong (its line running from start to end, same_sense .F.).
    wrong_edge: bool,
    /// Every edge a second face uses is written again for that face, as an EDGE_CURVE of its own
    /// on the same two vertices: on the first one's LINE (`Some(0.0)`), or on a LINE of its own
    /// whose origin lies the given distance off.
    twin_edges: Option<f64>,
    /// The first edge starts at a second VERTEX_POINT at its first corner's point, not at the
    /// corner's own vertex, moved by the given distance along x (0 for the same point).
    dup_vertex: Option<f64>,
    /// The first edge (along y at x = lo, z = hi) written as a cubic B-spline whose poles run
    /// `off` mm along -x from the edge's line, its two inner poles a further `bow` mm along -x (a
    /// straight line `off` from the edge when `bow` is 0), evenly from `from` to `to` along the
    /// edge (0 at its start vertex, 1 at its end vertex: `[0, 1]` runs from vertex to vertex).
    spline_edge: Option<(f64, f64, [f64; 2])>,
    /// The first edge of a box is a cubic B-spline whose four poles lie on the edge's line, this far
    /// along it (0 at its start vertex, 1 at its end vertex).
    spline_poles: Option<[f64; 4]>,
    /// The LINE starts this distance behind its edge, with unit direction.
    far_line: Option<f64>,
}

/// The box from `lo` to `hi`: its faces (outward normals) and its top and bottom faces'
/// extra inner bounds' places (written by `inner`, given the face's axis sign).
fn box_faces(w: &mut W, lo: V, hi: V, style: BoxStyle, inner: &mut dyn FnMut(&mut W, f64) -> Vec<u64>) -> Vec<u64> {
    let corner = |i: usize| [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }];
    let vs: Vec<(u64, V)> = (0..8).map(|i| (w.vertex(corner(i)), corner(i))).collect();
    let mut edges: std::collections::HashMap<(usize, usize), u64> = Default::default();
    let mut faces = Vec::new();
    let mut count = 0;
    for a in 0..3 {
        for side in [false, true] {
            let (bx, cx) = ((a + 1) % 3, (a + 2) % 3);
            let bit = |axis: usize| 1usize << axis;
            let base = if side { bit(a) } else { 0 };
            let mut ring = [base, base | bit(bx), base | bit(bx) | bit(cx), base | bit(cx)];
            if !side {
                ring.reverse();
            }
            let mut oes = Vec::new();
            for k in 0..4 {
                let (p, q) = (ring[k], ring[(k + 1) % 4]);
                let key = (p.min(q), p.max(q));
                let e = match edges.get(&key) {
                    Some(e) if style.twin_edges.is_some() => {
                        let line = w.s.lines().find(|l| l.starts_with(&format!("#{e}="))).map(str::to_string).unwrap_or_default();
                        let body = line.split_once('=').map(|(_, b)| b.trim_end_matches(';').to_string()).unwrap_or_default();
                        match style.twin_edges {
                            Some(off) if off != 0.0 => {
                                let (va, pa) = vs[key.0];
                                let (vb, pb) = vs[key.1];
                                w.line_edge((va, [pa[0] + off, pa[1], pa[2]]), (vb, pb), true, 1.0)
                            }
                            _ => w.add(body),
                        }
                    }
                    Some(e) => *e,
                    None => {
                        let n = edges.len();
                        let flip = style.flip_edges && n % 2 == 1;
                        let e = if style.wrong_edge && n == 3 {
                            // Its line runs from start to end, but it says it runs against it.
                            let (va, pa) = vs[key.0];
                            let (vb, pb) = vs[key.1];
                            let (o, d) = (w.pt(pa), w.dir(sub3(pb, pa)));
                            let v = w.add(format!("VECTOR('',#{d},1.)"));
                            let l = w.add(format!("LINE('',#{o},#{v})"));
                            w.add(format!("EDGE_CURVE('',#{va},#{vb},#{l},.F.)"))
                        } else if let Some((off, bow, [from, to])) = style.spline_edge.filter(|_| n == 0) {
                            let (va, pa) = vs[key.0];
                            let (vb, pb) = vs[key.1];
                            let poles: Vec<u64> = (0..4)
                                .map(|k| {
                                    let t = from + (to - from) * f64::from(k) / 3.0;
                                    let x = off + if k == 1 || k == 2 { bow } else { 0.0 };
                                    w.pt([pa[0] + t * (pb[0] - pa[0]) - x, pa[1] + t * (pb[1] - pa[1]), pa[2] + t * (pb[2] - pa[2])])
                                })
                                .collect();
                            let c = w
                                .add(format!("B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.)", list(&poles)));
                            w.add(format!("EDGE_CURVE('',#{va},#{vb},#{c},.T.)"))
                        } else if let Some(along) = style.spline_poles.filter(|_| n == 0) {
                            let ((va, pa), (vb, pb)) = (vs[key.0], vs[key.1]);
                            let poles = along.map(|t| w.pt(std::array::from_fn(|i| pa[i] + t * (pb[i] - pa[i]))));
                            let c = w
                                .add(format!("B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.)", list(&poles)));
                            w.add(format!("EDGE_CURVE('',#{va},#{vb},#{c},.T.)"))
                        } else if let Some(off) = style.dup_vertex.filter(|_| n == 0) {
                            let at = [vs[key.0].1[0] + off, vs[key.0].1[1], vs[key.0].1[2]];
                            let twin = (w.vertex(at), at);
                            w.line_edge(twin, vs[key.1], !flip, 1.0)
                        } else if let Some(far) = style.far_line {
                            let (va, pa) = vs[key.0];
                            let (vb, pb) = vs[key.1];
                            let direction = sub3(pb, pa);
                            let length = len3(direction);
                            let origin = std::array::from_fn(|i| pa[i] - far * direction[i] / length);
                            let (o, d) = (w.pt(origin), w.dir(direction));
                            let v = w.add(format!("VECTOR('',#{d},1.)"));
                            let l = w.add(format!("LINE('',#{o},#{v})"));
                            w.add(format!("EDGE_CURVE('',#{va},#{vb},#{l},.T.)"))
                        } else {
                            w.line_edge(vs[key.0], vs[key.1], !flip, if n.is_multiple_of(3) { 1.0 } else { 2.5 })
                        };
                        edges.insert(key, e);
                        e
                    }
                };
                oes.push(w.oe(e, p == key.0));
            }
            let mut normal = [0.0; 3];
            normal[a] = if side { 1.0 } else { -1.0 };
            let mut x = [0.0; 3];
            x[bx] = 1.0;
            let center = {
                let mut c = [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]), 0.5 * (lo[2] + hi[2])];
                c[a] = if side { hi[a] } else { lo[a] };
                c
            };
            let mut bounds = if style.flip_bounds {
                let rev: Vec<u64> = oes
                    .iter()
                    .rev()
                    .map(|&oe| {
                        // The same edges, the other way round.
                        let line = w.s.lines().find(|l| l.starts_with(&format!("#{oe}="))).map(str::to_string).unwrap_or_default();
                        let flipped = if line.ends_with(".T.);") { line.replace(".T.);", ".F.);") } else { line.replace(".F.);", ".T.);") };
                        let body = flipped.split_once('=').map(|(_, b)| b.trim_end_matches(';').to_string()).unwrap_or_default();
                        w.add(body)
                    })
                    .collect();
                vec![w.bound(&rev, true, false)]
            } else {
                vec![w.bound(&oes, true, true)]
            };
            if a == 2 {
                bounds.extend(inner(w, normal[2]));
            }
            let flip = style.flip_faces && count % 2 == 1;
            let wrong = style.wrong_face && count == 4;
            let plane = w.plane(center, if flip || wrong { neg(normal) } else { normal }, x);
            faces.push(w.face(&bounds, plane, !flip));
            count += 1;
        }
    }
    faces
}

fn closed_shell(w: &mut W, faces: &[u64]) -> u64 {
    w.add(format!("CLOSED_SHELL('',({}))", list(faces)))
}

fn one_solid(ex: &p21::Exchange) -> Solid {
    let r = read_solids(ex);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.solids.len(), 1);
    let s = r.solids.into_iter().next().unwrap();
    solidcore_ops::record_check::validate(&s.brep).unwrap();
    solidcore_ops::record_check::agreement(&s.brep).unwrap();
    s
}

/// [`one_solid`] of a file read with `trims` to make the pcurves that have no closed form.
fn one_solid_with(ex: &p21::Exchange, trims: &dyn Trims) -> Solid {
    let r = read_solids_with(ex, trims);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.solids.len(), 1);
    let s = r.solids.into_iter().next().unwrap();
    solidcore_ops::record_check::validate(&s.brep).unwrap();
    solidcore_ops::record_check::agreement(&s.brep).unwrap();
    s
}

fn counts(b: &Brep) -> [usize; 5] {
    [b.regions.len(), b.shells.len(), b.faces.len(), b.edges.len(), b.vertices.len()]
}

/// Each oriented face of each shell: a point inside it and its normal there in that shell.
fn sides(b: &Brep) -> Vec<(usize, V, V)> {
    let mut out = Vec::new();
    for (si, s) in b.shells.iter().enumerate() {
        let Shell::Faces { faces, .. } = s else { continue };
        for of in faces {
            let f = &b.faces[of.face as usize];
            let eval = SurfaceEval::new(&f.surface).unwrap();
            // Inside the outer loop: its first use's middle, nudged to its left.
            let Loop::Edges { edges } = &f.loops[0] else { panic!("outer vertex loop") };
            let u = &edges[0];
            let [t0, t1] = u.pcurve.interval().unwrap();
            let m = 0.5 * (t0 + t1);
            let (a, c) = (solidcore_ops::pcurve::eval(&u.pcurve, m).unwrap(), solidcore_ops::pcurve::eval(&u.pcurve, m + 1e-4 * (t1 - t0)).unwrap());
            let along = if u.forward { [c[0] - a[0], c[1] - a[1]] } else { [a[0] - c[0], a[1] - c[1]] };
            let n = (det::hypot(along[0], along[1])).max(1e-300);
            let left = [-along[1] / n, along[0] / n];
            let uv = [a[0] + 1e-3 * left[0], a[1] + 1e-3 * left[1]];
            let (p, su, sv) = eval.derivs(uv[0], uv[1]).unwrap();
            let mut nn = su.cross(sv);
            if !of.forward {
                nn = nn * -1.0;
            }
            out.push((si, [p.x, p.y, p.z], [nn.x, nn.y, nn.z]));
        }
    }
    out
}

/// Every face of shell `shell` faces away from `inside(p)`.
#[track_caller]
fn faces_away(b: &Brep, shell: usize, inside: impl Fn(V) -> V) {
    for (s, p, n) in sides(b) {
        if s == shell {
            let i = inside(p);
            let d = sub3(p, i);
            assert!(d[0] * n[0] + d[1] * n[1] + d[2] * n[2] > 0.0, "shell {shell}: face at {p:?} has normal {n:?}");
        }
    }
}

fn cube(style: BoxStyle) -> p21::Exchange {
    let mut w = W::default();
    let faces = box_faces(&mut w, [0.0; 3], [10.0, 20.0, 30.0], style, &mut |_, _| Vec::new());
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('cube',#{shell})"));
    w.file(&[solid])
}

#[test]
fn step_lines_held_from_1_km_are_read_from_their_first_vertex() {
    // The STEP reader holds each LINE from its first vertex's projection itself (`map_line`),
    // so a far-held LINE never reaches the record held far off; the CADIR reader, which keeps
    // its producer's parameter, re-holds it in the assembly (`anchored_line`).
    let solid = one_solid(&cube(BoxStyle { far_line: Some(1e6), ..BoxStyle::default() }));
    assert_eq!(counts(&solid.brep), [2, 1, 6, 12, 8]);
    for e in &solid.brep.edges {
        assert_eq!(e.interval[0], 0.0, "{:?}", e.interval);
        let BCurve::Line { start, .. } = e.curve else { panic!("{:?}", e.curve) };
        assert!(len3(sub3(start, solid.brep.vertices[e.vertices[0] as usize].point)) < 1e-9);
    }
    // one_solid checks agreement, including every pcurve on its edge's new interval.
    let (body, _) = solidcore_ops::Body::from_record(&solid.brep, false).unwrap();
    assert!((body.volume(1e-9).unwrap() - 6000.0).abs() < 1e-6);
}

#[test]
fn a_cube_is_two_regions_six_faces_twelve_edges_eight_vertices() {
    for style in [
        BoxStyle::default(),
        BoxStyle { flip_faces: true, ..Default::default() },
        BoxStyle { flip_edges: true, ..Default::default() },
        BoxStyle { flip_bounds: true, ..Default::default() },
        BoxStyle { flip_faces: true, flip_edges: true, flip_bounds: true, ..Default::default() },
    ] {
        let s = one_solid(&cube(style));
        assert_eq!(s.name, "cube");
        assert!(!s.sheet);
        assert!(s.notes.is_empty(), "{:?}", s.notes);
        assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8]);
        assert_eq!(s.brep.regions[0].shells, [0]);
        assert_eq!(s.brep.regions[1].shells, [0]);
        assert!((s.brep.tolerance - 1e-7).abs() < 1e-20);
        // Same_sense .F. faces are the reversed sides of their planes.
        let reversed = match &s.brep.shells[0] {
            Shell::Faces { faces, .. } => faces.iter().filter(|f| !f.forward).count(),
            _ => panic!(),
        };
        assert_eq!(reversed, if style.flip_faces { 3 } else { 0 });
        faces_away(&s.brep, 0, |_| [5.0, 10.0, 15.0]);
        // Every edge is a line on [0, length / magnitude], used twice, once each way.
        for e in &s.brep.edges {
            assert_eq!(e.uses.len(), 2);
            let BCurve::Line { start, end } = &e.curve else { panic!("{:?}", e.curve) };
            let [a, z] = e.vertices.map(|v| s.brep.vertices[v as usize].point);
            assert!(len3(sub3(*start, a)) < 1e-12, "{start:?} {a:?}");
            let m = len3(sub3(*end, *start));
            assert!((e.interval[1] * m - len3(sub3(z, a))).abs() < 1e-9 && e.interval[0] == 0.0);
            // Once each way about the faces' normals in the shell.
            let Shell::Faces { faces, .. } = &s.brep.shells[0] else { panic!() };
            let side = |u: &EdgeUseRef| u.upper == faces.iter().find(|f| f.face == u.face).unwrap().forward;
            assert_ne!(side(&e.uses[0]), side(&e.uses[1]));
        }
    }
}

/// A cube whose first edge starts at a second vertex at its corner's point (tangency-labs/solidcraft#17141):
/// the faces meeting there close by position, and the corner is one vertex.
#[test]
fn a_corner_written_as_two_vertices_at_one_point_is_one_vertex() {
    let s = one_solid(&cube(BoxStyle { dup_vertex: Some(0.0), ..Default::default() }));
    assert!(!s.sheet);
    assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8]);
    faces_away(&s.brep, 0, |_| [5.0, 10.0, 15.0]);
}

/// tangency-labs/solidcraft#31758: the cube's first edge starts at a second vertex at its
/// corner's point, and an edge on a LINE of no length joins the corner's own vertex to it, in
/// the loops of the two faces that use that edge, once each way. The edge is left out of both
/// loops and the two vertices are one: a closed solid, as without it, not surfaces with the
/// two faces left out ("a closed edge on a line"), whether the edge's LINE is written bare or
/// as a SURFACE_CURVE's 3D curve.
#[test]
fn a_line_edge_of_no_length_between_two_vertices_at_one_point_is_left_out_of_its_loops() {
    for wrapped in [false, true] {
        let mut w = W::default();
        let faces = box_faces(&mut w, [0.0; 3], [10.0, 20.0, 30.0], BoxStyle { dup_vertex: Some(0.0), ..Default::default() }, &mut |_, _| Vec::new());
        let id = |line: &str| line.trim_start_matches('#').split('=').next().unwrap().parse::<u64>().unwrap();
        let first = w.s.lines().find(|l| l.contains("=EDGE_CURVE(")).unwrap().to_string();
        let twin: u64 = first.split('#').nth(2).unwrap().trim_end_matches(',').parse().unwrap();
        // The corner's own vertex: the other VERTEX_POINT whose CARTESIAN_POINT is written as the
        // twin's.
        let body =
            |n: u64| w.s.lines().find(|l| l.starts_with(&format!("#{n}="))).unwrap().split_once('=').unwrap().1.trim_end_matches(';').to_string();
        let point_of = |n: u64| body(body(n).split('#').nth(1).unwrap().trim_end_matches(')').parse().unwrap());
        let at = point_of(twin);
        let corner = w.s.lines().filter(|l| l.contains("=VERTEX_POINT(")).map(id).find(|&v| v != twin && point_of(v) == at).unwrap();
        let o = w.add(at.clone());
        let d = w.dir([1.0, 0.0, 0.0]);
        let v = w.add(format!("VECTOR('',#{d},1.)"));
        let line = w.add(format!("LINE('',#{o},#{v})"));
        // Bare, or wrapped as a surface curve is: the edge's curve is the LINE either way.
        let curve = if wrapped { w.add(format!("SURFACE_CURVE('',#{line},(),.CURVE_3D.)")) } else { line };
        let z = w.add(format!("EDGE_CURVE('',#{corner},#{twin},#{curve},.T.)"));
        let (along, back) = (w.oe(z, true), w.oe(z, false));
        // Into each loop that uses the first edge: before it where it starts at the twin, after it
        // where it ends there.
        let e0 = id(&first);
        let uses: Vec<(u64, bool)> =
            w.s.lines().filter(|l| l.contains(&format!("ORIENTED_EDGE('',*,*,#{e0},"))).map(|l| (id(l), l.contains(".T.)"))).collect();
        assert_eq!(uses.len(), 2);
        for (oe, forward) in uses {
            let new = if forward { format!("#{along},#{oe}") } else { format!("#{oe},#{back}") };
            w.s =
                w.s.lines()
                    .map(|l| {
                        if l.contains("=EDGE_LOOP(") {
                            l.replace(&format!("#{oe},"), &format!("{new},")).replace(&format!("#{oe})"), &format!("{new})"))
                        } else {
                            l.to_string()
                        }
                    })
                    .map(|l| l + "\n")
                    .collect();
        }
        let shell = closed_shell(&mut w, &faces);
        let solid = w.add(format!("MANIFOLD_SOLID_BREP('cube',#{shell})"));
        let s = one_solid(&w.file(&[solid]));
        assert!(!s.sheet, "wrapped: {wrapped}");
        assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8]);
        faces_away(&s.brep, 0, |_| [5.0, 10.0, 15.0]);
    }
}

#[test]
fn cancelling_step_import_interrupts_the_shell_volume_check() {
    use solidcore_ops::cancel::{CancelToken, within};

    let ex = cube(BoxStyle::default());
    let solid = one_solid(&ex);
    // Allow the initial check. The volume calculation must also poll the token.
    let token = CancelToken::after_polls(2);
    let sign = within(&token, || crate::kernel::shell_volume_positive(&solid.brep, 0));
    let error = sign.expect_err("the shell check must stop the read");
    assert!(error.contains("cancelled"), "{error}");

    let read = within(&token, || read_solid(&ex, solid.item, units::Context::default()));
    assert_eq!(read.unwrap_err(), "STEP import cancelled");
    assert_eq!(counts(&one_solid(&ex).brep), [2, 1, 6, 12, 8]);
}

/// The whole-file scan is lazy and shared even when separate readers build
/// different bodies. A box with a duplicate corner still has eight vertices.
#[test]
fn edge_partners_are_indexed_once_for_multiple_bodies() {
    let mut w = W::default();
    let mut items = Vec::new();
    for i in 0..3 {
        let x = 20.0 * f64::from(i);
        let faces =
            box_faces(&mut w, [x, 0.0, 0.0], [x + 10.0, 20.0, 30.0], BoxStyle { dup_vertex: Some(0.0), ..Default::default() }, &mut |_, _| {
                Vec::new()
            });
        let shell = closed_shell(&mut w, &faces);
        items.push(w.add(format!("MANIFOLD_SOLID_BREP('',#{shell})")));
    }
    let ex = w.file(&items);
    let edge_partners = EdgePartners::new();
    let context = units::Context::default();
    let mut budget = MAX_FILE_FACES;
    assert!(edge_partners.get().is_none());

    let mut first = None;
    for item in items {
        let mut reader = Reader::new(&ex, context.units);
        let solid = read_with(&ex, &mut reader, item, context, &mut budget, None, &HashSet::new(), false, &edge_partners, None).unwrap();
        assert!(!solid.sheet);
        assert_eq!(counts(&solid.brep), [2, 1, 6, 12, 8]);
        solidcore_ops::record_check::validate(&solid.brep).unwrap();
        solidcore_ops::record_check::agreement(&solid.brep).unwrap();

        let partners = edge_partners.get().expect("duplicate corner initializes the index");
        // Each of the 36 authored edges has two distinct endpoint IDs.
        assert_eq!(partners.values().map(HashSet::len).sum::<usize>(), 72);
        if let Some(index) = first {
            assert!(std::ptr::eq(index, partners));
        } else {
            first = Some(partners);
        }
    }
    let all = read_solids(&ex);
    assert!(all.failures.is_empty(), "{:?}", all.failures);
    assert_eq!(all.solids.len(), 3);
    for solid in all.solids {
        assert_eq!(counts(&solid.brep), [2, 1, 6, 12, 8]);
    }
}

/// Separate triangular sheets share two STEP vertex ids at their common
/// corner. Each sheet has its own incident edges, so each shared id has
/// one distinct neighbour per sheet. Closing a sheet's loop must not
/// visit the other sheets' neighbours.
#[test]
fn shared_corner_partner_probes_are_bounded_by_local_members() {
    for n in [1, 32, 128] {
        let mut w = W::default();
        let origin = [0.0; 3];
        let (start, end) = (w.vertex(origin), w.vertex(origin));
        let mut bounds = Vec::new();
        let mut items = Vec::new();
        for i in 0..n {
            let p = [10.0 + f64::from(i), 0.0, 0.0];
            let q = [0.0, 20.0, 0.0];
            let (p, q) = ((w.vertex(p), p), (w.vertex(q), q));
            let edges = [w.line_edge((start, origin), p, true, 1.0), w.line_edge(p, q, true, 1.0), w.line_edge(q, (end, origin), true, 1.0)];
            let oes = edges.map(|edge| w.oe(edge, true));
            let bound = w.bound(&oes, true, true);
            bounds.push(bound);
            let plane = w.plane(origin, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
            let face = w.face(&[bound], plane, true);
            let shell = w.add(format!("OPEN_SHELL('',(#{face}))"));
            items.push(w.add(format!("SHELL_BASED_SURFACE_MODEL('',(#{shell}))")));
        }
        let ex = w.file(&items);
        let partners = EdgePartners::new();
        let mut budget = MAX_FILE_FACES;
        for bound in bounds {
            let mut reader = Reader::new(&ex, crate::read::Units::default());
            let mut b = Builder::new(&ex, &mut reader, 1e-7, &mut budget, None, &partners);
            let mut edges = 0;
            b.bound(bound, &mut edges).unwrap();
            let (a, z) = (b.vertex(start).unwrap(), b.vertex(end).unwrap());
            assert_eq!(b.find(a), b.find(z), "the duplicate corner joins");
            assert_eq!(b.edge_partner_probes, 1, "{n} sheets: one local membership probe");
        }
        let all = read_solids(&ex);
        assert!(all.failures.is_empty(), "{:?}", all.failures);
        assert_eq!(all.solids.len(), n as usize);
        for s in all.solids {
            assert!(s.sheet);
            assert_eq!(counts(&s.brep), [1, 1, 1, 3, 3]);
            solidcore_ops::record_check::validate(&s.brep).unwrap();
            solidcore_ops::record_check::agreement(&s.brep).unwrap();
        }
    }
}

/// A file's solids read on several threads are the ones one thread reads, in the file's order:
/// sheets of growing size in two contexts (millimetres, and the default), one of them with a face
/// that is not in the file, and with a face budget the file runs past. Where the caller is
/// cancelled, the threads leave every solid to it.
#[test]
fn solids_read_on_several_threads_are_the_ones_read_on_one() {
    let mut w = W::default();
    let mut items = Vec::new();
    for i in 0..9_u32 {
        let mut faces = Vec::new();
        for j in 0..=i {
            let at = [100.0 * f64::from(i), 100.0 * f64::from(j), 0.0];
            let corner = |dx: f64, dy: f64| [at[0] + dx, at[1] + dy, 0.0];
            let [a, b, c] = [corner(0.0, 0.0), corner(10.0, 0.0), corner(0.0, 20.0)].map(|p| (w.vertex(p), p));
            let oes = [w.line_edge(a, b, true, 1.0), w.line_edge(b, c, true, 1.0), w.line_edge(c, a, true, 1.0)].map(|e| w.oe(e, true));
            let bound = w.bound(&oes, true, true);
            let plane = w.plane(at, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
            faces.push(w.face(&[bound], plane, true));
        }
        if i == 4 {
            faces.push(999_999);
        }
        let shell = w.add(format!("OPEN_SHELL('',({}))", list(&faces)));
        items.push(w.add(format!("SHELL_BASED_SURFACE_MODEL('',(#{shell}))")));
    }
    let ex = w.file(&items);
    for (budget, read, failed) in [(MAX_FILE_FACES, 8, 1), (12, 4, 5)] {
        let one = read_solids_in(&ex, None, 1, budget);
        assert_eq!((one.solids.len(), one.failures.len()), (read, failed), "{:?}", one.failures);
        for threads in [2, 5, 32] {
            let several = read_solids_in(&ex, None, threads, budget);
            assert_eq!(format!("{several:?}"), format!("{one:?}"), "{threads} threads, {budget} faces");
        }
    }
    let (index, partners) = (Index::new(&ex), EdgePartners::new());
    let ahead = |threads, budget| read_ahead(&ex, &items, &index, None, &partners, threads, budget);
    assert!(ahead(1, MAX_FILE_FACES).is_empty());
    #[cfg(not(target_arch = "wasm32"))]
    {
        assert_eq!(ahead(4, MAX_FILE_FACES).len(), items.len(), "every solid is read on the threads");
        // The first four list 1, 2, 3 and 4 faces, the fifth 6.
        let within = ahead(4, 12);
        assert!(within.len() == 4 && items[..4].iter().all(|i| within.contains_key(i)), "only what the budget holds is read");
    }
    let stop = solidcore::kernel::CancelToken::new();
    stop.cancel();
    assert!(solidcore_ops::cancel::within(&stop, || ahead(4, MAX_FILE_FACES)).is_empty());
    let counted = solidcore::kernel::CancelToken::after_polls(u64::MAX);
    assert_eq!(solidcore_ops::cancel::within(&counted, readers), 1);
}

/// Models that share a shell count its faces each time they are read ahead, also through an
/// oriented shell, so the threads never make more faces than the file's budget holds.
#[test]
fn solids_that_share_a_shell_are_read_ahead_within_the_budget() {
    let mut w = W::default();
    let mut faces = Vec::new();
    for j in 0..3_u32 {
        let at = [0.0, 100.0 * f64::from(j), 0.0];
        let corner = |dx: f64, dy: f64| [at[0] + dx, at[1] + dy, 0.0];
        let [a, b, c] = [corner(0.0, 0.0), corner(10.0, 0.0), corner(0.0, 20.0)].map(|p| (w.vertex(p), p));
        let oes = [w.line_edge(a, b, true, 1.0), w.line_edge(b, c, true, 1.0), w.line_edge(c, a, true, 1.0)].map(|e| w.oe(e, true));
        let bound = w.bound(&oes, true, true);
        let plane = w.plane(at, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        faces.push(w.face(&[bound], plane, true));
    }
    let shell = w.add(format!("OPEN_SHELL('',({}))", list(&faces)));
    let turned = w.add(format!("ORIENTED_OPEN_SHELL('',*,#{shell},.F.)"));
    let items: Vec<u64> = (0..6).map(|i| w.add(format!("SHELL_BASED_SURFACE_MODEL('',(#{}))", if i % 2 == 0 { shell } else { turned }))).collect();
    let ex = w.file(&items);
    for budget in [MAX_FILE_FACES, 18, 10] {
        let (one, several) = (read_solids_in(&ex, None, 1, budget), read_solids_in(&ex, None, 4, budget));
        assert_eq!(one.solids.len(), 6.min(budget / 3), "{:?}", one.failures);
        assert_eq!(format!("{several:?}"), format!("{one:?}"), "{budget} faces");
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let made = read_ahead(&ex, &items, &Index::new(&ex), None, &EdgePartners::new(), 4, 10);
        assert_eq!(made.len(), 3);
        assert!(made.values().all(|(read, faces)| read.is_ok() && *faces == 3));
    }
}

/// With many foreign partners, a short edge whose endpoints are within
/// tolerance but not exactly coincident must still keep its two vertices.
#[test]
fn shared_partner_index_keeps_a_short_edge_between_joined_sets() {
    let mut w = W::default();
    let p = [0.0; 3];
    let q = [1.5e-7, 0.0, 0.0];
    let (a, b, z) = (w.vertex(p), w.vertex(p), w.vertex(q));
    let circle = w.circle([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0);
    w.add(format!("EDGE_CURVE('',#{a},#{b},#{circle},.T.)"));
    w.line_edge((b, p), (z, q), true, 1.0);
    for i in 0..32 {
        let r = [10.0 + f64::from(i), 5.0, 0.0];
        let v = w.vertex(r);
        w.line_edge((z, q), (v, r), true, 1.0);
    }
    let ex = w.file(&[]);
    with_builder(&ex, |builder| {
        let (ia, ib, iz) = (builder.vertex(a).unwrap(), builder.vertex(b).unwrap(), builder.vertex(z).unwrap());
        assert!(builder.meet(ia, ib).unwrap());
        assert!(!builder.meet(iz, ia).unwrap());
        assert_ne!(builder.find(iz), builder.find(ib));
    });
}

/// Two vertices that really are apart (1 mm, against tolerances of 1e-7 mm) are never one: the
/// loop stays open and the solid is refused naming it, as before vertices could join.
#[test]
fn a_loop_whose_ends_are_apart_is_still_refused() {
    let r = read_solids(&cube(BoxStyle { dup_vertex: Some(1.0), ..Default::default() }));
    assert!(r.solids.is_empty(), "{}", r.solids.len());
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].message.contains("is not closed") || r.failures[0].message.contains("is not connected"), "{}", r.failures[0].message);
}

/// A builder over `ex` at its 1e-7 mm uncertainty, for reading single bounds and edges.
fn with_builder<T>(ex: &p21::Exchange, f: impl FnOnce(&mut Builder<'_, '_>) -> T) -> T {
    let mut reader = crate::read::Reader::new(ex, crate::read::Units::default());
    let mut budget = MAX_FILE_FACES;
    let edge_partners = EdgePartners::new();
    let mut b = Builder::new(ex, &mut reader, 1e-7, &mut budget, None, &edge_partners);
    f(&mut b)
}

/// Two vertices 1.5e-7 mm apart (within their two 1e-7 mm tolerances) that are the two ends of
/// one LINE edge are never joined, even when a loop read before that edge meets them: the
/// loop is refused and the edge, read later, stays a line between two vertices.
#[test]
fn the_two_ends_of_an_edge_read_later_are_never_joined() {
    let mut w = W::default();
    let (x, p, q) = ([0.0, 5.0, 0.0], [0.0; 3], [1.5e-7, 0.0, 0.0]);
    let (vx, vp, vq) = ((w.vertex(x), x), (w.vertex(p), p), (w.vertex(q), q));
    let short = w.line_edge(vp, vq, true, 1.0);
    let (xp, qx) = (w.line_edge(vx, vp, true, 1.0), w.line_edge(vq, vx, true, 1.0));
    let (a, z) = (w.oe(xp, true), w.oe(qx, true));
    let bound = w.bound(&[a, z], true, true);
    let ex = w.file(&[bound]);
    with_builder(&ex, |b| {
        let mut edges = 0;
        let err = b.bound(bound, &mut edges).err().unwrap_or_default();
        assert!(err.contains("is not connected"), "{err}");
        let (e, _) = b.edge(short).unwrap();
        let [s, t] = b.asm.edges[e as usize].vertices;
        assert_ne!(s, t);
    });
}

/// A loop X→B, C→C (a circle), D→X with B, C and D at one point: every join resolves the
/// vertex the last one left, so B, C and D are one vertex and the loop's edges meet there.
#[test]
fn a_loop_through_three_vertices_at_one_point_joins_all_three() {
    let mut w = W::default();
    let (x, c) = ([0.0, 5.0, 0.0], [0.0; 3]);
    let vx = (w.vertex(x), x);
    let (vb, vc, vd) = ((w.vertex(c), c), w.vertex(c), (w.vertex(c), c));
    let xb = w.line_edge(vx, vb, true, 1.0);
    let circle = w.circle([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0);
    let cc = w.add(format!("EDGE_CURVE('',#{vc},#{vc},#{circle},.T.)"));
    let dx = w.line_edge(vd, vx, true, 1.0);
    let oes = [w.oe(xb, true), w.oe(cc, true), w.oe(dx, true)];
    let bound = w.bound(&oes, true, true);
    let ex = w.file(&[bound]);
    with_builder(&ex, |b| {
        let mut edges = 0;
        let (Bound::Edges(uses), _) = b.bound(bound, &mut edges).unwrap() else { panic!("an edge loop") };
        b.join_vertices().unwrap();
        let ends: Vec<[u32; 2]> = uses
            .iter()
            .map(|&(e, fwd)| {
                let [s, t] = b.asm.edges[e as usize].vertices;
                if fwd { [s, t] } else { [t, s] }
            })
            .collect();
        for (k, e) in ends.iter().enumerate() {
            assert_eq!(e[1], ends[(k + 1) % ends.len()][0], "{ends:?}");
        }
        assert_eq!(b.asm.edges.iter().flat_map(|e| e.vertices).collect::<HashSet<_>>().len(), 2);
    });
}

#[test]
fn faces_and_edges_written_against_their_sense_are_read_by_their_loops_and_vertices() {
    let s = one_solid(&cube(BoxStyle { wrong_face: true, wrong_edge: true, ..Default::default() }));
    assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8]);
    assert!(s.notes.iter().any(|n| n.contains("1 faces turned over")), "{:?}", s.notes);
    assert!(s.notes.iter().any(|n| n.contains("1 edges run against")), "{:?}", s.notes);
    faces_away(&s.brep, 0, |_| [5.0, 10.0, 15.0]);
}

/// The cylinder of radius `r` from z = z0 to z1 about (cx, cy): its vertices on the seam at
/// angle 0, its circles (counter-clockwise about +z) and its seam line (upwards).
struct Cyl {
    circles: [u64; 2],
    seam: u64,
    surface: u64,
}

fn cylinder(w: &mut W, c: [f64; 2], r: f64, z: [f64; 2]) -> Cyl {
    let p = |h: f64| [c[0] + r, c[1], h];
    let (v0, v1) = (w.vertex(p(z[0])), w.vertex(p(z[1])));
    let circle = |w: &mut W, v: u64, h: f64| {
        let k = w.circle([c[0], c[1], h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
        w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"))
    };
    let circles = [circle(w, v0, z[0]), circle(w, v1, z[1])];
    let seam = w.line_edge((v0, p(z[0])), (v1, p(z[1])), true, 1.0);
    let a = w.axis([c[0], c[1], 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let surface = w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(r)));
    Cyl { circles, seam, surface }
}

/// The cylinder's side as a face whose normal points out of the cylinder (`outward`) or into it.
fn side(w: &mut W, c: &Cyl, outward: bool) -> u64 {
    let [b, t] = c.circles;
    // Counter-clockwise in (angle, height): about the outward normal.
    let ring = [(b, true), (c.seam, true), (t, false), (c.seam, false)];
    let oes: Vec<u64> =
        if outward { ring.iter().map(|&(e, o)| w.oe(e, o)).collect() } else { ring.iter().rev().map(|&(e, o)| w.oe(e, !o)).collect() };
    let bound = w.bound(&oes, true, true);
    w.face(&[bound], c.surface, outward)
}

/// A quarter round of radius 0.05 mm, 1 mm long, in a file of 0.1 mm uncertainty (a
/// connector's pin edges): the cylinder is thinner than the tolerance, but it has no pole. Read
/// as collapsed within the tolerance everywhere, every point of its boundary was on a pole, its
/// box bounded nothing, and the face was refused as "a face whose boundary does not lie on its
/// surface".
#[test]
fn a_round_thinner_than_the_tolerance_reads() {
    let r = 0.05;
    let mut w = W::default();
    let (p0, p1, p2, p3) = ([r, 0.0, 0.0], [r, 1.0, 0.0], [0.0, 1.0, r], [0.0, 0.0, r]);
    let (v0, v1, v2, v3) = (w.vertex(p0), w.vertex(p1), w.vertex(p2), w.vertex(p3));
    // The cylinder's frame: axis -y, angle 0 on +x, a quarter turn on +z.
    let (axis, x) = ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
    let along = w.line_edge((v0, p0), (v1, p1), true, 1.0);
    let k1 = w.circle([0.0, 1.0, 0.0], axis, x, r);
    let far = w.add(format!("EDGE_CURVE('',#{v1},#{v2},#{k1},.T.)"));
    let back = w.line_edge((v2, p2), (v3, p3), true, 1.0);
    let k0 = w.circle([0.0; 3], axis, x, r);
    let near = w.add(format!("EDGE_CURVE('',#{v0},#{v3},#{k0},.T.)"));
    let a = w.axis([0.0; 3], axis, x);
    let cylinder = w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(r)));
    let uses = [w.oe(along, true), w.oe(far, true), w.oe(back, true), w.oe(near, false)];
    let bound = w.bound(&uses, true, true);
    let face = w.face(&[bound], cylinder, true);
    let open = w.add(format!("OPEN_SHELL('',(#{face}))"));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('pin round',(#{open}))"));
    let s = one_solid(&w.file_with_uncertainty(&[model], 0.1));
    assert!(s.sheet);
    assert_eq!(counts(&s.brep), [1, 1, 1, 4, 4]);
    // The face's box: a quarter turn by the 1 mm length.
    let d = s.brep.faces[0].domain;
    assert!((d[1][1] - d[1][0] - 1.0).abs() < 1e-9 || (d[0][1] - d[0][0] - 1.0).abs() < 1e-9, "{d:?}");
}

#[test]
fn a_cylinder_has_a_seam_used_twice_by_its_side() {
    let mut w = W::default();
    let c = cylinder(&mut w, [1.0, 2.0], 5.0, [0.0, 10.0]);
    let side_face = side(&mut w, &c, true);
    let ob = w.oe(c.circles[0], false);
    let bottom_bound = w.bound(&[ob], true, true);
    let bottom_plane = w.plane([1.0, 2.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let bottom = w.face(&[bottom_bound], bottom_plane, false);
    let ot = w.oe(c.circles[1], true);
    let top_bound = w.bound(&[ot], true, true);
    let top_plane = w.plane([1.0, 2.0, 10.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let top = w.face(&[top_bound], top_plane, true);
    let shell = closed_shell(&mut w, &[bottom, side_face, top]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    assert_eq!(counts(&s.brep), [2, 1, 3, 3, 2]);
    let seam = s.brep.edges.iter().find(|e| matches!(e.curve, BCurve::Line { .. })).unwrap();
    assert_eq!(seam.uses.len(), 2);
    assert_eq!(seam.uses[0].face, seam.uses[1].face);
    for e in &s.brep.edges {
        if matches!(e.curve, BCurve::Circle { .. }) {
            // On its NURBS form: a whole turn in angle, its interval in the form's parameter.
            let [a0, a1] = solidcore_ops::label::edge_curve_interval(e).unwrap();
            assert!(e.nurbs.is_some() && (a1 - a0 - TAU).abs() < 1e-12);
            assert_eq!(e.vertices[0], e.vertices[1]);
        }
    }
    faces_away(&s.brep, 0, |p| [1.0, 2.0, p[2].clamp(1.0, 9.0)]);
    // The side face spans one turn of the cylinder (four quarters of its NURBS form) and its height.
    let f = s.brep.faces.iter().find(|f| matches!(f.surface, BSurface::Cylinder { .. })).unwrap();
    assert!(
        f.nurbs.is_some() && (f.domain[0][1] - f.domain[0][0] - 4.0).abs() < 1e-9 && f.domain[1][0] < 1e-6 && f.domain[1][1] > 10.0 - 1e-6,
        "{:?}",
        f.domain
    );
}

/// The top of a plate with 10,000 round holes, one face with 10,001 loops, is read: such a face was
/// left out for having too many loops, and the plate came in open (#8873).
#[test]
fn a_face_with_ten_thousand_holes_is_read() {
    const SIDE: u32 = 100;
    let mut w = W::default();
    let edge = 2.0 * f64::from(SIDE) + 2.0;
    let corners = [[0.0; 3], [edge, 0.0, 0.0], [edge, edge, 0.0], [0.0, edge, 0.0]].map(|p| (w.vertex(p), p));
    let rim: Vec<u64> = (0..4)
        .map(|i| {
            let line = w.line_edge(corners[i], corners[(i + 1) % 4], true, 1.0);
            w.oe(line, true)
        })
        .collect();
    let mut bounds = vec![w.bound(&rim, true, true)];
    // Holes of diameter 1 on a 2 mm grid.
    for i in 0..SIDE * SIDE {
        let c = [2.0 + 2.0 * f64::from(i % SIDE), 2.0 + 2.0 * f64::from(i / SIDE), 0.0];
        let v = w.vertex([c[0] + 0.5, c[1], 0.0]);
        let circle = w.circle(c, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 0.5);
        let hole = w.add(format!("EDGE_CURVE('',#{v},#{v},#{circle},.T.)"));
        let hole = w.oe(hole, false);
        bounds.push(w.bound(&[hole], false, true));
    }
    let plane = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let face = w.face(&bounds, plane, true);
    let shell = w.add(format!("OPEN_SHELL('',(#{face}))"));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('',(#{shell}))"));
    let s = one_solid(&w.file(&[model]));
    assert!(s.sheet);
    assert_eq!(s.brep.faces.len(), 1);
    assert_eq!(s.brep.faces[0].loops.len(), 10_001);
}

/// A kernel making the pcurves a use has no closed form for as solidcore's pcurve of a spline on
/// a cylinder or cone ([`solidcore_ops::pcurve::folded_pcurve`]), on the face's NURBS form.
struct FoldedTrims;

impl Trims for FoldedTrims {
    fn trims(&self, face: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
        face.loops
            .iter()
            .map(|l| {
                l.iter()
                    .map(|u| match &u.pcurve {
                        Some(pc) => Ok(pc.clone()),
                        None => {
                            let e = &face.edges[u.edge as usize];
                            solidcore_ops::pcurve::folded_pcurve(face.surface, face.nurbs, e.nurbs.unwrap_or(e.curve), e.interval)
                                .ok_or_else(|| format!("no pcurve for edge {}", u.edge))
                        }
                    })
                    .collect()
            })
            .collect()
    }
}

/// A quarter of a rod of radius `R_Q` and height `H_Q` (x >= 0, y >= 0), its wall on the cylinder
/// about z and four plane faces, in a file of uncertainty `TOL_Q`; the edges in `curveless`
/// written with no curve (`$`), as some exporters write an edge between two faces:
/// `"wall line"` (where the wall meets the plane y = 0, the line x = R_Q, y = 0) and `"top arc"`
/// (where it meets the top, the quarter circle of radius R_Q at z = H_Q). `alone` writes the
/// wall without the plane y = 0 (an open sheet of four faces, the wall line used once).
const R_Q: f64 = 5.0;
const H_Q: f64 = 10.0;
const TOL_Q: f64 = 1e-6;
fn quarter_rod(curveless: &[&str], alone: bool) -> p21::Exchange {
    let (r, h) = (R_Q, H_Q);
    let mut w = W::default();
    let pts = [[0.0, 0.0, 0.0], [r, 0.0, 0.0], [0.0, r, 0.0], [0.0, 0.0, h], [r, 0.0, h], [0.0, r, h]];
    let v: Vec<(u64, V)> = pts.iter().map(|&p| (w.vertex(p), p)).collect();
    let (o0, a0, b0, o1, a1, b1) = (v[0], v[1], v[2], v[3], v[4], v[5]);
    let arc = |w: &mut W, (va, _): (u64, V), (vb, _): (u64, V), z: f64, name: &str| {
        if curveless.contains(&name) {
            w.add(format!("EDGE_CURVE('',#{va},#{vb},$,.T.)"))
        } else {
            let k = w.circle([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
            w.add(format!("EDGE_CURVE('',#{va},#{vb},#{k},.T.)"))
        }
    };
    let a_bot = arc(&mut w, a0, b0, 0.0, "bottom arc");
    let a_top = arc(&mut w, a1, b1, h, "top arc");
    let line = |w: &mut W, a: (u64, V), b: (u64, V), name: &str| {
        if curveless.contains(&name) { w.add(format!("EDGE_CURVE('',#{},#{},$,.T.)", a.0, b.0)) } else { w.line_edge(a, b, true, 1.0) }
    };
    let (oa0, ob0, oa1, ob1) = (line(&mut w, o0, a0, ""), line(&mut w, o0, b0, ""), line(&mut w, o1, a1, ""), line(&mut w, o1, b1, ""));
    let (oo, aa, bb) = (line(&mut w, o0, o1, ""), line(&mut w, a0, a1, "wall line"), line(&mut w, b0, b1, ""));
    let face = |w: &mut W, uses: &[(u64, bool)], surface: u64| {
        let oes: Vec<u64> = uses.iter().map(|&(e, o)| w.oe(e, o)).collect();
        let bound = w.bound(&oes, true, true);
        w.face(&[bound], surface, true)
    };
    let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let cyl = w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(r)));
    let wall = face(&mut w, &[(a_bot, true), (bb, true), (a_top, false), (aa, false)], cyl);
    let p = w.plane([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
    let bottom = face(&mut w, &[(ob0, true), (a_bot, false), (oa0, false)], p);
    let p = w.plane([0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let top = face(&mut w, &[(oa1, true), (a_top, true), (ob1, false)], p);
    let p = w.plane([0.0; 3], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let flat_x = face(&mut w, &[(oo, true), (ob1, true), (bb, false), (ob0, false)], p);
    let item = if alone {
        let shell = w.add(format!("OPEN_SHELL('',({}))", list(&[wall, bottom, top, flat_x])));
        w.add(format!("SHELL_BASED_SURFACE_MODEL('quarter rod',(#{shell}))"))
    } else {
        let p = w.plane([0.0; 3], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
        let flat_y = face(&mut w, &[(oa0, true), (aa, true), (oa1, false), (oo, false)], p);
        let shell = closed_shell(&mut w, &[wall, bottom, top, flat_y, flat_x]);
        w.add(format!("MANIFOLD_SOLID_BREP('quarter rod',#{shell})"))
    };
    w.file_with_uncertainty(&[item], TOL_Q)
}

/// A slice of a rod about z, radius `r`, from the angle `a` to the angle `b`: its bottom on z = 0,
/// its top on the plane z = `h` + `m` x (an ellipse meets the wall there where `m` is not 0), its
/// two flat sides through the axis. Its volume is `h r² (b − a) / 2 + m r³ (sin b − sin a) / 3`.
fn rod_slice(r: f64, h: f64, m: f64, [a, b]: [f64; 2]) -> p21::Exchange {
    let mut w = W::default();
    let ([ca, sa], [cb, sb]) = ([det::cos(a), det::sin(a)], [det::cos(b), det::sin(b)]);
    let at = |x: f64, y: f64, top: bool| [x, y, if top { h + m * x } else { 0.0 }];
    let pts = [
        at(0.0, 0.0, false),
        at(r * ca, r * sa, false),
        at(r * cb, r * sb, false),
        at(0.0, 0.0, true),
        at(r * ca, r * sa, true),
        at(r * cb, r * sb, true),
    ];
    let v: Vec<(u64, V)> = pts.iter().map(|&p| (w.vertex(p), p)).collect();
    let (o0, a0, b0, o1, a1, b1) = (v[0], v[1], v[2], v[3], v[4], v[5]);
    let k = w.circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
    let low = w.add(format!("EDGE_CURVE('',#{},#{},#{k},.T.)", a0.0, b0.0));
    let slope = det::hypot(1.0, m);
    let k = if m == 0.0 {
        w.circle([0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r)
    } else {
        let f = w.axis([0.0, 0.0, h], [-m, 0.0, 1.0], [1.0, 0.0, m]);
        w.add(format!("ELLIPSE('',#{f},{},{})", real(r * slope), real(r)))
    };
    let high = w.add(format!("EDGE_CURVE('',#{},#{},#{k},.T.)", a1.0, b1.0));
    let mut line = |p: (u64, V), q: (u64, V)| w.line_edge(p, q, true, 1.0);
    let (oa0, ob0, oa1, ob1) = (line(o0, a0), line(o0, b0), line(o1, a1), line(o1, b1));
    let (oo, aa, bb) = (line(o0, o1), line(a0, a1), line(b0, b1));
    let f = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let wall = w.add(format!("CYLINDRICAL_SURFACE('',#{f},{})", real(r)));
    let faces = [
        (wall, [(low, true), (bb, true), (high, false), (aa, false)].to_vec()),
        (w.plane([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]), [(ob0, true), (low, false), (oa0, false)].to_vec()),
        (w.plane([0.0, 0.0, h], [-m, 0.0, 1.0], [1.0, 0.0, m]), [(oa1, true), (high, true), (ob1, false)].to_vec()),
        (w.plane([0.0; 3], [sa, -ca, 0.0], [ca, sa, 0.0]), [(oa0, true), (aa, true), (oa1, false), (oo, false)].to_vec()),
        (w.plane([0.0; 3], [-sb, cb, 0.0], [cb, sb, 0.0]), [(oo, true), (ob1, true), (bb, false), (ob0, false)].to_vec()),
    ];
    let faces: Vec<u64> = faces
        .into_iter()
        .map(|(surface, uses)| {
            let oes: Vec<u64> = uses.into_iter().map(|(e, o)| w.oe(e, o)).collect();
            let bound = w.bound(&oes, true, true);
            w.face(&[bound], surface, true)
        })
        .collect();
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('rod slice',#{shell})"));
    w.file_with_uncertainty(&[solid], 2e-5)
}

/// An arc whose ends lie a rounding past the quarter lines of its frame (the corner arc of a
/// drafted extrusion, whose offset is a little more than a quarter turn) had a NURBS form of
/// three quarters and its interval ended a rounding inside the first and the last: a trim cut
/// there had two control points on one point, or its end knot and the quarter's for one, and the
/// kernel's check refused the body ("Bad Knot Count", "Bad Repeated CPts", "Bad CurveCusp").
/// Such an end is on the quarter line.
#[test]
fn an_arc_ending_a_rounding_past_its_quarter_lines_reads_valid() {
    use std::f64::consts::FRAC_PI_2;
    let (r, h) = (23.71, 38.93);
    let mut wrong = Vec::new();
    for m in [0.0, 0.3137] {
        for past in [0.0, 1e-15, 3e-13, 1.6e-12, 4e-12, 1e-10, 1e-8, 1e-6] {
            for ends in [[-past, FRAC_PI_2 + past], [0.0, FRAC_PI_2 + past], [-past, PI], [past, FRAC_PI_2 - past]] {
                let case = format!("slope {m}, {past:e} past, {ends:?}");
                let read = read_solids_with(&rod_slice(r, h, m, ends), &FoldedTrims);
                let [s] = read.solids.as_slice() else {
                    wrong.push(format!("{case}: {:?}", read.failures));
                    continue;
                };
                let (body, _) = solidcore_ops::Body::from_record(&s.brep, false).unwrap();
                let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
                if !report.is_valid() {
                    wrong.push(format!("{case}: {}", report.text));
                }
                let [a, b] = ends;
                let volume = h * r * r * (b - a) / 2.0 + m * r * r * r * (det::sin(b) - det::sin(a)) / 3.0;
                let measured = body.volume(1e-9).unwrap();
                if (measured - volume).abs() > 1e-7 * volume {
                    wrong.push(format!("{case}: volume {measured}, not {volume}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong\n{}", wrong.len(), wrong.join("\n"));
}

/// A drafted extrusion of a rounded rectangle, written and read back: the arcs of its far end are
/// offsets of quarter arcs, a few 1e-12 rad more than a quarter turn. The section at height `z`
/// is the rectangle and its corners' radius less `z tan(draft)`, so its area is quadratic in `z`
/// and Simpson's rule gives the volume exactly.
#[test]
fn a_drafted_rounded_rectangle_reads_back_valid() {
    use solidcore_ops::sweep::{Curve as Side, DraftCorner, extrude};
    use std::f64::consts::FRAC_PI_2;
    let (w, d, r, height, draft) = (163.37, 137.93, 17.83, 71.83, 3.867 * PI / 180.0);
    let (x, y) = (w / 2.0 - r, d / 2.0 - r);
    let mut profile = Vec::new();
    // Each corner's centre and start angle; the line before it starts at the corner before's end.
    let corners = [([x, -y], 3.0), ([x, y], 0.0), ([-x, y], 1.0), ([-x, -y], 2.0)];
    let on = |[cx, cy]: [f64; 2], quarter: f64| {
        let [ux, uy] = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]][quarter as usize % 4];
        [cx + r * ux, cy + r * uy, 0.0]
    };
    for (i, &(c, q)) in corners.iter().enumerate() {
        let (before, p) = corners[(i + 3) % 4];
        profile.push(Side::Line { start: on(before, p + 1.0), end: on(c, q) });
        profile.push(Side::Arc {
            center: [c[0], c[1], 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start: q * FRAC_PI_2,
            end: (q + 1.0) * FRAC_PI_2,
        });
    }
    let made = extrude(&profile, [0.0, 0.0, 1.0], height, draft, DraftCorner::Curvature, true).unwrap();
    let text = crate::write::product::solidcore_bodies(&[("drafted", &made)], &Default::default()).unwrap();
    let s = one_solid(&p21::parse(&text).unwrap());
    let (body, _) = solidcore_ops::Body::from_record(&s.brep, false).unwrap();
    let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let area = |z: f64| {
        let off = z * det::tan(draft);
        (w - 2.0 * off) * (d - 2.0 * off) - (4.0 - PI) * (r - off) * (r - off)
    };
    let volume = height / 6.0 * (area(0.0) + 4.0 * area(height / 2.0) + area(height));
    let measured = body.volume(1e-9).unwrap();
    assert!((measured - volume).abs() < 1e-7 * volume, "{measured}, not {volume}");
}

/// The edge of `b` between the points `p` and `q`, and the largest distance from its curve, at
/// 65 points along it, to the curve `on` gives the distance to.
fn edge_off(b: &Brep, p: V, q: V, on: impl Fn(V) -> f64) -> (f64, f64) {
    let at = |v: u32| b.vertices[v as usize].point;
    let close = |a: V, c: V| len3(sub3(a, c)) < 1e-6;
    let e = b
        .edges
        .iter()
        .find(|e| (close(at(e.vertices[0]), p) && close(at(e.vertices[1]), q)) || (close(at(e.vertices[0]), q) && close(at(e.vertices[1]), p)))
        .expect("the edge");
    let eval = CurveEval::new(e.nurbs.as_deref().unwrap_or(&e.curve)).unwrap();
    let [t0, t1] = e.interval;
    let worst = (0..=64).map(|i| eval.point(t0 + (t1 - t0) * f64::from(i) / 64.0).unwrap()).map(|p| on([p.x, p.y, p.z])).fold(0.0, f64::max);
    (worst, e.tolerance)
}

/// Some exporters write an edge between two faces with no curve (`EDGE_CURVE('', #a, #b, $,
/// .T.)`). Reading it as a reference refused the face ("edge geometry: expected a reference")
/// and the body came in open. Its curve is where its two faces' surfaces meet: on a quarter rod,
/// the line where the wall meets the plane y = 0, and the quarter circle where it meets the top,
/// each traced from its faces. The rod reads closed, a note counts the edges rebuilt, and each lies
/// on its exact curve within its own tolerance `d`. Its volume is pi R^2 H / 4 to within what
/// those edges move: a trim moved by `d` along `L` mm changes each of its two faces' areas by at
/// most `d L`, and their terms of the volume (p . n / 3, at most H / 3 on the top, R / 3 on the
/// wall and 0 on the plane through the axis) by at most (H + R) / 3 d L; plus 1e-8 of it, the
/// accuracy the mass properties are asked for.
#[test]
fn an_edge_with_no_curve_is_where_its_two_faces_meet() {
    let volume = PI * R_Q * R_Q * H_Q / 4.0;
    for curveless in [&["wall line"][..], &["top arc"], &["wall line", "top arc"]] {
        let read = read_solids_with(&quarter_rod(curveless, false), &FoldedTrims);
        assert!(read.failures.is_empty(), "{curveless:?}: {:?}", read.failures);
        let s = &read.solids[0];
        assert!(!s.sheet, "{curveless:?}");
        let note = format!("{} edges with no curve rebuilt from their faces' intersection", curveless.len());
        assert!(s.notes.iter().any(|n| n == &note), "{curveless:?}: {:?}", s.notes);
        assert_eq!(counts(&s.brep), [2, 1, 5, 9, 6], "{curveless:?}");
        solidcore_ops::record_check::validate(&s.brep).unwrap();
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
        assert!(body.is_manifold_solid().unwrap(), "{curveless:?}");
        let mut moved = 0.0;
        if curveless.contains(&"wall line") {
            let (off, tol) = edge_off(&s.brep, [R_Q, 0.0, 0.0], [R_Q, 0.0, H_Q], |p| det::hypot(p[0] - R_Q, p[1]));
            assert!(off <= tol, "{curveless:?}: the wall line lies {off:e} off x = R, y = 0 (tolerance {tol:e})");
            moved += (H_Q + R_Q) / 3.0 * tol * H_Q;
        }
        if curveless.contains(&"top arc") {
            let (off, tol) = edge_off(&s.brep, [R_Q, 0.0, H_Q], [0.0, R_Q, H_Q], |p| det::hypot(det::hypot(p[0], p[1]) - R_Q, p[2] - H_Q));
            assert!(off <= tol, "{curveless:?}: the top arc lies {off:e} off its circle (tolerance {tol:e})");
            moved += (H_Q + R_Q) / 3.0 * tol * (PI * R_Q / 2.0);
        }
        let mass = body.mass_properties(1e-8).unwrap();
        assert!((mass.volume - volume).abs() <= moved + 1e-8 * volume, "{curveless:?}: {} vs {volume} (within {moved:e})", mass.volume);
    }
}

fn half_rim_frustum(curveless: &[usize], top_normal: V) -> p21::Exchange {
    let (big, small, h) = (20.0, 10.0, 10.0);
    let mut w = W::default();
    let vb = [w.vertex([big, 0.0, 0.0]), w.vertex([-big, 0.0, 0.0])];
    let vt = [w.vertex([small, 0.0, h]), w.vertex([-small, 0.0, h])];
    let cb = w.circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], big);
    let ct = w.circle([0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], small);
    let b1 = w.add(format!("EDGE_CURVE('',#{},#{},#{cb},.T.)", vb[0], vb[1]));
    let b2 = w.add(format!("EDGE_CURVE('',#{},#{},#{cb},.T.)", vb[1], vb[0]));
    let top = |k: usize| {
        if curveless.contains(&k) { "$".to_string() } else { format!("#{ct}") }
    };
    let t1 = w.add(format!("EDGE_CURVE('',#{},#{},{},.T.)", vt[0], vt[1], top(0)));
    let t2 = w.add(format!("EDGE_CURVE('',#{},#{},{},.T.)", vt[1], vt[0], top(1)));
    let (o, d) = (w.pt([big, 0.0, 0.0]), w.dir([small - big, 0.0, h]));
    let v = w.add(format!("VECTOR('',#{d},1.)"));
    let l = w.add(format!("LINE('',#{o},#{v})"));
    let seam = w.add(format!("EDGE_CURVE('',#{},#{},#{l},.T.)", vb[0], vt[0]));
    let face = |w: &mut W, uses: &[(u64, bool)], surface: u64| {
        let oes: Vec<u64> = uses.iter().map(|&(e, o)| w.oe(e, o)).collect();
        let bound = w.bound(&oes, true, true);
        w.face(&[bound], surface, true)
    };
    let bottom = w.plane([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
    let lid = w.plane([0.0, 0.0, h], top_normal, [1.0, 0.0, 0.0]);
    let axis = w.axis([0.0, 0.0, h], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
    let cone = w.add(format!("CONICAL_SURFACE('',#{axis},{},{})", real(small), real(det::atan2(big - small, h))));
    let faces = [
        face(&mut w, &[(b2, false), (b1, false)], bottom),
        face(&mut w, &[(t1, true), (t2, true)], lid),
        face(&mut w, &[(b1, true), (b2, true), (seam, true), (t2, false), (t1, false), (seam, false)], cone),
    ];
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('frustum',#{shell})"));
    w.file_with_uncertainty(&[solid], 1e-6)
}

/// A cone frustum (bottom radius 20, top radius 10, height 10, in a file stating 1e-6 mm) whose
/// rims are each two half circles, one half of the top rim written with no curve (`$`), found
/// while testing a synthetic part. The half rim's two vertices lie at the ends of a diameter, so
/// both halves of the circle where the cone meets the top plane join them, and the trace towards
/// the far vertex stopped a quarter turn in ("the trace ends 14.142 mm from the far vertex"),
/// leaving the top and the cone out. Only the loops say which half is meant: the other half is
/// the top's other edge. The frustum reads closed with 3 faces and the volume
/// pi h (R^2 + R r + r^2) / 3 = 7000 pi / 3, whichever half has no curve.
#[test]
fn a_half_rim_with_no_curve_between_opposite_vertices_is_the_half_its_loops_leave() {
    let (big, small, h) = (20.0, 10.0, 10.0);
    let volume = PI * h * (big * big + big * small + small * small) / 3.0;
    for curveless in [None, Some(0), Some(1)] {
        let r = read_solids_with(&half_rim_frustum(curveless.as_slice(), [0.0, 0.0, 1.0]), &FoldedTrims);
        assert!(r.failures.is_empty(), "{curveless:?}: {:?}", r.failures);
        assert_eq!(r.solids.len(), 1, "{curveless:?}");
        let s = &r.solids[0];
        assert!(!s.sheet, "{curveless:?}: {:?}", s.notes);
        assert!(!s.notes.iter().any(|n| n.contains("left out") || n.contains("do not meet")), "{curveless:?}: {:?}", s.notes);
        if curveless.is_some() {
            assert!(s.notes.iter().any(|n| n == "1 edges with no curve rebuilt from their faces' intersection"), "{curveless:?}: {:?}", s.notes);
        }
        assert_eq!(counts(&s.brep), [2, 1, 3, 5, 4], "{curveless:?}");
        let top_edges = s.brep.edges.iter().filter(|e| e.vertices.iter().all(|&v| (s.brep.vertices[v as usize].point[2] - h).abs() < 1e-6));
        // The two arcs share their vertices. Check both so the rebuilt arc is checked in
        // either variant, and require a midpoint on each side of the diameter.
        let mut sides = Vec::new();
        for edge in top_edges {
            let eval = CurveEval::new(edge.nurbs.as_deref().unwrap_or(&edge.curve)).unwrap();
            let [lo, hi] = edge.interval;
            sides.push(eval.point(0.5 * (lo + hi)).unwrap().y);
            let slope = (big - small) / h;
            let limit = edge.tolerance.min(1e-6);
            for i in 0..=64 {
                let p = eval.point(lo + (hi - lo) * f64::from(i) / 64.0).unwrap();
                let plane_off = (p.z - h).abs();
                let cone_off = (det::hypot(p.x, p.y) - (big - slope * p.z)).abs() / det::hypot(1.0, slope);
                assert!(plane_off <= limit, "{curveless:?}: {plane_off:e} off the cap (limit {limit:e})");
                assert!(cone_off <= limit, "{curveless:?}: {cone_off:e} off the cone (limit {limit:e})");
            }
        }
        sides.sort_by(f64::total_cmp);
        assert!(matches!(sides.as_slice(), [a, b] if *a < 0.0 && *b > 0.0), "{curveless:?}: {sides:?}");
        solidcore_ops::record_check::validate(&s.brep).unwrap();
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
        assert!(body.is_manifold_solid().unwrap(), "{curveless:?}");
        let mass = body.mass_properties(1e-8).unwrap();
        assert!((mass.volume - volume).abs() < 1e-6 * volume, "{curveless:?}: volume {} vs {volume}", mass.volume);
    }
}

#[test]
fn a_closed_intersection_refuses_unproved_loop_coverage() {
    // These loops either give neither half of the top rim or supply a circle on the
    // cone whose endpoints are in the cap but whose interior is outside the tilted plane.
    for (curveless, normal) in [(&[0, 1][..], [0.0, 0.0, 1.0]), (&[0][..], [0.0, 1e-3, 1.0])] {
        let read = read_solids_with(&half_rim_frustum(curveless, normal), &FoldedTrims);
        assert!(read.solids.iter().all(|part| part.sheet), "{curveless:?}: {normal:?}");
        let messages = read
            .failures
            .iter()
            .map(|failure| failure.message.as_str())
            .chain(read.solids.iter().flat_map(|part| part.notes.iter().map(String::as_str)))
            .collect::<Vec<_>>();
        // Unproved coverage builds no arc from the loops: the edge goes to the kernel trace, as
        // on main, and its refusal names the edge whose faces do not meet along it.
        assert!(messages.iter().any(|msg| msg.contains("an edge with no curve whose faces do not meet along it")), "{messages:?}");
    }
}

/// An edge with no curve whose two faces do not meet along it cannot be rebuilt: its face is
/// refused with that cause, not as an unreadable reference. Here the wall line runs between the
/// wall and a plane y = 0 moved to y = -1, which the wall's cylinder meets only at x = sqrt(24);
/// and an edge with no curve that one face alone uses has no second face to be found from.
#[test]
fn an_edge_with_no_curve_whose_faces_do_not_meet_is_refused_with_its_cause() {
    let mut w = W::default();
    let (r, h) = (R_Q, H_Q);
    // A plane face y = -1 and the wall, sharing a curveless edge between (r, 0, 0) and (r, 0, h):
    // the plane misses both vertices by 1 mm and the curve where they meet lies at x = sqrt(24).
    let (va, vb) = (w.vertex([r, 0.0, 0.0]), w.vertex([r, 0.0, h]));
    let (vc, vd) = (w.vertex([0.0, r, 0.0]), w.vertex([0.0, r, h]));
    let shared = w.add(format!("EDGE_CURVE('',#{va},#{vb},$,.T.)"));
    let k0 = w.circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
    let bottom = w.add(format!("EDGE_CURVE('',#{va},#{vc},#{k0},.T.)"));
    let k1 = w.circle([0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
    let top = w.add(format!("EDGE_CURVE('',#{vb},#{vd},#{k1},.T.)"));
    let side = w.line_edge((vc, [0.0, r, 0.0]), (vd, [0.0, r, h]), true, 1.0);
    let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let cyl = w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(r)));
    let uses = [w.oe(bottom, true), w.oe(side, true), w.oe(top, false), w.oe(shared, false)];
    let bound = w.bound(&uses, true, true);
    let wall = w.face(&[bound], cyl, true);
    let (ve, vf) = (w.vertex([0.0, 0.0, 0.0]), w.vertex([0.0, 0.0, h]));
    let lo = w.line_edge((ve, [0.0; 3]), (va, [r, 0.0, 0.0]), true, 1.0);
    let hi = w.line_edge((vf, [0.0, 0.0, h]), (vb, [r, 0.0, h]), true, 1.0);
    let axis = w.line_edge((ve, [0.0; 3]), (vf, [0.0, 0.0, h]), true, 1.0);
    let uses = [w.oe(lo, true), w.oe(shared, true), w.oe(hi, false), w.oe(axis, false)];
    let bound = w.bound(&uses, true, true);
    let plane = w.plane([0.0, -1.0, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
    let flat = w.face(&[bound], plane, true);
    let shell = w.add(format!("OPEN_SHELL('',(#{wall},#{flat}))"));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('apart',(#{shell}))"));
    let read = read_solids_with(&w.file_with_uncertainty(&[model], TOL_Q), &FoldedTrims);
    let why = read.failures.first().map(|f| f.message.clone()).unwrap_or_default();
    assert!(why.contains("an edge with no curve whose faces do not meet along it"), "{:?}", read.failures);
    assert!(!why.contains("expected a reference"), "{why}");

    let read = read_solids_with(&quarter_rod(&["wall line"], true), &FoldedTrims);
    let why = read.failures.first().map(|f| f.message.clone()).unwrap_or_default();
    assert!(why.contains("an edge with no curve that only one face uses"), "{:?}", read.failures);
}

/// A disc of radius 30 from z -5 to 20 with a flat at y = 19.719 (solidcore#3256): its side is
/// a trimmed cylindrical face whose arcs run from the flat's corners round through -y. The
/// tight box of the body read from the file is the disc's: x and z from the arcs and the caps,
/// y from -30 (the arcs at -y) to the flat. It took the whole cylinder's (y max 30); it is held
/// to the file's own uncertainty (1e-7 mm).
#[test]
fn a_disc_with_a_flat_has_the_tight_box_of_the_disc_not_its_cylinder() {
    let (r, c, z) = (30.0_f64, 19.719, [-5.0, 20.0]);
    let x = (r * r - c * c).sqrt();
    let mut w = W::default();
    // a: the flat's corner at +x, b: at -x; 0 bottom, 1 top.
    let (a0, b0) = ([x, c, z[0]], [-x, c, z[0]]);
    let (a1, b1) = ([x, c, z[1]], [-x, c, z[1]]);
    let (va0, vb0, va1, vb1) = (w.vertex(a0), w.vertex(b0), w.vertex(a1), w.vertex(b1));
    // The arcs run counterclockwise about +z from b to a, through -y.
    let arc0 = arc_about_z(&mut w, (vb0, va0), r, z[0]);
    let arc1 = arc_about_z(&mut w, (vb1, va1), r, z[1]);
    let flat0 = w.line_edge((va0, a0), (vb0, b0), true, 1.0);
    let flat1 = w.line_edge((va1, a1), (vb1, b1), true, 1.0);
    let up_a = w.line_edge((va0, a0), (va1, a1), true, 1.0);
    let up_b = w.line_edge((vb0, b0), (vb1, b1), true, 1.0);
    // Each loop runs counterclockwise about its face's outward normal.
    let uses = [w.oe(flat0, false), w.oe(arc0, false)];
    let bound = w.bound(&uses, true, true);
    let plane = w.plane([0.0, 0.0, z[0]], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
    let bottom = w.face(&[bound], plane, true);
    let uses = [w.oe(arc1, true), w.oe(flat1, true)];
    let bound = w.bound(&uses, true, true);
    let plane = w.plane([0.0, 0.0, z[1]], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let top = w.face(&[bound], plane, true);
    let uses = [w.oe(flat0, true), w.oe(up_b, true), w.oe(flat1, false), w.oe(up_a, false)];
    let bound = w.bound(&uses, true, true);
    let plane = w.plane([0.0, c, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    let flat = w.face(&[bound], plane, true);
    let uses = [w.oe(arc0, true), w.oe(up_a, true), w.oe(arc1, false), w.oe(up_b, false)];
    let bound = w.bound(&uses, true, true);
    let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let cyl = w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(r)));
    let wall = w.face(&[bound], cyl, true);
    let shell = closed_shell(&mut w, &[bottom, top, flat, wall]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('disc',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    faces_away(&s.brep, 0, |p| [0.0, 0.0, p[2].clamp(0.0, 15.0)]);
    let mut k = solidcore::kernel::Kernel::default();
    let body = solidcore_convert::brep::to_kernel_body(&mut k, &s.brep, true).unwrap();
    let options = solidcore::query::brep::BoundingBoxOptions { approx: false, tight: true, expand_by_zone_tol_3d: false };
    let bx = solidcore::query::brep::calculate_bounding_box(&k, &body, options).unwrap();
    let (lo, hi) = (bx.min(), bx.max());
    let got = [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z];
    let want = [-r, -r, z[0], r, c, z[1]];
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1e-7), "{got:?}, {want:?} expected");
}

#[test]
fn a_ball_bounded_by_its_seam_alone() {
    for same_sense in [true, false] {
        let mut w = W::default();
        let (n, south) = ([0.0, 0.0, 5.0], [0.0, 0.0, -5.0]);
        let (vn, vs) = (w.vertex(n), w.vertex(south));
        // The meridian through +x: angle 0 at the north pole, π at the south.
        let k = w.circle([0.0; 3], if same_sense { [0.0, 1.0, 0.0] } else { [0.0, -1.0, 0.0] }, [0.0, 0.0, 1.0], 5.0);
        let e = w.add(format!("EDGE_CURVE('',#{vn},#{vs},#{k},{})", b(same_sense)));
        let (o1, o2) = (w.oe(e, true), w.oe(e, false));
        let bound = w.bound(&[o1, o2], true, true);
        let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let sphere = w.add(format!("SPHERICAL_SURFACE('',#{a},5.)"));
        let face = w.face(&[bound], sphere, true);
        let shell = closed_shell(&mut w, &[face]);
        let solid = w.add(format!("MANIFOLD_SOLID_BREP('ball',#{shell})"));
        let s = one_solid(&w.file(&[solid]));
        assert_eq!(counts(&s.brep), [2, 1, 1, 1, 2]);
        let e = &s.brep.edges[0];
        let [a0, a1] = solidcore_ops::label::edge_curve_interval(e).unwrap();
        assert!((a1 - a0 - PI).abs() < 1e-12, "{:?}", e.interval);
        faces_away(&s.brep, 0, |_| [0.0; 3]);
    }
}

/// A ball of `radius` about `c`, its axis `z` and its angle from `x`, bounded by its seam out and
/// back: one half circle from pole to pole, or that cut at the equator (`split`).
fn seamed_ball(c: V, z: V, x: V, radius: f64, split: bool) -> Solid {
    let mut w = W::default();
    let at = |d: V, k: f64| [c[0] + k * d[0], c[1] + k * d[1], c[2] + k * d[2]];
    let (north, south) = (w.vertex(at(z, radius)), w.vertex(at(z, -radius)));
    // The meridian through +x runs from the north pole about z × x: angle 0 there, π at the south.
    let y = [z[1] * x[2] - z[2] * x[1], z[2] * x[0] - z[0] * x[2], z[0] * x[1] - z[1] * x[0]];
    let k = w.circle(c, y, z, radius);
    let mut arcs = Vec::new();
    if split {
        let middle = w.vertex(at(x, radius));
        arcs.push(w.add(format!("EDGE_CURVE('',#{north},#{middle},#{k},.T.)")));
        arcs.push(w.add(format!("EDGE_CURVE('',#{middle},#{south},#{k},.T.)")));
    } else {
        arcs.push(w.add(format!("EDGE_CURVE('',#{north},#{south},#{k},.T.)")));
    }
    let mut uses: Vec<u64> = arcs.iter().map(|e| w.oe(*e, true)).collect();
    uses.extend(arcs.iter().rev().map(|e| w.oe(*e, false)).collect::<Vec<_>>());
    let bound = w.bound(&uses, true, true);
    let a = w.axis(c, z, x);
    let sphere = w.add(format!("SPHERICAL_SURFACE('',#{a},{})", real(radius)));
    let face = w.face(&[bound], sphere, true);
    let shell = closed_shell(&mut w, &[face]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('ball',#{shell})"));
    one_solid(&w.file(&[solid]))
}

/// The file `record` is written as, each edge `keep` picks written whatever it is.
fn written_keeping(record: &Brep, keep: impl Fn(usize) -> bool) -> crate::write::product::Exported {
    let body =
        crate::write::product::ExportBody { name: "ball".into(), record, color: None, faces: Vec::new(), layer: String::new(), material: None };
    crate::write::product::bodies_keeping_edges(vec![body], &crate::write::product::Header::default(), |_, _| String::new(), |_, e| keep(e)).unwrap()
}

/// How many VERTEX_LOOP, EDGE_CURVE, FACE_BOUND and FACE_OUTER_BOUND `ex` has.
fn boundary_counts(ex: &p21::Exchange) -> [usize; 4] {
    ["VERTEX_LOOP", "EDGE_CURVE", "FACE_BOUND", "FACE_OUTER_BOUND"].map(|n| ex.entities.values().filter(|e| e.name() == n).count())
}

/// #36258: a whole sphere's seam is no edge of the ball, and a reader that finds no face inside a
/// boundary running along one edge and back takes the file for empty. The face is written with
/// one point as its bound, the pole along its axis, and reads back as the ball it was.
#[test]
fn a_whole_sphere_is_written_bounded_by_a_vertex_at_its_pole() {
    for (c, z, x) in [
        ([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
        ([300.0, -200.0, 100.0], [0.6, 0.0, 0.8], [0.0, 1.0, 0.0]),
    ] {
        let radius = 12.5;
        let ball = seamed_ball(c, z, x, radius, false);
        assert_eq!(counts(&ball.brep), [2, 1, 1, 1, 2], "{z:?}");
        let written = written_keeping(&ball.brep, |_| false);
        let ex = p21::parse(&written.text).unwrap();
        assert_eq!(boundary_counts(&ex), [1, 0, 1, 0], "{z:?}: {}", written.text);
        assert_eq!(written.edge_ids, [[[0]]], "the seam has no EDGE_CURVE");
        // The loop's vertex is the pole at centre + radius × axis.
        let point = |v: u64| -> V {
            let p = ex.get(v).unwrap().params()[1].as_ref_id().unwrap();
            let xyz = ex.get(p).unwrap().params()[1].as_list().unwrap();
            [0, 1, 2].map(|i| xyz[i].as_f64().unwrap())
        };
        let vertex = ex.entities.values().find(|e| e.name() == "VERTEX_LOOP").unwrap().params()[1].as_ref_id().unwrap();
        let pole = [0, 1, 2].map(|i| c[i] + radius * z[i]);
        assert!(len3(sub3(point(vertex), pole)) < 1e-9, "{z:?}: {:?} for {pole:?}", point(vertex));
        let back = one_solid(&ex);
        assert_eq!(counts(&back.brep), [2, 1, 1, 1, 2], "{z:?}");
        let expected = 4.0 / 3.0 * PI * radius * radius * radius;
        let (volume, check) = volume_and_check(&back);
        assert!((volume - expected).abs() < 1e-6 * expected, "{z:?}: {volume} against {expected}");
        assert!(check.is_valid(), "{z:?}: {check:?}");
        faces_away(&back.brep, 0, |_| c);
    }
}

/// A seam something in the file refers to is written as the edge it is, and so is one cut in two:
/// the vertex on it is there for a reason the sphere does not give.
#[test]
fn a_whole_spheres_seam_that_carries_something_stays_an_edge() {
    let (z, x) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let ball = seamed_ball([0.0; 3], z, x, 5.0, false);
    let written = written_keeping(&ball.brep, |e| e == 0);
    let ex = p21::parse(&written.text).unwrap();
    assert_eq!(boundary_counts(&ex), [0, 1, 0, 1], "{}", written.text);
    assert_eq!(ex.get(written.edge_ids[0][0][0]).unwrap().name(), "EDGE_CURVE");
    let split = seamed_ball([0.0; 3], z, x, 5.0, true);
    assert_eq!(counts(&split.brep), [2, 1, 1, 2, 3]);
    let written = written_keeping(&split.brep, |_| false);
    let ex = p21::parse(&written.text).unwrap();
    assert_eq!(boundary_counts(&ex), [0, 2, 0, 1], "{}", written.text);
}

fn ellipsoid_weight(i: usize, j: usize) -> f64 {
    let weight = |k: usize| if k.is_multiple_of(2) { 1.0 } else { std::f64::consts::FRAC_1_SQRT_2 };
    weight(i) * weight(j)
}

fn spline_ellipsoid(
    at: &[V],
    swap: bool,
    axes: (f64, f64),
    origin_x: f64,
    uncertainty: f64,
    seam_offset: f64,
    row_weight: impl Fn(usize, usize) -> f64,
) -> p21::Exchange {
    parse(&ellipsoid_data(at, (swap, false), axes, origin_x, uncertainty, seam_offset, row_weight))
}

fn ellipsoid_data(
    at: &[V],
    (swap, reverse): (bool, bool),
    (a, c): (f64, f64),
    origin_x: f64,
    uncertainty: f64,
    seam_offset: f64,
    row_weight: impl Fn(usize, usize) -> f64,
) -> String {
    // A circle in 9 control points (u), a half circle from the south pole to the north in 5 (v).
    let around = [[1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [-1.0, 1.0], [-1.0, 0.0], [-1.0, -1.0], [0.0, -1.0], [1.0, -1.0], [1.0, 0.0]];
    let up = [[0.0, -1.0], [1.0, -1.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let mut w = W::default();
    let mut rows = Vec::new();
    let mut weights = Vec::new();
    let (nu, nv, flags, mult, knots) = if swap {
        (up.len(), around.len(), ".F.,.T.", "(3,2,3),(3,2,2,2,3)", "(0.,1.,2.),(0.,1.,2.,3.,4.)")
    } else {
        (around.len(), up.len(), ".T.,.F.", "(3,2,2,2,3),(3,2,3)", "(0.,1.,2.,3.,4.),(0.,1.,2.)")
    };
    for u in 0..nu {
        let mut pts = Vec::new();
        let mut ws = Vec::new();
        for v in 0..nv {
            let (i, j) = if swap { (v, u) } else { (u, v) };
            // The knots are symmetric. Reverse the complete, already perturbed net.
            let i = if reverse { around.len() - 1 - i } else { i };
            let [x, y] = around[i];
            let [r, z] = up[j];
            let offset = if i == around.len() - 1 { seam_offset } else { 0.0 };
            pts.push(w.pt([origin_x + a * x * r + offset, a * y * r, c * z]));
            ws.push(real(row_weight(i, j)));
        }
        rows.push(format!("({})", list(&pts)));
        weights.push(format!("({})", ws.join(",")));
    }
    let surface = w.add(format!(
        "(BOUNDED_SURFACE()B_SPLINE_SURFACE(2,2,({}),.UNSPECIFIED.,{flags},.F.)B_SPLINE_SURFACE_WITH_KNOTS({mult},{knots},.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({}))REPRESENTATION_ITEM('')SURFACE())",
        rows.join(","),
        weights.join(",")
    ));
    let bounds: Vec<u64> = at
        .iter()
        .map(|&p| {
            let v = w.vertex(p);
            let l = w.add(format!("VERTEX_LOOP('',#{v})"));
            w.add(format!("FACE_BOUND('',#{l},.T.)"))
        })
        .collect();
    let face = w.face(&bounds, surface, swap == reverse);
    let shell = closed_shell(&mut w, &[face]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('ellipsoid',#{shell})"));
    w.data_with_uncertainty(&[solid], uncertainty)
}

/// #8269: an ellipsoid as Open CASCADE writes one, a single rational spline face closed on
/// itself in u, both of its v sides drawn to a pole, bounded by a VERTEX_LOOP alone (at the south
/// pole, the north, or both). It is the whole surface: one closed solid of the ellipsoid's
/// volume, 4/3 π a² c, its loop the first u control line from pole to pole and back. A vertex
/// that is not at a pole is still refused, and so is a surface whose last u control line is the
/// first only in its points, its weights in no common ratio (one so far apart it overflows).
#[test]
fn a_closed_spline_bounded_by_a_vertex_at_its_pole_is_the_whole_surface() {
    let (a, c) = (100.0, 80.0);
    let fixture = |at: &[V], swap, (scale, uncertainty, offset): (f64, f64, f64), weights: &dyn Fn(usize, usize) -> f64| {
        spline_ellipsoid(at, swap, (scale * a, scale * c), 0.0, uncertainty, offset, weights)
    };
    let (south, north) = ([0.0, 0.0, -c], [0.0, 0.0, c]);
    for swap in [false, true] {
        let solid = |at: &[V]| fixture(at, swap, (1.0, 1e-7, 0.0), &ellipsoid_weight);
        let expected = 4.0 / 3.0 * PI * a * a * c;
        for at in [vec![south], vec![north], vec![south, north], vec![]] {
            let s = one_solid(&solid(&at));
            assert_eq!(counts(&s.brep), [2, 1, 1, 1, 2], "{at:?}");
            let (volume, check) = volume_and_check(&s);
            assert!((volume - expected).abs() < 1e-6 * expected, "{at:?}: {volume} against {expected}");
            assert!(check.is_valid(), "{at:?}: {check:?}");
        }
        let r = read_solids(&solid(&[[a, 0.0, 0.0]]));
        assert!(r.solids.is_empty());
        assert!(r.failures.iter().any(|f| f.message.contains("a face without an edge loop")), "{:?}", r.failures);
    }
    // The first line's weights 1e-310, the last's 5e8 and 8e8 (each in the reader's range):
    // their ratios overflow.
    let apart = |i: usize, j: usize| match i {
        0 => 1e-310,
        8 => {
            if j.is_multiple_of(2) {
                5e8
            } else {
                8e8
            }
        }
        _ => ellipsoid_weight(i, j),
    };
    let r = read_solids(&fixture(&[south], false, (1.0, 1e-7, 0.0), &apart));
    assert!(r.solids.is_empty(), "a surface whose ends' weights are in no common ratio is not closed");
    assert!(r.failures.iter().any(|f| f.message.contains("a face without an edge loop")), "{:?}", r.failures);

    let base_weights = ellipsoid_weight;
    let scaled_weights = |i, j| base_weights(i, j) * if i == 8 { 2.1 } else { 1.0 };
    let perturbed_weights = |i, j| base_weights(i, j) * if (i, j) == (8, 1) { 1.0 + 5e-10 } else { 1.0 };
    // The remaining volume is the integral of the annular sections between the heights
    // where the ellipsoid meets the drill cylinder.
    let check_hole = |import: &Solid, scale: f64| {
        use solidcore_ops::boolean::{BooleanOp, boolean};
        let (a, c) = (scale * a, scale * c);
        let (body, _) = solidcore_ops::Body::from_record(&import.brep, true).unwrap();
        let radius = a / 4.0;
        let drill = solidcore_ops::make_cylinder([0.0, 0.0, -2.0 * c], radius, 4.0 * c).unwrap();
        let cut = boolean(body, drill, BooleanOp::Subtract).unwrap_or_else(|error| panic!("hole at scale {scale}: {error}")).unwrap();
        let volume = cut.mass_properties(1e-9).unwrap().volume;
        let expected = 4.0 / 3.0 * PI * a * a * c * det::powf(1.0 - det::powi(radius / a, 2), 1.5);
        assert!((volume - expected).abs() < 1e-8 * expected, "hole at scale {scale}: {volume} against {expected}");
    };
    for swap in [false, true] {
        let file = fixture(&[south], swap, (1.0, 1e-7, 0.0), &scaled_weights);
        let scaled = one_solid(&file);
        // Proportional boundary weights need no change to the net.
        let (&id, _) = file.entities.iter().find(|(_, e)| e.record("RATIONAL_B_SPLINE_SURFACE").is_some()).unwrap();
        let source = Reader::new(&file, crate::read::Units::default()).surface(id).unwrap();
        let crate::geom::Surface::BSpline(spline) = &*source else { panic!("a B-spline surface") };
        assert_eq!(scaled.brep.faces[0].surface, map_bspline_surface(spline).unwrap());
        assert!(!scaled.notes.iter().any(|n| n.contains("spline surfaces whose ends meet") || n.contains("repaired spline seams")));
        assert!(volume_and_check(&scaled).1.is_valid());
        for (scale, uncertainty, beyond) in [(0.5, 1e-7, false), (10.0, 1e-7, true), (100.0, 1e-7, true), (100.0, 1e-5, true)] {
            let poles = [[0.0, 0.0, -scale * c]];
            let body = one_solid(&fixture(&poles, swap, (scale, uncertainty, 0.0), &perturbed_weights));
            let (volume, check) = volume_and_check(&body);
            let expected = 4.0 / 3.0 * PI * det::powi(scale * a, 2) * scale * c;
            assert!((volume - expected).abs() < 1e-8 * expected, "{swap} {scale} {uncertainty}: {volume} against {expected}");
            assert!(check.is_valid(), "{swap} {scale} {uncertainty}: {check:?}");
            let message = if beyond {
                "repaired spline seams whose displacement bound exceeds the file uncertainty"
            } else {
                "spline surfaces whose ends meet"
            };
            assert!(body.notes.iter().any(|n| n.contains(message)), "{swap} {scale} {uncertainty}: {:?}", body.notes);
            if !swap && uncertainty == 1e-7 && beyond {
                check_hole(&body, scale);
            }
        }
    }
    let mismatch = |i, j| base_weights(i, j) * if (i, j) == (8, 1) { 1.0 + 2e-9 } else { 1.0 };
    let open = read_solids(&fixture(&[south], false, (1.0, 1e-7, 0.0), &mismatch));
    assert!(open.solids.is_empty(), "the seam meets neither the file tolerance nor the previous weight-ratio check");

    let (scale, uncertainty) = (10.0, 1e-7);
    let offset = one_solid(&fixture(&[[0.0, 0.0, -scale * c]], false, (scale, uncertainty, 0.3 * uncertainty), &base_weights));
    check_hole(&offset, scale);
}

// The two poles and the single seam, used twice, bound the whole patch in either parameter frame.
fn check_ellipsoid_import(file: &p21::Exchange, swap: bool) {
    let solid = one_solid(file);
    assert_eq!(counts(&solid.brep), [2, 1, 1, 1, 2]);
    let face = &solid.brep.faces[0];
    let [Loop::Edges { edges }] = face.loops.as_slice() else { panic!("one seam loop") };
    assert_eq!(edges.len(), 2);
    assert_ne!(edges[0].forward, edges[1].forward);
    let period = SurfaceEval::new(&face.surface).unwrap().domain().period;
    assert_eq!(period, if swap { [None, Some(4.0)] } else { [Some(4.0), None] });
}

#[test]
fn a_repaired_ellipsoid_round_trips_twice_without_a_second_repair() {
    let fixture = |unit: f64| {
        ellipsoid_data(&[[0., 0., -8. / unit]], (false, false), (10. / unit, 8. / unit), 0., 1e-6 / unit, 0., |i, j| {
            ellipsoid_weight(i, j) * if (i, j) == (8, 1) { 1. + 5e-10 } else { 1. }
        })
    };
    let mm = fixture(1.);
    let metres = fixture(1000.).replace("SI_UNIT(.MILLI.,.METRE.)", "SI_UNIT($,.METRE.)");
    let permuted = mm.lines().rev().collect::<Vec<_>>().join("\n");
    let count = |s: &Solid| s.notes.iter().filter(|n| n.contains("spline surfaces whose ends meet") || n.contains("repaired spline seams")).count();
    let original = one_solid(&parse(&mm));
    let reference = SurfaceEval::new(original.brep.faces[0].parameters()).unwrap();
    for data in [mm, permuted, metres] {
        let mut s = one_solid(&parse(&data));
        assert_eq!(count(&s), 1, "{:?}", s.notes);
        for pass in 0..=2 {
            if pass > 0 {
                // Keep the explicit seam so the reimport takes the edge-loop path.
                let written = written_keeping(&s.brep, |_| true);
                let file = p21::parse(&written.text).unwrap();
                assert_eq!(boundary_counts(&file)[1], 1);
                s = one_solid_with(&file, &KernelTrims);
                assert_eq!(count(&s), 0, "{:?}", s.notes);
            }
            let (volume, report) = volume_and_check(&s);
            assert!(report.is_valid(), "pass {pass} {report:?}");
            assert!((volume / (4. * PI * 100. * 8. / 3.) - 1.).abs() < 1e-8);
            // Recognition may add a revolution label. Compare the actual trim
            // parameters on the retained NURBS, not the label's angle.
            let face = &s.brep.faces[0];
            if pass > 0 {
                assert!(matches!(face.surface, BSurface::PlacedRevolution { .. }) && face.nurbs.is_some());
            }
            let surface = SurfaceEval::new(face.parameters()).unwrap();
            for u in [0., 0.5, 2., 3.5, 4.] {
                for v in [0., 0.5, 1., 1.5, 2.] {
                    let p = reference.point([u, v]).unwrap();
                    assert!(surface.point([u, v]).unwrap().dist(p) < 1e-11, "pass {pass} at {u},{v}");
                }
            }
        }
    }
}

#[test]
fn repaired_ellipsoid_has_two_opposite_trims_on_the_final_surface() {
    let (south, north) = ([0., 0., -8.], [0., 0., 8.]);
    for swap in [false, true] {
        let file = |at: &[V]| {
            spline_ellipsoid(at, swap, (10., 8.), 0., 1e-7, 0., |i, j| ellipsoid_weight(i, j) * if (i, j) == (8, 1) { 1. + 5e-10 } else { 1. })
        };
        for at in [&[][..], &[south], &[north], &[south, north], &[[0., 0., -8. + 1e-8]]] {
            let s = one_solid(&file(at));
            assert_eq!(counts(&s.brep), [2, 1, 1, 1, 2]);
            let (volume, check) = volume_and_check(&s);
            assert!(check.is_valid(), "{swap} {at:?} {check:?}");
            assert!((volume / (4. * PI * 100. * 8. / 3.) - 1.).abs() < 1e-8);
            let face = &s.brep.faces[0];
            let [Loop::Edges { edges }] = face.loops.as_slice() else { panic!("one seam loop") };
            let [a, b] = edges.as_slice() else { panic!("two trims") };
            assert_eq!((a.edge, b.edge), (0, 0));
            assert_ne!(a.forward, b.forward);
            let edge = &s.brep.edges[0];
            let curve = CurveEval::new(&edge.curve).unwrap();
            let surface = SurfaceEval::new(&face.surface).unwrap();
            let d = usize::from(swap);
            assert_eq!(surface.domain().period[d], Some(4.));
            for k in 0..=8 {
                let t = f64::from(k) / 4.;
                let uv = [a, b].map(|e| solidcore_ops::pcurve::eval(&e.pcurve, t).unwrap());
                assert!(((uv[0][d] - uv[1][d]).abs() - 4.).abs() < 1e-10);
                for p in uv {
                    assert!((p[1 - d] - t).abs() < 1e-10);
                    assert!(surface.point(p).unwrap().dist(curve.point(t).unwrap()) <= edge.tolerance);
                }
            }
        }
        let refused = read_solids(&file(&[south, [10., 0., 0.]]));
        assert!(refused.solids.is_empty() && refused.failures.len() == 1);
    }
}

#[test]
fn repaired_ellipsoid_halves_and_drills_preserve_volume_in_both_frames() {
    use solidcore_ops::boolean::{BooleanOp, boolean};
    use solidcore_ops::check::CheckLevel;
    let (a, c) = (10., 8.);
    let full = 4. * PI * a * a * c / 3.;
    // For a unit transverse drill integrate 2a sqrt(1-q) on the unit disk,
    // q = y²/a² + z²/c². Disk means through q³ follow by polar integration.
    // q <= 1/64, so even 2a π (1/64)^4 / 16 bounds the omitted volume.
    let (u, v) = (1. / (a * a), 1. / (c * c));
    let q = (u + v) / 4.;
    let q2 = (u * u + v * v) / 8. + u * v / 12.;
    let q3 = (5. * (u * u * u + v * v * v) + 3. * u * v * (u + v)) / 64.;
    let transverse = full - 2. * a * PI * (1. - q / 2. - q2 / 8. - q3 / 16.);
    let axial = full * det::powf(1. - u, 1.5);
    let mut invalid = Vec::new();
    for swap in [false, true] {
        for (reverse, indices) in [(false, &[0][..]), (false, &[4][..]), (false, &[0, 1, 4][..]), (true, &[0, 1, 4][..])] {
            let data = ellipsoid_data(&[[0., 0., -c]], (swap, reverse), (a, c), 0., 1e-7, 0., |i, j| {
                ellipsoid_weight(i, j) * if i == 8 && indices.contains(&j) { 1. + 5e-10 } else { 1. }
            });
            let s = one_solid(&parse(&data));
            for (op, expected) in [full / 2., full / 2., axial, transverse].into_iter().enumerate() {
                let label = (swap, reverse, indices, op);
                let (body, _) = solidcore_ops::Body::from_record(&s.brep, true).unwrap();
                let tool = if op < 2 {
                    let mut corner = [-20.; 3];
                    let mut size = [40.; 3];
                    corner[op] = 0.;
                    size[op] = 20.;
                    solidcore_ops::make_box(corner, size).unwrap()
                } else {
                    let drill = solidcore_ops::make_cylinder([0., 0., -20.], 1., 40.).unwrap();
                    if op == 3 {
                        drill.transform(&[[0., 0., -1., 0.], [0., 1., 0., 0.], [1., 0., 0., 0.], [0., 0., 0., 1.]]).unwrap();
                    }
                    drill
                };
                for operand in [&body, &tool] {
                    assert!(operand.check(CheckLevel::All).unwrap().is_valid(), "{label:?}");
                }
                let cut = boolean(body, tool, BooleanOp::Subtract).unwrap_or_else(|e| panic!("{label:?} {e}")).unwrap();
                let check = cut.check(CheckLevel::All).unwrap();
                if !check.is_valid() {
                    invalid.push((label, check));
                    continue;
                }
                let volume = cut.mass_properties(1e-9).unwrap().volume;
                assert!((volume / expected - 1.).abs() < 1e-8, "{label:?} {volume} vs {expected}");
            }
        }
    }
    assert!(invalid.is_empty(), "{invalid:?}");
}

// Both signs of y, before and after writing the explicit seam. A valid shell alone
// does not show whether the Boolean kept the correct side of the meridian.
fn check_seam_halves(mut s: Solid, a: f64, c: f64) {
    use solidcore_ops::boolean::{BooleanOp, boolean};
    use solidcore_ops::check::CheckLevel;

    let half = 2. * PI * a * a * c / 3.;
    for pass in 0..=1 {
        if pass == 1 {
            let file = p21::parse(&written_keeping(&s.brep, |_| true).text).unwrap();
            assert_eq!(boundary_counts(&file)[1], 1);
            s = one_solid_with(&file, &KernelTrims);
            assert!(!s.notes.iter().any(|n| n.contains("closed on themselves") || n.contains("repaired spline seams")), "{:?}", s.notes);
        }
        let mut total = 0.;
        for y in [0., -2. * a] {
            let (body, _) = solidcore_ops::Body::from_record(&s.brep, true).unwrap();
            assert!(body.check(CheckLevel::All).unwrap().is_valid());
            let tool = solidcore_ops::make_box([-2. * a, y, -2. * c], [4. * a, 2. * a, 4. * c]).unwrap();
            let cut = boolean(body, tool, BooleanOp::Subtract).unwrap().unwrap();
            let check = cut.check(CheckLevel::All).unwrap();
            assert!(check.is_valid(), "pass {pass}, y={y}: {check:?}");
            let volume = cut.mass_properties(1e-9).unwrap().volume;
            assert!((volume / half - 1.).abs() < 1e-8, "pass {pass}, y={y}: {volume} vs {half}");
            total += volume;
        }
        assert!((total / (2. * half) - 1.).abs() < 1e-8);
    }
}

#[test]
fn large_shifted_seam_halves_survive_step_exchange() {
    let (a, c) = (1000., 440.);
    for swap in [false, true] {
        for reverse in [false, true] {
            let data = ellipsoid_data(&[[0., 0., -c], [0., 0., c]], (swap, reverse), (a, c), 0., 1e-7, 5.7e-8, ellipsoid_weight);
            let s = one_solid(&parse(&data));
            let edge = &s.brep.edges[0];
            let curve = CurveEval::new(&edge.curve).unwrap();
            let surface = SurfaceEval::new(s.brep.faces[0].parameters()).unwrap();
            for t in [0., 2.] {
                let p = curve.point(t).unwrap();
                assert!(p.dist(Vec3::new(0., 0., (t - 1.) * c)) <= edge.tolerance);
                for u in [0., 4.] {
                    assert!(surface.point(if swap { [t, u] } else { [u, t] }).unwrap().dist(p) <= edge.tolerance);
                }
            }
            check_seam_halves(s, a, c);
        }
    }
}

#[test]
fn unequal_seam_weights_preserve_halves_through_step_exchange() {
    let (a, c) = (10., 8.);
    for both in [false, true] {
        for reverse in [false, true] {
            let data = ellipsoid_data(&[[0., 0., -c]], (false, reverse), (a, c), 0., 1e-7, 0., |i, j| {
                let delta = match (i, j) {
                    (8, 1) => -2e-10,
                    (8, 2) => 3e-10,
                    (0, 3) if both => 4e-10,
                    _ => 0.,
                };
                ellipsoid_weight(i, j) * (1. + delta)
            });
            let s = one_solid(&parse(&data));
            let BSurface::RationalSpline { homogeneous, .. } = s.brep.faces[0].parameters() else { panic!("a spline") };
            assert_eq!(homogeneous[0], homogeneous[8]);
            for (j, h) in homogeneous[0].iter().enumerate() {
                assert_eq!(h[3], ellipsoid_weight(0, j), "both={both}, reverse={reverse}, j={j}");
            }
            check_seam_halves(s, a, c);
        }
    }
}

fn source_spline(file: &p21::Exchange) -> BSurface {
    let (&id, _) = file.entities.iter().find(|(_, e)| e.record("RATIONAL_B_SPLINE_SURFACE").is_some()).unwrap();
    let source = Reader::new(file, crate::read::Units::default()).surface(id).unwrap();
    let crate::geom::Surface::BSpline(spline) = &*source else { panic!("a B-spline surface") };
    map_bspline_surface(spline).unwrap()
}

#[test]
fn explicit_seam_with_unequal_weights_preserves_halves() {
    let (a, c) = (10., 8.);
    let mut s = one_solid(&spline_ellipsoid(&[], false, (a, c), 0., 1e-7, 0., ellipsoid_weight));
    let face = &mut s.brep.faces[0];
    let BSurface::RationalSpline { homogeneous, .. } = face.nurbs.as_deref_mut().unwrap_or(&mut face.surface) else { panic!("a spline") };
    // Leave the seam edge and all Cartesian controls in place. Only the surface's
    // last equatorial weight changes, enough to exceed the evaluator's relative cutoff.
    homogeneous[8][2] = homogeneous[8][2].map(|x| x * (1. + 2e-9));
    let file = p21::parse(&written_keeping(&s.brep, |_| true).text).unwrap();
    assert_eq!(boundary_counts(&file)[1], 1);
    assert_eq!(SurfaceEval::new(&source_spline(&file)).unwrap().domain().period[0], None);
    let imported = one_solid_with(&file, &KernelTrims);
    assert_eq!(SurfaceEval::new(imported.brep.faces[0].parameters()).unwrap().domain().period[0], Some(4.));
    check_seam_halves(imported, a, c);
}

#[test]
fn spline_ellipsoid_seam_weights_at_and_near_the_poles_preserve_the_whole_face() {
    let c = 6.280277340791552;
    let (south, north) = ([0.0, 0.0, -c], [0.0, 0.0, c]);
    for (swap, index, delta, bounds) in [(false, 0, 5e-10, &[south][..]), (true, 4, -5e-10, &[south, north][..]), (true, 3, 5e-10, &[][..])] {
        let file = spline_ellipsoid(bounds, swap, (10.0, c), 0.0, 1e-7, 0.0, |i, j| {
            ellipsoid_weight(i, j) * if (i, j) == (8, index) { 1.0 + delta } else { 1.0 }
        });
        check_ellipsoid_import(&file, swap);
    }
}

#[test]
fn a_spline_ellipsoid_repaired_at_a_pole_can_be_halved_along_its_seam() {
    use solidcore_ops::boolean::{BooleanOp, boolean};

    let (a, c) = (10.0, 6.280277340791552);
    let file = spline_ellipsoid(&[[0.0, 0.0, -c]], false, (a, c), 0.0, 1e-7, 0.0, |i, j| {
        ellipsoid_weight(i, j) * if (i, j) == (8, 0) { 1.0 + 5e-10 } else { 1.0 }
    });
    let (body, _) = solidcore_ops::Body::from_record(&one_solid(&file).brep, true).unwrap();
    let tool = solidcore_ops::make_box([-2.0 * a, 0.0, -2.0 * c], [4.0 * a, 2.0 * a, 4.0 * c]).unwrap();
    let half = boolean(body, tool, BooleanOp::Subtract).unwrap().unwrap();
    let volume = half.mass_properties(1e-9).unwrap().volume;
    let expected = 2.0 / 3.0 * PI * a * a * c;
    assert!((volume - expected).abs() < 1e-8 * expected, "{volume} against {expected}");
}

#[test]
fn spline_ellipsoid_seam_inside_the_file_uncertainty_keeps_the_solid() {
    let tol = 1e-6;
    let file = spline_ellipsoid(&[[0.0, 0.0, -0.8]], false, (1.0, 0.8), 0.0, tol, 0.99 * tol, ellipsoid_weight);
    check_ellipsoid_import(&file, false);
}

#[test]
fn spline_ellipsoid_transposed_seam_inside_the_file_uncertainty_keeps_the_solid() {
    let tol = 1e-6;
    let file = spline_ellipsoid(&[[0.0, 0.0, -0.8]], true, (1.0, 0.8), 0.0, tol, 0.95 * tol, ellipsoid_weight);
    check_ellipsoid_import(&file, true);
}

#[test]
fn spline_ellipsoid_seam_outside_the_file_uncertainty_is_refused() {
    let tol = 1e-6;
    let file = spline_ellipsoid(&[[0.0, 0.0, -0.8]], false, (1.0, 0.8), 0.0, tol, 1.01 * tol, ellipsoid_weight);
    let result = read_solids(&file);
    assert!(result.solids.is_empty());
    assert!(result.failures.iter().any(|f| f.message.contains("a face without an edge loop")), "{:?}", result.failures);
}

#[test]
fn spline_ellipsoid_with_a_shifted_and_reweighted_seam_imports_far_from_the_origin() {
    let tol = 1e-6;
    let x = 1_000_000.0;
    let file = spline_ellipsoid(&[[x, 0.0, -80.0]], false, (100.0, 80.0), x, tol, 0.3 * tol, |i, j| {
        ellipsoid_weight(i, j) * if (i, j) == (8, 1) { 1.0 + 5e-10 } else { 1.0 }
    });
    check_ellipsoid_import(&file, false);
}

#[test]
fn a_cone_reaches_its_apex_through_a_vertex_loop() {
    let mut w = W::default();
    let v = w.vertex([5.0, 0.0, 0.0]);
    let apex = w.vertex([0.0, 0.0, 10.0]);
    let k = w.circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 5.0);
    let e = w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"));
    // The cone widens down -z from its apex at z = 10 to radius 5 at z = 0.
    let a = w.axis([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
    let cone = w.add(format!("CONICAL_SURFACE('',#{a},5.,{})", real(det::atan(0.5f64))));
    let o = w.oe(e, true);
    let outer = w.bound(&[o], true, true);
    let vl = w.add(format!("VERTEX_LOOP('',#{apex})"));
    let point = w.add(format!("FACE_BOUND('',#{vl},.T.)"));
    let side = w.face(&[outer, point], cone, true);
    let o = w.oe(e, false);
    let base_bound = w.bound(&[o], true, true);
    let plane = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let base = w.face(&[base_bound], plane, false);
    let shell = closed_shell(&mut w, &[side, base]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('cone',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    // A seam from the base circle's vertex to the apex replaces the vertex loop.
    assert_eq!(counts(&s.brep), [2, 1, 2, 2, 2]);
    assert!(s.notes.iter().any(|n| n.contains("1 seam edges added")), "{:?}", s.notes);
    let f = &s.brep.faces[0];
    assert_eq!(f.loops.len(), 1);
    assert!((f.domain[1][0] + 10.0).abs() < 1e-9, "{:?}", f.domain);
    faces_away(&s.brep, 0, |p| [0.0, 0.0, p[2].clamp(1.0, 2.0)]);
}

/// The same cone written with its seam: the base circle, then the seam out to the apex and back.
/// The loop turns once round the axis and closes at the apex, so it has its seam; reading it as
/// a loop without one gave the face a second seam, a sliver out and back the face's boundary
/// crossed (#5193: a turned pin's drill point after a STEP round trip did not tessellate).
#[test]
fn a_cone_with_its_seam_to_the_apex_gets_no_other() {
    let mut w = W::default();
    let (p, top) = ([5.0, 0.0, 0.0], [0.0, 0.0, 10.0]);
    let (v, apex) = (w.vertex(p), w.vertex(top));
    let k = w.circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 5.0);
    let e = w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"));
    let seam = w.line_edge((v, p), (apex, top), true, len3(sub3(top, p)));
    let a = w.axis([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
    let cone = w.add(format!("CONICAL_SURFACE('',#{a},5.,{})", real(det::atan(0.5f64))));
    let uses = [w.oe(e, true), w.oe(seam, true), w.oe(seam, false)];
    let outer = w.bound(&uses, true, true);
    let side = w.face(&[outer], cone, true);
    let o = w.oe(e, false);
    let base_bound = w.bound(&[o], true, true);
    let plane = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let base = w.face(&[base_bound], plane, false);
    let shell = closed_shell(&mut w, &[side, base]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('cone',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    assert_eq!(counts(&s.brep), [2, 1, 2, 2, 2]);
    assert!(!s.notes.iter().any(|n| n.contains("seam edges added")), "{:?}", s.notes);
    faces_away(&s.brep, 0, |p| [0.0, 0.0, p[2].clamp(1.0, 2.0)]);
}

/// A cone point (radius 3 at z = 0, half-angle atan ½, its apex at z = −6) closed by a disk,
/// every bound a plain FACE_BOUND, the file's uncertainty 1e-5 mm: its apex VERTEX_LOOP's point
/// written 1e-6 mm off the apex, across the axis or along it (within the uncertainty, as a
/// writer's rounding leaves it). The vertex is the cone's pole: the seam from the rim runs up the
/// ruling to the apex itself, the vertex's tolerance covering its gap, and the point reads closed.
#[test]
fn a_cone_point_whose_apex_vertex_is_a_little_off_its_apex_reads_closed() {
    for off in [[6e-7, 8e-7, 0.0], [0.0, 0.0, 1e-6], [0.0, 0.0, -1e-6]] {
        let mut w = W::default();
        let v = w.vertex([3.0, 0.0, 0.0]);
        let k = w.circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 3.0);
        let rim = w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"));
        let apex = w.vertex([off[0], off[1], -6.0 + off[2]]);
        let point = w.add(format!("VERTEX_LOOP('',#{apex})"));
        let point = w.add(format!("FACE_BOUND('',#{point},.T.)"));
        let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let cone = w.add(format!("CONICAL_SURFACE('',#{a},3.,{})", real(det::atan(0.5f64))));
        // The cone's normal points out and down: the face lies below its rim, which runs −u.
        let x = w.oe(rim, false);
        let bx = w.bound(&[x], false, true);
        let side = w.face(&[point, bx], cone, true);
        let plane = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let x = w.oe(rim, true);
        let bx = w.bound(&[x], false, true);
        let disk = w.face(&[bx], plane, true);
        let shell = closed_shell(&mut w, &[side, disk]);
        let solid = w.add(format!("MANIFOLD_SOLID_BREP('point',#{shell})"));
        let s = one_solid(&w.file_with_uncertainty(&[solid], 1e-5));
        assert_eq!(counts(&s.brep), [2, 1, 2, 2, 2], "{off:?}");
        faces_away(&s.brep, 0, |p| [0.0, 0.0, p[2].clamp(-4.0, -1.0)]);
    }
}

/// A drill point (NIST `nist_ftc_10_asme1_ap242-e2.stp` #1825: radius 0.61475 at its frame's
/// origin, half angle 1.0297442575, its apex at height −0.61475 / tan of it), its rim closed by a
/// disk and its seam a line from the rim to the apex vertex. The file writes that vertex to ten
/// decimals, 6.8e-11 mm past the apex (a radius of −1.1e-10 there); the same point written a
/// hair short of the apex is checked too. The face's box ended where the vertex projects, so its
/// form's end row was a circle of that radius, not the apex point: SMLib's check refused the cone
/// (Bad Cone Radius and Bad Cone Pole past it, Surf Pole Approximation short of it). The form
/// now ends on the apex, a point, and the drill point reads valid.
#[test]
fn a_drill_point_whose_apex_vertex_is_written_a_rounding_off_its_apex_reads_valid() {
    let (r, angle, origin_y) = (0.61475, 1.0297442575f64, 14.6306209345);
    let apex = origin_y - r / det::tan(angle);
    for apex_y in [14.2612418679, 14.2612418682] {
        let mut w = W::default();
        let (p, top) = ([58.3294999996, 15.0000000007, -20.0], [57.1, apex_y, -20.0]);
        let (v, tip) = (w.vertex(p), w.vertex(top));
        let k = w.circle([57.1, p[1], -20.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0], p[0] - 57.1);
        let rim = w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"));
        let seam = w.line_edge((v, p), (tip, top), true, len3(sub3(top, p)));
        // The cone widens up +y from its apex to the rim at y = 15.
        let a = w.axis([57.1, origin_y, -20.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
        let cone = w.add(format!("CONICAL_SURFACE('',#{a},{},{})", real(r), real(angle)));
        let uses = [w.oe(rim, true), w.oe(seam, true), w.oe(seam, false)];
        let outer = w.bound(&uses, true, true);
        let side = w.face(&[outer], cone, true);
        let o = w.oe(rim, false);
        let disk_bound = w.bound(&[o], true, true);
        let plane = w.plane([57.1, p[1], -20.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
        let disk = w.face(&[disk_bound], plane, false);
        let shell = closed_shell(&mut w, &[side, disk]);
        let solid = w.add(format!("MANIFOLD_SOLID_BREP('drill point',#{shell})"));
        let s = one_solid(&w.file_with_uncertainty(&[solid], 0.005));
        assert_eq!(counts(&s.brep), [2, 1, 2, 2, 2], "apex vertex at y = {apex_y}");
        faces_away(&s.brep, 0, |q| [57.1, q[1].clamp(14.5, 14.9), -20.0]);
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, true).unwrap();
        let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "apex vertex at y = {apex_y} (apex {apex}): {report}");
    }
}

/// A solid under the cone of apex (0, 0, -2) opening up +z at 45 degrees, to its lid of radius 5
/// at z = 3: from a floor of radius 2 at z = 0 (a frustum) or, with `tip`, from the apex. Its
/// cone is stated by `(origin z, axis z, radius, semi-angle)`.
fn cone_stated(tip: bool, (z, up, radius, angle): (f64, f64, f64, f64)) -> p21::Exchange {
    let mut w = W::default();
    let (low, high) = (if tip { [0.0, 0.0, -2.0] } else { [2.0, 0.0, 0.0] }, [5.0, 0.0, 3.0]);
    let (vl, vh) = (w.vertex(low), w.vertex(high));
    let k = w.circle([0.0, 0.0, 3.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 5.0);
    let rim = w.add(format!("EDGE_CURVE('',#{vh},#{vh},#{k},.T.)"));
    let seam = w.line_edge((vl, low), (vh, high), true, 1.0);
    let mut faces = Vec::new();
    let mut around = Vec::new();
    if !tip {
        let k = w.circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 2.0);
        let foot = w.add(format!("EDGE_CURVE('',#{vl},#{vl},#{k},.T.)"));
        around.push(w.oe(foot, true));
        let o = w.oe(foot, false);
        let bound = w.bound(&[o], true, true);
        let floor = w.plane([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
        faces.push(w.face(&[bound], floor, true));
    }
    around.extend([w.oe(seam, true), w.oe(rim, false), w.oe(seam, false)]);
    let bound = w.bound(&around, true, true);
    let a = w.axis([0.0, 0.0, z], [0.0, 0.0, up], [1.0, 0.0, 0.0]);
    let cone = w.add(format!("CONICAL_SURFACE('',#{a},{},{})", real(radius), real(angle)));
    faces.push(w.face(&[bound], cone, true));
    let o = w.oe(rim, true);
    let bound = w.bound(&[o], true, true);
    let lid = w.plane([0.0, 0.0, 3.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    faces.push(w.face(&[bound], lid, true));
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('cone',#{shell})"));
    w.file(&[solid])
}

/// #35860: STEP's cone is both nappes, and a writer may place one so that the face is on the
/// nappe past the apex, where `radius + v tan a` is negative. Its boundary lies on the surface
/// exactly, but was projected onto the nappe the radius is positive on: the face was left out
/// ("a face whose boundary does not lie on its surface") and the solid came in open. Each
/// statement of the one cone reads as the same closed solid: the frustum's volume is
/// pi h (R^2 + R r + r^2) / 3 = 39 pi and its area pi (r^2 + R^2) + pi (R + r) h sqrt 2 =
/// (29 + 21 sqrt 2) pi; to the apex they are pi R^2 5 / 3 = 125 pi / 3 and (25 + 25 sqrt 2) pi.
#[test]
fn a_cone_face_past_its_surfaces_apex_reads_on_that_nappe() {
    let root = 2.0f64.sqrt();
    for tip in [false, true] {
        let (volume, area) = if tip { (125.0 * PI / 3.0, 25.0 * (1.0 + root) * PI) } else { (39.0 * PI, (29.0 + 21.0 * root) * PI) };
        for (stated, past) in [
            ((0.0, 1.0, 2.0, PI / 4.0), false),
            ((0.0, -1.0, 2.0, -PI / 4.0), false),
            ((-6.0, -1.0, 4.0, PI / 4.0), true),
            ((-6.0, 1.0, 4.0, -PI / 4.0), true),
            // Placed at the apex itself, its axis away from the face.
            ((-2.0, -1.0, 0.0, PI / 4.0), true),
        ] {
            let s = one_solid(&cone_stated(tip, stated));
            assert!(!s.sheet, "{tip} {stated:?}: {:?}", s.notes);
            assert_eq!(counts(&s.brep), if tip { [2, 1, 2, 2, 2] } else { [2, 1, 3, 3, 2] }, "{tip} {stated:?}");
            assert!(!s.notes.iter().any(|n| n.contains("left out") || n.contains("lie off")), "{tip} {stated:?}: {:?}", s.notes);
            faces_away(&s.brep, 0, |p| [0.0, 0.0, p[2].clamp(1.0, 2.0)]);
            // The cone stays as stated where its face is on the positive nappe, and is its
            // reflection through the apex (z = -2) where it is not.
            let cone = s.brep.faces.iter().find_map(|f| match &f.surface {
                BSurface::Cone { frame, radius_at_origin, half_angle } => Some((frame.origin[2], *radius_at_origin, *half_angle)),
                _ => None,
            });
            let (z, r, angle) = cone.unwrap_or_else(|| panic!("{tip} {stated:?}: no cone face"));
            let want = if past { -4.0 - stated.0 } else { stated.0 };
            assert!((z - want).abs() < 1e-12 && r == stated.2 && angle == stated.3, "{tip} {stated:?}: {z} {r} {angle}");
            let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, true).unwrap();
            let mass = body.mass_properties(1e-9).unwrap();
            assert!((mass.volume - volume).abs() < 1e-6 * volume, "{tip} {stated:?}: {mass:?}, volume {volume}");
            assert!((mass.area - area).abs() < 1e-6 * area, "{tip} {stated:?}: {mass:?}, area {area}");
            let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{tip} {stated:?}: {report}");
        }
    }
}

/// A tube (radius 5 outside, 3 inside, from z = 0 to 4) whose cylinders carry no seam edges:
/// each side is bounded by two circles whose vertices sit at different angles.
#[test]
fn bands_and_caps_without_seams_get_one() {
    let mut w = W::default();
    let ring = |w: &mut W, r: f64, z: f64, at: f64| {
        let v = w.vertex([r * det::cos(at), r * det::sin(at), z]);
        let k = w.circle([0.0, 0.0, z], [0.0, 0.0, 1.0], [det::cos(at), det::sin(at), 0.0], r);
        w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"))
    };
    let (ob, ot, ib, it) = (ring(&mut w, 5.0, 0.0, 0.0), ring(&mut w, 5.0, 4.0, 1.0), ring(&mut w, 3.0, 0.0, 2.0), ring(&mut w, 3.0, 4.0, 3.0));
    let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let (outer_cyl, inner_cyl) = (w.add(format!("CYLINDRICAL_SURFACE('',#{a},5.)")), w.add(format!("CYLINDRICAL_SURFACE('',#{a},3.)")));
    // Outside: normal out; its bottom circle runs +u, its top −u.
    let (x, y) = (w.oe(ob, true), w.oe(ot, false));
    let (bx, by) = (w.bound(&[x], true, true), w.bound(&[y], false, true));
    let outside = w.face(&[bx, by], outer_cyl, true);
    // Inside: normal towards the axis (same_sense .F.): about it, the bottom runs −u.
    let (x, y) = (w.oe(ib, false), w.oe(it, true));
    let (bx, by) = (w.bound(&[x], true, true), w.bound(&[y], false, true));
    let inside = w.face(&[bx, by], inner_cyl, false);
    // Annuli: the bottom faces −z, the top +z.
    let plane_b = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let (x, y) = (w.oe(ob, false), w.oe(ib, true));
    let (bx, by) = (w.bound(&[x], true, true), w.bound(&[y], false, true));
    let bottom = w.face(&[bx, by], plane_b, false);
    let plane_t = w.plane([0.0, 0.0, 4.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let (x, y) = (w.oe(ot, true), w.oe(it, false));
    let (bx, by) = (w.bound(&[x], true, true), w.bound(&[y], false, true));
    let top = w.face(&[bx, by], plane_t, true);
    let shell = closed_shell(&mut w, &[outside, inside, bottom, top]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('tube',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    // Each band's top circle split where the seam from its bottom vertex meets it.
    assert_eq!(counts(&s.brep), [2, 1, 4, 4 + 2 + 2, 4 + 2]);
    assert!(s.notes.iter().any(|n| n.contains("2 seam edges added")), "{:?}", s.notes);
    faces_away(&s.brep, 0, |p| {
        let r = det::hypot(p[0], p[1]);
        let k = 4.0 / r.max(1e-9);
        [p[0] * k, p[1] * k, p[2].clamp(1.0, 3.0)]
    });

    // A dome: a hemisphere bounded by its equator alone, closed by a disk.
    let mut w = W::default();
    let e = ring(&mut w, 5.0, 0.0, 0.5);
    let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let sphere = w.add(format!("SPHERICAL_SURFACE('',#{a},5.)"));
    let x = w.oe(e, true);
    let bx = w.bound(&[x], true, true);
    let dome = w.face(&[bx], sphere, true);
    let plane = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let x = w.oe(e, false);
    let bx = w.bound(&[x], true, true);
    let disk = w.face(&[bx], plane, false);
    let shell = closed_shell(&mut w, &[dome, disk]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('dome',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    // A meridian from the equator's vertex to a new vertex at the north pole.
    assert_eq!(counts(&s.brep), [2, 1, 2, 2, 2]);
    let pole = s.brep.vertices.iter().find(|v| (v.point[2] - 5.0).abs() < 1e-9);
    assert!(pole.is_some(), "{:?}", s.brep.vertices);
    faces_away(&s.brep, 0, |p| [0.0, 0.0, p[2].clamp(1.0, 2.0)]);
}

/// The net of a wall 2 mm high about z, from the exact rational circle of radius 3 (u its angle):
/// a column for each of `rows`, the circle scaled by `(sx, sy)` at height `z`.
fn wall_net(rows: &[(f64, f64, f64)]) -> BSurface {
    let cylinder = BSurface::Cylinder { frame: Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: 3.0 };
    let (form, _) = crate::kernel::form::surface_within(&cylinder, [[0.0, TAU], [0.0, 2.0]], 0.0).unwrap();
    let BSurface::RationalSpline { u_knots, homogeneous, .. } = form else { panic!("{form:?}") };
    let homogeneous =
        homogeneous.iter().map(|c| rows.iter().map(|&(sx, sy, z)| [c[0][0] * sx, c[0][1] * sy, z * c[0][3], c[0][3]]).collect()).collect();
    // One Bézier piece up the wall.
    let v_knots = [vec![0.0; rows.len()], vec![1.0; rows.len()]].concat();
    BSurface::RationalSpline { u_knots, v_knots, homogeneous }
}

/// A solid between two horizontal planes at `z`, its wall one face on `wall` bounded by the two
/// rims with the semi-axes `radii` (x, y), each running about +z where `runs` says so. The wall's
/// own normal points out where `out`.
fn walled(wall: &BSurface, out: bool, radii: [f64; 2], z: [f64; 2], runs: [bool; 2]) -> p21::Exchange {
    let (surface, _) = crate::write::topology::surface(wall, 0.0).unwrap();
    let mut writer = Writer::new();
    let wall = GeomWriter::new(&mut writer).surface(&surface);
    let mut w = W { s: writer.data(), n: writer.len() as u64 };
    let (up, x) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let rims = z.map(|z| {
        let v = w.vertex([radii[0], 0.0, z]);
        let a = w.axis([0.0, 0.0, z], up, x);
        let curve = if radii[0] == radii[1] {
            w.add(format!("CIRCLE('',#{a},{})", real(radii[0])))
        } else {
            w.add(format!("ELLIPSE('',#{a},{},{})", real(radii[0]), real(radii[1])))
        };
        w.add(format!("EDGE_CURVE('',#{v},#{v},#{curve},.T.)"))
    });
    let mut faces = Vec::new();
    for (rim, z, normal) in [(rims[0], z[0], neg(up)), (rims[1], z[1], up)] {
        let e = w.oe(rim, normal == up);
        let bound = w.bound(&[e], true, true);
        let plane = w.plane([0.0, 0.0, z], normal, x);
        faces.push(w.face(&[bound], plane, true));
    }
    let bounds = [0, 1].map(|i| {
        let e = w.oe(rims[i], runs[i]);
        w.bound(&[e], false, true)
    });
    faces.push(w.face(&bounds, wall, out));
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('tube',#{shell})"));
    w.file(&[solid])
}

/// A wall between two rims that nowhere meet is the band between them, whichever way the file
/// winds each rim (#36157, as #26380 for a cone): written winding alike, one rim is turned round.
/// - The issue's cylinder, r 3 and 2 high, as a rational spline (read as the cylinder it is) and
///   as a cylinder: volume π·3²·2 = 18π.
/// - An elliptic cylinder of semi-axes 3 and 2, a spline no analytic surface is, closed around u,
///   and with its parameters exchanged (its own normal then points in) around v: π·3·2·2 = 12π.
/// - A barrel, a spline read as a surface of revolution: its profile the parabola with the control
///   points (3, 0), (4, 1), (3, 2), so r = 3 + 2s with s = t(1 - t) and z = 2t. Over [0, 1] s
///   integrates to 1/6 and s² to 1/30: 2π(9 + 12/6 + 4/30) = 334π/15.
/// - A zone of a ball of radius 5 between z = -3 and 3: π(25·6 - 2·27/3) = 132π.
#[test]
fn a_wall_between_two_rims_is_the_band_however_they_wind() {
    let frame = Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
    let round = wall_net(&[(1.0, 1.0, 0.0), (1.0, 1.0, 2.0)]);
    let oval = wall_net(&[(1.0, 2.0 / 3.0, 0.0), (1.0, 2.0 / 3.0, 2.0)]);
    let BSurface::RationalSpline { u_knots, v_knots, homogeneous } = &oval else { panic!("{oval:?}") };
    let exchanged = BSurface::RationalSpline {
        u_knots: v_knots.clone(),
        v_knots: u_knots.clone(),
        homogeneous: (0..2).map(|j| homogeneous.iter().map(|c| c[j]).collect()).collect(),
    };
    let bulge = 4.0 / 3.0;
    let barrel = wall_net(&[(1.0, 1.0, 0.0), (bulge, bulge, 1.0), (1.0, 1.0, 2.0)]);
    let cylinder = BSurface::Cylinder { frame: frame.clone(), radius: 3.0 };
    let ball = BSurface::Sphere { frame, radius: 5.0 };
    let (low, middle) = ([0.0, 2.0], [-3.0, 3.0]);
    for (what, wall, out, radii, z, volume) in [
        ("the issue's spline", &round, true, [3.0, 3.0], low, 18.0 * PI),
        ("a cylinder", &cylinder, true, [3.0, 3.0], low, 18.0 * PI),
        ("an elliptic spline", &oval, true, [3.0, 2.0], low, 12.0 * PI),
        ("an elliptic spline closed around v", &exchanged, false, [3.0, 2.0], low, 12.0 * PI),
        ("a barrel", &barrel, true, [3.0, 3.0], low, 334.0 * PI / 15.0),
        ("a ball's zone", &ball, true, [4.0, 4.0], middle, 132.0 * PI),
    ] {
        // The right way round first, then both rims about +z, then both about -z.
        for runs in [[true, false], [true, true], [false, false]] {
            let read = read_solids(&walled(wall, out, radii, z, runs));
            assert!(read.failures.is_empty(), "{what} {runs:?}: {:?}", read.failures);
            let [s] = read.solids.as_slice() else { panic!("{what} {runs:?}: {} solids", read.solids.len()) };
            assert!(!s.sheet, "{what} {runs:?}: {:?}", s.notes);
            solidcore_ops::record_check::validate(&s.brep).unwrap();
            solidcore_ops::record_check::agreement(&s.brep).unwrap();
            // The two rims and one seam between their vertices.
            assert_eq!(counts(&s.brep), [2, 1, 3, 3, 2], "{what} {runs:?}");
            let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
            assert!(body.is_manifold_solid().unwrap(), "{what} {runs:?}");
            let got = body.mass_properties(1e-6).unwrap().volume;
            assert!((got - volume).abs() < 1e-5 * volume, "{what} {runs:?}: volume {got}, {volume} expected");
        }
    }
}

/// A cylinder (r 5, h 10) with a hemispherical dome on top (#17151), its sphere's axis along -y
/// or along +z. Along -y the dome's rim, the top circle, is a meridian of the sphere through both
/// its poles: one edge passing through both, split at each so that the loop runs along each pole
/// at a vertex. Split at the first pole alone, the rest of the rim crossed the second inside an
/// edge, and the dome came in turned over, the solid closed with the wrong volume.
#[test]
fn a_dome_whose_rim_runs_through_both_poles_of_its_sphere() {
    let (r, h) = (5.0, 10.0);
    // pi r^2 h for the cylinder, 2/3 pi r^3 for the dome; its area 2 pi r h + pi r^2 + 2 pi r^2.
    let volume = PI * r * r * h + 2.0 / 3.0 * PI * r * r * r;
    let area = 2.0 * PI * r * h + 3.0 * PI * r * r;
    for axis in [[0.0, -1.0, 0.0], [0.0, 0.0, 1.0]] {
        let mut w = W::default();
        let (vb, vt) = (w.vertex([r, 0.0, 0.0]), w.vertex([r, 0.0, h]));
        let kb = w.circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
        let kt = w.circle([0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
        let bottom = w.add(format!("EDGE_CURVE('',#{vb},#{vb},#{kb},.T.)"));
        let top = w.add(format!("EDGE_CURVE('',#{vt},#{vt},#{kt},.T.)"));
        let side = w.line_edge((vb, [r, 0.0, 0.0]), (vt, [r, 0.0, h]), true, 1.0);
        let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let cyl = w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(r)));
        let uses = [w.oe(bottom, true), w.oe(side, true), w.oe(top, false), w.oe(side, false)];
        let bx = w.bound(&uses, true, true);
        let wall = w.face(&[bx], cyl, true);
        let plane = w.plane([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
        let x = w.oe(bottom, false);
        let bx = w.bound(&[x], true, true);
        let base = w.face(&[bx], plane, true);
        let a = w.axis([0.0, 0.0, h], axis, [1.0, 0.0, 0.0]);
        let sphere = w.add(format!("SPHERICAL_SURFACE('',#{a},{})", real(r)));
        let x = w.oe(top, true);
        let bx = w.bound(&[x], true, true);
        let dome = w.face(&[bx], sphere, true);
        let shell = closed_shell(&mut w, &[wall, base, dome]);
        let solid = w.add(format!("MANIFOLD_SOLID_BREP('cylinder',#{shell})"));
        let s = one_solid(&w.file(&[solid]));
        assert!(!s.notes.iter().any(|n| n.contains("turned over")), "axis {axis:?}: {:?}", s.notes);
        if axis[2] == 0.0 {
            assert!(s.notes.iter().any(|n| n.contains("2 edges split where they pass through a face's pole")), "{:?}", s.notes);
        }
        faces_away(&s.brep, 0, |_| [0.0, 0.0, 0.75 * h]);
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
        assert!(body.is_manifold_solid().unwrap());
        let mass = body.mass_properties(1e-6).unwrap();
        assert!((mass.volume - volume).abs() < 1e-3, "axis {axis:?}: {mass:?}, {volume} expected");
        assert!((mass.area - area).abs() < 1e-3, "axis {axis:?}: {mass:?}, {area} expected");
    }
}

/// A ball whose centre is on an edge of a block, less the block's part of it (#31934): what is
/// left once a wedge of angle `w` about one of the ball's diameters is taken out, (1 - w/2π) of
/// the ball, closed by the wedge's two half disks. On the block's bottom and top edges one pole
/// of the sphere is a vertex of the face's bound and the other lies inside the face, at the end
/// of the sphere's seam, which the loop runs along out and back. The way round the axis past the
/// pole on the bound was rounding, and the face, taken for the outside of a patch with no seam,
/// was turned to another axis with the seam it had still in its loop: refused here, and with
/// trims made for it read as the block's part of the sphere, a dent.
#[test]
fn a_ball_less_a_wedge_through_its_spheres_poles_keeps_its_part() {
    let cross = |a: V, b: V| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let (r, quarter) = (2.0, 0.5 * PI);
    let (x, y, z): (V, V, V) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    // The diameter, the wedge's first side, its angle, and the pole inside the face.
    for (name, e, first, angle, inside) in [
        ("bottom edge", x, y, quarter, Some(neg(z))),
        ("top edge", x, neg(z), quarter, Some(z)),
        ("flat", x, neg(z), PI, None),
        ("inner upright edge", z, x, 3.0 * quarter, None),
    ] {
        for (c, split) in [([0.0; 3], true), ([10.0, 3.0, 17.0], true), ([10.0, 3.0, 17.0], false)] {
            let at = |d: V| -> V { std::array::from_fn(|i| c[i] + r * d[i]) };
            let up = cross(e, first);
            let turned = |t: f64| -> V { std::array::from_fn(|i| det::cos(t) * first[i] + det::sin(t) * up[i]) };
            let second = turned(angle);
            let mut w = W::default();
            let (from, to) = (w.vertex(at(neg(e))), w.vertex(at(e)));
            let diameter = w.line_edge((from, at(neg(e))), (to, at(e)), true, r);
            // The half circle from -e through `d` to e, with `split` in two edges where `d` is a pole.
            let arc = |w: &mut W, d: V| -> Vec<u64> {
                let k = w.circle(c, cross(neg(e), d), neg(e), r);
                if split && d[2].abs() > 0.999 {
                    let v = w.vertex(at(d));
                    vec![w.add(format!("EDGE_CURVE('',#{from},#{v},#{k},.T.)")), w.add(format!("EDGE_CURVE('',#{v},#{to},#{k},.T.)"))]
                } else {
                    vec![w.add(format!("EDGE_CURVE('',#{from},#{to},#{k},.T.)"))]
                }
            };
            let (a, b) = (arc(&mut w, first), arc(&mut w, second));
            let run = |w: &mut W, edges: &[u64], forward: bool| -> Vec<u64> {
                if forward { edges.iter().map(|e| w.oe(*e, true)).collect() } else { edges.iter().rev().map(|e| w.oe(*e, false)).collect() }
            };
            let mut uses = run(&mut w, &a, true);
            if let Some(pole) = inside {
                let k = w.circle(c, cross(e, pole), e, r);
                let v = w.vertex(at(pole));
                let seam = w.add(format!("EDGE_CURVE('',#{to},#{v},#{k},.T.)"));
                uses.extend([w.oe(seam, true), w.oe(seam, false)]);
            }
            uses.extend(run(&mut w, &b, false));
            let bx = w.bound(&uses, true, true);
            let frame = w.axis(c, z, x);
            let sphere = w.add(format!("SPHERICAL_SURFACE('',#{frame},{})", real(r)));
            let ball = w.face(&[bx], sphere, true);
            let mut uses = run(&mut w, &a, false);
            uses.push(w.oe(diameter, true));
            let bx = w.bound(&uses, true, true);
            let plane = w.plane(c, up, e);
            let side_a = w.face(&[bx], plane, true);
            let mut uses = run(&mut w, &b, true);
            uses.push(w.oe(diameter, false));
            let bx = w.bound(&uses, true, true);
            let plane = w.plane(c, cross(second, e), e);
            let side_b = w.face(&[bx], plane, true);
            let shell = closed_shell(&mut w, &[ball, side_a, side_b]);
            let solid = w.add(format!("MANIFOLD_SOLID_BREP('{name}',#{shell})"));
            let read = read_solids_with(&w.file(&[solid]), &FoldedTrims);
            assert!(read.failures.is_empty(), "{name} at {c:?}: {:?}", read.failures);
            let [s] = read.solids.as_slice() else { panic!("{name} at {c:?}: {} solids", read.solids.len()) };
            let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
            assert!(body.is_manifold_solid().unwrap(), "{name}");
            let mass = body.mass_properties(1e-9).unwrap();
            let share = 1.0 - angle / (2.0 * PI);
            let (volume, area) = (share * 4.0 / 3.0 * PI * r * r * r, share * 4.0 * PI * r * r + PI * r * r);
            assert!((mass.volume - volume).abs() < 1e-6 * volume, "{name} at {c:?}: {mass:?}, {volume} expected");
            assert!((mass.area - area).abs() < 1e-6 * area, "{name} at {c:?}: {mass:?}, {area} expected");
        }
    }
}

/// A ball octant of radius 5: one spherical triangle (a quarter of the equator and two meridians
/// meeting at a vertex on the north pole) and three planar quarter disks, the sphere's frame
/// turned 15° from the first meridian, so the triangle's u range on the sphere's form does not
/// start on a quarter line. The pole vertex is moved `hair` off the pole, away from the triangle
/// (at 2 rad from the first meridian), well inside its tolerance, as a file's rounding leaves it.
/// At a pole every u is the same point: the vertex's foot on the sphere there is at the u of the
/// direction it is off the pole, outside the triangle's u range, where the face cannot classify
/// it. Its trims end on the triangle, at the two corners of its range on the pole side. The full
/// check refused the body as read (Face test 12, "Every Face->Vertex must classify back to the
/// face") for any hair from 1e-11 up; the vertex's point on the face is now its edge use's own
/// trim end.
#[test]
fn a_vertex_a_hair_off_its_spheres_pole_classifies_on_its_face() {
    let r = 5.0_f64;
    let cross = |a: V, b: V| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let (c, z, u0) = ([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let u1 = cross(z, u0);
    let at = |d: V| [c[0] + r * d[0], c[1] + r * d[1], c[2] + r * d[2]];
    let (e0, e1, pole) = (at(u0), at(u1), at(z));
    let skew = 15.0_f64.to_radians();
    let xs: V = std::array::from_fn(|i| u0[i] * det::cos(skew) - u1[i] * det::sin(skew));
    let mut w = W::default();
    let (vc, v0, v1, vp) = (w.vertex(c), w.vertex(e0), w.vertex(e1), w.vertex(pole));
    let l0 = w.line_edge((vc, c), (v0, e0), true, r);
    let l1 = w.line_edge((vc, c), (v1, e1), true, r);
    let lz = w.line_edge((vc, c), (vp, pole), true, r);
    let eq = w.circle(c, z, u0, r);
    let a = w.add(format!("EDGE_CURVE('',#{v0},#{v1},#{eq},.T.)"));
    let m0c = w.circle(c, cross(u0, z), u0, r);
    let m0 = w.add(format!("EDGE_CURVE('',#{v0},#{vp},#{m0c},.T.)"));
    let m1c = w.circle(c, cross(u1, z), u1, r);
    let m1 = w.add(format!("EDGE_CURVE('',#{v1},#{vp},#{m1c},.T.)"));
    let sa = w.axis(c, z, xs);
    let sphere = w.add(format!("SPHERICAL_SURFACE('',#{sa},{})", real(r)));
    let uses = [w.oe(a, true), w.oe(m1, true), w.oe(m0, false)];
    let bx = w.bound(&uses, true, true);
    let triangle = w.face(&[bx], sphere, true);
    let p = w.plane(c, neg(z), u0);
    let uses = [w.oe(l1, true), w.oe(a, false), w.oe(l0, false)];
    let bx = w.bound(&uses, true, true);
    let base = w.face(&[bx], p, true);
    let p = w.plane(c, neg(u1), u0);
    let uses = [w.oe(l0, true), w.oe(m0, true), w.oe(lz, false)];
    let bx = w.bound(&uses, true, true);
    let side0 = w.face(&[bx], p, true);
    let p = w.plane(c, neg(u0), u1);
    let uses = [w.oe(lz, true), w.oe(m1, false), w.oe(l1, false)];
    let bx = w.bound(&uses, true, true);
    let side1 = w.face(&[bx], p, true);
    let shell = closed_shell(&mut w, &[triangle, base, side0, side1]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('octant',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    assert_eq!(counts(&s.brep), [2, 1, 4, 6, 4]);
    let at_pole = s.brep.vertices.iter().position(|v| len3(sub3(v.point, pole)) < 1e-9).unwrap();
    let away: V = std::array::from_fn(|i| det::cos(2.0) * u0[i] + det::sin(2.0) * u1[i]);
    for hair in [1e-11, 1e-9, 1e-8] {
        let mut rec = s.brep.clone();
        rec.vertices[at_pole].point = std::array::from_fn(|i| pole[i] + hair * away[i]);
        let (body, _) = solidcore_ops::body::Body::from_record(&rec, true).unwrap();
        let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "hair {hair:e}: {}", report.text);
    }
    // Moved past its tolerance (from 1.5 times it up), the vertex is off its edges' ends: the
    // pointer check refuses the body (Brep test 61, the edges' geometry) before the face tests
    // run, and the trim end is not taken for the vertex, which is not within its tolerance there.
    for times in [1.5, 1000.0] {
        let far = times * s.brep.vertices[at_pole].tolerance;
        let mut rec = s.brep.clone();
        rec.vertices[at_pole].point = std::array::from_fn(|i| pole[i] + far * away[i]);
        let (body, _) = solidcore_ops::body::Body::from_record(&rec, true).unwrap();
        let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(!report.is_valid() && report.text.lines().any(|l| l.contains("SmBrep::Test #61")), "{far:e} off the pole: {}", report.text);
    }
}

/// Build the reported ball, cut and affine scale, and check both sides of its STEP round trip.
fn scaled_cut_ball_round_trip(case: &str, radius: f64, corner: V, size: V, map: [[f64; 4]; 4], fraction: f64) {
    use solidcore_ops::boolean::{BooleanOp, boolean};
    use solidcore_ops::{Body, make_box, make_sphere};

    let sphere = make_sphere([0.0; 3], radius).unwrap_or_else(|e| panic!("{case}: sphere: {e:?}"));
    let cutter = make_box(corner, size).unwrap_or_else(|e| panic!("{case}: cutter: {e:?}"));
    let cut =
        boolean(sphere, cutter, BooleanOp::Subtract).unwrap_or_else(|e| panic!("{case}: cut: {e:?}")).unwrap_or_else(|| panic!("{case}: empty cut"));
    cut.transform(&map).unwrap_or_else(|e| panic!("{case}: scale: {e:?}"));
    let expected = fraction * (4.0 / 3.0) * PI * radius * radius * radius * 1.05;
    let mass = cut.mass_properties(1e-9).unwrap_or_else(|e| panic!("{case}: source mass: {e:?}"));
    assert!((mass.volume - expected).abs() < 1e-7 * expected, "{case}: source {mass:?}; expected {expected}");
    let (record, _) = cut.to_record().unwrap_or_else(|e| panic!("{case}: record: {e:?}"));
    let export = crate::write::product::ExportBody {
        name: case.into(),
        record: &record,
        color: None,
        faces: Vec::new(),
        layer: String::new(),
        material: None,
    };
    let text =
        crate::write::product::bodies(vec![export], &crate::write::product::Header::default()).unwrap_or_else(|e| panic!("{case}: export: {e:?}"));
    let exchange = p21::parse(&text).unwrap_or_else(|e| panic!("{case}: parse: {e:?}"));
    let read = read_solids_with(&exchange, &KernelTrims);
    assert!(read.failures.is_empty(), "{case}: {:?}", read.failures);
    assert_eq!(read.solids.len(), 1, "{case}");
    let solid = &read.solids[0];
    assert!(!solid.sheet, "{case}: {:?}", solid.notes);
    let (body, _) = Body::from_record(&solid.brep, true).unwrap_or_else(|e| panic!("{case}: imported body: {e:?}"));
    assert!(body.is_manifold_solid().unwrap_or_else(|e| panic!("{case}: manifold: {e:?}")), "{case}: {:?}", solid.notes);
    let mass = body.mass_properties(1e-9).unwrap_or_else(|e| panic!("{case}: imported mass: {e:?}"));
    assert!((mass.volume - expected).abs() < 1e-7 * expected, "{case}: imported {mass:?}; expected {expected}; {:?}", solid.notes);
    let check = body.check(solidcore_ops::check::CheckLevel::All).unwrap_or_else(|e| panic!("{case}: check: {e:?}"));
    assert!(check.is_valid(), "{case}: {check:?}; {:?}", solid.notes);
}

/// #42952: the box [-2R,0]^3 removes exactly one octant. Scaling Y by 1.05 leaves
/// (7/8)(4πR³/3)(1.05) = 28,042.5687 mm³ at R = 19.387. Reflection and a quarter turn
/// preserve that volume. R = 10 and R = 20 are the report's working neighbours.
#[test]
fn scaled_balls_with_an_octant_removed_keep_their_step_volume() {
    for radius in [19.387, 10.0, 20.0] {
        for (orientation, map) in [
            ("original", [[1.0, 0.0, 0.0, 0.0], [0.0, 1.05, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]),
            ("mirror", [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.05, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]),
            ("turned", [[0.0, 0.0, -1.0, 0.0], [0.0, 1.05, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]]),
        ] {
            let case = format!("octant R={radius} {orientation}");
            scaled_cut_ball_round_trip(&case, radius, [-2.0 * radius; 3], [2.0 * radius; 3], map, 7.0 / 8.0);
        }
    }
}

/// The report gives no dimensions for its non-polar wide slices. This chosen analogue cuts
/// x<0,z<0 for every y, retaining 3/4 of the ball, or πR³(1.05) = 24,036.4874 mm³.
/// Its cut passes through the Y diameter, across the spline's Z pole rather than both poles.
/// The neighbouring half ball has volume (2/3)πR³(1.05) and must keep reading as before.
#[test]
fn scaled_wide_ball_slices_across_the_surface_pole_keep_their_step_volume() {
    let radius = 19.387;
    for (name, size, fraction) in [
        ("wide", [2.0 * radius, 4.0 * radius, 2.0 * radius], 0.75),
        ("half", [2.0 * radius, 4.0 * radius, 4.0 * radius], 0.5),
        ("polar", [2.0 * radius, 2.0 * radius, 4.0 * radius], 0.75),
    ] {
        for sign in [1.0, -1.0] {
            let map = [[sign, 0.0, 0.0, 0.0], [0.0, 1.05, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
            let case = format!("slice {name} X={sign}");
            scaled_cut_ball_round_trip(&case, radius, [-2.0 * radius; 3], size, map, fraction);
        }
    }
}

/// A rod along x capped at its far end by a half sphere whose sphere has another axis (#19570).
/// With the sphere's axis z and its reference direction x, the cap is centred on the sphere's
/// seam and its rim runs through both poles. The cap must read with the file's sense, so the
/// solid has the volume of the rod plus the half sphere, whichever axis the sphere has.
#[test]
fn a_half_sphere_cap_centred_on_its_spheres_seam_keeps_its_sense() {
    let (r, h) = (1.0, 25.0);
    let volume = PI * r * r * h + 2.0 / 3.0 * PI * r * r * r;
    let area = 2.0 * PI * r * h + 3.0 * PI * r * r;
    let x = [1.0, 0.0, 0.0];
    for (axis, reference) in [([0.0, 0.0, 1.0], x), ([0.0, 1.0, 0.0], x), ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]), (x, [0.0, 0.0, 1.0])] {
        let mut w = W::default();
        let (vb, vt) = (w.vertex([0.0, 0.0, r]), w.vertex([h, 0.0, r]));
        let kb = w.circle([0.0; 3], x, [0.0, 0.0, 1.0], r);
        let kt = w.circle([h, 0.0, 0.0], x, [0.0, 0.0, 1.0], r);
        let bottom = w.add(format!("EDGE_CURVE('',#{vb},#{vb},#{kb},.T.)"));
        let top = w.add(format!("EDGE_CURVE('',#{vt},#{vt},#{kt},.T.)"));
        let side = w.line_edge((vb, [0.0, 0.0, r]), (vt, [h, 0.0, r]), true, 1.0);
        let a = w.axis([0.0; 3], x, [0.0, 0.0, 1.0]);
        let cyl = w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(r)));
        let uses = [w.oe(bottom, true), w.oe(side, true), w.oe(top, false), w.oe(side, false)];
        let bx = w.bound(&uses, true, true);
        let wall = w.face(&[bx], cyl, true);
        let plane = w.plane([0.0; 3], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let o = w.oe(bottom, false);
        let bx = w.bound(&[o], true, true);
        let base = w.face(&[bx], plane, true);
        let a = w.axis([h, 0.0, 0.0], axis, reference);
        let sphere = w.add(format!("SPHERICAL_SURFACE('',#{a},{})", real(r)));
        let o = w.oe(top, true);
        let bx = w.bound(&[o], true, true);
        let cap = w.face(&[bx], sphere, true);
        let shell = closed_shell(&mut w, &[wall, base, cap]);
        let solid = w.add(format!("MANIFOLD_SOLID_BREP('rod',#{shell})"));
        let s = one_solid(&w.file(&[solid]));
        assert!(!s.notes.iter().any(|n| n.contains("turned over")), "axis {axis:?} ref {reference:?}: {:?}", s.notes);
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
        assert!(body.is_manifold_solid().unwrap());
        let mass = body.mass_properties(1e-6).unwrap();
        assert!((mass.volume - volume).abs() < 1e-3, "axis {axis:?} ref {reference:?}: {mass:?}, {volume} expected");
        assert!((mass.area - area).abs() < 1e-3, "axis {axis:?} ref {reference:?}: {mass:?}, {area} expected");
    }
}

/// What a file of [`vase`] gets wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VaseFault {
    None,
    /// The curved face's bound, its orientation the other way.
    Loop,
    /// The curved face's `same_sense`.
    Sense,
    /// The bound of the flat at angle 0, its orientation the other way.
    Flat,
    /// Every face's bound, its orientation the other way.
    Loops,
}

/// The faces of half a vase: the cubic Bézier (0, −10), (10, −10), (10, 10), (0, 10) in (radius,
/// height), which touches the z axis at both ends, turned by `width` radians from angle 0, and
/// the two flats between it and the axis. Its volume is ½ width ∫ r² dz = 2700 / 7 · width.
fn vase(w: &mut W, width: f64, fault: VaseFault) -> Vec<u64> {
    vase_on(w, width, fault, Flats::Planes)
}

/// What the two flats of a [`vase`] are written on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Flats {
    Planes,
    /// The flat 10 x 20 patch of each, a spline of degree 1 both ways.
    Splines,
}

fn vase_on(w: &mut W, width: f64, fault: VaseFault, flats: Flats) -> Vec<u64> {
    let (z, x) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let (low, high) = ([0.0, 0.0, -10.0], [0.0, 0.0, 10.0]);
    let (vl, vh) = (w.vertex(low), w.vertex(high));
    let profile = |w: &mut W, angle: f64| {
        let (sin, cos) = det::sin_cos(angle);
        let points: Vec<u64> = [(0.0, -10.0), (10.0, -10.0), (10.0, 10.0), (0.0, 10.0)].iter().map(|&(r, h)| w.pt([r * cos, r * sin, h])).collect();
        w.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.)", list(&points)))
    };
    let first = profile(w, 0.0);
    let last = profile(w, width);
    let first_edge = w.add(format!("EDGE_CURVE('',#{vl},#{vh},#{first},.T.)"));
    let last_edge = w.add(format!("EDGE_CURVE('',#{vl},#{vh},#{last},.T.)"));
    let axis_edge = w.line_edge((vl, low), (vh, high), true, 1.0);
    // The revolution's natural normal, about +z with the profile running up, points outward.
    let (o, d) = (w.pt([0.0; 3]), w.dir(z));
    let about = w.add(format!("AXIS1_PLACEMENT('',#{o},#{d})"));
    let surface = w.add(format!("SURFACE_OF_REVOLUTION('',#{first},#{about})"));
    let uses = [w.oe(last_edge, true), w.oe(first_edge, false)];
    let bound = w.bound(&uses, true, !matches!(fault, VaseFault::Loop | VaseFault::Loops));
    let curved = w.face(&[bound], surface, fault != VaseFault::Sense);
    let (sin, cos) = det::sin_cos(width);
    let flat = |w: &mut W, normal: V, x: V, uses: [(u64, bool); 2], right: bool| {
        let on = if flats == Flats::Planes {
            w.plane([0.0; 3], normal, x)
        } else {
            // Out along `x` and along the axis the way that makes its natural normal `normal`.
            let up = (normal[0] * x[1] - normal[1] * x[0]).signum() * 10.0;
            let net = [(0.0, -up), (0.0, up), (10.0, -up), (10.0, up)].map(|(out, z)| w.pt([x[0] * out, x[1] * out, z]));
            w.add(format!(
                "B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#{},#{}),(#{},#{})),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,10.),(0.,20.),.UNSPECIFIED.)",
                net[0], net[1], net[2], net[3]
            ))
        };
        let uses = uses.map(|(e, way)| w.oe(e, way));
        let bound = w.bound(&uses, true, right);
        w.face(&[bound], on, true)
    };
    let start = flat(w, [0.0, -1.0, 0.0], x, [(first_edge, true), (axis_edge, false)], !matches!(fault, VaseFault::Flat | VaseFault::Loops));
    let end = flat(w, [-sin, cos, 0.0], [cos, sin, 0.0], [(axis_edge, true), (last_edge, false)], fault != VaseFault::Loops);
    vec![curved, start, end]
}

/// [`vase`] as a solid of its own, read: its volume, SMLib's check and the reader's notes.
fn vase_read(width: f64, fault: VaseFault) -> (f64, bool, Vec<String>) {
    vase_read_on(width, fault, Flats::Planes)
}

fn vase_read_on(width: f64, fault: VaseFault, flats: Flats) -> (f64, bool, Vec<String>) {
    let mut w = W::default();
    let faces = vase_on(&mut w, width, fault, flats);
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('vase',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    let (volume, report) = volume_and_check(&s);
    (volume, report.is_valid(), s.notes)
}

/// #33963: a spline that touches the axis at both ends, turned by more than half a turn, was read
/// as the rest of the turn (4.7 rad as 1.58 rad, 610.66 mm³ for 1812.86), the curved face's loop
/// closed the nearest way round past each pole and the face then turned over. The flats beside
/// the face settle that its loop is right, so it is as wide as the loop says. Half a turn, just
/// under it and just over it read the same way, with nothing turned over.
#[test]
fn a_spline_between_two_poles_turned_past_half_a_turn_keeps_its_width() {
    for width in [0.2, 1.2, 3.0, PI - 1e-3, PI, PI + 1e-3, 3.2, 4.7, 6.2] {
        let (volume, valid, notes) = vase_read(width, VaseFault::None);
        let expected = 2700.0 / 7.0 * width;
        assert!((volume - expected).abs() < 1e-8 * expected, "{width}: {volume}, {expected} expected");
        assert!(valid, "{width}");
        assert!(!notes.iter().any(|n| n.contains("turned")), "{width}: {notes:?}");
    }
}

/// The narrow half vase whose curved face has its loop, or its `same_sense`, written the wrong way
/// round is still repaired. The first runs the shared edges the way the flats do, which no closed
/// shell does; the second has its normal towards the axis although the flats lie between it and
/// the axis. Either face alone looks like the wide one of a right file.
#[test]
fn a_narrow_face_between_two_poles_written_the_wrong_way_round_is_still_turned_over() {
    for width in [0.2, 1.2, 3.0] {
        for fault in [VaseFault::Loop, VaseFault::Sense] {
            let (volume, valid, notes) = vase_read(width, fault);
            let expected = 2700.0 / 7.0 * width;
            assert!((volume - expected).abs() < 1e-8 * expected, "{width}, {fault:?}: {volume}, {expected} expected");
            assert!(valid, "{width}, {fault:?}");
            assert!(notes.iter().any(|n| n.contains("1 faces turned over")), "{width}, {fault:?}: {notes:?}");
        }
    }
}

/// #42823: the flats beside the face written as splines, as a scale with a factor for each axis
/// makes them. They settle its side as planes do: the wide face keeps its width, and a narrow one
/// written the wrong way round is still turned over.
#[test]
fn flats_written_as_splines_settle_a_face_between_two_poles() {
    for width in [0.2, 3.0, PI - 1e-3, PI, PI + 1e-3, 3.2, 4.7, 6.2] {
        let (volume, valid, notes) = vase_read_on(width, VaseFault::None, Flats::Splines);
        let expected = 2700.0 / 7.0 * width;
        assert!((volume - expected).abs() < 1e-8 * expected, "{width}: {volume}, {expected} expected");
        assert!(valid, "{width}");
        assert!(!notes.iter().any(|n| n.contains("turned")), "{width}: {notes:?}");
    }
    for fault in [VaseFault::Loop, VaseFault::Sense] {
        let (volume, valid, notes) = vase_read_on(1.2, fault, Flats::Splines);
        let expected = 2700.0 / 7.0 * 1.2;
        assert!((volume - expected).abs() < 1e-8 * expected && valid, "{fault:?}: {volume}, {expected} expected");
        assert!(notes.iter().any(|n| n.contains("1 faces turned over")), "{fault:?}: {notes:?}");
    }
}

/// In a file with every loop the wrong way round the faces agree with each other, so their
/// directions alone would settle the curved face as the rest of the turn. The flats' own loops
/// run clockwise, so they settle nothing: all three faces are turned over, the curved one too.
#[test]
fn flats_whose_own_loops_are_wrong_settle_no_face_between_two_poles() {
    let mut w = W::default();
    let faces = vase(&mut w, 1.2, VaseFault::Loops);
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('vase',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    assert!(s.notes.iter().any(|n| n.contains("3 faces turned over")), "{:?}", s.notes);
}

/// Where the flats beside the face disagree (one has its own loop the wrong way round) nothing
/// settles the face's side, and it is read the nearest way round, as a face with no neighbour is.
#[test]
fn a_face_between_two_poles_whose_neighbours_disagree_is_read_the_nearest_way_round() {
    let (narrow, valid, _) = vase_read(1.2, VaseFault::Flat);
    assert!((narrow - 2700.0 / 7.0 * 1.2).abs() < 1e-5 && valid, "{narrow}");
    let (wide, ..) = vase_read(4.7, VaseFault::Flat);
    assert!((wide.abs() - 2700.0 / 7.0 * (TAU - 4.7)).abs() < 1e-5, "{wide}");
}

/// The cavity of a block is a shell of its own, which a file may write facing either way (#3730),
/// with an `ORIENTED_CLOSED_SHELL` of either orientation: a half vase wider than half a turn is
/// as wide as a cavity as it is as a body.
#[test]
fn a_cavity_between_two_poles_turned_past_half_a_turn_keeps_its_width() {
    for width in [1.2, 4.7] {
        for orientation in [true, false] {
            let mut w = W::default();
            let block = box_faces(&mut w, [-20.0; 3], [20.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
            let outer = closed_shell(&mut w, &block);
            let faces = vase(&mut w, width, VaseFault::None);
            let inner = closed_shell(&mut w, &faces);
            let void = w.add(format!("ORIENTED_CLOSED_SHELL('',*,#{inner},{})", b(orientation)));
            let solid = w.add(format!("BREP_WITH_VOIDS('',#{outer},(#{void}))"));
            let (volume, report) = volume_and_check(&one_solid(&w.file(&[solid])));
            let expected = 64000.0 - 2700.0 / 7.0 * width;
            assert!((volume - expected).abs() < 1e-5, "{width}, {orientation}: {volume}, {expected} expected");
            assert!(report.is_valid(), "{width}, {orientation}: {report}");
        }
    }
}

/// A whole vase whose curved side is two faces, 4.7 rad and the rest of the turn: each is the
/// other's neighbour on both its edges, and settles it.
#[test]
fn two_faces_between_the_same_poles_that_share_a_turn_keep_their_widths() {
    let mut w = W::default();
    let (low, high) = (w.vertex([0.0, 0.0, -10.0]), w.vertex([0.0, 0.0, 10.0]));
    let mut curves = Vec::new();
    for angle in [0.0, 4.7] {
        let (sin, cos) = det::sin_cos(angle);
        let points: Vec<u64> = [(0.0, -10.0), (10.0, -10.0), (10.0, 10.0), (0.0, 10.0)].iter().map(|&(r, h)| w.pt([r * cos, r * sin, h])).collect();
        curves.push(w.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.)", list(&points))));
    }
    let edges: Vec<u64> = curves.iter().map(|c| w.add(format!("EDGE_CURVE('',#{low},#{high},#{c},.T.)"))).collect();
    let (o, d) = (w.pt([0.0; 3]), w.dir([0.0, 0.0, 1.0]));
    let about = w.add(format!("AXIS1_PLACEMENT('',#{o},#{d})"));
    let surface = w.add(format!("SURFACE_OF_REVOLUTION('',#{},#{about})", curves[0]));
    let faces: Vec<u64> = [(edges[1], edges[0]), (edges[0], edges[1])]
        .iter()
        .map(|&(up, down)| {
            let uses = [w.oe(up, true), w.oe(down, false)];
            let bound = w.bound(&uses, true, true);
            w.face(&[bound], surface, true)
        })
        .collect();
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('vase',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    let (volume, report) = volume_and_check(&s);
    let expected = 2700.0 / 7.0 * TAU;
    assert!((volume - expected).abs() < 1e-5, "{volume}, {expected} expected");
    assert!(report.is_valid(), "{report}");
    assert!(!s.notes.iter().any(|n| n.contains("turned")), "{:?}", s.notes);
}

/// An edge from vertex `va` counterclockwise about +z to vertex `vb` on the circle of radius `r`
/// round the z axis at height `z`.
fn arc_about_z(w: &mut W, (va, vb): (u64, u64), r: f64, z: f64) -> u64 {
    let k = w.circle([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
    w.add(format!("EDGE_CURVE('',#{va},#{vb},#{k},.T.)"))
}

/// A countersink's cone between a full circle at its rim and a loop that comes up to within
/// 0.05 mm of it below its only vertex and drops 0.5 mm elsewhere (a chamfer's edge broken across
/// it), in a file of 0.1 mm uncertainty. The seam from the rim's vertex straight down to the loop
/// would be 0.07 mm long, shorter than its own tolerance (an edge smaller than its tube): the face
/// was left out of the part with "a seam of no length". The seam goes where the band is wider.
#[test]
fn a_band_narrower_than_its_tolerance_at_a_vertex_gets_its_seam_where_it_is_wider() {
    for same_sense in [false, true] {
        let mut w = W::default();
        // A 45 degree cone opening up +z, radius 1 at z = 0: radius 1 + z at height z.
        let r = |z: f64| 1.0 + z;
        let at = |z: f64, angle: f64| [r(z) * det::cos(angle), r(z) * det::sin(angle), z];
        let (lo, hi, rim) = (0.5, 0.95, 1.0);
        let t = PI / 3.0;
        let v_rim = w.vertex(at(rim, 0.0));
        let rim_edge = arc_about_z(&mut w, (v_rim, v_rim), r(rim), rim);
        // The loop below: high from -60 to 60 degrees, low the rest of the way round.
        let (p_hi0, p_hi1, p_lo1, p_lo0) = (at(hi, -t), at(hi, t), at(lo, t), at(lo, -t));
        let (h0, h1, l1, l0) = (w.vertex(p_hi0), w.vertex(p_hi1), w.vertex(p_lo1), w.vertex(p_lo0));
        let high = arc_about_z(&mut w, (h0, h1), r(hi), hi);
        let down = w.line_edge((h1, p_hi1), (l1, p_lo1), true, len3(sub3(p_lo1, p_hi1)));
        let low = arc_about_z(&mut w, (l1, l0), r(lo), lo);
        let up = w.line_edge((l0, p_lo0), (h0, p_hi0), true, len3(sub3(p_hi0, p_lo0)));
        let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let cone = w.add(format!("CONICAL_SURFACE('',#{a},1.,{})", real(PI / 4.0)));
        // The face on the material's side of the cone: towards the axis for a countersink.
        let below: Vec<u64> = [(high, true), (down, true), (low, true), (up, true)].iter().map(|&(e, o)| w.oe(e, o == same_sense)).collect();
        let below = if same_sense { below } else { below.into_iter().rev().collect() };
        let ob = w.bound(&below, true, true);
        let o = w.oe(rim_edge, !same_sense);
        let rb = w.bound(&[o], false, true);
        let face = w.face(&[ob, rb], cone, same_sense);
        let open = w.add(format!("OPEN_SHELL('',(#{face}))"));
        let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('countersink',(#{open}))"));
        let s = one_solid(&w.file_with_uncertainty(&[model], 0.1));
        assert!(s.sheet);
        assert!(s.notes.iter().any(|n| n.contains("1 seam edges added")), "{:?}", s.notes);
        // Every edge is longer than its tolerance. The loop's vertices at ±60 degrees end its
        // rulings, where a seam would run along an edge: the seam goes in the middle of the low
        // stretch, at 180 degrees where the band is 0.45 mm high, the low arc and the rim split
        // there.
        for e in &s.brep.edges {
            let [a, b] = e.vertices.map(|v| s.brep.vertices[v as usize].point);
            assert!(a == b || len3(sub3(a, b)) > e.tolerance, "an edge {:?} shorter than its tolerance {}", [a, b], e.tolerance);
        }
        assert_eq!(counts(&s.brep), [1, 1, 1, 5 + 2 + 1, 5 + 2], "same_sense {same_sense}");
        let seam = s.brep.edges.iter().find(|e| {
            let [a, b] = e.vertices.map(|v| s.brep.vertices[v as usize].point);
            (a[2] - b[2]).abs() > 0.475
        });
        let [a, b] = seam.unwrap().vertices.map(|v| s.brep.vertices[v as usize].point);
        assert!(det::atan2(a[1], a[0]).abs() > 2.0 * t && det::atan2(b[1], b[0]).abs() > 2.0 * t, "seam at {a:?} {b:?}");
    }
}

/// A cylinder band between a rim on the cylinder and one the file has 0.2 um outside it (a rim
/// written to less than the file's stated 0.01 um), their vertices half a turn apart. The seam
/// from the lower vertex up its ruling ends on the upper rim where that is split, 0.2 um off the
/// cylinder, so its middle is 0.1 um off: the face was left out with "a seam off its surface".
/// A seam is as far off as its ends are, and its tolerance says so.
#[test]
fn a_seam_to_a_rim_a_little_off_its_cylinder_is_no_farther_off_than_the_rim() {
    let mut w = W::default();
    let (r, off) = (10.0, 2e-4);
    let v_low = w.vertex([r, 0.0, 0.0]);
    let low = arc_about_z(&mut w, (v_low, v_low), r, 0.0);
    let v_high = w.vertex([-(r + off), 0.0, 5.0]);
    let k = w.circle([0.0, 0.0, 5.0], [0.0, 0.0, 1.0], [-1.0, 0.0, 0.0], r + off);
    let high = w.add(format!("EDGE_CURVE('',#{v_high},#{v_high},#{k},.T.)"));
    let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let cylinder = w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(r)));
    let (x, y) = (w.oe(low, true), w.oe(high, false));
    let (bx, by) = (w.bound(&[x], true, true), w.bound(&[y], false, true));
    let face = w.face(&[bx, by], cylinder, true);
    let open = w.add(format!("OPEN_SHELL('',(#{face}))"));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('band',(#{open}))"));
    let s = one_solid(&w.file_with_uncertainty(&[model], 1e-5));
    assert!(s.notes.iter().any(|n| n.contains("1 seam edges added")), "{:?}", s.notes);
    // The seam: the one edge from the lower rim's height to the upper's (the halves of the
    // upper rim, split where the seam ends, also join two vertices), its tolerance covering
    // its gap.
    let seams: Vec<_> = s
        .brep
        .edges
        .iter()
        .filter(|e| {
            let [a, b] = e.vertices.map(|v| s.brep.vertices[v as usize].point);
            (a[2] - b[2]).abs() > 4.0
        })
        .collect();
    let [seam] = seams.as_slice() else { panic!("{} edges between the rims", seams.len()) };
    assert!(seam.tolerance >= 0.5 * off && seam.tolerance < 10.0 * off, "{}", seam.tolerance);
}

/// A spherical band (a dome with a ring of holes round a centre one) between a circle at its foot
/// and one round its top, both with their vertex at angle 0, and a hole straddling that angle
/// between them. The meridian through both vertices crosses the hole, so a seam there cut it in
/// two and the face was lost ("an edge lies 5.9 mm off the face's surface"). The seam goes where
/// no other loop of the face reaches: both rims split there.
#[test]
fn a_band_whose_vertices_line_up_across_a_hole_gets_its_seam_clear_of_it() {
    let radius = 5.0;
    let ring = |w: &mut W, z: f64| {
        let r = (radius * radius - z * z).sqrt();
        let v = w.vertex([r, 0.0, z]);
        let k = w.circle([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
        w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"))
    };
    let mut w = W::default();
    let (foot, top) = (ring(&mut w, 0.0), ring(&mut w, 4.0));
    // The hole: a window from 10 degrees west of +x to 10 east, between latitudes 20 and 40,
    // bounded by two parallels and two meridians.
    let (west, east, south, north) = (-PI / 18.0, PI / 18.0, PI / 9.0, 2.0 * PI / 9.0);
    let on = |lat: f64, lon: f64| [radius * det::cos(lat) * det::cos(lon), radius * det::cos(lat) * det::sin(lon), radius * det::sin(lat)];
    let (sw, se, ne, nw) = (w.vertex(on(south, west)), w.vertex(on(south, east)), w.vertex(on(north, east)), w.vertex(on(north, west)));
    let s_edge = arc_about_z(&mut w, (sw, se), radius * det::cos(south), radius * det::sin(south));
    let n_edge = arc_about_z(&mut w, (nw, ne), radius * det::cos(north), radius * det::sin(north));
    // A meridian with its angle the latitude.
    let meridian = |w: &mut W, lon: f64, (a, b): (u64, u64)| {
        let k = w.circle([0.0; 3], [det::sin(lon), -det::cos(lon), 0.0], [det::cos(lon), det::sin(lon), 0.0], radius);
        w.add(format!("EDGE_CURVE('',#{a},#{b},#{k},.T.)"))
    };
    let (w_edge, e_edge) = (meridian(&mut w, west, (sw, nw)), meridian(&mut w, east, (se, ne)));
    let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let sphere = w.add(format!("SPHERICAL_SURFACE('',#{a},{})", real(radius)));
    // Outward: the foot runs +u, the top -u, the hole clockwise seen from outside (north up its
    // west side, east along its north side, back south and west).
    let (f, t) = (w.oe(foot, true), w.oe(top, false));
    let hole = [(w_edge, true), (n_edge, true), (e_edge, false), (s_edge, false)].map(|(e, o)| w.oe(e, o));
    let bounds = [w.bound(&[f], true, true), w.bound(&[t], false, true), w.bound(&hole, false, true)];
    let face = w.face(&bounds, sphere, true);
    let open = w.add(format!("OPEN_SHELL('',(#{face}))"));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('dome',(#{open}))"));
    let s = one_solid(&w.file(&[model]));
    assert!(s.sheet);
    assert!(s.notes.iter().any(|n| n.contains("1 seam edges added")), "{:?}", s.notes);
    // The foot and the top split in two at the seam's angle, the hole whole: two loops, the
    // merged band and the hole.
    assert_eq!(counts(&s.brep), [1, 1, 1, 2 + 2 + 1 + 4, 2 + 2 + 4]);
    assert_eq!(s.brep.faces[0].loops.len(), 2);
    // The seam: the one edge from the foot to the top, clear of the hole's angles.
    let seam = s.brep.edges.iter().find(|e| {
        let [a, b] = e.vertices.map(|v| s.brep.vertices[v as usize].point);
        (a[2].abs() < 1e-9 && (b[2] - 4.0).abs() < 1e-9) || (b[2].abs() < 1e-9 && (a[2] - 4.0).abs() < 1e-9)
    });
    let seam = seam.unwrap_or_else(|| panic!("no seam from the foot to the top: {:?}", s.brep.vertices));
    let foot_end = seam.vertices.map(|v| s.brep.vertices[v as usize].point).into_iter().find(|p| p[2].abs() < 1e-9).unwrap();
    let angle = det::atan2(foot_end[1], foot_end[0]);
    assert!(angle.abs() > east, "the seam at {angle} rad crosses the hole");
}

/// A cylinder's wall, radius 5 from z = 0 to 10, between its two rims (each one circle with its
/// vertex at angle 0), with windows through it, read as a sheet. Each window is its corners
/// (angle in degrees, height) clockwise seen from outside, its angles unwrapped so that an arc runs
/// from the lower angle to the higher; corners at one angle are joined by a ruling, at one height
/// by an arc about the axis.
fn wall_with_windows(windows: &[&[(f64, f64)]]) -> Solid {
    let s = one_solid(&wall_file(windows));
    assert!(s.sheet);
    assert!(s.notes.iter().any(|n| n.contains("1 seam edges added")), "{:?}", s.notes);
    s
}

/// The file of [`wall_with_windows`]'s wall.
fn wall_file(windows: &[&[(f64, f64)]]) -> p21::Exchange {
    let (radius, deg) = (5.0, PI / 180.0);
    let at = |angle: f64, z: f64| [radius * det::cos(angle * deg), radius * det::sin(angle * deg), z];
    let ring = |w: &mut W, z: f64| {
        let v = w.vertex(at(0.0, z));
        let k = w.circle([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], radius);
        w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"))
    };
    let mut w = W::default();
    let (foot, top) = (ring(&mut w, 0.0), ring(&mut w, 10.0));
    // Outward: the foot runs +u, the top -u.
    let (f, t) = (w.oe(foot, true), w.oe(top, false));
    let mut bounds = vec![w.bound(&[f], true, true), w.bound(&[t], false, true)];
    for corners in windows {
        let vs: Vec<u64> = corners.iter().map(|&(a, z)| w.vertex(at(a, z))).collect();
        let mut oes = Vec::new();
        for i in 0..corners.len() {
            let j = (i + 1) % corners.len();
            let ((a0, z0), (a1, z1)) = (corners[i], corners[j]);
            let oe = if a0 == a1 {
                let e = w.line_edge((vs[i], at(a0, z0)), (vs[j], at(a1, z1)), true, (z1 - z0).abs());
                w.oe(e, true)
            } else if a0 < a1 {
                let e = arc_about_z(&mut w, (vs[i], vs[j]), radius, z0);
                w.oe(e, true)
            } else {
                let e = arc_about_z(&mut w, (vs[j], vs[i]), radius, z0);
                w.oe(e, false)
            };
            oes.push(oe);
        }
        bounds.push(w.bound(&oes, false, true));
    }
    let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let surface = w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(radius)));
    let face = w.face(&bounds, surface, true);
    let open = w.add(format!("OPEN_SHELL('',(#{face}))"));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('windows',(#{open}))"));
    w.file(&[model])
}

/// The seam of [`wall_with_windows`]'s wall: its angle in degrees from 0 to 360, and the height
/// ranges of its edges from the foot up, each a ruling at that angle.
fn wall_seam(s: &Solid) -> (f64, Vec<[f64; 2]>) {
    let mut rulings: Vec<[V; 2]> = Vec::new();
    for e in &s.brep.edges {
        let [a, b] = e.vertices.map(|v| s.brep.vertices[v as usize].point);
        if det::hypot(a[0] - b[0], a[1] - b[1]) < 1e-9 && (a[2] - b[2]).abs() > 1e-9 {
            rulings.push(if a[2] < b[2] { [a, b] } else { [b, a] });
        }
    }
    let at = |p: V| det::atan2(p[1], p[0]);
    let foot = rulings.iter().find(|[a, _]| a[2].abs() < 1e-9).unwrap_or_else(|| panic!("no seam from the foot: {rulings:?}"))[0];
    let angle = at(foot);
    let mut on: Vec<[f64; 2]> = rulings.iter().filter(|[a, _]| (at(*a) - angle).abs() < 1e-9).map(|[a, b]| [a[2], b[2]]).collect();
    on.sort_by(|x, y| x[0].total_cmp(&y[0]));
    ((angle / (PI / 180.0)).rem_euclid(360.0), on)
}

/// [`wall_seam`]'s edges at `angle` are from the foot to the first window the ruling there
/// crosses, from each window to the next, and from the last to the top; `windows` gives each
/// window's range of angles (degrees, unwrapped) and its heights there.
fn assert_seam_between(angle: f64, on: &[[f64; 2]], windows: &[([f64; 2], [f64; 2])]) {
    let mut gaps: Vec<[f64; 2]> =
        windows.iter().filter(|([a0, a1], _)| [-360.0, 0.0, 360.0].iter().any(|k| *a0 < angle + k && angle + k < *a1)).map(|(_, z)| *z).collect();
    gaps.sort_by(|x, y| x[0].total_cmp(&y[0]));
    let mut want = Vec::new();
    let mut from = 0.0;
    for [lo, hi] in gaps {
        want.push([from, lo]);
        from = hi;
    }
    want.push([from, 10.0]);
    assert_eq!(on.len(), want.len(), "seam at {angle}°: {on:?}, want {want:?}");
    for (g, w) in on.iter().zip(&want) {
        assert!((g[0] - w[0]).abs() < 1e-9 && (g[1] - w[1]).abs() < 1e-9, "seam at {angle}°: {on:?}, want {want:?}");
    }
}

/// The wall of [`wall_with_windows`] with two windows through it (#25089): one from −100° to 100°
/// at z 2 to 4, one from 80° to 280° at z 6 to 8, each bounded by two arcs and two rulings. The
/// windows overlap in angle, so no ruling from rim to rim misses both, and the face was refused
/// ("a band whose other loops leave its seam no angle"). Its seam runs along one ruling through a
/// window: from the foot up to the window, on from the window's top to the rim. That splits the
/// foot, the top and the window's two arcs, each in two, and adds two seam edges, so
/// 2 + 2 + 6 + 4 + 2 edges and 2 + 2 + 8 + 2 vertices; the foot, the crossed window and the top
/// are one loop, the other window its own. (A ruling where the windows overlap would cross both:
/// the widest ranges between their pieces' ends are each within one window.)
#[test]
fn a_band_whose_windows_together_cover_every_angle_gets_its_seam_through_one() {
    let low: &[(f64, f64)] = &[(-100.0, 2.0), (-100.0, 4.0), (100.0, 4.0), (100.0, 2.0)];
    let high: &[(f64, f64)] = &[(80.0, 6.0), (80.0, 8.0), (280.0, 8.0), (280.0, 6.0)];
    let s = wall_with_windows(&[low, high]);
    assert_eq!(counts(&s.brep), [1, 1, 1, 2 + 2 + 6 + 4 + 2, 2 + 2 + 8 + 2]);
    assert_eq!(s.brep.faces[0].loops.len(), 2);
    let (angle, on) = wall_seam(&s);
    assert_seam_between(angle, &on, &[([-100.0, 100.0], [2.0, 4.0]), ([80.0, 280.0], [6.0, 8.0])]);
}

/// The wall of [`wall_with_windows`] with a window shaped like a C opening east: two bars from
/// 210° round to 510° (150°), at z 2 to 3 and 6 to 7, joined by its back from 210° to 240°; and a
/// small window from 140° to 220° at z 8 to 9 over the gap the C leaves. Together they reach every
/// angle. A ruling between 240° and 510° crosses the C four times, through both bars, and its
/// stretch between them would join the C to itself, cutting the face in two: no seam there. Those
/// are the widest ranges between the loops' pieces' ends (the bars' arcs, 270° and 300° long, in
/// pieces of at most a quarter turn), tried first; the seam goes through the C's back or the small
/// window instead, each loop it crosses split at both crossings. Crossing k windows it leaves
/// 4 + 8 + 4 + 2k + (k + 1) edges, 4 + 12 + 2k vertices and 3 − k loops.
#[test]
fn a_band_seam_never_crosses_one_window_twice() {
    let c: &[(f64, f64)] = &[(210.0, 2.0), (210.0, 7.0), (510.0, 7.0), (510.0, 6.0), (240.0, 6.0), (240.0, 3.0), (510.0, 3.0), (510.0, 2.0)];
    let small: &[(f64, f64)] = &[(140.0, 8.0), (140.0, 9.0), (220.0, 9.0), (220.0, 8.0)];
    let s = wall_with_windows(&[c, small]);
    let (angle, on) = wall_seam(&s);
    assert!((150.0..240.0).contains(&angle), "seam at {angle}°");
    assert_seam_between(angle, &on, &[([210.0, 240.0], [2.0, 7.0]), ([140.0, 220.0], [8.0, 9.0])]);
    let k = on.len() - 1;
    assert_eq!(counts(&s.brep), [1, 1, 1, 4 + 8 + 4 + 2 * k + k + 1, 4 + 12 + 2 * k]);
    assert_eq!(s.brep.faces[0].loops.len(), 3 - k);
}

/// The wall of [`wall_with_windows`] with three windows, each 240° wide and overlapping the next
/// by 120°: from 0° to 240° at z 1 to 2, from 120° to 360° at z 4 to 5, from 240° round to 480°
/// (120°) at z 7 to 8. Every ruling crosses two of them, so the seam has three edges: from the
/// foot to the lower window, from it to the upper one (a stretch between two windows), and from
/// that to the top. Both crossed windows split at both crossings, the rims once each: 2 + 2 +
/// 4 + 4 + 4 + 4 + 3 edges, 2 + 2 + 12 + 4 vertices, and two loops, the third window its own.
#[test]
fn a_band_seam_runs_through_two_windows_from_one_to_the_next() {
    let w1: &[(f64, f64)] = &[(0.0, 1.0), (0.0, 2.0), (240.0, 2.0), (240.0, 1.0)];
    let w2: &[(f64, f64)] = &[(120.0, 4.0), (120.0, 5.0), (360.0, 5.0), (360.0, 4.0)];
    let w3: &[(f64, f64)] = &[(240.0, 7.0), (240.0, 8.0), (480.0, 8.0), (480.0, 7.0)];
    let s = wall_with_windows(&[w1, w2, w3]);
    let (angle, on) = wall_seam(&s);
    assert_seam_between(angle, &on, &[([0.0, 240.0], [1.0, 2.0]), ([120.0, 360.0], [4.0, 5.0]), ([240.0, 480.0], [7.0, 8.0])]);
    assert_eq!(on.len(), 3, "seam at {angle}°: {on:?}");
    assert_eq!(counts(&s.brep), [1, 1, 1, 2 + 2 + 4 + 4 + 4 + 4 + 3, 2 + 2 + 12 + 4]);
    assert_eq!(s.brep.faces[0].loops.len(), 2);
}

/// The wall of [`wall_with_windows`] with two C-shaped windows: one opening east from its back at
/// 0° to 30°, its bars to 300° at z 1 to 2 and 3 to 4; one from its back at 180° to 210°, its bars
/// round to 480° (120°) at z 6 to 7 and 8 to 9. Between them they reach every angle, and every
/// ruling between 30° and 300° crosses the first C's two bars, every one between 210° and 480°
/// the second's: those ranges overlap all round, so each ruling crosses one window twice, and a
/// seam along it would cut the face in two. The face is refused, naming that.
#[test]
fn a_band_whose_every_ruling_crosses_a_window_twice_is_refused() {
    let c1: &[(f64, f64)] = &[(0.0, 1.0), (0.0, 4.0), (300.0, 4.0), (300.0, 3.0), (30.0, 3.0), (30.0, 2.0), (300.0, 2.0), (300.0, 1.0)];
    let c2: &[(f64, f64)] = &[(180.0, 6.0), (180.0, 9.0), (480.0, 9.0), (480.0, 8.0), (210.0, 8.0), (210.0, 7.0), (480.0, 7.0), (480.0, 6.0)];
    let r = read_solids(&wall_file(&[c1, c2]));
    assert!(r.failures.iter().any(|f| f.message.contains("no ruling that crosses each of them once")), "{:?}", r.failures);
}

/// A drill point's cone to its tip whose edge turns back partway round (a second drill point and
/// a flat cutting it): the loop goes once round, but over 350° to 360° it runs forward along the
/// rim, back a ring nearer the tip and forward again a ring nearer still, joined by rulings. A
/// seam at a vertex among those angles left the loop, followed from it, 370° wide, and the face
/// was taken for a thread's flank ("a loop that winds -1.0 turns about its axis and does not
/// close"). Its seam to the tip starts where the loop passes only once, the rim split there.
#[test]
fn a_cone_to_its_tip_whose_edge_turns_back_gets_its_seam_where_the_edge_passes_once() {
    let (deg, apex) = (PI / 180.0, -2.5);
    // The cone r = 2.5 + z about +z, its tip at z = -2.5.
    let at = |z: f64, a: f64| [(2.5 + z) * det::cos(a), (2.5 + z) * det::sin(a), z];
    let mut w = W::default();
    let corners = [(0.0, 20.0), (0.0, 0.0), (-0.5, 0.0), (-0.5, -10.0), (-1.0, -10.0), (-1.0, 20.0)].map(|(z, a)| (z, a * deg));
    let [a, b, c, d, e, f] = corners.map(|(z, t)| (w.vertex(at(z, t)), at(z, t)));
    // The arcs, each running +u: the rim from 20° round to 360°, the rings from -10°.
    let rim = arc_about_z(&mut w, (a.0, b.0), 2.5, 0.0);
    let near = arc_about_z(&mut w, (d.0, c.0), 2.0, -0.5);
    let nearer = arc_about_z(&mut w, (e.0, f.0), 1.5, -1.0);
    let ruling = |w: &mut W, p: (u64, V), q: (u64, V)| w.line_edge(p, q, true, len3(sub3(q.1, p.1)));
    let (af, ed, cb) = (ruling(&mut w, a, f), ruling(&mut w, e, d), ruling(&mut w, c, b));
    // The face lies between the loop and the tip (lower v): the loop runs -u overall, written
    // from a vertex where it turns back (-10° on the near ring).
    let uses = [(near, true), (cb, true), (rim, false), (af, true), (nearer, false), (ed, true)].map(|(x, o)| w.oe(x, o));
    let outer = w.bound(&uses, true, true);
    let tip = w.vertex([0.0, 0.0, apex]);
    let tip_loop = w.add(format!("VERTEX_LOOP('',#{tip})"));
    let tip_bound = w.add(format!("FACE_BOUND('',#{tip_loop},.T.)"));
    let axis = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let cone = w.add(format!("CONICAL_SURFACE('',#{axis},2.5,{})", real(PI / 4.0)));
    let face = w.face(&[outer, tip_bound], cone, true);
    let open = w.add(format!("OPEN_SHELL('',(#{face}))"));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('drill point',(#{open}))"));
    let s = one_solid(&w.file(&[model]));
    assert!(s.sheet);
    assert_eq!(s.brep.faces.len(), 1);
    assert!(s.notes.iter().any(|n| n.contains("1 seam edges added")), "{:?}", s.notes);
    // The seam: the edge to the tip, from the rim where only it passes (between 20° and 350°).
    let seam = s.brep.edges.iter().find(|x| x.vertices.iter().any(|v| len3(sub3(s.brep.vertices[*v as usize].point, [0.0, 0.0, apex])) < 1e-9));
    let seam = seam.unwrap_or_else(|| panic!("no seam to the tip: {:?}", s.brep.vertices));
    let foot = seam.vertices.map(|v| s.brep.vertices[v as usize].point).into_iter().find(|p| p[2].abs() < 1e-9).unwrap();
    let angle = det::atan2(foot[1], foot[0]).rem_euclid(2.0 * PI);
    assert!(angle > 20.0 * deg && angle < 350.0 * deg, "the seam at {angle} rad starts where the edge turns back");
}

/// A round wall about z between a circle at z = 0 and one at z = `h`, on a cylinder, a cone or a cone
/// to its tip, closed by its flat ends. Its seam bends: up at angle 0 to `mid`, round the
/// axis by `turn` along the circle there, then up to the top, each edge used out and back by the
/// wall. The wall goes once round, but its loop is a turn and `turn` wide, and it was read as one
/// that winds: a cylinder or cone became a rational spline, and the cone to its tip was left out of
/// the part. It keeps its surface, its seam one edge from end to end, and the volume under a wall
/// of radius r0 to r1 linear in z is `π h (r0² + r0 r1 + r1²) / 3`.
#[test]
fn a_round_wall_whose_bent_seam_goes_part_way_round_keeps_its_surface() {
    const R: f64 = 5.0;
    let h = 6.0;
    for (name, top) in [("cylinder", 5.0), ("cone", 2.0), ("cone to its tip", 0.0)] {
        let volume = PI * h * (R * R + R * top + top * top) / 3.0;
        let radius = |z: f64| R + (top - R) * z / h;
        for turn in [PI / 3.0, -2.0] {
            let label = format!("{name}, seam round by {turn}");
            let at = |a: f64, z: f64| [radius(z) * det::cos(a), radius(z) * det::sin(a), z];
            let mut w = W::default();
            let mid = 0.5 * h;
            let [foot, low, high, end] = [(0.0, 0.0), (0.0, mid), (turn, mid), (turn, h)].map(|(a, z)| (w.vertex(at(a, z)), at(a, z)));
            let (first, second) = (w.line_edge(foot, low, true, 1.0), w.line_edge(high, end, true, 1.0));
            // The arc runs +u, from the lower of the two angles.
            let (from, to) = if turn > 0.0 { (low.0, high.0) } else { (high.0, low.0) };
            let across = arc_about_z(&mut w, (from, to), radius(mid), mid);
            let ring = |w: &mut W, v: u64, z: f64| arc_about_z(w, (v, v), radius(z), z);
            let bottom = ring(&mut w, foot.0, 0.0);
            let lid = (top > 0.0).then(|| ring(&mut w, end.0, h));
            // Outward: the foot +u, the seam up, the top -u, the seam back.
            let mut uses = vec![(bottom, true), (first, true), (across, turn > 0.0), (second, true)];
            uses.extend(lid.map(|e| (e, false)));
            uses.extend([(second, false), (across, turn < 0.0), (first, false)]);
            let uses: Vec<u64> = uses.into_iter().map(|(e, o)| w.oe(e, o)).collect();
            let bound = w.bound(&uses, true, true);
            // STEP's cone opens along its axis, so it looks down.
            let axis = w.axis([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
            let surface = if name == "cylinder" {
                w.add(format!("CYLINDRICAL_SURFACE('',#{axis},{})", real(R)))
            } else {
                w.add(format!("CONICAL_SURFACE('',#{axis},{},{})", real(R), real(det::atan2(R - top, h))))
            };
            let mut faces = vec![w.face(&[bound], surface, true)];
            for (e, z, forward) in [(Some(bottom), 0.0, false), (lid, h, true)] {
                let Some(e) = e else { continue };
                let use_ = w.oe(e, forward);
                let bound = w.bound(&[use_], true, true);
                let plane = w.plane([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
                faces.push(w.face(&[bound], plane, forward));
            }
            let shell = closed_shell(&mut w, &faces);
            let solid = w.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
            let s = one_solid(&w.file(&[solid]));
            assert!(!s.sheet, "{label}");
            assert!(!s.notes.iter().any(|n| n.contains("seam")), "{label}: a seam moved is no warning: {:?}", s.notes);
            let wall = s.brep.faces.iter().find(|f| !matches!(f.surface, BSurface::Plane { .. })).unwrap();
            let kept =
                if name == "cylinder" { matches!(wall.surface, BSurface::Cylinder { .. }) } else { matches!(wall.surface, BSurface::Cone { .. }) };
            assert!(kept, "{label}: {:?}", wall.surface);
            // The seam is one edge the wall uses twice.
            let seams = s.brep.edges.iter().filter(|e| matches!(e.uses.as_slice(), [a, b] if a.face == b.face)).count();
            assert_eq!(seams, 1, "{label}");
            let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
            let got = body.mass_properties(1e-9).unwrap().volume;
            assert!((got - volume).abs() < 1e-7 * volume, "{label}: {got} vs {volume}");
        }
    }
}

/// A piece of a thread's edge that comes within its pad of a ruling's angle without crossing it
/// (a near miss) may meet the ruling anywhere over its hull's heights, not only at the end nearer
/// in angle (`wound_band_seam` asks `seams::meets` of every piece of every loop): here both ends
/// are below the ruling's vertex and the middle rises above it, so a seam up the ruling is blocked
/// from the vertex on. Read at its nearer end, the piece lies behind the vertex and is no matter
/// (#16930).
#[test]
fn a_near_miss_piece_blocks_a_seam_over_its_whole_height_range() {
    let tol = 1e-3;
    let frame = seams::Perpendicular::about(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
    // An arch on a cylinder of radius 10, 100 to 400 um short of the ruling at angle 0 (the pad
    // reaches tol / r = 100 um): its ends at height -2, its middle's control points at 6.
    let at = |angle: f64, z: f64| [10.0 * det::cos(angle), 10.0 * det::sin(angle), z];
    let arch = BCurve::Spline {
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        points: vec![at(-4e-5, -2.0), at(-3e-5, 6.0), at(-2e-5, 6.0), at(-1e-5, -2.0)],
    };
    let form = Some(CurveEval::new(&arch).unwrap());
    let pieces = frame.pieces(&arch, [0.0, 1.0], tol);
    let [piece] = pieces.as_slice() else { panic!("{} pieces", pieces.len()) };
    let height = |p: Vec3| p.z;
    let reach = |along: &dyn Fn(f64) -> f64| match seams::meets(&frame, &form, piece, 0.0, height, along, tol).unwrap() {
        seams::Meets::Hull(reach) => reach,
        seams::Meets::Clear => panic!("the ruling passes within the piece's pad"),
        seams::Meets::Once { d, .. } => panic!("a crossing at {d}: the angle never reaches the ruling's"),
    };
    // From a vertex at height 0 up: the hull's lowest point is behind it, so the piece is on the
    // seam from the vertex.
    assert_eq!(reach(&|h| h), Some(0.0));
    // From a vertex at height -3 up: the whole hull is ahead, its lowest point 1 mm along.
    assert_eq!(reach(&|h| h + 3.0), Some(1.0));
    // From a vertex at height 7: up, the hull is behind it; down, its lowest point is 1 mm along.
    assert_eq!(reach(&|h| h - 7.0), None);
    assert_eq!(reach(&|h| 7.0 - h), Some(1.0));
}

/// A rational quadratic spline on the cylinder of radius `r` about the z axis, from angle `from`
/// at height `z` round the axis counterclockwise, a quarter turn and `rise` up for each of its
/// `pieces`: seen along the axis each piece is an exact quarter circle (weights 1, cos 45°, 1),
/// and its control points' heights are evenly spaced, so the piece is symmetric about its
/// middle and the area under it is that under a straight helix. The curve, and its two ends.
fn rising_quarters(w: &mut W, r: f64, from: f64, z: f64, rise: f64, pieces: usize) -> (u64, [V; 2]) {
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_4, SQRT_2};
    let at = |i: usize| {
        let (angle, radius) = (from + i as f64 * FRAC_PI_4, if i.is_multiple_of(2) { r } else { r * SQRT_2 });
        [radius * det::cos(angle), radius * det::sin(angle), z + 0.5 * rise * i as f64]
    };
    let points: Vec<u64> = (0..=2 * pieces).map(|i| w.pt(at(i))).collect();
    let weights: Vec<String> = (0..points.len()).map(|i| real(if i.is_multiple_of(2) { 1.0 } else { FRAC_1_SQRT_2 })).collect();
    let multiplicities: Vec<&str> = (0..=pieces).map(|i| if i == 0 || i == pieces { "3" } else { "2" }).collect();
    let knots: Vec<String> = (0..=pieces).map(|i| real(i as f64)).collect();
    let curve = w.add(format!(
        "(BOUNDED_CURVE()B_SPLINE_CURVE(2,({}),.UNSPECIFIED.,.F.,.F.)B_SPLINE_CURVE_WITH_KNOTS(({}),({}),.UNSPECIFIED.)CURVE()GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_CURVE(({}))REPRESENTATION_ITEM(''))",
        list(&points),
        multiplicities.join(","),
        knots.join(","),
        weights.join(",")
    ));
    (curve, [at(0), at(2 * pieces)])
}

/// A cylinder strip between two rational-quadratic helices, 24 turns of pitch 1.25 mm
/// and 0.5 mm apart. The context's 0.1 mm uncertainty is much coarser than the 0.001 mm
/// pcurve construction tolerance. Counting at the source tolerance can miss the splits
/// needed by the tighter fit; count and construct at the same tolerance instead.
#[test]
fn a_long_wound_rational_edge_with_coarse_accuracy_is_split_for_its_pcurve_fit() {
    use crate::assembly::MAX_SPLINE_POINTS;
    let mut w = W::default();
    let (radius, rise, pieces) = (4.2, 1.25 / 4.0, 96);
    let (low_curve, [low_start, low_end]) = rising_quarters(&mut w, radius, 0.0, 0.0, rise, pieces);
    let (high_curve, [high_start, high_end]) = rising_quarters(&mut w, radius, 0.0, 0.5, rise, pieces);
    let (ls, le, hs, he) = (w.vertex(low_start), w.vertex(low_end), w.vertex(high_start), w.vertex(high_end));
    let low = w.add(format!("EDGE_CURVE('',#{ls},#{le},#{low_curve},.T.)"));
    let high = w.add(format!("EDGE_CURVE('',#{hs},#{he},#{high_curve},.T.)"));
    let start = w.line_edge((ls, low_start), (hs, high_start), true, 1.0);
    let end = w.line_edge((le, low_end), (he, high_end), true, 1.0);
    let axis = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let cylinder = w.add(format!("CYLINDRICAL_SURFACE('',#{axis},{})", real(radius)));
    let uses = [(low, true), (end, true), (high, false), (start, false)].map(|(e, forward)| w.oe(e, forward));
    let bound = w.bound(&uses, true, true);
    let face = w.face(&[bound], cylinder, true);
    let shell = w.add(format!("OPEN_SHELL('',(#{face}))"));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('wound strip',(#{shell}))"));
    // one_solid asserts that import has no refusals and validates the complete record.
    let s = one_solid(&w.file_with_uncertainty(&[model], 0.1));
    assert!(s.sheet);
    assert_eq!(s.brep.tolerance, 0.1);
    assert_eq!(s.brep.faces.len(), 1);
    assert!(s.notes.iter().any(|n| n.contains("edges of faces that wind round their axis split")), "{:?}", s.notes);
    assert!(s.brep.edges.len() > 4, "the long helices need splitting at their construction tolerance");
    assert!(s.brep.edges.iter().any(|e| matches!(e.curve, BCurve::RationalSpline { .. })));
    let mut pcurves = 0;
    for l in &s.brep.faces[0].loops {
        let Loop::Edges { edges } = l else { panic!("edge loop") };
        for u in edges {
            let points = match &*u.pcurve {
                Curve2::Spline { points, .. } => points.len(),
                Curve2::RationalSpline { homogeneous, .. } => homogeneous.len(),
            };
            assert!(points <= MAX_SPLINE_POINTS, "edge {}: {points} pcurve control points", u.edge);
            pcurves += 1;
        }
    }
    assert_eq!(pcurves, s.brep.edges.len(), "every split edge keeps its pcurve");
}

/// A ball screw's crest: a cylinder strip of radius 8 between two rational-quadratic helices of
/// lead 5 mm, 1 mm apart, over 150 turns (750 mm), in a file of 1e-5 mm uncertainty. Its form
/// runs 600 quarters along the axis angle, within the record's 4096 control points along a
/// direction, and each helix's pcurve about 37 000 pieces before it is split into edges whose
/// pcurves fit in a spline. It was refused at 64 turns ("past the 64 a form takes"), and then
/// for its pieces.
#[test]
fn a_cylinder_face_that_winds_150_turns_is_read() {
    let mut w = W::default();
    let (radius, rise, pieces) = (8.0, 5.0 / 4.0, 600);
    let (low_curve, [low_start, low_end]) = rising_quarters(&mut w, radius, 0.0, 0.0, rise, pieces);
    let (high_curve, [high_start, high_end]) = rising_quarters(&mut w, radius, 0.0, 1.0, rise, pieces);
    let (ls, le, hs, he) = (w.vertex(low_start), w.vertex(low_end), w.vertex(high_start), w.vertex(high_end));
    let low = w.add(format!("EDGE_CURVE('',#{ls},#{le},#{low_curve},.T.)"));
    let high = w.add(format!("EDGE_CURVE('',#{hs},#{he},#{high_curve},.T.)"));
    let start = w.line_edge((ls, low_start), (hs, high_start), true, 1.0);
    let end = w.line_edge((le, low_end), (he, high_end), true, 1.0);
    let axis = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let cylinder = w.add(format!("CYLINDRICAL_SURFACE('',#{axis},{})", real(radius)));
    let uses = [(low, true), (end, true), (high, false), (start, false)].map(|(e, forward)| w.oe(e, forward));
    let bound = w.bound(&uses, true, true);
    let face = w.face(&[bound], cylinder, true);
    let shell = w.add(format!("OPEN_SHELL('',(#{face}))"));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('wound strip',(#{shell}))"));
    // one_solid asserts that import has no refusals and validates the complete record.
    let s = one_solid(&w.file_with_uncertainty(&[model], 1e-5));
    assert!(s.sheet);
    assert_eq!(s.brep.faces.len(), 1);
    assert!(!s.notes.iter().any(|n| n.contains("pcurves failed")), "{:?}", s.notes);
}

/// #17080: a cylinder strip that winds two and a half turns between two helices is read onto the
/// form that runs on a quarter a span and laps over itself. Written as that spline, it did not
/// read back: on a surface that passes through each point two or three times, the reader put
/// both ends of a helix within one turn ("an edge lies 5.999999572564785 mm off the face's
/// surface", the diameter of SolidCraft's thread_crest_band fixture). The writer now proves the
/// form its cylinder a turn at a time and writes CYLINDRICAL_SURFACE, the surface the strip was
/// read from, with no pcurves, from whichever quarter the strip starts in. The strip's own
/// radius comes back to a rounding: read off control points that hold it to an ulp or two (the
/// bound here is 16 ulps of it).
#[test]
fn a_cylinder_face_that_winds_is_written_as_its_cylinder() {
    for from in [0.0, std::f64::consts::FRAC_PI_2, PI, 3.0 * std::f64::consts::FRAC_PI_2] {
        let mut w = W::default();
        let (radius, rise, pieces) = (3.0, 0.25, 10);
        let (low_curve, [low_start, low_end]) = rising_quarters(&mut w, radius, from, 0.0, rise, pieces);
        let (high_curve, [high_start, high_end]) = rising_quarters(&mut w, radius, from, 0.5, rise, pieces);
        let (ls, le, hs, he) = (w.vertex(low_start), w.vertex(low_end), w.vertex(high_start), w.vertex(high_end));
        let low = w.add(format!("EDGE_CURVE('',#{ls},#{le},#{low_curve},.T.)"));
        let high = w.add(format!("EDGE_CURVE('',#{hs},#{he},#{high_curve},.T.)"));
        let start = w.line_edge((ls, low_start), (hs, high_start), true, 1.0);
        let end = w.line_edge((le, low_end), (he, high_end), true, 1.0);
        let axis = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let cylinder = w.add(format!("CYLINDRICAL_SURFACE('',#{axis},{})", real(radius)));
        let uses = [(low, true), (end, true), (high, false), (start, false)].map(|(e, forward)| w.oe(e, forward));
        let bound = w.bound(&uses, true, true);
        let face = w.face(&[bound], cylinder, true);
        let shell = w.add(format!("OPEN_SHELL('',(#{face}))"));
        let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('wound strip',(#{shell}))"));
        let s = one_solid(&w.file(&[model]));
        // The record holds the face on the form that winds: a rational spline, ten quarters long.
        let [face] = s.brep.faces.as_slice() else { panic!("{} faces", s.brep.faces.len()) };
        assert!(matches!(face.surface, BSurface::RationalSpline { .. }) && face.nurbs.is_none(), "from {from}");
        assert_eq!(face.domain[0][1] - face.domain[0][0], 10.0, "from {from}");

        let mut out = Writer::new();
        crate::write::topology::brep(&mut GeomWriter::new(&mut out), &s.brep, "wound strip").unwrap();
        let data = out.data();
        assert!(!data.contains("B_SPLINE_SURFACE"), "from {from}: the face is still written as a spline surface");
        assert!(!data.contains("PCURVE("), "from {from}");
        let written: Vec<&str> = data.lines().filter(|l| l.contains("CYLINDRICAL_SURFACE(")).collect();
        let [line] = written.as_slice() else { panic!("from {from}: {} cylinders", written.len()) };
        let r: f64 = line.rsplit(',').next().unwrap().trim_end_matches([')', ';']).parse().unwrap();
        assert!((r - radius).abs() <= 16.0 * f64::EPSILON * radius, "from {from}: radius {r}");

        // The whole file reads back as the strip: one face on the form that winds as far, with as
        // many edges and vertices (`one_solid` checks the record, each edge on its face too).
        let body = crate::write::product::ExportBody {
            name: "wound strip".into(),
            record: &s.brep,
            color: None,
            faces: Vec::new(),
            layer: String::new(),
            material: None,
        };
        let text = crate::write::product::bodies(vec![body], &crate::write::product::Header::default()).unwrap();
        let again = one_solid(&p21::parse(&text).unwrap());
        assert_eq!(counts(&again.brep), counts(&s.brep), "from {from}");
        let [back] = again.brep.faces.as_slice() else { panic!("from {from}: {} faces read back", again.brep.faces.len()) };
        assert!(matches!(back.surface, BSurface::RationalSpline { .. }), "from {from}");
        assert_eq!(back.domain[0][1] - back.domain[0][0], 10.0, "from {from}");
        // Its area is the strip's: 0.5 high all along 2.5 turns of the cylinder, so
        // 0.5 * radius * 5 pi (the helices' pieces are symmetric, see `rising_quarters`).
        let area = 0.5 * radius * 5.0 * PI;
        let (body, _) = solidcore_ops::body::Body::from_record(&again.brep, false).unwrap();
        let mass = body.mass_properties(1e-6).unwrap();
        assert!((mass.area - area).abs() < 1e-3 * area, "from {from}: area {} for {area}", mass.area);
    }
}

fn rational_spline_cylinder(w: &mut W, r: f64, z0: f64, z1: f64, quarters: usize, u_circ: bool) -> u64 {
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_4, SQRT_2};
    let n_circ = 2 * quarters + 1;
    let circ_pt = |i: usize, z: f64| {
        let (angle, radius) = (i as f64 * FRAC_PI_4, if i.is_multiple_of(2) { r } else { r * SQRT_2 });
        [radius * det::cos(angle), radius * det::sin(angle), z]
    };
    let circ_w = |i: usize| real(if i.is_multiple_of(2) { 1.0 } else { FRAC_1_SQRT_2 });
    let circ_mults: Vec<&str> = (0..=quarters).map(|i| if i == 0 || i == quarters { "3" } else { "2" }).collect();
    let circ_knots: Vec<String> = (0..=quarters).map(|i| real(i as f64)).collect();
    let (u_deg, v_deg, u_mults, v_mults, u_knots, v_knots, rows, w_rows) = if u_circ {
        let rows: Vec<String> = (0..n_circ).map(|i| format!("(#{},#{})", w.pt(circ_pt(i, z0)), w.pt(circ_pt(i, z1)))).collect();
        let w_rows: Vec<String> = (0..n_circ)
            .map(|i| {
                let wi = circ_w(i);
                format!("({wi},{wi})")
            })
            .collect();
        (2, 1, circ_mults.join(","), "2,2".to_string(), circ_knots.join(","), "0.,1.".to_string(), rows, w_rows)
    } else {
        let rows: Vec<String> = [z0, z1]
            .iter()
            .map(|&z| {
                let pts: Vec<u64> = (0..n_circ).map(|i| w.pt(circ_pt(i, z))).collect();
                format!("({})", list(&pts))
            })
            .collect();
        let w_row = format!("({})", (0..n_circ).map(circ_w).collect::<Vec<_>>().join(","));
        (1, 2, "2,2".to_string(), circ_mults.join(","), "0.,1.".to_string(), circ_knots.join(","), rows, vec![w_row.clone(), w_row])
    };
    w.add(format!(
        "(BOUNDED_SURFACE()B_SPLINE_SURFACE({u_deg},{v_deg},({}),.UNSPECIFIED.,.F.,.F.,.F.)B_SPLINE_SURFACE_WITH_KNOTS(({u_mults}),({v_mults}),({u_knots}),({v_knots}),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({}))REPRESENTATION_ITEM('')SURFACE())",
        rows.join(","),
        w_rows.join(",")
    ))
}

const TUBE_R: f64 = 30.441;
const TUBE_H: f64 = 26.6451;
const TUBE_WEIGHT: f64 = 1.0000000008808543;

// Two controls along each generator. The first top weight is the one from
// the reported tube. Apply additional errors before reversing or transposing.
fn spline_tube((swap, reverse): (bool, bool), (origin, shift): (f64, f64), (minor, top_radius): (f64, f64), extra: &[(usize, usize, f64)]) -> Solid {
    let (r, h) = (TUBE_R, TUBE_H);
    let around = [(r, 0.), (r, minor), (0., minor), (-r, minor), (-r, 0.), (-r, -minor), (0., -minor), (r, -minor), (r, 0.)];
    let mut w = W::default();
    let mut rows = Vec::new();
    let mut weights = Vec::new();
    let (nu, nv, degrees, mult, knots) = if swap {
        (2, 9, "1,2", "(2,2),(3,2,2,2,3)", "(0.,1.),(0.,1.,2.,3.,4.)")
    } else {
        (9, 2, "2,1", "(3,2,2,2,3),(2,2)", "(0.,1.,2.,3.,4.),(0.,1.)")
    };
    for u in 0..nu {
        let (mut points, mut ws) = (Vec::new(), Vec::new());
        for v in 0..nv {
            let (i, j) = if swap { (v, u) } else { (u, v) };
            let i = if reverse { 8 - i } else { i };
            let (x, y) = around[i];
            let (scale, z) = if j == 0 { (1., 0.) } else { (top_radius / r, h) };
            let offset = if i == 0 { shift } else { 0. };
            points.push(w.pt([origin + x * scale + offset, y * scale, z]));
            let mut weight = if i % 2 == 0 { 1. } else { std::f64::consts::FRAC_1_SQRT_2 };
            if (i, j) == (0, 1) {
                weight = TUBE_WEIGHT;
            }
            for &(row, corner, delta) in extra {
                if (i, j) == (row, corner) {
                    weight += delta;
                }
            }
            ws.push(real(weight));
        }
        rows.push(format!("({})", list(&points)));
        weights.push(format!("({})", ws.join(",")));
    }
    let surface = w.add(format!(
        "(BOUNDED_SURFACE()B_SPLINE_SURFACE({degrees},({}),.UNSPECIFIED.,.F.,.F.,.F.)B_SPLINE_SURFACE_WITH_KNOTS({mult},{knots},.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({}))REPRESENTATION_ITEM('')SURFACE())",
        rows.join(","),
        weights.join(",")
    ));
    let bottom = [origin + r, 0., 0.];
    let top = [origin + top_radius, 0., h];
    let (a, b) = (w.vertex(bottom), w.vertex(top));
    let seam = w.line_edge((a, bottom), (b, top), true, 1.);
    let mut caps = Vec::new();
    let mut ring = Vec::new();
    for (vertex, radius, z, n) in [(a, r, 0., -1.), (b, top_radius, h, 1.)] {
        if radius == 0. {
            continue;
        }
        let centre = [origin, 0., z];
        let axis = w.axis(centre, [0., 0., 1.], [1., 0., 0.]);
        let curve = if minor == r {
            w.add(format!("CIRCLE('',#{axis},{})", real(radius)))
        } else {
            w.add(format!("ELLIPSE('',#{axis},{},{})", real(radius), real(minor)))
        };
        let edge = w.add(format!("EDGE_CURVE('',#{vertex},#{vertex},#{curve},.T.)"));
        ring.push(w.oe(edge, n < 0.));
        if n < 0. {
            ring.push(w.oe(seam, true));
        }
        let cap = w.oe(edge, n > 0.);
        let bound = w.bound(&[cap], true, true);
        let plane = w.plane(centre, [0., 0., n], [1., 0., 0.]);
        caps.push(w.face(&[bound], plane, true));
    }
    ring.push(w.oe(seam, false));
    let bound = w.bound(&ring, true, true);
    let mut faces = vec![w.face(&[bound], surface, swap == reverse)];
    faces.extend(caps);
    let shell = closed_shell(&mut w, &faces);
    let id = w.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
    one_solid(&w.file_with_uncertainty(&[id], 1e-6))
}

fn check_tube_operation(solid: &Solid, origin: f64, round: bool) {
    use solidcore_ops::{Blend, Corners, blend};

    let (r, h, wall) = (TUBE_R, TUBE_H, 3.0441);
    let (body, _) = solidcore_ops::Body::from_record(&solid.brep, false).unwrap();
    let order = body.own_order();
    let top = body.face_at(&order, [origin, 0., h], 1e-6).unwrap().unwrap();
    let removed = if round {
        let rim = body.rim_edges(&order, &[top]).unwrap();
        blend(&body, Blend::Round, &rim, &[wall], &[], Corners::Filled).unwrap();
        // Revolve the corner square less its quarter disk about the tube axis.
        2. * PI * wall * wall * ((r - wall) * (1. - PI / 4.) + wall / 6.)
    } else {
        solidcore_ops::shell(&body, &order, &[top], -wall).unwrap();
        PI * (r - wall) * (r - wall) * (h - wall)
    };
    let check = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(check.is_valid(), "round={round} {check:?}");
    let want = PI * r * r * h - removed;
    let got = body.volume(1e-9).unwrap();
    assert!((got - want).abs() <= 1e-6 * 2. * PI * r * (h + r), "{got} versus {want}");
}

fn check_tube_half(solid: &Solid, volume: f64) {
    use solidcore_ops::boolean::{BooleanOp, boolean};
    use solidcore_ops::check::CheckLevel;

    let (body, _) = solidcore_ops::Body::from_record(&solid.brep, true).unwrap();
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
    let tool = solidcore_ops::make_box([-2. * TUBE_R, 0., -TUBE_H], [4. * TUBE_R, 2. * TUBE_R, 3. * TUBE_H]).unwrap();
    let cut = boolean(body, tool, BooleanOp::Subtract).unwrap().unwrap();
    let check = cut.check(CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check:?}");
    let got = cut.mass_properties(1e-9).unwrap().volume;
    assert!((got / (volume / 2.) - 1.).abs() < 1e-8, "{got} versus {}", volume / 2.);
}

#[test]
fn tube_corner_weight_does_not_prevent_shell_or_fillet() {
    for swap in [false, true] {
        for reverse in [false, true] {
            let solid = spline_tube((swap, reverse), (0., 0.), (TUBE_R, TUBE_R), &[]);
            for round in [false, true] {
                check_tube_operation(&solid, 0., round);
            }
        }
    }
}

#[test]
fn tube_corner_weight_survives_step_exchange() {
    let solid = spline_tube((false, false), (0., 0.), (TUBE_R, TUBE_R), &[]);
    let file = p21::parse(&written_keeping(&solid.brep, |_| true).text).unwrap();
    let read = one_solid_with(&file, &KernelTrims);
    check_tube_operation(&read, 0., false);
    check_tube_operation(&read, 0., true);
    check_tube_half(&read, PI * TUBE_R * TUBE_R * TUBE_H);
}

#[test]
fn tube_corner_weight_far_from_the_origin() {
    let origin = 1e6;
    let solid = spline_tube((false, false), (origin, 0.), (TUBE_R, TUBE_R), &[]);
    for round in [false, true] {
        check_tube_operation(&solid, origin, round);
    }
}

fn noisy_tube(shift: f64, extra: &[(usize, usize, f64)]) -> Solid {
    spline_tube((false, false), (0., shift), (TUBE_R, TUBE_R), extra)
}

#[test]
fn tube_corner_weights_both_increased_on_one_row() {
    let solid = noisy_tube(0., &[(0, 0, 5e-10)]);
    for round in [false, true] {
        check_tube_operation(&solid, 0., round);
    }
}

#[test]
fn tube_corner_weights_on_three_corners_shell() {
    check_tube_operation(&noisy_tube(0., &[(0, 0, -5e-10), (8, 0, 5e-10)]), 0., false);
}

#[test]
fn tube_corner_weights_on_three_corners_fillet() {
    check_tube_operation(&noisy_tube(0., &[(0, 0, -5e-10), (8, 0, 5e-10)]), 0., true);
}

#[test]
fn tube_corner_weights_on_opposite_rows() {
    let solid = noisy_tube(0., &[(8, 0, 5e-10)]);
    for round in [false, true] {
        check_tube_operation(&solid, 0., round);
    }
}

#[test]
fn tube_corner_weights_on_one_row_shell() {
    check_tube_operation(&noisy_tube(0., &[(0, 0, -5e-10)]), 0., false);
}

#[test]
fn tube_corner_weights_on_one_row_fillet() {
    check_tube_operation(&noisy_tube(0., &[(0, 0, -5e-10)]), 0., true);
}

#[test]
fn tube_corner_and_interior_weight_shell() {
    check_tube_operation(&noisy_tube(0., &[(4, 1, 5e-10)]), 0., false);
}

#[test]
fn tube_corner_and_interior_weight_fillet() {
    check_tube_operation(&noisy_tube(0., &[(4, 1, 5e-10)]), 0., true);
}

#[test]
fn tube_corner_weight_and_shift_shell() {
    check_tube_operation(&noisy_tube(1e-9, &[]), 0., false);
}

#[test]
fn tube_corner_weight_and_shift_fillet() {
    check_tube_operation(&noisy_tube(1e-9, &[]), 0., true);
}

/// The end with the clean weights is the one that lies off the rims' vertices. Moving the other
/// end there took the seam off them by the whole gap, and the round left no closed solid.
#[test]
fn tube_corner_weight_opposite_a_shift_near_the_uncertainty() {
    let extra = [(0, 1, 1. - TUBE_WEIGHT), (8, 1, 1.4e-9)];
    for reverse in [false, true] {
        for shift in [-4.6e-7, 4.6e-7] {
            let solid = spline_tube((false, reverse), (0., shift), (TUBE_R, TUBE_R), &extra);
            for round in [false, true] {
                check_tube_operation(&solid, 0., round);
            }
        }
    }
}

/// Both ends are off the same way at one corner, so no interior row lies between them.
#[test]
fn tube_corner_weights_both_reduced_at_the_top() {
    let extra = [(0, 1, 1. - TUBE_WEIGHT - 1.14e-10), (8, 1, -7.72e-10)];
    for swap in [false, true] {
        let solid = spline_tube((swap, false), (0., 0.), (TUBE_R, TUBE_R), &extra);
        for round in [false, true] {
            check_tube_operation(&solid, 0., round);
        }
    }
}

#[test]
fn tube_corner_weight_on_a_cone() {
    let solid = spline_tube((false, false), (0., 0.), (TUBE_R, 0.), &[]);
    check_tube_half(&solid, PI * TUBE_R * TUBE_R * TUBE_H / 3.);
}

#[test]
fn tube_corner_weight_on_a_frustum() {
    let (r, t) = (TUBE_R, TUBE_R / 2.);
    let solid = spline_tube((false, false), (0., 0.), (r, t), &[]);
    check_tube_half(&solid, PI * TUBE_H * (r * r + r * t + t * t) / 3.);
}

#[test]
fn tube_corner_weight_on_an_elliptical_cylinder() {
    let minor = TUBE_R / 2.;
    let solid = spline_tube((false, false), (0., 0.), (minor, TUBE_R), &[]);
    check_tube_half(&solid, PI * TUBE_R * minor * TUBE_H);
}

#[test]
fn a_multi_turn_rational_bspline_cylinder_surface_maps_to_cylinder_and_builds_pcurves() {
    let radius = 4.2;
    for (u_circ, z0, z1) in [(true, -1.0, 12.0), (false, -1.0, 12.0), (true, 12.0, -1.0), (false, 12.0, -1.0)] {
        let mut w = W::default();
        let (low_curve, [low_start, low_end]) = rising_quarters(&mut w, radius, 0.0, 0.0, 0.35, 20);
        let (high_curve, [high_start, high_end]) = rising_quarters(&mut w, radius, 0.0, 0.5, 0.35, 20);
        let (ls, le, hs, he) = (w.vertex(low_start), w.vertex(low_end), w.vertex(high_start), w.vertex(high_end));
        let low = w.add(format!("EDGE_CURVE('',#{ls},#{le},#{low_curve},.T.)"));
        let high = w.add(format!("EDGE_CURVE('',#{hs},#{he},#{high_curve},.T.)"));
        let start = w.line_edge((ls, low_start), (hs, high_start), true, 1.0);
        let end = w.line_edge((le, low_end), (he, high_end), true, 1.0);
        let surface = rational_spline_cylinder(&mut w, radius, z0, z1, 24, u_circ);
        let uses = [(low, true), (end, true), (high, false), (start, false)].map(|(e, forward)| w.oe(e, forward));
        let bound = w.bound(&uses, true, true);
        let face = w.face(&[bound], surface, true);
        let shell = w.add(format!("OPEN_SHELL('',(#{face}))"));
        let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('multi-turn spline cylinder',(#{shell}))"));
        let s = one_solid(&w.file_with_uncertainty(&[model], 1e-4));
        assert_eq!(s.brep.faces.len(), 1);
        assert!(!s.notes.iter().any(|n| n.contains("pcurves failed")), "{:?}", s.notes);
        assert!(
            matches!(&s.brep.faces[0].surface, BSurface::RationalSpline { u_knots, v_knots, .. }
                if (u_knots.last().copied().unwrap_or_default() - u_knots.first().copied().unwrap_or_default() - 20.0).abs() < 1e-9
                    && (v_knots.last().copied().unwrap_or_default() - v_knots.first().copied().unwrap_or_default() - 7.5).abs() < 1e-6),
            "expected wound-trimmed 5-turn surface, got {:?}",
            s.brep.faces[0].surface
        );
    }

    // A single-turn (<= 2*pi) rational spline cylinder is promoted via revolution recognition.
    let mut w = W::default();
    let (p0, p1, p2, p3) = ([radius, 0.0, 0.0], [-radius, 0.0, 0.0], [-radius, 0.0, 2.0], [radius, 0.0, 2.0]);
    let (v0, v1, v2, v3) = (w.vertex(p0), w.vertex(p1), w.vertex(p2), w.vertex(p3));
    let bot = arc_about_z(&mut w, (v0, v1), radius, 0.0);
    let top = arc_about_z(&mut w, (v3, v2), radius, 2.0);
    let left = w.line_edge((v0, p0), (v3, p3), true, 1.0);
    let right = w.line_edge((v1, p1), (v2, p2), true, 1.0);
    let surface = rational_spline_cylinder(&mut w, radius, -1.0, 12.0, 4, true);
    let uses = [(bot, true), (right, true), (top, false), (left, false)].map(|(e, forward)| w.oe(e, forward));
    let bound = w.bound(&uses, true, true);
    let face = w.face(&[bound], surface, true);
    let shell = w.add(format!("OPEN_SHELL('',(#{face}))"));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('single-turn spline cylinder',(#{shell}))"));
    let s = one_solid(&w.file_with_uncertainty(&[model], 1e-4));
    assert!(!s.notes.iter().any(|n| n.contains("pcurves failed")), "{:?}", s.notes);
    assert!(matches!(&s.brep.faces[0].surface, BSurface::Cylinder { radius: r, .. } if (*r - radius).abs() < 1e-6), "{:?}", s.brep.faces[0].surface);
}

/// A thread's crest in a bore: one cylinder face (radius 5) from a circle at z = 0 up to a rim at
/// z = 8, less the thread's groove, 1 high, which starts at a wall along the axis from z = 2 to 3
/// and winds a turn and a half up (4 a turn) to run out through the rim. The face's second loop
/// goes along the rim, down the groove's lower helix, up the wall and up its upper helix. A seam
/// can start from the circle's vertex alone, at 0° (the ruling from the rim's runs into the
/// groove), and its ruling meets the lower helix half a turn up it, near z = 4, where two of the
/// helix's pieces join. With that joint 0.001 rad to either side of 0° (0.005 mm, in a file of
/// 0.01 mm uncertainty) the helix crosses the ruling on one piece, and the piece across the joint
/// comes within the tolerance of the ruling without crossing it. That piece was taken for a
/// second meeting, anywhere over its heights, and the face was left out ("a band winding round
/// its axis whose rulings from its vertices meet another loop first"). It is the helix going on
/// from the seam's end. The groove is 1 high over the upper helix's turn and a quarter, and half
/// that on average over the last quarter turn under the rim, so the face's area is
/// 5 (2π · 8 − 5π/2 − π/4) = 66.25π.
#[test]
fn a_seam_that_ends_beside_a_joint_of_a_helixs_pieces_is_not_taken_to_meet_the_next_piece() {
    let (r, top, uncertainty) = (5.0, 8.0, 0.01);
    for off in [-1e-3, 1e-3] {
        let mut w = W::default();
        let start = [r, 0.0, 0.0];
        let v = w.vertex(start);
        let circle = arc_about_z(&mut w, (v, v), r, 0.0);
        // The helices from the wall at 180° + off: the lower one from z = 2 a turn and a half up
        // to the rim, the upper one from z = 3 a turn and a quarter.
        let (low_curve, [low_foot, low_top]) = rising_quarters(&mut w, r, PI + off, 2.0, 1.0, 6);
        let (high_curve, [high_foot, high_top]) = rising_quarters(&mut w, r, PI + off, 3.0, 1.0, 5);
        let (lf, hf, lt, ht) = (w.vertex(low_foot), w.vertex(high_foot), w.vertex(low_top), w.vertex(high_top));
        let low = w.add(format!("EDGE_CURVE('',#{lf},#{lt},#{low_curve},.T.)"));
        let high = w.add(format!("EDGE_CURVE('',#{hf},#{ht},#{high_curve},.T.)"));
        let wall = w.line_edge((lf, low_foot), (hf, high_foot), true, 1.0);
        // The rim over the crest: the three quarters of a turn from the lower helix's end on.
        let rim = arc_about_z(&mut w, (lt, ht), r, top);
        let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let cylinder = w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(r)));
        let below = w.oe(circle, true);
        let above = [(rim, false), (low, false), (wall, true), (high, true)].map(|(e, o)| w.oe(e, o));
        let bounds = [w.bound(&[below], true, true), w.bound(&above, false, true)];
        let face = w.face(&bounds, cylinder, true);
        let open = w.add(format!("OPEN_SHELL('',(#{face}))"));
        let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('crest',(#{open}))"));
        let s = one_solid(&w.file_with_uncertainty(&[model], uncertainty));
        assert!(s.sheet);
        assert_eq!(s.brep.faces.len(), 1, "off {off}: {:?}", s.notes);
        assert!(s.notes.iter().any(|n| n.contains("1 seam edges added")), "off {off}: {:?}", s.notes);
        // The seam: up the ruling from the circle's vertex to the lower helix, which is at
        // 4 - off / 2 there (it climbs half a unit a radian where its pieces join).
        let seam = s.brep.edges.iter().find_map(|e| {
            let [p, q] = e.vertices.map(|v| s.brep.vertices[v as usize].point);
            (len3(sub3(p, start)) < 1e-9 && q[2] > 1.0).then_some(q).or_else(|| (len3(sub3(q, start)) < 1e-9 && p[2] > 1.0).then_some(p))
        });
        let end = seam.unwrap_or_else(|| panic!("off {off}: no seam from the circle's vertex: {:?}", s.brep.vertices));
        assert!(len3(sub3(end, [r, 0.0, 4.0 - 0.5 * off])) < 1e-5, "off {off}: the seam ends at {end:?}");
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
        let mass = body.mass_properties(1e-6).unwrap();
        let area = 66.25 * PI;
        assert!((mass.area - area).abs() < 1e-3 * area, "off {off}: area {} for {area}", mass.area);
    }
}

/// A seam's angle test (`seams::angular_sign`): a ruling's angular speed is 0, and rounding
/// leaves its one coefficient a few 1e-17 either way; that is not one way. An arc's is.
#[test]
fn a_ruling_is_not_certified_one_way_by_its_rounding() {
    let ruling = [[0.1, 0.7], [0.3, 2.1]];
    let raw = ruling[0][0] * (ruling[1][1] - ruling[0][1]) - ruling[0][1] * (ruling[1][0] - ruling[0][0]);
    assert_ne!(raw, 0.0, "the case needs a rounded coefficient");
    assert_eq!(seams::angular_sign(&ruling), None);
    // A quarter circle's rational quadratic, homogeneous: counterclockwise.
    let w = std::f64::consts::FRAC_1_SQRT_2;
    assert_eq!(seams::angular_sign(&[[1.0, 0.0], [w, w], [0.0, 1.0]]), Some(1));
    assert_eq!(seams::angular_sign(&[[0.0, 1.0], [w, w], [1.0, 0.0]]), Some(-1));
}

/// The arcs a seam must keep clear of are widened by their rounding and by the tolerance at their
/// radius: a vertex a rounding past a ruling's angle, or a loop within the tolerance of the seam,
/// is not clear.
#[test]
fn blocked_arcs_keep_a_seam_off_by_the_tolerance() {
    let frame = seams::Perpendicular::about(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
    let tol = 1e-3;
    // A ruling at angle 0, radius 1.
    let ruling = BCurve::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[1.0, 0.0, 0.0], [1.0, 0.0, 1.0]] };
    let blocked = seams::Blocked { arcs: frame.pieces(&ruling, [0.0, 1.0], tol).iter().map(seams::Piece::blocked).collect() };
    assert!(!blocked.clear(1e-12), "a rounding off the ruling");
    assert!(!blocked.clear(0.5 * tol), "within the tolerance of the ruling");
    assert!(blocked.clear(2.0 * tol));
    // A hole's arc of radius 2 from 0.1 to 0.3 rad round the axis: clear only beyond tol / 2.
    let arc = BCurve::Circle { frame: Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: 2.0 };
    let blocked = seams::Blocked { arcs: frame.pieces(&arc, [0.1, 0.3], tol).iter().map(seams::Piece::blocked).collect() };
    assert!(!blocked.clear(0.3 + 0.25 * tol));
    assert!(blocked.clear(0.3 + 0.75 * tol / 2.0 + 0.5 * tol));
}

/// A closed rational cubic spline of two pieces, each an exact half circle of radius 1 about the
/// axis (a cylinder's rim as some exporters write it): a piece reaching half a turn has no arc of
/// its own, and its whole edge was taken to reach every angle, so a band between two such rims
/// had no angle left for its seam and the face was left out ("a band whose other loops leave its
/// seam no angle"). Halved, each part has its arc.
#[test]
fn a_piece_half_way_round_the_axis_is_halved_for_its_arcs() {
    let frame = seams::Perpendicular::about(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
    // (1, 0), (1, 2), (-1, 2), (-1, 0) with weights 1, 1/3, 1/3, 1, and the same turned half way.
    let w = 1.0 / 3.0;
    let half = |s: f64| [[s, 0.0, 0.0, 1.0], [s * w, s * 2.0 * w, 0.0, w], [-s * w, s * 2.0 * w, 0.0, w], [-s, 0.0, 0.0, 1.0]];
    let (upper, lower) = (half(1.0), half(-1.0));
    let rim = BCurve::RationalSpline {
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0],
        homogeneous: upper.iter().chain(&lower[1..]).copied().collect(),
    };
    let pieces = frame.pieces(&rim, [0.0, 2.0], 1e-6);
    assert_eq!(pieces.len(), 4, "each half halved once");
    let mut turn = 0.0;
    for p in &pieces {
        let [a, b] = p.blocked();
        assert!(b - a < PI, "an arc of {} rad", b - a);
        turn += b - a;
    }
    // The four arcs cover the turn between them (each a little wider than its quarter).
    assert!((TAU..TAU + 0.1).contains(&turn), "{turn}");
}

/// A piece that stops a little short of half a turn (a cubic from angle 0 to π − 1e-9 at radius 1,
/// as a half-turn piece of a file reads when its end angle is a rounding short): its hull is clear
/// of the axis by 5e-10 only, less than the tolerance, where the tolerance is every angle. It was
/// given an arc of its own widened by `tol / r` = 2000 rad, the whole turn, so its edge blocked
/// every angle of a band's seam ("a band whose other loops leave its seam no angle"). It has no
/// arc of its own, as a piece that reaches half a turn has none: halved, each part has.
#[test]
fn a_piece_within_the_tolerance_of_half_a_turn_is_halved_for_its_arcs() {
    let frame = seams::Perpendicular::about(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
    let tol = 1e-6;
    let short = PI - 1e-9;
    let end = [det::cos(short), det::sin(short), 0.0];
    assert!(frame.span(&[Vec3::new(1.0, 0.0, 0.0), Vec3::new(end[0], end[1], 0.0)], 0.0).is_some(), "under half a turn");
    assert!(frame.span(&[Vec3::new(1.0, 0.0, 0.0), Vec3::new(end[0], end[1], 0.0)], tol).is_none(), "within the tolerance of the axis");
    let piece =
        BCurve::Spline { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], points: vec![[1.0, 0.0, 0.0], [1.0, 1.3, 0.0], [-1.0, 1.3, 0.0], end] };
    let pieces = frame.pieces(&piece, [0.0, 1.0], tol);
    assert_eq!(pieces.len(), 2, "halved once");
    let mut turn = 0.0;
    for p in &pieces {
        let [a, b] = p.blocked();
        assert!(b - a < PI, "an arc of {} rad", b - a);
        turn += b - a;
    }
    // The two arcs cover the half turn between them (each a little wider than its part).
    assert!((short..short + 0.1).contains(&turn), "{turn}");
}

/// A control point that is not a number gives no arc (the whole turn is blocked), never one
/// that leaves it out.
#[test]
fn an_arc_of_points_not_finite_is_none() {
    let frame = seams::Perpendicular::about(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
    let points = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(f64::NAN, 1.0, 0.0), Vec3::new(0.0, 1.0, 0.0)];
    assert!(frame.span(&points, 0.0).is_none());
    assert!(frame.span(&[Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)], 0.0).is_some());
}

/// A half torus between two circular rims, closed by a planar annulus.
fn capped_torus_band(mut w: W, torus: u64) -> p21::Exchange {
    let ring = |w: &mut W, r: f64| {
        let v = w.vertex([r, 0.0, 0.0]);
        let k = w.circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
        w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"))
    };
    let (inner, outer) = (ring(&mut w, 15.0), ring(&mut w, 25.0));
    let (x, y) = (w.oe(outer, true), w.oe(inner, false));
    let (bx, by) = (w.bound(&[x], true, true), w.bound(&[y], false, true));
    let tube = w.face(&[bx, by], torus, true);
    let plane = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let (x, y) = (w.oe(outer, false), w.oe(inner, true));
    let (bx, by) = (w.bound(&[x], true, true), w.bound(&[y], false, true));
    let annulus = w.face(&[bx, by], plane, false);
    let shell = closed_shell(&mut w, &[tube, annulus]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('ring',#{shell})"));
    w.file(&[solid])
}

#[test]
fn a_half_torus_between_its_rims_gets_a_seam_round_the_tube() {
    let mut w = W::default();
    let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let torus = w.add(format!("TOROIDAL_SURFACE('',#{a},20.,5.)"));
    let s = one_solid(&capped_torus_band(w, torus));
    // The two rims and one seam, a tube half circle from the outer rim's vertex to the inner's.
    assert_eq!(counts(&s.brep), [2, 1, 2, 3, 2]);
    assert!(s.notes.iter().any(|n| n.contains("1 seam edges added")), "{:?}", s.notes);
    let seam = s.brep.edges.iter().find(|e| matches!(e.curve, solidcore_record::brep::Curve::Circle { radius, .. } if (radius - 5.0).abs() < 1e-9));
    let seam = seam.expect("a tube circle seam");
    // On the face's side: up the tube, over its top (z > 0), from angle 0 to π.
    let [t0, t1] = solidcore_ops::label::edge_curve_interval(seam).unwrap();
    assert!((t1 - t0 - std::f64::consts::PI).abs() < 1e-9, "{t0} {t1}");
    faces_away(&s.brep, 0, |p| {
        let r = det::hypot(p[0], p[1]).max(1e-9);
        [20.0 * p[0] / r, 20.0 * p[1] / r, 1.0]
    });
}

#[test]
fn a_band_on_a_spline_closed_in_both_parameters_keeps_its_face() {
    let torus = BSurface::Torus {
        frame: Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] },
        major_radius: 20.0,
        minor_radius: 5.0,
        tube_start: 0.0,
    };
    let (mut form, _) = crate::kernel::form::surface_within(&torus, [[0.0, TAU]; 2], 0.0).unwrap();
    // Modulate the tube height around the ring (1.0 at the seam u = 0, rising smoothly to 1.4 at
    // u = pi) while leaving z = 0 rims untouched so the surface stays a genuinely non-revolved
    // spline closed in both parameters rather than being recognised as a torus.
    if let BSurface::RationalSpline { homogeneous, .. } = &mut form {
        const SCALE: [f64; 9] = [1.0, 1.0, 1.2, 1.4, 1.4, 1.4, 1.2, 1.0, 1.0];
        assert_eq!(homogeneous.len(), SCALE.len());
        for (row, s) in homogeneous.iter_mut().zip(SCALE) {
            for pt in row {
                pt[2] *= s;
            }
        }
    }
    let (surface, _) = crate::write::topology::surface(&form, 0.0).unwrap();
    let mut writer = Writer::new();
    let id = GeomWriter::new(&mut writer).surface(&surface);
    let w = W { s: writer.data(), n: writer.len() as u64 };
    let solid = one_solid(&capped_torus_band(w, id));
    assert!(!solid.sheet);
    assert_eq!(counts(&solid.brep), [2, 1, 2, 3, 2]);
    assert!(matches!(solid.brep.faces[0].surface, BSurface::RationalSpline { .. }));
    // Both halves of the torus have these rims. The seam belongs to the upper half.
    let seam = solid.brep.edges.iter().find(|e| e.vertices[0] != e.vertices[1]).unwrap();
    let [a, b] = seam.interval;
    let midpoint = CurveEval::new(&seam.curve).unwrap().point(0.5 * (a + b)).unwrap();
    assert!((midpoint.z - 5.0).abs() < 1e-8, "{midpoint:?}");
}

/// A band round a spindle torus (`major` under `minor`: its tube crossing its axis, as the round
/// end of a pin), read as its tube circle revolved: between its widest circle (its vertex at
/// angle `at`) and a circle below it (its vertex at 0.3 rad), closed by a disk on each. Read,
/// validated, its faces pointing out, and its one seam (the one edge that is not a circle) on
/// the quarter line at the revolution's profile (angle 0: y = 0, x > 0), its loops split there.
fn spindle_torus_band(major: f64, minor: f64, at: f64) {
    let low = -std::f64::consts::FRAC_PI_3;
    let (r_low, z_low) = (major + minor * det::cos(low), minor * det::sin(low));
    let mut w = W::default();
    let ring = |w: &mut W, r: f64, z: f64, at: f64| {
        let x = [det::cos(at), det::sin(at), 0.0];
        let v = w.vertex([r * x[0], r * x[1], z]);
        let k = w.circle([0.0, 0.0, z], [0.0, 0.0, 1.0], x, r);
        w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"))
    };
    let (equator, lower) = (ring(&mut w, major + minor, 0.0, at), ring(&mut w, r_low, z_low, 0.3));
    let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let torus = w.add(format!("TOROIDAL_SURFACE('',#{a},{},{})", real(major), real(minor)));
    // The band lies below the equator (running −u) and above the lower circle (running +u).
    let (x, y) = (w.oe(equator, false), w.oe(lower, true));
    let (bx, by) = (w.bound(&[x], true, true), w.bound(&[y], false, true));
    let band = w.face(&[bx, by], torus, true);
    let top = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let x = w.oe(equator, true);
    let bx = w.bound(&[x], true, true);
    let top = w.face(&[bx], top, true);
    let bottom = w.plane([0.0, 0.0, z_low], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
    let x = w.oe(lower, false);
    let bx = w.bound(&[x], true, true);
    let bottom = w.face(&[bx], bottom, true);
    let shell = closed_shell(&mut w, &[band, top, bottom]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('pin end',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    assert_eq!(s.brep.faces.len(), 3);
    assert!(s.notes.iter().any(|n| n.contains("1 seam edges added")), "{:?}", s.notes);
    let seams: Vec<_> = s.brep.edges.iter().filter(|e| !matches!(e.curve, solidcore_record::brep::Curve::Circle { .. })).collect();
    assert_eq!(seams.len(), 1, "{:?}", s.brep.edges.iter().map(|e| &e.curve).collect::<Vec<_>>());
    for p in seams[0].vertices.map(|v| s.brep.vertices[v as usize].point) {
        assert!(p[1].abs() < 1e-9 * (major + minor) && p[0] > 0.0, "{p:?}");
    }
    faces_away(&s.brep, 0, |_| [0.0, 0.0, 0.5 * z_low]);
}

/// The pin end's radii, both circles' vertices off the quarter lines (at 0.5 and 0.3 rad): the
/// seam lies on the quarter line at angle 0, both circles split there. A seam at a vertex left
/// its second use past the end of the form, which starts on a quarter line.
#[test]
fn a_band_round_a_spindle_torus_gets_its_seam_on_a_quarter_line() {
    spindle_torus_band(0.84455, 1.905, 0.5);
}

/// A widest circle of radius 100 with its vertex 5e-9 rad (5e-7 mm, past the file's 1e-7 mm)
/// round from the quarter line: the vertex is off the line, and the circle is split on it that
/// close to its end, the piece left longer than the tolerance.
#[test]
fn a_spindle_torus_band_splits_its_circle_just_short_of_a_vertex_near_the_quarter_line() {
    spindle_torus_band(40.0, 60.0, 5e-9);
}

/// A spike on a disk: the part of a torus whose tube reaches its axis (major radius `major`,
/// minor radius `minor` no smaller, its centre `c`) from the circle a tube radius below `c` up
/// to the nearest point where the tube meets the axis, closed by the disk in the circle. Read,
/// validated, its faces pointing out; returns the solid and that point, the surface's pole.
fn torus_spike(c: V, major: f64, minor: f64) -> (Solid, V) {
    let (z, x) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let below = [c[0], c[1], c[2] - minor];
    let pole = [c[0], c[1], c[2] - (minor * minor - major * major).max(0.0).sqrt()];
    let mut w = W::default();
    let v = w.vertex([c[0] + major, c[1], c[2] - minor]);
    let k = w.circle(below, z, x, major);
    let rim = w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"));
    let apex = w.vertex(pole);
    let point = w.add(format!("VERTEX_LOOP('',#{apex})"));
    let point = w.add(format!("FACE_BOUND('',#{point},.T.)"));
    let a = w.axis(c, z, x);
    let torus = w.add(format!("TOROIDAL_SURFACE('',#{a},{},{})", real(major), real(minor)));
    // The torus's normal points out of its tube, into the spike: the face is its other side.
    let o = w.oe(rim, true);
    let bound = w.bound(&[o], false, true);
    let side = w.face(&[point, bound], torus, false);
    let plane = w.plane(below, z, x);
    let o = w.oe(rim, false);
    let bound = w.bound(&[o], false, true);
    let disk = w.face(&[bound], plane, false);
    let shell = closed_shell(&mut w, &[side, disk]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('spike',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    assert_eq!(counts(&s.brep), [2, 1, 2, 2, 2], "{c:?}");
    // The spike is thin at its rim: the material lies under a point of its face and over a
    // point of its disk.
    let floor = c[2] - minor;
    faces_away(&s.brep, 0, |p| if p[2] > floor + 1e-8 * minor { [p[0], p[1], floor] } else { [p[0], p[1], floor + 1e-8 * minor] });
    (s, pole)
}

#[test]
fn writing_a_cone_as_its_form_keeps_the_nurbs_surface() {
    let body = solidcore_ops::make_cone([137.3, 23.7, 17.9], 1.3, 0.0, 1.3).unwrap();
    let (record, _) = body.to_record().unwrap();
    assert!(record.faces.iter().any(|face| matches!(face.surface, BSurface::Cone { .. }) && face.nurbs.is_some()));

    let mut analytic = Writer::new();
    crate::write::topology::brep(&mut GeomWriter::new(&mut analytic), &record, "cone").unwrap();
    assert!(analytic.data().contains("CONICAL_SURFACE("));

    let mut form = Writer::new();
    crate::write::topology::brep_with_forms(&mut GeomWriter::new(&mut form), &record, "cone", |surface| matches!(surface, BSurface::Cone { .. }))
        .unwrap();
    let data = form.data();
    assert!(!data.contains("CONICAL_SURFACE("));
    assert!(data.contains("B_SPLINE_SURFACE_WITH_KNOTS("));
}

/// The end of the form of [`torus_spike`]'s face that lies nearer `pole`: its parameter along
/// the tube, whether it is the form's own end (its first or last knot), and how far the form
/// is from `pole` there, at its farthest round the axis.
fn spike_form_end(s: &Solid, pole: V) -> (f64, bool, f64) {
    let face = s.brep.faces.iter().find(|f| f.nurbs.is_some()).unwrap();
    let Some(form @ BSurface::RationalSpline { v_knots, .. }) = face.nurbs.as_deref() else { panic!("{:?}", face.nurbs) };
    let eval = SurfaceEval::new(form).unwrap();
    let [[u0, u1], [v0, v1]] = face.domain;
    let first = eval.point([u0, v0]).unwrap().dist(v3(pole)) < eval.point([u0, v1]).unwrap().dist(v3(pole));
    let (end, knot) = if first { (v0, v_knots[0]) } else { (v1, v_knots[v_knots.len() - 1]) };
    let off = (0..=8).map(|i| eval.point([u0 + (u1 - u0) * f64::from(i) / 8.0, end]).unwrap().dist(v3(pole))).fold(0.0, f64::max);
    (end, end == knot, off)
}

/// A horn torus has its major radius equal to its minor radius `r`: its tube touches its axis
/// in one point, the torus's centre. A face that reaches that point is the tube's circle
/// revolved about the axis from where the circle touches it, so its form ends on that point,
/// the surface's pole. Whether the circle touches is the torus's two radii being equal. Worked
/// out from the circle's centre, with the torus off the origin, it came out a few units in the
/// last place either side: read as a miss, the face was refused ("a face around an open
/// surface of revolution with one bound"); read as a crossing, its form ended 5e-8 of a quarter
/// short of the pole and the kernel's check refused the body. The solid has the volume under
/// the tube's quarter arc, π r³ (5/3 − π/2).
#[test]
fn a_horn_torus_face_to_its_pole_has_a_form_that_ends_on_the_pole() {
    let r: f64 = 1.3;
    for c in [[0.0; 3], [137.3, 23.7, 17.9], [44.58, -23.18, 17.91], [3.3, 3.3, 3.3], [1e3, 1e3, 1e3], [0.0, 0.0, 1e6]] {
        let (s, pole) = torus_spike(c, r, r);
        assert_eq!(pole, c);
        let (_, on_end, off) = spike_form_end(&s, pole);
        assert!(on_end, "{c:?}: the form ends on the pole");
        assert!(off <= 1e-12 * (1.0 + v3(c).len()), "{c:?}: {off}");
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
        assert!(body.is_manifold_solid().unwrap(), "{c:?}");
        let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{c:?}: {report}");
        assert_eq!(body.check_solid(), Ok(()), "{c:?}");
        let volume = PI * det::powi(r, 3) * (5.0 / 3.0 - 0.5 * PI);
        let mass = body.mass_properties(1e-6).unwrap();
        assert!((mass.volume - volume).abs() < 1e-5 * volume, "{c:?}: {} vs {volume}", mass.volume);
    }
}

/// A spindle torus whose tube crosses its axis by 1e-9 (its minor radius that much over its
/// major radius) is no horn torus, however far from the origin it sits: its face's form ends
/// where the tube crosses the axis, 5.1e-5 below the torus's centre, not on the centre.
#[test]
fn a_spindle_torus_a_hair_from_a_horn_ends_its_form_where_its_tube_crosses_the_axis() {
    let (major, minor): (f64, f64) = (1.3, 1.3 + 1e-9);
    for c in [[0.0; 3], [137.3, 23.7, 17.9], [0.0, 0.0, 1e4]] {
        let (s, pole) = torus_spike(c, major, minor);
        assert!((c[2] - pole[2] - 5.1e-5).abs() < 1e-6, "{pole:?}");
        let (_, on_end, off) = spike_form_end(&s, pole);
        assert!(on_end, "{c:?}: the form ends on the pole");
        assert!(off <= 1e-9 * (1.0 + v3(c).len()), "{c:?}: {off}");
    }
}

/// A quarter turn about z of the inner sheet of a spindle torus (`R = 3`, `r = 8`: its meridian
/// the circle about (−3, 0), on the far side of the axis), from z = −2 to 2, closed by two flats
/// through the axis and two square to it. The meridian is `ρ(z) = √(64 − z²) − 3` out from the
/// axis. On this sheet ∂u × ∂v points towards the axis, so the curved face of the solid, facing
/// away from it, has `.F.`; `same_sense` is what the file says.
fn barrel_quarter(same_sense: bool) -> Solid {
    barrel_cut(false, same_sense, false)
}

/// [`barrel_quarter`], or with `rest` the whole inner sheet with that quarter cut out of it: the
/// same edges, every face running them the other way, and the flats facing into the quarter. Its
/// curved face faces away from the axis too. With `hollow` the solid is a cavity in a cube of
/// side 20 about the origin.
#[allow(clippy::disallowed_methods, reason = "the quarter's radius, worked out apart from the reader")]
fn barrel_cut(rest: bool, same_sense: bool, hollow: bool) -> Solid {
    let (big, small, h) = (3.0_f64, 8.0_f64, 2.0_f64);
    let rho = (small * small - h * h).sqrt() - big;
    let mut w = W::default();
    let points = [[0.0, 0.0, -h], [0.0, 0.0, h], [rho, 0.0, -h], [rho, 0.0, h], [0.0, rho, -h], [0.0, rho, h]];
    let [a0, a1, b0, b1, c0, c1] = points.map(|p| (w.vertex(p), p));
    let axis_line = w.line_edge(a0, a1, true, 1.0);
    let (low_b, high_b) = (w.line_edge(a0, b0, true, 1.0), w.line_edge(a1, b1, true, 1.0));
    let (low_c, high_c) = (w.line_edge(a0, c0, true, 1.0), w.line_edge(a1, c1, true, 1.0));
    let mut arc = |from: (u64, V), to: (u64, V), centre: V, z: V, x: V, r: f64| {
        let k = w.circle(centre, z, x, r);
        w.add(format!("EDGE_CURVE('',#{},#{},#{k},.T.)", from.0, to.0))
    };
    let low_arc = arc(b0, c0, [0.0, 0.0, -h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], rho);
    let high_arc = arc(b1, c1, [0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], rho);
    let side_b = arc(b0, b1, [-big, 0.0, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0], small);
    let side_c = arc(c0, c1, [0.0, -big, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], small);
    let placement = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let torus = w.add(format!("TOROIDAL_SURFACE('',#{placement},{},{})", real(big), real(small)));
    let top = w.plane([0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let bottom = w.plane([0.0, 0.0, -h], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
    let at_b = w.plane([0.0; 3], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
    let at_c = w.plane([0.0; 3], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let faces = [
        (torus, same_sense, vec![(low_arc, true), (side_c, true), (high_arc, false), (side_b, false)]),
        (top, true, vec![(high_b, true), (high_arc, true), (high_c, false)]),
        (bottom, true, vec![(low_c, true), (low_arc, false), (low_b, false)]),
        (at_b, true, vec![(low_b, true), (side_b, true), (high_b, false), (axis_line, false)]),
        (at_c, true, vec![(axis_line, true), (high_c, true), (side_c, false), (low_c, false)]),
    ];
    let faces: Vec<u64> = faces
        .into_iter()
        .map(|(surface, sense, mut path)| {
            let mut sense = sense;
            if rest {
                path = path.into_iter().rev().map(|(e, forward)| (e, !forward)).collect();
                sense = if surface == torus { sense } else { !sense };
            }
            let oes: Vec<u64> = path.into_iter().map(|(e, forward)| w.oe(e, forward)).collect();
            let bound = w.bound(&oes, true, true);
            w.face(&[bound], surface, sense)
        })
        .collect();
    let shell = closed_shell(&mut w, &faces);
    let solid = if hollow {
        let cube = box_faces(&mut w, [-10.0; 3], [10.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
        let outer = closed_shell(&mut w, &cube);
        let void = w.add(format!("ORIENTED_CLOSED_SHELL('',*,#{shell},.F.)"));
        w.add(format!("BREP_WITH_VOIDS('',#{outer},(#{void}))"))
    } else {
        w.add(format!("MANIFOLD_SOLID_BREP('barrel',#{shell})"))
    };
    one_solid(&w.file(&[solid]))
}

/// The volume of the quarter of [`barrel_quarter`]: a quarter turn of `ρ(z)² / 2`,
/// `V = π/4 ∫ (√(64 − z²) − 3)² dz` over −2…2, where `∫ (64 − z² + 9) dz = 292 − 16/3` and
/// `∫ √(64 − z²) dz = 2√60 + 64 asin(1/4)`.
#[allow(clippy::disallowed_methods, reason = "the closed form of the volume, worked out apart from the reader")]
fn barrel_quarter_volume() -> f64 {
    std::f64::consts::FRAC_PI_4 * (292.0 - 16.0 / 3.0 - 6.0 * (2.0 * 60.0_f64.sqrt() + 64.0 * 0.25_f64.asin()))
}

/// The volume of the whole inner sheet of [`barrel_quarter`]'s torus, from pole to pole at
/// `z = ∓√55`: `π ∫ (√(64 − z²) − 3)² dz = π (274 √55 / 3 − 384 asin(√55 / 8))`.
#[allow(clippy::disallowed_methods, reason = "the closed form of the volume, worked out apart from the reader")]
fn whole_barrel_volume() -> f64 {
    let a = 55.0_f64.sqrt();
    std::f64::consts::PI * (274.0 / 3.0 * a - 384.0 * (a / 8.0).asin())
}

/// The volume of `s`'s body, to a part in a million.
fn volume_of(s: &Solid) -> f64 {
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
    body.mass_properties(1e-6).unwrap().volume
}

/// The whole barrel with a quarter of it cut out, its flag written correctly, has flats beside its
/// curved face as a patch does, and encloses a positive volume as it stands: the whole barrel less
/// the quarter. As a cavity it is taken from the cube's 8000 mm³; so is the quarter, with its flag
/// written either way.
#[test]
fn the_rest_of_a_spindle_torus_beside_flats_stays_the_rest_of_it() {
    let (quarter, whole) = (barrel_quarter_volume(), whole_barrel_volume());
    let cases = [
        (true, false, false, whole - quarter),
        (true, false, true, 8000.0 - (whole - quarter)),
        (false, false, true, 8000.0 - quarter),
        (false, true, true, 8000.0 - quarter),
    ];
    for (rest, same_sense, hollow, exact) in cases {
        let s = barrel_cut(rest, same_sense, hollow);
        let case = (rest, same_sense, hollow);
        assert_eq!(s.brep.faces.len(), if hollow { 11 } else { 5 }, "{case:?}");
        assert_eq!(s.notes.iter().any(|n| n.contains("outside of their loops")), rest, "{case:?}: {:?}", s.notes);
        let volume = volume_of(&s);
        assert!((volume - exact).abs() < 1e-6 * exact, "{case:?}: {volume} vs {exact}");
    }
}

/// The whole barrel of [`barrel_quarter`] cut off by the plane `x = 4·side` for each of `sides`
/// (±1), its flag written correctly. Each rim is the torus's section, `ρ² = 16 + y²`, one closed
/// cubic spline of 192 Bézier spans with the section's points and tangents at the spans' ends
/// (within 2e-8 mm of it), by the angle `t` about the flat's middle. Such an edge has no closed
/// pcurve on the torus's face, so the file is read with a kernel to make it.
#[allow(clippy::disallowed_methods, reason = "the section's points and tangents, worked out apart from the reader")]
fn barrel_with_flats(sides: &[f64]) -> Solid {
    const SPANS: u32 = 192;
    let d = 4.0_f64;
    let point_and_tangent = |side: f64, t: f64| -> (V, V) {
        let (sin, cos) = t.sin_cos();
        let rho = |r: f64| (d * d + (r * cos).powi(2)).sqrt();
        // The section's radius at this angle: (ρ + 3)² + z² = 64 grows with it.
        let (mut lo, mut hi) = (0.0_f64, 8.0_f64);
        for _ in 0..100 {
            let r = 0.5 * (lo + hi);
            if (rho(r) + 3.0).powi(2) + (r * sin).powi(2) < 64.0 {
                lo = r;
            } else {
                hi = r;
            }
        }
        let (r, p) = (lo, rho(lo));
        let by_r = 2.0 * (p + 3.0) * r * cos * cos / p + 2.0 * r * sin * sin;
        let by_t = -2.0 * (p + 3.0) * r * r * cos * sin / p + 2.0 * r * r * sin * cos;
        let turn = -by_t / by_r;
        ([side * d, side * r * cos, r * sin], [0.0, side * (turn * cos - r * sin), turn * sin + r * cos])
    };
    let mut w = W::default();
    let (mut faces, mut holes) = (Vec::new(), Vec::new());
    for &side in sides {
        let step = std::f64::consts::TAU / f64::from(SPANS);
        let (start, _) = point_and_tangent(side, 0.0);
        let mut points = vec![w.pt(start)];
        for k in 0..SPANS {
            let (p, dp) = point_and_tangent(side, step * f64::from(k));
            let (q, dq) = point_and_tangent(side, step * f64::from((k + 1) % SPANS));
            let third = step / 3.0;
            points.push(w.pt([p[0], p[1] + third * dp[1], p[2] + third * dp[2]]));
            points.push(w.pt([q[0], q[1] - third * dq[1], q[2] - third * dq[2]]));
            points.push(w.pt(q));
        }
        let multiplicities: Vec<&str> = (0..=SPANS).map(|i| if i == 0 || i == SPANS { "4" } else { "3" }).collect();
        let knots: Vec<String> = (0..=SPANS).map(|i| real(f64::from(i))).collect();
        let curve = w.add(format!(
            "B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.T.,.F.,({}),({}),.UNSPECIFIED.)",
            list(&points),
            multiplicities.join(","),
            knots.join(",")
        ));
        let vertex = w.vertex(start);
        let rim = w.add(format!("EDGE_CURVE('',#{vertex},#{vertex},#{curve},.T.)"));
        let along = w.oe(rim, true);
        let bound = w.bound(&[along], true, true);
        let plane = w.plane([side * d, 0.0, 0.0], [side, 0.0, 0.0], [0.0, 1.0, 0.0]);
        faces.push(w.face(&[bound], plane, true));
        let back = w.oe(rim, false);
        holes.push(w.bound(&[back], holes.is_empty(), true));
    }
    let placement = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let torus = w.add(format!("TOROIDAL_SURFACE('',#{placement},{},{})", real(3.0), real(8.0)));
    faces.push(w.face(&holes, torus, false));
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('barrel with flats',#{shell})"));
    one_solid_with(&w.file(&[solid]), &KernelTrims)
}

/// A barrel with a flat on one side, or on two, is the whole barrel less what each plane `x = ±4`
/// takes off. At height `z` that is the segment of the circle of radius `ρ(z)` beyond 4,
/// `ρ² acos(4 / ρ) − 4 √(ρ² − 16)`, over `|z| < √15` (where `ρ > 4`). With `z = √15 sin φ` the
/// integrand is smooth in `φ`, and Simpson's rule gives 18.724 625 5 mm³.
#[test]
#[allow(clippy::disallowed_methods, reason = "the closed form of the volume, worked out apart from the reader")]
fn a_spindle_torus_cut_by_flats_is_read_as_the_rest_of_it() {
    let half = 15.0_f64.sqrt();
    let segment = |phi: f64| {
        let z = half * phi.sin();
        let rho = ((64.0 - z * z).sqrt() - 3.0).max(4.0);
        (rho * rho * (4.0 / rho).acos() - 4.0 * (rho * rho - 16.0).sqrt()) * half * phi.cos()
    };
    let n = 400_u32;
    let step = std::f64::consts::PI / f64::from(n);
    let weight = |i: u32| match i {
        i if i == 0 || i == n => 1.0,
        i if i % 2 == 1 => 4.0,
        _ => 2.0,
    };
    let cut: f64 = (0..=n).map(|i| weight(i) * segment(-std::f64::consts::FRAC_PI_2 + step * f64::from(i))).sum::<f64>() * step / 3.0;
    for sides in [&[1.0][..], &[1.0, -1.0]] {
        let s = barrel_with_flats(sides);
        assert_eq!(s.brep.faces.len(), sides.len() + 1, "{sides:?}");
        assert!(s.notes.iter().any(|n| n.contains("outside of their loops")), "{sides:?}: {:?}", s.notes);
        let exact = whole_barrel_volume() - cut * sides.len() as f64;
        let volume = volume_of(&s);
        assert!((volume - exact).abs() < 1e-6 * exact, "{sides:?}: {volume} vs {exact}");
    }
}

/// A face on a spindle torus's inner sheet whose `same_sense` takes the normal out of the tube
/// runs clockwise about ∂u × ∂v, as the outside of its loop would, and the flats beside it agree
/// with the loop either way: it is the patch, turned over, not the rest of the sheet. The volume is
/// a quarter turn of `ρ(z)² / 2`: `V = π/4 ∫ (√(64 − z²) − 3)² dz` over −2…2, where
/// `∫ (64 − z² + 9) dz = 292 − 16/3` and `∫ √(64 − z²) dz = 2√60 + 64 asin(1/4)`.
#[test]
#[allow(clippy::disallowed_methods, reason = "the closed form of the volume, worked out apart from the reader")]
fn a_patch_of_a_spindle_torus_with_its_sense_from_out_of_the_tube_is_not_its_outside() {
    let exact = std::f64::consts::FRAC_PI_4 * (292.0 - 16.0 / 3.0 - 6.0 * (2.0 * 60.0_f64.sqrt() + 64.0 * 0.25_f64.asin()));
    for same_sense in [false, true] {
        let s = barrel_quarter(same_sense);
        assert_eq!(s.brep.faces.len(), 5, "{same_sense}");
        assert_eq!(s.notes.iter().any(|n| n.contains("1 faces turned over")), same_sense, "{:?}", s.notes);
        assert!(!s.notes.iter().any(|n| n.contains("outside of their loops")), "{:?}", s.notes);
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
        let volume = body.mass_properties(1e-6).unwrap().volume;
        assert!((volume - exact).abs() < 1e-6 * exact, "{same_sense}: {volume} vs {exact}");
    }
}

/// One full horn torus (`R = r`) face written into `w`: a `TOROIDAL_SURFACE` (or
/// `DEGENERATE_TOROIDAL_SURFACE` when `degenerate` is true) bounded by a meridian circle at
/// longitude `meridian_angle` and, when `parallel_angle` is `Some(w)`, the parallel circle at
/// tube angle `w` (`(-meridian, +parallel, +meridian, -parallel)`, the standard STEP 2-seam
/// torus loop of #21218); when `parallel_angle` is `None`, bounded by the meridian slit alone
/// starting at tube angle `start_tube` (`PI` starts at the pinch pole).
fn full_horn_torus_face(
    w: &mut W,
    origin: V,
    axis: V,
    ref_dir: V,
    r: f64,
    meridian_angle: f64,
    parallel_angle: Option<f64>,
    start_tube: f64,
    degenerate: bool,
    same_sense: bool,
) -> u64 {
    let z = v3(axis).normalized().unwrap();
    let x0 = v3(ref_dir);
    let x = (x0 - z * x0.dot(z)).normalized().unwrap();
    let y = z.cross(x);
    let arr = |u: Vec3| [u.x, u.y, u.z];
    let o = v3(origin);

    let (su, cu) = det::sin_cos(meridian_angle);
    let radial = x * cu + y * su;
    let tangent = z.cross(radial);

    let tube_angle = parallel_angle.unwrap_or(start_tube);
    let (sw, cw) = det::sin_cos(tube_angle);
    let p_start = o + radial * (r * (1.0 + cw)) + z * (r * sw);
    let v_start = w.vertex(arr(p_start));

    let m_ref = radial * cw + z * sw;
    let c_meridian = w.circle(arr(o + radial * r), arr(-tangent), arr(m_ref), r);
    let e_meridian = w.add(format!("EDGE_CURVE('',#{v_start},#{v_start},#{c_meridian},.T.)"));

    let oes = if parallel_angle.is_some() {
        let p_radius = r * (1.0 + cw);
        let c_parallel = w.circle(arr(o + z * (r * sw)), arr(z), arr(radial), p_radius);
        let e_parallel = w.add(format!("EDGE_CURVE('',#{v_start},#{v_start},#{c_parallel},.T.)"));
        vec![w.oe(e_meridian, false), w.oe(e_parallel, true), w.oe(e_meridian, true), w.oe(e_parallel, false)]
    } else {
        vec![w.oe(e_meridian, false), w.oe(e_meridian, true)]
    };

    let bound = w.bound(&oes, true, true);
    let placement = w.axis(origin, arr(z), arr(x));
    let surface = if degenerate {
        w.add(format!("DEGENERATE_TOROIDAL_SURFACE('',#{placement},{},{},.T.)", real(r), real(r)))
    } else {
        w.add(format!("TOROIDAL_SURFACE('',#{placement},{},{})", real(r), real(r)))
    };
    w.face(&[bound], surface, same_sense)
}

fn check_horn_torus_solid(s: &Solid, r: f64, expected_counts: [usize; 5], label: &str) {
    assert!(!s.sheet, "{label}: expected solid, got sheet");
    assert_eq!(counts(&s.brep), expected_counts, "{label}");
    solidcore_ops::record_check::validate(&s.brep).unwrap_or_else(|e| panic!("{label}: validate: {e}"));
    solidcore_ops::record_check::agreement(&s.brep).unwrap_or_else(|e| panic!("{label}: agreement: {e}"));
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap_or_else(|e| panic!("{label}: from_record: {e}"));
    assert!(body.is_manifold_solid().unwrap(), "{label}: not manifold solid");
    assert_eq!(body.check_solid(), Ok(()), "{label}: check_solid failed");
    let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{label}: {report}");
    let exact_vol = 2.0 * PI * PI * r * r * r;
    let exact_area = 4.0 * PI * PI * r * r;
    let mass = body.mass_properties(1e-6).unwrap_or_else(|e| panic!("{label}: mass: {e}"));
    assert!((mass.volume - exact_vol).abs() < 1e-6 * exact_vol, "{label}: volume {} vs {exact_vol}", mass.volume);
    assert!((mass.area - exact_area).abs() < 1e-6 * exact_area, "{label}: area {} vs {exact_area}", mass.area);
}

/// #21218: a full horn torus (`TOROIDAL_SURFACE` or `DEGENERATE_TOROIDAL_SURFACE` with `R = r`,
/// one face bounded by its meridian and a parallel seam such as the outer equator) imports as a
/// valid manifold solid matching the closed-form volume `2 π² r³` and surface area `4 π² r²`,
/// rather than failing with `topology::Brep::face: face 0 not found` or importing with wrong volume.
#[test]
fn a_full_horn_torus_with_meridian_and_equator_imports_as_a_valid_solid() {
    let cases = [
        ("origin R=r=5 tol=2e-5", [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 5.0, 0.0, 0.0, false, 2e-5),
        ("tilted off-origin", [17.3, -9.4, 5.2], [1.0, 2.0, 3.0], [2.0, -1.0, 0.0], 5.0, 0.0, 0.0, false, 1e-7),
        ("meridian off ref_direction", [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 5.0, 0.7, 0.0, false, 1e-7),
        ("parallel at top circle", [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 5.0, 0.0, std::f64::consts::FRAC_PI_2, false, 1e-7),
        ("parallel near pinch pole", [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 5.0, 0.7, 3.0, false, 1e-7),
        ("degenerate toroidal surface", [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 5.0, 0.0, 0.0, true, 2e-5),
    ];
    for (label, origin, axis, ref_dir, r, lon, par, degen, tol) in cases {
        let mut w = W::default();
        let f = full_horn_torus_face(&mut w, origin, axis, ref_dir, r, lon, Some(par), 0.0, degen, true);
        let shell = closed_shell(&mut w, &[f]);
        let solid = w.add(format!("MANIFOLD_SOLID_BREP('Ring',#{shell})"));
        let ex = w.file_with_uncertainty(&[solid], tol);
        let res = read_solids(&ex);
        assert!(res.failures.is_empty(), "{label}: {:?}", res.failures);
        let s = res.solids.into_iter().next().unwrap_or_else(|| panic!("{label}: no solid"));
        check_horn_torus_solid(&s, r, [2, 1, 1, 2, 2], label);
    }
}

/// #21218: a full horn torus bounded by its meridian slit alone (starting at the outer equator
/// or starting at the pinch pole) also imports as a valid manifold solid with closed-form volume.
#[test]
fn a_full_horn_torus_with_meridian_slit_only_imports_as_a_valid_solid() {
    for (label, start_tube, expected_counts) in
        [("equator start", 0.0, [2, 1, 1, 2, 2]), ("off-grid start", 0.3, [2, 1, 1, 2, 2]), ("pole start", PI, [2, 1, 1, 1, 1])]
    {
        let mut w = W::default();
        let f = full_horn_torus_face(&mut w, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 5.0, 0.4, None, start_tube, false, true);
        let shell = closed_shell(&mut w, &[f]);
        let solid = w.add(format!("MANIFOLD_SOLID_BREP('Ring',#{shell})"));
        let res = read_solids(&w.file(&[solid]));
        assert!(res.failures.is_empty(), "{label}: {:?}", res.failures);
        let s = res.solids.into_iter().next().unwrap_or_else(|| panic!("{label}: no solid"));
        check_horn_torus_solid(&s, 5.0, expected_counts, label);
    }
}

/// #21218: a full horn torus as an inward-facing cavity inside a cube subtracts `2 π² r³` from
/// the cube's volume.
#[test]
fn a_full_horn_torus_void_inside_a_cube_subtracts_its_closed_form_volume() {
    let mut w = W::default();
    let outer_faces = box_faces(&mut w, [-20.0; 3], [20.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
    let outer = closed_shell(&mut w, &outer_faces);
    let void_face = full_horn_torus_face(&mut w, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 5.0, 0.0, Some(0.0), 0.0, false, false);
    let inner = closed_shell(&mut w, &[void_face]);
    let void = w.add(format!("ORIENTED_CLOSED_SHELL('',*,#{inner},.T.)"));
    let solid = w.add(format!("BREP_WITH_VOIDS('BlockWithHornVoid',#{outer},(#{void}))"));
    let res = read_solids(&w.file(&[solid]));
    assert!(res.failures.is_empty(), "{:?}", res.failures);
    let s = res.solids.into_iter().next().unwrap();
    assert!(!s.sheet);
    solidcore_ops::record_check::validate(&s.brep).unwrap();
    solidcore_ops::record_check::agreement(&s.brep).unwrap();
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
    assert!(body.is_manifold_solid().unwrap());
    assert_eq!(body.check_solid(), Ok(()));
    let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    let exact_vol = det::powi(40.0_f64, 3) - 2.0 * PI * PI * det::powi(5.0_f64, 3);
    let mass = body.mass_properties(1e-6).unwrap();
    assert!((mass.volume - exact_vol).abs() < 1e-6 * exact_vol, "{} vs {exact_vol}", mass.volume);
}

/// A quarter elbow: a torus face winding round its tube between two tube circles (at u = 0 and
/// u = π/2), closed by the two disks they bound. The tube face gets a seam round the axis at a
/// vertex's angle round the tube, as a band round the axis gets one round the tube.
#[test]
fn a_quarter_elbow_gets_a_seam_round_the_axis() {
    let mut w = W::default();
    // The tube circle at u = 0 (in the plane y = 0, about (20, 0, 0)) and at u = π/2 (x = 0).
    let ring = |w: &mut W, c: V, n: V, x: V| {
        let v = w.vertex([c[0] + 5.0 * x[0], c[1] + 5.0 * x[1], c[2] + 5.0 * x[2]]);
        let k = w.circle(c, n, x, 5.0);
        w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"))
    };
    // Each circle runs with the torus's v about its normal −(the tube's direction there).
    let start = ring(&mut w, [20.0, 0.0, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
    let end = ring(&mut w, [0.0, 20.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let torus = w.add(format!("TOROIDAL_SURFACE('',#{a},20.,5.)"));
    // The face lies to the left of its loops in (u, v): from u = 0 it runs −v, from π/2 +v.
    let (x, y) = (w.oe(start, false), w.oe(end, true));
    let (bx, by) = (w.bound(&[x], true, true), w.bound(&[y], false, true));
    let tube = w.face(&[bx, by], torus, true);
    // The end disks, facing out of the elbow: −y at its start, −x at its end.
    let p0 = w.plane([20.0, 0.0, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
    let x = w.oe(start, true);
    let bx = w.bound(&[x], true, true);
    let d0 = w.face(&[bx], p0, true);
    let p1 = w.plane([0.0, 20.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let x = w.oe(end, false);
    let bx = w.bound(&[x], true, true);
    let d1 = w.face(&[bx], p1, true);
    let shell = closed_shell(&mut w, &[tube, d0, d1]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('elbow',#{shell})"));
    let r = read_solids(&w.file(&[solid]));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    let s = r.solids.into_iter().next().unwrap();
    solidcore_ops::record_check::validate(&s.brep).unwrap();
    solidcore_ops::record_check::agreement(&s.brep).unwrap();
    assert!(s.notes.iter().any(|n| n.contains("1 seam edges added")), "{:?}", s.notes);
    // The seam: a circle about the axis (centred on it), a quarter turn long.
    let seam = s.brep.edges.iter().find(
        |e| matches!(&e.curve, solidcore_record::brep::Curve::Circle { frame, .. } if frame.origin[0].abs() < 1e-9 && frame.origin[1].abs() < 1e-9),
    );
    let [t0, t1] = solidcore_ops::label::edge_curve_interval(seam.expect("a seam about the axis")).unwrap();
    assert!((t1 - t0 - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "{t0} {t1}");
}

/// A quarter elbow (ring radius 10, tube radius 6, from u = π/2 to π) with a branch of radius 3
/// entering it at the outside of the bend, along −x about the line y = 10, z = 0, to a flat end at
/// x = −20. The end circles' vertices are at the tube angles `start` and `end`.
fn branched_elbow(start: f64, end: f64) -> p21::Exchange {
    use std::f64::consts::TAU;
    let mut w = W::default();
    let ring = |w: &mut W, c: V, n: V, x: V, at: V| {
        let v = w.vertex(at);
        let k = w.circle(c, n, x, 6.0);
        w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"))
    };
    let (s, c) = (det::sin(start), det::cos(start));
    let a = ring(&mut w, [-10.0, 0.0, 0.0], [0.0, -1.0, 0.0], [-c, 0.0, s], [-10.0 - 6.0 * c, 0.0, 6.0 * s]);
    let (s, c) = (det::sin(end), det::cos(end));
    let e = ring(&mut w, [0.0, 10.0, 0.0], [1.0, 0.0, 0.0], [0.0, c, s], [0.0, 10.0 + 6.0 * c, 6.0 * s]);
    // Where the branch meets the torus: y = 10 + 3 cos t, z = 3 sin t, and on the torus's outer
    // half x = −√((10 + √(36 − z²))² − y²). Written as cubic Hermite pieces, each off the curve
    // by less than a millionth of a millimetre.
    let at = |t: f64| {
        let (y, z) = (10.0 + 3.0 * det::cos(t), 3.0 * det::sin(t));
        let across = (36.0 - z * z).sqrt();
        let x = -((10.0 + across) * (10.0 + across) - y * y).sqrt();
        let (dy, dz) = (-z, y - 10.0);
        let dx = ((10.0 + across) * (-z * dz / across) - y * dy) / x;
        ([x, y, z], [dx, dy, dz])
    };
    const PIECES: u32 = 96;
    let h = TAU / f64::from(PIECES);
    let mut poles = vec![at(0.0).0];
    let mut knots = Vec::new();
    for i in 0..PIECES {
        let (p, dp) = at(f64::from(i) * h);
        let (q, dq) = at(f64::from((i + 1) % PIECES) * h);
        poles.push([0, 1, 2].map(|k| p[k] + h / 3.0 * dp[k]));
        poles.push([0, 1, 2].map(|k| q[k] - h / 3.0 * dq[k]));
        knots.push(real(f64::from(i) * h));
    }
    poles.push(at(0.0).0);
    knots.push(real(TAU));
    let v = w.vertex(at(0.0).0);
    let poles: Vec<u64> = poles.into_iter().map(|p| w.pt(p)).collect();
    let mults: Vec<&str> = (0..=PIECES).map(|i| if i == 0 || i == PIECES { "4" } else { "2" }).collect();
    let spline = w.add(format!(
        "B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.T.,.F.,({}),({}),.UNSPECIFIED.)",
        list(&poles),
        mults.join(","),
        knots.join(",")
    ));
    let branch = w.add(format!("EDGE_CURVE('',#{v},#{v},#{spline},.T.)"));
    let v = w.vertex([-20.0, 10.0, 3.0]);
    let k = w.circle([-20.0, 10.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], 3.0);
    let cap = w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"));
    let bound = |w: &mut W, edge: u64, way: bool| {
        let o = w.oe(edge, way);
        w.bound(&[o], false, true)
    };
    let ax = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let torus = w.add(format!("TOROIDAL_SURFACE('',#{ax},10.,6.)"));
    let bounds = [bound(&mut w, a, false), bound(&mut w, branch, true), bound(&mut w, e, false)];
    let tube = w.face(&bounds, torus, true);
    let p0 = w.plane([-10.0, 0.0, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
    let b0 = bound(&mut w, a, true);
    let d0 = w.face(&[b0], p0, true);
    let p1 = w.plane([0.0, 10.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let b1 = bound(&mut w, e, true);
    let d1 = w.face(&[b1], p1, true);
    let ax = w.axis([-20.0, 10.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let cylinder = w.add(format!("CYLINDRICAL_SURFACE('',#{ax},3.)"));
    let bounds = [bound(&mut w, branch, false), bound(&mut w, cap, false)];
    let pipe = w.face(&bounds, cylinder, true);
    let p2 = w.plane([-20.0, 10.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let b2 = bound(&mut w, cap, true);
    let d2 = w.face(&[b2], p2, true);
    let shell = closed_shell(&mut w, &[tube, d0, d1, pipe, d2]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('pipe',#{shell})"));
    w.file_with_uncertainty(&[solid], 1e-5)
}

/// A torus face's seam round its axis stays off the holes in it, wherever its end circles start:
/// the branch's hole takes the tube angles within π/6 of the outside of the bend (3 = 6 sin π/6).
///
/// The volume is the quarter torus, (π/2)·10·π·6² = 180π², and the branch outside it: over the
/// branch's section, y = 10 + a and z = b with a² + b² ≤ 9, the length from x = −20 to the torus,
/// 20 − √((10 + √(36 − b²))² − (10 + a)²). Summed below at midpoints with a = 3 sin α, which
/// keeps the integrand smooth to the disk's rim.
#[test]
fn a_torus_seam_stays_off_a_branch_at_the_outside_of_the_bend() {
    use std::f64::consts::{FRAC_PI_2, PI};
    const STEPS: u32 = 400;
    let mut outside = 0.0;
    for i in 0..STEPS {
        let alpha = -FRAC_PI_2 + (f64::from(i) + 0.5) * PI / f64::from(STEPS);
        let (a, half) = (3.0 * det::sin(alpha), 3.0 * det::cos(alpha));
        let mut column = 0.0;
        for j in 0..STEPS {
            let b = -half + (f64::from(j) + 0.5) * 2.0 * half / f64::from(STEPS);
            let across = 10.0 + (36.0 - b * b).sqrt();
            column += 20.0 - (across * across - (10.0 + a) * (10.0 + a)).sqrt();
        }
        // da = half dα, db = 2 half / STEPS.
        outside += column * (2.0 * half / f64::from(STEPS)) * half * (PI / f64::from(STEPS));
    }
    let volume = 180.0 * PI * PI + outside;
    // Degrees round the tube, 0 the outside of the bend: the circles start there (the first
    // two inside the hole's angles), a quarter turn off, inside the bend, and one of each.
    for (start, end) in [(0.0, 0.0), (20.0, -25.0), (90.0, 90.0), (180.0, 180.0), (0.0, 90.0), (0.0, 180.0)] {
        let ex = branched_elbow(f64::to_radians(start), f64::to_radians(end));
        let r = read_solids(&ex);
        assert!(r.failures.is_empty(), "{start} {end}: {:?}", r.failures);
        let s = r.solids.into_iter().next().unwrap();
        assert!(!s.sheet && s.brep.faces.len() == 5, "{start} {end}: {:?}", s.notes);
        solidcore_ops::record_check::validate(&s.brep).unwrap();
        solidcore_ops::record_check::agreement(&s.brep).unwrap();
        let (measured, check) = volume_and_check(&s);
        assert!(check.is_valid(), "{start} {end}: {check}");
        assert!((measured - volume).abs() < 1e-3, "{start} {end}: {measured} vs {volume}");
    }
}

/// A torus band (ring radius 10, tube radius 6) between the tube circle at u = 90° and a rim
/// that runs round the tube at u = 170°, save from v = 0 to 90°, where it steps back to 150°
/// along the circles about the axis at those two tube angles. The vertices at (170°, 0) and
/// (90°, 0) line up, but a seam between them runs along the step: it starts at u = 150° instead.
///
/// The area is r ∫∫ (R + r cos v) du dv: the whole band, 6 · (4π/9) · 20π, less the step's
/// 6 · (π/9) · ∫₀^(π/2) (10 + 6 cos v) dv = 6 · (π/9) · (5π + 6), which is 50π² − 4π.
#[test]
fn a_torus_seam_does_not_run_along_a_step_in_its_rim() {
    use std::f64::consts::PI;
    let at = |u: f64, v: f64| {
        let (u, v) = (u.to_radians(), v.to_radians());
        let across = 10.0 + 6.0 * det::cos(v);
        [across * det::cos(u), across * det::sin(u), 6.0 * det::sin(v)]
    };
    let mut w = W::default();
    // The circle round the tube at longitude `u`, and the circle about the axis at tube angle
    // `v`, each growing with its own angle.
    let tube = |w: &mut W, u: f64, a: u64, b: u64| {
        let (s, c) = (det::sin(u.to_radians()), det::cos(u.to_radians()));
        let k = w.circle([10.0 * c, 10.0 * s, 0.0], [s, -c, 0.0], [c, s, 0.0], 6.0);
        w.add(format!("EDGE_CURVE('',#{a},#{b},#{k},.T.)"))
    };
    let ring = |w: &mut W, v: f64, a: u64, b: u64| {
        let v = v.to_radians();
        let k = w.circle([0.0, 0.0, 6.0 * det::sin(v)], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 10.0 + 6.0 * det::cos(v));
        w.add(format!("EDGE_CURVE('',#{a},#{b},#{k},.T.)"))
    };
    let [p, q, m, n, o, f, g] =
        [(170.0, 0.0), (150.0, 0.0), (150.0, 45.0), (150.0, 90.0), (170.0, 90.0), (90.0, 0.0), (90.0, 45.0)].map(|(u, v)| w.vertex(at(u, v)));
    let step_low = ring(&mut w, 0.0, q, p);
    let low = tube(&mut w, 150.0, q, m);
    let high = tube(&mut w, 150.0, m, n);
    let step_high = ring(&mut w, 90.0, n, o);
    let rest = tube(&mut w, 170.0, o, p);
    let first = tube(&mut w, 90.0, f, g);
    let second = tube(&mut w, 90.0, g, f);
    let rim: Vec<u64> = [(step_low, false), (low, true), (high, true), (step_high, true), (rest, true)].map(|(e, way)| w.oe(e, way)).to_vec();
    let other: Vec<u64> = [second, first].map(|e| w.oe(e, false)).to_vec();
    // The second circle's use starts at f, at v = 0.
    let bounds = [w.bound(&rim, true, true), w.bound(&other, false, true)];
    let ax = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let torus = w.add(format!("TOROIDAL_SURFACE('',#{ax},10.,6.)"));
    let face = w.face(&bounds, torus, true);
    let open = w.add(format!("OPEN_SHELL('',(#{face}))"));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('step',(#{open}))"));
    let s = one_solid(&w.file_with_uncertainty(&[model], 1e-5));
    // The seam: the one edge turning more than 30° about the axis, from u = 150° to 90°.
    let turns: Vec<f64> = s
        .brep
        .edges
        .iter()
        .map(|e| {
            let [a, b] = e.vertices.map(|v| s.brep.vertices[v as usize].point);
            (det::atan2(a[1], a[0]) - det::atan2(b[1], b[0])).abs().to_degrees()
        })
        .filter(|turn| *turn > 30.0)
        .collect();
    let [turn] = turns.as_slice() else { panic!("{turns:?}") };
    assert!((turn - 60.0).abs() < 1e-6, "{turn}");
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, true).unwrap();
    let area = body.mass_properties(1e-9).unwrap().area;
    let exact = 50.0 * PI * PI - 4.0 * PI;
    assert!((area - exact).abs() < 1e-6 * exact, "{area} vs {exact}");
}

/// A tube of radius 1.8 swept down the z axis from z = 15, round a corner of radius 2.5 at the
/// origin, and on along `leg` in the xy plane, written as a sweep writes it: a cylinder, the bend
/// on a torus, a cylinder and two end disks, each round face with one seam. The seams line up
/// with the first leg's seam, at x = −1.8, so the torus's seam round its axis lies at the tube
/// angle of that point, a quarter line only when `leg` runs along an axis.
fn swept_tube(leg: [f64; 2]) -> (p21::Exchange, f64, f64) {
    let (r, big) = (1.8, 2.5);
    let length = (leg[0] * leg[0] + leg[1] * leg[1]).sqrt();
    let d = [leg[0] / length, leg[1] / length, 0.0];
    let at = |o: V, k: f64, v: V| [o[0] + k * v[0], o[1] + k * v[1], o[2] + k * v[2]];
    let dot = |a: V, b: V| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: V, b: V| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let down = [0.0, 0.0, -1.0];
    let (top, corner, start, end) = ([0.0, 0.0, 15.0], [0.0, 0.0, big], [big * d[0], big * d[1], 0.0], [leg[0], leg[1], 0.0]);
    // The torus: centred where the bend's arc is, its axis normal to the bend's plane, its
    // longitude zero at the first leg's end.
    let centre = at(corner, big, d);
    let axis = [d[1], -d[0], 0.0];
    // The seam vertices: on the first leg's seam, and the same point turned a quarter round the
    // torus's axis.
    let p0 = [-r, 0.0, big];
    let seam_centre = at(centre, dot(sub3(p0, centre), axis), axis);
    let seam_radius = len3(sub3(p0, seam_centre));
    let x = sub3(p0, seam_centre).map(|c| c / seam_radius);
    let p1 = at(seam_centre, seam_radius, cross(axis, x));
    let out = sub3(p1, start).map(|c| c / r);
    let (pt, pe) = ([-r, 0.0, 15.0], at(p1, length - big, d));
    let mut w = W::default();
    let (vt, v0, v1, ve) = (w.vertex(pt), w.vertex(p0), w.vertex(p1), w.vertex(pe));
    let ring = |w: &mut W, v: u64, c: V, n: V, x: V| {
        let k = w.circle(c, n, x, r);
        w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"))
    };
    let top_ring = ring(&mut w, vt, top, down, [-1.0, 0.0, 0.0]);
    let corner_ring = ring(&mut w, v0, corner, down, [-1.0, 0.0, 0.0]);
    let start_ring = ring(&mut w, v1, start, neg(d), down);
    let end_ring = ring(&mut w, ve, end, d, out);
    let seam_top = w.line_edge((vt, pt), (v0, p0), true, 1.0);
    let k = w.circle(seam_centre, axis, x, seam_radius);
    let seam_bend = w.add(format!("EDGE_CURVE('',#{v0},#{v1},#{k},.T.)"));
    let seam_end = w.line_edge((v1, p1), (ve, pe), true, 1.0);
    let mut faces = Vec::new();
    let mut side = |w: &mut W, surface: u64, uses: [(u64, bool); 4]| {
        let uses: Vec<u64> = uses.into_iter().map(|(e, o)| w.oe(e, o)).collect();
        let bound = w.bound(&uses, false, true);
        faces.push(w.face(&[bound], surface, true));
    };
    let a = w.axis(top, down, [-1.0, 0.0, 0.0]);
    let first = w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(r)));
    side(&mut w, first, [(seam_top, true), (corner_ring, false), (seam_top, false), (top_ring, true)]);
    let a = w.axis(centre, axis, neg(d));
    let torus = w.add(format!("TOROIDAL_SURFACE('',#{a},{},{})", real(big), real(r)));
    side(&mut w, torus, [(seam_bend, true), (start_ring, true), (seam_bend, false), (corner_ring, true)]);
    let a = w.axis(start, d, out);
    let second = w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(r)));
    side(&mut w, second, [(seam_end, true), (end_ring, false), (seam_end, false), (start_ring, false)]);
    for (o, n, x, ring, sense) in [(top, down, [-1.0, 0.0, 0.0], top_ring, false), (end, d, axis, end_ring, true)] {
        let plane = w.plane(o, n, x);
        let x = w.oe(ring, true);
        let bound = w.bound(&[x], false, sense);
        faces.push(w.face(&[bound], plane, sense));
    }
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('tube',#{shell})"));
    // Straight runs of 15 − 2.5 and |leg| − 2.5, and a quarter of a torus.
    let run = 15.0 - big + length - big;
    let pi = std::f64::consts::PI;
    let volume = pi * r * r * (run + big * pi / 2.0);
    let area = 2.0 * pi * r * run + pi * pi * big * r + 2.0 * pi * r * r;
    (w.file(&[solid]), volume, area)
}

/// A swept tube's bend reads with every edge on its torus whatever the direction of its second
/// leg: along −y its torus's seam round the axis lies on a quarter line of the tube; along the
/// legs off the axes (the seam in each quarter of the tube) and 1e-6 off −y it does not; 1e-8 off
/// −y it does, to within the file's uncertainty. The bend stays a torus, and the quarter grid of
/// its tube runs through the seam (#18778).
#[test]
fn a_tube_swept_round_a_corner_reads_closed_whatever_its_second_legs_direction() {
    let legs = [[0.0, -11.24], [-3.75, -10.6], [3.75, -10.6], [-3.75, 10.6], [3.75, 10.6], [1e-8, -11.24], [1e-6, -11.24]];
    for leg in legs {
        let (file, volume, area) = swept_tube(leg);
        let r = read_solids(&file);
        assert!(r.failures.is_empty(), "{leg:?}: {:?}", r.failures);
        let s = r.solids.into_iter().next().unwrap();
        assert!(!s.sheet, "{leg:?}: {:?}", s.notes);
        solidcore_ops::record_check::validate(&s.brep).unwrap();
        solidcore_ops::record_check::agreement(&s.brep).unwrap();
        // The file's 5 faces, 7 edges (3 seams, 4 rings) and 4 vertices, inside and outside.
        assert_eq!(counts(&s.brep), [2, 1, 5, 7, 4], "{leg:?}: {:?}", s.notes);
        // One torus, the tube angle of the seam vertex (−1.8, 0, 2.5) on it a whole number of
        // quarters from its tube start, to within the angle the file's uncertainty (1e-7 mm)
        // makes round the tube (the start a face within it of a quarter line keeps).
        let tori: Vec<_> = s
            .brep
            .faces
            .iter()
            .filter_map(|f| match &f.surface {
                BSurface::Torus { frame, major_radius, tube_start, .. } => Some((frame.clone(), *major_radius, *tube_start)),
                _ => None,
            })
            .collect();
        let [(frame, major, tube_start)] = tori.as_slice() else { panic!("{leg:?}: {} tori", tori.len()) };
        let (x, y) = (Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
        let z = x.cross(y);
        let d = Vec3::from([-1.8, 0.0, 2.5]) - Vec3::from(frame.origin);
        let h = d.dot(z);
        let angle = det::atan2(h, (d - z * h).len() - major);
        let off = angle - tube_start;
        let off = off - (off / std::f64::consts::FRAC_PI_2).round() * std::f64::consts::FRAC_PI_2;
        assert!(off.abs() <= 1e-7 / 1.8, "{leg:?}: seam at {angle}, tube start {tube_start}");
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
        assert!(body.is_manifold_solid().unwrap());
        let mass = body.mass_properties(1e-9).unwrap();
        assert!((mass.volume - volume).abs() < 1e-6 * volume, "{leg:?}: {mass:?}, {volume} expected");
        assert!((mass.area - area).abs() < 1e-6 * area, "{leg:?}: {mass:?}, {area} expected");
    }
}

/// A STEP writer may omit both periodic seams of a complete ring torus.
#[test]
fn a_ring_torus_without_bounds_is_a_closed_solid() {
    let mut w = W::default();
    let a = w.axis([3.0, -4.0, 2.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let torus = w.add(format!("TOROIDAL_SURFACE('',#{a},11.,1.)"));
    let face = w.face(&[], torus, true);
    let shell = closed_shell(&mut w, &[face]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('ring',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    assert_eq!(counts(&s.brep), [2, 1, 1, 2, 1]);
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
    assert!(body.is_manifold_solid().unwrap());
    let volume = body.mass_properties(1e-9).unwrap().volume;
    let expected = 22.0 * det::powi(std::f64::consts::PI, 2);
    assert!((volume - expected).abs() < 1e-6 * expected, "{volume} vs {expected}");
}

#[test]
fn an_unbounded_inward_torus_bounds_a_void() {
    let mut w = W::default();
    let faces = box_faces(&mut w, [-5.0; 3], [5.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
    let outer = closed_shell(&mut w, &faces);
    let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let torus = w.add(format!("TOROIDAL_SURFACE('',#{a},3.,1.)"));
    let face = w.face(&[], torus, false);
    let inner = closed_shell(&mut w, &[face]);
    let void = w.add(format!("ORIENTED_CLOSED_SHELL('',*,#{inner},.T.)"));
    let solid = w.add(format!("BREP_WITH_VOIDS('',#{outer},(#{void}))"));
    let s = one_solid(&w.file(&[solid]));
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
    assert!(body.is_manifold_solid().unwrap());
    let volume = body.mass_properties(1e-9).unwrap().volume;
    let expected = 1000.0 - 6.0 * det::powi(std::f64::consts::PI, 2);
    assert!((volume - expected).abs() < 1e-6 * expected, "{volume} vs {expected}");
}

#[test]
fn missing_torus_seams_are_only_inferred_for_a_ring_without_bounds() {
    for (major, vertex_bound) in [(1.0, false), (0.5, false), (3.0, true)] {
        let mut w = W::default();
        let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let torus = w.add(format!("TOROIDAL_SURFACE('',#{a},{},1.)", real(major)));
        let mut bounds = Vec::new();
        if vertex_bound {
            let v = w.vertex([major + 1.0, 0.0, 0.0]);
            let l = w.add(format!("VERTEX_LOOP('',#{v})"));
            bounds.push(w.add(format!("FACE_BOUND('',#{l},.T.)")));
        }
        let face = w.face(&bounds, torus, true);
        let shell = closed_shell(&mut w, &[face]);
        let solid = w.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
        let r = read_solids(&w.file(&[solid]));
        assert!(r.solids.is_empty());
        assert_eq!(r.failures.len(), 1);
        assert!(r.failures[0].message.contains("without an edge loop"));
    }
}

/// A ball whose one face is bounded by two vertex loops, at its poles: the whole sphere, closed
/// by a meridian seam from pole to pole.
#[test]
fn a_ball_bounded_by_vertex_loops_at_its_poles() {
    let mut w = W::default();
    let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let sphere = w.add(format!("SPHERICAL_SURFACE('',#{a},5.)"));
    let (n, s_) = (w.vertex([0.0, 0.0, 5.0]), w.vertex([0.0, 0.0, -5.0]));
    let (ln, ls) = (w.add(format!("VERTEX_LOOP('',#{n})")), w.add(format!("VERTEX_LOOP('',#{s_})")));
    let (bn, bs) = (w.add(format!("FACE_OUTER_BOUND('',#{ln},.T.)")), w.add(format!("FACE_BOUND('',#{ls},.T.)")));
    let face = w.face(&[bn, bs], sphere, true);
    let shell = closed_shell(&mut w, &[face]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('ball',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    assert_eq!(counts(&s.brep), [2, 1, 1, 1, 2]);
    faces_away(&s.brep, 0, |_| [0.0; 3]);
}

/// A ball that touches another body at one point (#31933), as SolidCraft writes it: its one face
/// is bounded by its seam, from pole to pole and back, and by a vertex loop at the touch point.
/// The point takes nothing from the face, wherever it lies: the whole ball, 4/3 π r³. The seam's
/// circle was taken for a round rim, the sphere's axis turned onto the circle's, and the ball
/// refused, unless the point was on a pole.
#[test]
fn a_ball_bounded_by_its_seam_and_a_point_it_touches_at() {
    let r = 5.0;
    let sixth = 0.5 * 3.0_f64.sqrt();
    for d in [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [-sixth, 0.0, 0.5], [0.48, 0.6, 0.64], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]] {
        let mut w = W::default();
        let (n, south) = (w.vertex([0.0, 0.0, r]), w.vertex([0.0, 0.0, -r]));
        // The meridian through +x: angle 0 at the north pole, π at the south.
        let k = w.circle([0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], r);
        let e = w.add(format!("EDGE_CURVE('',#{n},#{south},#{k},.T.)"));
        let uses = [w.oe(e, true), w.oe(e, false)];
        let seam = w.bound(&uses, true, true);
        let v = if d[2] == 1.0 {
            n
        } else if d[2] == -1.0 {
            south
        } else {
            w.vertex(d.map(|x| r * x))
        };
        let l = w.add(format!("VERTEX_LOOP('',#{v})"));
        let point = w.add(format!("FACE_BOUND('',#{l},.T.)"));
        let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let sphere = w.add(format!("SPHERICAL_SURFACE('',#{a},{})", real(r)));
        let face = w.face(&[seam, point], sphere, true);
        let shell = closed_shell(&mut w, &[face]);
        let solid = w.add(format!("MANIFOLD_SOLID_BREP('ball',#{shell})"));
        let s = one_solid(&w.file(&[solid]));
        faces_away(&s.brep, 0, |_| [0.0; 3]);
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
        let mass = body.mass_properties(1e-9).unwrap();
        let (volume, area) = (4.0 / 3.0 * PI * r * r * r, 4.0 * PI * r * r);
        assert!((mass.volume - volume).abs() < 1e-6 * volume, "touching at {d:?}: {mass:?}, {volume} expected");
        assert!((mass.area - area).abs() < 1e-6 * area, "touching at {d:?}: {mass:?}, {area} expected");
    }
}

/// A radius-5 ball closed by discs at x = 4 and, for two openings, y = -4. Its separate seam
/// runs through -x from (0, 0, -5) to (0, 0, 5), clear of both openings. The sphere's written
/// axis is independent of that seam. `turned` cycles the coordinates, a proper rotation.
fn ball_with_separate_seam(axis: V, turned: bool, openings: usize) -> p21::Exchange {
    use std::f64::consts::PI;
    let turn = |[x, y, z]: V| if turned { [z, x, y] } else { [x, y, z] };
    let mut w = W::default();
    let south = w.vertex(turn([0.0, 0.0, -5.0]));
    let north = w.vertex(turn([0.0, 0.0, 5.0]));
    let meridian = w.circle([0.0; 3], turn([0.0, 1.0, 0.0]), turn([-1.0, 0.0, 0.0]), 5.0);
    let seam = w.add(format!("EDGE_CURVE('',#{south},#{north},#{meridian},.T.)"));
    let out = w.oe(seam, true);
    let back = w.oe(seam, false);
    let mut bounds = vec![w.bound(&[out, back], true, true)];
    let mut faces = Vec::new();
    // The closest point to the written pole is between two of the sixteen parameter parts,
    // not at a part boundary. The physical circles remain exactly x=4 and y=-4, radius 3.
    let (s, c) = det::sin_cos(PI / 16.0);
    for (d, x) in [([1.0, 0.0, 0.0], [0.0, c, s]), ([0.0, -1.0, 0.0], [c, 0.0, s])].into_iter().take(openings) {
        let centre = d.map(|v| 4.0 * v);
        let at = std::array::from_fn(|i| centre[i] + 3.0 * x[i]);
        let v = w.vertex(turn(at));
        let circle = w.circle(turn(centre), turn(d), turn(x), 3.0);
        let edge = w.add(format!("EDGE_CURVE('',#{v},#{v},#{circle},.T.)"));
        let sphere_use = w.oe(edge, false);
        bounds.push(w.bound(&[sphere_use], false, true));
        let disc_use = w.oe(edge, true);
        let disc_bound = w.bound(&[disc_use], true, true);
        let plane = w.plane(turn(centre), turn(d), turn(x));
        faces.push(w.face(&[disc_bound], plane, true));
    }
    let reference = if axis[2].abs() < 0.5 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
    let placement = w.axis([0.0; 3], turn(axis), turn(reference));
    let sphere = w.add(format!("SPHERICAL_SURFACE('',#{placement},5.)"));
    faces.push(w.face(&bounds, sphere, true));
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('ball',#{shell})"));
    w.file_with_uncertainty(&[solid], 1e-9)
}

/// #40551: the written pole is δ from the rim point (4,3,0), inside and outside the opening;
/// its axis has no relation to the separate seam's poles. Each disc removes a cap of height 1:
/// Vcap = π h² (3R-h)/3 = 14π/3. Thus one opening leaves 162π mm³, two leave 472π/3 mm³.
/// The caps do not overlap: x≥4 and y≤-4 would give x²+y²≥32>25. Their areas replace 10π
/// of sphere by 9π of disc each, so the total area is (100-openings)π mm².
#[test]
fn a_ball_with_a_separate_seam_and_a_written_pole_beside_a_rim_imports_whole() {
    use std::f64::consts::PI;
    let rim_angle = det::atan2(3.0, 4.0);
    // Zero is the existing pole-crossing case; the far axis (+z) is the working neighbour.
    for turned in [false, true] {
        for openings in [1, 2] {
            let near = [-0.1, -0.03, -1e-3, -1e-5, -1e-7, 0.0, 1e-7, 1e-5, 1e-3, 0.03, 0.1].into_iter().map(|delta| {
                let (s, c) = det::sin_cos(rim_angle + delta);
                (format!("delta {delta}"), [c, s, 0.0])
            });
            for (placement, axis) in near.chain(std::iter::once(("far axis".into(), [0.0, 0.0, 1.0]))) {
                let case = format!("rotation {turned}, openings {openings}, {placement}");
                let ex = ball_with_separate_seam(axis, turned, openings);
                let read = read_solids_with(&ex, &KernelTrims);
                assert!(read.failures.is_empty(), "{case}: {:?}", read.failures);
                let [solid] = read.solids.as_slice() else { panic!("{case}: {} solids", read.solids.len()) };
                assert!(!solid.sheet, "{case}: {:?}", solid.notes);
                assert_eq!(solid.brep.faces.len(), openings + 1, "{case}: {:?}", solid.notes);
                solidcore_ops::record_check::validate(&solid.brep).unwrap_or_else(|e| panic!("{case}: {e:?}"));
                solidcore_ops::record_check::agreement(&solid.brep).unwrap_or_else(|e| panic!("{case}: {e:?}"));
                let (body, _) = solidcore_ops::body::Body::from_record(&solid.brep, false).unwrap_or_else(|e| panic!("{case}: {e:?}"));
                let check = body.check(solidcore_ops::check::CheckLevel::All).unwrap_or_else(|e| panic!("{case}: {e:?}"));
                assert!(check.is_valid(), "{case}: {check}");
                let mass = body.mass_properties(1e-9).unwrap_or_else(|e| panic!("{case}: {e:?}"));
                let expected = (500.0 - 14.0 * openings as f64) * PI / 3.0;
                assert!((mass.volume - expected).abs() < 1e-6 * expected, "{case}: volume {} vs {expected}", mass.volume);
                let area = (100.0 - openings as f64) * PI;
                assert!((mass.area - area).abs() < 1e-6 * area, "{case}: area {} vs {area}", mass.area);
            }
        }
    }
}

/// A radius-5 ball with three blind bores towards -x, -y and +y, radii 1, 2 and 1 respectively.
/// Each floor is 1 below its mouth. The separate seam runs through +x from -z to +z, clear
/// of all three mouths. Only the written sphere axis varies.
fn ball_with_three_blind_bores(axis: V, placement: usize, swapped: bool) -> p21::Exchange {
    let turn = |[x, y, z]: V| match placement {
        0 => [x, y, z],
        1 => [z, x, y],
        _ => [-x, y, z],
    };
    let mut w = W::default();
    let south = w.vertex(turn([0.0, 0.0, -5.0]));
    let north = w.vertex(turn([0.0, 0.0, 5.0]));
    // Reflection reverses the normal of this oriented semicircle, unlike a bore's outward
    // direction. Its image still runs from south to north through the image of +x.
    let normal = turn([0.0, -1.0, 0.0]).map(|v| if placement == 2 { -v } else { v });
    let meridian = w.circle([0.0; 3], normal, turn([1.0, 0.0, 0.0]), 5.0);
    let seam = w.add(format!("EDGE_CURVE('',#{south},#{north},#{meridian},.T.)"));
    let (out, back) = (w.oe(seam, true), w.oe(seam, false));
    let seam_uses = if swapped { [back, out] } else { [out, back] };
    let mut bounds = vec![w.bound(&seam_uses, true, true)];
    let mut faces = Vec::new();
    let (s, c) = det::sin_cos(PI / 16.0);
    for (d, reference, radius) in
        [([-1.0, 0.0, 0.0], [0.0, c, s], 1.0_f64), ([0.0, -1.0, 0.0], [c, 0.0, s], 2.0_f64), ([0.0, 1.0, 0.0], [c, 0.0, s], 1.0_f64)]
    {
        let (d, reference) = (turn(d), turn(reference));
        let height = (25.0_f64 - radius * radius).sqrt();
        let (mouth, floor) = (d.map(|v| height * v), d.map(|v| (height - 1.0) * v));
        let top_point = std::array::from_fn(|i| mouth[i] + radius * reference[i]);
        let bottom_point = std::array::from_fn(|i| floor[i] + radius * reference[i]);
        let (top, bottom) = (w.vertex(top_point), w.vertex(bottom_point));
        let mouth_circle = w.circle(mouth, d, reference, radius);
        let floor_circle = w.circle(floor, d, reference, radius);
        let rim = w.add(format!("EDGE_CURVE('',#{top},#{top},#{mouth_circle},.T.)"));
        let base = w.add(format!("EDGE_CURVE('',#{bottom},#{bottom},#{floor_circle},.T.)"));
        let sphere_use = w.oe(rim, false);
        bounds.push(w.bound(&[sphere_use], false, true));
        let base_use = w.oe(base, true);
        let base_bound = w.bound(&[base_use], true, true);
        let plane = w.plane(floor, d, reference);
        faces.push(w.face(&[base_bound], plane, true));
        let join = w.line_edge((bottom, bottom_point), (top, top_point), true, 1.0);
        let wall_uses = [w.oe(join, false), w.oe(base, false), w.oe(join, true), w.oe(rim, true)];
        let wall_bound = w.bound(&wall_uses, true, true);
        let a = w.axis(floor, d, reference);
        let cylinder = w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(radius)));
        faces.push(w.face(&[wall_bound], cylinder, false));
    }
    let a = w.axis([0.0; 3], turn(if swapped { neg(axis) } else { axis }), turn([1.0, 0.0, 0.0]));
    let sphere = w.add(format!("SPHERICAL_SURFACE('',#{a},5.)"));
    faces.push(w.face(&bounds, sphere, true));
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('bored ball',#{shell})"));
    w.file_with_uncertainty(&[solid], 1e-9)
}

/// #40551: three blind bores and a detached pole-to-pole seam, as in the supplied part, with
/// round dimensions: R=5, bore radii 1,2,1, cylinder lengths 1. A radius-r bore's mouth is
/// at h=√(25-r²). It removes a cap π∫ₕ⁵(25-t²)dt = π(250-(50+r²)h)/3 and a cylinder
/// of volume πr². With h₁=2√6 and h₂=√21, the remaining volume is
/// π(204√6+54√21-268)/3 mm³. The bores are disjoint: the opposite floors are separated,
/// and the -x bore has x≤1-2√6<-3, beyond either y bore's radial extent of at most 2.
/// Subtracting the cap areas 10π(5-h) and adding each wall 2πr and floor πr² leaves
/// area π(40√6+10√21-36) mm².
///
/// The north pole is δ from (0,2√6,1)/5, inside the +y mouth for δ<0 and outside for δ>0.
/// The south pole stays inside the wider -y mouth for every listed offset. The original
/// z axis is safe. Reversing the written axis swaps the poles without changing the body.
#[test]
fn a_ball_with_three_blind_bores_and_a_written_pole_beside_a_rim_imports_whole() {
    let rim_angle = det::atan2(1.0, 24.0_f64.sqrt());
    for placement in 0..3 {
        for swapped in [false, true] {
            let near = [-0.1, -0.03, -1e-3, -1e-5, -1e-7, 1e-7, 1e-5, 1e-3, 0.03, 0.1].into_iter().map(|delta| {
                let (s, c) = det::sin_cos(rim_angle + delta);
                (format!("delta {delta}"), [0.0, c, s])
            });
            // The same part with its original axis already correct is the working neighbour.
            for (label, axis) in near.chain(std::iter::once(("original axis".into(), [0.0, 0.0, 1.0]))) {
                let case = format!("placement {placement}, swapped {swapped}, {label}");
                let ex = ball_with_three_blind_bores(axis, placement, swapped);
                let read = read_solids_with(&ex, &KernelTrims);
                assert!(read.failures.is_empty(), "{case}: {:?}", read.failures);
                let [solid] = read.solids.as_slice() else { panic!("{case}: {} solids", read.solids.len()) };
                assert!(!solid.sheet, "{case}: {:?}", solid.notes);
                assert_eq!(solid.brep.faces.len(), 7, "{case}: {:?}", solid.notes);
                solidcore_ops::record_check::validate(&solid.brep).unwrap_or_else(|e| panic!("{case}: {e:?}"));
                solidcore_ops::record_check::agreement(&solid.brep).unwrap_or_else(|e| panic!("{case}: {e:?}"));
                let (body, _) = solidcore_ops::body::Body::from_record(&solid.brep, false).unwrap_or_else(|e| panic!("{case}: {e:?}"));
                let check = body.check(solidcore_ops::check::CheckLevel::All).unwrap_or_else(|e| panic!("{case}: {e:?}"));
                assert!(check.is_valid(), "{case}: {check}");
                let mass = body.mass_properties(1e-9).unwrap_or_else(|e| panic!("{case}: {e:?}"));
                let volume = (204.0 * 6.0_f64.sqrt() + 54.0 * 21.0_f64.sqrt() - 268.0) * PI / 3.0;
                assert!((mass.volume - volume).abs() < 1e-6 * volume, "{case}: volume {} vs {volume}", mass.volume);
                let area = (40.0 * 6.0_f64.sqrt() + 10.0 * 21.0_f64.sqrt() - 36.0) * PI;
                assert!((mass.area - area).abs() < 1e-6 * area, "{case}: area {} vs {area}", mass.area);
            }
        }
    }
}

/// A disk bounded by a closed quadratic B-spline written unclamped (uniform knots from −2 to 6,
/// its first two points repeated at the end, as cadmpeg's N04 recipes and periodic writers do):
/// the curve is clamped to its domain [0, 4] exactly, so its pcurve on the plane is the closed
/// form and the face reads.
#[test]
fn a_face_bounded_by_an_unclamped_periodic_spline_reads() {
    let mut w = W::default();
    let corners = [[-10.0, -10.0, 0.0], [10.0, -10.0, 0.0], [10.0, 10.0, 0.0], [-10.0, 10.0, 0.0]];
    let p: Vec<u64> = corners.iter().map(|c| w.pt(*c)).collect();
    let curve = w.add(format!(
        "B_SPLINE_CURVE_WITH_KNOTS('',2,(#{},#{},#{},#{},#{},#{}),.UNSPECIFIED.,.T.,.U.,(1,1,1,1,1,1,1,1,1),(-2.,-1.,0.,1.,2.,3.,4.,5.,6.),.UNSPECIFIED.)",
        p[0], p[1], p[2], p[3], p[0], p[1]
    ));
    // The curve at its domain's start: the middle of its first two corners.
    let v = w.vertex([0.0, -10.0, 0.0]);
    let e = w.add(format!("EDGE_CURVE('',#{v},#{v},#{curve},.T.)"));
    let oe = w.oe(e, true);
    let bound = w.bound(&[oe], true, true);
    let plane = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let face = w.face(&[bound], plane, true);
    let shell = w.add(format!("OPEN_SHELL('',(#{face}))"));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('disk',(#{shell}))"));
    let s = one_solid(&w.file(&[model]));
    let edge = s.brep.edges.first().unwrap();
    let solidcore_record::brep::Curve::Spline { knots, .. } = edge.parameters() else { panic!("{:?}", edge.curve) };
    assert_eq!((knots[..3].to_vec(), knots[knots.len() - 3..].to_vec()), (vec![0.0; 3], vec![4.0; 3]));
}

/// A FACETED_BREP: a tetrahedron of four FACE_SURFACEs on planes, each bounded by a POLY_LOOP of
/// three of its four points. Each point is one vertex and each side one edge, shared by the two
/// faces it bounds, so the shell closes.
#[test]
fn a_faceted_brep_of_poly_loops_is_a_closed_solid() {
    let mut w = W::default();
    let p = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 10.0]].map(|q| w.pt(q));
    // Each face's points counter-clockwise seen from outside.
    let tri = |w: &mut W, i: [usize; 3], o: V, z: V, x: V| {
        let l = w.add(format!("POLY_LOOP('',(#{},#{},#{}))", p[i[0]], p[i[1]], p[i[2]]));
        let b = w.add(format!("FACE_OUTER_BOUND('',#{l},.T.)"));
        let s = w.plane(o, z, x);
        w.add(format!("FACE_SURFACE('',(#{b}),#{s},.T.)"))
    };
    let k = 1.0 / 3f64.sqrt();
    let faces = [
        tri(&mut w, [0, 2, 1], [0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
        tri(&mut w, [0, 1, 3], [0.0; 3], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]),
        tri(&mut w, [0, 3, 2], [0.0; 3], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        tri(&mut w, [1, 2, 3], [10.0, 0.0, 0.0], [k, k, k], [-k * 3f64.sqrt() / 2f64.sqrt(), k * 3f64.sqrt() / 2f64.sqrt(), 0.0]),
    ];
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("FACETED_BREP('tetra',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    assert_eq!(counts(&s.brep), [2, 1, 4, 6, 4]);
    faces_away(&s.brep, 0, |_| [2.0, 2.0, 2.0]);
}

/// A FACETED_BREP of flat faces over `points`, each of the `cycles` counter-clockwise seen from
/// outside: a CARTESIAN_POINT for each corner, a POLY_LOOP for each face, in a file stating
/// `uncertainty` (mm). With `planes` each face is a FACE_SURFACE on the plane of its first three
/// corners, otherwise a FACE, which has no surface of its own.
fn faceted(points: &[V], cycles: &[&[usize]], planes: bool, uncertainty: f64) -> p21::Exchange {
    let mut w = W::default();
    let ids: Vec<u64> = points.iter().map(|&p| w.pt(p)).collect();
    let mut faces = Vec::new();
    for cycle in cycles {
        let corners: Vec<u64> = cycle.iter().map(|&i| ids[i]).collect();
        let l = w.add(format!("POLY_LOOP('',({}))", list(&corners)));
        let bound = w.add(format!("FACE_OUTER_BOUND('',#{l},.T.)"));
        faces.push(if planes {
            let [p, q, r] = [points[cycle[0]], points[cycle[1]], points[cycle[2]]];
            let x = sub3(q, p);
            let plane = w.plane(p, crate::geom::cross(x, sub3(r, q)), x);
            w.add(format!("FACE_SURFACE('',(#{bound}),#{plane},.T.)"))
        } else {
            w.add(format!("FACE('',(#{bound}))"))
        });
    }
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("FACETED_BREP('facets',#{shell})"));
    w.file_with_uncertainty(&[solid], uncertainty)
}

/// #13795: a 10 mm cube as a FACETED_BREP is one closed solid of 1000 mm³, whether its faces name
/// their planes or are plain FACEs on the planes of their POLY_LOOPs.
#[test]
fn a_faceted_cube_has_the_volume_of_its_edges() {
    let points = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 10.0, 10.0],
        [0.0, 10.0, 10.0],
    ];
    let cycles: [&[usize]; 6] = [&[0, 3, 2, 1], &[4, 5, 6, 7], &[0, 1, 5, 4], &[1, 2, 6, 5], &[2, 3, 7, 6], &[3, 0, 4, 7]];
    for planes in [true, false] {
        let s = one_solid(&faceted(&points, &cycles, planes, 1e-7));
        assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8], "planes {planes}");
        faces_away(&s.brep, 0, |_| [5.0; 3]);
        let (volume, check) = volume_and_check(&s);
        assert!((volume - 1000.0).abs() < 1e-6 && check.is_valid(), "planes {planes}: {volume} {check}");
    }
}

/// #13795: a side of a POLY_LOOP shorter than the tolerance the file states is an edge of the
/// solid, as a short EDGE_CURVE is, and the solid is read at the tolerance that side sets. STEP
/// Tools' `clip` and `socks` hold sides of 0.055 and 0.0056 mm in files stating 0.1 mm: every
/// face with one was refused, and each closed solid came in as an open surface.
///
/// A 10 mm cube whose top steps up by `step` along y = 5 has 1000 + 50 `step` mm³.
#[test]
fn a_faceted_brep_keeps_the_sides_shorter_than_its_files_tolerance() {
    let cycles: [&[usize]; 8] =
        [&[0, 3, 2, 1], &[4, 5, 6, 7], &[7, 6, 9, 8], &[8, 9, 10, 11], &[0, 1, 5, 4], &[2, 3, 11, 10], &[1, 2, 10, 9, 6, 5], &[0, 4, 7, 8, 11, 3]];
    for step in [0.05, 0.002, 0.0002] {
        let h = 10.0 + step;
        let points = [
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
            [0.0, 0.0, 10.0],
            [10.0, 0.0, 10.0],
            [10.0, 5.0, 10.0],
            [0.0, 5.0, 10.0],
            [0.0, 5.0, h],
            [10.0, 5.0, h],
            [10.0, 10.0, h],
            [0.0, 10.0, h],
        ];
        for planes in [true, false] {
            let s = one_solid(&faceted(&points, &cycles, planes, 0.1));
            assert_eq!(counts(&s.brep), [2, 1, 8, 18, 12], "step {step}, planes {planes}: {:?}", s.notes);
            let (volume, check) = volume_and_check(&s);
            assert!((volume - (1000.0 + 50.0 * step)).abs() < 1e-6 && check.is_valid(), "step {step}, planes {planes}: {volume} {check}");
        }
    }
}

/// #13795: a facet all of whose sides are shorter than the tolerance the file states is a face of
/// the solid too. A 10 mm cube less the corner at (10, 10, 10), cut `cut` along each edge, has
/// 1000 - `cut`³ / 6 mm³.
#[test]
fn a_faceted_brep_keeps_a_facet_smaller_than_its_files_tolerance() {
    let cycles: [&[usize]; 7] = [&[0, 3, 2, 1], &[4, 5, 8, 7, 6], &[0, 1, 5, 4], &[1, 2, 9, 8, 5], &[2, 3, 6, 7, 9], &[3, 0, 4, 6], &[8, 9, 7]];
    for cut in [0.05, 0.002] {
        let near = 10.0 - cut;
        let points = [
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
            [0.0, 0.0, 10.0],
            [10.0, 0.0, 10.0],
            [0.0, 10.0, 10.0],
            [near, 10.0, 10.0],
            [10.0, near, 10.0],
            [10.0, 10.0, near],
        ];
        for planes in [true, false] {
            let s = one_solid(&faceted(&points, &cycles, planes, 0.1));
            assert_eq!(counts(&s.brep), [2, 1, 7, 15, 10], "cut {cut}, planes {planes}: {:?}", s.notes);
            let (volume, check) = volume_and_check(&s);
            assert!((volume - (1000.0 - cut * cut * cut / 6.0)).abs() < 1e-6 && check.is_valid(), "cut {cut}, planes {planes}: {volume} {check}");
        }
    }
}

/// #13795: two points of a POLY_LOOP closer than any edge the kernel keeps are one corner, and the
/// loop runs on without the side between them, as an EDGE_LOOP does without a line of no length.
/// A 10 mm cube whose edge from (10, 0, 10) to (10, 10, 10) has one more point `gap` before its end
/// is the cube.
#[test]
fn a_poly_loop_runs_on_without_a_side_of_no_length() {
    let cycles: [&[usize]; 6] = [&[0, 3, 2, 1], &[4, 5, 8, 6, 7], &[0, 1, 5, 4], &[1, 2, 6, 8, 5], &[2, 3, 7, 6], &[3, 0, 4, 7]];
    for gap in [0.0, 5e-13, 1e-9, 4e-8] {
        let points = [
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
            [0.0, 0.0, 10.0],
            [10.0, 0.0, 10.0],
            [10.0, 10.0, 10.0],
            [0.0, 10.0, 10.0],
            [10.0, 10.0 - gap, 10.0],
        ];
        for planes in [true, false] {
            let s = one_solid(&faceted(&points, &cycles, planes, 0.1));
            assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8], "gap {gap}, planes {planes}: {:?}", s.notes);
            let (volume, check) = volume_and_check(&s);
            assert!((volume - 1000.0).abs() < 3e-6 && check.is_valid(), "gap {gap}, planes {planes}: {volume} {check}");
        }
    }
}

/// #13795's six files of STEP Tools' AP203 set, fetched by `scripts/fetch-steptools-corpus.sh` into
/// the directory `SOLIDCORE_STEP_CORPUS` names and never committed: each reads as the closed solids
/// it declares, with every face. No file states a volume. The numbers are each file's own count of
/// its entities: solids are its FACETED_BREPs and MANIFOLD_SOLID_BREPs, faces its FACE_SURFACEs and
/// ADVANCED_FACEs. `clip` and `socks` are written in the short names (FCTBR, FCSRF).
#[test]
#[ignore = "needs SOLIDCORE_STEP_CORPUS"]
fn the_faceted_corpus_files_read_as_the_closed_solids_they_declare() {
    let Ok(dir) = std::env::var("SOLIDCORE_STEP_CORPUS") else { return };
    for (name, solids, faces) in [("calo", 5, 1244), ("cylcub", 2, 24), ("bernetl", 5, 439), ("cubsomcy", 2, 10), ("clip", 1, 155), ("socks", 1, 768)]
    {
        let path = std::path::Path::new(&dir).join("ap203").join(format!("{name}.stp"));
        let text = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let r = read_solids(&p21::parse(&String::from_utf8_lossy(&text)).unwrap());
        assert!(r.failures.is_empty(), "{name}: {:?}", r.failures);
        let closed = r.solids.iter().filter(|s| !s.sheet && s.brep.edges.iter().all(|e| e.uses.len() == 2)).count();
        let read: usize = r.solids.iter().map(|s| s.brep.faces.len()).sum();
        assert_eq!((r.solids.len(), closed, read), (solids, solids, faces), "{name}");
    }
}

/// A 20 × 20 × 5 plate with a hole of radius 3 through it; with `marked`, its square bounds are
/// FACE_OUTER_BOUNDs, otherwise every bound is a FACE_BOUND and the hole is listed first.
fn plate(marked: bool) -> p21::Exchange {
    let mut w = W::default();
    let c = cylinder(&mut w, [10.0, 10.0], 3.0, [0.0, 5.0]);
    let mut inner = |w: &mut W, up: f64| {
        // About the face's outward normal the hole runs clockwise.
        let oe = if up > 0.0 { w.oe(c.circles[1], false) } else { w.oe(c.circles[0], true) };
        vec![w.bound(&[oe], false, true)]
    };
    let mut faces = box_faces(&mut w, [0.0; 3], [20.0, 20.0, 5.0], BoxStyle::default(), &mut inner);
    if !marked {
        let text = w.s.replace("FACE_OUTER_BOUND", "FACE_BOUND");
        w.s = text;
        // The hole first.
        let mut lines: Vec<String> = w.s.lines().map(str::to_string).collect();
        for l in &mut lines {
            if l.contains("ADVANCED_FACE") && l.matches('#').count() == 4 {
                let (head, rest) = l.split_once("',(").unwrap();
                let (bounds, tail) = rest.split_once(')').unwrap();
                let parts: Vec<&str> = bounds.split(',').rev().collect();
                *l = format!("{head}',({}){tail}", parts.join(","));
            }
        }
        w.s = lines.join("\n") + "\n";
    }
    faces.push(side(&mut w, &c, false));
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('plate',#{shell})"));
    w.file(&[solid])
}

#[test]
fn a_plate_with_a_through_hole() {
    for marked in [true, false] {
        let s = one_solid(&plate(marked));
        assert_eq!(counts(&s.brep), [2, 1, 7, 15, 10], "marked {marked}");
        let holed: Vec<&Face> = s.brep.faces.iter().filter(|f| f.loops.len() == 2).collect();
        assert_eq!(holed.len(), 2);
        for f in holed {
            let Loop::Edges { edges } = &f.loops[0] else { panic!() };
            assert_eq!(edges.len(), 4, "the square is the outer loop");
        }
        faces_away(&s.brep, 0, |p| {
            let r = (det::powi(p[0] - 10.0, 2) + det::powi(p[1] - 10.0, 2)).sqrt();
            if (r - 3.0).abs() < 1e-6 {
                // On the hole: material lies away from the axis.
                [10.0 + (p[0] - 10.0) * 2.0, 10.0 + (p[1] - 10.0) * 2.0, p[2]]
            } else {
                [p[0].clamp(0.5, 19.5), p[1].clamp(0.5, 19.5), 2.5]
            }
        });
    }
}

/// A plate 10 mm deep and 5 mm thick whose side at x = 10 leans out to x = 15 at its bottom,
/// with a through hole of radius 2 about (8, 5): the hole's top rim touches the top face's edge
/// x = 10 at the one point (10, 5, 5), where the rim's vertex is a vertex of that edge too, and
/// the leaning side runs clear of the hole below it. The top face is written with the hole as a
/// bound of its own, as a boolean writes it.
fn plate_with_a_hole_touching_an_edge() -> p21::Exchange {
    let mut w = W::default();
    let at = |w: &mut W, p: V| (w.vertex(p), p);
    let [a0, b0, c0, d0] = [[0.0, 0.0, 0.0], [15.0, 0.0, 0.0], [15.0, 10.0, 0.0], [0.0, 10.0, 0.0]].map(|p| at(&mut w, p));
    let [a, b, c, d] = [[0.0, 0.0, 5.0], [10.0, 0.0, 5.0], [10.0, 10.0, 5.0], [0.0, 10.0, 5.0]].map(|p| at(&mut w, p));
    // Where the rim touches the edge, and the bottom rim's vertex under it.
    let (touch, under) = (at(&mut w, [10.0, 5.0, 5.0]), at(&mut w, [10.0, 5.0, 0.0]));
    let line = |w: &mut W, p: (u64, V), q: (u64, V)| w.line_edge(p, q, true, 1.0);
    let bottom = [line(&mut w, a0, b0), line(&mut w, b0, c0), line(&mut w, c0, d0), line(&mut w, d0, a0)];
    let top = [line(&mut w, a, b), line(&mut w, b, touch), line(&mut w, touch, c), line(&mut w, c, d), line(&mut w, d, a)];
    let up = [line(&mut w, a0, a), line(&mut w, b0, b), line(&mut w, c0, c), line(&mut w, d0, d)];
    let rim = |w: &mut W, v: u64, h: f64| {
        let k = w.circle([8.0, 5.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 2.0);
        w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"))
    };
    let rims = [rim(&mut w, under.0, 0.0), rim(&mut w, touch.0, 5.0)];
    let seam = line(&mut w, under, touch);
    let axis = w.axis([8.0, 5.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let surface = w.add(format!("CYLINDRICAL_SURFACE('',#{axis},2.)"));
    let wall = side(&mut w, &Cyl { circles: rims, seam, surface }, false);
    // Each face's outer bound counter-clockwise about its outward normal, then its hole.
    let face = |w: &mut W, uses: &[(u64, bool)], hole: Option<(u64, bool)>, o: V, z: V, x: V| {
        let oes: Vec<u64> = uses.iter().map(|&(e, forward)| w.oe(e, forward)).collect();
        let mut bounds = vec![w.bound(&oes, false, true)];
        if let Some((e, forward)) = hole {
            let oe = w.oe(e, forward);
            bounds.push(w.bound(&[oe], false, true));
        }
        let plane = w.plane(o, z, x);
        w.face(&bounds, plane, true)
    };
    let lean = 0.5_f64.sqrt();
    let faces = [
        face(
            &mut w,
            &[(top[0], true), (top[1], true), (top[2], true), (top[3], true), (top[4], true)],
            Some((rims[1], false)),
            a.1,
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
        ),
        face(
            &mut w,
            &[(bottom[3], false), (bottom[2], false), (bottom[1], false), (bottom[0], false)],
            Some((rims[0], true)),
            a0.1,
            [0.0, 0.0, -1.0],
            [1.0, 0.0, 0.0],
        ),
        face(&mut w, &[(bottom[0], true), (up[1], true), (top[0], false), (up[0], false)], None, a0.1, [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]),
        face(&mut w, &[(up[3], true), (top[3], false), (up[2], false), (bottom[2], true)], None, d0.1, [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        face(&mut w, &[(up[0], true), (top[4], false), (up[3], false), (bottom[3], true)], None, a0.1, [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        face(
            &mut w,
            &[(bottom[1], true), (up[2], true), (top[2], false), (top[1], false), (up[1], false)],
            None,
            b0.1,
            [lean, 0.0, lean],
            [0.0, 1.0, 0.0],
        ),
        wall,
    ];
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('plate',#{shell})"));
    w.file(&[solid])
}

/// A hole whose rim touches its face's outer edge at one vertex (tangency-labs/solidcraft#19165:
/// a part from OpenCascade's booleans) is no bound of its own: the kernel takes no face whose
/// loops share a vertex (its face tests 32, 38 and 39 refused the body, and every feature on it
/// after). The face's one loop runs along the outer edge to the vertex, round the rim and on
/// along the edge, and bounds the same region: the solid has the faces, edges, vertices and
/// volume it is written with, and the kernel's check passes it.
#[test]
fn a_hole_that_touches_its_faces_outer_edge_at_one_vertex_is_in_the_outer_loop() {
    let s = one_solid(&plate_with_a_hole_touching_an_edge());
    assert!(!s.sheet);
    assert_eq!(counts(&s.brep), [2, 1, 7, 16, 10]);
    let b = &s.brep;
    let (body, _) = solidcore_ops::body::Body::from_record(b, false).unwrap();
    assert!(body.is_manifold_solid().unwrap());
    let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    assert_eq!(body.counts().unwrap(), [7, 16, 10]);
    // The leaning prism less the hole: 10 x (10 + 15) / 2 x 5 - pi 2^2 x 5.
    let volume = 625.0 - 20.0 * PI;
    let mass = body.mass_properties(1e-9).unwrap();
    assert!((mass.volume - volume).abs() < 1e-8 * volume, "{} vs {volume}", mass.volume);
    let touch = b.vertices.iter().position(|v| v.point == [10.0, 5.0, 5.0]).unwrap() as u32;
    // The top face: the five edges of its outline and the rim between the two that meet at the
    // vertex, the rim run clockwise about the face's normal as a hole is.
    let rim = b.edges.iter().position(|e| matches!(e.curve, BCurve::Circle { .. }) && e.vertices == [touch; 2]).unwrap() as u32;
    let tops: Vec<&Face> =
        b.faces.iter().filter(|f| matches!(f.surface, BSurface::Plane { .. }) && f.loops.iter().any(|l| uses_edge(l, rim))).collect();
    let [top] = tops.as_slice() else { panic!("{} plane faces on the rim", tops.len()) };
    let [Loop::Edges { edges }] = top.loops.as_slice() else { panic!("{} loops", top.loops.len()) };
    assert_eq!(edges.len(), 6);
    let starts: Vec<u32> = edges.iter().map(|u| b.edges[u.edge as usize].vertices[usize::from(!u.forward)]).collect();
    assert_eq!(starts.iter().filter(|v| **v == touch).count(), 2, "through the vertex twice: {starts:?}");
    let at = edges.iter().position(|u| u.edge == rim).unwrap();
    let (before, after) = (&edges[(at + 5) % 6], &edges[(at + 1) % 6]);
    for u in [before, after] {
        assert!(matches!(b.edges[u.edge as usize].curve, BCurve::Line { .. }));
    }
    assert_eq!(starts[at], touch);
    assert_eq!(starts[(at + 1) % 6], touch);
    // The bottom face keeps its hole as a loop of its own: nothing touches there.
    assert_eq!(b.faces.iter().filter(|f| f.loops.len() == 2).count(), 1);
    faces_away(b, 0, |p| {
        let r = det::hypot(p[0] - 8.0, p[1] - 5.0);
        if (r - 2.0).abs() < 1e-6 {
            [8.0 + (p[0] - 8.0) * 2.0, 5.0 + (p[1] - 5.0) * 2.0, p[2]]
        } else {
            [p[0].clamp(0.5, 5.0), p[1].clamp(0.5, 9.5), 2.5]
        }
    });
    assert!(s.notes.iter().any(|n| n.contains("made one loop")), "{:?}", s.notes);
}

/// Whether loop `l` runs along edge `e`.
fn uses_edge(l: &Loop, e: u32) -> bool {
    matches!(l, Loop::Edges { edges } if edges.iter().any(|u| u.edge == e))
}

/// A hole that touches its face's outer loop at two vertices cuts the face in two, which is no
/// one loop: a square sheet whose hole reaches from the middle of one side to the middle of the
/// opposite one keeps its two loops as written, and the reader's notes name the face and where
/// its loops touch.
#[test]
fn a_hole_that_touches_its_faces_outer_loop_at_two_vertices_is_left_and_named() {
    let mut w = W::default();
    let at = |w: &mut W, p: V| (w.vertex(p), p);
    let ring = |w: &mut W, corners: &[(u64, V)]| -> Vec<u64> {
        let n = corners.len();
        (0..n)
            .map(|k| {
                let e = w.line_edge(corners[k], corners[(k + 1) % n], true, 1.0);
                w.oe(e, true)
            })
            .collect()
    };
    let (right, left) = (at(&mut w, [10.0, 5.0, 0.0]), at(&mut w, [0.0, 5.0, 0.0]));
    let square =
        [at(&mut w, [0.0, 0.0, 0.0]), at(&mut w, [10.0, 0.0, 0.0]), right, at(&mut w, [10.0, 10.0, 0.0]), at(&mut w, [0.0, 10.0, 0.0]), left];
    // Clockwise about +z, as a hole runs.
    let diamond = [right, at(&mut w, [5.0, 3.0, 0.0]), left, at(&mut w, [5.0, 7.0, 0.0])];
    let (outer, hole) = (ring(&mut w, &square), ring(&mut w, &diamond));
    let bounds = [w.bound(&outer, true, true), w.bound(&hole, false, true)];
    let plane = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let face = w.face(&bounds, plane, true);
    let open = w.add(format!("OPEN_SHELL('',(#{face}))"));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('sheet',(#{open}))"));
    let s = one_solid(&w.file(&[model]));
    assert!(s.sheet);
    assert_eq!(counts(&s.brep), [1, 1, 1, 10, 8]);
    assert_eq!(s.brep.faces[0].loops.len(), 2);
    let named = format!("face #{face}: its loops touch at (10, 5, 0) mm and are left as written: ");
    assert!(s.notes.iter().any(|n| n.starts_with(&named)), "{:?}", s.notes);
    assert!(!s.notes.iter().any(|n| n.contains("made one loop")), "{:?}", s.notes);
}

/// [`cylinder`] with each rim circle from its vertex to a second VERTEX_POINT at the same point,
/// as OpenCascade's booleans can write a hole's rim (tangency-labs/solidcraft#18784).
fn cylinder_with_twin_rim_ends(w: &mut W, c: [f64; 2], r: f64, z: [f64; 2]) -> Cyl {
    let p = |h: f64| [c[0] + r, c[1], h];
    let (v0, v1) = (w.vertex(p(z[0])), w.vertex(p(z[1])));
    let circle = |w: &mut W, v: u64, h: f64| {
        let k = w.circle([c[0], c[1], h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
        let end = w.vertex(p(h));
        w.add(format!("EDGE_CURVE('',#{v},#{end},#{k},.T.)"))
    };
    let circles = [circle(w, v0, z[0]), circle(w, v1, z[1])];
    let seam = w.line_edge((v0, p(z[0])), (v1, p(z[1])), true, 1.0);
    let a = w.axis([c[0], c[1], 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let surface = w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(r)));
    Cyl { circles, seam, surface }
}

/// A closed cylinder: its two caps (each bounded by one rim) and its side (rims and seam).
fn closed_cylinder(twin_rim_ends: bool) -> p21::Exchange {
    let mut w = W::default();
    let c = if twin_rim_ends {
        cylinder_with_twin_rim_ends(&mut w, [1.0, 2.0], 5.0, [0.0, 10.0])
    } else {
        cylinder(&mut w, [1.0, 2.0], 5.0, [0.0, 10.0])
    };
    let side_face = side(&mut w, &c, true);
    let ob = w.oe(c.circles[0], false);
    let bottom_bound = w.bound(&[ob], true, true);
    let bottom_plane = w.plane([1.0, 2.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let bottom = w.face(&[bottom_bound], bottom_plane, false);
    let ot = w.oe(c.circles[1], true);
    let top_bound = w.bound(&[ot], true, true);
    let top_plane = w.plane([1.0, 2.0, 10.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let top = w.face(&[top_bound], top_plane, true);
    let shell = closed_shell(&mut w, &[bottom, side_face, top]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
    w.file(&[solid])
}

/// A cylinder whose rims are full circles each from one VERTEX_POINT to a second one at the same
/// point (tangency-labs/solidcraft#18784): each rim is a full turn whose two ends are one vertex,
/// so its caps' one-edge loops and its side's loop close, and it reads as the same closed solid
/// as the cylinder whose rims have one vertex each.
#[test]
fn a_full_circle_edge_between_two_vertices_at_one_point_closes_its_loop() {
    let (one, two) = (one_solid(&closed_cylinder(false)), one_solid(&closed_cylinder(true)));
    assert!(!two.sheet);
    assert_eq!(counts(&two.brep), [2, 1, 3, 3, 2]);
    assert_eq!(counts(&one.brep), counts(&two.brep));
    faces_away(&two.brep, 0, |p| [1.0, 2.0, p[2].clamp(1.0, 9.0)]);
    for e in two.brep.edges.iter().filter(|e| matches!(e.curve, BCurve::Circle { .. })) {
        let [a0, a1] = solidcore_ops::label::edge_curve_interval(e).unwrap();
        assert!((a1 - a0 - TAU).abs() < 1e-12, "a full turn: {a0} {a1}");
        assert_eq!(e.vertices[0], e.vertices[1]);
    }
}

/// A disk's full circle starts a little to either side of the quarter grid. The disk is
/// exact, but clipping a fifth quarter to the seam gives the curve a collapsed spline span.
#[test]
fn a_closed_circle_beside_a_quarter_line_keeps_one_edge_and_checks_cleanly() {
    let radius = 0.05;
    let center = [10_000.0, 0.0, 0.0];
    for angle in [0.0, 1e-7, -1e-7, 1e-3] {
        let mut w = W::default();
        let point = [center[0] + radius * det::cos(angle), radius * det::sin(angle), 0.0];
        let vertex = w.vertex(point);
        let circle = w.circle(center, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], radius);
        let edge = w.add(format!("EDGE_CURVE('',#{vertex},#{vertex},#{circle},.T.)"));
        let use_ = w.oe(edge, true);
        let bound = w.bound(&[use_], true, true);
        let plane = w.plane(center, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let face = w.face(&[bound], plane, true);
        let open = w.add(format!("OPEN_SHELL('',(#{face}))"));
        let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('disk',(#{open}))"));
        let disk = one_solid(&w.file_with_uncertainty(&[model], 1e-7));

        assert!(disk.sheet);
        assert_eq!(counts(&disk.brep), [1, 1, 1, 1, 1]);
        assert_eq!(disk.brep.vertices[0].point, point);
        let (body, _) = solidcore_ops::body::Body::from_record(&disk.brep, false).unwrap();
        let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "start {angle:e}: {report}");
        let mass = body.mass_properties(1e-10).unwrap();
        assert!((mass.area - PI * radius * radius).abs() < 1e-10, "start {angle:e}: {}", mass.area);
        if angle == 1e-3 {
            let [start, _] = solidcore_ops::label::edge_curve_interval(&disk.brep.edges[0]).unwrap();
            assert!((start - angle).abs() < 1e-9, "the seam away from the quarter line: {start}");
        }
    }
}

/// A 300 degree sector of a disc of radius 10 mm round z, 2 mm thick: two radial planes, the
/// top and bottom, and the round side. The side's cylinder and its two arcs are written on a frame
/// turned `turn` rad about z from the x axis, where the arcs start, so the arcs' start vertices
/// lie `turn` before (or with `turn` negative, after) the frame's quarter line.
fn seam_sector(turn: f64) -> p21::Exchange {
    let (r, h, sweep) = (10.0, 2.0, 5.0 * PI / 3.0);
    let end = [r * det::cos(sweep), r * det::sin(sweep)];
    let mut w = W::default();
    let p = [[0.0, 0.0, 0.0], [0.0, 0.0, h], [r, 0.0, 0.0], [r, 0.0, h], [end[0], end[1], 0.0], [end[0], end[1], h]];
    let v: Vec<u64> = p.iter().map(|q| w.vertex(*q)).collect();
    let line = |w: &mut W, a: usize, b: usize| w.line_edge((v[a], p[a]), (v[b], p[b]), true, 1.0);
    let (axis, start, stop) = (line(&mut w, 0, 1), line(&mut w, 2, 3), line(&mut w, 4, 5));
    let (out0, out1, in0, in1) = (line(&mut w, 0, 2), line(&mut w, 1, 3), line(&mut w, 4, 0), line(&mut w, 5, 1));
    let x = [det::cos(turn), det::sin(turn), 0.0];
    let arc = |w: &mut W, a: usize, b: usize, z: f64| {
        let k = w.circle([0.0, 0.0, z], [0.0, 0.0, 1.0], x, r);
        w.add(format!("EDGE_CURVE('',#{},#{},#{k},.T.)", v[a], v[b]))
    };
    let (arc0, arc1) = (arc(&mut w, 2, 4, 0.0), arc(&mut w, 3, 5, h));
    let face = |w: &mut W, uses: &[(u64, bool)], surface: u64, same_sense: bool| {
        let oes: Vec<u64> = uses.iter().map(|&(e, o)| w.oe(e, o)).collect();
        let bound = w.bound(&oes, true, true);
        w.face(&[bound], surface, same_sense)
    };
    let s = w.plane([0.0; 3], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
    let first = face(&mut w, &[(out0, true), (start, true), (out1, false), (axis, false)], s, true);
    let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], x);
    let s = w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(r)));
    let side = face(&mut w, &[(arc0, true), (stop, true), (arc1, false), (start, false)], s, true);
    let s = w.plane(p[4], [-det::sin(sweep), det::cos(sweep), 0.0], [det::cos(sweep), det::sin(sweep), 0.0]);
    let last = face(&mut w, &[(in0, true), (axis, true), (in1, false), (stop, false)], s, true);
    let s = w.plane([0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let top = face(&mut w, &[(out1, true), (arc1, true), (in1, true)], s, true);
    let s = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let bottom = face(&mut w, &[(in0, false), (arc0, false), (out0, false)], s, false);
    let shell = closed_shell(&mut w, &[first, side, last, top, bottom]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
    w.file(&[solid])
}

/// A 300 degree sector whose round side starts `turn` rad before its cylinder's quarter line at 0
/// ([`seam_sector`]; after it where `turn` is negative), within the angle the file's 1e-7 mm makes
/// on the 10 mm radius (1e-8 rad) or past it, as an exporter whose frames are turned by a
/// rounding writes it. Whatever the turn it is the sector: one closed solid of five faces that
/// checks cleanly, of volume 300/360 π r² h. The side's form is the four quarters of a whole turn;
/// started on the quarter line a sliver after the face's start, the side's arcs had a sliver of a
/// fifth quarter (repeated control points, failing the check) at 1e-10 rad, and at 1e-8 rad its
/// trims crossed the form's seam and the side was refused.
#[test]
fn a_sector_whose_round_side_starts_a_sliver_off_its_quarter_line_reads_and_checks_cleanly() {
    let volume = 5.0 / 6.0 * PI * 10.0 * 10.0 * 2.0;
    for turn in [0.0, 1e-12, 1e-10, 1e-9, 1e-8, -1e-10, -1e-8, 5e-8] {
        let s = one_solid(&seam_sector(turn));
        assert!(!s.sheet, "{turn:e}");
        assert_eq!(counts(&s.brep), [2, 1, 5, 9, 6], "{turn:e}");
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
        let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{turn:e}: {report}");
        let measured = body.mass_properties(1e-10).unwrap().volume;
        assert!((measured - volume).abs() < 1e-9 * volume, "{turn:e}: {measured}, {volume} expected");
    }
}

/// A unit square sheet bounded by one closed edge on a closed polygon spline round it (its seam
/// at (1, 0.5)), from the vertex there to itself, or with `twin_ends` to a second VERTEX_POINT at
/// the same point.
fn spline_outline(twin_ends: bool) -> p21::Exchange {
    let mut w = W::default();
    let start = [1.0, 0.5, 0.0];
    let v = w.vertex(start);
    let end = if twin_ends { w.vertex(start) } else { v };
    let pts: Vec<u64> = [start, [1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], start].iter().map(|p| w.pt(*p)).collect();
    let c =
        w.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',1,({}),.POLYLINE_FORM.,.T.,.F.,(2,1,1,1,1,2),(0.,1.,2.,3.,4.,5.),.UNSPECIFIED.)", list(&pts)));
    let e = w.add(format!("EDGE_CURVE('',#{v},#{end},#{c},.T.)"));
    let oe = w.oe(e, true);
    let bound = w.bound(&[oe], true, true);
    let plane = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let face = w.face(&[bound], plane, true);
    let shell = w.add(format!("OPEN_SHELL('',(#{face}))"));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('',(#{shell}))"));
    w.file(&[model])
}

/// A closed spline edge written with two vertices at one point is read as the same edge written
/// with one: the whole spline, not an empty piece of it between one point and itself.
#[test]
fn a_closed_spline_edge_between_two_vertices_at_one_point_is_its_one_vertex_edge() {
    let (one, two) = (one_solid(&spline_outline(false)), one_solid(&spline_outline(true)));
    assert_eq!(counts(&two.brep), [1, 1, 1, 1, 1]);
    assert_eq!(counts(&one.brep), counts(&two.brep));
    let (a, b) = (&one.brep.edges[0], &two.brep.edges[0]);
    assert_eq!(a.curve, b.curve);
    assert_eq!(a.interval, b.interval);
    assert_eq!(b.vertices[0], b.vertices[1]);
}

/// A LINE edge between two vertices at one point is refused as the LINE edge with one vertex is:
/// joining its ends never makes an edge of no length.
#[test]
fn a_line_edge_between_two_vertices_at_one_point_is_refused_as_a_closed_edge() {
    for twin_ends in [false, true] {
        let mut w = W::default();
        let p = [1.0, 2.0, 3.0];
        let v = w.vertex(p);
        let end = if twin_ends { w.vertex(p) } else { v };
        let (o, d) = (w.pt(p), w.dir([1.0, 0.0, 0.0]));
        let vec = w.add(format!("VECTOR('',#{d},1.)"));
        let line = w.add(format!("LINE('',#{o},#{vec})"));
        let e = w.add(format!("EDGE_CURVE('',#{v},#{end},#{line},.T.)"));
        let ex = w.file(&[e]);
        with_builder(&ex, |b| {
            let err = b.edge(e).err().unwrap_or_default();
            assert!(err.contains("a closed edge on a line"), "twin ends {twin_ends}: {err}");
        });
    }
}

/// Two vertices at one point that are the two ends of a circle edge not read yet meet: a loop
/// read before that edge joins them, as the edge itself would.
#[test]
fn the_two_ends_at_one_point_of_an_edge_read_later_meet() {
    let mut w = W::default();
    let p = [3.0, 0.0, 0.0];
    let (v0, v1) = (w.vertex(p), w.vertex(p));
    let k = w.circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 3.0);
    let circle = w.add(format!("EDGE_CURVE('',#{v0},#{v1},#{k},.T.)"));
    let ex = w.file(&[circle]);
    with_builder(&ex, |b| {
        let (a, z) = (b.vertex(v0).unwrap(), b.vertex(v1).unwrap());
        assert!(b.meet(a, z).unwrap());
        let (e, _) = b.edge(circle).unwrap();
        let [s, t] = b.asm.edges[e as usize].vertices;
        assert_eq!(s, t);
    });
}

/// A circle edge from A to a second vertex C at A's point, read after an earlier loop joined A
/// with B, where B and C are the two ends of a LINE 1.5e-7 mm long (within their 1e-7 mm
/// tolerances): the circle's two ends meet as any two vertices do, so they are not joined across
/// the LINE, and the LINE keeps its two vertices.
#[test]
fn a_two_vertex_circle_never_joins_the_two_ends_of_a_line_read_after_it() {
    let mut w = W::default();
    let (a, c, bp) = ([0.0; 3], [0.0; 3], [1.5e-7, 0.0, 0.0]);
    let (va, vb, vc) = (w.vertex(a), w.vertex(bp), w.vertex(c));
    let k = w.circle([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0);
    let circle = w.add(format!("EDGE_CURVE('',#{va},#{vc},#{k},.T.)"));
    let line = w.line_edge((vb, bp), (vc, c), true, 1.0);
    let ex = w.file(&[circle, line]);
    with_builder(&ex, |b| {
        let (ia, ib) = (b.vertex(va).unwrap(), b.vertex(vb).unwrap());
        // An earlier loop meets A and B: they are apart by less than their tolerances.
        assert!(b.meet(ib, ia).unwrap());
        let _ = b.edge(circle);
        let (e, _) = b.edge(line).unwrap();
        b.join_vertices().unwrap();
        let [s, t] = b.asm.edges[e as usize].vertices;
        assert_ne!(s, t, "the LINE keeps its two vertices");
        let ic = b.vertex(vc).unwrap();
        assert_ne!(b.find(ib), b.find(ic));
    });
}

#[test]
fn a_closed_shell_beside_open_shells_reads_each_open_shell_as_a_sheet() {
    // A closed shell beside two open ones: the closed shell is a solid body and each open shell a
    // surface body of its own.
    let mut w = W::default();
    let faces = box_faces(&mut w, [0.0; 3], [1.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
    let closed = closed_shell(&mut w, &faces);
    let mut faces = box_faces(&mut w, [2.0; 3], [3.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
    faces.pop();
    let open = w.add(format!("OPEN_SHELL('',({}))", list(&faces)));
    let single = box_faces(&mut w, [5.0; 3], [6.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
    let one = w.add(format!("OPEN_SHELL('',(#{}))", single[0]));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('sheet',(#{closed},#{open},#{one}))"));
    let r = read_solids(&w.file(&[model]));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.solids.len(), 3);
    assert!(!r.solids[0].sheet);
    assert_eq!(counts(&r.solids[0].brep), [2, 1, 6, 12, 8]);
    assert!(r.solids[1].sheet && r.solids[2].sheet);
    assert_eq!(counts(&r.solids[1].brep), [1, 1, 5, 12, 8]);
    assert_eq!(counts(&r.solids[2].brep), [1, 1, 1, 4, 4]);
}

/// A box written with every edge twice (one EDGE_CURVE for each face that uses it, on the same
/// LINE) reads as the box with 12 edges: the twins are one edge each, the solid closes, and the
/// reader says so.
#[test]
fn edges_written_twice_on_one_curve_record_are_one_edge() {
    let mut w = W::default();
    let style = BoxStyle { twin_edges: Some(0.0), ..BoxStyle::default() };
    let faces = box_faces(&mut w, [0.0; 3], [1.0; 3], style, &mut |_, _| Vec::new());
    assert_eq!(w.s.matches("EDGE_CURVE(").count(), 24, "every edge is written twice");
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('twins',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    assert!(!s.sheet);
    assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8]);
    assert!(s.notes.iter().any(|n| n.contains("12 edges the file writes twice")), "{:?}", s.notes);
}

/// A straight edge written as a cubic B-spline with four collinear, evenly spaced poles that run
/// 0.75 mm off both its vertices, on a 40 x 25 x 12 block in a file stating 1e-5 mm (found while
/// testing a synthetic part). 1.5 times the gap was over the 1 mm cap on a vertex's tolerance, so
/// the edge was refused ("a vertex lies 0.75 mm off its curve"), both its faces were left out and
/// the block came in open, while the same line written as a LINE is read as the segment between
/// its vertices. The straight spline is read the same way: the block closes with its 6 faces and
/// the volume 40 * 25 * 12 = 12000 mm^3, the box its six planes bound. So it does when the
/// spline's span along its line is not the edge's: shorter, both vertices past its ends; past
/// the same end, at either end, the spline written either way (both vertices then project to one
/// end of the spline, which was refused as "a degenerate edge on a spline", while a LINE through
/// the same points tells them apart). A spline 1.2 mm off that bows 0.5 mm further between the same
/// ends is a curved edge, not a line: no tolerance a vertex may have (1 mm) covers 1.2 mm, so a
/// vertex that far off it is still refused, and two vertices past one end of it are still a
/// degenerate edge.
#[test]
fn a_straight_spline_edge_whose_vertices_lie_off_it_is_the_segment_between_them() {
    let block = |off: f64, bow: f64, span: [f64; 2]| {
        let mut w = W::default();
        let style = BoxStyle { spline_edge: Some((off, bow, span)), ..BoxStyle::default() };
        let faces = box_faces(&mut w, [0.0; 3], [40.0, 25.0, 12.0], style, &mut |_, _| Vec::new());
        assert_eq!(w.s.matches("B_SPLINE_CURVE_WITH_KNOTS(").count(), 1);
        let shell = closed_shell(&mut w, &faces);
        let solid = w.add(format!("MANIFOLD_SOLID_BREP('block',#{shell})"));
        read_solids(&w.file_with_uncertainty(&[solid], 1e-5))
    };
    // Include a vertex barely inside either end, where bounded projection can still snap it
    // to the same end as the other vertex. The edge runs 25 mm along the spline's support line.
    for span in [[0.0, 1.0], [0.2, 0.8], [1.2, 1.6], [1.6, 1.2], [-0.6, -0.2], [1.0 - 8e-8, 1.4], [1.0 - 8e-11, 1.4], [-0.4, 8e-11]] {
        let r = block(0.75, 0.0, span);
        assert!(r.failures.is_empty(), "{span:?}: {:?}", r.failures);
        assert_eq!(r.solids.len(), 1, "{span:?}");
        let s = &r.solids[0];
        assert!(!s.sheet, "{span:?}: {:?}", s.notes);
        assert!(!s.notes.iter().any(|n| n.contains("left out") || n.contains("off its curve")), "{span:?}: {:?}", s.notes);
        assert!(
            s.notes.iter().any(|n| n == "1 straight B-spline edges whose vertices lie off their curve read as the segment between them"),
            "{span:?}: {:?}",
            s.notes
        );
        assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8], "{span:?}");
        solidcore_ops::record_check::validate(&s.brep).unwrap();
        solidcore_ops::record_check::agreement(&s.brep).unwrap();
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
        assert!(body.is_manifold_solid().unwrap(), "{span:?}");
        let mass = body.mass_properties(1e-8).unwrap();
        assert!((mass.volume - 12000.0).abs() < 1e-6 * 12000.0, "{span:?}: volume {} vs 12000", mass.volume);
    }

    for (span, refusal) in [([0.0, 1.0], "a vertex lies 1.2"), ([1.2, 1.6], "a degenerate edge on a spline")] {
        let r = block(1.2, 0.5, span);
        let said = |m: &str| r.failures.iter().any(|f| f.message.contains(m)) || r.solids.iter().any(|s| s.notes.iter().any(|n| n.contains(m)));
        assert!(said(refusal), "{span:?}: {:?} {:?}", r.failures, r.solids.iter().map(|s| &s.notes).collect::<Vec<_>>());
        assert!(!said("straight B-spline edges"), "{span:?}");
        assert!(r.solids.iter().all(|s| s.sheet || s.brep.faces.len() < 6), "{span:?}");
    }
}

/// #12805: a straight edge written as a cubic B-spline that turns back on its line, on a
/// 40 x 25 x 12 block: it runs out behind its start vertex, past its end vertex, or forth, back
/// and forth again between them. Joining to a part with such an edge was refused. It is read as
/// the segment between its vertices, and a second block joined over that edge gives what the
/// two boxes hold by hand. Poles that only move forward keep the file's spline.
#[test]
fn a_straight_spline_edge_that_turns_back_is_the_segment_between_its_vertices() {
    use solidcore_ops::boolean::{BooleanOp, boolean};
    use solidcore_ops::check::CheckLevel;
    let block = |poles: [f64; 4]| {
        let mut w = W::default();
        let style = BoxStyle { spline_poles: Some(poles), ..BoxStyle::default() };
        let faces = box_faces(&mut w, [0.0; 3], [40.0, 25.0, 12.0], style, &mut |_, _| Vec::new());
        assert_eq!(w.s.matches("B_SPLINE_CURVE_WITH_KNOTS(").count(), 1);
        let shell = closed_shell(&mut w, &faces);
        let solid = w.add(format!("MANIFOLD_SOLID_BREP('block',#{shell})"));
        one_solid(&w.file(&[solid]))
    };
    let splines = |s: &Solid| s.brep.edges.iter().filter(|e| matches!(e.curve, solidcore_record::brep::Curve::Spline { .. })).count();
    let note = "1 straight B-spline edges that turn back on themselves read as the segment between their vertices";
    for poles in [[0.0, -0.4, -0.4, 1.0], [0.0, 1.4, 1.4, 1.0], [0.0, 1.8, -0.8, 1.0]] {
        let s = block(poles);
        assert!(!s.sheet, "{poles:?}: {:?}", s.notes);
        assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8], "{poles:?}");
        assert_eq!(splines(&s), 0, "{poles:?}");
        assert!(s.notes.iter().any(|n| n == note), "{poles:?}: {:?}", s.notes);
        solidcore_ops::record_check::validate(&s.brep).unwrap();
        solidcore_ops::record_check::agreement(&s.brep).unwrap();
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
        assert!(body.is_manifold_solid().unwrap(), "{poles:?}");
        let mass = body.mass_properties(1e-8).unwrap();
        assert!((mass.volume - 12000.0).abs() < 1e-6 * 12000.0, "{poles:?}: volume {} vs 12000", mass.volume);
        let check = body.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{poles:?}: {check:?}");
        // 10 x 10 x 22 mm across the long edges at x = 0, 5 x 10 x 12 of it inside the block.
        let other = solidcore_ops::make_box([-5.0, 7.0, -5.0], [10.0, 10.0, 22.0]).unwrap();
        let joined = boolean(body, other, BooleanOp::Union).unwrap().unwrap();
        let volume = joined.mass_properties(1e-8).unwrap().volume;
        assert!((volume - 13600.0).abs() < 1e-6 * 13600.0, "{poles:?}: joined {volume} vs 13600");
    }
    let s = block([0.0, 0.2, 0.7, 1.0]);
    assert_eq!(splines(&s), 1);
    assert!(!s.notes.iter().any(|n| n == note), "{:?}", s.notes);
}

/// Only the part of a spline between an edge's vertices is asked whether it turns back: this one,
/// of degree 1, runs back from its start to (-1, 0) and only forward from there. A rational one with
/// the same points says the same.
#[test]
fn a_straight_spline_turns_back_only_where_the_edge_runs() {
    use solidcore_record::brep::Curve;
    let knots = vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 5.0];
    let points = vec![[0.0; 3], [-1.0, 0.0, 0.0], [1.0, -0.001, 0.0], [2.0, 0.001, 0.0], [3.0, -0.001, 0.0], [4.0, 0.0, 0.0]];
    let homogeneous = points.iter().map(|p: &[f64; 3]| [2.0 * p[0], 2.0 * p[1], 2.0 * p[2], 2.0]).collect();
    let rational = Curve::RationalSpline { knots: knots.clone(), homogeneous };
    for c in [Curve::Spline { knots, points }, rational] {
        assert!(straight_spline(&c, 0.0011), "{c:?}");
        assert!(straight_spline_turns_back(&c, [0.0, 5.0], 0.0011), "{c:?}");
        assert!(!straight_spline_turns_back(&c, [2.0, 4.0], 0.0011), "{c:?}");
    }
}

/// Two blocks, 12 x 12 x 5 below z = 0 and 8 x 8 x 5 above it, joined through a round hole of
/// radius `r` in the faces where they meet, whose rim is loose: it keeps two opposite quarter arcs
/// of its four, and each of their two vertices stands midway between the arc ends it joins,
/// `(r, 0)` and `(0, -r)` at `(r/2, -r/2)`, so `r / sqrt(2)` mm off both.
fn blocks_joined_by_a_loose_rim(r: f64) -> Solids {
    let mut w = W::default();
    let (a, z) = (w.vertex([0.5 * r, -0.5 * r, 0.0]), w.vertex([-0.5 * r, 0.5 * r, 0.0]));
    let arc = |w: &mut W, from: u64, to: u64, side: f64| {
        // A quarter circle as one cubic: only its ends matter here.
        let k = 4.0 / 3.0 * (2f64.sqrt() - 1.0) * r;
        let poles: Vec<u64> = [[r, 0.0], [r, k], [k, r], [0.0, r]].iter().map(|p| w.pt([side * p[0], side * p[1], 0.0])).collect();
        let c = w.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.)", list(&poles)));
        w.add(format!("EDGE_CURVE('',#{from},#{to},#{c},.T.)"))
    };
    let arcs = [arc(&mut w, a, z, 1.0), arc(&mut w, z, a, -1.0)];
    // The arcs run anticlockwise about +z: a hole's bound runs clockwise about its face's normal.
    let rim = |w: &mut W, up: bool| {
        let uses = if up { [w.oe(arcs[1], false), w.oe(arcs[0], false)] } else { [w.oe(arcs[0], true), w.oe(arcs[1], true)] };
        vec![w.bound(&uses, false, true)]
    };
    let style = BoxStyle::default();
    let mut faces = box_faces(&mut w, [-6.0, -6.0, -5.0], [6.0, 6.0, 0.0], style, &mut |w, n| if n > 0.0 { rim(w, true) } else { Vec::new() });
    faces.extend(box_faces(&mut w, [-4.0, -4.0, 0.0], [4.0, 4.0, 5.0], style, &mut |w, n| if n < 0.0 { rim(w, false) } else { Vec::new() }));
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('necked',#{shell})"));
    read_solids(&w.file_with_uncertainty(&[solid], 1e-5))
}

/// A linear guide's carriage, saved by its CAD system with vertices 0.919 mm off their curves and a
/// tolerance of 0.919 mm on each, came in as surfaces with its faces there left out: the reader
/// asked for a tolerance of 1.5 times the gap, 1.38 mm, over the 1 mm a vertex may have, though
/// 1 mm covers the gap. The same loose rim on two joined blocks, 0.64 mm off (read before too) and
/// `1.3 / sqrt(2)` = 0.919 mm off: one closed solid, whose volume is the two blocks',
/// `12 * 12 * 5 + 8 * 8 * 5` = 1040 mm^3, whatever the rim, since the two faces it lies on are at
/// z = 0. `1.5 / sqrt(2)` = 1.06 mm off is past what a tolerance may cover, and is still refused.
#[test]
fn a_vertex_off_its_curve_by_less_than_the_largest_tolerance_keeps_its_faces() {
    for r in [0.9, 1.3] {
        let gap = r / 2f64.sqrt();
        let read = blocks_joined_by_a_loose_rim(r);
        assert!(read.failures.is_empty(), "{r}: {:?}", read.failures);
        assert_eq!(read.solids.len(), 1, "{r}");
        let s = &read.solids[0];
        assert!(!s.sheet, "{r}: {:?}", s.notes);
        assert!(!s.notes.iter().any(|n| n.contains("left out") || n.contains("off its curve")), "{r}: {:?}", s.notes);
        // Two blocks of 6 faces, 12 edges and 8 vertices, and the rim's two edges and vertices.
        assert_eq!(counts(&s.brep)[2..], [12, 26, 18], "{r}");
        let loose: Vec<f64> = s.brep.vertices.iter().map(|v| v.tolerance).filter(|t| *t > 0.1).collect();
        assert_eq!(loose.len(), 2, "{r}: {loose:?}");
        assert!(loose.iter().all(|t| (gap..=1.0).contains(t)), "{r}: {loose:?} covers {gap}");
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, true).unwrap();
        assert!(body.is_manifold_solid().unwrap(), "{r}");
        let mass = body.mass_properties(1e-8).unwrap();
        assert!((mass.volume - 1040.0).abs() < 1e-6 * 1040.0, "{r}: volume {} vs 1040", mass.volume);
    }
    let far = blocks_joined_by_a_loose_rim(1.5);
    let said = |m: &str| far.failures.iter().any(|f| f.message.contains(m)) || far.solids.iter().any(|s| s.notes.iter().any(|n| n.contains(m)));
    assert!(said("a vertex lies 1.06"), "{:?} {:?}", far.failures, far.solids.iter().map(|s| &s.notes).collect::<Vec<_>>());
    assert!(far.solids.iter().all(|s| s.sheet || s.brep.faces.len() < 12));
}

/// A cylinder of radius 50 and height 70 written with no seam, its top rim's vertex 0.9 mm above
/// the rim and a hair (1e-7 rad) round from the bottom's. The seam's ruling runs through both
/// vertices, so the top one is moved that hair onto it, and its tolerance then covers the rim's
/// ends, 0.9 mm away: 1.5 times that is 1.35 mm, over the 1 mm a vertex may have, so the
/// tolerance stops at 1 mm. The rim is within that of z = 70, so the volume is
/// `pi * 50^2 * 70` to within `pi * 50^2 * 1`.
#[test]
fn a_seam_through_a_rim_vertex_0_9_mm_off_keeps_its_tolerance_within_the_limit() {
    let (r, h, off, turn) = (50.0, 70.0, 0.9, 1e-7);
    let mut w = W::default();
    let v_low = w.vertex([r, 0.0, 0.0]);
    let v_high = w.vertex([r * det::cos(turn), r * det::sin(turn), h + off]);
    let rim = |w: &mut W, v: u64, z: f64| {
        let k = w.circle([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
        w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"))
    };
    let (low, high) = (rim(&mut w, v_low, 0.0), rim(&mut w, v_high, h));
    let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let cylinder = w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(r)));
    let (x, y) = (w.oe(low, true), w.oe(high, false));
    let (bx, by) = (w.bound(&[x], true, true), w.bound(&[y], false, true));
    let side = w.face(&[bx, by], cylinder, true);
    let cap = |w: &mut W, edge: u64, z: f64, top: bool| {
        let use_ = w.oe(edge, top);
        let bound = w.bound(&[use_], true, true);
        let plane = w.plane([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        w.face(&[bound], plane, top)
    };
    let (bottom, top) = (cap(&mut w, low, 0.0, false), cap(&mut w, high, h, true));
    let shell = closed_shell(&mut w, &[bottom, side, top]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
    let read = read_solids(&w.file_with_uncertainty(&[solid], 1e-5));
    assert!(read.failures.is_empty(), "{:?}", read.failures);
    assert_eq!(read.solids.len(), 1);
    let s = &read.solids[0];
    assert!(!s.sheet, "{:?}", s.notes);
    assert!(s.notes.iter().any(|n| n.contains("1 seam edges added")), "{:?}", s.notes);
    let tolerances: Vec<f64> = s.brep.vertices.iter().map(|v| v.tolerance).collect();
    assert!(tolerances.iter().all(|t| *t <= 1.0) && tolerances.iter().any(|t| *t >= off), "{tolerances:?}");
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, true).unwrap();
    assert!(body.is_manifold_solid().unwrap());
    let mass = body.mass_properties(1e-8).unwrap();
    let exact = PI * r * r * h;
    assert!((mass.volume - exact).abs() < PI * r * r, "volume {} vs {exact}", mass.volume);
}

/// Two edges on the same vertices whose curves are different records are not merged, however
/// near they lie: nothing is decided by how close two curves come (here a LINE of its own, its
/// origin 1e-9 off).
#[test]
fn edges_written_twice_on_different_curve_records_are_not_merged() {
    let mut w = W::default();
    let style = BoxStyle { twin_edges: Some(1e-9), ..BoxStyle::default() };
    let faces = box_faces(&mut w, [0.0; 3], [1.0; 3], style, &mut |_, _| Vec::new());
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('apart',#{shell})"));
    let r = read_solids(&w.file(&[solid]));
    assert!(
        !r.solids.iter().any(|s| s.notes.iter().any(|n| n.contains("written twice"))),
        "{:?}",
        r.solids.iter().map(|s| &s.notes).collect::<Vec<_>>()
    );
}

#[test]
fn a_surface_model_of_open_shells_is_a_sheet() {
    let mut w = W::default();
    let mut faces = box_faces(&mut w, [0.0; 3], [1.0, 1.0, 1.0], BoxStyle::default(), &mut |_, _| Vec::new());
    faces.pop();
    let open = w.add(format!("OPEN_SHELL('',({}))", list(&faces)));
    let single = box_faces(&mut w, [5.0; 3], [6.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
    let one = w.add(format!("OPEN_SHELL('',(#{}))", single[0]));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('sheet',(#{open},#{one}))"));
    let s = one_solid(&w.file(&[model]));
    assert!(s.sheet);
    assert_eq!(counts(&s.brep), [1, 2, 6, 12 + 4, 8 + 4]);
    assert_eq!(s.brep.regions[0].shells, [0, 1]);
    let once = s.brep.edges.iter().filter(|e| e.uses.len() == 1).count();
    assert_eq!(once, 4 + 4);

    // A closed shell in a surface model encloses a region of its own.
    let mut w = W::default();
    let faces = box_faces(&mut w, [0.0; 3], [1.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
    let shell = closed_shell(&mut w, &faces);
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('',(#{shell}))"));
    let s = one_solid(&w.file(&[model]));
    assert!(!s.sheet);
    assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8]);
}

/// A surface model of one closed shell, in a file SolidCraft wrote (its FILE_NAME preprocessor
/// version), is a closed surface: the shell bounds a region of its own, and that region is empty
/// (void), so the body holds no material (#35269). In another system's file the same model is
/// the solid the shell encloses, as other systems read it and as before. Beside an open shell, a
/// closed shell is a solid body of its own either way
/// ([`a_closed_shell_beside_open_shells_reads_each_open_shell_as_a_sheet`]).
#[test]
fn a_surface_model_of_a_closed_shell_is_a_closed_surface_only_in_our_own_file() {
    let mut w = W::default();
    let faces = box_faces(&mut w, [0.0; 3], [1.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
    let closed = closed_shell(&mut w, &faces);
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('skin',(#{closed}))"));
    let foreign = w.file(&[model]);
    let s = one_solid(&foreign);
    assert!(!s.sheet);
    assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8]);
    assert_eq!(s.brep.regions.len(), 2);
    assert!(!s.brep.regions[1].void, "another system's closed shell is a solid: {:?}", s.brep.regions);
    let mut own = foreign.clone();
    own.preprocessor = crate::write::product::PREPROCESSOR.into();
    let s = one_solid(&own);
    assert!(s.sheet);
    assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8]);
    assert_eq!(s.brep.regions.len(), 2);
    assert!(s.brep.regions[1].void, "our closed surface's inside is empty: {:?}", s.brep.regions);
}

/// A surface model of the boxes `(low, high, inward)`, each a closed shell in the order given, an
/// `inward` one used with its faces into the box. The solid read, and which box each of its shells is.
fn model_of_boxes(boxes: &[(V, V, bool)]) -> (Solid, Vec<usize>) {
    let mut w = W::default();
    let mut written = Vec::new();
    let mut shells = Vec::new();
    for &(low, high, inward) in boxes {
        let faces = box_faces(&mut w, low, high, BoxStyle::default(), &mut |_, _| Vec::new());
        let shell = closed_shell(&mut w, &faces);
        shells.push(if inward { w.add(format!("ORIENTED_CLOSED_SHELL('',*,#{shell},.F.)")) } else { shell });
        written.push(faces);
    }
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('',({}))", list(&shells)));
    let s = one_solid(&w.file(&[model]));
    assert!(!s.sheet);
    let which = s.brep.shells.iter().map(|shell| {
        let Shell::Faces { faces, .. } = shell else { panic!("a shell of faces") };
        let from = |f: u64| written.iter().position(|b| b.contains(&f)).unwrap();
        let first = from(s.face_origin[faces[0].face as usize]);
        assert!(faces.len() == 6 && faces.iter().all(|f| from(s.face_origin[f.face as usize]) == first), "each face keeps its name in the file");
        first
    });
    let which = which.collect();
    (s, which)
}

/// The regions of `s` with each shell given as the box it is ([`model_of_boxes`]), and whether each is void.
fn regions_of(s: &Solid, which: &[usize]) -> Vec<(Vec<usize>, bool)> {
    s.brep.regions.iter().map(|r| (r.shells.iter().map(|&k| which[k as usize]).collect(), r.void)).collect()
}

/// #42564: a closed shell of a surface model that lies inside another one and faces into its own
/// space is that solid's hollow, as in a solid with voids: its region is void, and the solid's
/// region lists it. Each was read as a solid of its own, whatever lay around it. The 20 mm cube
/// with a 3 x 3 x 5 mm hollow is the issue's, 8000 - 45 mm3.
#[test]
fn a_hollow_in_a_surface_model_is_void() {
    let cube = ([0.0; 3], [20.0; 3], false);
    let hollow = ([3.0; 3], [6.0, 6.0, 8.0], true);
    for (boxes, outer, inner) in [([cube, hollow], 0, 1), ([hollow, cube], 1, 0)] {
        let (s, which) = model_of_boxes(&boxes);
        assert_eq!(regions_of(&s, &which), [(vec![outer], false), (vec![outer, inner], false), (vec![inner], true)]);
        assert!((volume_of(&s) - 7955.0).abs() < 1e-6);
        // Written first, the hollow now comes last, and each face says its shell's place in the file.
        let listed = if outer == 0 { Vec::new() } else { [[1; 6], [0; 6]].concat() };
        assert_eq!(s.shell_as_listed, listed);
    }
    // two solids beside each other, the second with two hollows
    let (s, which) = model_of_boxes(&[
        cube,
        ([30.0, 0.0, 0.0], [50.0, 20.0, 20.0], false),
        ([32.0, 2.0, 2.0], [36.0, 6.0, 6.0], true),
        ([42.0, 2.0, 2.0], [46.0, 6.0, 6.0], true),
    ]);
    assert_eq!(regions_of(&s, &which), [(vec![0, 1], false), (vec![0], false), (vec![1, 2, 3], false), (vec![2], true), (vec![3], true)]);
}

/// #42564: a solid loose in a hollow, itself with a hollow: the outer hollow's region is what lies
/// between the two, so it lists the loose solid's shell. 8000 - 1728 + 512 - 64 mm3.
#[test]
fn a_solid_loose_in_a_hollow_of_a_surface_model_stays_a_solid() {
    let nested = |low: f64, inward: bool| ([low; 3], [20.0 - low; 3], inward);
    let (s, which) = model_of_boxes(&[nested(0.0, false), nested(4.0, true), nested(6.0, false), nested(8.0, true)]);
    let want = [(vec![0], false), (vec![0, 1], false), (vec![2, 3], false), (vec![1, 2], true), (vec![3], true)];
    assert_eq!(regions_of(&s, &which), want);
    assert!((volume_of(&s) - 6720.0).abs() < 1e-6);
}

/// #42564: what is no hollow, or does not tell, stays as it is read, each shell a solid of its own:
/// solids beside each other, whichever way round the file writes them, one in another's box corner or
/// inside it facing out, one written inside out in a hollow, which is only loose in it, and an inward
/// shell that lies on the wall of the solid around it or crosses it.
#[test]
fn closed_shells_of_a_surface_model_that_are_no_hollow_stay_solids() {
    let cube = ([0.0; 3], [20.0; 3], false);
    for (what, other) in [
        ("beside", ([30.0; 3], [40.0; 3], false)),
        ("beside, inside out", ([30.0; 3], [40.0; 3], true)),
        ("inside, facing out", ([5.0; 3], [10.0; 3], false)),
        ("on the wall", ([0.0, 5.0, 5.0], [5.0, 10.0, 10.0], true)),
        ("across the wall", ([15.0, 5.0, 5.0], [25.0, 10.0, 10.0], true)),
        ("around, inside out", ([-5.0; 3], [25.0; 3], true)),
    ] {
        let (s, which) = model_of_boxes(&[cube, other]);
        assert_eq!(regions_of(&s, &which), [(vec![0, 1], false), (vec![0], false), (vec![1], false)], "{what}");
    }
    let (s, which) = model_of_boxes(&[cube, ([4.0; 3], [16.0; 3], true), ([6.0; 3], [14.0; 3], true)]);
    // (the third lies in the hollow whichever way round it is written)
    assert_eq!(regions_of(&s, &which), [(vec![0], false), (vec![0, 1], false), (vec![2], false), (vec![1, 2], true)]);
}

/// #42564: a ball with a round hollow off its middle. Neither shell has a corner that tells: the
/// only vertices are the ends of the seams.
#[test]
fn a_round_hollow_in_a_ball_of_a_surface_model_is_void() {
    let mut w = W::default();
    let mut shells = Vec::new();
    for (c, radius, inward) in [([0.0; 3], 10.0, false), ([-0.6, 0.7, -0.4], 3.0, true)] {
        let (south, north) = (w.vertex([c[0], c[1], c[2] - radius]), w.vertex([c[0], c[1], c[2] + radius]));
        let k = w.circle(c, [0.0, -1.0, 0.0], [0.0, 0.0, -1.0], radius);
        let seam = w.add(format!("EDGE_CURVE('',#{south},#{north},#{k},.T.)"));
        let uses = [w.oe(seam, true), w.oe(seam, false)];
        let bound = w.bound(&uses, true, true);
        let a = w.axis(c, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let sphere = w.add(format!("SPHERICAL_SURFACE('',#{a},{})", real(radius)));
        let face = w.face(&[bound], sphere, true);
        let shell = closed_shell(&mut w, &[face]);
        shells.push(if inward { w.add(format!("ORIENTED_CLOSED_SHELL('',*,#{shell},.F.)")) } else { shell });
    }
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('',({}))", list(&shells)));
    let s = one_solid(&w.file(&[model]));
    let regions: Vec<_> = s.brep.regions.iter().map(|r| (r.shells.clone(), r.void)).collect();
    assert_eq!(regions, [(vec![0], false), (vec![0, 1], false), (vec![1], true)]);
    assert!((volume_of(&s) - 4.0 / 3.0 * std::f64::consts::PI * (1000.0 - 27.0)).abs() < 1e-3);
}

/// A solid with a void read with a face of its outer shell left out ([`read_solid_without`],
/// as the import does where that face cannot be made): the outer shell is a sheet and the void,
/// still closed, bounds its cavity, a region of its own. Its one region with the sheet made the
/// record refuse it ("a closed shell bounds two regions and encloses one"), and the whole solid
/// was lost.
#[test]
fn a_solid_with_a_void_and_a_face_left_out_keeps_its_cavity() {
    struct NoTrims;
    impl Trims for NoTrims {
        fn trims(&self, _: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
            Err("no trims".into())
        }
    }
    let mut w = W::default();
    let faces = box_faces(&mut w, [0.0; 3], [10.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
    let outer = closed_shell(&mut w, &faces);
    let inner = box_faces(&mut w, [4.0; 3], [6.0; 3], BoxStyle { flip_faces: true, ..Default::default() }, &mut |_, _| Vec::new());
    let inner = closed_shell(&mut w, &inner);
    let void = w.add(format!("ORIENTED_CLOSED_SHELL('',*,#{inner},.F.)"));
    let solid = w.add(format!("BREP_WITH_VOIDS('',#{outer},(#{void}))"));
    let ex = w.file(&[solid]);
    let skip: HashSet<u64> = [faces[0]].into_iter().collect();
    let s = read_solid_without(&ex, solid, units::Context::default(), &NoTrims, &skip).unwrap();
    solidcore_ops::record_check::validate(&s.brep).unwrap();
    assert!(s.sheet);
    // A face left out opens the outer shell: no enclosing shell is declared.
    assert!(!s.enclosing_shell_first);
    assert_eq!(counts(&s.brep)[..3], [2, 2, 11]);
    assert_eq!(s.brep.regions[0], Region { shells: vec![0, 1], void: false });
    assert_eq!(s.brep.regions[1], Region { shells: vec![1], void: true });
}

/// Five faces of a cube remain a valid open sheet when its sixth face cannot be read.
/// The note keeps the shell's id for a listed face that cannot be resolved, and names the face a
/// readable wrapper stands for.
#[test]
fn recovery_keeps_faces_when_excluded_face_provenance_is_unreadable() {
    struct NoTrims;
    impl Trims for NoTrims {
        fn trims(&self, _: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
            Err("no trims".into())
        }
    }
    for case in 0..4 {
        let mut w = W::default();
        let mut faces = box_faces(&mut w, [0.0; 3], [10.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
        let original = faces[0];
        let excluded = match case {
            0 => 999_999, // No entity with this id.
            1 => w.add("ORIENTED_FACE('',*,$,.T.)"),
            2 => w.add("ORIENTED_FACE('',*,#999999,.T.)"),
            _ => w.add(format!("ORIENTED_FACE('',*,#{original},.T.)")),
        };
        faces[0] = excluded;
        let shell = closed_shell(&mut w, &faces);
        let item = w.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
        let ex = w.file(&[item]);
        if case < 3 {
            let reads = read_faces_with(&ex, item, units::Context::default(), &NoTrims).unwrap();
            assert!(reads.iter().any(|f| f.face == excluded && f.record.is_err()));
        }
        let skip = [excluded].into_iter().collect();
        let s = read_solid_without(&ex, item, units::Context::default(), &NoTrims, &skip).unwrap();
        solidcore_ops::record_check::validate(&s.brep).unwrap();
        assert!(s.sheet);
        assert_eq!(s.brep.faces.len(), 5);
        assert_eq!(s.face_origin.iter().copied().collect::<HashSet<_>>(), faces[1..].iter().copied().collect());
        let source = if case < 3 { excluded } else { original };
        let reason = if case < 3 { "could not resolve listed face: " } else { "excluded while recovering the remaining faces" };
        let diagnostic = format!("face #{source} not imported: {reason}");
        assert!(s.notes.iter().any(|n| n.starts_with(&diagnostic)), "case {case}: {:?}", s.notes);
    }
}

/// A solid with a void of no volume: a square at z = 5 written as two triangles on each side,
/// all four faces round the diagonal they share, as FreeCAD writes a mesh's flat cavity
/// (#15018's part has 242 of them). Two faces on one side of an edge in one plane have no radial
/// order, and the solid was refused ("tangent faces do not determine a radial order"); the void
/// bounds no material, so it is left out and the solid reads as its outer shell, with a note.
#[test]
fn a_void_of_no_volume_is_left_out() {
    let mut w = W::default();
    let outer = box_faces(&mut w, [0.0; 3], [10.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
    let outer = closed_shell(&mut w, &outer);
    let ps: [V; 4] = [[2.0, 2.0, 5.0], [8.0, 2.0, 5.0], [8.0, 8.0, 5.0], [2.0, 8.0, 5.0]];
    let vs: Vec<(u64, V)> = ps.iter().map(|p| (w.vertex(*p), *p)).collect();
    let e01 = w.line_edge(vs[0], vs[1], true, 1.0);
    let e12 = w.line_edge(vs[1], vs[2], true, 1.0);
    let e23 = w.line_edge(vs[2], vs[3], true, 1.0);
    let e30 = w.line_edge(vs[3], vs[0], true, 1.0);
    let e02 = w.line_edge(vs[0], vs[2], true, 1.0);
    let triangle = |w: &mut W, uses: [(u64, bool); 3], z: V| {
        let oes: Vec<u64> = uses.iter().map(|&(e, o)| w.oe(e, o)).collect();
        let bound = w.bound(&oes, true, true);
        let plane = w.plane([5.0, 5.0, 5.0], z, [1.0, 0.0, 0.0]);
        w.face(&[bound], plane, true)
    };
    let (up, down) = ([0.0, 0.0, 1.0], [0.0, 0.0, -1.0]);
    let faces = [
        triangle(&mut w, [(e01, true), (e12, true), (e02, false)], up),
        triangle(&mut w, [(e02, true), (e23, true), (e30, true)], up),
        triangle(&mut w, [(e02, true), (e12, false), (e01, false)], down),
        triangle(&mut w, [(e30, false), (e23, false), (e02, false)], down),
    ];
    let inner = closed_shell(&mut w, &faces);
    let void = w.add(format!("ORIENTED_CLOSED_SHELL('',*,#{inner},.F.)"));
    let solid = w.add(format!("BREP_WITH_VOIDS('',#{outer},(#{void}))"));
    let s = one_solid(&w.file(&[solid]));
    assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8]);
    assert!(s.notes.iter().any(|n| n.starts_with("1 voids of no volume left out")), "{:?}", s.notes);
    // The four faces are named once, together.
    let gone: Vec<_> = s.notes.iter().filter(|n| n.contains("not imported")).collect();
    assert_eq!(gone.len(), 1, "{:?}", s.notes);
    assert!(gone[0].starts_with("4 faces not imported: its flat void shell"), "{gone:?}");
    for face in faces {
        assert!(gone[0].contains(&format!("#{face}")), "{gone:?}");
    }
}

/// Sixty faces left out for one reason are one note, naming ten of them; a face with a reason of its
/// own and the other notes keep their text and order.
#[test]
fn faces_left_out_for_one_reason_share_a_note() {
    let mut notes = vec!["gap healed".to_string()];
    notes.extend((1..=60).map(|id| format!("face #{id} not imported: no area")));
    notes.insert(3, "face #99 not imported: flat".to_string());
    notes.push("1 void left out".to_string());
    let named = (1..=10).map(|id| format!("#{id}")).collect::<Vec<_>>().join(", ");
    let shared = format!("60 faces not imported: no area (faces {named} and 50 more)");
    assert_eq!(one_note_per_reason(notes), ["gap healed", shared.as_str(), "face #99 not imported: flat", "1 void left out"]);
}

fn tetrahedron_with_doubled_voids(triangles: &[([usize; 3], V)]) -> Solid {
    let mut w = W::default();
    let points = [
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [0.0, 10.0, 10.0],
        [0.0, 0.0, 20.0],
        [1.0, 1.0, 0.0],
        [4.0, 1.0, 0.0],
        [1.0, 5.0, 0.0],
        [1.0, 1.0, 11.0],
        [2.0, 1.0, 11.0],
        [1.0, 2.0, 11.0],
        [4.0, 6.0, 10.0],
        [6.0, 4.0, 10.0],
        [5.0, 6.0, 0.0],
        [8.0, 6.0, 14.0],
    ];
    let ids = points.map(|p| w.pt(p));
    let triangle = |w: &mut W, [a, b, c]: [usize; 3], normal: V| {
        let loop_id = w.add(format!("POLY_LOOP('',({}))", list(&[ids[a], ids[b], ids[c]])));
        let bound = w.add(format!("FACE_OUTER_BOUND('',#{loop_id},.T.)"));
        let plane = w.plane(points[a], normal, sub3(points[b], points[a]));
        w.add(format!("FACE_SURFACE('',(#{bound}),#{plane},.T.)"))
    };
    let outer = [
        triangle(&mut w, [0, 2, 1], [0.0, 0.0, -1.0]),
        triangle(&mut w, [0, 1, 3], [0.0, -1.0, 0.0]),
        triangle(&mut w, [0, 3, 2], [-1.0, 0.0, 0.0]),
        triangle(&mut w, [1, 2, 3], [1.0, 1.0, 1.0]),
    ];
    let voids: Vec<_> = triangles
        .iter()
        .map(|&([a, b, c], normal)| {
            let faces = [triangle(&mut w, [a, b, c], normal), triangle(&mut w, [a, c, b], normal.map(|n| -n))];
            let shell = closed_shell(&mut w, &faces);
            w.add(format!("ORIENTED_CLOSED_SHELL('',*,#{shell},.F.)"))
        })
        .collect();
    let outer = closed_shell(&mut w, &outer);
    let file = w.add(format!("BREP_WITH_VOIDS('',#{outer},({}))", list(&voids)));
    one_solid(&w.file(&[file]))
}

fn assert_recovered_facet_area(part: &Solid, added_area: f64) {
    let measured: f64 = part
        .brep
        .faces
        .iter()
        .map(|face| {
            let [Loop::Edges { edges }] = face.loops.as_slice() else { panic!("expected one face loop") };
            let [first, second, third] = edges.as_slice() else { panic!("expected a triangle") };
            let [a, b, c] = [first, second, third].map(|edge_use| {
                let edge = &part.brep.edges[edge_use.edge as usize];
                part.brep.vertices[edge.vertices[usize::from(!edge_use.forward)] as usize].point
            });
            0.5 * len3(crate::geom::cross(sub3(b, a), sub3(c, a)))
        })
        .sum();
    // Three right triangles with 10 mm legs and an equilateral triangle with 10√2 mm sides.
    let expected = 150.0 + 50.0 * 3.0_f64.sqrt() + added_area;
    assert!((measured - expected).abs() < 1e-10, "area {measured}, expected {expected}");
}

/// A triangulated STEP can label faces below its outer shell as a doubled void. They cannot
/// bound a cavity. The four faces of the upper tetrahedron and the lower triangle are visible.
#[test]
fn an_exterior_doubled_void_keeps_its_facets_as_surfaces() {
    let part = tetrahedron_with_doubled_voids(&[([4, 5, 6], [0.0, 0.0, 1.0])]);
    let min_z = part.brep.vertices.iter().map(|v| v.point[2]).fold(f64::INFINITY, f64::min);
    assert_eq!(min_z, 0.0, "the exterior triangle is at z=0");
    assert!(part.sheet, "the facets are open surfaces");
    assert_eq!(counts(&part.brep), [1, 5, 5, 15, 15]);
    assert_recovered_facet_area(&part, 6.0);
}

/// A separate flat shell entirely inside the tetrahedron should still be dropped.
#[test]
fn an_exterior_doubled_void_does_not_recover_an_unrelated_interior_void() {
    let part = tetrahedron_with_doubled_voids(&[([4, 5, 6], [0.0, 0.0, 1.0]), ([7, 8, 9], [0.0, 0.0, 1.0])]);
    assert!(part.sheet);
    assert_eq!(counts(&part.brep), [1, 5, 5, 15, 15], "only the exterior shell adds a face");
    assert!(part.brep.vertices.iter().any(|v| v.point[2] == 0.0), "the exterior triangle is visible");
    assert!(part.brep.vertices.iter().all(|v| v.point[2] != 11.0), "the interior triangle stays omitted");
    assert_recovered_facet_area(&part, 6.0);
}

/// The triangle within the outer bounds continues the exterior sheet along their shared edge.
#[test]
fn an_exterior_doubled_void_keeps_an_edge_connected_shell_within_the_outer_bounds() {
    let part = tetrahedron_with_doubled_voids(&[([10, 11, 13], [-8.0, -8.0, 8.0]), ([7, 8, 9], [0.0, 0.0, 1.0]), ([10, 11, 12], [20.0, 20.0, 2.0])]);
    assert!(part.sheet);
    assert_eq!(counts(&part.brep), [1, 6, 6, 18, 18]);
    assert!(part.brep.vertices.iter().any(|v| v.point == [8.0, 6.0, 14.0]), "the connected triangle is visible");
    assert!(part.brep.vertices.iter().all(|v| v.point[2] != 11.0), "the interior triangle stays omitted");
    assert_recovered_facet_area(&part, 201.0_f64.sqrt() + 4.0 * 3.0_f64.sqrt());
}

#[test]
fn a_solid_with_a_void() {
    let mut w = W::default();
    let outer = box_faces(&mut w, [0.0; 3], [10.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
    let outer = closed_shell(&mut w, &outer);
    let inner = box_faces(&mut w, [4.0; 3], [6.0; 3], BoxStyle { flip_faces: true, ..Default::default() }, &mut |_, _| Vec::new());
    let inner = closed_shell(&mut w, &inner);
    let void = w.add(format!("ORIENTED_CLOSED_SHELL('',*,#{inner},.F.)"));
    let solid = w.add(format!("BREP_WITH_VOIDS('',#{outer},(#{void}))"));
    let before = crate::kernel::shell_signs_certified();
    let s = one_solid(&w.file(&[solid]));
    assert_eq!(crate::kernel::shell_signs_certified() - before, 0, "the estimate keeps both shells' sides: no certified enclosure");
    assert_eq!(counts(&s.brep), [3, 2, 12, 24, 16]);
    assert_eq!(s.brep.regions[0], Region { shells: vec![0], void: false });
    assert_eq!(s.brep.regions[1], Region { shells: vec![0, 1], void: false });
    assert_eq!(s.brep.regions[2], Region { shells: vec![1], void: true });
    // Both shells' sides met by the volume estimate: the region lists the enclosing shell
    // first, as declared.
    assert!(s.enclosing_shell_first);
    faces_away(&s.brep, 0, |_| [5.0; 3]);
    // The void's faces face into the cavity, out of the material around it.
    for (shell, p, n) in sides(&s.brep) {
        if shell == 1 {
            let d = sub3([5.0; 3], p);
            assert!(d[0] * n[0] + d[1] * n[1] + d[2] * n[2] > 0.0, "{p:?} {n:?}");
        }
    }
}

/// A reader that makes no trims.
struct NoTrims;
impl Trims for NoTrims {
    fn trims(&self, _: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
        Err("no trims".into())
    }
}

/// A file in millimetres or inches, with the same source coordinates in either unit.
fn void_file(mut w: W, solid: u64, inch: bool) -> p21::Exchange {
    if !inch {
        return w.file(&[solid]);
    }
    let mm = w.add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    let factor = w.add(format!("LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#{mm})"));
    let length = w.add(format!("(CONVERSION_BASED_UNIT('INCH',#{factor})LENGTH_UNIT()NAMED_UNIT(*))"));
    let angle = w.add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))");
    let context =
        w.add(format!("(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#{length},#{angle}))REPRESENTATION_CONTEXT('',''))"));
    w.add(format!("ADVANCED_BREP_SHAPE_REPRESENTATION('',(#{solid}),#{context})"));
    parse(&w.s)
}

fn box_void(w: &mut W, lo: V, hi: V) -> u64 {
    let faces = box_faces(w, lo, hi, BoxStyle::default(), &mut |_, _| Vec::new());
    let shell = closed_shell(w, &faces);
    w.add(format!("ORIENTED_CLOSED_SHELL('',*,#{shell},.F.)"))
}

fn block_with_voids(boxes: &[(V, V)], inch: bool) -> (p21::Exchange, u64) {
    let mut w = W::default();
    let faces = box_faces(&mut w, [-5.0; 3], [5.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
    let outer = closed_shell(&mut w, &faces);
    let voids: Vec<_> = boxes.iter().map(|&(lo, hi)| box_void(&mut w, lo, hi)).collect();
    let solid = w.add(format!("BREP_WITH_VOIDS('',#{outer},({}))", list(&voids)));
    (void_file(w, solid, inch), solid)
}

#[test]
fn a_void_proved_outside_its_outer_shell_is_left_out_with_a_note() {
    for inch in [false, true] {
        let scale: f64 = if inch { 25.4 } else { 1.0 };
        for (lo, hi, outside) in [([-1.0; 3], [1.0; 3], false), ([8.0, -1.0, -1.0], [10.0, 1.0, 1.0], true)] {
            let (ex, _) = block_with_voids(&[(lo, hi)], inch);
            let s = one_solid(&ex);
            let (volume, check) = volume_and_check(&s);
            // A 10³ block less a 2³ cavity only when the cavity lies inside it.
            let expected = (if outside { 1000.0 } else { 992.0 }) * det::powi(scale, 3);
            assert!((volume - expected).abs() < 1e-6 * det::powi(scale, 3), "{volume} != {expected}");
            assert!(check.is_valid(), "{check}");
            assert_eq!(s.brep.shells.len(), if outside { 1 } else { 2 });
            assert_eq!(s.brep.faces.len(), if outside { 6 } else { 12 });
            assert_eq!(s.notes.iter().any(|n| n.contains("void shell lies wholly outside")), outside, "{:?}", s.notes);
            if outside {
                // the block's own faces, as the file numbers them (written before any void)
                let (whole, _) = block_with_voids(&[([-1.0; 3], [1.0; 3])], inch);
                let block: HashSet<u64> = one_solid(&whole).face_origin.iter().copied().take(6).collect();
                assert_eq!(s.face_origin.len(), 6);
                assert_eq!(s.face_origin.iter().copied().collect::<HashSet<u64>>(), block);
                assert_eq!(s.edge_origin.len(), s.brep.edges.len());
                assert!(!s.enclosing_shell_first);
                assert!(s.notes.iter().any(|n| n.starts_with("6 faces not imported:")), "{:?}", s.notes);
            }
        }
    }
}

#[test]
fn touching_and_wall_crossing_voids_are_kept_as_written() {
    for inch in [false, true] {
        let scale: f64 = if inch { 25.4 } else { 1.0 };
        // Nested/touching, straddling, and an exterior shell touching the wall at x=5.
        for (lo, hi) in [([3.0, -1.0, -1.0], [5.0, 1.0, 1.0]), ([4.0, -1.0, -1.0], [6.0, 1.0, 1.0]), ([5.0, -1.0, -1.0], [7.0, 1.0, 1.0])] {
            let (ex, _) = block_with_voids(&[(lo, hi)], inch);
            let s = one_solid(&ex);
            assert_eq!(s.brep.shells.len(), 2);
            assert_eq!(s.brep.faces.len(), 12);
            assert!(s.notes.is_empty(), "{:?}", s.notes);
            // Preserve today's signed shell sum, 10³ - 2³ = 992 source units³.
            // Crossing/touching shells are deliberately not claimed to be valid cavities.
            let volume: f64 = (0..2).map(|shell| crate::kernel::shell_volume_estimate(&s.brep, shell).unwrap().0).sum();
            assert!((volume - 992.0 * det::powi(scale, 3)).abs() < 1e-6 * det::powi(scale, 3), "{volume}");
        }
    }
}

#[test]
fn leaving_out_one_exterior_void_keeps_the_interior_void() {
    for inch in [false, true] {
        let scale: f64 = if inch { 25.4 } else { 1.0 };
        let (ex, _) = block_with_voids(&[([8.0, -1.0, -1.0], [10.0, 1.0, 1.0]), ([-1.0; 3], [1.0; 3])], inch);
        let s = one_solid(&ex);
        assert_eq!(s.brep.shells.len(), 2);
        assert_eq!(s.brep.faces.len(), 12);
        assert!(s.enclosing_shell_first);
        // The block's and the second void's faces as the file numbers them, none of the first's.
        let (both, _) = block_with_voids(&[([2.0, -1.0, -1.0], [4.0, 1.0, 1.0]), ([-1.0; 3], [1.0; 3])], inch);
        let origins = one_solid(&both).face_origin;
        let kept: HashSet<u64> = origins.iter().take(6).chain(origins.iter().skip(12)).copied().collect();
        assert_eq!(s.face_origin.iter().copied().collect::<HashSet<u64>>(), kept);
        let (volume, check) = volume_and_check(&s);
        // Only the interior 2³ cavity removes material from the 10³ block.
        assert!((volume - 992.0 * det::powi(scale, 3)).abs() < 1e-6 * det::powi(scale, 3), "{volume}");
        assert!(check.is_valid(), "{check}");
    }
}

#[test]
fn a_void_inside_a_cylinders_box_but_outside_its_surface_is_left_out() {
    for inch in [false, true] {
        let scale: f64 = if inch { 25.4 } else { 1.0 };
        let mut w = W::default();
        let c = cylinder(&mut w, [0.0; 2], 5.0, [-5.0, 5.0]);
        let wall = side(&mut w, &c, true);
        let caps: Vec<_> = c
            .circles
            .into_iter()
            .zip([-5.0, 5.0])
            .zip([false, true])
            .map(|((circle, z), forward)| {
                let edge = w.oe(circle, forward);
                let bound = w.bound(&[edge], true, true);
                let plane = w.plane([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
                w.face(&[bound], plane, forward)
            })
            .collect();
        let outer = closed_shell(&mut w, &[caps[0], wall, caps[1]]);
        // All corners lie in [-5,5]³ but x²+y² >= 4²+4² = 32 > 5².
        let void = box_void(&mut w, [4.0, 4.0, -0.05], [4.1, 4.1, 0.05]);
        let solid = w.add(format!("BREP_WITH_VOIDS('',#{outer},(#{void}))"));
        let ex = void_file(w, solid, inch);
        if !inch {
            // The same round surface written only as a spline has no exact escape ray
            // in the record query. Even with clearance, an undecided ray must keep it.
            let mut uncertain = read_solid_as_sheets(&ex, solid, units::Context::default(), &NoTrims).unwrap();
            for face in &mut uncertain.brep.faces {
                if matches!(face.surface, BSurface::Cylinder { .. }) {
                    face.surface = face.nurbs.as_deref().cloned().unwrap();
                }
            }
            assert!(crate::kernel::outside_voids(&uncertain.brep).is_empty());
        }
        let before = crate::kernel::void_probes();
        let s = one_solid(&ex);
        assert!(crate::kernel::void_probes() > before, "the shell boxes overlap: exact queries are needed");
        assert_eq!(s.brep.shells.len(), 1);
        assert!(s.notes.iter().any(|n| n.contains("void shell lies wholly outside")), "{:?}", s.notes);
        let (volume, check) = volume_and_check(&s);
        // The exterior cube removes no material: pi * 5² * 10 = 250 pi.
        let expected = 250.0 * std::f64::consts::PI * det::powi(scale, 3);
        assert!((volume - expected).abs() < 1e-6 * det::powi(scale, 3), "{volume} != {expected}");
        assert!(check.is_valid(), "{check}");
    }
}

#[test]
fn hundreds_of_disjoint_void_boxes_need_no_face_probes() {
    let boxes: Vec<_> = (0..256)
        .map(|i| {
            let x = 8.0 + 3.0 * f64::from(i);
            ([x, -1.0, -1.0], [x + 2.0, 1.0, 1.0])
        })
        .collect();
    let (ex, _) = block_with_voids(&boxes, false);
    let before = crate::kernel::void_probes();
    let s = one_solid(&ex);
    assert_eq!(crate::kernel::void_probes() - before, 0, "disjoint boxes decide before rays or face distances");
    assert_eq!(s.brep.shells.len(), 1);
    assert_eq!(s.brep.faces.len(), 6);
    // None of these 256 exterior cubes removes material: 10³ = 1000 mm³.
    assert!((volume_of(&s) - 1000.0).abs() < 1e-6);
}

#[test]
fn an_open_outer_shell_keeps_an_exterior_void() {
    let (ex, item) = block_with_voids(&[([8.0, -1.0, -1.0], [10.0, 1.0, 1.0])], false);
    let face = item_shells(&ex, item).unwrap().0[0];
    let face = shell_faces(&ex, face).unwrap().0[0];
    let s = read_solid_without(&ex, item, units::Context::default(), &NoTrims, &HashSet::from([face])).unwrap();
    assert_eq!(s.brep.shells.len(), 2);
    assert_eq!(s.brep.faces.len(), 11);
    assert!(!s.notes.iter().any(|n| n.contains("void shell lies wholly outside")), "{:?}", s.notes);
}

/// A six-shell solid, as a user's part with five voids is: the outer shell out and every void
/// into its cavity, each side put there by the volume estimate, so the read runs no certified
/// enclosure at all and still declares the file's shell order.
#[test]
fn a_solid_with_five_voids_is_oriented_without_an_enclosure() {
    let mut w = W::default();
    let outer = box_faces(&mut w, [0.0; 3], [10.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
    let outer = closed_shell(&mut w, &outer);
    let centres = [[1.5, 5.0, 5.0], [3.25, 5.0, 5.0], [5.0, 5.0, 5.0], [6.75, 5.0, 5.0], [8.5, 5.0, 5.0]];
    let mut voids = Vec::new();
    for centre in centres {
        let lo = [centre[0] - 0.5, 4.5, 4.5];
        let hi = [centre[0] + 0.5, 5.5, 5.5];
        let inner = box_faces(&mut w, lo, hi, BoxStyle { flip_faces: true, ..Default::default() }, &mut |_, _| Vec::new());
        let inner = closed_shell(&mut w, &inner);
        voids.push(w.add(format!("ORIENTED_CLOSED_SHELL('',*,#{inner},.F.)")));
    }
    let solid = w.add(format!("BREP_WITH_VOIDS('',#{outer},({}))", list(&voids)));
    let before = crate::kernel::shell_signs_certified();
    let s = one_solid(&w.file(&[solid]));
    assert_eq!(crate::kernel::shell_signs_certified() - before, 0, "six shells, no certified enclosure");
    assert_eq!(counts(&s.brep), [7, 6, 36, 72, 48]);
    assert!(s.enclosing_shell_first);
    faces_away(&s.brep, 0, |_| [5.0; 3]);
    for (shell, p, n) in sides(&s.brep) {
        if shell > 0 {
            let d = sub3(centres[shell - 1], p);
            assert!(d[0] * n[0] + d[1] * n[1] + d[2] * n[2] > 0.0, "shell {shell}: {p:?} {n:?}");
        }
    }
}

/// #35840: an inside-out void in a `BREP_WITH_VOIDS` must still be turned inward even when the
/// outer shell's sign cannot be settled (for example because a spline lid has > 4096 control
/// points along `v`, exceeding both the quadrature and enclosure work budgets). The outer shell
/// stays as read (`enclosing_shell_first == false`), while the void is turned inward so its
/// volume is subtracted instead of added, the kernel check passes with zero failures, and a
/// boolean cut through the cavity succeeds.
#[test]
fn an_inside_out_void_is_still_turned_when_the_outer_shell_exceeds_the_work_budget() {
    use solidcore_ops::body::make_box;
    use solidcore_ops::boolean::{BooleanOp, boolean};

    let mut w = W::default();
    let poles = 4_097usize;
    let degree = 3usize;
    let spans = poles - degree;
    let length = 40.96_f64;
    let width = 10.0_f64;

    // Clamped uniform knot vector of length poles + degree + 1 over [0, spans].
    let mut knot_vec = Vec::with_capacity(poles + degree + 1);
    knot_vec.extend(std::iter::repeat_n(0.0_f64, degree + 1));
    for i in 1..spans {
        knot_vec.push(i as f64);
    }
    knot_vec.extend(std::iter::repeat_n(spans as f64, degree + 1));

    // Exact Marsden blossom for y(u) = length * (u / spans) and z(u) = 10 + 4 t (1 - t), t = u / spans.
    let s = spans as f64;
    let yz = |i: usize| -> (f64, f64) {
        let (k1, k2, k3) = (knot_vec[i + 1], knot_vec[i + 2], knot_vec[i + 3]);
        let lin = (k1 + k2 + k3) / (3.0 * s);
        let quad = (k1 * k2 + k2 * k3 + k3 * k1) / (3.0 * s * s);
        (length * lin, 10.0 + 4.0 * (lin - quad))
    };

    let mults = (0..=spans).map(|i| if i == 0 || i == spans { degree + 1 } else { 1 }.to_string()).collect::<Vec<_>>().join(",");
    let knots = (0..=spans).map(|i| format!("{i}.")).collect::<Vec<_>>().join(",");

    // Two u-rows (x = 0 and x = width), each with 4097 v-control points along y.
    let rows: Vec<Vec<u64>> = [0.0_f64, width]
        .iter()
        .map(|&x| {
            (0..poles)
                .map(|i| {
                    let (y, z) = yz(i);
                    w.pt([x, y, z])
                })
                .collect()
        })
        .collect();
    let curve = |w: &mut W, ids: &[u64]| {
        w.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',{degree},({}),.UNSPECIFIED.,.F.,.F.,({mults}),({knots}),.UNSPECIFIED.)", list(ids)))
    };
    let (left_c, right_c) = (curve(&mut w, &rows[0]), curve(&mut w, &rows[1]));

    let corners: [V; 4] = [[0.0, 0.0, 0.0], [width, 0.0, 0.0], [width, length, 0.0], [0.0, length, 0.0]];
    let lids: [V; 4] = [[0.0, 0.0, 10.0], [width, 0.0, 10.0], [width, length, 10.0], [0.0, length, 10.0]];
    let low: Vec<(u64, V)> = corners.iter().map(|p| (w.vertex(*p), *p)).collect();
    let high: Vec<(u64, V)> = lids.iter().map(|p| (w.vertex(*p), *p)).collect();

    let top_left = w.add(format!("EDGE_CURVE('',#{},#{},#{left_c},.T.)", high[0].0, high[3].0));
    let top_right = w.add(format!("EDGE_CURVE('',#{},#{},#{right_c},.T.)", high[1].0, high[2].0));
    let mut line = |a: (u64, V), z: (u64, V)| {
        let d = sub3(z.1, a.1);
        w.line_edge(a, z, true, len3(d))
    };
    let (ab, bc, dc, da) = (line(low[0], low[1]), line(low[1], low[2]), line(low[3], low[2]), line(low[3], low[0]));
    let (a_up, b_up, c_up, d_up) = (line(low[0], high[0]), line(low[1], high[1]), line(low[2], high[2]), line(low[3], high[3]));
    let (top_front, top_back) = (line(high[0], high[1]), line(high[3], high[2]));

    // B-spline surface: degree 1 in u (2 poles along x), degree 3 in v (4097 poles along y).
    // Natural normal ∂u × ∂v points along +z (outward).
    let net = rows.iter().map(|row| format!("({})", list(row))).collect::<Vec<_>>().join(",");
    let lid = w
        .add(format!("B_SPLINE_SURFACE_WITH_KNOTS('',1,{degree},({net}),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),({mults}),(0.,1.),({knots}),.UNSPECIFIED.)"));
    let face = |w: &mut W, uses: &[(u64, bool)], surface: u64| {
        let oes: Vec<u64> = uses.iter().map(|&(e, o)| w.oe(e, o)).collect();
        let bound = w.bound(&oes, true, true);
        w.face(&[bound], surface, true)
    };
    let mut outer_faces = vec![face(&mut w, &[(top_front, true), (top_right, true), (top_back, false), (top_left, false)], lid)];
    let planes: [(V, V, V, [(u64, bool); 4]); 5] = [
        ([0.0, 0.0, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [(da, false), (dc, true), (bc, false), (ab, false)]),
        ([0.0, 0.0, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [(ab, true), (b_up, true), (top_front, false), (a_up, false)]),
        ([0.0, length, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [(d_up, true), (top_back, true), (c_up, false), (dc, false)]),
        ([0.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [(a_up, true), (top_left, true), (d_up, false), (da, true)]),
        ([width, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [(bc, true), (c_up, true), (top_right, false), (b_up, false)]),
    ];
    for (o, z, x, uses) in planes {
        let p = w.plane(o, z, x);
        outer_faces.push(face(&mut w, &uses, p));
    }
    let outer = closed_shell(&mut w, &outer_faces);

    // Inside-out 4×4×4 box void centred at (5, 20, 5): faces point outward (+volume) instead of
    // into the cavity, as exporters that flip ORIENTED_CLOSED_SHELL over inward faces produce.
    let inner_faces = box_faces(&mut w, [3.0, 18.0, 3.0], [7.0, 22.0, 7.0], BoxStyle::default(), &mut |_, _| Vec::new());
    let inner = closed_shell(&mut w, &inner_faces);
    let void = w.add(format!("ORIENTED_CLOSED_SHELL('',*,#{inner},.T.)"));
    let solid = w.add(format!("BREP_WITH_VOIDS('lid block',#{outer},(#{void}))"));

    let s = one_solid(&w.file(&[solid]));
    assert!(!s.sheet);
    assert_eq!(s.brep.shells.len(), 2);
    assert_eq!(s.brep.faces.len(), 12);
    // Outer shell exceeds both quadrature and enclosure budgets, so enclosing_shell_first is false.
    assert!(crate::kernel::shell_volume_estimate(&s.brep, 0).is_none());
    let err = crate::kernel::shell_volume_positive(&s.brep, 0).unwrap_err();
    assert!(err.contains("work budget"), "{err}");
    assert!(!s.enclosing_shell_first);

    // Every void face must now point inward toward the cavity centre (5, 20, 5).
    for (shell, p, n) in sides(&s.brep) {
        if shell == 1 {
            let d = sub3([5.0, 20.0, 5.0], p);
            assert!(d[0] * n[0] + d[1] * n[1] + d[2] * n[2] > 0.0, "void face still points outward: {p:?} {n:?}");
        }
    }

    // Exact volume = outer - void (not outer + void), zero check failures, and box cut succeeds.
    let outer_vol = width * length * (10.0 + 2.0 / 3.0);
    let expected_vol = outer_vol - 64.0;
    let (body, _) = solidcore_ops::Body::from_record(&s.brep, s.enclosing_shell_first).unwrap();
    let check = body.check(solidcore_ops::CheckLevel::All).unwrap();
    assert_eq!(check.failures, 0, "{check:?}");
    let vol = body.volume(1e-7).unwrap();
    assert!((vol - expected_vol).abs() < 1e-6 * expected_vol, "volume {vol} vs expected {expected_vol} (outer+void={})", outer_vol + 64.0);

    let cutter = make_box([-5.0, 10.0, 5.0], [20.0, 10.0, 20.0]).unwrap();
    let cut = boolean(body, cutter, BooleanOp::Subtract).unwrap().expect("cut through void should produce a solid");
    let cut_check = cut.check(solidcore_ops::CheckLevel::All).unwrap();
    assert_eq!(cut_check.failures, 0, "{cut_check:?}");
    let cut_vol = cut.volume(1e-7).unwrap();
    assert!(cut_vol > 0.0 && cut_vol < vol, "cut volume {cut_vol} vs {vol}");
}

/// A void written facing out, as the outer shell faces: the volume estimate does not support
/// the side its place gives it, so the certified enclosure still runs and turns it into the
/// cavity.
#[test]
fn a_void_written_facing_out_is_turned_by_the_certified_check() {
    let mut w = W::default();
    let outer = box_faces(&mut w, [0.0; 3], [10.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
    let outer = closed_shell(&mut w, &outer);
    let inner = box_faces(&mut w, [4.0; 3], [6.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
    let inner = closed_shell(&mut w, &inner);
    let solid = w.add(format!("BREP_WITH_VOIDS('',#{outer},(#{inner}))"));
    let before = crate::kernel::shell_signs_certified();
    let s = one_solid(&w.file(&[solid]));
    assert_eq!(crate::kernel::shell_signs_certified() - before, 1, "the void's side, against its place, is certified");
    assert!(s.enclosing_shell_first);
    faces_away(&s.brep, 0, |_| [5.0; 3]);
    for (shell, p, n) in sides(&s.brep) {
        if shell == 1 {
            let d = sub3([5.0; 3], p);
            assert!(d[0] * n[0] + d[1] * n[1] + d[2] * n[2] > 0.0, "{p:?} {n:?}");
        }
    }
}

/// A solid with a void whose outer shell lists one face against its neighbours: parity repair
/// settles the relative sides, and stage 13 then certifies every shell's absolute side, so the
/// declared order is kept.
#[test]
fn a_parity_repaired_solid_with_a_void_certifies_every_shell() {
    let mut w = W::default();
    let outer = box_faces(&mut w, [0.0; 3], [10.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
    let listed = outer.first().copied().map(|first| {
        let against = w.add(format!("ORIENTED_FACE('',*,#{first},.F.)"));
        let mut listed = vec![against];
        listed.extend(outer.iter().copied().skip(1));
        listed
    });
    let outer = w.add(format!("CLOSED_SHELL('',({}))", list(&listed.unwrap_or_default())));
    let inner = box_faces(&mut w, [4.0; 3], [6.0; 3], BoxStyle { flip_faces: true, ..Default::default() }, &mut |_, _| Vec::new());
    let inner = closed_shell(&mut w, &inner);
    let void = w.add(format!("ORIENTED_CLOSED_SHELL('',*,#{inner},.F.)"));
    let solid = w.add(format!("BREP_WITH_VOIDS('',#{outer},(#{void}))"));
    let before = crate::kernel::shell_signs_certified();
    let s = one_solid(&w.file(&[solid]));
    assert_eq!(crate::kernel::shell_signs_certified() - before, 2, "every repaired shell's absolute side is certified");
    assert!(s.enclosing_shell_first);
    faces_away(&s.brep, 0, |_| [5.0; 3]);
    for (shell, p, n) in sides(&s.brep) {
        if shell == 1 {
            let d = sub3([5.0; 3], p);
            assert!(d[0] * n[0] + d[1] * n[1] + d[2] * n[2] > 0.0, "{p:?} {n:?}");
        }
    }
}

/// A unit square sheet on z = 0 whose edge from (1, 0) to (1, 1) is a B-spline (quadratic, its
/// middle point off centre so its parameter is not proportional to length), written along or
/// against its curve.
fn spline_sheet(same_sense: bool, closed_basis: bool) -> p21::Exchange {
    let mut w = W::default();
    let ps = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
    let vs: Vec<(u64, V)> = ps.iter().map(|p| (w.vertex(*p), *p)).collect();
    let e0 = w.line_edge(vs[0], vs[1], true, 1.0);
    let e1 = if closed_basis {
        // A closed polygon spline with its seam halfway up x = 1: the edge from (1, 0) to
        // (1, 1) along it crosses the seam.
        let pts: Vec<u64> =
            [[1.0, 0.5, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.5, 0.0]].iter().map(|p| w.pt(*p)).collect();
        let c = w
            .add(format!("B_SPLINE_CURVE_WITH_KNOTS('',1,({}),.POLYLINE_FORM.,.T.,.F.,(2,1,1,1,1,2),(0.,1.,2.,3.,4.,5.),.UNSPECIFIED.)", list(&pts)));
        w.add(format!("EDGE_CURVE('',#{},#{},#{c},.T.)", vs[1].0, vs[2].0))
    } else {
        let order: [V; 3] =
            if same_sense { [[1.0, 0.0, 0.0], [1.0, 0.2, 0.0], [1.0, 1.0, 0.0]] } else { [[1.0, 1.0, 0.0], [1.0, 0.8, 0.0], [1.0, 0.0, 0.0]] };
        let pts: Vec<u64> = order.iter().map(|p| w.pt(*p)).collect();
        let c = w.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',2,({}),.UNSPECIFIED.,.F.,.F.,(3,3),(2.,5.),.UNSPECIFIED.)", list(&pts)));
        let sc = w.add(format!("SURFACE_CURVE('',#{c},(),.CURVE_3D.)"));
        w.add(format!("EDGE_CURVE('',#{},#{},#{sc},{})", vs[1].0, vs[2].0, b(same_sense)))
    };
    let e2 = w.line_edge(vs[2], vs[3], false, 1.0);
    let e3 = w.line_edge(vs[3], vs[0], true, 1.0);
    let oes: Vec<u64> = [e0, e1, e2, e3].iter().map(|e| w.oe(*e, true)).collect();
    let bound = w.bound(&oes, true, true);
    let plane = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let face = w.face(&[bound], plane, true);
    let shell = w.add(format!("OPEN_SHELL('',(#{face}))"));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('',(#{shell}))"));
    w.file(&[model])
}

#[test]
fn spline_edges_get_their_vertices_parameters() {
    for same_sense in [true, false] {
        let s = one_solid(&spline_sheet(same_sense, false));
        assert_eq!(counts(&s.brep), [1, 1, 1, 4, 4]);
        let e = s.brep.edges.iter().find(|e| matches!(e.curve, BCurve::Spline { .. })).unwrap();
        assert_eq!(e.interval, [2.0, 5.0]);
        let BCurve::Spline { knots, .. } = &e.curve else { panic!() };
        assert_eq!(knots, &[2.0, 2.0, 2.0, 5.0, 5.0, 5.0]);
        let [a, z] = e.vertices.map(|v| s.brep.vertices[v as usize].point);
        assert_eq!((a, z), if same_sense { ([1.0, 0.0, 0.0], [1.0, 1.0, 0.0]) } else { ([1.0, 1.0, 0.0], [1.0, 0.0, 0.0]) });
    }
    // This closed polygon spline's right edge crosses its original seam.
    let s = one_solid(&spline_sheet(true, true));
    assert_eq!(counts(&s.brep), [1, 1, 1, 4, 4]);
    let edge = s.brep.edges.iter().find(|e| matches!(e.curve, BCurve::Spline { .. })).unwrap();
    let eval = CurveEval::new(&edge.curve).unwrap();
    let [a, b] = edge.interval;
    for i in 0..=16 {
        let p = eval.point(a + (b - a) * f64::from(i) / 16.0).unwrap();
        assert!((p.x - 1.0).abs() < 1e-12 && p.z.abs() < 1e-12, "{p:?}");
        assert!((p.y - f64::from(i) / 16.0).abs() < 1e-12, "{p:?}");
    }
}

/// The issue's exact rational circles have their seam at +X and edge ends at ±Y.
/// Both caps and one side used to be discarded when their edges crossed that seam.
#[test]
fn a_cylinder_with_edges_across_closed_spline_seams_is_solid() {
    let ex = p21::parse(include_str!("../tests/fixtures/closed-spline-cylinder.step")).unwrap();
    let s = one_solid(&ex);
    assert_eq!(counts(&s.brep), [2, 1, 4, 6, 4]);
    assert!(!s.sheet);
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
    assert!(body.is_manifold_solid().unwrap());
    let mass = body.mass_properties(1e-6).unwrap();
    assert!((mass.volume - 2.0 * PI).abs() < 1e-3, "{mass:?}");
    assert!((mass.area - 6.0 * PI).abs() < 1e-3, "{mass:?}");
}

#[test]
fn closed_spline_seam_mapping_preserves_sense_and_geometry() {
    let points = vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.], [0., 0., 0.]];
    let knots = vec![0., 0., 1., 2., 3., 4., 4.];
    let polynomial = BCurve::Spline { knots: knots.clone(), points: points.clone() };
    let rational = BCurve::RationalSpline {
        knots,
        homogeneous: points.iter().zip([2., 3., 4., 2., 1.]).map(|(p, w)| [p[0] * w, p[1] * w, p[2] * w, w]).collect(),
    };
    for curve in [polynomial, rational, BCurve::Polyline { points }] {
        let original = CurveEval::new(&curve).unwrap();
        let lo = original.point(3.25).unwrap();
        let hi = original.point(0.75).unwrap();
        let array = |p: Vec3| [p.x, p.y, p.z];
        for sense in [true, false] {
            let (ps, pe) = if sense { (array(lo), array(hi)) } else { (array(hi), array(lo)) };
            let mapped = open_or_closed(curve.clone(), ps, pe, sense, false, 1e-7).unwrap();
            assert_eq!(mapped.with_step, sense);
            assert!(!mapped.sense_mismatch);
            assert_eq!(mapped.interval, [3.25, 4.75], "retain exact sampled parameters");
            let rotated = CurveEval::new(&mapped.curve).unwrap();
            for i in 0..=32 {
                let t = 3.25 + 1.5 * f64::from(i) / 32.;
                let old_t = if t >= 4. { t - 4. } else { t };
                assert!(rotated.point(t).unwrap().dist(original.point(old_t).unwrap()) < 1e-12, "{t}");
            }
        }
        assert!(open_or_closed(curve.clone(), array(lo), array(lo), true, false, 1e-7).is_err());
    }
}

/// A vertex on a helix-like spline whose turns lie closer together than its samples (#22991):
/// the nearest sample is on the next turn, yet the edge ends at the vertex, on its own turn.
#[test]
fn an_edge_on_a_tightly_wound_spline_ends_on_its_vertexs_own_turn() {
    let points = (0..30)
        .map(|i| {
            let a = f64::from(i) * 100f64.to_radians();
            [10.0 * det::cos(a), 10.0 * det::sin(a), 0.5 * a / TAU]
        })
        .collect();
    let knots = [vec![0.0; 3], (1..28).map(f64::from).collect(), vec![28.0; 3]].concat();
    let curve = BCurve::Spline { knots, points };
    let eval = CurveEval::new(&curve).unwrap();
    let array = |p: Vec3| [p.x, p.y, p.z];
    let (ps, pe) = (array(eval.point(0.0).unwrap()), array(eval.point(14.07).unwrap()));
    let m = open_or_closed(curve, ps, pe, true, false, 1e-7).unwrap();
    assert!(m.with_step);
    assert!(m.interval[0] == 0.0 && (m.interval[1] - 14.07).abs() < 1e-9, "{:?}", m.interval);
}

/// An edge with one vertex runs round its curve the way its `same_sense` says, wherever on a
/// closed curve the vertex is (#25088: it was always read as along the curve, so a rim written
/// against its spline lost its solid).
#[test]
fn a_closed_edge_on_a_spline_keeps_its_sense() {
    let points = vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.], [0., 0., 0.]];
    let curve = BCurve::Spline { knots: vec![0., 0., 1., 2., 3., 4., 4.], points };
    // At the curve's seam, and half way round it.
    for vertex in [[0., 0., 0.], [1., 1., 0.]] {
        for sense in [true, false] {
            let mapped = open_or_closed(curve.clone(), vertex, vertex, sense, true, 1e-7).unwrap();
            assert_eq!(mapped.with_step, sense, "vertex {vertex:?}");
            assert!(!mapped.sense_mismatch);
        }
    }
}

#[test]
fn vertex_parameters_on_lines_conics_and_splines() {
    let tol = 1e-7;
    // A line written with magnitude 2: the record's line spans one magnitude, the interval is
    // in its parameter.
    let line = Curve::Line { origin: [1.0, 0.0, 0.0], direction: [0.0, 1.0, 0.0], magnitude: 2.0 };
    let m = map_edge(&line, [1.0, 7.0, 0.0], [1.0, 3.0, 0.0], true, false, false, tol).unwrap();
    assert_eq!(m.interval, [0.0, 2.0]);
    assert!(!m.with_step && m.sense_mismatch);
    assert_eq!(m.curve, BCurve::Line { start: [1.0, 3.0, 0.0], end: [1.0, 5.0, 0.0] });
    assert!(map_edge(&line, [1.0, 7.0, 0.0], [1.0, 7.0, 0.0], true, true, true, tol).is_err());
    // A circle, either way round, and a full turn.
    let position = Placement { origin: [0.0; 3], axis: [0.0, 0.0, 1.0], ref_direction: [1.0, 0.0, 0.0] };
    let circle = Curve::Circle { position, radius: 2.0 };
    let (s, e) = ([0.0, 2.0, 0.0], [-2.0, 0.0, 0.0]);
    let m = map_edge(&circle, s, e, true, false, false, tol).unwrap();
    assert!((m.interval[0] - FRAC_PI_2).abs() < 1e-15 && (m.interval[1] - PI).abs() < 1e-15 && m.with_step);
    let m = map_edge(&circle, s, e, false, false, false, tol).unwrap();
    assert!((m.interval[0] - PI).abs() < 1e-15 && (m.interval[1] - (TAU + FRAC_PI_2)).abs() < 1e-14 && !m.with_step, "{:?}", m.interval);
    let m = map_edge(&circle, e, e, false, true, true, tol).unwrap();
    assert!((m.interval[1] - m.interval[0] - TAU).abs() < 1e-15);
    // An ellipse's parameter is not the polar angle.
    let ellipse = Curve::Ellipse { position, semi_axis_1: 4.0, semi_axis_2: 1.0 };
    let t: f64 = 0.7;
    let p = [4.0 * det::cos(t), det::sin(t), 0.0];
    let m = map_edge(&ellipse, [4.0, 0.0, 0.0], p, true, false, false, tol).unwrap();
    assert!(m.interval[0].abs() < 1e-15 && (m.interval[1] - t).abs() < 1e-14, "{:?}", m.interval);
    // A hyperbola edge: rational quadratic pieces on the STEP parameters of its ends, through
    // the hyperbola's points; a parabola: one Bézier whose parameter is STEP's.
    let (a, b) = (3.0, 2.0);
    let hyperbola = Curve::Hyperbola { position, semi_axis: a, semi_imag_axis: b };
    let at = |t: f64| [a * det::cosh(t), b * det::sinh(t), 0.0];
    let m = map_edge(&hyperbola, at(1.5), at(-2.5), true, false, false, tol).unwrap();
    assert_eq!(m.interval, [-2.5, 1.5]);
    assert!(!m.with_step && m.sense_mismatch);
    let c = CurveEval::new(&m.curve).unwrap();
    for k in 0..=40 {
        let p = c.point(-2.5 + 4.0 * f64::from(k) / 40.0).unwrap();
        assert!((det::powi(p.x / a, 2) - det::powi(p.y / b, 2) - 1.0).abs() < 1e-12 && p.x > 0.0, "{p:?}");
    }
    for t in [-2.5, -0.5, 0.5, 1.5] {
        assert!(c.point(t).unwrap().dist(v3(at(t))) < 1e-12, "{t}");
    }
    let parabola = Curve::Parabola { position, focal_dist: 0.5 };
    let at = |t: f64| [0.5 * t * t, t, 0.0];
    let m = map_edge(&parabola, at(-1.0), at(3.0), true, false, false, tol).unwrap();
    assert_eq!(m.interval, [-1.0, 3.0]);
    let c = CurveEval::new(&m.curve).unwrap();
    for k in 0..=8 {
        let t = -1.0 + 0.5 * f64::from(k);
        assert!(c.point(t).unwrap().dist(v3(at(t))) < 1e-12, "{t}");
    }
    // Unsupported curves.
    let offset = Curve::OffsetCurve3d {
        basis: std::sync::Arc::new(line),
        distance: 1.0,
        self_intersect: crate::geom::Logical::False,
        ref_direction: [0.0, 0.0, 1.0],
    };
    assert!(map_edge(&offset, s, e, true, false, false, tol).unwrap_err().contains("not supported yet: OFFSET_CURVE_3D"));
}

/// A rational quadratic circle of radius 2 in quarters, from (2, 0), running on for `quarters`
/// quarter turns (more than four: a full turn and then some, as a record keeps a turn unrolled).
fn quarter_circle_spline(quarters: usize) -> Curve {
    let corners = [[2.0, 0.0], [2.0, 2.0], [0.0, 2.0], [-2.0, 2.0], [-2.0, 0.0], [-2.0, -2.0], [0.0, -2.0], [2.0, -2.0]];
    let points: Vec<P3> = (0..=2 * quarters).map(|i| corners[i % 8]).map(|[x, y]| [x, y, 0.0]).collect();
    let weights: Vec<f64> = (0..points.len()).map(|i| if i % 2 == 0 { 1.0 } else { std::f64::consts::FRAC_1_SQRT_2 }).collect();
    let mut multiplicities = vec![3];
    multiplicities.extend(std::iter::repeat_n(2, quarters - 1));
    multiplicities.push(3);
    Curve::BSpline(Box::new(crate::geom::BSplineCurve {
        degree: 2,
        points,
        weights: Some(weights),
        knots: (0..=quarters).map(|k| k as f64).collect(),
        multiplicities,
        form: crate::geom::CurveForm::Unspecified,
        closed: crate::geom::Logical::False,
        self_intersect: crate::geom::Logical::Unknown,
        knot_spec: crate::geom::KnotSpec::Unspecified,
    }))
}

/// The seam of the last wall of #21379's swept tube, as its file writes it: a rational cubic
/// (weights 1 up to rounding) 48 mm long, about 700 mm from the origin. Three of its points lie
/// on a circle of radius 8.6 km, and the rest of it lies microns off that circle: it is no
/// circle, and read as one it lay about 4 µm off its wall, which was then started anew a sliver
/// off its seam. A
/// rational quadratic quarter circle of radius 500 at the same distance is still its circle. Both
/// stay so moved 50 m off: the bound is at the spline's own size, wherever it lies. A spline with
/// a point that is not a number is no circle.
#[test]
fn a_nearly_straight_rational_spline_far_from_the_origin_is_not_a_circle() {
    let moved = |b: &crate::geom::BSplineCurve, by: f64| crate::geom::BSplineCurve {
        points: b.points.iter().map(|p| [p[0] + by, p[1], p[2]]).collect(),
        ..b.clone()
    };
    let seam = crate::geom::BSplineCurve {
        degree: 3,
        points: vec![
            [681.260037996487, 187.44692670357483, 52.85495796514432],
            [680.9158873817419, 191.38065431391036, 54.27139725475507],
            [680.2537941324069, 198.9485961621376, 56.9964316584237],
            [679.3160225935635, 209.66758248669714, 60.856078497380125],
            [678.5127273075279, 218.84917330359616, 64.16212726839862],
            [677.8622207424097, 226.28433846458321, 66.83933124789313],
            [677.4874017361843, 230.568439785698, 68.3819177764027],
            [677.3222395706246, 232.45620871116463, 69.06165148653872],
        ],
        weights: Some(vec![1.0, 1.0, 1.0000000000000002, 0.9999999999999993, 1.0000000000000002, 0.9999999999999998, 1.0, 1.0]),
        knots: vec![3.0, 3.262194489040001, 3.5044250097276883, 3.7144522474345854, 3.8741747496344305, 4.0],
        multiplicities: vec![4, 1, 1, 1, 1, 4],
        form: crate::geom::CurveForm::Unspecified,
        closed: crate::geom::Logical::False,
        self_intersect: crate::geom::Logical::Unknown,
        knot_spec: crate::geom::KnotSpec::Unspecified,
    };
    let (r, o) = (500.0, [700.0, 200.0, 50.0]);
    let arc = crate::geom::BSplineCurve {
        degree: 2,
        points: vec![[o[0] + r, o[1], o[2]], [o[0] + r, o[1] + r, o[2]], [o[0], o[1] + r, o[2]]],
        weights: Some(vec![1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0]),
        knots: vec![0.0, 1.0],
        multiplicities: vec![3, 3],
        form: crate::geom::CurveForm::Unspecified,
        closed: crate::geom::Logical::False,
        self_intersect: crate::geom::Logical::Unknown,
        knot_spec: crate::geom::KnotSpec::Unspecified,
    };
    for by in [0.0, 5e4] {
        assert!(swept::spline_circle(&moved(&seam, by)).is_none(), "seam moved {by}");
        let Some((Curve::Circle { position, radius }, swept)) = swept::spline_circle(&moved(&arc, by)) else {
            panic!("a quarter circle moved {by} is a circle")
        };
        assert!((radius - r).abs() <= 1e-9 * r, "moved {by}: radius {radius}");
        assert!((swept - std::f64::consts::FRAC_PI_2).abs() <= 1e-9, "moved {by}: swept {swept}");
        let centre = [o[0] + by, o[1], o[2]];
        assert!(position.origin.iter().zip(centre).all(|(a, b)| (a - b).abs() <= 1e-9 * r), "moved {by}: {:?}", position.origin);
    }
    let mut broken = arc.clone();
    broken.points[1][2] = f64::NAN;
    assert!(swept::spline_circle(&broken).is_none());
}

/// A straight edge of #20805's body, as SolidCraft's STEP export writes it: a rational cubic
/// (weights 1 up to rounding) 3.2 mm long in the plane y = 9.5. It lies within 1e-9 of its size
/// of a circle of radius about 8.8e8 mm through three of its points, but that arc bows out of
/// its chord by less than a nanometre: read as that circle, the edge's NURBS form had a control
/// point 1e9 mm out, and SMLib refused the face, so the body did not import. It stays a spline.
/// A rational quadratic arc of 0.01 rad on a circle of radius 500 bows out by about 6 µm, and
/// is still its circle.
#[test]
fn a_straight_rational_spline_within_reach_of_a_huge_circle_is_not_a_circle() {
    let edge = crate::geom::BSplineCurve {
        degree: 3,
        points: vec![
            [16.133668494811765, 9.5, 4.030554845216747],
            [16.139917155358653, 9.5, 3.998557674207527],
            [16.152412811677777, 9.5, 3.93457083163494],
            [16.17115594164661, 9.5, 3.8385932073155997],
            [16.18989959508731, 9.5, 3.742612681612636],
            [16.214890770645724, 9.5, 3.6146405817892404],
            [16.3648384186678, 9.499999999999998, 2.8468048370734045],
            [16.521034038738428, 9.5, 2.04697515073184],
            [16.677229505962494, 9.5, 1.2471462484944809],
            [16.70846881885804, 9.5, 1.0871794216147013],
            [16.733459628692405, 9.5, 0.9592089735993286],
            [16.74595542658399, 9.5, 0.8952222206177156],
            [16.75220388779743, 9.5, 0.8632255139657978],
        ],
        weights: Some(vec![
            1.0,
            1.0,
            1.0000000000000002,
            0.9999999999999999,
            0.9999999999999998,
            1.0000000000000002,
            0.9999999999999982,
            0.9999999999999997,
            1.0,
            0.9999999999999993,
            1.0,
            1.0,
            1.0,
        ]),
        knots: vec![
            1.0,
            1.0303031031089829,
            1.0606061639094815,
            1.0909091782520413,
            1.1212122050429691,
            1.1818182528475165,
            1.8181817601383314,
            1.8787878080049896,
            1.9393938500035603,
            1.9696969063938021,
            2.0,
        ],
        multiplicities: vec![4, 1, 1, 1, 1, 1, 1, 1, 1, 1, 4],
        form: crate::geom::CurveForm::Unspecified,
        closed: crate::geom::Logical::False,
        self_intersect: crate::geom::Logical::Unknown,
        knot_spec: crate::geom::KnotSpec::Unspecified,
    };
    assert!(swept::spline_circle(&edge).is_none(), "{:?}", swept::spline_circle(&edge));
    let (r, half) = (500.0, 0.005_f64);
    let arc = crate::geom::BSplineCurve {
        degree: 2,
        points: vec![[r * det::cos(half), -r * det::sin(half), 0.0], [r / det::cos(half), 0.0, 0.0], [r * det::cos(half), r * det::sin(half), 0.0]],
        weights: Some(vec![1.0, det::cos(half), 1.0]),
        knots: vec![0.0, 1.0],
        multiplicities: vec![3, 3],
        form: crate::geom::CurveForm::Unspecified,
        closed: crate::geom::Logical::False,
        self_intersect: crate::geom::Logical::Unknown,
        knot_spec: crate::geom::KnotSpec::Unspecified,
    };
    let Some((Curve::Circle { radius, .. }, swept)) = swept::spline_circle(&arc) else { panic!("a 0.01 rad arc is a circle") };
    assert!((radius - r).abs() <= 1e-6 * r, "radius {radius}");
    assert!((swept - 2.0 * half).abs() <= 1e-9, "swept {swept}");
}

/// A circle is accepted on the whole of the spline, not at sample points: a quarter circle with
/// knots 0.1, 0.101, 0.102 and 0.103 inserted is still its circle, and with the one control
/// point whose basis function lives on [0.1, 0.103] moved 1 mm out of the circle, or out of its
/// plane, it is not. That point is zero at every one of the 65 samples k/64 (6/64 < 0.1 and
/// 0.103 < 7/64), so the moved spline matches the circle at all of them and departs from it
/// only between two of them.
#[test]
fn a_spline_that_departs_from_its_circle_between_the_samples_is_not_a_circle() {
    let (r, o) = (500.0, [700.0, 200.0, 50.0]);
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let mut knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let mut h: Vec<[f64; 4]> = vec![[o[0] + r, o[1], o[2], 1.0], [(o[0] + r) * w, (o[1] + r) * w, o[2] * w, w], [o[0], o[1] + r, o[2], 1.0]];
    // Boehm's insertion of one knot into the degree 2 spline, on homogeneous points.
    for t in [0.1, 0.101, 0.102, 0.103] {
        let k = knots.iter().rposition(|u| *u <= t).unwrap();
        let mut next = Vec::with_capacity(h.len() + 1);
        for i in 0..=h.len() {
            next.push(if i + 2 <= k {
                h[i]
            } else if i > k {
                h[i - 1]
            } else {
                let a = (t - knots[i]) / (knots[i + 2] - knots[i]);
                std::array::from_fn(|c| a * h[i][c] + (1.0 - a) * h[i - 1][c])
            });
        }
        h = next;
        knots.insert(k + 1, t);
    }
    let spline = |h: &[[f64; 4]]| crate::geom::BSplineCurve {
        degree: 2,
        points: h.iter().map(|q| [q[0] / q[3], q[1] / q[3], q[2] / q[3]]).collect(),
        weights: Some(h.iter().map(|q| q[3]).collect()),
        knots: vec![0.0, 0.1, 0.101, 0.102, 0.103, 1.0],
        multiplicities: vec![3, 1, 1, 1, 1, 3],
        form: crate::geom::CurveForm::Unspecified,
        closed: crate::geom::Logical::False,
        self_intersect: crate::geom::Logical::Unknown,
        knot_spec: crate::geom::KnotSpec::Unspecified,
    };
    let circle = spline(&h);
    let Some((Curve::Circle { radius, .. }, _)) = swept::spline_circle(&circle) else { panic!("the quarter circle with knots inserted is a circle") };
    assert!((radius - r).abs() <= 1e-9 * r, "radius {radius}");
    // Point 3's basis function is the one on knots 0.1 to 0.103.
    assert_eq!(&knots[3..=6], &[0.1, 0.101, 0.102, 0.103]);
    let q = h[3];
    let p = [q[0] / q[3], q[1] / q[3], q[2] / q[3]];
    let out = [p[0] - o[0], p[1] - o[1]];
    let reach = det::hypot(out[0], out[1]);
    for (name, by) in [("out of the circle", [out[0] / reach, out[1] / reach, 0.0]), ("out of its plane", [0.0, 0.0, 1.0])] {
        let mut moved = h.clone();
        moved[3] = [(p[0] + by[0]) * q[3], (p[1] + by[1]) * q[3], (p[2] + by[2]) * q[3], q[3]];
        let moved = spline(&moved);
        for k in 0..=64 {
            let s = f64::from(k) / 64.0;
            let (a, b) = (circle.point(s).unwrap(), moved.point(s).unwrap());
            assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 1e-12 * r), "{name}: sample {k} moved");
        }
        let (a, b) = (circle.point(0.1015).unwrap(), moved.point(0.1015).unwrap());
        assert!(a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum::<f64>() > 0.25, "{name}: the spline departs between the samples");
        assert!(swept::spline_circle(&moved).is_none(), "a spline moved {name} between the samples is a circle");
    }
}

/// A full circle written unclamped, as some writers give a closed rational circle: nine points
/// of the square's corners and edge midpoints, knots −0.25, 0 (twice) … 1 (twice), 1.25. Over its
/// domain [0, 1] a degree 2 spline does not use its outermost knots, so it is the circle the
/// clamped knots give, and it reads as that circle, a full turn. 0.49.0 refused it, as the proof
/// on its control points took only clamped knots, and a revolved round on it lost its face
/// (tangency-labs/solidcore#3401).
#[test]
fn a_circle_written_with_unclamped_knots_is_a_circle() {
    let (r, o) = (2.0, [-3.0, -132.0, 152.7]);
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let corners = [(1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (-1.0, 1.0), (-1.0, 0.0), (-1.0, -1.0), (0.0, -1.0), (1.0, -1.0), (1.0, 0.0)];
    let circle = crate::geom::BSplineCurve {
        degree: 2,
        points: corners.iter().map(|(x, z)| [o[0] + r * x, o[1], o[2] + r * z]).collect(),
        weights: Some((0..9).map(|i| if i % 2 == 1 { w } else { 1.0 }).collect()),
        knots: vec![-0.25, 0.0, 0.25, 0.5, 0.75, 1.0, 1.25],
        multiplicities: vec![1, 2, 2, 2, 2, 2, 1],
        form: crate::geom::CurveForm::Unspecified,
        closed: crate::geom::Logical::True,
        self_intersect: crate::geom::Logical::False,
        knot_spec: crate::geom::KnotSpec::Unspecified,
    };
    let Some((Curve::Circle { position, radius }, swept)) = swept::spline_circle(&circle) else { panic!("the unclamped circle is a circle") };
    assert!((radius - r).abs() <= 1e-9 * r, "radius {radius}");
    assert!((swept.abs() - std::f64::consts::TAU).abs() <= 1e-9, "swept {swept}");
    assert!(position.origin.iter().zip(o).all(|(a, b)| (a - b).abs() <= 1e-9 * r), "{:?}", position.origin);
    // Off its circle it is still refused: the point at its far side moved 1 mm out.
    let mut off = circle.clone();
    off.points[4][0] -= 1.0;
    assert!(swept::spline_circle(&off).is_none(), "a spline off its circle is a circle");
}

#[test]
fn a_closed_edge_on_a_spline_that_runs_on_past_a_full_turn_is_the_turn_between_its_passes() {
    // Five quarters from (2, 0): the curve passes (0, 2) at 1 and again at 5, its end. A
    // record's turn whose seam moved is written so, and read back the edge is that turn.
    let tol = 1e-7;
    let five = quarter_circle_spline(5);
    let m = map_edge(&five, [0.0, 2.0, 0.0], [0.0, 2.0, 0.0], true, true, true, tol).unwrap();
    assert!((m.interval[0] - 1.0).abs() < 1e-9 && (m.interval[1] - 5.0).abs() < 1e-9, "{:?}", m.interval);
    assert!(m.with_step && !m.sense_mismatch);
    // Passing (2, 0) at 0 and 4: the same, the first pass at the curve's start.
    let m = map_edge(&five, [2.0, 0.0, 0.0], [2.0, 0.0, 0.0], true, true, true, tol).unwrap();
    assert!(m.interval[0].abs() < 1e-9 && (m.interval[1] - 4.0).abs() < 1e-9, "{:?}", m.interval);
    // Three quarters pass each point once: no loop there to be the edge.
    let three = quarter_circle_spline(3);
    assert!(map_edge(&three, [0.0, 2.0, 0.0], [0.0, 2.0, 0.0], true, true, true, tol).unwrap_err().contains("closed edge on an open curve"));
    // Nine quarters pass (0, 2) three times: which turn is the edge is not known.
    let nine = quarter_circle_spline(9);
    assert!(map_edge(&nine, [0.0, 2.0, 0.0], [0.0, 2.0, 0.0], true, true, true, tol).unwrap_err().contains("closed edge on an open curve"));
}

use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// The file's solids: `cube` with `edit` applied to its text.
fn edited(edit: impl Fn(&str) -> String) -> Solids {
    let mut w = W::default();
    let faces = box_faces(&mut w, [0.0; 3], [1.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
    let mut extra = W { s: String::new(), n: w.n };
    extra.add(format!("ADVANCED_BREP_SHAPE_REPRESENTATION('',(#{solid}),#{})", w.n + 100));
    let text = edit(&(w.s + &extra.s));
    read_solids(&parse(&text))
}

/// The cube with its first edge's LINE replaced by a CURVE_REPLICA of a line 7 mm lower, moved up
/// by a transformation operator (what FreeCAD writes for a repeated edge).
fn replica_edge(t: &str) -> String {
    let at = t.find("=LINE('',#").expect("a line");
    let (_, line_id) = t[..at].rsplit_once('#').expect("an id");
    let tail = &t[at + "=LINE('',#".len()..];
    let (point, tail) = tail.split_once(",#").expect("a vector");
    let (vector, _) = tail.split_once(')').expect("the end");
    let pt = t.split_once(&format!("#{point}=CARTESIAN_POINT('',(")).expect("the point").1;
    let xyz: Vec<f64> = pt.split_once(')').unwrap().0.split(',').map(|v| v.parse().unwrap()).collect();
    let replaced = t.replacen(&format!("#{line_id}=LINE('',#{point},#{vector})"), &format!("#{line_id}=CURVE_REPLICA('',#9003,#9004)"), 1);
    format!(
        "{replaced}#9001=CARTESIAN_POINT('',({},{},{}));#9002=CARTESIAN_POINT('',(0.,0.,7.));#9003=LINE('',#9001,#{vector});#9004=CARTESIAN_TRANSFORMATION_OPERATOR_3D('','',$,$,#9002,$,$);",
        real(xyz[0]),
        real(xyz[1]),
        real(xyz[2] - 7.0)
    )
}

#[test]
fn an_edge_on_a_curve_replica_is_the_moved_curve() {
    let plain = edited(str::to_string);
    let moved = edited(|t| {
        let edited = replica_edge(t);
        assert!(edited.contains("CURVE_REPLICA"), "the edit did not apply");
        edited
    });
    assert!(moved.failures.is_empty(), "{:?}", moved.failures);
    assert_eq!(moved.solids.len(), 1);
    let (a, b) = (&plain.solids[0].brep, &moved.solids[0].brep);
    solidcore_ops::record_check::validate(b).unwrap();
    assert_eq!(counts(a), counts(b));
    // The replica's edge is the plain cube's edge: same curve, same interval.
    assert_eq!(a.edges[0].curve, b.edges[0].curve);
    assert_eq!(a.edges[0].interval, b.edges[0].interval);
}

/// The cube with its first face's PLANE replaced by a SURFACE_REPLICA of a plane 7 mm lower, moved
/// up by the operator `op` (#2340: what one writer puts under a solid's repeated face).
fn replica_face(t: &str, op: &str) -> String {
    let (head, tail) = t.split_once("=PLANE('',#").expect("a plane");
    let (_, plane_id) = head.rsplit_once('#').expect("an id");
    let (placement, _) = tail.split_once(')').expect("the end");
    let axes = t.split_once(&format!("#{placement}=AXIS2_PLACEMENT_3D('',#")).expect("the placement").1;
    let (point, axes) = axes.split_once(",#").expect("the axes");
    let (axes, _) = axes.split_once(')').expect("the end");
    let pt = t.split_once(&format!("#{point}=CARTESIAN_POINT('',(")).expect("the point").1;
    let xyz: Vec<f64> = pt.split_once(')').unwrap().0.split(',').map(|v| v.parse().unwrap()).collect();
    let replaced = t.replacen(&format!("#{plane_id}=PLANE('',#{placement})"), &format!("#{plane_id}=SURFACE_REPLICA('',#9005,#9004)"), 1);
    format!(
        "{replaced}#9001=CARTESIAN_POINT('',({},{},{}));#9002=CARTESIAN_POINT('',(0.,0.,7.));#9003=AXIS2_PLACEMENT_3D('',#9001,#{axes});#9005=PLANE('',#9003);#9006=DIRECTION('',(1.,0.,0.));#9007=DIRECTION('',(0.,1.,0.));#9008=DIRECTION('',(0.,0.,1.));#9004=CARTESIAN_TRANSFORMATION_OPERATOR_3D{op};",
        real(xyz[0]),
        real(xyz[1]),
        real(xyz[2] - 7.0)
    )
}

#[test]
fn a_face_on_a_surface_replica_is_the_moved_surface() {
    let plain = edited(str::to_string);
    for op in ["('','',#9006,#9007,#9002,1.,#9008)", "('',#9006,#9007,#9002,1.,#9008)", "('',$,$,#9002,$,$)"] {
        let moved = edited(|t| {
            let edited = replica_face(t, op);
            assert!(edited.contains("SURFACE_REPLICA"), "the edit did not apply");
            edited
        });
        assert!(moved.failures.is_empty(), "{op}: {:?}", moved.failures);
        assert_eq!(moved.solids.len(), 1, "{op}");
        let (a, b) = (&plain.solids[0].brep, &moved.solids[0].brep);
        solidcore_ops::record_check::validate(b).unwrap();
        assert_eq!(counts(a), counts(b), "{op}");
        // The replica's face lies on the plain cube's plane.
        assert_eq!(a.faces[0].surface, b.faces[0].surface, "{op}");
    }
}

#[test]
fn hostile_topology_is_an_error_never_a_panic() {
    // Sanity: unedited, the cube reads.
    assert_eq!(edited(str::to_string).solids.len(), 1);
    let cases: Vec<(&str, Box<dyn Fn(&str) -> String>)> = vec![
        ("missing shell", Box::new(|t: &str| t.replace("MANIFOLD_SOLID_BREP('',#", "MANIFOLD_SOLID_BREP('',#9999"))),
        ("missing face", Box::new(|t: &str| t.replacen("CLOSED_SHELL('',(#", "CLOSED_SHELL('',(#9999,#", 1))),
        (
            "a face twice",
            Box::new(|t: &str| {
                let (head, rest) = t.split_once("CLOSED_SHELL('',(#").unwrap();
                let first: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                format!("{head}CLOSED_SHELL('',(#{first},#{rest}")
            }),
        ),
        (
            "a face missing",
            Box::new(|t: &str| {
                let (head, rest) = t.split_once("CLOSED_SHELL('',(#").unwrap();
                let (_, rest) = rest.split_once(',').unwrap();
                format!("{head}CLOSED_SHELL('',({rest}")
            }),
        ),
        (
            "a cycle of oriented faces",
            Box::new(|t: &str| format!("{t}#9000=ORIENTED_FACE('',*,#9000,.T.);").replacen("CLOSED_SHELL('',(#", "CLOSED_SHELL('',(#9000,#", 1)),
        ),
        (
            "a cycle of oriented edges",
            Box::new(|t: &str| format!("{t}#9000=ORIENTED_EDGE('',*,*,#9000,.T.);").replacen("EDGE_LOOP('',(#", "EDGE_LOOP('',(#9000,#", 1)),
        ),
        (
            "an open loop",
            Box::new(|t: &str| {
                let (head, rest) = t.split_once("EDGE_LOOP('',(#").unwrap();
                let (_, rest) = rest.split_once(',').unwrap();
                format!("{head}EDGE_LOOP('',({rest}")
            }),
        ),
        ("an unsupported vertex", Box::new(|t: &str| t.replacen("=VERTEX_POINT(", "=VERTEX_X(", 1))),
        ("an unsupported edge", Box::new(|t: &str| t.replacen("=EDGE_CURVE(", "=SUBEDGE(", 1))),
        (
            "a vertex that is a direction",
            Box::new(|t: &str| {
                let (head, rest) = t.split_once("VERTEX_POINT('',#").unwrap();
                let (_, rest) = rest.split_once(')').unwrap();
                let d: String = t.split_once("=DIRECTION").unwrap().0.rsplit('#').next().unwrap().to_string();
                format!("{head}VERTEX_POINT('',#{d}){rest}")
            }),
        ),
        ("a face on a hyperbola's plane", Box::new(|t: &str| t.replacen("PLANE('',", "HYPERBOLA('',", 1))),
        (
            "a huge loop",
            Box::new(|t: &str| {
                let (head, rest) = t.split_once("EDGE_LOOP('',(#").unwrap();
                let first: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                let many = format!("#{first},").repeat(MAX_LOOP + 1);
                format!("{head}EDGE_LOOP('',({many}#{rest}")
            }),
        ),
        (
            "a degenerate torus",
            Box::new(|t: &str| {
                let (head, rest) = t.split_once("PLANE('',#").unwrap();
                let a: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                let (_, rest) = rest.split_once(')').unwrap();
                format!("{head}DEGENERATE_TOROIDAL_SURFACE('',#{a},1.,2.,.T.){rest}")
            }),
        ),
        (
            "a non-boolean same_sense",
            Box::new(|t: &str| {
                let (head, rest) = t.split_once("ADVANCED_FACE(").unwrap();
                format!("{head}ADVANCED_FACE({}", rest.replacen(",.T.);", ",.U.);", 1))
            }),
        ),
        ("an unsupported loop", Box::new(|t: &str| t.replacen("EDGE_LOOP(", "POLY_LOOP(", 1))),
    ];
    for (what, edit) in cases {
        let r = edited(edit);
        assert!(r.solids.is_empty() && r.failures.len() == 1, "{what}: {:?} {}", r.failures, r.solids.len());
        eprintln!("{what}: {}", r.failures[0].message);
    }
}

/// The step-conformance parts (SolidCraft's tests/step-conformance, CC0): every one reads, its
/// faces facing out of its material; the NURBS cylinder, dome and torus ring, whose faces wind
/// around a spline closed on itself in u without a seam edge, get one along its boundary column.
/// The parts live in SolidCraft's tree, where solidcore is vendored; outside it this has nothing
/// to read.
#[test]
fn step_conformance_parts() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/step-conformance");
    if !dir.is_dir() {
        return;
    }
    let mut paths: Vec<_> =
        std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "step")).collect();
    paths.sort();
    assert_eq!(paths.len(), 17);
    for path in paths {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let r = read_solids(&p21::parse(&std::fs::read_to_string(&path).unwrap()).unwrap());
        assert!(r.failures.is_empty() && r.solids.len() == 1, "{name}: {:?}", r.failures);
        let b = &r.solids[0].brep;
        solidcore_ops::record_check::validate(b).unwrap();
        solidcore_ops::record_check::agreement(b).unwrap();
        assert_eq!(b.regions.len(), 2, "{name}");
    }
}

/// #17740: the conformance parts' NURBS cylinder and dome, whose spline circles their faces'
/// frames take about 1e-16 rad past a quarter line. Each circle's form ends on its knots (its
/// interval whole quarters, not 5.55e-17 past one), so the kernel proves its pcurves' gaps
/// from their spans, and every edge, the seams too, keeps the file's 1e-7 mm.
#[test]
fn spline_circles_a_rounding_past_a_quarter_line_end_on_it() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/step-conformance");
    if !dir.is_dir() {
        return;
    }
    for (name, circles) in [("cylinder_nurbs", 2), ("dome_nurbs", 2)] {
        let r = read_solids(&p21::parse(&std::fs::read_to_string(dir.join(format!("{name}.step"))).unwrap()).unwrap());
        assert!(r.failures.is_empty() && r.solids.len() == 1, "{name}: {:?}", r.failures);
        let b = &r.solids[0].brep;
        let on_grid: Vec<_> = b.edges.iter().filter(|e| e.nurbs.is_some()).map(|e| e.interval).collect();
        assert_eq!(on_grid.len(), circles, "{name}: {on_grid:?}");
        assert!(on_grid.iter().flatten().all(|t| t.fract() == 0.0), "{name}: {on_grid:?}");
        for e in &b.edges {
            assert_eq!(e.tolerance, 1e-7, "{name}: {e:?}");
        }
    }
}

/// Every solid of every STEP file in `SOLIDCRAFT_STEP_CORPUS` (the tangency-labs/models files)
/// read into schema 4: solids read and refused (by reason), faces, edges, time. Run with
/// `--ignored --nocapture`.
#[test]
#[ignore = "needs SOLIDCRAFT_STEP_CORPUS"]
fn corpus_solids_read_into_schema_4() {
    let Ok(dir) = std::env::var("SOLIDCRAFT_STEP_CORPUS") else { return };
    let mut paths: Vec<_> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths.iter().filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("step") || e.eq_ignore_ascii_case("stp"))) {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let t0 = std::time::Instant::now();
        let ex = p21::parse(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let parsed = t0.elapsed();
        let r = read_solids(&ex);
        let read = t0.elapsed() - parsed;
        let faces: usize = r.solids.iter().map(|s| s.brep.faces.len()).sum();
        let edges: usize = r.solids.iter().map(|s| s.brep.edges.len()).sum();
        let sheets = r.solids.iter().filter(|s| s.sheet).count();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        println!(
            "{name}: {} solids read ({sheets} sheets), {} refused; {faces} faces, {edges} edges; parse {:.0} ms, read {:.0} ms",
            r.solids.len(),
            r.failures.len(),
            parsed.as_secs_f64() * 1e3,
            read.as_secs_f64() * 1e3
        );
        let mut reasons: std::collections::BTreeMap<String, usize> = Default::default();
        for f in &r.failures {
            // Group by the message without entity numbers.
            let key: String = f.message.split('#').map(|s| s.trim_start_matches(|c: char| c.is_ascii_digit())).collect::<Vec<_>>().join("#");
            *reasons.entry(key).or_default() += 1;
        }
        for (m, n) in &reasons {
            println!("    {n} × {m}");
        }
        let mut notes: std::collections::BTreeMap<String, usize> = Default::default();
        for s in &r.solids {
            for n in &s.notes {
                let key: String = n.chars().skip_while(|c| c.is_ascii_digit()).collect();
                *notes.entry(key).or_default() += 1;
            }
        }
        for (m, n) in &notes {
            println!("    note in {n} solids: …{m}");
        }
    }
}

/// One STEP surface (entity #10 of `data`, after the common placements) sampled over a box of
/// its own parameters: the mapped record passes through every sample, and its natural normal is
/// STEP's (or its opposite where the mapping says so).
#[track_caller]
fn same_surface(data: &str, us: (f64, f64), vs: (f64, f64)) -> BSurface {
    const BASE: &str = "#1=CARTESIAN_POINT('',(0.,0.,0.));#2=DIRECTION('',(0.,0.,1.));#3=DIRECTION('',(1.,0.,0.));\
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);#5=DIRECTION('',(0.,1.,0.));#6=AXIS1_PLACEMENT('',#1,#2);";
    let ex = parse(&format!("{BASE}{data}\n"));
    let s = crate::read::Reader::new(&ex, crate::read::Units::default()).surface(10).unwrap();
    let n = 8;
    let grid: Vec<(f64, f64)> = (0..=n)
        .flat_map(|i| (0..=n).map(move |j| (us.0 + (us.1 - us.0) * i as f64 / n as f64, vs.0 + (vs.1 - vs.0) * j as f64 / n as f64)))
        .collect();
    let ext = swept::Extent {
        points: grid.iter().map(|&(u, v)| v3(s.point(u, v).unwrap())).collect(),
        seam: Vec::new(),
        walks: Vec::new(),
        curves: Vec::new(),
    };
    let (record, reversed) = swept::map_surface(&s, &ext, DEFAULT_TOLERANCE, true).unwrap();
    let _ = solidcore_ops::label::surface_natural(&record);
    let eval = SurfaceEval::new(&record).unwrap();
    for &(u, v) in &grid {
        let p = v3(s.point(u, v).unwrap());
        let q = eval.project(p, None, f64::INFINITY).unwrap_or_else(|| panic!("{data}: no parameters at ({u}, {v})"));
        let (at, su, sv) = eval.derivs(q[0], q[1]).unwrap();
        assert!(at.dist(p) < 1e-8, "{data}: ({u}, {v}) {p:?} is {} off", at.dist(p));
        let mine = su.cross(sv).normalized().unwrap();
        let theirs = v3(s.normal(u, v).unwrap());
        let agree = mine.dot(theirs) * if reversed { -1.0 } else { 1.0 };
        assert!(agree > 0.999, "{data}: ({u}, {v}) normal {mine:?} vs {theirs:?} (reversed {reversed})");
    }
    record
}

#[test]
fn swept_and_offset_surfaces_are_the_files_own() {
    // Revolutions: a slanted line (a cone's frustum), a ball's half circle, an ellipse off the
    // axis, a B-spline profile; a circle in a plane through the axis is the ring torus it is.
    let line = "#7=CARTESIAN_POINT('',(5.,0.,0.));#8=DIRECTION('',(-2.,0.,4.));#9=VECTOR('',#8,4.47213595499958);#11=LINE('',#7,#9);";
    let r = same_surface(&format!("{line}#10=SURFACE_OF_REVOLUTION('',#11,#6);"), (0.0, 6.0), (0.0, 1.0));
    assert!(matches!(r, BSurface::PlacedRevolution { forward: false, .. }));
    // A circle across the axis covers the ball twice, once each way round: its trims say which
    // half the surface is.
    for (half, vs) in [
        ("(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(3.14159265358979))", (0.2, 3.0)),
        ("(PARAMETER_VALUE(3.14159265358979)),(PARAMETER_VALUE(0.))", (3.3, 6.0)),
    ] {
        let ball = format!(
            "#7=AXIS2_PLACEMENT_3D('',#1,#5,#2);#12=CIRCLE('',#7,5.);#11=TRIMMED_CURVE('',#12,{half},.T.,.PARAMETER.);#10=SURFACE_OF_REVOLUTION('',#11,#6);"
        );
        assert!(matches!(same_surface(&ball, (0.0, 6.0), vs), BSurface::PlacedRevolution { .. }));
    }
    let tilted =
        "#7=CARTESIAN_POINT('',(10.,0.,1.));#8=AXIS2_PLACEMENT_3D('',#7,#5,#3);#11=ELLIPSE('',#8,3.,2.);#10=SURFACE_OF_REVOLUTION('',#11,#6);";
    same_surface(tilted, (-1.0, 2.0), (-1.0, 1.5));
    let spline = "#7=CARTESIAN_POINT('',(4.,0.,0.));#8=CARTESIAN_POINT('',(6.,0.,2.));#9=CARTESIAN_POINT('',(5.,0.,5.));\
#11=B_SPLINE_CURVE_WITH_KNOTS('',2,(#7,#8,#9),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);#10=SURFACE_OF_REVOLUTION('',#11,#6);";
    same_surface(spline, (0.0, 6.0), (0.05, 0.95));
    for axis in ["#5", "#12"] {
        let torus = format!(
            "#12=DIRECTION('',(0.,-1.,0.));#7=CARTESIAN_POINT('',(10.,0.,0.));#8=AXIS2_PLACEMENT_3D('',#7,{axis},#3);#11=CIRCLE('',#8,2.);#10=SURFACE_OF_REVOLUTION('',#11,#6);"
        );
        assert!(matches!(same_surface(&torus, (0.0, 6.0), (0.0, 6.0)), BSurface::Torus { .. }));
    }
    // Extrusions: an ellipse askew, a line (a plane strip), a B-spline, a parabola, a hyperbola;
    // a circle along its axis either way is a cylinder.
    let askew = "#7=ELLIPSE('',#4,9.,4.);#8=DIRECTION('',(0.5,0.25,1.));#9=VECTOR('',#8,2.);#10=SURFACE_OF_LINEAR_EXTRUSION('',#7,#9);";
    assert!(matches!(same_surface(askew, (-1.0, 1.0), (0.0, 5.0)), BSurface::RationalSpline { .. }));
    let strip = "#7=VECTOR('',#3,2.);#8=LINE('',#1,#7);#9=VECTOR('',#5,1.);#10=SURFACE_OF_LINEAR_EXTRUSION('',#8,#9);";
    assert!(matches!(same_surface(strip, (-1.0, 3.0), (0.0, 5.0)), BSurface::Spline { .. }));
    let spline = "#7=CARTESIAN_POINT('',(4.,0.,0.));#8=CARTESIAN_POINT('',(6.,1.,0.));#9=CARTESIAN_POINT('',(5.,3.,0.));\
#11=B_SPLINE_CURVE_WITH_KNOTS('',2,(#7,#8,#9),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);#12=VECTOR('',#2,3.);#10=SURFACE_OF_LINEAR_EXTRUSION('',#11,#12);";
    same_surface(spline, (0.05, 0.95), (-1.0, 1.0));
    let parabola = "#7=PARABOLA('',#4,0.5);#8=VECTOR('',#2,1.);#10=SURFACE_OF_LINEAR_EXTRUSION('',#7,#8);";
    same_surface(parabola, (-2.0, 3.0), (0.0, 4.0));
    let hyperbola = "#7=HYPERBOLA('',#4,3.,2.);#8=VECTOR('',#2,1.);#10=SURFACE_OF_LINEAR_EXTRUSION('',#7,#8);";
    same_surface(hyperbola, (-2.0, 1.5), (0.0, 4.0));
    for (dir, reversed) in [("#2", false), ("#7", true)] {
        let tube = format!("#7=DIRECTION('',(0.,0.,-1.));#8=CIRCLE('',#4,5.);#9=VECTOR('',{dir},3.);#10=SURFACE_OF_LINEAR_EXTRUSION('',#8,#9);");
        assert!(matches!(same_surface(&tube, (0.0, 6.0), (0.0, 2.0)), BSurface::Cylinder { radius: 5.0, .. }));
        // Offset along STEP's normal: outward one way, inward the other.
        let off = tube.replace("#10=SURFACE", "#11=SURFACE").replace("#10=", "#11=") + "#10=OFFSET_SURFACE('',#11,1.,.F.);";
        let want = if reversed { 4.0 } else { 6.0 };
        assert!(matches!(same_surface(&off, (0.0, 6.0), (0.0, 2.0)), BSurface::Cylinder { radius, .. } if (radius - want).abs() < 1e-12), "{dir}");
    }
    // Offsets of each analytic kind, nested ones too.
    for (basis, d) in [
        ("PLANE('',#4)", 2.0),
        ("CYLINDRICAL_SURFACE('',#4,5.)", -2.0),
        ("CONICAL_SURFACE('',#4,5.,0.3)", 1.5),
        ("CONICAL_SURFACE('',#4,5.,-0.3)", -1.0),
        ("SPHERICAL_SURFACE('',#4,5.)", 1.0),
        ("TOROIDAL_SURFACE('',#4,10.,2.)", 1.0),
    ] {
        let one = format!("#11={basis};#10=OFFSET_SURFACE('',#11,{},.F.);", real(d));
        same_surface(&one, (0.1, 2.0), (0.1, 1.2));
        let two = format!("#12={basis};#11=OFFSET_SURFACE('',#12,{},.F.);#10=OFFSET_SURFACE('',#11,0.5,.U.);", real(d));
        same_surface(&two, (0.1, 2.0), (0.1, 1.2));
    }
    // Refused: offsets that collapse or of other kinds, an extrusion in its profile's plane.
    let ext =
        swept::Extent { points: vec![Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 1.0)], seam: Vec::new(), walks: Vec::new(), curves: Vec::new() };
    for (data, why) in [
        ("#11=CYLINDRICAL_SURFACE('',#4,5.);#10=OFFSET_SURFACE('',#11,-5.,.F.);", "collapses"),
        ("#11=TOROIDAL_SURFACE('',#4,10.,2.);#10=OFFSET_SURFACE('',#11,9.,.F.);", "meets its axis"),
        ("#11=CYLINDRICAL_SURFACE('',#4,5.);#12=OFFSET_SURFACE('',#11,-6.,.F.);#10=OFFSET_SURFACE('',#12,6.,.F.);", "collapses"),
        ("#7=ELLIPSE('',#4,9.,4.);#8=VECTOR('',#3,1.);#10=SURFACE_OF_LINEAR_EXTRUSION('',#7,#8);", "profile's plane"),
    ] {
        let exch = parse(&format!(
            "#1=CARTESIAN_POINT('',(0.,0.,0.));#2=DIRECTION('',(0.,0.,1.));#3=DIRECTION('',(1.,0.,0.));#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);{data}\n"
        ));
        let s = crate::read::Reader::new(&exch, crate::read::Units::default()).surface(10).unwrap();
        let e = swept::map_surface(&s, &ext, DEFAULT_TOLERANCE, true).unwrap_err();
        assert!(e.contains(why), "{data}: {e}");
    }
}

/// #33823: a cone whose semi-angle is a rounding error from zero is read as the cylinder it is
/// but for that rounding — the same frame and radius, with STEP's normal — while a cone
/// whose taper over the face exceeds a rounding is kept as the cone it is written as.
#[test]
fn a_cone_rounding_error_from_a_cylinder_reads_as_the_cylinder_it_is() {
    // 3.49e-14 rad (the issue's face): over the 5 mm of height the radial taper is 1.7e-13 mm.
    let round = same_surface("#10=CONICAL_SURFACE('',#4,5.,3.49e-14);", (0.0, TAU), (0.0, 5.0));
    assert!(matches!(round, BSurface::Cylinder { radius: 5.0, .. }), "{round:?}");
    // A negative semi-angle tapers the same way; the cylinder is the same one.
    let neg = same_surface("#10=CONICAL_SURFACE('',#4,5.,-3.49e-14);", (0.0, TAU), (0.0, 5.0));
    assert!(matches!(neg, BSurface::Cylinder { radius: 5.0, .. }), "{neg:?}");
    // A taper of 0.3 rad over 1 mm is 0.31 mm — far over any tolerance: kept as the cone.
    let kept = same_surface("#10=CONICAL_SURFACE('',#4,5.,0.3);", (0.0, TAU), (0.0, 1.0));
    assert!(matches!(kept, BSurface::Cone { .. }), "{kept:?}");
    // The boundary itself: a taper of half a rounding (1e-6 mm) over the face's 10 mm reads as
    // the cylinder; twice it is kept as the cone, however coarse the file's tolerance (#42542).
    let ext =
        swept::Extent { points: vec![Vec3::new(5.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 10.0)], seam: Vec::new(), walks: Vec::new(), curves: Vec::new() };
    for (angle, tol, want_cylinder) in [
        (0.5e-7, DEFAULT_TOLERANCE, true),
        (2e-7, DEFAULT_TOLERANCE, false),
        (0.5e-7, 0.045, true),
        (2e-7, 0.045, false),
        // A finer tolerance than a rounding is still the limit.
        (0.5e-7, 1e-7, false),
    ] {
        let data = format!("#10=CONICAL_SURFACE('',#4,5.,{angle:?});");
        let exch = parse(&format!(
            "#1=CARTESIAN_POINT('',(0.,0.,0.));#2=DIRECTION('',(0.,0.,1.));#3=DIRECTION('',(1.,0.,0.));#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);{data}\n"
        ));
        let s = crate::read::Reader::new(&exch, crate::read::Units::default()).surface(10).unwrap();
        let (record, _) = swept::map_surface(&s, &ext, tol, true).unwrap();
        let is_cylinder = matches!(record, BSurface::Cylinder { radius: 5.0, .. });
        assert_eq!(is_cylinder, want_cylinder, "{data}: {record:?}");
    }
}

/// #33823 review: an OFFSET_SURFACE of a cone is its cylinder only once the offset has composed.
/// The offset shifts a cone's reference radius by d / cos a — a shift the basis cone's taper over
/// the face cannot see — so the composed geometry, not the basis, is what the cylinder test reads.
#[test]
fn an_offset_cone_is_its_cylinder_only_once_composed() {
    // tan of the semi-angle, over boundary heights ±1e-5: at 0.01 the basis taper is 1e-7,
    // within a rounding (1e-6), but offset by 100 the reference radius shifts by
    // 100 (sec a − 1) ≈ 0.005 more — the cylinder is the composed one, radius 1 + 100/cos a.
    // At 0.15 the composed cone's own taper over the heights is 1.5e-6, over a rounding:
    // kept as the composed cone, at its composed reference radius.
    for (tan, want_cylinder) in [(0.01_f64, true), (0.15, false)] {
        let angle = det::atan(tan);
        let r_top = 1.0 + 1e-5 * tan;
        let ext = swept::Extent {
            points: vec![Vec3::new(r_top, 0.0, 1e-5), Vec3::new(2.0 - r_top, 0.0, -1e-5)],
            seam: Vec::new(),
            walks: Vec::new(),
            curves: Vec::new(),
        };
        let data = format!("#11=CONICAL_SURFACE('',#4,1.,{angle:?});#10=OFFSET_SURFACE('',#11,100.,.F.);");
        let exch = parse(&format!(
            "#1=CARTESIAN_POINT('',(0.,0.,0.));#2=DIRECTION('',(0.,0.,1.));#3=DIRECTION('',(1.,0.,0.));#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);{data}\n"
        ));
        let s = crate::read::Reader::new(&exch, crate::read::Units::default()).surface(10).unwrap();
        let (record, _) = swept::map_surface(&s, &ext, DEFAULT_TOLERANCE, true).unwrap();
        let composed = 1.0 + 100.0 / det::cos(angle);
        if want_cylinder {
            assert!(matches!(record, BSurface::Cylinder { radius, .. } if (radius - composed).abs() < 1e-12), "{data}: {record:?}");
        } else {
            assert!(
                matches!(record, BSurface::Cone { radius_at_origin, half_angle, .. }
                    if (radius_at_origin - composed).abs() < 1e-12 && (half_angle - angle).abs() < 1e-15),
                "{data}: {record:?}"
            );
        }
    }
}

/// #33823 review: the cone guards' deviation test reads each boundary curve's support, not only
/// its nine samples. An oblique boundary circle rises 3e-4/√2 above the origin — a deviation of
/// 2.12e-6 over the taper, past a rounding (1e-6) — while the samples at heights ±1e-5 alone read
/// the cylinder: the cone is kept. The line through the same samples is exact at its ends, so
/// it still reads as the cylinder.
#[test]
fn a_cone_is_kept_when_its_boundary_curve_rises_past_its_samples() {
    let angle = det::atan(0.01);
    let data = format!("#10=CONICAL_SURFACE('',#4,5.,{angle:?});");
    let exch = parse(&format!(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));#2=DIRECTION('',(0.,0.,1.));#3=DIRECTION('',(1.,0.,0.));#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);{data}\n"
    ));
    let s = crate::read::Reader::new(&exch, crate::read::Units::default()).surface(10).unwrap();
    let points = vec![Vec3::new(5.0, 0.0, 1e-5), Vec3::new(5.0, 0.0, -1e-5)];
    // The circle at 45° to the axis: its height rises 3e-4·(1/√2) ≈ 2.12e-4 over the origin, so
    // its support's deviation is 2.12e-6, over a rounding.
    let half = det::sqrt(0.5);
    let oblique = BCurve::Circle { frame: Frame { origin: [0.0, 0.0, 0.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, half, half] }, radius: 3e-4 };
    let ext = swept::Extent { points: points.clone(), seam: Vec::new(), walks: Vec::new(), curves: vec![(oblique, [0.0, 1.0])] };
    let (record, _) = swept::map_surface(&s, &ext, DEFAULT_TOLERANCE, true).unwrap();
    assert!(matches!(record, BSurface::Cone { .. }), "{data}: {record:?}");
    // The line through the same two samples: exact at its ends, and the cone reads as the cylinder.
    let line = BCurve::Line { start: [5.0, 0.0, 1e-5], end: [5.0, 0.0, -1e-5] };
    let ext = swept::Extent { points, seam: Vec::new(), walks: Vec::new(), curves: vec![(line, [0.0, 1.0])] };
    let (record, _) = swept::map_surface(&s, &ext, DEFAULT_TOLERANCE, true).unwrap();
    assert!(matches!(record, BSurface::Cylinder { radius, .. } if radius == 5.0), "{data}: {record:?}");
}

/// #33823 review: a face of one loop is read as the cylinder only when its bound winds nothing
/// round the axis. A loop winding once round bounds a cap running to the apex, where the
/// deviation is the radius however small the angle: the cap's bare circle keeps the cone it is,
/// every sample of it lying within tolerance, and so does the same circle with its seam out to
/// the apex and back. A loop that winds nothing — the split shaft's half wall, two half circles
/// and the two rulings between them — lies clear of the apex, within the boundary heights, and
/// reads as the cylinder.
#[test]
fn a_one_loop_cone_face_reads_as_a_cylinder_only_when_its_bound_clears_the_apex() {
    let data = "#10=CONICAL_SURFACE('',#4,5.,3.49e-14);";
    let exch = parse(&format!(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));#2=DIRECTION('',(0.,0.,1.));#3=DIRECTION('',(1.,0.,0.));#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);{data}\n"
    ));
    let s = crate::read::Reader::new(&exch, crate::read::Units::default()).surface(10).unwrap();
    let at = |a: f64, z: f64| Vec3::new(5.0 * det::cos(a), 5.0 * det::sin(a), z);
    let quarter = std::f64::consts::PI / 4.0;
    // The half wall's bound, walked as the reader walks a loop: the lower half circle from angle
    // 0 to π, the ruling up at angle π, the upper half circle back from π to 0, and the ruling
    // down at angle 0 — winding nothing round the axis, its heights within 0 to 10 mm.
    let mut half_wall = Vec::new();
    for k in 0..=4 {
        half_wall.push(at(quarter * f64::from(k), 0.0));
    }
    for k in 1..=4 {
        half_wall.push(Vec3::new(-5.0, 0.0, 2.5 * f64::from(k)));
    }
    for k in (0..=4).rev() {
        half_wall.push(at(quarter * f64::from(k), 10.0));
    }
    for k in (1..=4).rev() {
        half_wall.push(Vec3::new(5.0, 0.0, 10.0 - 2.5 * f64::from(k)));
    }
    half_wall.push(at(0.0, 0.0));
    let ext = swept::Extent { points: half_wall.clone(), seam: Vec::new(), walks: vec![half_wall], curves: Vec::new() };
    let (record, _) = swept::map_surface(&s, &ext, DEFAULT_TOLERANCE, true).unwrap();
    assert!(matches!(record, BSurface::Cylinder { radius: 5.0, .. }), "{data}: {record:?}");
    // The same face read as a record: the cylinder reading is a file reader's, and a record
    // keeps the cone it is stored as (#33823's CADIR round trip).
    let (kept, _) = swept::map_surface(&s, &ext, DEFAULT_TOLERANCE, false).unwrap();
    assert!(matches!(kept, BSurface::Cone { .. }), "{data}: {kept:?}");
    // The cap's bare circle: every sample at height 0, the deviation nil — yet the loop winds
    // once round the axis, so the face is the cap running to the apex and stays the cone.
    let mut bare = Vec::new();
    for k in 0..8 {
        bare.push(at(quarter * f64::from(k), 0.0));
    }
    bare.push(at(0.0, 0.0));
    let ext = swept::Extent { points: bare.clone(), seam: Vec::new(), walks: vec![bare], curves: Vec::new() };
    let (record, _) = swept::map_surface(&s, &ext, DEFAULT_TOLERANCE, true).unwrap();
    assert!(matches!(record, BSurface::Cone { .. }), "{data}: {record:?}");
    // The same circle with its seam out to the apex and back (as #5193's turned pin writes it):
    // the seam reaches the apex, where the deviation is the radius, and the loop winds once.
    let apex = -5.0 / 3.49e-14;
    let mut seamed = Vec::new();
    for k in 0..8 {
        seamed.push(at(quarter * f64::from(k), 0.0));
    }
    for k in 1..=8 {
        let t = f64::from(k) / 8.0;
        seamed.push(Vec3::new(5.0 * (1.0 - t), 0.0, apex * t));
    }
    for k in (1..=8).rev() {
        let t = f64::from(k) / 8.0;
        seamed.push(Vec3::new(5.0 * (1.0 - t), 0.0, apex * t));
    }
    seamed.push(at(0.0, 0.0));
    let ext = swept::Extent { points: seamed.clone(), seam: Vec::new(), walks: vec![seamed], curves: Vec::new() };
    let (record, _) = swept::map_surface(&s, &ext, DEFAULT_TOLERANCE, true).unwrap();
    assert!(matches!(record, BSurface::Cone { .. }), "{data}: {record:?}");
}

/// An OFFSET_SURFACE of a B-spline (a lofted sheet thickened in MitCad, written by OpenCascade:
/// #15527, whose two offset faces were left out and the part came in open) is read as the
/// kernel's certified offset over the spline's own (u, v): at each of the file's parameters
/// within its uncertainty of the exact offset, with STEP's normal, either way along it. The
/// offset of a sweep read as a rational spline (an ellipse extruded) is read the same way.
#[test]
fn offset_of_a_spline_is_its_certified_offset() {
    const TOL: f64 = 1e-6;
    // A bicubic sheet over [0, 30]² with a bump in the middle, as a loft between curves is
    // (sampled inside its parameters: STEP's offset normal is a central difference).
    let mut points = String::new();
    let mut rows = Vec::new();
    for i in 0..4 {
        let mut row = Vec::new();
        for j in 0..4 {
            let id = 20 + 4 * i + j;
            let z = [0.0, 4.0, 3.0, 1.0][i] + [0.0, 2.0, 2.5, 0.5][j];
            write!(points, "#{id}=CARTESIAN_POINT('',({},{},{}));", real(10.0 * i as f64), real(10.0 * j as f64), real(z)).unwrap();
            row.push(format!("#{id}"));
        }
        rows.push(format!("({})", row.join(",")));
    }
    let sheet = format!(
        "{points}#11=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,({}),.UNSPECIFIED.,.F.,.F.,.F.,(4,4),(4,4),(0.,1.),(0.,1.),.UNSPECIFIED.);",
        rows.join(",")
    );
    let ellipse = "#7=ELLIPSE('',#4,9.,4.);#8=VECTOR('',#2,1.);#11=SURFACE_OF_LINEAR_EXTRUSION('',#7,#8);";
    // The ellipse's minimum radius of curvature at u = 0 is b²/a = 4²/9 = 16/9 ≈ 1.778 (#33611):
    // outward (+2.5) and inward within curvature (-1.0) are regular, while -2.5 folds and is
    // refused (tested in issue_33611_offset_of_spline_past_curvature_is_refused).
    for (basis, us, vs, same_parameters, ds) in
        [(sheet.as_str(), (0.01, 0.99), (0.01, 0.99), true, [2.5, -2.5]), (ellipse, (-1.0, 2.0), (0.0, 4.0), false, [2.5, -1.0])]
    {
        for d in ds {
            let data = format!(
                "#1=CARTESIAN_POINT('',(0.,0.,0.));#2=DIRECTION('',(0.,0.,1.));#3=DIRECTION('',(1.,0.,0.));#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\
{basis}#10=OFFSET_SURFACE('',#11,{},.F.);\n",
                real(d)
            );
            let exch = parse(&data);
            let s = crate::read::Reader::new(&exch, crate::read::Units::default()).surface(10).unwrap();
            let n = 8;
            let grid: Vec<(f64, f64)> = (0..=n)
                .flat_map(|i| (0..=n).map(move |j| (us.0 + (us.1 - us.0) * i as f64 / n as f64, vs.0 + (vs.1 - vs.0) * j as f64 / n as f64)))
                .collect();
            let ext = swept::Extent {
                points: grid.iter().map(|&(u, v)| v3(s.point(u, v).unwrap())).collect(),
                seam: Vec::new(),
                walks: Vec::new(),
                curves: Vec::new(),
            };
            let (record, reversed) = swept::map_surface(&s, &ext, TOL, true).unwrap_or_else(|e| panic!("offset {d}: {e}"));
            assert!(matches!(record, BSurface::Spline { .. } | BSurface::RationalSpline { .. }), "offset {d}: {record:?}");
            let eval = SurfaceEval::new(&record).unwrap();
            for &(u, v) in &grid {
                let p = v3(s.point(u, v).unwrap());
                let (at, su, sv) = if same_parameters {
                    eval.derivs(u, v).unwrap()
                } else {
                    let q = eval.project(p, None, f64::INFINITY).unwrap_or_else(|| panic!("offset {d}: no parameters at ({u}, {v})"));
                    eval.derivs(q[0], q[1]).unwrap()
                };
                assert!(at.dist(p) <= TOL, "offset {d}: ({u}, {v}) is {} off", at.dist(p));
                let mine = su.cross(sv).normalized().unwrap();
                let theirs = v3(s.normal(u, v).unwrap());
                let agree = mine.dot(theirs) * if reversed { -1.0 } else { 1.0 };
                assert!(agree > 0.999, "offset {d}: ({u}, {v}) normal {mine:?} vs {theirs:?}");
            }
        }
    }
}

/// A frustum (radius 5 at z = 0 to radius 3 at z = 4) whose side is a SURFACE_OF_REVOLUTION of
/// its slanted profile line, with the profile as a seam edge or without one, about +z or −z
/// (STEP's normal ∂angle × ∂profile then points in, and the face says same_sense .F.).
fn frustum(seam: bool, down: bool) -> p21::Exchange {
    let mut w = W::default();
    let (pb, pt) = ([5.0, 0.0, 0.0], [3.0, 0.0, 4.0]);
    let (vb, vt) = (w.vertex(pb), w.vertex(pt));
    let kb = w.circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 5.0);
    let kt = w.circle([0.0, 0.0, 4.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 3.0);
    let cb = w.add(format!("EDGE_CURVE('',#{vb},#{vb},#{kb},.T.)"));
    let ct = w.add(format!("EDGE_CURVE('',#{vt},#{vt},#{kt},.T.)"));
    let (o, d) = (w.pt(pb), w.dir([-2.0, 0.0, 4.0]));
    let vec = w.add(format!("VECTOR('',#{d},{})", real(20f64.sqrt())));
    let profile = w.add(format!("LINE('',#{o},#{vec})"));
    let origin = w.pt([0.0; 3]);
    let z = w.dir([0.0, 0.0, if down { -1.0 } else { 1.0 }]);
    let axis = w.add(format!("AXIS1_PLACEMENT('',#{origin},#{z})"));
    let surface = w.add(format!("SURFACE_OF_REVOLUTION('',#{profile},#{axis})"));
    let bounds = if seam {
        let s = w.add(format!("EDGE_CURVE('',#{vb},#{vt},#{profile},.T.)"));
        let ring = [(cb, true), (s, true), (ct, false), (s, false)];
        let oes: Vec<u64> = ring.iter().map(|&(e, o)| w.oe(e, o)).collect();
        vec![w.bound(&oes, true, true)]
    } else {
        let (x, y) = (w.oe(cb, true), w.oe(ct, false));
        vec![w.bound(&[x], true, true), w.bound(&[y], false, true)]
    };
    let side = w.face(&bounds, surface, !down);
    let x = w.oe(cb, false);
    let bb = w.bound(&[x], true, true);
    let plane = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let bottom = w.face(&[bb], plane, false);
    let x = w.oe(ct, true);
    let tb = w.bound(&[x], true, true);
    let plane = w.plane([0.0, 0.0, 4.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let top = w.face(&[tb], plane, true);
    let shell = closed_shell(&mut w, &[side, bottom, top]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('frustum',#{shell})"));
    w.file(&[solid])
}

#[test]
fn surfaces_of_revolution_read_as_placed_revolutions() {
    for seam in [true, false] {
        for down in [false, true] {
            let s = one_solid(&frustum(seam, down));
            assert_eq!(counts(&s.brep), [2, 1, 3, 3, 2], "seam {seam} down {down}");
            assert!(s.brep.faces.iter().any(|f| matches!(f.surface, BSurface::PlacedRevolution { forward: false, .. })));
            assert_eq!(s.notes.iter().any(|n| n.contains("seam edges added")), !seam, "{:?}", s.notes);
            faces_away(&s.brep, 0, |p| [0.0, 0.0, p[2].clamp(1.0, 3.0)]);
        }
    }

    // A ball: a half circle (trimmed from the north pole to the south through +x) revolved,
    // bounded by its seam meridian alone. STEP's normal there points in: same_sense .F.
    let mut w = W::default();
    let (vn, vs) = (w.vertex([0.0, 0.0, 5.0]), w.vertex([0.0, 0.0, -5.0]));
    let k = w.circle([0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], 5.0);
    let half = w.add(format!("TRIMMED_CURVE('',#{k},(PARAMETER_VALUE(0.)),(PARAMETER_VALUE({})),.T.,.PARAMETER.)", real(PI)));
    let e = w.add(format!("EDGE_CURVE('',#{vn},#{vs},#{k},.T.)"));
    let (o1, o2) = (w.oe(e, true), w.oe(e, false));
    let bound = w.bound(&[o1, o2], true, true);
    let (origin, z) = (w.pt([0.0; 3]), w.dir([0.0, 0.0, 1.0]));
    let axis = w.add(format!("AXIS1_PLACEMENT('',#{origin},#{z})"));
    let surface = w.add(format!("SURFACE_OF_REVOLUTION('',#{half},#{axis})"));
    let face = w.face(&[bound], surface, false);
    let shell = closed_shell(&mut w, &[face]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('ball',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    assert_eq!(counts(&s.brep), [2, 1, 1, 1, 2]);
    faces_away(&s.brep, 0, |_| [0.0; 3]);
}

/// A ball of radius 6.5 about the origin with flat openings 5.2 from its centre, 3.9 in radius,
/// towards each of `openings` (square to x), and nothing else on its face: no seam. The ball is a
/// half circle turned about x, from the pole at +x (STEP's normal points into the ball) or from
/// the one at -x (out of it). As a solid with flats across its openings, or as a `pocket` in a
/// block whose top, and bottom where there are two, are the openings' planes.
fn turned_ball_with_openings(openings: &[V], from_plus_x: bool, pocket: bool) -> Solid {
    let (r, h, rim) = (6.5, 5.2, 3.9);
    let x = [1.0, 0.0, 0.0];
    let mut w = W::default();
    let rims: Vec<u64> = openings
        .iter()
        .map(|a| {
            let c = a.map(|q| h * q);
            let v = w.vertex([rim, c[1], c[2]]);
            let k = w.circle(c, *a, x, rim);
            w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"))
        })
        .collect();
    let start = if from_plus_x { x } else { [-1.0, 0.0, 0.0] };
    let k = w.circle([0.0; 3], [0.0, 1.0, 0.0], start, r);
    let half = w.add(format!("TRIMMED_CURVE('',#{k},(PARAMETER_VALUE(0.)),(PARAMETER_VALUE({})),.T.,.PARAMETER.)", real(PI)));
    let (o, d) = (w.pt([0.0; 3]), w.dir(x));
    let about = w.add(format!("AXIS1_PLACEMENT('',#{o},#{d})"));
    let surface = w.add(format!("SURFACE_OF_REVOLUTION('',#{half},#{about})"));
    // Counter-clockwise about its opening's direction, a rim has the pocket's wall on its left
    // and, seen from outside, the flat; the ball's own face is on its right.
    let bounds: Vec<u64> = rims
        .iter()
        .map(|e| {
            let u = w.oe(*e, pocket);
            w.bound(&[u], false, true)
        })
        .collect();
    let ball = w.face(&bounds, surface, from_plus_x == pocket);
    let mut faces = if pocket {
        let low = if openings.len() > 1 { -h } else { -16.0 };
        box_faces(&mut w, [-11.0, -12.0, low], [11.0, 12.0, h], BoxStyle::default(), &mut |w, up| {
            openings
                .iter()
                .zip(&rims)
                .filter(|(a, _)| a[2] * up > 0.0)
                .map(|(_, e)| {
                    let u = w.oe(*e, false);
                    w.bound(&[u], false, true)
                })
                .collect()
        })
    } else {
        openings
            .iter()
            .zip(&rims)
            .map(|(a, e)| {
                let u = w.oe(*e, true);
                let bound = w.bound(&[u], true, true);
                let plane = w.plane(a.map(|q| h * q), *a, x);
                w.face(&[bound], plane, true)
            })
            .collect()
    };
    faces.push(ball);
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('ball',#{shell})"));
    one_solid(&w.file(&[solid]))
}

/// A ball written as a half circle turned about its axis, whose openings lie beside the axis and
/// are all that bounds its face: it was read as the inside of its openings, a pocket too big by two
/// balls with no word of it, a solid with no volume. It is the ball less a cap of height 1.3 at
/// each opening, 4/3 π 6.5³ − n π 1.3² (3 · 6.5 − 1.3) / 3, and nothing is turned over. Openings that
/// don't face each other need a kernel's trims: the kernel crate's STEP tests have two at a right angle.
#[test]
fn a_turned_half_circle_with_openings_beside_its_axis_is_the_ball_less_its_caps() {
    let (up, down) = ([0.0, 0.0, 1.0], [0.0, 0.0, -1.0]);
    let left = |n: usize| 4.0 / 3.0 * PI * 274.625 - n as f64 * PI * 1.69 * 18.2 / 3.0;
    for from_plus_x in [true, false] {
        for (openings, pocket) in [(vec![up], false), (vec![up, down], false), (vec![up], true), (vec![up, down], true)] {
            let what = format!("{} openings, pocket {pocket}, from +x {from_plus_x}", openings.len());
            let s = turned_ball_with_openings(&openings, from_plus_x, pocket);
            let (volume, report) = volume_and_check(&s);
            let ball = left(openings.len());
            let block = 22.0 * 24.0 * if openings.len() > 1 { 10.4 } else { 21.2 };
            let expected = if pocket { block - ball } else { ball };
            assert!((volume - expected).abs() < 1e-6 * expected, "{what}: {volume}, {expected} expected");
            assert!(report.is_valid(), "{what}: {report}");
            assert!(!s.notes.iter().any(|n| n.contains("turned")), "{what}: {:?}", s.notes);
        }
    }
}

/// A half circle turned about a line 0.0001 beside its ends is no ball: half a turn on, its middle
/// is 0.0002 off one. It is told from a ball wherever along the line the axis was written. Written
/// so far off that its numbers can't show it to pass through the ends, it is no ball either: at
/// 3e10 a coordinate is good to 4e-6, and the slanted axis is 9.6e-7 beside them, which its
/// distance worked out in those numbers does not say.
#[test]
fn a_half_circle_turned_beside_its_ends_is_no_ball_however_far_off_its_axis_is_written() {
    // The half circle of 6.5 about the origin from `x` round to its opposite, turned about the line
    // along `x` through `origin`.
    let turned_is_ball = |x: V, origin: V| {
        let circle = Curve::Circle { position: Placement { origin: [0.0; 3], axis: [0.0, 0.0, 1.0], ref_direction: x }, radius: 6.5 };
        let half = Curve::Trimmed {
            basis: std::sync::Arc::new(circle),
            trim_1: vec![crate::geom::Trim::Parameter(0.0)],
            trim_2: vec![crate::geom::Trim::Parameter(PI)],
            sense: true,
            preference: crate::geom::TrimPreference::Parameter,
        };
        let axis = crate::geom::Axis1 { origin, direction: x };
        let turned = crate::geom::Surface::Revolution { profile: std::sync::Arc::new(half), axis };
        swept::turned_ball(&turned, &swept::Extent::default(), 1e-7).is_some()
    };
    let is_ball = |along: f64, beside: f64| turned_is_ball([1.0, 0.0, 0.0], [along, 0.0, beside]);
    for along in [0.0, -40.0, 1e6] {
        assert!(is_ball(along, 0.0), "about its ends, written at {along}");
        assert!(!is_ball(along, 1e-4), "0.0001 beside them, written at {along}");
        assert!(!is_ball(along, 8e-8), "off a ball by 1.6e-7, past the tolerance, written at {along}");
    }
    assert!(turned_is_ball([0.6, 0.8, 0.0], [6.0, 8.0, 0.0]), "about its ends, slanted");
    assert!(!turned_is_ball([0.6, 0.8, 0.0], [18_000_000_000.0, 24_000_000_000.000_004, 0.0]), "beside them, slanted and far off");
    assert!(!is_ball(3e10, 0.0), "too far off to tell");

    // #39493: a half circle whose axis passes 6e-9 mm off its ends (within 0.5 * tol = 5e-8, as
    // happens when coordinates and directions are rounded to nine decimals) is still a ball, while
    // a circle lying flat across the axis is never a ball even under a coarse file tolerance.
    assert!(is_ball(0.0, 6e-9), "6e-9 beside ends is within half of 1e-7 tol");
    let flat_circle =
        Curve::Circle { position: Placement { origin: [0.0; 3], axis: [0.0, 0.0, 1.0], ref_direction: [1.0, 0.0, 0.0] }, radius: 0.005 };
    let flat_half = Curve::Trimmed {
        basis: std::sync::Arc::new(flat_circle),
        trim_1: vec![crate::geom::Trim::Parameter(0.0)],
        trim_2: vec![crate::geom::Trim::Parameter(PI)],
        sense: true,
        preference: crate::geom::TrimPreference::Parameter,
    };
    let flat_turned = crate::geom::Surface::Revolution {
        profile: std::sync::Arc::new(flat_half),
        axis: crate::geom::Axis1 { origin: [0.0; 3], direction: [0.0, 0.0, 1.0] },
    };
    assert!(swept::turned_ball(&flat_turned, &swept::Extent::default(), 0.02).is_none(), "flat circle across axis is no ball");
}

/// #39493: a ball of radius 5.477 with one flat opening written as a turned half circle, slanted
/// and away from the origin, with every coordinate and direction rounded to nine decimals, is still
/// read as the ball less its cap (not off by a whole ball or refused).
#[test]
fn a_turned_half_circle_rounded_to_nine_decimals_is_still_the_ball() {
    let round9 = |x: f64| (x * 1e9).round() / 1e9;
    let r9 = |v: V| [round9(v[0]), round9(v[1]), round9(v[2])];
    let add = |a: V, b: V| [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
    let scale = |a: V, s: f64| [a[0] * s, a[1] * s, a[2] * s];
    let cross = |a: V, b: V| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let unit = |a: V| scale(a, 1.0 / len3(a));

    let r = 5.477_f64;
    let h = 4.0_f64;
    let rim = (r * r - h * h).sqrt();
    let cap_h = r - h;
    let expected = 4.0 / 3.0 * PI * r * r * r - PI * cap_h * cap_h * (3.0 * r - cap_h) / 3.0;

    // Slanted frames away from the origin where 9-decimal rounding of the orthonormal frame moves
    // the half-circle ends past 1e-9 * r (5.48e-9 mm) off the axis, yet well within 0.5 * tol.
    let k3 = unit([-0.71, 0.37, 0.59]);
    let n3 = unit(cross(k3, [0.23, 0.89, -0.39]));
    let cases: [(V, V, V, f64); 3] = [
        // Exact orthonormal frame whose 9-decimal rounding yields end_off = 5.80e-9 mm (> 5.48e-9).
        (
            [37.123_456_789, -19.876_543_210, 52.345_678_912],
            [-0.720_569_799, 0.463_815_128, -0.515_417_008],
            [0.647_525_374, 0.184_286_876, -0.739_424_937],
            0.0,
        ),
        // Same with the axis origin written 2 mm along the axis (and rounded to 9 decimals).
        (
            [-14.285_714_286, 83.333_333_333, -27.777_777_778],
            [-0.720_569_799, 0.463_815_128, -0.515_417_008],
            [0.647_525_374, 0.184_286_876, -0.739_424_937],
            2.0,
        ),
        ([123.456_789_012, 45.678_901_234, -67.890_123_456], k3, n3, 0.0),
    ];

    let mut saw_past_billionth = false;
    for (centre, raw_k, raw_n, axis_shift) in cases {
        let k = unit(raw_k);
        let n = unit(raw_n);
        let open_dir = unit(cross(n, k));
        let (c9, k9, n9, open9) = (r9(centre), r9(raw_k), r9(raw_n), r9(open_dir));
        let o9 = r9(add(centre, scale(k, axis_shift)));
        // Gram-Schmidt shift of `k9` made orthogonal to `n9` (as STEP's Placement does).
        let nu = unit(n9);
        let kn = k9[0] * nu[0] + k9[1] * nu[1] + k9[2] * nu[2];
        let x_perp = unit(sub3(k9, scale(nu, kn)));
        let ku = unit(k9);
        let end_off = len3(cross(scale(x_perp, r), ku));
        if end_off > 1e-9 * r {
            saw_past_billionth = true;
        }

        let mut w = W::default();
        let rim_c = r9(add(centre, scale(open_dir, h)));
        let v_pos = r9(add(rim_c, scale(k, rim)));
        let v = w.vertex(v_pos);
        let rim_circle = w.circle(rim_c, open9, k9, round9(rim));
        let rim_edge = w.add(format!("EDGE_CURVE('',#{v},#{v},#{rim_circle},.T.)"));

        let prof_circle = w.circle(c9, n9, k9, round9(r));
        let half = w.add(format!("TRIMMED_CURVE('',#{prof_circle},(PARAMETER_VALUE(0.)),(PARAMETER_VALUE({})),.T.,.PARAMETER.)", round9(PI)));
        let (o, d) = (w.pt(o9), w.dir(k9));
        let about = w.add(format!("AXIS1_PLACEMENT('',#{o},#{d})"));
        let surface = w.add(format!("SURFACE_OF_REVOLUTION('',#{half},#{about})"));

        let ball_u = w.oe(rim_edge, false);
        let ball_bound = w.bound(&[ball_u], false, true);
        let ball = w.face(&[ball_bound], surface, false);

        let flat_u = w.oe(rim_edge, true);
        let flat_bound = w.bound(&[flat_u], true, true);
        let plane = w.plane(rim_c, open9, k9);
        let flat = w.face(&[flat_bound], plane, true);

        let shell = closed_shell(&mut w, &[flat, ball]);
        let solid = w.add(format!("MANIFOLD_SOLID_BREP('ball9',#{shell})"));
        let s = one_solid(&w.file(&[solid]));
        let (volume, report) = volume_and_check(&s);
        assert!((volume - expected).abs() < 1e-5 * expected, "end_off={end_off:.3e}: {volume}, {expected} expected");
        assert!(report.is_valid(), "end_off={end_off:.3e}: {report}");
        assert!(!s.notes.iter().any(|note| note.contains("turned")), "end_off={end_off:.3e}: {:?}", s.notes);
    }
    assert!(saw_past_billionth, "test must cover a 9-decimal case with end offset past 1e-9 * radius");
}

#[test]
fn surfaces_of_extrusion_read_as_splines_or_cylinders() {
    // A half elliptic prism: the ellipse (6 by 3) from −y round +x to +y, extruded 5 up, cut
    // by the plane x = 0.
    let mut w = W::default();
    let p = |y: f64, z: f64| [0.0, y, z];
    let v: Vec<(u64, V)> = [p(-3.0, 0.0), p(3.0, 0.0), p(-3.0, 5.0), p(3.0, 5.0)].iter().map(|q| (w.vertex(*q), *q)).collect();
    let ellipse = |w: &mut W, z: f64| {
        let a = w.axis([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        w.add(format!("ELLIPSE('',#{a},6.,3.)"))
    };
    let (eb, et) = (ellipse(&mut w, 0.0), ellipse(&mut w, 5.0));
    let arc_b = w.add(format!("EDGE_CURVE('',#{},#{},#{eb},.T.)", v[0].0, v[1].0));
    let arc_t = w.add(format!("EDGE_CURVE('',#{},#{},#{et},.T.)", v[2].0, v[3].0));
    let up_m = w.line_edge(v[0], v[2], true, 1.0);
    let up_p = w.line_edge(v[1], v[3], true, 1.0);
    let low = w.line_edge(v[1], v[0], true, 1.0);
    let high = w.line_edge(v[2], v[3], true, 1.0);
    let z = w.dir([0.0, 0.0, 1.0]);
    let vec = w.add(format!("VECTOR('',#{z},2.)"));
    let surface = w.add(format!("SURFACE_OF_LINEAR_EXTRUSION('',#{eb},#{vec})"));
    let face = |w: &mut W, ring: &[(u64, bool)], surface: u64, sense: bool| {
        let oes: Vec<u64> = ring.iter().map(|&(e, o)| w.oe(e, o)).collect();
        let b = w.bound(&oes, true, true);
        w.face(&[b], surface, sense)
    };
    let curved = face(&mut w, &[(arc_b, true), (up_p, true), (arc_t, false), (up_m, false)], surface, true);
    let flat_plane = w.plane([0.0; 3], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let flat = face(&mut w, &[(low, true), (up_m, true), (high, true), (up_p, false)], flat_plane, true);
    let bottom_plane = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let bottom = face(&mut w, &[(arc_b, false), (low, false)], bottom_plane, false);
    let top_plane = w.plane([0.0, 0.0, 5.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let top = face(&mut w, &[(arc_t, true), (high, false)], top_plane, true);
    let shell = closed_shell(&mut w, &[curved, flat, bottom, top]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('half',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    assert_eq!(counts(&s.brep), [2, 1, 4, 6, 4]);
    assert!(s.brep.faces.iter().any(|f| matches!(f.surface, BSurface::RationalSpline { .. })));
    faces_away(&s.brep, 0, |q| [q[0].clamp(0.5, 2.0), q[1].clamp(-1.0, 1.0), q[2].clamp(1.0, 4.0)]);

    // A cylinder whose side is its bottom circle extruded up (or down, STEP's normal then
    // pointing in), or a narrower cylinder offset out by 1.
    for variant in ["up", "down", "offset"] {
        let mut w = W::default();
        let c = cylinder(&mut w, [1.0, 2.0], 5.0, [0.0, 10.0]);
        let side_face = side(&mut w, &c, true);
        let bottom_bound = {
            let ob = w.oe(c.circles[0], false);
            w.bound(&[ob], true, true)
        };
        let bottom_plane = w.plane([1.0, 2.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let bottom = w.face(&[bottom_bound], bottom_plane, false);
        let top_bound = {
            let ot = w.oe(c.circles[1], true);
            w.bound(&[ot], true, true)
        };
        let top_plane = w.plane([1.0, 2.0, 10.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let top = w.face(&[top_bound], top_plane, true);
        let k = w.circle([1.0, 2.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 5.0);
        let d = w.dir([0.0, 0.0, if variant == "down" { -1.0 } else { 1.0 }]);
        let vec = w.add(format!("VECTOR('',#{d},1.)"));
        let a = w.axis([1.0, 2.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let narrow = w.add(format!("CYLINDRICAL_SURFACE('',#{a},4.)"));
        let shell = closed_shell(&mut w, &[bottom, side_face, top]);
        let solid = w.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
        let old = format!("#{}=CYLINDRICAL_SURFACE", c.surface);
        let text = w.s.lines().map(|l| {
            if l.starts_with(&old) {
                match variant {
                    "offset" => format!("#{}=OFFSET_SURFACE('',#{narrow},1.,.F.);", c.surface),
                    _ => format!("#{}=SURFACE_OF_LINEAR_EXTRUSION('',#{k},#{vec});", c.surface),
                }
            } else if variant == "down" && l.starts_with(&format!("#{side_face}=")) {
                l.replace(",.T.);", ",.F.);")
            } else {
                l.to_string()
            }
        });
        w.s = text.collect::<Vec<_>>().join("\n") + "\n";
        assert!(!w.s.contains(&old) && w.s.contains(if variant == "offset" { "OFFSET_SURFACE" } else { "LINEAR_EXTRUSION" }));
        assert_eq!(w.s.contains(&format!("#{side_face}=ADVANCED_FACE('',(#{}),#{},.F.)", side_face - 1, c.surface)), variant == "down");
        let s = one_solid(&w.file(&[solid]));
        assert_eq!(counts(&s.brep), [2, 1, 3, 3, 2], "{variant}");
        assert!(s.brep.faces.iter().any(|f| matches!(f.surface, BSurface::Cylinder { radius, .. } if (radius - 5.0).abs() < 1e-12)), "{variant}");
        faces_away(&s.brep, 0, |q| [1.0, 2.0, q[2].clamp(1.0, 9.0)]);
    }
}

/// A tube of radius 100 and length 1000 whose side is its bottom circle swept a hair beside its
/// axis, in a file that states 1e-7 mm and has its seam's ends farther off the swept wall. In the
/// first the seam starts 2.1e-12 rad beside a quarter line (#8721: the wall's NURBS form began
/// with a knot span that short, and the kernel's trims of the wall failed); the second has its
/// coordinates rounded to six decimals (the seam's trim ended farther off it than its tolerance).
/// Both walls were left out and the tube came in open.
#[test]
fn a_swept_wall_takes_a_seam_that_lies_a_hair_off_it() {
    struct Refuses;
    impl Trims for Refuses {
        fn trims(&self, _: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
            Err("no trims".into())
        }
    }
    let (r, length) = (100.0, 1000.0);
    for (what, tilt, [low, high], out) in [("beside a quarter line", 2e-12, [-2.1e-10, 2.6e-7], 0.0), ("six decimals", 1e-9, [0.0, 1.4e-6], 5e-7)] {
        let mut w = W::default();
        let centres = [[0.0; 3], [out, tilt * length, length]];
        let ends = [[r, low, 0.0], [r + out, high, length]];
        let v = ends.map(|p| w.vertex(p));
        let [bottom, top] = [0, 1].map(|i| {
            let k = w.circle(centres[i], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
            (k, w.add(format!("EDGE_CURVE('',#{0},#{0},#{k},.T.)", v[i])))
        });
        let seam = w.line_edge((v[0], ends[0]), (v[1], ends[1]), true, 1.0);
        let d = w.dir([0.0, tilt, 1.0]);
        let along = w.add(format!("VECTOR('',#{d},1.)"));
        let surface = w.add(format!("SURFACE_OF_LINEAR_EXTRUSION('',#{},#{along})", bottom.0));
        let wall = side(&mut w, &Cyl { circles: [bottom.1, top.1], seam, surface }, true);
        let cap = |w: &mut W, edge: u64, at: V, up: bool| {
            let use_ = w.oe(edge, up);
            let bound = w.bound(&[use_], true, true);
            let plane = w.plane(at, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
            w.face(&[bound], plane, up)
        };
        let caps = [cap(&mut w, bottom.1, centres[0], false), cap(&mut w, top.1, centres[1], true)];
        let shell = closed_shell(&mut w, &[caps[0], wall, caps[1]]);
        let solid = w.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
        // Every trim of the wall has a closed form: the kernel, which refuses here, is not asked.
        let s = one_solid_with(&w.file(&[solid]), &Refuses);
        assert_eq!(counts(&s.brep), [2, 1, 3, 3, 2], "{what}");
        let knots = s.brep.faces.iter().find_map(|f| match &f.surface {
            BSurface::RationalSpline { u_knots, .. } => Some(u_knots),
            _ => None,
        });
        let knots = knots.unwrap_or_else(|| panic!("{what}: the wall is no spline"));
        assert!(knots.windows(2).all(|k| k[1] == k[0] || k[1] - k[0] > 0.9), "{what}: {knots:?}");
        // The seam's tolerance covers its distance from the wall with the margin of any edge off its
        // surface, and grows no further.
        let gap = det::hypot(out, high - tilt * length);
        let held = s.brep.edges.iter().filter(|e| matches!(e.curve, BCurve::Line { .. })).map(|e| e.tolerance).fold(0.0, f64::max);
        assert!((gap..11.0 * gap).contains(&held), "{what}: {held} for {gap}");

        let mut k = solidcore::Kernel::default();
        let mut body = solidcore_convert::brep::to_kernel_body(&mut k, &s.brep, true).unwrap();
        let exact = PI * r * r * length;
        let volume = solidcore::mass::integrator::properties::brep_mass_properties_default(&k, &mut body, 1e-6, 1.0, solidcore::math::Point3::ZERO)
            .unwrap()
            .properties
            .volume;
        assert!((volume - exact).abs() < 1e-8 * exact, "{what}: {volume} against {exact}");
    }
}

/// The block 40 × 30 × 20 with its four vertical edges rounded by quarter ellipses (0.2 along x,
/// 0.12 along y), its corner walls `SURFACE_OF_LINEAR_EXTRUSION`s of the ellipses, written with
/// its least corner at `o`, uncertainty 1e-6 mm; read as one solid.
fn elliptic_block(o: V) -> Solid {
    let (rx, ry, wd, dp, h) = (0.2, 0.12, 40.0, 30.0, 20.0);
    let at = |x: f64, y: f64, z: f64| [o[0] + x, o[1] + y, o[2] + z];
    let q = [(rx, 0.0), (wd - rx, 0.0), (wd, ry), (wd, dp - ry), (wd - rx, dp), (rx, dp), (0.0, dp - ry), (0.0, ry)];
    // the corners: the edge from q[i] to q[i + 1] turns about the centre given
    let centre = |i: usize| match i {
        1 => Some((wd - rx, ry)),
        3 => Some((wd - rx, dp - ry)),
        5 => Some((rx, dp - ry)),
        7 => Some((rx, ry)),
        _ => None,
    };
    let mut w = W::default();
    let lo: Vec<(u64, V)> = q.iter().map(|&(x, y)| (w.vertex(at(x, y, 0.0)), at(x, y, 0.0))).collect();
    let hi: Vec<(u64, V)> = q.iter().map(|&(x, y)| (w.vertex(at(x, y, h)), at(x, y, h))).collect();
    let ellipse = |w: &mut W, (cx, cy): (f64, f64), z: f64| {
        let a = w.axis(at(cx, cy, z), [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        w.add(format!("ELLIPSE('',#{a},{},{})", real(rx), real(ry)))
    };
    let (mut lo_e, mut hi_e, mut up) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..8 {
        let j = (i + 1) % 8;
        up.push(w.line_edge(lo[i], hi[i], true, 1.0));
        for (z, vs, out) in [(0.0, &lo, &mut lo_e), (h, &hi, &mut hi_e)] {
            let e = match centre(i) {
                Some(c) => {
                    let curve = ellipse(&mut w, c, z);
                    w.add(format!("EDGE_CURVE('',#{},#{},#{curve},.T.)", vs[i].0, vs[j].0))
                }
                None => w.line_edge(vs[i], vs[j], true, 1.0),
            };
            out.push(e);
        }
    }
    let mut faces = Vec::new();
    for i in 0..8 {
        let j = (i + 1) % 8;
        let surface = match centre(i) {
            Some(c) => {
                let curve = ellipse(&mut w, c, 0.0);
                let z = w.dir([0.0, 0.0, 1.0]);
                let v = w.add(format!("VECTOR('',#{z},{})", real(h)));
                w.add(format!("SURFACE_OF_LINEAR_EXTRUSION('',#{curve},#{v})"))
            }
            None => {
                let (a, b) = (q[i], q[j]);
                let l = det::hypot(b.0 - a.0, b.1 - a.1);
                let d = [(b.0 - a.0) / l, (b.1 - a.1) / l, 0.0];
                w.plane(at(a.0, a.1, 0.0), [d[1], -d[0], 0.0], d)
            }
        };
        let oes = [w.oe(lo_e[i], true), w.oe(up[j], true), w.oe(hi_e[i], false), w.oe(up[i], false)];
        let b = w.bound(&oes, true, true);
        faces.push(w.face(&[b], surface, true));
    }
    let bottom: Vec<u64> = (0..8).rev().map(|i| w.oe(lo_e[i], false)).collect();
    let top: Vec<u64> = (0..8).map(|i| w.oe(hi_e[i], true)).collect();
    for (oes, z, n) in [(bottom, 0.0, -1.0), (top, h, 1.0)] {
        let plane = w.plane(at(0.0, 0.0, z), [0.0, 0.0, n], [1.0, 0.0, 0.0]);
        let b = w.bound(&oes, true, true);
        faces.push(w.face(&[b], plane, true));
    }
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
    one_solid(&w.file_with_uncertainty(&[solid], 1e-6))
}

/// #34654: the reader pads each face's parameter box past the knots of its surface, so a corner
/// wall's box holds a sliver of each neighbouring quarter of its ellipse. Shell reads the slivers
/// from their whole spans, so the elliptic block hollows with every wall short of its least
/// radius of curvature (`0.12^2 / 0.2 = 0.072`) as far from the origin as at it, and refuses a
/// wall past it everywhere. (Read from slivers restricted to 2e-6 of their spans, the radius came
/// out as small as 0.023 at 10,000 from the origin: walls of 0.04 and 0.06 were refused from
/// 3,000, 0.06 from 1,000.)
///
/// The volume is the closed form's: the cavity is the profile's inward parallel by the wall
/// `w` (area `A - L w + pi w^2` by Steiner's formula, `w` short of every radius of the convex
/// profile) over the height `20 - w`. Its corner walls are the only faces not exact: offsets of
/// the ellipse, which has no rational offset, fitted within the body's tolerance, so the volume
/// is within that tolerance times their area, `(L_e - 2 pi w)(20 - w)` with `L_e` the ellipse's
/// perimeter (each inner corner a quarter of it, shortened by `w pi / 2`).
#[test]
fn an_elliptic_block_shells_far_from_the_origin_as_at_it() {
    let (rx, ry, h) = (0.2_f64, 0.12_f64, 20.0);
    // the ellipse's perimeter: 2,000 Simpson steps of a smooth periodic integrand, far below 1e-12
    let n = 2000;
    let step = FRAC_PI_2 / f64::from(n);
    let speed = |t: f64| {
        let (s, c) = (det::sin(t), det::cos(t));
        (rx * rx * s * s + ry * ry * c * c).sqrt()
    };
    let inner: f64 = (1..n).map(|i| speed(f64::from(i) * step) * if i % 2 == 1 { 4.0 } else { 2.0 }).sum();
    let perimeter = 4.0 * (speed(0.0) + speed(FRAC_PI_2) + inner) * step / 3.0;
    let area = 40.0 * 30.0 - 4.0 * rx * ry * (1.0 - PI / 4.0);
    let length = 2.0 * (40.0 - 2.0 * rx) + 2.0 * (30.0 - 2.0 * ry) + perimeter;
    for o in [[0.0; 3], [1000.0, -1000.0, 1000.0], [1e4, -1e4, 1e4]] {
        let solid = elliptic_block(o);
        let tol = solid.brep.tolerance;
        for wall in [0.02, 0.04, 0.06, 0.0721, 0.0725] {
            let (body, _) = solidcore_ops::Body::from_record(&solid.brep, false).unwrap();
            let order = body.own_order();
            let top = body.face_at(&order, [o[0] + 20.0, o[1] + 15.0, o[2] + h], 1e-6).unwrap().unwrap();
            let made = solidcore_ops::shell(&body, &order, &[top], -wall);
            if wall > 0.072 {
                assert!(made.is_err(), "a wall of {wall} at {o:?} is past the least radius");
                continue;
            }
            made.unwrap_or_else(|e| panic!("a wall of {wall} at {o:?}: {e:?}"));
            assert!(body.check(solidcore_ops::check::CheckLevel::All).unwrap().is_valid(), "{wall} at {o:?}");
            let want = h * area - (area - length * wall + PI * wall * wall) * (h - wall);
            let fitted = (perimeter - 2.0 * PI * wall) * (h - wall);
            let got = body.volume(1e-9).unwrap();
            assert!((got - want).abs() <= tol * fitted, "{got} versus {want} ({wall} at {o:?}, tolerance {tol})");
        }
    }
}

#[test]
fn parabola_and_hyperbola_edges_bound_faces() {
    for kind in ["PARABOLA('',#{a},0.5)", "HYPERBOLA('',#{a},1.,1.)"] {
        let mut w = W::default();
        let at = |t: f64| if kind.starts_with("PARABOLA") { [0.5 * t * t, t, 0.0] } else { [det::cosh(t), det::sinh(t), 0.0] };
        let (p1, p2) = (at(-1.5), at(1.5));
        let (v1, v2) = (w.vertex(p1), w.vertex(p2));
        let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let conic = w.add(kind.replace("{a}", &a.to_string()));
        let e1 = w.add(format!("EDGE_CURVE('',#{v1},#{v2},#{conic},.T.)"));
        let e2 = w.line_edge((v2, p2), (v1, p1), true, 1.0);
        let (o1, o2) = (w.oe(e1, true), w.oe(e2, true));
        let bound = w.bound(&[o1, o2], true, true);
        let plane = w.plane([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
        let face = w.face(&[bound], plane, true);
        let shell = w.add(format!("OPEN_SHELL('',(#{face}))"));
        let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('',(#{shell}))"));
        let s = one_solid(&w.file(&[model]));
        assert_eq!(counts(&s.brep), [1, 1, 1, 2, 2], "{kind}");
        let e = s.brep.edges.iter().find(|e| !matches!(e.curve, BCurve::Line { .. })).unwrap();
        assert_eq!(e.interval, [-1.5, 1.5]);
        let c = CurveEval::new(&e.curve).unwrap();
        for k in 0..=12 {
            let p = c.point(-1.5 + 0.25 * f64::from(k)).unwrap();
            let on = if kind.starts_with("PARABOLA") { p.y * p.y - 2.0 * p.x } else { p.x * p.x - p.y * p.y - 1.0 };
            assert!(on.abs() < 1e-12, "{kind}: {p:?}");
        }
    }
}

/// SolidCraft's own export of a cross-bored rod whose bore rim is a B-spline of 1 399 control
/// points running back and forth across the bore (tests/step-regressions in SolidCraft, #4598):
/// the rim's faces have no closed-form pcurves there, and the refusal names the face rather
/// than build the folded rim. Ported from step-brep's `tests/issue_2583_topology_first.rs` with
/// its fixture; step-brep built the rim as written.
#[test]
fn rod_doubled_edge_names_the_face_of_its_folded_rim() {
    let text = include_str!("../tests/fixtures/rod_doubled_edge.step");
    let r = read_solids(&p21::parse(text).unwrap());
    assert!(r.solids.is_empty());
    let why = &r.failures.first().expect("a refusal").message;
    assert!(super::named_face(why).is_some(), "{why}");
}

/// A sliver face's parameter box is `OPEN_DOMAIN_SPAN` across even against a bound of its
/// surface's natural range, and pcurves wholly outside that range stay an empty box (#12757).
#[test]
fn face_domain_sliver_at_a_natural_bound() {
    use std::f64::consts::FRAC_PI_2;
    let ball = BSurface::Sphere { frame: Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: 5.0 };
    let loop_at = |v0: f64, v1: f64| vec![vec![Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[0.1, v0], [0.3, v1]] }]];
    for (v0, v1, want) in [
        (-FRAC_PI_2, -FRAC_PI_2 + 1e-6, [-FRAC_PI_2, -FRAC_PI_2 + OPEN_DOMAIN_SPAN]),
        (FRAC_PI_2 - 1e-6, FRAC_PI_2, [FRAC_PI_2 - OPEN_DOMAIN_SPAN, FRAC_PI_2]),
    ] {
        let d = face_domain(&ball, &loop_at(v0, v1)).unwrap();
        assert!((d[1][0] - want[0]).abs() < 1e-12 && (d[1][1] - want[1]).abs() < 1e-12, "{v0} {v1}: {d:?}");
    }
    let mid = face_domain(&ball, &loop_at(0.0, 1e-6)).unwrap();
    assert!((mid[1][1] - mid[1][0] - OPEN_DOMAIN_SPAN).abs() < 1e-12 && mid[1][0] < 0.0 && mid[1][1] > 1e-6, "{mid:?}");
    assert!(face_domain(&ball, &loop_at(FRAC_PI_2 + 1e-4, FRAC_PI_2 + 2e-4)).is_err());
}

/// A prism over a closed periodic cubic (an octagon's uniform B-spline, written unclamped with
/// v_closed .T., its first three control points repeated at the end, as exporters write a closed
/// spline) from z = 0 to 4: its side is a ruled spline closed in v, bounded by the two closed
/// B-spline curves without a seam edge, closed by two planar caps. The unclamped knots are
/// clamped on reading (the same surface: its points at the domain's ends are the curves'), and
/// the side gets a seam along its boundary row from the bottom curve's vertex to the top's.
#[test]
fn a_spline_closed_in_v_without_a_seam_gets_one() {
    let octagon: Vec<V> = (0..8).map(|k| f64::from(k) * std::f64::consts::FRAC_PI_4).map(|t| [5.0 * det::cos(t), 5.0 * det::sin(t), 0.0]).collect();
    let wrapped: Vec<V> = octagon.iter().chain(octagon.iter().take(3)).copied().collect();
    let knots = (0..15).map(|k| real(f64::from(k))).collect::<Vec<_>>().join(",");
    let ones = vec!["1"; 15].join(",");
    let mut w = W::default();
    let at = |p: V, z: f64| [p[0], p[1], z];
    let curve = |w: &mut W, z: f64| {
        let pts: Vec<u64> = wrapped.iter().map(|p| w.pt(at(*p, z))).collect();
        w.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.T.,.F.,({ones}),({knots}),.UNSPECIFIED.)", list(&pts)))
    };
    // The uniform cubic at its domain's start (t = 3): (P0 + 4 P1 + P2) / 6.
    let start = |z: f64| {
        let [a, b, c] = [octagon[0], octagon[1], octagon[2]];
        [(a[0] + 4.0 * b[0] + c[0]) / 6.0, (a[1] + 4.0 * b[1] + c[1]) / 6.0, z]
    };
    let edge = |w: &mut W, z: f64| {
        let k = curve(w, z);
        let v = w.vertex(start(z));
        w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"))
    };
    let (bottom, top) = (edge(&mut w, 0.0), edge(&mut w, 4.0));
    let rows: Vec<String> = [0.0, 4.0]
        .iter()
        .map(|z| {
            let pts: Vec<u64> = wrapped.iter().map(|p| w.pt(at(*p, *z))).collect();
            format!("({})", list(&pts))
        })
        .collect();
    let surface = w.add(format!(
        "B_SPLINE_SURFACE_WITH_KNOTS('',1,3,({}),.RULED_SURF.,.F.,.T.,.F.,(2,2),({ones}),(0.,1.),({knots}),.UNSPECIFIED.)",
        rows.join(",")
    ));
    // The side's normal (along z, then round counter-clockwise) points in: same_sense .F.;
    // outward, the bottom curve runs counter-clockwise about +z, the top clockwise.
    let (x, y) = (w.oe(bottom, true), w.oe(top, false));
    let (bx, by) = (w.bound(&[x], true, true), w.bound(&[y], false, true));
    let side = w.face(&[bx, by], surface, false);
    let plane_b = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let x = w.oe(bottom, false);
    let bx = w.bound(&[x], true, true);
    let cap_b = w.face(&[bx], plane_b, false);
    let plane_t = w.plane([0.0, 0.0, 4.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let x = w.oe(top, true);
    let bx = w.bound(&[x], true, true);
    let cap_t = w.face(&[bx], plane_t, true);
    let shell = closed_shell(&mut w, &[side, cap_b, cap_t]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('prism',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    assert_eq!(counts(&s.brep), [2, 1, 3, 3, 2]);
    assert!(s.notes.iter().any(|n| n.contains("1 seam edges added")), "{:?}", s.notes);
    // Clamped: the side's knots repeat their ends four times.
    let side = s.brep.faces.iter().find_map(|f| match &f.surface {
        BSurface::Spline { v_knots, .. } => Some(v_knots.clone()),
        _ => None,
    });
    let v_knots = side.expect("the side's spline");
    assert!(v_knots.iter().take(4).all(|k| *k == 3.0) && v_knots.iter().rev().take(4).all(|k| *k == 11.0), "{v_knots:?}");
    faces_away(&s.brep, 0, |p| [0.0, 0.0, p[2].clamp(1.0, 3.0)]);
}

/// A cone as a B-spline surface closed in v whose first u row collapses to its apex, bounded by
/// its base curve alone (a closed B-spline without a seam edge) and a planar cap: the face covers
/// the apex, a pole at the start of its u range, which lies on the side of lower u of a loop
/// running +v. It gets one seam along its boundary row, from the base curve's vertex to a new
/// vertex at the apex.
#[test]
fn a_spline_cone_closed_in_v_gets_a_seam_to_its_apex() {
    let octagon: Vec<V> = (0..8).map(|k| f64::from(k) * std::f64::consts::FRAC_PI_4).map(|t| [5.0 * det::cos(t), 5.0 * det::sin(t), 0.0]).collect();
    let wrapped: Vec<V> = octagon.iter().chain(octagon.iter().take(3)).copied().collect();
    let knots = (0..15).map(|k| real(f64::from(k))).collect::<Vec<_>>().join(",");
    let ones = vec!["1"; 15].join(",");
    let mut w = W::default();
    let pts: Vec<u64> = wrapped.iter().map(|p| w.pt(*p)).collect();
    let base = w.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.T.,.F.,({ones}),({knots}),.UNSPECIFIED.)", list(&pts)));
    // The uniform cubic at its domain's start (t = 3): (P0 + 4 P1 + P2) / 6.
    let [a, b, c] = [octagon[0], octagon[1], octagon[2]];
    let v = w.vertex([(a[0] + 4.0 * b[0] + c[0]) / 6.0, (a[1] + 4.0 * b[1] + c[1]) / 6.0, 0.0]);
    let edge = w.add(format!("EDGE_CURVE('',#{v},#{v},#{base},.T.)"));
    let apex: Vec<u64> = wrapped.iter().map(|_| w.pt([0.0, 0.0, 4.0])).collect();
    let rim: Vec<u64> = wrapped.iter().map(|p| w.pt(*p)).collect();
    let surface = w.add(format!(
        "B_SPLINE_SURFACE_WITH_KNOTS('',1,3,(({}),({})),.UNSPECIFIED.,.F.,.T.,.F.,(2,2),({ones}),(0.,1.),({knots}),.UNSPECIFIED.)",
        list(&apex),
        list(&rim)
    ));
    // From the apex (u = 0) down to the rim, then round counter-clockwise: the normal points
    // out, and outward the base curve runs counter-clockwise about +z.
    let x = w.oe(edge, true);
    let bx = w.bound(&[x], true, true);
    let side = w.face(&[bx], surface, true);
    let plane = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let x = w.oe(edge, false);
    let bx = w.bound(&[x], true, true);
    let cap = w.face(&[bx], plane, false);
    let shell = closed_shell(&mut w, &[side, cap]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('cone',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    assert_eq!(counts(&s.brep), [2, 1, 2, 2, 2]);
    assert!(s.notes.iter().any(|n| n.contains("1 seam edges added")), "{:?}", s.notes);
    assert!(
        s.brep.vertices.iter().any(|v| {
            let d = sub3(v.point, [0.0, 0.0, 4.0]);
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() <= 1e-9
        }),
        "no vertex at the apex"
    );
    faces_away(&s.brep, 0, |_| [0.0, 0.0, 1.0]);
}

/// A prism whose side is a B-spline surface closed around u (its first and last control columns
/// the same), extruded from a closed quintic on 121 points of a wavy outline (a radius of 5 ± 2 mm,
/// thirty waves round), as a fit-point spline is written; the side's loop has its seam,
/// a line at the knots' start used both ways. The turns the loop makes round u were counted from
/// each point's parameters found from the last point's alone, which settled on another wave
/// millimetres away and counted a turn the loop does not make: the side was refused as "a face
/// around an open surface of revolution with one bound" and the solid read open (#16723).
#[test]
fn a_wavy_spline_prism_with_its_seam_gets_no_other() {
    let n = 121;
    let outline: Vec<V> = (0..n)
        .map(|k| {
            // The last point is the first, exactly.
            let t = std::f64::consts::TAU * f64::from(k % (n - 1)) / f64::from(n - 1);
            let r = 5.0 + 2.0 * det::sin(30.0 * t);
            [r * det::cos(t), r * det::sin(t), 0.0]
        })
        .collect();
    // Clamped quintic knots: 0 and 1 six times, evenly between.
    let mults: Vec<&str> = (0..n - 4).map(|k| if k == 0 || k == n - 5 { "6" } else { "1" }).collect();
    let knots: Vec<String> = (0..n - 4).map(|k| real(f64::from(k) / f64::from(n - 5))).collect();
    let (mults, knots) = (mults.join(","), knots.join(","));
    let at = |p: V, z: f64| [p[0], p[1], z];
    let mut w = W::default();
    let curve = |w: &mut W, z: f64| {
        let pts: Vec<u64> = outline.iter().map(|p| w.pt(at(*p, z))).collect();
        w.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',5,({}),.UNSPECIFIED.,.T.,.F.,({mults}),({knots}),.UNSPECIFIED.)", list(&pts)))
    };
    let (v0, v1) = (w.vertex(at(outline[0], 0.0)), w.vertex(at(outline[0], 5.0)));
    let (kb, kt) = (curve(&mut w, 0.0), curve(&mut w, 5.0));
    let bottom = w.add(format!("EDGE_CURVE('',#{v0},#{v0},#{kb},.T.)"));
    let top = w.add(format!("EDGE_CURVE('',#{v1},#{v1},#{kt},.T.)"));
    let seam = w.line_edge((v0, at(outline[0], 0.0)), (v1, at(outline[0], 5.0)), true, 5.0);
    let rows: Vec<String> = outline
        .iter()
        .map(|p| {
            let (a, b) = (w.pt(at(*p, 0.0)), w.pt(at(*p, 5.0)));
            format!("(#{a},#{b})")
        })
        .collect();
    let surface = w.add(format!(
        "B_SPLINE_SURFACE_WITH_KNOTS('',5,1,({}),.UNSPECIFIED.,.T.,.F.,.F.,({mults}),(2,2),({knots}),(0.,5.),.UNSPECIFIED.)",
        rows.join(",")
    ));
    // Along the outline (counter-clockwise about +z) and up: the side's normal points out. Its
    // loop runs round the bottom, up the seam, back round the top and down the seam.
    let uses = [w.oe(bottom, true), w.oe(seam, true), w.oe(top, false), w.oe(seam, false)];
    let bx = w.bound(&uses, true, true);
    let side = w.face(&[bx], surface, true);
    let plane_b = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let x = w.oe(bottom, false);
    let bx = w.bound(&[x], true, true);
    let cap_b = w.face(&[bx], plane_b, false);
    let plane_t = w.plane([0.0, 0.0, 5.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let x = w.oe(top, true);
    let bx = w.bound(&[x], true, true);
    let cap_t = w.face(&[bx], plane_t, true);
    let shell = closed_shell(&mut w, &[side, cap_b, cap_t]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('wavy prism',#{shell})"));
    let s = one_solid(&w.file_with_uncertainty(&[solid], 0.01));
    assert_eq!(counts(&s.brep), [2, 1, 3, 3, 2]);
    assert!(!s.notes.iter().any(|n| n.contains("seam edges added")), "{:?}", s.notes);
    faces_away(&s.brep, 0, |p| [0.0, 0.0, p[2].clamp(1.0, 4.0)]);
}

/// A loop's samples each within the tolerance of two parts of a surface periodic in u: the one
/// the loop runs on, and another between 0.4 and 0.6 of a period away, nearer for the middle
/// half of the loop. Taking the nearer at each sample jumps about +0.45 of a period out and +0.45 back
/// (the offset now past half a period, wrapped the other way) and counts a turn the loop does
/// not make. The count keeps to the part the loop is on: no turn for a loop running along v,
/// one for a loop running once round u.
#[test]
fn a_loop_within_the_tolerance_of_two_parts_of_a_surface_keeps_its_turns() {
    let n = 20;
    let reach = 0.01;
    for (turns, expected) in [(0.0, [0, 0]), (1.0, [1, 0])] {
        let mut t = seams::Turns::new([Some(1.0), None]);
        for k in 0..=n {
            let s = f64::from(k) / f64::from(n);
            let on = [(turns * s).rem_euclid(1.0), s];
            let other = [(on[0] + 0.4 + 0.2 * s).rem_euclid(1.0), s];
            let nearer = (5..15).contains(&k);
            assert!(t.step(&[(on, 0.5 * reach), (other, if nearer { 0.4 } else { 0.6 } * reach)], reach));
        }
        t.close();
        assert_eq!(t.count(), expected, "{turns} turns");
    }
}

#[test]
fn pcurves_past_a_quarter_line_the_form_ends_on_are_put_on_the_form() {
    // A cylinder face from 2e-5 rad before the frame's x axis to 0.5 rad (its straight edge 0.2 um
    // off the quarter line, under the 1e-3 mm tolerance): the form starts on the quarter line,
    // and the edge's pcurve, on the angle the edge has, lies past the form's range.
    let r = 10.0;
    let label = BSurface::Cylinder { frame: Frame { origin: [1.0, 2.0, 3.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: r };
    let (eps, tol) = (2e-5, 1e-3);
    let domain = [[-eps, 0.5], [0.0, 5.0]];
    let (f, d) = crate::kernel::form::surface_within(&label, domain, tol).unwrap();
    assert_eq!(d[0][0], 0.0, "the form starts on the quarter line: {d:?}");
    let past = crate::kernel::form::param(-eps);
    assert!(past < 0.0 && past > -eps, "{past}");
    let line = |u: f64| Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[u, 0.0], [u, 5.0]] };
    // An arc along the bottom from the edge's end, as a rational segment (weights 1, 0.9, 1).
    let w = 0.9;
    let arc =
        Curve2::RationalSpline { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], homogeneous: vec![[past, 0.0, 1.0], [0.1 * w, 0.0, w], [0.3, 0.0, 1.0]] };
    let far = crate::kernel::form::param(-0.01);
    let mut pcs = vec![vec![line(past), arc], vec![line(far)]];
    assert_eq!(onto_form(&f, &label, domain, tol, &mut pcs), 3, "the line's two ends and the arc's start");
    assert_eq!(pcs[0][0], line(0.0));
    match &pcs[0][1] {
        Curve2::RationalSpline { homogeneous, .. } => assert_eq!(homogeneous[0], [0.0, 0.0, 1.0]),
        c => panic!("{c:?}"),
    }
    // A point further out than the tolerance's angle is left for the check to refuse.
    assert_eq!(pcs[1][0], line(far));
    // The moved pcurve is on the form within the tolerance of where the edge is.
    let (on_form, on_label) = (SurfaceEval::new(&f).unwrap(), SurfaceEval::new(&label).unwrap());
    for v in [0.0, 2.5, 5.0] {
        let gap = on_form.point([0.0, v]).unwrap().dist(on_label.point([-eps, v]).unwrap());
        assert!(gap <= tol && (gap - r * eps).abs() < 1e-9, "{v}: {gap}");
    }
}

#[test]
fn pcurves_a_few_microns_past_the_height_a_cone_form_ends_at_are_put_on_the_form() {
    // A cone face of half angle 60 degrees over heights 1 to 4: its form ends where the domain
    // does. A line pcurve fitted 0.4 tol below the bottom (a height that moves the surface by
    // 0.8 tol along the cone's line) is put on it; one 0.6 tol above the top (1.2 tol) is not.
    let half_angle = std::f64::consts::FRAC_PI_3;
    let label = BSurface::Cone {
        frame: Frame { origin: [1.0, 2.0, 3.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] },
        radius_at_origin: 5.0,
        half_angle,
    };
    let tol = 1e-3;
    let domain = [[0.2, 1.0], [1.0, 4.0]];
    let (f, _) = crate::kernel::form::surface_within(&label, domain, tol).unwrap();
    let ranges = solidcore_ops::label::surface_natural(&f);
    assert!(matches!(ranges.get(1), Some(Natural::Range(a, b)) if *a == 1.0 && *b == 4.0), "{ranges:?}");
    let u = crate::kernel::form::param(0.5);
    let line = |v0: f64, v1: f64| Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[u, v0], [u, v1]] };
    let mut pcs = vec![vec![line(1.0 - 0.4 * tol, 2.0)], vec![line(3.0, 4.0 + 0.6 * tol)]];
    assert_eq!(onto_form(&f, &label, domain, tol, &mut pcs), 1, "only the end within the tolerance moves");
    assert_eq!(pcs[0][0], line(1.0, 2.0));
    assert_eq!(pcs[1][0], line(3.0, 4.0 + 0.6 * tol));
    // The move is the surface's distance between the two heights, within the tolerance.
    let on = SurfaceEval::new(&f).unwrap();
    let gap = on.point([u, 1.0]).unwrap().dist(on.point([u, 1.0 - 0.4 * tol]).unwrap());
    assert!(gap <= tol && (gap - 0.8 * tol).abs() < 1e-9, "{gap}");
}

/// The turn, in degrees, of a spline pcurve's control polygon at each interior knot of the
/// curve's degree's multiplicity: there the curve is a chain of Bézier pieces, the knot's control
/// point is the joint, and the polygon's turn at it is the curve's.
fn joint_turns(c: &Curve2) -> Vec<f64> {
    let Curve2::Spline { knots, points } = c else { panic!("{c:?}") };
    let degree = knots.len() - points.len() - 1;
    let mut turns = Vec::new();
    let mut i = degree + 1;
    while i < points.len() {
        let m = knots[i..].iter().take_while(|&&k| k == knots[i]).count();
        if m == degree {
            let (a, p, b) = (points[i - 2], points[i - 1], points[i]);
            let (s, t) = ([p[0] - a[0], p[1] - a[1]], [b[0] - p[0], b[1] - p[1]]);
            turns.push(det::atan2(s[0] * t[1] - s[1] * t[0], s[0] * t[0] + s[1] * t[1]).to_degrees().abs());
        }
        i += m;
    }
    turns
}

/// A cylinder of radius 10 and a cone of half angle 60 degrees, each with the height its form's
/// height moves the surface by per unit along its line (1 and cos 60 degrees).
fn labels_along_their_height() -> [(BSurface, f64); 2] {
    let frame = || Frame { origin: [1.0, 2.0, 3.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
    let half_angle = std::f64::consts::FRAC_PI_3;
    [
        (BSurface::Cylinder { frame: frame(), radius: 10.0 }, 1.0),
        (BSurface::Cone { frame: frame(), radius_at_origin: 5.0, half_angle }, det::cos(half_angle)),
    ]
}

#[test]
fn a_smooth_pcurve_whose_crest_runs_past_the_height_a_form_ends_at_keeps_its_joints_smooth() {
    // Three cubic pieces joined smoothly (each joint's knot of multiplicity 3, its control point the
    // middle of its two neighbours) rise to a crest just past the top of the form: the fifth and
    // sixth control points lie 0.3 and 0.8 of the height's reach above it, both joints below. The
    // pcurve's ends are inside. Moving the two crest points down onto the top, and not the joints
    // beside them, turned the curve at both joints. Each is moved with its joint and the joint's
    // other neighbour, by its own move: the joints stay smooth and every point is on the form.
    let tol = 1e-3;
    for (label, per_height) in labels_along_their_height() {
        let domain = [[0.2, 1.0], [1.0, 4.0]];
        let (f, _) = crate::kernel::form::surface_within(&label, domain, tol).unwrap();
        let top = 4.0;
        let ranges = solidcore_ops::label::surface_natural(&f);
        assert!(matches!(ranges.get(1), Some(Natural::Range(_, b)) if *b == top), "{ranges:?}");
        let reach = tol * per_height;
        let (u0, u1) = (crate::kernel::form::param(0.3), crate::kernel::form::param(0.9));
        let u = |i: u32| u0 + (u1 - u0) * f64::from(i) / 9.0;
        let (crest_a, crest_b) = (top + 0.3 * reach, top + 0.8 * reach);
        let v = [top - 0.010, top - 0.006, top - 0.002, 0.0, crest_a, crest_b, 0.0, top - 0.003, top - 0.007, top - 0.010];
        let mut points: Vec<[f64; 2]> = (0..10).map(|i| [u(i), v[i as usize]]).collect();
        points[3] = [0.5 * (points[2][0] + points[4][0]), 0.5 * (points[2][1] + points[4][1])];
        points[6] = [0.5 * (points[5][0] + points[7][0]), 0.5 * (points[5][1] + points[7][1])];
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0];
        let crest = Curve2::Spline { knots, points };
        assert!(joint_turns(&crest).iter().all(|t| *t < 1e-9), "{:?}", joint_turns(&crest));
        let mut pcs = vec![vec![crest.clone()]];
        let moved = onto_form(&f, &label, domain, tol, &mut pcs);
        let turns = joint_turns(&pcs[0][0]);
        assert!(turns.iter().all(|t| *t < 1e-9), "{label:?}: the joints turn by {turns:?} degrees");
        assert_eq!(moved, 6, "{label:?}: the two crest points, each with its joint's other two");
        let (Curve2::Spline { points: before, .. }, Curve2::Spline { points: after, .. }) = (&crest, &pcs[0][0]) else { panic!() };
        let by = [0.0, 0.0, -0.3 * reach, -0.3 * reach, -0.3 * reach, -0.8 * reach, -0.8 * reach, -0.8 * reach, 0.0, 0.0];
        for ((p, q), by) in before.iter().zip(after).zip(by) {
            assert_eq!(q[0], p[0], "{label:?}");
            assert!((q[1] - (p[1] + by)).abs() < 1e-12 && q[1] <= top, "{label:?}: {p:?} to {q:?}");
        }
        assert_eq!([after[4][1], after[5][1]], [top, top], "{label:?}: the crest is put on the top");
    }
}

#[test]
fn a_joints_points_that_one_move_cannot_put_on_the_height_range_are_moved_alone() {
    // A cylinder face over heights 1 to 2 at a tolerance of 0.5 (a reach of 0.5 along the height).
    // Each pcurve has a joint group past one end whose points span more of the height than the
    // range does: moved together by the farthest point's move, the point at its other side would
    // leave the range at the opposite end. The point past the end is moved alone instead, and
    // every control point, so the whole pcurve, stays on the range (the joint may turn).
    let (tol, lo, hi) = (0.5, 1.0, 2.0);
    let label = BSurface::Cylinder { frame: Frame { origin: [1.0, 2.0, 3.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: 10.0 };
    let domain = [[0.2, 1.0], [lo, hi]];
    let (f, _) = crate::kernel::form::surface_within(&label, domain, tol).unwrap();
    let ranges = solidcore_ops::label::surface_natural(&f);
    assert!(matches!(ranges.get(1), Some(Natural::Range(a, b)) if *a == lo && *b == hi), "{ranges:?}");
    let u = crate::kernel::form::param(0.5);
    let pcurve = |knots: &[f64], v: &[f64]| Curve2::Spline { knots: knots.to_vec(), points: v.iter().map(|v| [u, *v]).collect() };
    let cubic = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0];
    let quadratic = [0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 3.0];
    for (what, knots, v, at, end) in [
        // the joint (2, 3, 4), point 4 past the top: together, point 2 would go to 0.75
        ("a cubic past the top", &cubic[..], vec![1.0, 1.0, 1.125, 1.75, 2.375, 1.8, 1.5], 4, hi),
        // its mirror past the bottom: together, point 2 would go to 2.25
        ("a cubic past the bottom", &cubic[..], vec![2.0, 2.0, 1.875, 1.25, 0.625, 1.2, 1.5], 4, lo),
        // two quadratic joints merged into the group 1 to 5, point 4 past the bottom: together,
        // point 1 would go to 2.2
        ("two quadratic pieces past the bottom", &quadratic[..], vec![1.5, 1.9, 1.6, 1.1, 0.7, 1.0, 1.4], 4, lo),
    ] {
        let mut pcs = vec![vec![pcurve(knots, &v)]];
        let moved = onto_form(&f, &label, domain, tol, &mut pcs);
        let Curve2::Spline { points, .. } = &pcs[0][0] else { panic!() };
        assert!(points.iter().all(|p| lo <= p[1] && p[1] <= hi), "{what}: {points:?} leaves [{lo}, {hi}]");
        assert_eq!(moved, 1, "{what}: only the point past the end");
        let mut want = v.clone();
        want[at] = end;
        assert_eq!(points.iter().map(|p| p[1]).collect::<Vec<_>>(), want, "{what}");
    }
}

#[test]
fn a_pcurves_points_beside_a_joint_move_together() {
    let groups = |knots: &[f64], count: usize| crate::assembly::joint_groups(knots, count);
    // Three cubic pieces: each joint with the points either side of it.
    let cubic = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0];
    assert_eq!(groups(&cubic, 10), [vec![0], vec![1], vec![2, 3, 4], vec![5, 6, 7], vec![8], vec![9]]);
    // A cubic with single inner knots is smooth whatever its points: each alone.
    assert_eq!(groups(&[0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 3.0, 3.0, 3.0], 6), (0..6).map(|i| vec![i]).collect::<Vec<_>>());
    // Two quadratic pieces share the joint's neighbours with the next: one group past the ends.
    assert_eq!(groups(&[0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 3.0], 7), [vec![0], vec![1, 2, 3, 4, 5], vec![6]]);
    // A line, and knots that do not fit the count: each alone.
    assert_eq!(groups(&[0.0, 0.0, 1.0, 1.0], 2), [vec![0], vec![1]]);
    assert_eq!(groups(&[0.0, 1.0], 4), (0..4).map(|i| vec![i]).collect::<Vec<_>>());
}

#[test]
fn a_pcurves_end_and_a_piece_past_the_height_a_form_ends_at_are_put_on_it() {
    // One cubic piece whose end lies 0.4 of the height's reach past the top of the form (an edge's
    // end fitted a few microns past its vertex): the end is put on the top. One whose last span
    // lies past it, its end 0.4 and the point before 0.2 of the reach: a single piece has no joint
    // to turn at, so each is put on the top on its own.
    let tol = 1e-3;
    for (label, per_height) in labels_along_their_height() {
        let domain = [[0.2, 1.0], [1.0, 4.0]];
        let (f, _) = crate::kernel::form::surface_within(&label, domain, tol).unwrap();
        let top = 4.0;
        let reach = tol * per_height;
        let u = crate::kernel::form::param(0.5);
        let cubic = |v: [f64; 4]| Curve2::Spline { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], points: v.map(|v| [u, v]).to_vec() };
        let end_past = cubic([3.0, 3.4, 3.8, top + 0.4 * reach]);
        let span_past = cubic([3.0, 3.6, top + 0.2 * reach, top + 0.4 * reach]);
        let mut pcs = vec![vec![end_past], vec![span_past]];
        assert_eq!(onto_form(&f, &label, domain, tol, &mut pcs), 3, "{label:?}: the two ends and the point before one");
        assert_eq!(pcs[0][0], cubic([3.0, 3.4, 3.8, top]), "{label:?}");
        assert_eq!(pcs[1][0], cubic([3.0, 3.6, top, top]), "{label:?}");
    }
}

/// A kernel making the missing pcurves as SMLib makes some: each a straight line in (u, v)
/// between the true parameters of its edge's ends on the face's NURBS form, with no regard for
/// the form's range (a cylinder face; the angle unwrapped to the turn the face's domain is on).
struct Projected(std::sync::atomic::AtomicUsize);

impl Trims for Projected {
    fn trims(&self, face: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
        let BSurface::Cylinder { frame, .. } = face.surface else { return Err("not a cylinder".into()) };
        let (o, x, y) = (Vec3::from(frame.origin), Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
        let z = x.cross(y);
        let centre = 0.5 * (face.domain[0][0] + face.domain[0][1]);
        let at = |p: Vec3| -> [f64; 2] {
            let d = p - o;
            // A turn is four quarters of form parameter.
            let mut a = det::atan2(d.dot(y), d.dot(x));
            while crate::kernel::form::param(a) < centre - 2.0 {
                a += TAU;
            }
            while crate::kernel::form::param(a) > centre + 2.0 {
                a -= TAU;
            }
            [crate::kernel::form::param(a), d.dot(z)]
        };
        let mut out = Vec::new();
        for l in &face.loops {
            let mut pcs = Vec::new();
            for u in l {
                if let Some(pc) = &u.pcurve {
                    pcs.push(pc.clone());
                    continue;
                }
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let e = face.edges.get(u.edge as usize).ok_or("edge")?;
                let eval = CurveEval::new(e.nurbs.unwrap_or(e.curve)).map_err(|m| m.to_string())?;
                let [t0, t1] = e.interval;
                // The one curved edge written here ([`Run::Bulge`]): u = 0.8 t (1 - t), v = 1 - t.
                if matches!(e.curve, BCurve::Spline { .. }) {
                    pcs.push(Curve2::Spline { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], points: vec![[0.0, 1.0], [0.4, 0.5], [0.0, 0.0]] });
                    continue;
                }
                let (a, b) = (eval.point(t0).ok_or("start")?, eval.point(t1).ok_or("end")?);
                pcs.push(Curve2::Spline { knots: vec![t0, t0, t1, t1], points: vec![at(a), at(b)] });
            }
            out.push(pcs);
        }
        Ok(out)
    }
}

/// A quarter-cylinder wedge (radius 0.2 mm, height 5 mm, 0 to 100 degrees about +z) whose straight
/// edge runs from 1.9 um before the x axis to 1.9 um past it, 0.6 um outside the cylinder, in a
/// file of uncertainty 2e-3 mm: the face's extent ends within that of the x axis, so its form
/// starts there, while the skewed edge starts before it. Off the form cut short at the x axis by
/// more than half the tolerance, the edge takes its closed form on the form not cut short (its
/// kernel is not asked), and that pcurve is put on the form's range: every pcurve of the record
/// lies in its face's domain, as SMLib's check asks (`SmBrep::ValidatePointers` tests 70 and 71,
/// "Edge endpoints within face domain").
#[test]
fn a_skewed_edge_past_the_quarter_line_a_face_form_ends_on_stays_in_the_face_domain() {
    let (r, h, q): (f64, f64, f64) = (0.2, 5.0, 100f64.to_radians());
    // The edge 1.9 um either side of the x axis at the rim, and 0.6 um outside the cylinder: more
    // than half the tolerance off any line on the form cut short at the x axis.
    let (eps, rl) = (1.9e-3 / r, r + 0.6e-3);
    let mut w = W::default();
    let v = |w: &mut W, p: V| (w.vertex(p), p);
    let (p0, p1) = ([rl * det::cos(eps), -rl * det::sin(eps), 0.0], [rl * det::cos(eps), rl * det::sin(eps), h]);
    let nq = [-det::sin(q), det::cos(q), 0.0];
    // The axis edge: where the planes through the axis' foot, (p0, p1) and the 100 degree side
    // meet, up to the top.
    let np = Vec3::from(p0).cross(Vec3::from(p1));
    let line = np.cross(Vec3::from(nq));
    let a1 = [line.x * h / line.z, line.y * h / line.z, h];
    let (qb, qt) = ([r * det::cos(q), r * det::sin(q), 0.0], [r * det::cos(q), r * det::sin(q), h]);
    let (a0, a1, p0, p1, q0, q1) = (v(&mut w, [0.0; 3]), v(&mut w, a1), v(&mut w, p0), v(&mut w, p1), v(&mut w, qb), v(&mut w, qt));
    let edge = |w: &mut W, a: (u64, V), b: (u64, V)| w.line_edge(a, b, true, len3(sub3(b.1, a.1)));
    let (axis, e_p, e_q) = (edge(&mut w, a0, a1), edge(&mut w, p0, p1), edge(&mut w, q0, q1));
    let (r_pb, r_qb, r_pt, r_qt) = (edge(&mut w, a0, p0), edge(&mut w, a0, q0), edge(&mut w, a1, p1), edge(&mut w, a1, q1));
    let arc = |w: &mut W, a: (u64, V), b: (u64, V), z: f64| {
        let c = w.circle([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
        w.add(format!("EDGE_CURVE('',#{},#{},#{c},.T.)", a.0, b.0))
    };
    let (arc_b, arc_t) = (arc(&mut w, p0, q0, 0.0), arc(&mut w, p1, q1, h));
    let ax = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let cyl = w.add(format!("CYLINDRICAL_SURFACE('',#{ax},{})", real(r)));
    let face = |w: &mut W, uses: &[(u64, bool)], surface: u64, same_sense: bool| {
        let oes: Vec<u64> = uses.iter().map(|&(e, f)| w.oe(e, f)).collect();
        let b = w.bound(&oes, true, true);
        w.face(&[b], surface, same_sense)
    };
    let (bottom, top) = (w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]), w.plane([0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]));
    let side_q = w.plane([0.0; 3], nq, [det::cos(q), det::sin(q), 0.0]);
    let side_p = w.plane([0.0; 3], [np.x, np.y, np.z], p0.1);
    let faces = [
        face(&mut w, &[(e_q, true), (arc_t, false), (e_p, false), (arc_b, true)], cyl, true),
        face(&mut w, &[(r_qb, true), (arc_b, false), (r_pb, false)], bottom, false),
        face(&mut w, &[(r_pt, true), (arc_t, true), (r_qt, false)], top, true),
        face(&mut w, &[(axis, true), (r_qt, true), (e_q, false), (r_qb, false)], side_q, true),
        face(&mut w, &[(r_pb, true), (e_p, true), (r_pt, false), (axis, false)], side_p, true),
    ];
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('wedge',#{shell})"));
    let kernel = Projected(std::sync::atomic::AtomicUsize::new(0));
    let read = read_solids_with(&w.file_with_uncertainty(&[solid], 2e-3), &kernel);
    assert!(read.failures.is_empty(), "{:?}", read.failures);
    assert_eq!(kernel.0.load(std::sync::atomic::Ordering::Relaxed), 0, "the skewed edge's pcurve is its closed form");
    let b = &read.solids[0].brep;
    assert_eq!(counts(b), [2, 1, 5, 9, 6]);
    for (i, f) in b.faces.iter().enumerate() {
        let d = f.domain;
        for l in &f.loops {
            let Loop::Edges { edges } = l else { continue };
            for u in edges {
                let [t0, t1] = u.pcurve.interval().unwrap();
                for t in [t0, t1] {
                    let p = solidcore_ops::pcurve::eval(&u.pcurve, t).unwrap();
                    let out = (d[0][0] - p[0]).max(p[0] - d[0][1]).max(d[1][0] - p[1]).max(p[1] - d[1][1]);
                    assert!(out <= 1e-9, "face {i}, edge {}: {p:?} lies {out:e} outside the domain {d:?}", u.edge);
                }
            }
        }
    }
    solidcore_ops::record_check::validate(b).unwrap();
    solidcore_ops::record_check::agreement(b).unwrap();
}

/// A kernel making the missing pcurves of a torus face on its NURBS form: each a straight line
/// in (u, v) between the true form parameters of its edge's ends (a closed edge a turn round),
/// with no regard for the form's range, as SMLib's would be. It counts the uses it is asked for.
struct TubeLines(std::sync::atomic::AtomicUsize);

impl Trims for TubeLines {
    fn trims(&self, face: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
        let BSurface::Torus { frame, major_radius, .. } = face.surface else { return Err("not a torus".into()) };
        let (o, x, y) = (Vec3::from(frame.origin), Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
        let z = x.cross(y);
        let at = |p: Vec3| -> [f64; 2] {
            let d = p - o;
            let (dx, dy, dz) = (d.dot(x), d.dot(y), d.dot(z));
            let tube = det::atan2(dz, det::hypot(dx, dy) - major_radius).rem_euclid(TAU);
            [crate::kernel::form::param(det::atan2(dy, dx).rem_euclid(TAU)), crate::kernel::form::param(tube)]
        };
        let mut out = Vec::new();
        for l in &face.loops {
            let mut pcs = Vec::new();
            for u in l {
                if let Some(pc) = &u.pcurve {
                    pcs.push(pc.clone());
                    continue;
                }
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let e = face.edges.get(u.edge as usize).ok_or("edge")?;
                let eval = CurveEval::new(e.nurbs.unwrap_or(e.curve)).map_err(|m| m.to_string())?;
                let [t0, t1] = e.interval;
                let (a, mut b) = (at(eval.point(t0).ok_or("start")?), at(eval.point(t1).ok_or("end")?));
                if e.vertices[0] == e.vertices[1] {
                    b[0] = a[0] + 4.0;
                }
                pcs.push(Curve2::Spline { knots: vec![t0, t0, t1, t1], points: vec![a, b] });
            }
            out.push(pcs);
        }
        Ok(out)
    }
}

/// A cup (a torus of radii 4 and 1 mm about +z): its wall a quarter of the tube from its top
/// circle (tube angle 90 degrees, radius 4 mm at z = 1 mm) round to a circle 2e-3 rad past its
/// inner equator, its seam a tube circle edge in the plane y = 0, closed by a disc on each
/// circle, in a file of uncertainty 0.01 mm. Every edge lies on the torus exactly. The wall's
/// boundary ends 2e-3 rad (2e-3 mm along the tube) past the quarter line, within the file's
/// uncertainty, so its form ends there. The bottom circle and the seam's end there lie
/// that far off the form: the gap is measured and covered by their pcurve tolerances, so the
/// two have their closed forms on the form (a parallel, and a line along the tube) and the kernel
/// is asked for none. Without that, at the fitting tolerance of 1e-3 mm, the circle had none and
/// the seam's closed form ran past the form's knot range, where its pole query on the rational
/// net was refused ("off the surface's range ... rational net").
#[test]
fn a_torus_face_running_a_hair_past_the_quarter_line_its_form_ends_on_keeps_its_closed_form_pcurves() {
    let (major, minor, past): (f64, f64, f64) = (4.0, 1.0, 2e-3);
    let mut w = W::default();
    let (rb, zb) = (major - minor * det::cos(past), -minor * det::sin(past));
    let (v_bottom, v_top) = (w.vertex([rb, 0.0, zb]), w.vertex([major, 0.0, minor]));
    let ring = |w: &mut W, v: u64, r: f64, z: f64| {
        let k = w.circle([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
        w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"))
    };
    let (bottom, top) = (ring(&mut w, v_bottom, rb, zb), ring(&mut w, v_top, major, minor));
    // The seam: the tube circle at angle 0 about the axis, from the bottom vertex over the inner
    // equator to the top one (its own angle from pi - past to 3 pi / 2 about +y).
    let k = w.circle([major, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], minor);
    let seam = w.add(format!("EDGE_CURVE('',#{v_bottom},#{v_top},#{k},.T.)"));
    let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let torus = w.add(format!("TOROIDAL_SURFACE('',#{a},{},{})", real(major), real(minor)));
    let oes = [w.oe(bottom, true), w.oe(seam, true), w.oe(top, false), w.oe(seam, false)];
    let wall = w.bound(&oes, true, true);
    let wall = w.face(&[wall], torus, false);
    let disc = |w: &mut W, edge: u64, z: f64, up: bool| {
        let plane = w.plane([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let oe = w.oe(edge, up);
        let b = w.bound(&[oe], true, true);
        w.face(&[b], plane, up)
    };
    let (floor, lid) = (disc(&mut w, bottom, zb, false), disc(&mut w, top, minor, true));
    let shell = closed_shell(&mut w, &[wall, floor, lid]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('cup',#{shell})"));
    let kernel = TubeLines(std::sync::atomic::AtomicUsize::new(0));
    let read = read_solids_with(&w.file_with_uncertainty(&[solid], 1e-2), &kernel);
    assert!(read.failures.is_empty(), "{:?}", read.failures);
    assert_eq!(kernel.0.load(std::sync::atomic::Ordering::Relaxed), 0, "every pcurve of the wall is a closed form");
    let b = &read.solids[0].brep;
    assert_eq!(counts(b), [2, 1, 3, 3, 2]);
    // The wall's form ends on the quarter line at the inner equator (form parameter 2 along the
    // tube), and every pcurve lies in its face's domain.
    let wall = b.faces.iter().find(|f| f.loops.iter().any(|l| matches!(l, Loop::Edges { edges } if edges.len() == 4))).unwrap();
    assert!((wall.domain[1][1] - 2.0).abs() <= 1e-12, "{:?}", wall.domain);
    for (i, f) in b.faces.iter().enumerate() {
        let d = f.domain;
        for l in &f.loops {
            let Loop::Edges { edges } = l else { continue };
            for u in edges {
                let [t0, t1] = u.pcurve.interval().unwrap();
                for t in [t0, t1] {
                    let p = solidcore_ops::pcurve::eval(&u.pcurve, t).unwrap();
                    let out = (d[0][0] - p[0]).max(p[0] - d[0][1]).max(d[1][0] - p[1]).max(p[1] - d[1][1]);
                    assert!(out <= 1e-9, "face {i}, edge {}: {p:?} lies {out:e} outside the domain {d:?}", u.edge);
                }
            }
        }
    }
    solidcore_ops::record_check::validate(b).unwrap();
    solidcore_ops::record_check::agreement(b).unwrap();
    let (body, _) = solidcore_ops::body::Body::from_record(b, false).unwrap();
    body.check_solid().unwrap();
}

/// A wedge of a cylinder (radius 10 mm, 5 mm high) from -120 to 180 degrees about +z, in a file
/// of uncertainty 0.02 mm, whose corner at the top of its 180 degree side lies 0.008 mm outside
/// the cylinder, 1e-4 mm below the top and 1e-4 rad round past the side. The cylinder face is
/// its NURBS form, a turn from -180 degrees, and ends on the form's seam at that side; the drop
/// of the corner onto it stops on the face's bound and crosses the seam, a turn from the
/// corner's trims. The corner's point on the face is the one on the trims' side: the trims
/// closed onto it at the corner (the 1e-4 mm gap there) stay in the face's domain
/// (`SmBrep::ValidatePointers` tests 70 to 72, "Edge endpoints within face domain"), the corner
/// classifies on the face (`SmFace` test 12), and the kernel's check of the healed body reports
/// the sliver beside the seam once and otherwise at most the corner's gap off the cylinder. The
/// side edge runs from the seam at the bottom to the corner, 10.008 sin(1e-4) = 1.0008e-3 mm
/// across it at the top: its line provably leaves the seam check's strip of
/// `1000 * EFF_ZERO` = 1e-9 mm, so the corner's tolerance is no relief, and the cylinder (the
/// one closed face) reports a near miss of its seam (`SmFace` test 36).
#[test]
fn a_corner_off_a_face_where_it_ends_on_its_seam_is_on_the_face_and_its_trims_in_its_domain() {
    let (r, h): (f64, f64) = (10.0, 5.0);
    let (from, to) = ((-120f64).to_radians(), 180f64.to_radians());
    let (off, below, past) = (0.008, 1e-4, 1e-4);
    let mut w = W::default();
    let v = |w: &mut W, p: V| (w.vertex(p), p);
    let on = |a: f64, rr: f64, z: f64| [rr * det::cos(a), rr * det::sin(a), z];
    let (a0, a1) = (v(&mut w, [0.0; 3]), v(&mut w, [0.0, 0.0, h]));
    let (p0, p1) = (v(&mut w, on(from, r, 0.0)), v(&mut w, on(from, r, h)));
    let (q0, q1) = (v(&mut w, on(to, r, 0.0)), v(&mut w, on(to + past, r + off, h - below)));
    let edge = |w: &mut W, a: (u64, V), b: (u64, V)| w.line_edge(a, b, true, len3(sub3(b.1, a.1)));
    let (axis, e_p, e_q) = (edge(&mut w, a0, a1), edge(&mut w, p0, p1), edge(&mut w, q0, q1));
    let (r_pb, r_qb, r_pt, r_qt) = (edge(&mut w, a0, p0), edge(&mut w, a0, q0), edge(&mut w, a1, p1), edge(&mut w, a1, q1));
    let arc = |w: &mut W, a: (u64, V), b: (u64, V), z: f64| {
        let c = w.circle([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
        w.add(format!("EDGE_CURVE('',#{},#{},#{c},.T.)", a.0, b.0))
    };
    let (arc_b, arc_t) = (arc(&mut w, p0, q0, 0.0), arc(&mut w, p1, q1, h));
    let ax = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let cyl = w.add(format!("CYLINDRICAL_SURFACE('',#{ax},{})", real(r)));
    let face = |w: &mut W, uses: &[(u64, bool)], surface: u64, same_sense: bool| {
        let oes: Vec<u64> = uses.iter().map(|&(e, f)| w.oe(e, f)).collect();
        let b = w.bound(&oes, true, true);
        w.face(&[b], surface, same_sense)
    };
    let (bottom, top) = (w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]), w.plane([0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]));
    let side_q = w.plane([0.0; 3], [-det::sin(to), det::cos(to), 0.0], [det::cos(to), det::sin(to), 0.0]);
    let side_p = w.plane([0.0; 3], [det::sin(from), -det::cos(from), 0.0], [det::cos(from), det::sin(from), 0.0]);
    let faces = [
        face(&mut w, &[(e_q, true), (arc_t, false), (e_p, false), (arc_b, true)], cyl, true),
        face(&mut w, &[(r_qb, true), (arc_b, false), (r_pb, false)], bottom, false),
        face(&mut w, &[(r_pt, true), (arc_t, true), (r_qt, false)], top, true),
        face(&mut w, &[(axis, true), (r_qt, true), (e_q, false), (r_qb, false)], side_q, true),
        face(&mut w, &[(r_pb, true), (e_p, true), (r_pt, false), (axis, false)], side_p, true),
    ];
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('wedge',#{shell})"));
    let kernel = Projected(std::sync::atomic::AtomicUsize::new(0));
    let read = read_solids_with(&w.file_with_uncertainty(&[solid], 2e-2), &kernel);
    assert!(read.failures.is_empty(), "{:?}", read.failures);
    let b = &read.solids[0].brep;
    assert_eq!(counts(b), [2, 1, 5, 9, 6]);
    let (body, _) = solidcore_ops::body::Body::from_record(b, false).unwrap();
    let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
    const NEAR_MISS: &str = "Face Near missing Seam";
    let near_misses = report.text.lines().filter(|line| line.contains(NEAR_MISS)).count();
    assert_eq!(near_misses, 1, "{report}");
    for line in report.text.lines() {
        assert!(line.contains("Bad Gap: Vertex/Face gap") || line.contains(NEAR_MISS), "{report}");
    }
    body.check_solid().unwrap();
}

/// A disc (radius 30 mm, 18 mm high) with a flat cut off its side, its cylinder face going 330
/// degrees about +z from 30.02 degrees to 360.02, in a file of uncertainty 0.02 mm (as Onshape
/// writes): the face ends 0.0105 mm past its frame's x axis, within the uncertainty, so its form
/// ends on that quarter line and its frame is not turned. Its two rim arcs, labelled on that
/// frame, run those 0.02 degrees into a fifth quarter of the grid. Each has a form that is its
/// arc (cut to it), not five whole quarters, a quarter past one turn, which the kernel refused
/// ("a conic's NURBS form does not run anticlockwise round it at most once"): the record goes
/// into the kernel, and the body has the disc's volume less the segment's.
#[test]
fn a_rim_arc_that_ends_within_the_tolerance_past_a_quarter_line_has_a_form_of_one_turn() {
    let (r, h): (f64, f64) = (30.0, 18.0);
    let (from, to) = (30.02_f64.to_radians(), 360.02_f64.to_radians());
    let on_rim = |a: f64, z: f64| [r * det::cos(a), r * det::sin(a), z];
    let mut w = W::default();
    let v = |w: &mut W, p: V| (w.vertex(p), p);
    let (a0, a1, b0, b1) = (v(&mut w, on_rim(from, 0.0)), v(&mut w, on_rim(from, h)), v(&mut w, on_rim(to, 0.0)), v(&mut w, on_rim(to, h)));
    let edge = |w: &mut W, a: (u64, V), b: (u64, V)| w.line_edge(a, b, true, len3(sub3(b.1, a.1)));
    let (up_a, up_b, chord_b, chord_t) = (edge(&mut w, a0, a1), edge(&mut w, b0, b1), edge(&mut w, b0, a0), edge(&mut w, a1, b1));
    let arc = |w: &mut W, a: (u64, V), b: (u64, V), z: f64| {
        let c = w.circle([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
        w.add(format!("EDGE_CURVE('',#{},#{},#{c},.T.)", a.0, b.0))
    };
    let (arc_b, arc_t) = (arc(&mut w, a0, b0, 0.0), arc(&mut w, a1, b1, h));
    let ax = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let cyl = w.add(format!("CYLINDRICAL_SURFACE('',#{ax},{})", real(r)));
    let face = |w: &mut W, uses: &[(u64, bool)], surface: u64, same_sense: bool| {
        let oes: Vec<u64> = uses.iter().map(|&(e, f)| w.oe(e, f)).collect();
        let b = w.bound(&oes, true, true);
        w.face(&[b], surface, same_sense)
    };
    let (bottom, top) = (w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]), w.plane([0.0, 0.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]));
    // The flat: through the two rulings, its normal out along the middle of the cut.
    let middle = 0.5 * (from + to - TAU);
    let flat = w.plane(b0.1, [det::cos(middle), det::sin(middle), 0.0], [-det::sin(middle), det::cos(middle), 0.0]);
    let faces = [
        face(&mut w, &[(arc_b, true), (up_b, true), (arc_t, false), (up_a, false)], cyl, true),
        face(&mut w, &[(chord_b, true), (up_a, true), (chord_t, true), (up_b, false)], flat, true),
        face(&mut w, &[(arc_b, false), (chord_b, false)], bottom, false),
        face(&mut w, &[(arc_t, true), (chord_t, false)], top, true),
    ];
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('disc',#{shell})"));
    // The rulings at the face's end lie past its form's range: their pcurves are the kernel's.
    let kernel = Projected(std::sync::atomic::AtomicUsize::new(0));
    let read = read_solids_with(&w.file_with_uncertainty(&[solid], 2e-2), &kernel);
    assert!(read.failures.is_empty(), "{:?}", read.failures);
    let b = &read.solids[0].brep;
    assert_eq!(counts(b), [2, 1, 4, 6, 4]);
    let mut arcs = 0;
    for e in &b.edges {
        let (BCurve::Circle { .. }, Some(BCurve::RationalSpline { knots, .. })) = (&e.curve, e.nurbs.as_deref()) else { continue };
        arcs += 1;
        let (first, last) = (knots[0], knots[knots.len() - 1]);
        assert_eq!([first, last], e.interval, "the form is the arc");
        let sweep = solidcore::eval::form::angle(last) - solidcore::eval::form::angle(first);
        assert!((sweep - (to - from)).abs() < 1e-12, "{sweep}");
    }
    assert_eq!(arcs, 2);
    let (body, _) = solidcore_ops::body::Body::from_record(b, false).unwrap();
    assert!(body.is_manifold_solid().unwrap());
    let cut = TAU - (to - from);
    let volume = h * r * r * (PI - 0.5 * (cut - det::sin(cut)));
    let mass = body.mass_properties(1e-6).unwrap();
    assert!((mass.volume - volume).abs() < 1e-5 * volume, "{} vs {volume}", mass.volume);
}

/// A spline face's pcurve a little past its patch's knot range is put on the range when that
/// moves the surface within its edge's tolerance, measured along the iso-line it runs on. The
/// RailCore V6 hotend's face #1310 is a whole bicubic patch whose edge along its first v row, of
/// tolerance 5.7e-4 mm, gets a closed-form pcurve from u = -4.1e-4 to 1.00097; its pole test
/// refused the end past the range ("OffRangeBeyondReach"), and the face was left out. Here the
/// row v = 0 is a straight line 0.3 mm long (the surface moves 0.3 mm per unit of u there), the
/// row v = 1 three times as long: bounded over the whole patch the move would exceed the
/// tolerance, along its own row it does not.
#[test]
fn a_pcurve_a_little_past_a_spline_patchs_knot_range_is_put_on_it() {
    let bezier = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let points: Vec<Vec<V>> = (0..4)
        .map(|i| {
            let x = f64::from(i) / 3.0;
            (0..4)
                .map(|j| {
                    let s = f64::from(j) / 3.0;
                    // The row's length grows from 0.3 at v = 0 to 0.9 at v = 1; a bulge inside.
                    let z = if (1..=2).contains(&i) && (1..=2).contains(&j) { 0.5 } else { 0.0 };
                    [0.3 * (1.0 + 2.0 * s) * x, 10.0 * s, z]
                })
                .collect()
        })
        .collect();
    let patch = BSurface::Spline { u_knots: bezier.clone(), v_knots: bezier, points };
    let row = |a: f64, b: f64| Curve2::Spline { knots: vec![-1.0, -1.0, 0.0, 0.0], points: vec![[a, 0.0], [b, 0.0]] };
    let (before, after) = (-4.1e-4, 1.0 + 9.7e-4);
    let tolerance = 5.7e-4;
    let mut pcs = vec![vec![row(after, before)]];
    assert_eq!(onto_knots(&patch, &[vec![tolerance]], &mut pcs), 1);
    assert_eq!(pcs[0][0], row(1.0, 0.0));
    // The same ends with a tolerance under 0.3 x 9.7e-4 mm stay where they are.
    let mut pcs = vec![vec![row(after, before)]];
    assert_eq!(onto_knots(&patch, &[vec![2e-4]], &mut pcs), 0);
    assert_eq!(pcs[0][0], row(after, before));
    // Measured along its own row the move is 0.3 x 9.7e-4 mm, within the tolerance (bounded
    // over the whole patch, where the row v = 1 moves 0.9 mm per unit of u, it would not be).
    let (_, moved) = SurfaceEval::new(&patch).unwrap().pcurve_onto_knots(&row(after, before), tolerance).unwrap().unwrap();
    assert!((0.3 * 9.7e-4..0.302 * 9.7e-4).contains(&moved), "{moved}");
    // A pcurve whose row also leaves the range across, where the surface moves 10 mm per unit of
    // v, is left as it is.
    let off = Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[before, -1e-3], [0.5, -1e-3]] };
    let mut pcs = vec![vec![off.clone()]];
    assert_eq!(onto_knots(&patch, &[vec![tolerance]], &mut pcs), 0);
    assert_eq!(pcs[0][0], off);
}

/// A rectangle on a cylinder's side (u its angle, one turn from `lo` to `hi`) from u = hi - 1 to
/// the seam, v 0.2 to 0.8, whose side on the seam is fitted 2.5e-9 of a turn past it while the
/// sides beside it end on it, as face #553893 of the Pro Shop file (a period of 0.0215, a seam
/// use 4.3e-11 past it): that side is put on the seam, the others stay. Left past it, the seam
/// completion would move it a whole turn, to u = lo, a turn from the sides it joins. A side half
/// a billionth of a turn past (the base period holds it), one that runs past the seam further
/// than it misses its neighbours (it crosses the seam), and a loop of one use stay as they are.
/// So does a side a quarter turn past the seam whose neighbours do not end on it, the next one
/// starting a whole turn back (a loop lifted past the seam, as at the pole of the sphere faces
/// #98053 and #98718 of file 211 in #12859): put on the seam it would be a quarter turn from its
/// edge, and the face was left out. Nor does one whose side before it ends on the seam while the
/// next starts a turn back: it is measured against the side on the seam only, and around the
/// period, so a side before it ending at lo, the seam's other side, meets it there and does not
/// let it move a quarter turn.
#[test]
fn a_pcurve_its_fit_leaves_past_a_closed_surfaces_seam_is_put_on_it() {
    let frame = Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
    let cylinder = BSurface::Cylinder { frame, radius: 3.0 };
    let domain = SurfaceEval::new(&cylinder).unwrap().domain();
    let ((lo, hi), period) = (domain.range[0].unwrap(), domain.period[0].unwrap());
    assert!((hi - lo - period).abs() < 1e-12 && period > 6.0, "{lo} {hi} {period}");
    let side = |a: [f64; 2], b: [f64; 2]| Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![a, b] };
    // The seam side at `seam`, the sides beside it ending at `to`.
    let rectangle = |seam: f64, to: f64| {
        vec![
            side([hi - 1.0, 0.2], [to, 0.2]),
            side([seam, 0.2], [seam, 0.8]),
            side([to, 0.8], [hi - 1.0, 0.8]),
            side([hi - 1.0, 0.8], [hi - 1.0, 0.2]),
        ]
    };
    let uses: Vec<(u32, bool)> = (0..4).map(|e| (e, true)).collect();
    // 2.5e-9 of a turn past: on the seam.
    let past = 2.5e-9 * period;
    let mut pcs = vec![rectangle(hi + past, hi)];
    assert_eq!(onto_seam(&cylinder, std::slice::from_ref(&uses), &mut pcs), 1);
    assert_eq!(pcs[0], rectangle(hi, hi));
    // Half a billionth of a turn past: the base period holds it.
    let near = rectangle(hi + 0.5e-9 * period, hi);
    let mut pcs = vec![near.clone()];
    assert_eq!(onto_seam(&cylinder, std::slice::from_ref(&uses), &mut pcs), 0);
    assert_eq!(pcs[0], near);
    // The loop runs on 0.5 past the seam, its sides meeting there: it crosses the seam.
    let across = rectangle(hi + 0.5, hi + 0.5);
    let mut pcs = vec![across.clone()];
    assert_eq!(onto_seam(&cylinder, std::slice::from_ref(&uses), &mut pcs), 0);
    assert_eq!(pcs[0], across);
    // A loop of one use has no neighbour to be put beside.
    let alone = vec![side([hi - 1.0, 0.2], [hi + past, 0.2])];
    let mut pcs = vec![alone.clone()];
    assert_eq!(onto_seam(&cylinder, &[vec![(0, true)]], &mut pcs), 0);
    assert_eq!(pcs[0], alone);
    // A loop lifted a quarter turn past the seam: its side there misses the next side by a whole
    // turn, which starts a turn back, and neither side beside it ends on the seam.
    let q = hi + 0.25 * period;
    let lifted = vec![
        side([hi - 1.0, 0.2], [q, 0.2]),
        side([q, 0.2], [q, 0.8]),
        side([lo + 0.25 * period, 0.8], [hi - 1.0, 0.8]),
        side([hi - 1.0, 0.8], [hi - 1.0, 0.2]),
    ];
    let mut pcs = vec![lifted.clone()];
    assert_eq!(onto_seam(&cylinder, std::slice::from_ref(&uses), &mut pcs), 0);
    assert_eq!(pcs[0], lifted);
    // The side before it ends on the seam, the next starts a turn back: the side runs from the
    // seam a quarter turn past it, which no rounding is, so it stays.
    let mixed = vec![
        side([hi - 1.0, 0.2], [hi, 0.2]),
        side([hi, 0.2], [q, 0.8]),
        side([lo + 0.25 * period, 0.8], [hi - 1.0, 0.8]),
        side([hi - 1.0, 0.8], [hi - 1.0, 0.2]),
    ];
    let mut pcs = vec![mixed.clone()];
    assert_eq!(onto_seam(&cylinder, std::slice::from_ref(&uses), &mut pcs), 0);
    assert_eq!(pcs[0], mixed);
    // The same with the side before it ending on the seam's other side, at lo: the two meet on
    // the seam, so the miss is nothing, not a turn, and the side stays.
    let across_seam = vec![
        side([hi - 1.0, 0.2], [lo, 0.2]),
        side([hi, 0.2], [q, 0.8]),
        side([lo + 0.25 * period, 0.8], [hi - 1.0, 0.8]),
        side([hi - 1.0, 0.8], [hi - 1.0, 0.2]),
    ];
    let mut pcs = vec![across_seam.clone()];
    assert_eq!(onto_seam(&cylinder, std::slice::from_ref(&uses), &mut pcs), 0);
    assert_eq!(pcs[0], across_seam);
    // A seam side 2.5e-9 of a turn past hi whose neighbours end at lo, the seam's other side:
    // still a rounding, put on the seam.
    let mut pcs = vec![rectangle(hi + past, lo)];
    assert_eq!(onto_seam(&cylinder, std::slice::from_ref(&uses), &mut pcs), 1);
    assert_eq!(pcs[0], rectangle(hi, lo));
}

/// A closed spline edge whose end vertex sits a few µm off the curve's seam (its start and end
/// point) projects a hair past the start: it is at the seam, and the edge runs to the curve's
/// end, not refused as crossing the seam.
#[test]
fn an_edge_to_a_vertex_a_hair_off_a_closed_splines_seam_ends_at_the_seam() {
    // A closed square of side 10 as a degree-1 spline, seam at the origin.
    let square = || BCurve::Spline {
        knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
        points: vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 0.0]],
    };
    let mid = [10.0, 5.0, 0.0];
    // 5 µm along the first side from the seam: within the 1e-3 mm tolerance of it.
    let off = [5e-6, 0.0, 0.0];
    let tol = 1e-3;
    let m = open_or_closed(square(), mid, off, true, false, tol).unwrap();
    assert!(m.with_step);
    assert!((m.interval[0] - 1.5).abs() < 1e-9 && m.interval[1] == 4.0, "{:?}", m.interval);
    // Starting there, against the curve's sense: from the seam's end round to the middle.
    let m = open_or_closed(square(), off, mid, false, false, tol).unwrap();
    assert!((m.interval[0] - 1.5).abs() < 1e-9 && m.interval[1] == 4.0, "{:?}", m.interval);
    // Farther off than the tolerance it is a vertex of the curve like any other: the edge from
    // the middle to it, the curve's way, crosses the seam, so the curve restarts at the middle
    // and the edge runs from there round to that vertex.
    let far = [5e-3, 0.0, 0.0];
    let m = open_or_closed(square(), mid, far, true, false, tol).unwrap();
    let eval = CurveEval::new(&m.curve).unwrap();
    let at = |t: f64, q: [f64; 3]| eval.point(t).unwrap().dist(v3(q)) < 1e-9;
    assert!(at(m.interval[0], mid) && at(m.interval[1], far), "{:?}", m.interval);
}

/// A closed edge (one vertex at both ends) on a closed spline whose vertex is half way round
/// the curve, not at its seam (a thread's end loop as some exporters write it): the edge is the
/// whole curve started at its vertex, so both its ends are the vertex. It was read from the
/// curve's own seam, its vertex 5 mm off both ends, and the face refused (#16930).
#[test]
fn a_closed_edge_whose_vertex_is_off_its_closed_splines_seam_starts_there() {
    let square = || BCurve::Spline {
        knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
        points: vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 0.0]],
    };
    let mid = [10.0, 5.0, 0.0];
    let m = open_or_closed(square(), mid, mid, true, true, 1e-3).unwrap();
    assert!((m.interval[1] - m.interval[0] - 4.0).abs() < 1e-12, "{:?}", m.interval);
    let eval = CurveEval::new(&m.curve).unwrap();
    for t in m.interval {
        assert!(eval.point(t).unwrap().dist(v3(mid)) < 1e-12, "{t}");
    }
    // Half way round from the vertex: the opposite side's middle, the curve's shape kept.
    assert!(eval.point(m.interval[0] + 2.0).unwrap().dist(v3([0.0, 5.0, 0.0])) < 1e-12);
    // A vertex at the seam keeps the curve as it is.
    let m = open_or_closed(square(), [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], true, true, 1e-3).unwrap();
    assert_eq!(m.interval, [0.0, 4.0]);
}

/// An edge on a very flat ellipse (radii 1000.95 and 0.31 mm, as an Autodesk export writes the
/// side of a long shallow groove) whose vertices lie 5 µm off it across its minor radius, within
/// the file's 0.01 mm: each vertex's parameter is the ellipse's point nearest it. Its angle on the
/// circle the ellipse is scaled from put each vertex 6 mm along the curve from where it is, and
/// every face on the edge was left out ("a vertex lies 5.7 mm off its curve").
#[test]
fn an_edge_on_a_flat_ellipse_takes_its_vertices_nearest_points() {
    let position = Placement { origin: [0.0; 3], axis: [0.0, 0.0, 1.0], ref_direction: [1.0, 0.0, 0.0] };
    let (a, b) = (1000.95159085647, 0.310362138249);
    let ellipse = Curve::Ellipse { position, semi_axis_1: a, semi_axis_2: b };
    let on = |t: f64| [a * det::cos(t), b * det::sin(t), 0.0];
    let off = 5e-3;
    let (t0, t1) = (PI - 0.6, PI - 0.6 + 3.6e-4);
    let (ps, pe) = ([on(t0)[0], on(t0)[1] + off, 0.0], [on(t1)[0], on(t1)[1] + off, 0.0]);
    for same_sense in [true, false] {
        let (s, e) = if same_sense { (ps, pe) } else { (pe, ps) };
        let m = map_edge(&ellipse, s, e, same_sense, false, false, 1e-2).unwrap();
        let c = CurveEval::new(&m.curve).unwrap();
        // Each vertex within its 5 µm of the curve's point at its parameter: the point at the
        // vertex's own angle is that far, and the nearest point no farther.
        for (t, v) in m.interval.into_iter().zip([ps, pe]) {
            assert!(c.point(t).unwrap().dist(v3(v)) <= off + 1e-9, "{t}: {}", c.point(t).unwrap().dist(v3(v)));
        }
        // The short arc between them, not most of a turn, and near the angles they were made at:
        // the nearest point lies within off / (the curve's speed there, about 565 mm a radian) of
        // the vertex's own angle, across a curve bent so little there.
        assert!((m.interval[1] - m.interval[0] - (t1 - t0)).abs() < 1e-6, "{:?}", m.interval);
        assert!((m.interval[0] - t0).abs() < 1e-4, "{:?}", m.interval);
    }
    // A vertex exactly on the ellipse keeps its angle on the circle, to the last digit.
    let m = map_edge(&ellipse, on(t0), on(t1), true, false, false, 1e-2).unwrap();
    let scaled = |p: [f64; 3]| det::atan2(p[1] / b, p[0] / a);
    assert_eq!(m.interval[0], scaled(on(t0)));
}

/// A closed spline whose last control point is its first to the file's uncertainty but not to the
/// last digit (an Autodesk export writes one first point at x = -24.9475247999999 and the last at
/// -24.9475248), with its edges' vertices away from its seam: the curve restarts at the vertex.
/// The restart joins the seam exactly and refused such a curve ("spline seam endpoints do not
/// coincide"), leaving out every face on it; the reader takes the ends as one point, their mean,
/// the curve moving by half the gap at most. Polynomial, rational and polyline curves alike.
#[test]
fn a_closed_spline_whose_ends_meet_within_the_tolerance_restarts_at_its_vertex() {
    let gap = 1e-13;
    let corners = |g: f64| vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0], [g, 0.0, 0.0]];
    let knots = vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0];
    let spline = BCurve::Spline { knots: knots.clone(), points: corners(gap) };
    // The same square as a rational spline, every weight 2: the same points at the same parameters.
    let rational = BCurve::RationalSpline { knots, homogeneous: corners(gap).iter().map(|p| [p[0] * 2.0, p[1] * 2.0, p[2] * 2.0, 2.0]).collect() };
    let polyline = BCurve::Polyline { points: corners(gap) };
    let (mid, far) = ([10.0, 5.0, 0.0], [0.0, 5.0, 0.0]);
    for curve in [spline, rational, polyline] {
        // A closed edge whose one vertex is half way round: the whole curve, from the vertex.
        let m = open_or_closed(curve.clone(), mid, mid, true, true, 1e-3).unwrap_or_else(|e| panic!("{curve:?}: {e}"));
        assert!((m.interval[1] - m.interval[0] - 4.0).abs() < 1e-12, "{:?}", m.interval);
        let eval = CurveEval::new(&m.curve).unwrap();
        for t in m.interval {
            assert!(eval.point(t).unwrap().dist(v3(mid)) < 1e-12, "{t}");
        }
        // The curve's shape kept: the opposite side's middle half way round, the old seam (the
        // corner) three quarters round, where it moved by half the gap.
        assert!(eval.point(m.interval[0] + 2.0).unwrap().dist(v3(far)) < 1e-12);
        assert!(eval.point(m.interval[0] + 2.5).unwrap().dist(v3([0.0, 0.0, 0.0])) <= 0.5 * gap + 1e-15);
        // An edge from the far side's middle round across the seam to the near side's: the curve
        // restarts at the far side.
        let m = open_or_closed(curve.clone(), far, mid, true, false, 1e-3).unwrap_or_else(|e| panic!("{curve:?}: {e}"));
        let eval = CurveEval::new(&m.curve).unwrap();
        assert!(eval.point(m.interval[0]).unwrap().dist(v3(far)) < 1e-12 && eval.point(m.interval[1]).unwrap().dist(v3(mid)) < 1e-12);
        assert!((m.interval[1] - m.interval[0] - 2.0).abs() < 1e-12, "{:?}", m.interval);
    }
}

/// A spline surface whose first and last control columns lie within the tolerance of each other
/// is made closed (both become their mean, the surface moving by half the gap at most), so it is
/// periodic; one closed exactly, one whose ends are farther apart, or one with a weight that
/// differs at its ends is left as it is.
#[test]
fn a_spline_surface_whose_ends_meet_within_the_tolerance_is_closed() {
    // A square tube of side 10 and height 5: degree 1 round it (u) and along it (v).
    let tube = |gap: f64| BSurface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [gap, 0.0]].iter().map(|&[x, y]| vec![[x, y, 0.0], [x, y, 5.0]]).collect(),
    };
    let tol = 1e-3;
    let periodic = |s: &BSurface| SurfaceEval::new(s).unwrap().domain().period;
    assert_eq!(periodic(&tube(1e-5)), [None, None]);
    let closed = closed_within(&tube(1e-5), tol).expect("closed within the tolerance");
    assert_eq!(periodic(&closed), [Some(4.0), None]);
    let BSurface::Spline { points, .. } = &closed else { panic!("a spline") };
    assert_eq!(points[0], points[4]);
    assert!((points[0][0][0] - 5e-6).abs() < 1e-15, "the mean of the two columns");
    assert!(closed_within(&tube(0.0), tol).is_none(), "already closed");
    assert!(closed_within(&tube(1e-2), tol).is_none(), "farther apart than the tolerance");
    let BSurface::Spline { u_knots, v_knots, points } = tube(1e-5) else { panic!("a spline") };
    let mut homogeneous: Vec<Vec<[f64; 4]>> = points.iter().map(|r| r.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect()).collect();
    homogeneous[4] = homogeneous[4].iter().map(|h| [h[0] * 2.0, h[1] * 2.0, h[2] * 2.0, 2.0]).collect();
    assert!(closed_within(&BSurface::RationalSpline { u_knots, v_knots, homogeneous }, tol).is_none(), "weights differ at the ends");
}

/// A ring meets itself along both parameters, and its ends within the tolerance are made one along
/// both (#38635): along one only where the other's are farther apart than the tolerance or already
/// one, and along neither where the two together would move it farther than the tolerance.
#[test]
fn a_spline_ring_whose_ends_meet_within_the_tolerance_is_closed_along_both() {
    // A square tube of side 4 round the square of side 20 it is swept along, degree 1 both ways,
    // its last row moved by `u` along x and its last column by `v` along z.
    let ring = |u: f64, v: f64| {
        let square = [[1.0, 1.0], [-1.0, 1.0], [-1.0, -1.0], [1.0, -1.0], [1.0, 1.0]];
        let row = |i: usize, [x, y]: [f64; 2]| {
            let at = |(j, [r, z]): (usize, [f64; 2])| {
                [(10.0 + 2.0 * r) * x + if i == 4 { u } else { 0.0 }, (10.0 + 2.0 * r) * y, 2.0 * z + if j == 4 { v } else { 0.0 }]
            };
            square.into_iter().enumerate().map(at).collect()
        };
        let knots = vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0];
        BSurface::Spline { u_knots: knots.clone(), v_knots: knots, points: square.into_iter().enumerate().map(|(i, p)| row(i, p)).collect() }
    };
    let tol = 1e-3;
    let periodic = |s: &BSurface| SurfaceEval::new(s).unwrap().domain().period;
    assert_eq!(periodic(&ring(1e-5, 1e-5)), [None, None]);
    let closed = closed_within(&ring(1e-5, 1e-5), tol).expect("closed along both");
    assert_eq!(periodic(&closed), [Some(4.0), Some(4.0)]);
    let (BSurface::Spline { points: old, .. }, BSurface::Spline { points: new, .. }) = (&ring(1e-5, 1e-5), &closed) else { panic!("splines") };
    for (p, q) in old.iter().flatten().zip(new.iter().flatten()) {
        assert!(v3(*p).dist(v3(*q)) <= 1e-5 + 1e-15, "{p:?} moved to {q:?}");
    }
    assert_eq!(periodic(&closed_within(&ring(1e-5, 1e-2), tol).expect("closed along u")), [Some(4.0), None]);
    assert_eq!(periodic(&closed_within(&ring(0.0, 1e-5), tol).expect("closed along v")), [Some(4.0), Some(4.0)]);
    assert!(closed_within(&ring(0.0, 0.0), tol).is_none(), "already closed");
    // A billionth of its size apart the evaluator takes them as one, the kernel's trims do not.
    let near = ring(1e-8, 1e-8);
    assert_eq!(periodic(&near), [Some(4.0), Some(4.0)]);
    let BSurface::Spline { points, .. } = closed_within(&near, tol).expect("ends made one") else { panic!("a spline") };
    assert_eq!(points.first(), points.last());
    assert!(points.iter().all(|row| row.first() == row.last()));
    // Half of each gap: 0.6 of the tolerance for one, 1.2 for the two.
    assert!(closed_within(&ring(1.2e-3, 1.2e-3), 1e-3).is_none(), "farther than the tolerance");
}

/// A fan narrowing to a point at v = 1, degree 2 along u and 1 along v, whose last control
/// column is the apex `(0, 0, 10)` with the k-th of its three points moved by `off[k]` along x.
fn fan(off: [f64; 3]) -> BSurface {
    let base = [[-5.0, 0.0, 0.0], [0.0, -5.0, 0.0], [5.0, 0.0, 0.0]];
    BSurface::Spline {
        u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: base.iter().zip(off).map(|(&p, o)| vec![p, [o, 0.0, 10.0]]).collect(),
    }
}

/// A spline side whose control points all lie within the tolerance of their centroid, but are not
/// one point, is made an exact pole: its points become their centroid, and the surface moves by
/// at most the farthest any of them moved. A side already one point (or one to rounding), one
/// spread wider than the tolerance, one on knots not clamped at that end, and a surface no wider than ten tolerances
/// anywhere are left as they are. A rational side keeps its weights.
#[test]
fn a_spline_side_that_closes_to_a_point_within_the_tolerance_is_made_an_exact_pole() {
    let tol = 1e-3;
    let off = [2e-4, -1e-4, 5e-5];
    let near = fan(off);
    let (pole, sides) = poles_within(&near, tol, &[]).expect("a side within the tolerance of a point");
    assert_eq!(sides, 1);
    let (BSurface::Spline { points, .. }, BSurface::Spline { points: was, .. }) = (&pole, &near) else { panic!("splines") };
    let apex = [(off[0] + off[1] + off[2]) / 3.0, 0.0, 10.0];
    assert!(points.iter().all(|row| row[1] == apex), "{points:?}");
    assert!(points.iter().zip(was).all(|(row, was)| row[0] == was[0]), "the other side stays");
    // The farthest control point moved by |2e-4 - 5e-5| = 1.5e-4: the surface by no more.
    let farthest = off.iter().map(|o| (o - apex[0]).abs()).fold(0.0, f64::max);
    let (before, after) = (SurfaceEval::new(&near).unwrap(), SurfaceEval::new(&pole).unwrap());
    let mut moved = 0.0_f64;
    for i in 0..=20 {
        for j in 0..=20 {
            let uv = [f64::from(i) / 20.0, f64::from(j) / 20.0];
            moved = moved.max(before.point(uv).unwrap().dist(after.point(uv).unwrap()));
        }
    }
    assert!(moved <= farthest * (1.0 + 1e-12), "moved {moved}, farthest control point {farthest}");
    // One point to the rounding of the surface's evaluation (its control points are one exactly).
    let top: Vec<_> = (0..=20).map(|i| after.point([f64::from(i) / 20.0, 1.0]).unwrap()).collect();
    assert!(top.iter().all(|p| p.dist(Vec3::new(apex[0], apex[1], apex[2])) < 1e-12), "the side is one point: {top:?}");
    // With the face's vertex at the apex, the pole is the vertex, not the centroid: the side's
    // farthest point (2e-4 off it) is within the tolerance. A vertex farther from the side than
    // the tolerance does not move it there.
    let vertex = Vec3::new(0.0, 0.0, 10.0);
    let (at_vertex, _) = poles_within(&near, tol, &[Vec3::new(5.0, 0.0, 0.0), vertex]).expect("a pole at the vertex");
    let BSurface::Spline { points, .. } = &at_vertex else { panic!("a spline") };
    assert!(points.iter().all(|row| row[1] == [0.0, 0.0, 10.0]), "{points:?}");
    let (off_vertex, _) = poles_within(&near, tol, &[Vec3::new(0.0, 0.0, 10.01)]).expect("a pole at the centroid");
    let BSurface::Spline { points, .. } = &off_vertex else { panic!("a spline") };
    assert!(points.iter().all(|row| row[1] == apex), "{points:?}");

    assert!(poles_within(&fan([0.0; 3]), tol, &[]).is_none(), "already a pole");
    // One ulp apart (as a rational sphere's pole row reads back from a file): a pole already.
    let BSurface::Spline { u_knots, v_knots, mut points } = fan([0.0; 3]) else { panic!("a spline") };
    points[1][1][2] = f64::from_bits(10.0_f64.to_bits() + 1);
    assert!(poles_within(&BSurface::Spline { u_knots, v_knots, points }, tol, &[]).is_none(), "one to rounding");
    assert!(poles_within(&fan([2e-3, 0.0, 0.0]), tol, &[]).is_none(), "farther from a point than the tolerance");
    let BSurface::Spline { u_knots, points, .. } = fan(off) else { panic!("a spline") };
    let unclamped = BSurface::Spline { u_knots, v_knots: vec![0.0, 0.0, 1.0, 2.0], points };
    assert!(poles_within(&unclamped, tol, &[]).is_none(), "the last column is not the surface's side");
    let sliver = BSurface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![vec![[0.0, 0.0, 0.0], [0.0, 0.0, 10.0]], vec![[5e-3, 0.0, 0.0], [5e-4, 0.0, 10.0]]],
    };
    assert!(poles_within(&sliver, tol, &[]).is_none(), "a sliver is thin, not collapsed");

    let BSurface::Spline { u_knots, v_knots, points } = fan(off) else { panic!("a spline") };
    let weights = [1.0, 0.5, 2.0];
    let homogeneous = points.iter().zip(weights).map(|(row, w)| row.iter().map(|p| [p[0] * w, p[1] * w, p[2] * w, w]).collect()).collect();
    let (rational, _) = poles_within(&BSurface::RationalSpline { u_knots, v_knots, homogeneous }, tol, &[]).expect("a rational side");
    let BSurface::RationalSpline { homogeneous, .. } = rational else { panic!("rational") };
    for (row, w) in homogeneous.iter().zip(weights) {
        assert_eq!(row[1][3], w, "the weight stays");
        assert!((row[1][0] / w - apex[0]).abs() < 1e-18 && row[1][2] / w == 10.0, "{row:?}");
    }
}

/// A tetrahedron A B C D whose face A B D (on y = 0) is a degree 1 spline whose side at v = 1
/// should be the vertex D, but whose control point over A lies 2e-4 mm off it, in a file of
/// uncertainty 1e-3 mm. That side is made an exact pole when the face is read (noted), so the
/// kernel's check takes the solid: no boundary is only close to singular (its surface test 5,
/// "Bad Surf Pole Approximation", which every operation on the body ran into).
#[test]
fn a_spline_face_whose_side_closes_to_its_vertex_within_the_tolerance_reads_with_an_exact_pole() {
    let (a, bp, c, d) = ([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 10.0]);
    let mut w = W::default();
    let (va, vb, vc, vd) = (w.vertex(a), w.vertex(bp), w.vertex(c), w.vertex(d));
    let edge = |w: &mut W, (vp, p): (u64, V), (vq, q): (u64, V)| w.line_edge((vp, p), (vq, q), true, len3(sub3(q, p)));
    let ab = edge(&mut w, (va, a), (vb, bp));
    let ac = edge(&mut w, (va, a), (vc, c));
    let ad = edge(&mut w, (va, a), (vd, d));
    let bc = edge(&mut w, (vb, bp), (vc, c));
    let bd = edge(&mut w, (vb, bp), (vd, d));
    let cd = edge(&mut w, (vc, c), (vd, d));
    let face = |w: &mut W, uses: &[(u64, bool)], surface: u64| {
        let oes: Vec<u64> = uses.iter().map(|&(e, o)| w.oe(e, o)).collect();
        let bound = w.bound(&oes, true, true);
        w.face(&[bound], surface, true)
    };
    let z0 = w.plane(a, [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
    let x0 = w.plane(a, [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let r3 = 1.0 / 3.0_f64.sqrt();
    let slope = w.plane(bp, [r3, r3, r3], [-std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2, 0.0]);
    let (p00, p01, p10, p11) = (w.pt(a), w.pt([2e-4, 0.0, 10.0]), w.pt(bp), w.pt(d));
    let spline = w.add(format!(
        "B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#{p00},#{p01}),(#{p10},#{p11})),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.)"
    ));
    let faces = [
        face(&mut w, &[(ac, true), (bc, false), (ab, false)], z0),
        face(&mut w, &[(ad, true), (cd, false), (ac, false)], x0),
        face(&mut w, &[(bc, true), (cd, true), (bd, false)], slope),
        face(&mut w, &[(ab, true), (bd, true), (ad, false)], spline),
    ];
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
    let s = one_solid(&w.file_with_uncertainty(&[solid], 1e-3));
    assert!(s.notes.iter().any(|n| n.contains("1 sides of spline surfaces that close to a point")), "{:?}", s.notes);
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
    let check = body.check(solidcore_ops::CheckLevel::All).unwrap();
    assert!(!check.text.contains("Pole Approximation"), "{check}");
    assert!(check.is_valid(), "{check}");
    let volume = body.mass_properties(1e-6).unwrap().volume;
    assert!((volume - 1000.0 / 6.0).abs() < 1e-3, "{volume}");
}

/// A kernel making the missing pcurves on the strip of
/// [`a_strip_whose_end_is_one_vertex_within_its_tolerance_reads`] (u = x / 10, v = y / 0.03): each
/// the straight line in (u, v) between its edge's ends, as the strip's sides and end are.
struct Strip;

impl Trims for Strip {
    fn trims(&self, face: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
        let at = |p: Vec3| [p.x / 10.0, p.y / 0.03];
        let mut out = Vec::new();
        for l in &face.loops {
            let mut pcs = Vec::new();
            for u in l {
                if let Some(pc) = &u.pcurve {
                    pcs.push(pc.clone());
                    continue;
                }
                let e = face.edges.get(u.edge as usize).ok_or("edge")?;
                let eval = CurveEval::new(e.nurbs.unwrap_or(e.curve)).map_err(|m| m.to_string())?;
                let [t0, t1] = e.interval;
                let (a, b) = (eval.point(t0).ok_or("start")?, eval.point(t1).ok_or("end")?);
                pcs.push(Curve2::Spline { knots: vec![t0, t0, t1, t1], points: vec![at(a), at(b)] });
            }
            out.push(pcs);
        }
        Ok(out)
    }
}

/// A strip 10 mm long and 0.03 mm wide (a spline, u along x, v across it, quadratic in v) whose
/// far end an exporter closed with one vertex halfway across, not an edge, as face #563729 of the
/// Pro Shop file: its two long sides end 0.015 mm from that vertex, which the file's 0.01 mm
/// uncertainty does not cover, so the vertex's tolerance is raised to cover it, and the loop
/// jumps across v there. The run across the strip's end lies within that tolerance of the vertex
/// (certified on the iso-line's piece), so the loop runs along it, as at a pole: one face, three
/// edges, the record's checks pass. With its far end bowed 5 mm up between its sides (2.5 mm at
/// the middle), the same jump's run leaves the vertex's tolerance and is refused as before.
#[test]
fn a_strip_whose_end_is_one_vertex_within_its_tolerance_reads() {
    for (bow, reads) in [(0.0, true), (5.0, false)] {
        let mut w = W::default();
        let (a0, b0, end) = ([0.0, 0.0, 0.0], [0.0, 0.03, 0.0], [10.0, 0.015, 0.0]);
        let (va, vb, vend) = (w.vertex(a0), w.vertex(b0), w.vertex(end));
        // The long sides' lines end at (10, 0) and (10, 0.03), 0.015 from their vertex.
        let side = |w: &mut W, (v, p): (u64, V)| {
            let (o, d) = (w.pt(p), w.dir([1.0, 0.0, 0.0]));
            let vector = w.add(format!("VECTOR('',#{d},1.)"));
            let line = w.add(format!("LINE('',#{o},#{vector})"));
            w.add(format!("EDGE_CURVE('',#{v},#{vend},#{line},.T.)"))
        };
        let (sa, sb) = (side(&mut w, (va, a0)), side(&mut w, (vb, b0)));
        let across = w.line_edge((va, a0), (vb, b0), true, 0.03);
        let net: Vec<String> = [0.0, 10.0]
            .iter()
            .map(|&x| {
                let row: Vec<String> = [[0.0, 0.0], [0.015, if x > 0.0 { bow } else { 0.0 }], [0.03, 0.0]]
                    .iter()
                    .map(|&[y, z]| format!("#{}", w.pt([x, y, z])))
                    .collect();
                format!("({})", row.join(","))
            })
            .collect();
        let surface = w.add(format!(
            "B_SPLINE_SURFACE_WITH_KNOTS('',1,2,({}),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(3,3),(0.,1.),(0.,1.),.UNSPECIFIED.)",
            net.join(",")
        ));
        let uses = [w.oe(sb, true), w.oe(sa, false), w.oe(across, true)];
        let bound = w.bound(&uses, true, true);
        let face = w.face(&[bound], surface, false);
        let open = w.add(format!("OPEN_SHELL('',(#{face}))"));
        let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('strip',(#{open}))"));
        let ex = w.file_with_uncertainty(&[model], 0.01);
        let r = read_solids_with(&ex, &Strip);
        if reads {
            assert!(r.failures.is_empty(), "{:?}", r.failures);
            let s = &r.solids[0];
            solidcore_ops::record_check::validate(&s.brep).unwrap();
            solidcore_ops::record_check::agreement(&s.brep).unwrap();
            assert!(s.sheet);
            assert_eq!(counts(&s.brep), [1, 1, 1, 3, 3]);
        } else {
            assert!(r.solids.is_empty());
            let why = &r.failures.first().expect("a refusal").message;
            assert!(why.contains("neither closes nor collapses to a point"), "{why}");
        }
    }
}

/// The range a closed profile is built over for a face whose loops are walked: a loop round the
/// whole profile (a band round an extruded ellipse, its samples an eighth of a turn apart) takes
/// the whole turn from its first point; one along part of it the part it sweeps, however coarse
/// its samples.
#[test]
fn a_loop_round_a_closed_profile_takes_the_whole_turn() {
    let eighths: Vec<f64> = (0..=8).map(|k| f64::from(k) * TAU / 8.0).collect();
    match swept::span_for_tests(&eighths, &[], std::slice::from_ref(&eighths)) {
        swept::SpanForTests::Turn(start) => assert!(start.abs() < 1e-12, "{start}"),
        other => panic!("{other:?}"),
    }
    // Half a turn and back at another height (a half band): the half it sweeps.
    let half: Vec<f64> = (0..=4).map(|k| f64::from(k) * TAU / 8.0).chain((0..=4).rev().map(|k| f64::from(k) * TAU / 8.0)).collect();
    match swept::span_for_tests(&half, &[], std::slice::from_ref(&half)) {
        // From where the gap it leaves ends, a whole number of turns on.
        swept::SpanForTests::Open(inner) => {
            assert!(inner.0.rem_euclid(TAU) < 1e-12 && (inner.1 - inner.0 - 0.5 * TAU).abs() < 1e-12, "{inner:?}");
        }
        other => panic!("{other:?}"),
    }
}

/// Only end control lines that are the surface's ends are made one: on knots not clamped at its
/// ends the first and last control columns are not the surface's edges, and the surface stays
/// as it is however close they are.
#[test]
fn a_spline_surface_on_unclamped_knots_is_not_closed() {
    let points: Vec<Vec<V>> =
        [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [1e-5, 0.0]].iter().map(|&[x, y]| vec![[x, y, 0.0], [x, y, 5.0]]).collect();
    let unclamped = BSurface::Spline { u_knots: vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0], v_knots: vec![0.0, 0.0, 1.0, 1.0], points };
    assert!(closed_within(&unclamped, 1e-3).is_none());
}

/// solidcraft#32924 moved STEP import's spline-surface conversion into `solidcore_nurbs::net`
/// unchanged, for `surface.from_net` to share. A rational surface on uniform (unclamped) u knots,
/// read from a file, is still the record its closed form gives, bit for bit: the weighted products
/// `[x·w, y·w, z·w, w]`, and the quadratic clamped to its domain [2, 4] by inserting each end
/// once, which halves its first and last control legs (ratios 1/2 and 0, so every value is exact)
/// and keeps the inner points.
#[test]
fn a_rational_spline_surface_on_uniform_knots_imports_as_its_exact_clamped_record() {
    let p = [[0.0, 0.0, 0.0], [10.0, 0.0, 4.0], [20.0, 0.0, 4.0], [30.0, 0.0, 0.0]];
    let w = [1.0, 2.0, 4.0, 1.0];
    let mut data = String::new();
    let (mut rows, mut weights) = (Vec::new(), Vec::new());
    for (i, q) in p.iter().enumerate() {
        let ids: Vec<String> = (0..2)
            .map(|j| {
                let id = 20 + 2 * i + j;
                write!(data, "#{id}=CARTESIAN_POINT('',({},{},{}));", real(q[0]), real(10.0 * j as f64), real(q[2])).unwrap();
                format!("#{id}")
            })
            .collect();
        rows.push(format!("({})", ids.join(",")));
        weights.push(format!("({},{})", real(w[i]), real(w[i])));
    }
    writeln!(
        data,
        "#10=(BOUNDED_SURFACE()B_SPLINE_SURFACE(2,1,({}),.UNSPECIFIED.,.F.,.F.,.F.)B_SPLINE_SURFACE_WITH_KNOTS((1,1,1,1,1,1,1),(2,2),(0.,1.,2.,3.,4.,5.,6.),(0.,1.),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({}))REPRESENTATION_ITEM('')SURFACE());",
        rows.join(","),
        weights.join(",")
    )
    .unwrap();
    let exch = parse(&data);
    let s = crate::read::Reader::new(&exch, crate::read::Units::default()).surface(10).unwrap();
    let crate::geom::Surface::BSpline(b) = &*s else { panic!("a B-spline surface") };
    let BSurface::RationalSpline { u_knots, v_knots, homogeneous } = map_bspline_surface(b).unwrap() else { panic!("a rational record") };
    let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    assert_eq!(bits(&u_knots), bits(&[2.0, 2.0, 2.0, 3.0, 4.0, 4.0, 4.0]));
    assert_eq!(bits(&v_knots), bits(&[0.0, 0.0, 1.0, 1.0]));
    let h = |i: usize, j: usize| [p[i][0] * w[i], 10.0 * j as f64 * w[i], p[i][2] * w[i], w[i]];
    let mid = |a: [f64; 4], b: [f64; 4]| [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1]), 0.5 * (a[2] + b[2]), 0.5 * (a[3] + b[3])];
    assert_eq!(homogeneous.len(), 4);
    for j in 0..2 {
        let want = [mid(h(0, j), h(1, j)), h(1, j), h(2, j), mid(h(2, j), h(3, j))];
        for (i, (row, want)) in homogeneous.iter().zip(&want).enumerate() {
            assert_eq!(row.get(j).map(|c| bits(c)), Some(bits(want)), "({i}, {j})");
        }
    }
}

/// A cubic along x whose third control point steps back `back` mm against the polygon's way
/// (and a little off it, `off` along y), its ends at x = 0 and 10.
fn wiggle(back: f64, off: f64) -> BCurve {
    BCurve::Spline {
        knots: vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
        points: vec![[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0 - back, off, 0.0], [7.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
    }
}

/// A control polygon whose step turns back on the one before it by no more than the tolerance
/// has that step's inner point moved onto its neighbour: the curve moves by at most the step, its
/// ends stay, and the polygon no longer turns back. A step back longer than the tolerance, a
/// polygon that does not turn back, and a step that turns less than the check's 170 degrees are
/// left as they are. A rational point keeps its weight.
#[test]
fn a_control_polygon_that_turns_back_within_the_tolerance_is_unfolded() {
    let tol = 1e-3;
    let near = wiggle(5e-4, 0.0);
    let (unfolded, moved) = unfolded_curve(&near, tol).expect("a step back within the tolerance");
    assert_eq!(moved, 1);
    let BCurve::Spline { points, .. } = &unfolded else { panic!("a spline") };
    assert_eq!(points[2], [4.0, 0.0, 0.0], "onto its neighbour");
    assert_eq!((points[0], points[4]), ([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]), "the ends stay");
    let (before, after) = (CurveEval::new(&near).unwrap(), CurveEval::new(&unfolded).unwrap());
    let moved_by = (0..=200).map(|k| f64::from(k) / 200.0).map(|t| before.point(t).unwrap().dist(after.point(t).unwrap())).fold(0.0, f64::max);
    assert!(moved_by <= 5e-4 * (1.0 + 1e-12), "moved {moved_by}");
    assert!(unfolded_curve(&unfolded, tol).is_none(), "nothing left to unfold");

    assert!(unfolded_curve(&wiggle(2e-3, 0.0), tol).is_none(), "farther back than the tolerance");
    assert!(unfolded_curve(&wiggle(-5e-4, 0.0), tol).is_none(), "no step back");
    // 5e-4 back and 2e-4 aside turns about 158 degrees: under the check's 170.
    assert!(unfolded_curve(&wiggle(5e-4, 2e-4), tol).is_none(), "turns less than 170 degrees");

    let BCurve::Spline { knots, points } = wiggle(5e-4, 0.0) else { panic!("a spline") };
    let w = [1.0, 0.5, 2.0, 1.0, 1.0];
    let homogeneous = points.iter().zip(w).map(|(p, w)| [p[0] * w, p[1] * w, p[2] * w, w]).collect();
    let (rational, _) = unfolded_curve(&BCurve::RationalSpline { knots, homogeneous }, tol).expect("a rational step back");
    let BCurve::RationalSpline { homogeneous, .. } = rational else { panic!("rational") };
    assert_eq!(homogeneous[2], [8.0, 0.0, 0.0, 2.0], "onto its neighbour, keeping its weight");
}

/// A spline surface's control rows and columns are unfolded as a curve's polygon is: a row that
/// steps back within the tolerance has that point moved onto its neighbour, the surface moving
/// by at most the step.
#[test]
fn a_control_net_that_turns_back_within_the_tolerance_is_unfolded() {
    let tol = 1e-3;
    let row = |y: f64, back: f64| vec![[0.0, y, 0.0], [4.0, y, 0.0], [4.0 - back, y, 0.0], [7.0, y, 0.0], [10.0, y, 0.0]];
    let net = BSurface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
        points: vec![row(0.0, 0.0), row(5.0, 5e-4)],
    };
    let (unfolded, moved) = unfolded_surface(&net, tol).expect("a row that steps back");
    assert_eq!(moved, 1);
    let BSurface::Spline { points, .. } = &unfolded else { panic!("a spline") };
    assert_eq!(points[1][2], [4.0, 5.0, 0.0]);
    assert_eq!(points[0], row(0.0, 0.0), "the other row stays");
    let (before, after) = (SurfaceEval::new(&net).unwrap(), SurfaceEval::new(&unfolded).unwrap());
    let mut moved_by = 0.0_f64;
    for i in 0..=10 {
        for j in 0..=100 {
            let uv = [f64::from(i) / 10.0, f64::from(j) / 100.0];
            moved_by = moved_by.max(before.point(uv).unwrap().dist(after.point(uv).unwrap()));
        }
    }
    assert!(moved_by <= 5e-4 * (1.0 + 1e-12), "moved {moved_by}");
    assert!(unfolded_surface(&unfolded, tol).is_none());
}

/// A polygon whose run back reaches its last point keeps that end: the run's points from the
/// end of the last step forward are moved onto it, each within the tolerance of where it was,
/// and nothing that turns back is left. Moved one point at a time, the run left a step back of
/// 0.8 µm behind (review of the first version).
#[test]
fn a_run_back_to_a_polygons_last_point_is_moved_onto_it() {
    let tol = 1e-3;
    let points = vec![[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [3.9996, 0.0, 0.0], [3.9992, 0.0, 0.0]];
    let curve = BCurve::Spline { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], points: points.clone() };
    let (unfolded, moved) = unfolded_curve(&curve, tol).expect("a run back to the end");
    let BCurve::Spline { points: now, .. } = &unfolded else { panic!("a spline") };
    assert_eq!(now, &vec![[0.0, 0.0, 0.0], [3.9992, 0.0, 0.0], [3.9992, 0.0, 0.0], [3.9992, 0.0, 0.0]]);
    assert_eq!(moved, 2);
    assert!(now.iter().zip(&points).all(|(a, b)| (a[0] - b[0]).abs() <= tol), "{now:?}");
    assert!(unfolded_curve(&unfolded, tol).is_none(), "nothing left that turns back");
    // A run back farther than the tolerance from where its points were is left as it is.
    let far = BCurve::Spline {
        knots: vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0],
        points: vec![[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [3.9994, 0.0, 0.0], [3.9988, 0.0, 0.0], [3.9985, 0.0, 0.0]],
    };
    let BCurve::Spline { points: far_points, .. } = &far else { panic!("a spline") };
    if let Some((c, _)) = unfolded_curve(&far, tol) {
        let BCurve::Spline { points: now, .. } = &c else { panic!("a spline") };
        assert!(now.iter().zip(far_points).all(|(a, b)| (a[0] - b[0]).abs() <= tol), "{now:?}");
    }
}

/// A control point a row and its column both move stays within the tolerance of where the file
/// put it: every move is bounded against the original net. The rows' pass moves the centre point
/// to 3.9994 and the columns' pass would carry it on to 3.9988, 1.2 µm from 4.0 (review of the
/// first version).
#[test]
fn a_control_point_moved_by_its_row_and_its_column_stays_within_the_tolerance() {
    let tol = 1e-3;
    let points = vec![
        vec![[0.0, -1.0, 0.0], [3.9988, 0.0, 0.0], [5.0, -1.0, 0.0]],
        vec![[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [3.9994, 0.0, 0.0]],
        vec![[0.0, 1.0, 0.0], [3.9989, 0.0, 0.0], [5.0, 1.0, 0.0]],
    ];
    let bezier = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let net = BSurface::Spline { u_knots: bezier.clone(), v_knots: bezier, points: points.clone() };
    let (unfolded, _) = unfolded_surface(&net, tol).expect("a row that steps back to its end");
    let BSurface::Spline { points: now, .. } = &unfolded else { panic!("a spline") };
    for (row, was) in now.iter().zip(&points) {
        for (p, q) in row.iter().zip(was) {
            let d = (det::powi(p[0] - q[0], 2) + det::powi(p[1] - q[1], 2) + det::powi(p[2] - q[2], 2)).sqrt();
            assert!(d <= tol, "a point moved {d}: {now:?}");
        }
    }
}

/// A cubic from x = 0 to 10 whose first control step runs `run` back along -x (and `aside` along
/// +y) before the polygon goes forward to x = 4, 7 and 10.
fn run_out(run: f64, aside: f64, second: f64) -> BCurve {
    BCurve::Spline {
        knots: vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
        points: vec![[0.0, 0.0, 0.0], [-run, aside, 0.0], [second, 0.0, 0.0], [7.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
    }
}

/// A polygon that runs out of its first point the wrong way, by no more than the tolerance, and
/// that the next step turns back on past the first point keeps its first point and has the run
/// turned the way it goes: the point mirrored through the first point. The curve keeps its speed
/// at its start, now pointing the way the curve goes, moves by at most twice the run, and nothing
/// that turns back is left. A run whose mirror image lies farther than the tolerance from it, a
/// step back that does not carry the polygon past its first point by more than the run, and a
/// polygon that does not turn back are left as they are. A rational point keeps its weight.
#[test]
fn a_run_out_of_a_polygons_first_point_that_the_next_step_turns_back_past_is_turned_the_way_it_goes() {
    let tol = 1e-3;
    let near = run_out(2e-4, 1e-9, 4.0);
    let (unfolded, moved) = unfolded_curve(&near, tol).expect("a run out within the tolerance");
    assert_eq!(moved, 1);
    let BCurve::Spline { points, .. } = &unfolded else { panic!("a spline") };
    assert_eq!(points[1], [2e-4, -1e-9, 0.0], "its mirror image through the first point");
    assert_eq!((points[0], points[4]), ([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]), "the ends stay");
    let (before, after) = (CurveEval::new(&near).unwrap(), CurveEval::new(&unfolded).unwrap());
    let moved_by = (0..=200).map(|k| f64::from(k) / 200.0).map(|t| before.point(t).unwrap().dist(after.point(t).unwrap())).fold(0.0, f64::max);
    assert!(moved_by <= 4e-4 * (1.0 + 1e-9), "moved {moved_by}");
    let ((_, d0), (_, d1)) = (before.derivs(0.0).unwrap(), after.derivs(0.0).unwrap());
    let origin = Vec3::new(0.0, 0.0, 0.0);
    assert!((d0.dist(origin) - d1.dist(origin)).abs() <= 1e-12 * d0.dist(origin), "the same speed at the start");
    assert!(d0.x < 0.0 && d1.x > 0.0, "now leaving the way the curve goes: {d0:?} {d1:?}");
    assert!(unfolded_curve(&unfolded, tol).is_none(), "nothing left that turns back");

    assert!(unfolded_curve(&run_out(6e-4, 0.0, 4.0), tol).is_none(), "its mirror image farther than the tolerance");
    // 2e-4 out, then back to 1e-4 past the first point: no farther than the run.
    assert!(unfolded_curve(&run_out(2e-4, 0.0, 1e-4), tol).is_none(), "not carried past the first point by more than the run");
    assert!(unfolded_curve(&run_out(-2e-4, 0.0, 4.0), tol).is_none(), "no step back");

    let BCurve::Spline { knots, points } = run_out(2e-4, 0.0, 4.0) else { panic!("a spline") };
    let w = [1.0, 0.5, 2.0, 1.0, 1.0];
    let homogeneous = points.iter().zip(w).map(|(p, w)| [p[0] * w, p[1] * w, p[2] * w, w]).collect();
    let (rational, _) = unfolded_curve(&BCurve::RationalSpline { knots, homogeneous }, tol).expect("a rational run out");
    let BCurve::RationalSpline { homogeneous, .. } = rational else { panic!("rational") };
    assert_eq!(homogeneous[1], [1e-4, 0.0, 0.0, 0.5], "mirrored, keeping its weight");
}

/// A 10 × 20 × 30 mm block, in a file of uncertainty 0.01 mm, whose edge from (0, 0, 30) to
/// (0, 20, 30) is a cubic spline that first runs 1 um the wrong way (and 1e-9 mm down) before
/// going on to its end, all inside its first Bezier piece: it leaves its start vertex, turns back
/// within a micron and passes the vertex again. Its pcurves on its two plane faces are its
/// control polygon's images, so they turn back too, and the kernel's curve check failed the edge
/// curve and both pcurves on a radius of curvature of 1e-16 (BSplineCurve tests 13 and 14,
/// "Extremely small radius of curvature") and a speed of 1e-5 at the turn (tests 11 and 12).
/// Read, the run out is turned the way the edge goes, and every curve passes.
#[test]
fn a_spline_edge_that_runs_out_of_its_start_vertex_the_wrong_way_reads_without_a_turn_back() {
    use solidcore::curve::curve::CurveKind;
    use solidcore::geom::assert_array::{AssertArray, ObjectKey};
    use solidcore::topology::edgeuse::p1 as eu1;
    let mut w = W::default();
    let faces = box_faces(&mut w, [0.0; 3], [10.0, 20.0, 30.0], BoxStyle::default(), &mut |_, _| Vec::new());
    // The first edge box_faces writes is that from corner 4 to corner 6, on its first LINE.
    let (a, z) = ([0.0, 0.0, 30.0], [0.0, 20.0, 30.0]);
    let line = w.s.lines().find(|l| l.contains("=LINE(")).map(str::to_string).unwrap();
    let id = line.split_once('=').unwrap().0.to_string();
    // Two Bezier pieces along the edge: the first, 1e-4 of the parameter, holds the run out and
    // the turn back.
    let polygon = [a, [0.0, -1e-3, 30.0 - 1e-9], [0.0, 2e-3, 30.0], [0.0, 4e-3, 30.0], [0.0, 8.0, 30.0], [0.0, 14.0, 30.0], z];
    let ids: Vec<u64> = polygon.iter().map(|&p| w.pt(p)).collect();
    let spline = format!("{id}=B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,(4,3,4),(0.,1.E-4,1.),.UNSPECIFIED.);", list(&ids));
    w.s = w.s.replace(&line, &spline);
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('block',#{shell})"));
    let read = read_solids(&w.file_with_uncertainty(&[solid], 1e-2));
    assert!(read.failures.is_empty(), "{:?}", read.failures);
    let s = &read.solids[0];
    assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8]);
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
    // The kernel's check of each spline: the edge curves, and the pcurves on their faces' surfaces.
    let k = solidcore::kernel::Kernel::default();
    let mut failed = Vec::new();
    {
        let b = body.kernel();
        let mut check = |c: &solidcore::curve::curve::Curve, on: Option<&solidcore::surface::surface::Surface>| {
            let CurveKind::BSpline(x) = c.kind() else { return };
            let mut list = AssertArray::new();
            x.assert_valid_on(&k, Some(&mut list), false, ObjectKey(1), on).unwrap();
            failed.extend(list.reports().iter().filter(|r| !r.ok).map(|r| r.format_log_message()));
        };
        for (_, e) in b.edges().iter() {
            check(e.curve.as_ref().unwrap(), None);
        }
        for (eu, _) in b.edgeuses().iter() {
            let (Some(trim), _) = eu1::uv_trim_curve(&b, eu).unwrap() else { continue };
            let f = eu1::face(&b, eu).unwrap().unwrap();
            check(trim, b.face(f).unwrap().surface.as_ref());
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
    assert_eq!(body.check_solid(), Ok(()));
    let mass = body.mass_properties(1e-6).unwrap();
    assert!((mass.volume - 6000.0).abs() < 1e-6 * 6000.0, "{}", mass.volume);
    assert!(s.notes.iter().any(|n| n.starts_with("1 control points of spline curves")), "{:?}", s.notes);
    let edge = s.brep.edges.iter().find(|e| matches!(e.curve, BCurve::Spline { .. })).unwrap();
    let BCurve::Spline { points, .. } = &edge.curve else { panic!("a spline") };
    let mirrored = [0.0, 1e-3, 30.0 + 1e-9];
    assert!(points[1].iter().zip(mirrored).all(|(p, q)| (p - q).abs() <= 1e-12), "its run out mirrored through its start: {:?}", points[1]);
}

/// A rational surface's end lines are made one only while the surface moves by at most the
/// tolerance: half the gap, and half the weights' difference times the control net's size over
/// its least weight. Far from the origin (1e6 mm) as near it: a weight difference just inside
/// that bound is closed, and the surface then lies within the tolerance of where it was; one just
/// outside is left as it is.
#[test]
fn a_rational_surface_is_closed_only_while_its_weights_move_it_within_the_tolerance() {
    let (tol, gap, far) = (1e-3, 1e-5, 1e6);
    let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [gap, 0.0]];
    let size = (10.0_f64 * 10.0 + 10.0 * 10.0 + 5.0 * 5.0).sqrt();
    // 0.5 gap + 0.5 δ size = tol.
    let bound = (2.0 * tol - gap) / size;
    let tube = |delta: f64| {
        let homogeneous = corners
            .iter()
            .enumerate()
            .map(|(i, &[x, y])| {
                let w = if i == 4 { 1.0 + delta } else { 1.0 };
                vec![[(far + x) * w, (far + y) * w, 0.0, w], [(far + x) * w, (far + y) * w, 5.0 * w, w]]
            })
            .collect();
        BSurface::RationalSpline { u_knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0], v_knots: vec![0.0, 0.0, 1.0, 1.0], homogeneous }
    };
    let inside = tube(0.99 * bound);
    let closed = closed_within(&inside, tol).expect("inside the bound");
    let (before, after) = (SurfaceEval::new(&inside).unwrap(), SurfaceEval::new(&closed).unwrap());
    let mut moved = 0.0_f64;
    for i in 0..=40 {
        for j in 0..=4 {
            let uv = [4.0 * f64::from(i) / 40.0, f64::from(j) / 4.0];
            moved = moved.max(before.point(uv).unwrap().dist(after.point(uv).unwrap()));
        }
    }
    assert!(moved <= tol, "moved {moved}");
    assert!(closed_within(&tube(1.01 * bound), tol).is_none(), "outside the bound");
}

#[test]
fn whole_seam_gap_must_fit_file_uncertainty_even_when_the_evaluator_wraps() {
    // The evaluator's 1e-9 of the net extent exceeds this 0.5 nm gap.
    let file = spline_ellipsoid(&[], false, (1000., 440.), 0., 1e-7, 5e-7, ellipsoid_weight);
    assert_eq!(SurfaceEval::new(&source_spline(&file)).unwrap().domain().period[0], Some(4.));
    let result = read_solids(&file);
    assert!(result.solids.is_empty());
    assert!(result.failures.iter().any(|f| f.message.contains("a face without an edge loop")), "{:?}", result.failures);
}

#[test]
fn translated_seam_gap_is_checked_before_division_rounds_it_down() {
    // At x = 2e8, the equator's stored homogeneous coordinates differ by
    // 3 ulps of 1.6e8. Dividing before subtracting loses one quarter of the gap.
    let (x, y, w) = (200000000., 200000000.00000012, 0.8);
    let tol = 1e-7;
    assert!((y * w - x * w) / w > tol && (y * w) / w - (x * w) / w < tol);
    let file = spline_ellipsoid(&[], false, (10., 8.), x - 10., tol, y - x, |i, _| if i == 0 || i == 8 { w } else { 1. });
    let result = read_solids(&file);
    assert!(result.solids.is_empty(), "a gap outside file uncertainty was repaired");
    assert!(result.failures.iter().any(|f| f.message.contains("a face without an edge loop")), "{:?}", result.failures);
}

#[test]
fn a_polynomial_seam_accepts_exactly_the_file_tolerance() {
    let gap = 1. / 1048576.;
    let patch = BSurface::Spline {
        u_knots: vec![0., 0., 1., 2., 3., 3.],
        v_knots: vec![0., 0., 1., 2., 2.],
        points: [(1., 0.), (-1., 1.), (-1., -1.), (1. + gap, 0.)].map(|(x, y)| vec![[0., 0., -1.], [x, y, 0.], [0., 0., 1.]]).to_vec(),
    };
    assert!(Assembly::new(gap.next_down(), None).whole_spline(&patch, &[]).is_err());
    assert!(Assembly::new(gap, None).whole_spline(&patch, &[]).is_ok());
}

#[test]
fn a_straight_seam_preserves_nonuniform_weights_and_distinct_row_scales() {
    // Scaling both weights by the same factor leaves the boundary's rational
    // parameterization unchanged. The scale still matters inside the surface.
    let row = |x: f64, y: f64, a: f64, b: f64| vec![[x * a, y * a, 0., a], [x * b, y * b, 2. * b, b]];
    for scale in [1. + 5e-10, 2.] {
        let rows = vec![row(1., 0., 1., 0.5), row(-1., 1., 0.75, 1.), row(-1., -1., 1., 0.625), row(1., 0., scale, scale / 2.)];
        let along = vec![0., 0., 1., 2., 3., 3.];
        let across = vec![0., 0., 1., 1.];
        for patch in [
            BSurface::RationalSpline { u_knots: along.clone(), v_knots: across.clone(), homogeneous: rows.clone() },
            BSurface::RationalSpline { u_knots: across, v_knots: along, homogeneous: transposed(&rows) },
        ] {
            assert!(closed_within(&patch, 1e-6).is_none(), "proportional ends need no repair");
        }
    }
}

#[test]
fn a_straight_seam_keeps_the_clean_row_whichever_corner_was_rounded() {
    let row = |x, y| vec![[x, y, 0., 1.], [x, y, 2., 1.]];
    let rows = vec![row(1., 0.), row(-1., 1.), row(-1., -1.), row(1., 0.)];
    let patch = |homogeneous| BSurface::RationalSpline { u_knots: vec![0., 0., 1., 2., 3., 3.], v_knots: vec![0., 0., 1., 1.], homogeneous };
    for end in [0, 3] {
        for corner in [0, 1] {
            for delta in [-1.6e-9, 5e-10] {
                let mut noisy = rows.clone();
                noisy[end][corner] = noisy[end][corner].map(|v| v * (1. + delta));
                let surface = patch(noisy);
                assert_eq!(closed_within(&surface, 1e-6), Some(patch(rows.clone())));
                assert!(closed_within(&surface, 1e-10).is_none());
            }
        }
    }
}

#[test]
fn shifted_seam_preserves_independent_row_scales_and_asymmetric_interior() {
    // A piecewise linear ring between poles. Perturb just the last equatorial
    // point. Changing the scale of that row would change the last span's speed.
    for scale in [0.5, 2., 1. + 1e-6, 1. + 5e-10] {
        for middle in [1., 0.625] {
            let patch = |gap: f64| {
                let row = |x, y, w: f64, m: f64| vec![[0., 0., -w, w], [x * w * m, y * w * m, 0., w * m], [0., 0., w, w]];
                BSurface::RationalSpline {
                    u_knots: vec![0., 0., 1., 2., 3., 3.],
                    v_knots: vec![0., 0., 1., 2., 2.],
                    homogeneous: vec![row(1., 0., 1., 1.), row(-1., 1., 1., middle), row(-1., -1., 1., 1.), row(1. + gap, 0., scale, 1.)],
                }
            };
            let tol = 1e-7;
            let (fixed, bound) = close_spline_within(&patch(tol / 2.), tol, (0, true)).unwrap();
            assert!(bound <= tol);
            let BSurface::RationalSpline { homogeneous, .. } = &fixed else { panic!("a rational spline") };
            assert_eq!(homogeneous[3][1][3], scale);
            let expected = SurfaceEval::new(&patch(0.)).unwrap();
            let actual = SurfaceEval::new(&fixed).unwrap();
            assert_eq!(actual.domain().period, [Some(3.), None]);
            for u in [0., 0.5, 1.5, 2.5, 3.0_f64.next_down()] {
                for v in [0.5, 1., 1.5] {
                    let (p, du, dv) = expected.derivs(u, v).unwrap();
                    let (q, eu, ev) = actual.derivs(u, v).unwrap();
                    // On a unit span the linear rational basis derivative is at
                    // most max(w0/w1,w1/w0), here at most 2 in either direction.
                    assert!(p.dist(q) <= tol && du.dist(eu) <= 2. * tol && dv.dist(ev) <= 2. * tol, "{scale} {middle} {u} {v}");
                }
            }
        }
    }
}

#[test]
fn spline_seam_repair_needs_one_wide_enough_direction() {
    let tol = 1. / 1024.;
    let patch = |width, end| BSurface::Spline {
        u_knots: vec![2., 2., 3., 6., 6.],
        v_knots: vec![-2., -2., 0., 1., 1.],
        points: [0., width, tol / 2.].map(|x| vec![[x, 0., 0.], [x, 1., 0.], [x, end, 0.]]).to_vec(),
    };
    let limit: f64 = 10. * tol;
    assert!(closed_within(&patch(limit.next_down(), 2.), tol).is_none());
    assert!(closed_within(&patch(limit, 2.), tol).is_none());
    let closed = closed_within(&patch(limit.next_up(), 2.), tol).unwrap();
    assert_eq!(SurfaceEval::new(&closed).unwrap().domain().period, [Some(4.), None]);
    let both = patch(1., tol / 2.);
    for d in [0, 1] {
        assert!(close_spline_within(&both, tol, (d, false)).is_some());
    }
    assert!(closed_one_way(&both, tol).is_none(), "two possible seams");
    assert!(closed_within(&both, tol).is_some(), "a ring closes along both");

    // Each direction spends tol/4 on positions and at least sqrt(2)*tol/4
    // on the changed weight. Each fits alone, but their sum exceeds tol.
    let BSurface::Spline { u_knots, v_knots, points } = both else { panic!("a spline") };
    let mut homogeneous: Vec<Vec<_>> = points.iter().map(|row| row.iter().map(|p| [p[0], p[1], p[2], 1.]).collect()).collect();
    for (i, j) in [(2, 1), (1, 2)] {
        homogeneous[i][j] = homogeneous[i][j].map(|x| x * (1. + tol / 2.));
    }
    let ring = BSurface::RationalSpline { u_knots, v_knots, homogeneous };
    for d in [0, 1] {
        assert!(close_spline_in(&ring, tol, d, None, EFF_ZERO).is_some());
    }
    assert!(closed_within(&ring, tol).is_none());
    let closed = closed_within(&ring, 2. * tol).unwrap();
    assert_eq!(SurfaceEval::new(&closed).unwrap().domain().period, [Some(4.), Some(3.)]);
}

#[test]
fn a_trimmed_rational_wall_with_proportional_seam_weights_keeps_its_edge_loop() {
    // The rectangular trim lies strictly inside the first side of a square tube.
    // The last row has twice the first row's weights. Its seam is outside the trim.
    let mut w = W::default();
    let mut rows = Vec::new();
    for (x, y) in [(0., 0.), (4., 0.), (4., 4.), (0., 4.), (0., 0.)] {
        let (a, b) = (w.pt([x, y, 0.]), w.pt([x, y, 4.]));
        rows.push(format!("(#{a},#{b})"));
    }
    let wall = w.add(format!(
        "(BOUNDED_SURFACE()B_SPLINE_SURFACE(1,1,({}),.UNSPECIFIED.,.T.,.F.,.F.)B_SPLINE_SURFACE_WITH_KNOTS((2,1,1,1,2),(2,2),(2.,3.,5.,6.,8.),(-1.,3.),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(((1.,1.),(1.,1.),(1.,1.),(1.,1.),(2.,2.)))REPRESENTATION_ITEM('')SURFACE())",
        rows.join(",")
    ));
    let vertices = [[1., 0., 1.], [3., 0., 1.], [3., 0., 3.], [1., 0., 3.]].map(|p| (w.vertex(p), p));
    let uses = [0, 1, 2, 3].map(|i| {
        let edge = w.line_edge(vertices[i], vertices[(i + 1) % 4], true, 2.);
        w.oe(edge, true)
    });
    let bound = w.bound(&uses, true, true);
    let face = w.face(&[bound], wall, true);
    let shell = w.add(format!("OPEN_SHELL('',(#{face}))"));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('',(#{shell}))"));
    let file = w.file(&[model]);
    let source = Reader::new(&file, crate::read::Units::default()).surface(wall).unwrap();
    let crate::geom::Surface::BSpline(spline) = &*source else { panic!("a B-spline surface") };
    let tube = map_bspline_surface(spline).unwrap();
    assert_eq!(SurfaceEval::new(&tube).unwrap().domain().period, [Some(6.), None]);
    let s = one_solid_with(&file, &KernelTrims);
    assert_eq!(counts(&s.brep), [1, 1, 1, 4, 4]);
    assert!(!s.notes.iter().any(|n| n.contains("seam") || n.contains("closed on themselves")));
    let surface = SurfaceEval::new(&s.brep.faces[0].surface).unwrap();
    // The trim lies between the first two u knots, so the face keeps only that straight side.
    assert_eq!(surface.domain().range[0], Some((2., 3.)));
    assert_eq!(surface.domain().period, [None, None]);
    assert!(surface.point([2.5, 1.]).unwrap().dist(Vec3::new(2., 0., 2.)) < 1e-12);
}

#[test]
fn a_periodic_polynomial_wall_closes_only_after_knot_insertion() {
    // Uniform quadratic, first two rows repeated. Its endpoints are the means
    // of the two respective end pairs, rather than the outer control rows.
    let points = [[0., 0.], [2., 0.], [2., 2.], [0., 2.], [0., 0.], [2., 0.]].map(|[x, y]| vec![[x, y, 0.], [x, y, 3.]]);
    let u = (0..9).map(f64::from).collect::<Vec<_>>();
    let v = vec![-1., -1., 3., 3.];
    let raw = BSurface::Spline { u_knots: u.clone(), v_knots: v.clone(), points: points.to_vec() };
    assert!(closed_within(&raw, 1e-6).is_none());
    let clamped = crate::assembly::spline_surface([2, 1], [u, v], &points, None).unwrap();
    let surface = SurfaceEval::new(&clamped).unwrap();
    assert_eq!(surface.domain().period, [Some(4.), None]);
    for t in [2., 6.] {
        assert!(surface.point([t, 1.]).unwrap().dist(Vec3::new(1., 0., 1.5)) < 1e-12);
    }
    assert!(closed_within(&clamped, 1e-6).is_none());
}

#[test]
fn spline_seam_bound_includes_point_and_weight_changes_on_both_rows() {
    // The interior maxima are at different indices. After normalising the last row
    // by two, the two middle weights average to 1-d/2. Restoring the scale moves
    // the last row's weights by d. The least weight (1/4) is off the seam.
    let (d, gap) = (1. / 1024., 1. / 256.);
    let row = |xs: [f64; 5], weights: [f64; 5]| {
        xs.into_iter().zip(weights).zip([0., 0.5, 1.5, 2.5, 3.]).map(|((x, w), z)| [x * w, 0., z * w, w]).collect::<Vec<_>>()
    };
    let first = row([0.; 5], [1., 1., 1. - d, 0.75, 1.]);
    let mid = row([0., 4., 4., 4., 0.], [1., 1., 0.25, 1., 1.]);
    let last = row([0., 0., 0., gap, 0.], [2., 2. - 2. * d, 2., 1.5, 2.]);
    let mean = row([0., 0., 0., gap / 2., 0.], [1., 1. - d / 2., 1. - d / 2., 0.75, 1.]);
    let twice = mean.iter().map(|h| h.map(|v| 2. * v)).collect();
    let input = vec![first, mid.clone(), last];
    let expected = vec![mean, mid, twice];
    // The 4 by 3 box has diagonal 5. All these inputs and the exact sum are dyadic.
    let exact = gap / 2. + 5. * d / 0.25;
    for dir in [0, 1] {
        let patch = |net: &[Vec<[f64; 4]>]| {
            let (mut u_knots, mut v_knots) = (vec![0., 0., 0., 1., 1., 1.], vec![0., 0., 0., 1., 1., 2., 2., 2.]);
            let homogeneous = if dir == 0 {
                net.to_vec()
            } else {
                std::mem::swap(&mut u_knots, &mut v_knots);
                transposed(net)
            };
            BSurface::RationalSpline { u_knots, v_knots, homogeneous }
        };
        let original = patch(&input);
        let repair = |tol, compatible| close_spline_within(&original, tol, (dir, compatible));
        let (actual, bound) = repair(exact, true).unwrap();
        assert_eq!(actual, patch(&expected));
        assert!(bound >= exact && bound <= exact * (1. + 64. * f64::EPSILON), "{bound} vs {exact}");
        assert!(repair(bound.next_down(), false).is_none());
        assert_eq!(repair(bound, false).unwrap().0, actual);
        assert_eq!(repair(bound.next_up(), false).unwrap().0, actual);
        assert!(close_spline_within(&actual, bound, (dir, false)).is_none());
    }
}

#[test]
fn the_spline_seam_displacement_bound_rounds_outward_at_the_tolerance() {
    // The stored net has diameter 5 and minimum weight 1/2. The repair only changes
    // two weights, each by 1/128. The unpadded displacement bound is exactly 5/64 mm.
    let (origin, tolerance) = (1_048_576.0, 5.0 / 64.0);
    let row = |x, weight| vec![[x, 0.0, 0.0, 1.0], [x * weight, 0.0, 3.0 * weight, weight]];
    let patch = BSurface::RationalSpline {
        u_knots: vec![0.0, 0.0, 1.0, 2.0, 2.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        homogeneous: vec![row(origin, 0.5), row(origin + 4.0, 0.5), row(origin, 0.5 + 1.0 / 64.0)],
    };
    assert!(close_spline_within(&patch, tolerance, (0, false)).is_none());
    let (_, reported) = close_spline_within(&patch, tolerance, (0, true)).expect("the compatibility repair is kept");
    assert!(reported > tolerance, "the note must show the outward-rounded bound, got {reported}");
    assert!(close_spline_within(&patch, tolerance + 1e-12, (0, false)).is_some());
}

/// An edge a few µm long across a closed spline's seam, both its vertices within the tolerance of
/// the seam, is those few µm, on the curve started anew at its start: taking both its ends to
/// the seam would make it the whole curve.
#[test]
fn a_short_edge_across_a_closed_splines_seam_is_that_edge_not_the_whole_curve() {
    // A closed square of side 10, its last side split 1 µm before the seam (a short last knot
    // span, so a point there projects onto it rather than onto the seam's start).
    let square = || BCurve::Spline {
        knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.9999, 4.0, 4.0],
        points: vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0], [0.0, 1e-3, 0.0], [0.0, 0.0, 0.0]],
    };
    // From 0.5 µm before the seam to 0.5 µm after it, the curve's way: across the seam. The last
    // span is the last 1 µm of the side down x = 0 and the first span the 10 mm along y = 0, so
    // the vertices are at parameters 3.99995 and 5e-5.
    let (before, after) = ([0.0, 5e-4, 0.0], [5e-4, 0.0, 0.0]);
    let m = open_or_closed(square(), before, after, true, false, 1e-3).unwrap();
    let [t0, t1] = m.interval;
    assert!((t0 - 3.99995).abs() < 1e-9 && (t1 - 4.00005).abs() < 1e-9, "{:?}", m.interval);
    assert!(m.with_step && !m.sense_mismatch);
    // The curve started anew at the edge's start: the edge's ends are its vertices, and it turns
    // the square's corner at the old seam between them.
    let c = CurveEval::new(&m.curve).unwrap();
    for (t, p) in [(t0, before), (4.0, [0.0; 3]), (t1, after)] {
        assert!(c.point(t).unwrap().dist(v3(p)) < 1e-9, "at {t}: {:?}", c.point(t));
    }
}

/// The same short edge where the knots are far from even: the last 1 µm of the square is the knot
/// span from 4 to 100, 96 % of the parameter range. The edge from 0.75 µm before the seam to
/// 0.5 µm after it is at parameters 4 + 96 × 0.25 = 28 and 5e-4 / 10 = 5e-5, so it takes 72 % of
/// the range and is still the 1.25 µm across the seam, not the rest of the square.
#[test]
fn a_short_edge_across_a_seam_is_short_however_its_knots_are_spaced() {
    let square = BCurve::Spline {
        knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 100.0, 100.0],
        points: vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0], [0.0, 1e-3, 0.0], [0.0, 0.0, 0.0]],
    };
    let (before, after) = ([0.0, 7.5e-4, 0.0], [5e-4, 0.0, 0.0]);
    let m = open_or_closed(square, before, after, true, false, 1e-3).unwrap();
    let [t0, t1] = m.interval;
    assert!((t0 - 28.0).abs() < 1e-6 && (t1 - 100.00005).abs() < 1e-6, "{:?}", m.interval);
    let c = CurveEval::new(&m.curve).unwrap();
    for (t, p) in [(t0, before), (100.0, [0.0; 3]), (t1, after)] {
        assert!(c.point(t).unwrap().dist(v3(p)) < 1e-9, "at {t}: {:?}", c.point(t));
    }
}

/// A closed square of side 10, a knot span a side: its seam at the origin, its last side coming
/// down x = 0 to it. A point `y` up that side is at parameter 4 - y / 10.
fn closed_square() -> BCurve {
    BCurve::Spline {
        knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
        points: vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 0.0]],
    }
}

/// A point of a closed curve a hair before its seam projects there. The seam is the nearest
/// sample twice, the first and the last; the search went on beside the first alone, and the
/// point came out at the curve's start, as far from it as the seam is.
#[test]
fn a_point_a_hair_before_a_closed_curves_seam_projects_before_the_seam() {
    let square = closed_square();
    let eval = CurveEval::new(&square).unwrap();
    let knots = [0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0];
    let at = |p: P3| project(&eval, 0.0, 4.0, &knots, v3(p), true).unwrap();
    // 0.5 mm and 0.2 µm up the last side, and as far along the first.
    for y in [0.5, 2e-4] {
        assert!((at([0.0, y, 0.0]) - (4.0 - y / 10.0)).abs() < 1e-9, "{y} before the seam: {}", at([0.0, y, 0.0]));
        assert!((at([y, 0.0, 0.0]) - y / 10.0).abs() < 1e-9, "{y} after the seam: {}", at([y, 0.0, 0.0]));
    }
    // On the seam: the curve's start.
    assert_eq!(at([0.0; 3]), 0.0);
    // Off the curve beside the seam, nearer the last side than the first.
    assert!((at([-3e-4, 4e-4, 0.0]) - 3.99996).abs() < 1e-9, "{}", at([-3e-4, 4e-4, 0.0]));
}

/// An edge that runs all but a few µm of the way round a closed spline, between two vertices
/// both within the tolerance of its seam (a rim written from a vertex a hair before the seam
/// round to another a hair before that one, the few µm between them a second edge), is the
/// whole curve, its two vertices at the seam. It was taken for a few µm across the seam and
/// refused, so its faces were left out of the part.
#[test]
fn an_edge_round_a_closed_spline_between_two_vertices_at_its_seam_is_the_whole_curve() {
    // 0.2 µm and 0.8 µm before the seam, at parameters 3.99998 and 3.99992.
    let (near, far) = ([0.0, 2e-4, 0.0], [0.0, 8e-4, 0.0]);
    // From the nearer to the farther, the curve's way: through the seam and round the square,
    // 40 mm less the 0.6 µm between them.
    let m = open_or_closed(closed_square(), near, far, true, false, 1e-3).unwrap();
    assert_eq!(m.interval, [0.0, 4.0]);
    assert!(m.with_step && !m.sense_mismatch);
    assert_eq!(m.curve, closed_square(), "the curve as it is, not started anew");
    // The same edge written against the curve.
    let m = open_or_closed(closed_square(), far, near, false, false, 1e-3).unwrap();
    assert_eq!(m.interval, [0.0, 4.0]);
    assert!(!m.with_step);
    // The other way between them is the 0.6 µm of the last side, not the whole curve.
    let m = open_or_closed(closed_square(), far, near, true, false, 1e-3).unwrap();
    assert!((m.interval[0] - 3.99992).abs() < 1e-9 && (m.interval[1] - 3.99998).abs() < 1e-9, "{:?}", m.interval);
    assert!(m.with_step && !m.sense_mismatch);
    assert_eq!(m.curve, closed_square());
}

/// Arcs whose last one reaches past a turn from the first start cover the start of the sweep:
/// a gap the sweep found there before is covered (a near-full band's coarse samples, one walk
/// round most of the profile and past its start, another just after the start).
#[test]
fn a_walk_past_the_start_covers_the_gap_found_before_it() {
    let short = vec![0.0, 0.5, 1.0, 0.5, 0.0];
    // From 1.5 round to a turn and 1.2 and back, in steps under half a turn.
    let n = 8;
    let out: Vec<f64> = (0..=n).map(|k| 1.5 + (TAU - 0.3) * f64::from(k) / f64::from(n)).collect();
    let long: Vec<f64> = out.iter().chain(out.iter().rev()).copied().collect();
    match swept::span_for_tests(&[], &[], &[short, long]) {
        // The only gap is (1.2, 1.5).
        swept::SpanForTests::Open(inner) => {
            assert!((inner.0.rem_euclid(TAU) - 1.5).abs() < 1e-12 && (inner.1 - inner.0 - (TAU - 0.3)).abs() < 1e-12, "{inner:?}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn restarted_curve_errors_keep_their_step_messages() {
    let line = BCurve::Line { start: [0.; 3], end: [1.; 3] };
    assert_eq!(crate::kernel::restart_curve(&line, 0.5).unwrap_err(), "only splines and polylines can be restarted");
    let closed = BCurve::Polyline { points: vec![[0.; 3], [1.; 3], [0.; 3]] };
    assert_eq!(crate::kernel::restart_curve(&closed, 0.).unwrap_err(), "spline restart outside the open domain");
    let open = BCurve::Polyline { points: vec![[0.; 3], [1.; 3], [2.; 3]] };
    assert_eq!(crate::kernel::restart_curve(&open, 0.5).unwrap_err(), "spline seam endpoints do not coincide");
}

/// The unit box's top is the spline S(u,v) = (u, v + 0.016 u(1-u), 1). Its
/// horizontal edges have quadratic pcurves v = y - 0.016 u(1-u). A straight pcurve
/// between their ends misses the edge by 0.004 mm, inside half a 0.01 mm source uncertainty
/// but outside half the importer's default precision. Supply the exact quadratic when asked.
struct ParabolicTrims(std::sync::atomic::AtomicUsize);

impl Trims for ParabolicTrims {
    fn trims(&self, face: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
        assert!(face.tolerance <= DEFAULT_TOLERANCE);
        let mut out = Vec::new();
        for l in &face.loops {
            let mut pcs = Vec::new();
            for u in l {
                if let Some(pc) = &u.pcurve {
                    pcs.push(pc.clone());
                    continue;
                }
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let e = &face.edges[u.edge as usize];
                assert!(e.tolerance <= DEFAULT_TOLERANCE);
                let curve = CurveEval::new(e.nurbs.unwrap_or(e.curve)).unwrap();
                let [a, z] = e.interval;
                let inverse = |t| {
                    let p = curve.point(t).unwrap();
                    [p.x, p.y - 0.016 * p.x * (1.0 - p.x)]
                };
                let (p, m, q) = (inverse(a), inverse(0.5 * (a + z)), inverse(z));
                // A quadratic Bezier's middle coefficient is 2 C(1/2) - (C(0)+C(1))/2.
                pcs.push(Curve2::Spline { knots: vec![a, a, a, z, z, z], points: vec![p, [0, 1].map(|d| 2.0 * m[d] - 0.5 * (p[d] + q[d])), q] });
            }
            out.push(pcs);
        }
        Ok(out)
    }
}

#[test]
fn a_spline_face_imported_with_coarse_distance_accuracy_keeps_its_boundary() {
    for uncertainty in [0.01, 0.005] {
        let mut w = W::default();
        let faces = box_faces(&mut w, [0.0; 3], [1.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
        let top = w.s.lines().rfind(|l| l.contains("=PLANE(")).unwrap().to_string();
        let id = top.split_once('=').unwrap().0;
        let rows: Vec<String> = [(0.0, 0.0), (0.5, 0.008), (1.0, 0.0)]
            .into_iter()
            .map(|(x, bump)| {
                let (a, z) = (w.pt([x, -0.016 + bump, 1.0]), w.pt([x, 1.0 + bump, 1.0]));
                format!("(#{a},#{z})")
            })
            .collect();
        let spline = format!(
            "{id}=B_SPLINE_SURFACE_WITH_KNOTS('',2,1,({}),.UNSPECIFIED.,.F.,.F.,.F.,(3,3),(2,2),(0.,1.),(-0.016,1.),.UNSPECIFIED.);",
            rows.join(",")
        );
        w.s = w.s.replace(&top, &spline);
        let shell = closed_shell(&mut w, &faces);
        let solid = w.add(format!("MANIFOLD_SOLID_BREP('spline box',#{shell})"));
        let trims = ParabolicTrims(std::sync::atomic::AtomicUsize::new(0));
        let read = read_solids_with(&w.file_with_uncertainty(&[solid], uncertainty), &trims);
        assert!(read.failures.is_empty(), "{:?}", read.failures);
        assert_eq!(read.solids.len(), 1);
        let s = &read.solids[0];
        assert!(!s.sheet);
        assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8]);
        assert_eq!(s.brep.tolerance, uncertainty, "source tolerance is retained for accepting data");
        assert!(trims.0.load(std::sync::atomic::Ordering::Relaxed) >= 2, "the horizontal boundaries need quadratic pcurves");
        // The parameter warp changes only the coordinates on the top plane, not the
        // unit cube it bounds: its closed body's volume is 1 * 1 * 1 mm³.
        // Check before healing, which could otherwise conceal an import defect.
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, true).unwrap();
        let check = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "accuracy {uncertainty}: {check}");
        let volume = body.mass_properties(1e-9).unwrap().volume;
        assert!((volume - 1.0).abs() < 1e-9, "accuracy {uncertainty}: {volume} mm³");
        let f = s.brep.faces.iter().find(|f| matches!(f.surface, BSurface::Spline { .. })).unwrap();
        let surface = SurfaceEval::new(f.parameters()).unwrap();
        for l in &f.loops {
            let Loop::Edges { edges } = l else { panic!("edge loop") };
            for u in edges {
                let e = &s.brep.edges[u.edge as usize];
                let curve = CurveEval::new(e.parameters()).unwrap();
                for k in 0..=16 {
                    let t = e.interval[0] + (e.interval[1] - e.interval[0]) * f64::from(k) / 16.0;
                    let q = solidcore_ops::pcurve::eval(&u.pcurve, t).unwrap();
                    let gap = surface.point(q).unwrap().dist(curve.point(t).unwrap());
                    assert!(gap < 1e-9, "accuracy {uncertainty}: the exact boundary lifts with gap {gap}");
                }
            }
        }
    }
}

/// A 20 × 30 × 10 mm block (mm, uncertainty 1e-6 mm) whose 12 edges are straight cubic Béziers
/// on the knots (0, `span`), as Siemens NX writes them (`span` 1.020781457822e-7), and whose edge
/// from (0, 0, 0) to (20, 0, 0) is split `split` mm from its start: a micro edge and the rest,
/// both on that edge's curve, in its place in both its faces' loops.
fn bezier_block(span: f64, split: f64) -> p21::Exchange {
    let mut w = W::default();
    let size = [20.0, 30.0, 10.0];
    let corner = |i: usize| -> V {
        let c = [[0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0], [0, 0, 1], [1, 0, 1], [1, 1, 1], [0, 1, 1]][i];
        [f64::from(c[0]) * size[0], f64::from(c[1]) * size[1], f64::from(c[2]) * size[2]]
    };
    let vs: Vec<u64> = (0..8).map(|i| w.vertex(corner(i))).collect();
    let cut = w.vertex([split, 0.0, 0.0]);
    let pairs = [(0, 1), (1, 2), (2, 3), (3, 0), (4, 5), (5, 6), (6, 7), (7, 4), (0, 4), (1, 5), (2, 6), (3, 7)];
    let mut edges = Vec::new();
    for (k, &(a, z)) in pairs.iter().enumerate() {
        let (p, q) = (corner(a), corner(z));
        let pts: Vec<u64> = (0..4)
            .map(|j| {
                let t = f64::from(j) / 3.0;
                w.pt([p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1]), p[2] + t * (q[2] - p[2])])
            })
            .collect();
        let c = w.add(format!(
            "B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,{}),.PIECEWISE_BEZIER_KNOTS.)",
            list(&pts),
            real(span)
        ));
        if k == 0 {
            edges.push(w.add(format!("EDGE_CURVE('',#{},#{cut},#{c},.T.)", vs[0])));
            let rest = w.add(format!("EDGE_CURVE('',#{cut},#{},#{c},.T.)", vs[1]));
            edges.push(rest);
        } else {
            edges.push(w.add(format!("EDGE_CURVE('',#{},#{},#{c},.T.)", vs[a], vs[z])));
        }
    }
    // `edges[0]` is the micro edge and `edges[1]` the rest of that edge; the others follow.
    let e = |k: usize| if k == 0 { 0 } else { k + 1 };
    // Loops counter-clockwise seen from outside: (edge index into `pairs`, or 12 for the rest of
    // edge 0; forward), then the plane's origin and normal.
    let faces: [(&[(usize, bool)], V, V); 6] = [
        (&[(3, false), (2, false), (1, false), (12, false), (0, false)], [0.0; 3], [0.0, 0.0, -1.0]),
        (&[(4, true), (5, true), (6, true), (7, true)], [0.0, 0.0, 10.0], [0.0, 0.0, 1.0]),
        (&[(0, true), (12, true), (9, true), (4, false), (8, false)], [0.0; 3], [0.0, -1.0, 0.0]),
        (&[(1, true), (10, true), (5, false), (9, false)], [20.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        (&[(2, true), (11, true), (6, false), (10, false)], [20.0, 30.0, 0.0], [0.0, 1.0, 0.0]),
        (&[(3, true), (8, true), (7, false), (11, false)], [0.0, 30.0, 0.0], [-1.0, 0.0, 0.0]),
    ];
    let mut ids = Vec::new();
    for (lp, o, n) in faces {
        let oes: Vec<u64> = lp.iter().map(|&(k, fwd)| w.oe(edges[if k == 12 { 1 } else { e(k) }], fwd)).collect();
        let bound = w.bound(&oes, true, true);
        let x = if n[0] == 0.0 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let plane = w.plane(o, n, x);
        ids.push(w.face(&[bound], plane, true));
    }
    let shell = closed_shell(&mut w, &ids);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('block',#{shell})"));
    w.file_with_uncertainty(&[solid], 1e-6)
}

/// A micro edge cut from the start of a straight cubic Bézier whose knots span 1.02e-7 (Siemens
/// NX writes both) lies on [0, 6.5e-15] of the file's parameter at 1.283e-6 mm: no more than the
/// kernel's knot resolution (1e-12), so its trims' end knots were one and the kernel's check
/// failed the block (and with a 1.26e-3 mm micro edge, [0, 6.4e-12], only 6.4 times it). Such a
/// curve's parameter is rescaled where it is read, exactly, and every one of these blocks is the
/// closed 6000 mm³ block the kernel's check passes, as with the knots (0, 20).
#[test]
fn a_micro_edge_on_a_bezier_with_a_tiny_knot_span_reads_as_the_block() {
    for span in [20.0, 1.020781457822e-7] {
        for split in [1.283e-6, 1.26e-3] {
            let case = format!("knots (0, {span}), micro edge {split} mm");
            let s = one_solid(&bezier_block(span, split));
            assert!(!s.sheet, "{case}");
            // The record as read, without the kernel's healer (which takes the split vertex off
            // the straight edge): the kernel's check of the reader's own trims.
            let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, true).unwrap_or_else(|e| panic!("{case}: {e}"));
            assert!(body.is_manifold_solid().unwrap(), "{case}");
            let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{case}: {report}");
            assert_eq!(body.counts().unwrap(), [6, 13, 9], "{case}");
            let mass = body.mass_properties(1e-9).unwrap();
            assert!((mass.volume - 6000.0).abs() <= 1e-9 * 6000.0, "{case}: volume {}", mass.volume);
            // Each edge's curve is its cubic with the file's control points, on the file's knots
            // (0, 20) as written, and on (0, 1.02e-7) scaled by the least power of two at or above
            // the curve's speed, its length L over the span (3 |P_{i+1} − P_i| / span, exact
            // thirds); every edge then spans more than the knot resolution.
            for e in &s.brep.edges {
                let solidcore_record::brep::Curve::Spline { knots, points } = &e.curve else { panic!("{case}: {:?}", e.curve) };
                let (Some(p0), Some(p3)) = (points.first(), points.last()) else { panic!("{case}") };
                let length = (det::powi(p3[0] - p0[0], 2) + det::powi(p3[1] - p0[1], 2) + det::powi(p3[2] - p0[2], 2)).sqrt();
                let end = *knots.last().unwrap();
                assert_eq!(&knots[..4], &[0.0; 4], "{case}");
                assert!(knots[4..].iter().all(|k| *k == end), "{case}: {knots:?}");
                if span == 20.0 {
                    assert_eq!(end, 20.0, "{case}");
                } else {
                    let scale = end / span;
                    assert_eq!(scale, det::powi(2f64, det::log2(scale).round() as i32), "{case}: {knots:?}");
                    let speed = length / span;
                    assert!(scale >= speed && scale < 2.0 * speed * (1.0 + 1e-12), "{case}: {scale} for {speed}");
                }
                assert!(e.interval[1] - e.interval[0] > 1e-12, "{case}: {:?}", e.interval);
            }
        }
    }
}

#[test]
fn a_small_cylinder_imported_with_coarse_distance_accuracy_keeps_its_cylinder() {
    for uncertainty in [0.01, 0.005] {
        let mut w = W::default();
        let (r, h) = (0.05, 0.1);
        let c = cylinder(&mut w, [0.0; 2], r, [0.0, h]);
        let wall = side(&mut w, &c, true);
        let cap = |w: &mut W, k: usize| {
            let plane = w.plane([0.0, 0.0, k as f64 * h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
            let oe = w.oe(c.circles[k], k == 1);
            let bound = w.bound(&[oe], true, true);
            w.face(&[bound], plane, k == 1)
        };
        let (bottom, top) = (cap(&mut w, 0), cap(&mut w, 1));
        let shell = closed_shell(&mut w, &[bottom, wall, top]);
        let solid = w.add(format!("MANIFOLD_SOLID_BREP('small cylinder',#{shell})"));
        let s = one_solid(&w.file_with_uncertainty(&[solid], uncertainty));
        assert!(!s.sheet);
        assert_eq!(counts(&s.brep), [2, 1, 3, 3, 2]);
        assert_eq!(s.brep.tolerance, uncertainty);
        assert!(s.brep.faces.iter().any(|f| matches!(f.surface, BSurface::Cylinder { .. })));
    }
}

/// A 2 um edge/plane gap inside a 10 um declaration still needs a 6 um allowance
/// (SURFACE_GAP_MARGIN = 3), even though fitting new curves asks for only 1 um.
#[test]
fn a_measured_gap_smaller_than_source_uncertainty_keeps_its_pcurve_allowance() {
    use crate::assembly::{Assembly, Bound, Kind};
    let mut a = Assembly::new(0.01, None);
    let points = [[0.0, 0.0, 0.002], [1.0, 0.0, 0.002], [1.0, 1.0, 0.002], [0.0, 1.0, 0.002]];
    let vs: Vec<u32> = points.iter().map(|&p| a.add_vertex(p).unwrap()).collect();
    let mut edges = Vec::new();
    for k in 0..4 {
        let next = (k + 1) % 4;
        edges.push(a.add_edge(k as u64, BCurve::Line { start: points[k], end: points[next] }, [0.0, 1.0], [vs[k], vs[next]]).unwrap());
    }
    let plane = BSurface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] };
    let f = a.add_face(1, plane, vec![Bound::Edges(edges)], Some(0), true).unwrap();
    let s = a.finish(1, "offset boundary".into(), vec![vec![(f, true)]], Kind::Model).unwrap();
    assert!(s.sheet);
    assert_eq!(s.brep.tolerance, 0.01);
    let f = &s.brep.faces[0];
    let surface = SurfaceEval::new(f.parameters()).unwrap();
    let Loop::Edges { edges } = &f.loops[0] else { panic!("edge loop") };
    for u in edges {
        let e = &s.brep.edges[u.edge as usize];
        let curve = CurveEval::new(e.parameters()).unwrap();
        let q = solidcore_ops::pcurve::eval(&u.pcurve, 0.5).unwrap();
        let gap = surface.point(q).unwrap().dist(curve.point(0.5).unwrap());
        assert!((gap - 0.002).abs() < 1e-12, "the source geometry keeps its real gap");
        assert_eq!(e.tolerance, 0.01);
    }
}

/// solidcore#3388: an edge's tolerance raised to cover the gap between its kernel-made pcurve
/// and its curve was 1.5 times the gap, so the record check, which takes half the tolerance,
/// reported a Bad Gap on every such edge. The patch is bilinear, (10 u, 10 v, u v) mm; its four
/// sides are straight quadratic splines whose middle point is a quarter along, so they run at an
/// uneven pace, which no closed form at a steady pace lifts onto and the kernel makes every
/// pcurve. Each side is affine along its iso-line, so its exact pcurve is the same spline over
/// (x / 10, y / 10); the kernel's are those moved 1e-4 along u, about 1e-3 mm off, far past the
/// 1e-5 mm the file states, so the reader alone raises the tolerance. The first side is split at
/// its middle, so the loop has five uses and the proof of a whole patch (three or four sides,
/// `measure_boundary_edges`) is not asked: every gap is the kernel's.
fn shifted_trims_patch(shift: f64) -> (Result<crate::assembly::Solid, String>, usize) {
    trims_patch(UNTURNED, |knots, points| Curve2::Spline {
        knots: knots.to_vec(),
        points: points.iter().map(|p| [p[0] / 10.0 + shift, p[1] / 10.0]).collect(),
    })
}

/// The identity, for [`trims_patch`] in its own axes.
const UNTURNED: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// The rotation of the unit quaternion (1, 2, 3, 4) / sqrt(30): every entry a multiple of 1/30, no
/// axis on a coordinate axis.
const TURNED: [[f64; 3]; 3] =
    [[-20.0 / 30.0, 4.0 / 30.0, 22.0 / 30.0], [20.0 / 30.0, -10.0 / 30.0, 20.0 / 30.0], [10.0 / 30.0, 28.0 / 30.0, 4.0 / 30.0]];

/// The patch of [`shifted_trims_patch`] turned by `rotation` (orthonormal rows), with the kernel's
/// pcurve of each side made by `pcurve` from the side's knots and its points turned back; the
/// second value counts the pcurves made.
fn trims_patch(rotation: [[f64; 3]; 3], pcurve: impl Fn(&[f64], &[[f64; 3]]) -> Curve2 + Sync) -> (Result<crate::assembly::Solid, String>, usize) {
    trims_patch_as(rotation, pcurve, |a| a)
}

/// [`trims_patch`], its assembly set up by `set`.
fn trims_patch_as(
    rotation: [[f64; 3]; 3],
    pcurve: impl Fn(&[f64], &[[f64; 3]]) -> Curve2 + Sync,
    set: impl for<'t> Fn(crate::assembly::Assembly<'t>) -> crate::assembly::Assembly<'t>,
) -> (Result<crate::assembly::Solid, String>, usize) {
    use crate::assembly::{Assembly, Bound, Kind};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let turn = move |p: [f64; 3]| -> [f64; 3] { std::array::from_fn(|i| (0..3).map(|j| rotation[i][j] * p[j]).sum()) };
    let back = move |p: &[f64; 3]| -> [f64; 3] { std::array::from_fn(|i| (0..3).map(|j| rotation[j][i] * p[j]).sum()) };
    struct Made<F, B>(AtomicUsize, F, B);
    impl<F: Fn(&[f64], &[[f64; 3]]) -> Curve2 + Sync, B: Fn(&[f64; 3]) -> [f64; 3] + Sync> Trims for Made<F, B> {
        fn trims(&self, face: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
            let mut out = Vec::new();
            for l in &face.loops {
                let mut pcs = Vec::new();
                for u in l {
                    if let Some(pc) = &u.pcurve {
                        pcs.push(pc.clone());
                        continue;
                    }
                    self.0.fetch_add(1, Ordering::Relaxed);
                    let e = face.edges.get(u.edge as usize).ok_or("edge")?;
                    let BCurve::Spline { knots, points } = e.curve else { return Err(format!("{:?}", e.curve)) };
                    let points: Vec<[f64; 3]> = points.iter().map(&self.2).collect();
                    pcs.push((self.1)(knots, &points));
                }
                out.push(pcs);
            }
            Ok(out)
        }
    }
    let trims = Made(AtomicUsize::new(0), pcurve, back);
    let mut a = set(Assembly::new(1e-5, Some(&trims)));
    let points = [[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 1.0], [0.0, 10.0, 0.0]];
    let vs: Vec<u32> = points.iter().map(|&p| a.add_vertex(turn(p)).unwrap()).collect();
    let mut edges = Vec::new();
    for k in 0..5 {
        let next = (k + 1) % 5;
        let [p, q] = [points[k], points[next]];
        let quarter = std::array::from_fn(|i| p[i] + 0.25 * (q[i] - p[i]));
        let side = BCurve::Spline { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], points: vec![turn(p), turn(quarter), turn(q)] };
        edges.push(a.add_edge(k as u64, side, [0.0, 1.0], [vs[k], vs[next]]).unwrap());
    }
    let patch = BSurface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![vec![turn(points[0]), turn(points[4])], vec![turn(points[2]), turn(points[3])]],
    };
    let f = a.add_face(1, patch, vec![Bound::Edges(edges)], Some(0), true).unwrap();
    let s = a.finish(1, "shifted trims".into(), vec![vec![(f, true)]], Kind::Model);
    (s, trims.0.load(Ordering::Relaxed))
}

#[test]
fn an_edge_tolerance_raised_over_its_pcurve_gap_passes_the_record_check() {
    let (s, made) = shifted_trims_patch(1e-4);
    let s = s.unwrap();
    assert_eq!(made, 5, "the kernel makes every pcurve");
    let f = &s.brep.faces[0];
    let surface = SurfaceEval::new(f.parameters()).unwrap();
    let Loop::Edges { edges } = &f.loops[0] else { panic!("edge loop") };
    for u in edges {
        let e = &s.brep.edges[u.edge as usize];
        let curve = CurveEval::new(e.parameters()).unwrap();
        let gap = (0..=1000)
            .map(|k| {
                let t = f64::from(k) / 1000.0;
                let q = solidcore_ops::pcurve::eval(&u.pcurve, t).unwrap();
                surface.point(q).unwrap().dist(curve.point(t).unwrap())
            })
            .fold(0.0, f64::max);
        assert!(gap > 1e-3 - 1e-9, "the pcurve is as the kernel made it: {gap}");
        assert!(0.5 * e.tolerance > gap, "the zone tolerance {} covers the gap {gap}", 0.5 * e.tolerance);
    }
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
    let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
}

/// solidcore#3388: a gap past a third of [`MAX_TOLERANCE`](crate::assembly::MAX_TOLERANCE), which
/// the full margin would take past it, still reads, with the margin it had: the same patch with
/// its kernel-made pcurves 0.04 along u, about 0.4 mm off. #17740: twice the proved gap would pass
/// 1000 times the body's 1e-5 mm, which the record check lets an edge hold
/// ([`EDGE_GROWTH_RATIO`](crate::assembly::EDGE_GROWTH_RATIO)), so the gap is measured as before.
#[test]
fn an_edge_gap_the_full_margin_would_refuse_still_reads() {
    let (s, made) = shifted_trims_patch(0.04);
    let s = s.unwrap();
    assert_eq!(made, 5, "the kernel makes every pcurve");
    for e in &s.brep.edges {
        assert!(e.tolerance > 0.39 * 1.5 && e.tolerance <= 1.0, "1.5 times the gap: {}", e.tolerance);
    }
}

/// #17740: the reader measured an edge's pcurve gap at 17 evenly spaced parameters (multiples of
/// 1/16), so a pcurve that strays only between two of them kept the file's tolerance. The patch
/// of [`shifted_trims_patch`] with each side's exact pcurve given knots at 1/64, 2/64 and 3/64
/// (inserted on the side, then mapped as the exact pcurve is) and its third control point moved
/// 1e-4 along u. That point's basis function is 0 outside (0, 3/64), so the pcurve is exact at
/// every sample, and 3/4 at 1.5/64 = 24/1024. The patch is linear in u with dS/du = (10, 0, v), so
/// there the pcurve's image is 7.5e-4 sqrt(1 + v^2 / 100) >= 7.5e-4 mm off its edge, 75 times the
/// 1e-5 mm the file states. The same holds with the patch turned off the coordinate axes.
#[test]
fn an_edge_tolerance_covers_a_pcurve_gap_between_its_samples() {
    for rotation in [UNTURNED, TURNED] {
        pcurve_gap_between_samples_is_covered(rotation);
    }
}

fn pcurve_gap_between_samples_is_covered(rotation: [[f64; 3]; 3]) {
    let (s, made) = trims_patch(rotation, |knots, points| {
        let mut side = BCurve::Spline { knots: knots.to_vec(), points: points.to_vec() };
        for t in [1.0, 2.0, 3.0] {
            side = solidcore_ops::curve_knots::insert_knot(&side, t / 64.0).unwrap();
        }
        let BCurve::Spline { knots, points } = side else { panic!("a spline") };
        let mut points: Vec<[f64; 2]> = points.iter().map(|p| [p[0] / 10.0, p[1] / 10.0]).collect();
        points[2][0] += 1e-4;
        Curve2::Spline { knots, points }
    });
    let s = s.unwrap();
    assert_eq!(made, 5, "the kernel makes every pcurve");
    assert_eq!([s.brep.shells.len(), s.brep.faces.len(), s.brep.edges.len(), s.brep.vertices.len()], [1, 1, 5, 5]);
    // The proof closes a piece at a thousandth of its end values or at its floor, a hundredth of
    // the file's 1e-5 mm (`GAP_PROOF_FLOOR`, written out so this test builds on main), and the
    // largest gap is at most 7.5e-4 sqrt(1.01) mm (v <= 1): twice that is the most the tolerance
    // may be.
    let most = 2.0 * (7.5e-4 * 1.01f64.sqrt() * (1.0 + 1e-3) + 1e-2 * 1e-5);
    let f = &s.brep.faces[0];
    let surface = SurfaceEval::new(f.parameters()).unwrap();
    let Loop::Edges { edges } = &f.loops[0] else { panic!("edge loop") };
    for u in edges {
        let e = &s.brep.edges[u.edge as usize];
        assert!(e.tolerance <= most, "the tolerance {} is twice the proved gap, at most {most}", e.tolerance);
        let curve = CurveEval::new(e.parameters()).unwrap();
        let gap = |t: f64| {
            let q = solidcore_ops::pcurve::eval(&u.pcurve, t).unwrap();
            surface.point(q).unwrap().dist(curve.point(t).unwrap())
        };
        let sampled = (0..=16).map(|k| gap(f64::from(k) / 16.0)).fold(0.0, f64::max);
        assert!(sampled < 1e-12, "the pcurve is exact at the samples: {sampled}");
        let worst = (0..=1024).map(|k| gap(f64::from(k) / 1024.0)).fold(0.0, f64::max);
        assert!(worst >= 7.5e-4 * (1.0 - 1e-9), "the pcurve is as made: {worst}");
        assert!(0.5 * e.tolerance >= worst, "the zone tolerance {} covers the gap {worst}", 0.5 * e.tolerance);
    }
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
    let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
}

/// #40448: [`Assembly::edge_gaps_at_samples`](crate::assembly::Assembly::edge_gaps_at_samples)
/// measures the gap and proves nothing. The patch of [`shifted_trims_patch`] with its pcurves 1e-4
/// along u: dS/du = (10, 0, v), so a side's largest gap is 1e-3 sqrt(1 + v^2 / 100) at its highest
/// v, one of its ends and so a sample. An edge gets three times that
/// ([`SURFACE_GAP_MARGIN`](crate::pcurve::SURFACE_GAP_MARGIN)), where the proof gives it twice, and
/// the record check passes. A gap within what the edge holds raises nothing.
#[test]
fn an_assembly_that_asks_for_no_proof_covers_its_edges_gaps_at_the_samples() {
    let patch = |shift: f64, sampled: bool| {
        let pcurve = move |knots: &[f64], points: &[[f64; 3]]| Curve2::Spline {
            knots: knots.to_vec(),
            points: points.iter().map(|p| [p[0] / 10.0 + shift, p[1] / 10.0]).collect(),
        };
        let (s, made) = trims_patch_as(TURNED, pcurve, |a| if sampled { a.edge_gaps_at_samples() } else { a });
        assert_eq!(made, 5, "the kernel makes every pcurve");
        s.unwrap()
    };
    let (proved, sampled) = (patch(1e-4, false), patch(1e-4, true));
    // Each side's highest v, in the order the edges are added.
    for (k, v) in [0.0, 0.0, 1.0, 1.0, 1.0f64].into_iter().enumerate() {
        let gap = 1e-3 * (1.0 + v * v / 100.0).sqrt();
        let [p, s] = [&proved, &sampled].map(|solid| solid.brep.edges[k].tolerance);
        assert!((p - 2.0 * gap).abs() < 0.02 * gap, "edge {k}: twice the proved gap {gap}: {p}");
        assert!((s - 3.0 * gap).abs() < 1e-6 * gap, "edge {k}: three times the measured gap {gap}: {s}");
    }
    let (body, _) = solidcore_ops::body::Body::from_record(&sampled.brep, false).unwrap();
    let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    let within = patch(1e-7, true);
    assert!(within.brep.edges.iter().all(|e| e.tolerance == 1e-5), "a gap of 1e-6 mm is within the file's 1e-5 mm");
}

/// A cubic rational spline with 101 control points 10 mm apart along a 1000 mm line, weights
/// alternating 1 and 0.9, on uniform knots over [0, 1]: its speed is about 1000, so a 5e-8 mm edge
/// spans 5e-11 of its parameter, which the kernel resolves, and its knots stay the file's bit for
/// bit. Its local bound is `3 · 1.9 · 50 / 0.9 / (3 / 98)`, about 1.0e4 (the box of the 6 points
/// each derivative term spans, 50 mm); the whole curve's box (1000 mm) would give 2.1e5, past the
/// threshold (5e4), and a 2^18 rescale it does not need. On [0, 1e-7] it is rescaled, exactly.
#[test]
fn a_rational_curve_that_resolves_its_edges_keeps_its_knots() {
    let n = 101;
    let homogeneous: Vec<[f64; 4]> = (0..n)
        .map(|i| {
            let w = if i % 2 == 0 { 1.0 } else { 0.9 };
            [w * 10.0 * f64::from(i), 0.0, 0.0, w]
        })
        .collect();
    let knots = |end: f64| -> Vec<f64> {
        let mut k = vec![0.0; 4];
        k.extend((1..98).map(|j| end * f64::from(j) / 98.0));
        k.extend([end; 4]);
        k
    };
    let curve = BCurve::RationalSpline { knots: knots(1.0), homogeneous: homogeneous.clone() };
    assert_eq!(super::resolvable(curve.clone()).unwrap(), curve);
    let fast = knots(1e-7);
    let BCurve::RationalSpline { knots: scaled, homogeneous: same } =
        super::resolvable(BCurve::RationalSpline { knots: fast.clone(), homogeneous: homogeneous.clone() }).unwrap()
    else {
        panic!("not a rational spline")
    };
    assert_eq!(same, homogeneous);
    let scale = scaled.last().unwrap() / 1e-7;
    assert_eq!(scale, det::powi(2f64, det::log2(scale).round() as i32), "{scale}");
    assert!(scaled.iter().zip(&fast).all(|(s, f)| *s == f * scale), "{scaled:?}");
}

/// A short terminal span on a nearly uniform rational spline must not inherit the
/// speed of the preceding long span. The last three controls are close together,
/// even though the support of the preceding derivative term extends into that span.
#[test]
fn a_short_rational_end_span_does_not_rescale_a_slow_curve() {
    let knots = vec![0.0, 0.0, 0.0, 0.5, 0.5, 0.5000000001, 0.5000000001, 0.5000000001];
    let homogeneous =
        vec![[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0], [2.0, 0.0, 0.0, 1.0], [2.0000000001, 0.0, 0.0, 1.0], [2.0000000002, 0.0, 0.0, 1.0]];
    let mut homogeneous = homogeneous;
    let w = 1.0 + 1e-12;
    homogeneous[4] = [2.0000000002 * w, 0.0, 0.0, w];
    let curve = BCurve::RationalSpline { knots: knots.clone(), homogeneous: homogeneous.clone() };
    assert_eq!(super::resolvable(curve.clone()).unwrap(), curve);

    // A genuinely fast rational span still needs a change of parameter.
    let mut fast = homogeneous;
    fast[3][0] = 2.1;
    fast[4][0] = 2.2;
    let BCurve::RationalSpline { knots: scaled, homogeneous: same } =
        super::resolvable(BCurve::RationalSpline { knots: knots.clone(), homogeneous: fast.clone() }).unwrap()
    else {
        panic!("not a rational spline")
    };
    assert_eq!(same, fast);
    let scale = scaled[5] / knots[5];
    assert!(scale > 1.0 && scaled.iter().zip(&knots).all(|(a, b)| *a == b * scale));
}

/// A rising weight can be factored about the lighter control. The old bound is
/// 5 / 0.00011, below the rescale threshold; using the heavier control would
/// give 7 / 0.00011 and unnecessarily change the file's knots.
#[test]
fn rising_and_falling_rational_weights_keep_resolvable_knots() {
    let knots = vec![0.0, 0.0, 0.00011, 0.00011];
    for homogeneous in [vec![[0.0, 0.0, 0.0, 1.0], [4.0, 0.0, 0.0, 4.0]], vec![[4.0, 0.0, 0.0, 4.0], [0.0, 0.0, 0.0, 1.0]]] {
        let curve = BCurve::RationalSpline { knots: knots.clone(), homogeneous };
        assert_eq!(super::resolvable(curve.clone()).unwrap(), curve);
    }
}

/// This quadratic is the line C(t) = (2t / 0.0001, 0, 0). Its speed is
/// exactly 20000. The previous bound used the whole control box twice and
/// reported 80000, needlessly rescaling the file's knots.
#[test]
fn a_uniform_rational_quadratic_keeps_its_resolvable_parameter() {
    let curve = BCurve::RationalSpline {
        knots: vec![0.0, 0.0, 0.0, 0.0001, 0.0001, 0.0001],
        homogeneous: vec![[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0], [2.0, 0.0, 0.0, 1.0]],
    };
    assert_eq!(super::resolvable(curve.clone()).unwrap(), curve);
}

/// A common weight cancels exactly, even when multiplying it by the span
/// would underflow. The two representations must be rescaled identically.
#[test]
fn a_tiny_common_weight_does_not_underflow_the_speed_bound() {
    let knots = vec![0.0, 0.0, 1e-25, 1e-25];
    let scaled = |w: f64| {
        let curve = BCurve::RationalSpline { knots: knots.clone(), homogeneous: vec![[0.0, 0.0, 0.0, w], [w, 0.0, 0.0, w]] };
        let BCurve::RationalSpline { knots, .. } = super::resolvable(curve).unwrap() else {
            panic!("not a rational spline");
        };
        knots
    };
    let unit = scaled(1.0);
    assert_ne!(unit, knots);
    assert_eq!(scaled(1e-300), unit);
}

/// Projecting these stored homogeneous coordinates to ordinary f64 Cartesian
/// points rounds their separation down to 5.96e-8. The exact separation is
/// (90000000.00000006 - 90000000) / 0.9, about 6.62e-8, so the speed exceeds
/// 5e4 and the knots must be rescaled.
#[test]
fn a_projected_rational_gap_includes_division_rounding() {
    let knots = vec![0.0, 0.0, 1.2e-12, 1.2e-12];
    let homogeneous = vec![[90000000.0, 0.0, 0.0, 0.9], [90000000.00000006, 0.0, 0.0, 0.9]];
    let BCurve::RationalSpline { knots: scaled, homogeneous: same } =
        super::resolvable(BCurve::RationalSpline { knots: knots.clone(), homogeneous: homogeneous.clone() }).unwrap()
    else {
        panic!("not a rational spline");
    };
    assert_eq!(same, homogeneous);
    assert!(scaled[2] > knots[2]);
}

/// A kernel that counts the pcurves it is asked for and makes none.
struct Counting(std::sync::atomic::AtomicUsize);

impl Trims for Counting {
    fn trims(&self, _: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Err("no trims".into())
    }
}

/// A 10 x 10 x 5 block whose top is a bilinear patch twisted 1 mm at one corner (so 525 mm3 under it) (not a plane),
/// its four top edges the straight lines between the block's own corners, and the patch's control
/// points `off` mm above them: the edges lie `off` mm off the patch's boundary.
fn block_with_a_twisted_patch(off: f64) -> p21::Exchange {
    block_under_a_patch([off; 4], [false; 4], false)
}

/// [`block_with_a_twisted_patch`] with the patch's corner `k` (the top edges' ends, in the order
/// (0, 0), (10, 0), (10, 10), (0, 10)) `offs[k]` mm above the block's, the top edge `i` (corner
/// `i` to `i + 1`) written from `i + 1` to `i` where `reversed[i]` (the patch's loop then runs
/// against it, its use `forward` false), and the patch's weights all 2 where `rational` (the same
/// surface, not a polynomial net). The patch is on (u, v) = (x / 10, y / 10): edge 0 is v = 0,
/// edge 1 is u = 1, edge 2 is v = 1 and edge 3 is u = 0.
fn block_under_a_patch(offs: [f64; 4], reversed: [bool; 4], rational: bool) -> p21::Exchange {
    block_with_a_wall_at(10.0, offs, reversed, rational)
}

/// [`block_under_a_patch`] with the plane of its wall at x = 10 at `wall` instead: that wall's four
/// edges stay at x = 10, so each lies off it by the whole of the difference.
fn block_with_a_wall_at(wall: f64, offs: [f64; 4], reversed: [bool; 4], rational: bool) -> p21::Exchange {
    let mut w = W::default();
    let top = [5.0, 5.0, 6.0, 5.0];
    let bottom: Vec<(u64, V)> =
        [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]].iter().map(|p| (w.vertex([p[0], p[1], 0.0]), [p[0], p[1], 0.0])).collect();
    let high: Vec<(u64, V)> =
        [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]].iter().zip(top).map(|(p, z)| (w.vertex([p[0], p[1], z]), [p[0], p[1], z])).collect();
    let edge = |w: &mut W, a: (u64, V), b: (u64, V)| w.line_edge(a, b, true, len3(sub3(b.1, a.1)));
    let low: Vec<u64> = (0..4).map(|i| edge(&mut w, bottom[i], bottom[(i + 1) % 4])).collect();
    let up: Vec<u64> = (0..4).map(|i| edge(&mut w, bottom[i], high[i])).collect();
    let rim: Vec<u64> =
        (0..4).map(|i| if reversed[i] { edge(&mut w, high[(i + 1) % 4], high[i]) } else { edge(&mut w, high[i], high[(i + 1) % 4]) }).collect();
    let face = |w: &mut W, uses: &[(u64, bool)], surface: u64| {
        let oes: Vec<u64> = uses.iter().map(|&(e, o)| w.oe(e, o)).collect();
        let bound = w.bound(&oes, true, true);
        w.face(&[bound], surface, true)
    };
    let floor = w.plane([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
    let walls = [
        w.plane([0.0; 3], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]),
        w.plane([wall, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        w.plane([0.0, 10.0, 0.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]),
        w.plane([0.0; 3], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ];
    let mut faces = vec![face(&mut w, &[(low[3], false), (low[2], false), (low[1], false), (low[0], false)], floor)];
    for i in 0..4 {
        // Along the bottom edge, up one corner, back along the top edge, down the other.
        faces.push(face(&mut w, &[(low[i], true), (up[(i + 1) % 4], true), (rim[i], reversed[i]), (up[i], false)], walls[i]));
    }
    // The patch's control points (i along u, that is x; j along v, that is y), `offs` above.
    let mut at = |k: usize| w.pt([high[k].1[0], high[k].1[1], high[k].1[2] + offs[k]]);
    let (p00, p01, p10, p11) = (at(0), at(3), at(1), at(2));
    let patch = if rational {
        w.add(format!(
            "(BOUNDED_SURFACE()B_SPLINE_SURFACE(1,1,((#{p00},#{p01}),(#{p10},#{p11})),.UNSPECIFIED.,.F.,.F.,.F.)\
             B_SPLINE_SURFACE_WITH_KNOTS((2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()\
             RATIONAL_B_SPLINE_SURFACE(((2.,2.),(2.,2.)))REPRESENTATION_ITEM('')SURFACE())"
        ))
    } else {
        w.add(format!(
            "B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#{p00},#{p01}),(#{p10},#{p11})),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.)"
        ))
    };
    faces.push(face(&mut w, &[(rim[0], !reversed[0]), (rim[1], !reversed[1]), (rim[2], !reversed[2]), (rim[3], !reversed[3])], patch));
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
    w.file_with_uncertainty(&[solid], 1e-5)
}

/// A whole spline patch whose four edges lie within a few micrometres of its boundary curves
/// (0, 20 and 75 micrometres, in a file that states 10) gets its pcurves from the closed form the
/// proved gap allows, with no call to the kernel, and the edges' tolerances cover the gap; a patch
/// whose edges stand 0.5 mm off it (past what a tolerance may be raised to) goes to the kernel.
#[test]
fn a_whole_spline_patch_with_edges_off_its_boundary_by_micrometres_needs_no_kernel() {
    for off in [0.0, 2e-5, 7.5e-5] {
        let ex = block_with_a_twisted_patch(off);
        let kernel = Counting(Default::default());
        let r = read_solids_with(&ex, &kernel);
        assert!(r.failures.is_empty(), "{off}: {:?}", r.failures);
        assert_eq!(kernel.0.load(std::sync::atomic::Ordering::Relaxed), 0, "{off}: the kernel was asked for pcurves");
        // And with no kernel at all.
        let s = one_solid(&ex);
        assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8], "{off}");
        // The top edges' tolerance covers the gap (with the margin that covers an analytic one).
        if off > 0.0 {
            let raised = s.brep.edges.iter().filter(|e| e.tolerance >= 3.0 * off).count();
            assert_eq!(raised, 4, "{off}: only the patch's four edges are raised");
        }
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
        let volume = body.mass_properties(1e-6).unwrap().volume;
        assert!((volume - 525.0).abs() < 0.05, "{off}: {volume}");
    }
    let ex = block_with_a_twisted_patch(0.5);
    let kernel = Counting(Default::default());
    let _ = read_solids_with(&ex, &kernel);
    assert!(kernel.0.load(std::sync::atomic::Ordering::Relaxed) > 0, "past the cap, the kernel is asked");
}

/// A loft between the circle of radius `r[0]` at z = 0 and the one of radius `r[1]` at `height`,
/// as an exporter writes one between two circles whose points are not matched evenly: 32 steps
/// of 11.25 degrees round, in each of which first the lower rim turns by the step less `slow` while
/// the upper turns by `slow` (radians), then the upper by the step less `slow` and the lower by
/// `slow`. Every span is an exact quadratic arc on either rim, ruled across (each point of the face
/// lies on the segment between the two rims' points at its u, whatever their weights). Four faces
/// of a quarter each, the rims written as their nets' own rational splines, and two flat caps.
/// With `split`, a face for every span instead of every sixteen.
fn staggered_loft(r: [f64; 2], height: f64, slow: f64, split: bool) -> p21::Exchange {
    const SPANS: usize = 64;
    let step = TAU / 32.0;
    // Each rim's angle at the knots, exact at every whole step.
    let angle = |side: usize, k: usize| {
        let turned = (k / 2) as f64 * step;
        if k.is_multiple_of(2) { turned } else { turned + if side == 0 { step - slow } else { slow } }
    };
    let z = [0.0, height];
    let on = |side: usize, radius: f64, a: f64| [radius * det::cos(a), radius * det::sin(a), z[side]];
    let mut w = W::default();
    let per_face = if split { 1 } else { SPANS / 4 };
    let faces = SPANS / per_face;
    // A rim's points and weights over a face's spans; the last face ends on the first's start.
    let net = |side: usize, face: usize| -> Vec<(V, f64)> {
        let mut out = Vec::new();
        for k in face * per_face..(face + 1) * per_face {
            let (a, b) = (angle(side, k), angle(side, k + 1));
            if out.is_empty() {
                out.push((on(side, r[side], a), 1.0));
            }
            let half = 0.5 * (b - a);
            out.push((on(side, r[side] / det::cos(half), 0.5 * (a + b)), det::cos(half)));
            out.push((on(side, r[side], if k + 1 == SPANS { 0.0 } else { b }), 1.0));
        }
        out
    };
    let multiplicities = (0..=per_face).map(|i| if i == 0 || i == per_face { "3" } else { "2" }).collect::<Vec<_>>().join(",");
    let knots = (0..=per_face).map(|i| real(i as f64)).collect::<Vec<_>>().join(",");
    let corners: [Vec<(u64, V)>; 2] = [0, 1].map(|side| {
        (0..faces)
            .map(|f| {
                let p = net(side, f)[0].0;
                (w.vertex(p), p)
            })
            .collect()
    });
    let rulings: Vec<u64> =
        (0..faces).map(|f| w.line_edge(corners[0][f], corners[1][f], true, len3(sub3(corners[1][f].1, corners[0][f].1)))).collect();
    let mut rims = [Vec::new(), Vec::new()];
    let mut surfaces = Vec::new();
    for f in 0..faces {
        let nets = [net(0, f), net(1, f)];
        for side in 0..2 {
            let points: Vec<u64> = nets[side].iter().map(|(p, _)| w.pt(*p)).collect();
            let weights = nets[side].iter().map(|(_, x)| real(*x)).collect::<Vec<_>>().join(",");
            let curve = w.add(format!(
                "(BOUNDED_CURVE()B_SPLINE_CURVE(2,({}),.UNSPECIFIED.,.F.,.F.)B_SPLINE_CURVE_WITH_KNOTS(({multiplicities}),({knots}),.UNSPECIFIED.)CURVE()GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_CURVE(({weights}))REPRESENTATION_ITEM(''))",
                list(&points)
            ));
            rims[side].push(w.add(format!("EDGE_CURVE('',#{},#{},#{curve},.T.)", corners[side][f].0, corners[side][(f + 1) % faces].0)));
        }
        let (mut rows, mut weights) = (Vec::new(), Vec::new());
        for (a, b) in nets[0].iter().zip(&nets[1]) {
            rows.push(format!("(#{},#{})", w.pt(a.0), w.pt(b.0)));
            weights.push(format!("({},{})", real(a.1), real(b.1)));
        }
        surfaces.push(w.add(format!(
            "(BOUNDED_SURFACE()B_SPLINE_SURFACE(2,1,({}),.UNSPECIFIED.,.F.,.F.,.F.)B_SPLINE_SURFACE_WITH_KNOTS(({multiplicities}),(2,2),({knots}),(0.,1.),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({}))REPRESENTATION_ITEM('')SURFACE())",
            rows.join(","),
            weights.join(",")
        )));
    }
    let mut shell = Vec::new();
    for f in 0..faces {
        let uses = [(rims[0][f], true), (rulings[(f + 1) % faces], true), (rims[1][f], false), (rulings[f], false)];
        let oes: Vec<u64> = uses.iter().map(|&(e, o)| w.oe(e, o)).collect();
        let bound = w.bound(&oes, true, true);
        shell.push(w.face(&[bound], surfaces[f], true));
    }
    for side in 0..2 {
        let up = side == 1;
        let mut oes: Vec<u64> = rims[side].iter().map(|&e| w.oe(e, up)).collect();
        if !up {
            oes.reverse();
        }
        let bound = w.bound(&oes, true, true);
        let plane = w.plane([0.0, 0.0, z[side]], [0.0, 0.0, if up { 1.0 } else { -1.0 }], [1.0, 0.0, 0.0]);
        shell.push(w.face(&[bound], plane, true));
    }
    let shell = closed_shell(&mut w, &shell);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('loft',#{shell})"));
    w.file(&[solid])
}

/// #33440: a loft's ruled faces, whose nets write their round rims as arcs of 11.25 degrees and of
/// 5e-6 rad in turn. The rims are read as circles, which run at another pace than the nets, and the
/// faces' pcurves along them are exact all the same: no kernel is asked for one (SMLib's fit was
/// 0.79 mm off on two of the issue's four faces, which were left out). The solid is closed, and so
/// is the same loft written with a face for every span, with the same volume.
///
/// The volume. At height s H the section is the curve `(1 - s) B0(u) + s B1(u)`, whose area is
/// `(1 - s)^2 π r0^2 + s^2 π r1^2 + 2 s (1 - s) A`, `A = r0 r1 / 2 ∮ cos(θ0 - θ1) (dθ0 + dθ1) / 2`
/// the mixed area of the two circles as they are matched, so `V = H / 3 (π r0^2 + π r1^2 + A)`.
/// With `d = step - 2 slow` the lag `θ0 - θ1` runs from 0 to `d` and back in each of the 32 steps:
/// `dθ0 + dθ1` is `|d(θ0 - θ1)|` plus twice the slower rim's turn, so the integral over a step is
/// `2 sin d + 4 slow c`, `c` in `[cos d, 1]`: known to `4 slow (1 - cos d)`, under 1e-6 of it.
#[test]
fn a_loft_whose_nets_write_their_round_rims_as_uneven_arcs_is_read_with_no_kernel() {
    let (r, height, slow) = ([40.0, 30.0], 3500.0, 5e-6);
    let d = TAU / 32.0 - 2.0 * slow;
    let volume = |c: f64| {
        let mixed = 0.5 * r[0] * r[1] * 0.5 * 32.0 * (2.0 * det::sin(d) + 4.0 * slow * c);
        height / 3.0 * (PI * r[0] * r[0] + PI * r[1] * r[1] + mixed)
    };
    let (least, most) = (volume(det::cos(d)), volume(1.0));
    for (split, faces) in [(false, 6), (true, 66)] {
        let ex = staggered_loft(r, height, slow, split);
        let kernel = Counting(Default::default());
        let read = read_solids_with(&ex, &kernel);
        assert!(read.failures.is_empty(), "split {split}: {:?}", read.failures);
        assert_eq!(kernel.0.load(std::sync::atomic::Ordering::Relaxed), 0, "split {split}: the kernel was asked for pcurves");
        let s = one_solid(&ex);
        assert!(!s.sheet, "split {split}: a closed solid");
        assert_eq!(s.brep.faces.len(), faces);
        assert!(s.brep.edges.iter().all(|e| e.tolerance <= 1e-7), "split {split}: no edge's tolerance is raised to hide a gap");
        // As read, with nothing healed.
        let (body, _) = solidcore_ops::Body::from_record(&s.brep, true).unwrap();
        // Nothing but the file's own creases: a ruled face turns by an edge at its nets' knots,
        // where the rim that moved stops, and only a face of several spans holds such a knot.
        let check = body.check(solidcore_ops::CheckLevel::All).unwrap();
        let creases = check.text.matches("SmSurface::Test #4 Bad Surf Discontinuity").count();
        assert_eq!([check.failures, creases], [if split { 0 } else { 4 }; 2], "split {split}: {check:?}");
        let got = body.mass_properties(1e-9).unwrap().volume;
        assert!(got > least * (1.0 - 1e-8) && got < most * (1.0 + 1e-8), "split {split}: {got}, not in [{least}, {most}]");
    }
}

/// A kernel standing in for SMLib on [`block_under_a_patch`]'s patch, which is on (u, v) =
/// (x / 10, y / 10): each pcurve it is asked for is the straight line between those of its edge's
/// ends, and it counts them.
struct OnPatch(std::sync::atomic::AtomicUsize);

impl Trims for OnPatch {
    fn trims(&self, face: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
        let mut out = Vec::new();
        for l in &face.loops {
            let mut pcs = Vec::new();
            for u in l {
                if let Some(pc) = &u.pcurve {
                    pcs.push(pc.clone());
                    continue;
                }
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let e = face.edges.get(u.edge as usize).ok_or("edge")?;
                let eval = CurveEval::new(e.nurbs.unwrap_or(e.curve)).map_err(|m| m.to_string())?;
                let [t0, t1] = e.interval;
                // The one curved edge written here ([`Run::Bulge`]): u = 0.8 t (1 - t), v = 1 - t.
                if matches!(e.curve, BCurve::Spline { .. }) {
                    pcs.push(Curve2::Spline { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], points: vec![[0.0, 1.0], [0.4, 0.5], [0.0, 0.0]] });
                    continue;
                }
                let at = |t: f64| eval.point(t).map(|p| [p.x / 10.0, p.y / 10.0]).ok_or("a point");
                pcs.push(Curve2::Spline { knots: vec![t0, t0, t1, t1], points: vec![at(t0)?, at(t1)?] });
            }
            out.push(pcs);
        }
        Ok(out)
    }
}

/// The patch face's loop of [`block_under_a_patch`], each use's edge, whether it runs forward and
/// the two ends of its pcurve; each pcurve is the straight line between the (u, v) of its edge's
/// ends, along one of the patch's four boundaries (u or v 0 or 1). Returns the boundaries, as
/// (the constant coordinate, 0 for u and 1 for v, and its value), and how many uses run against their edge.
fn patch_lines(b: &Brep) -> (Vec<(usize, f64)>, usize) {
    let face = b.faces.iter().find(|f| matches!(f.surface, BSurface::Spline { .. } | BSurface::RationalSpline { .. })).expect("the patch face");
    let Loop::Edges { edges } = &face.loops[0] else { panic!("an edge loop") };
    assert_eq!(edges.len(), 4);
    let (mut sides, mut against) = (Vec::new(), 0);
    for u in edges {
        let Curve2::Spline { knots, points } = &*u.pcurve else { panic!("{:?}", u.pcurve) };
        let e = &b.edges[u.edge as usize];
        let uv = |v: u32| [b.vertices[v as usize].point[0] / 10.0, b.vertices[v as usize].point[1] / 10.0];
        // Between its edge's ends: exactly where the proof gave the line, or (where the tolerance
        // already took it) where the closed form projects them, a few parts in 10⁶ off.
        for (got, want) in points.iter().zip([uv(e.vertices[0]), uv(e.vertices[1])]) {
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-5), "a straight line between its edge's ends: {points:?}");
        }
        assert_eq!(knots, &vec![e.interval[0], e.interval[0], e.interval[1], e.interval[1]]);
        // The coordinate that does not change along it: v where u runs, else u.
        let fixed = usize::from((points[0][0] - points[1][0]).abs() > 0.5);
        assert!((points[0][fixed] - points[1][fixed]).abs() < 1e-5, "constant along its side");
        let value = points[0][fixed].round();
        assert!((points[0][fixed] - value).abs() < 1e-5 && (value == 0.0 || value == 1.0), "on a boundary: {value}");
        sides.push((fixed, value));
        against += usize::from(!u.forward);
    }
    sides.sort_by(|a, c| a.partial_cmp(c).unwrap());
    (sides, against)
}

/// Every one of a whole patch's four boundaries gets its straight line with no call to the kernel:
/// edge 0 is v = 0, edge 1 u = 1 (the u maximum), edge 2 v = 1 (the v maximum) and edge 3 u = 0,
/// whichever way each edge is written against the patch's loop (a use that runs against its edge
/// has the pcurve of the edge's own direction, `forward` false).
#[test]
fn every_boundary_of_a_whole_patch_gets_its_line_whichever_way_its_edge_runs() {
    for reversed in [[false; 4], [true; 4], [true, false, true, false], [false, true, false, true], [false, false, true, true]] {
        let ex = block_under_a_patch([2e-5; 4], reversed, false);
        let kernel = OnPatch(Default::default());
        let r = read_solids_with(&ex, &kernel);
        assert!(r.failures.is_empty(), "{reversed:?}: {:?}", r.failures);
        assert_eq!(kernel.0.load(std::sync::atomic::Ordering::Relaxed), 0, "{reversed:?}: the kernel was asked for pcurves");
        let s = one_solid(&ex);
        assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8], "{reversed:?}");
        let (sides, against) = patch_lines(&s.brep);
        // u = 0, u = 1, v = 0, v = 1.
        assert_eq!(sides, [(0, 0.0), (0, 1.0), (1, 0.0), (1, 1.0)], "{reversed:?}: one use on each boundary");
        // A use runs against its edge where the file wrote the edge the other way round.
        let wrong = reversed.iter().filter(|r| **r).count();
        assert!(against == wrong || against == 4 - wrong, "{reversed:?}: {against} uses against their edges");
        let raised = s.brep.edges.iter().filter(|e| e.tolerance >= 3.0 * 2e-5).count();
        assert_eq!(raised, 4, "{reversed:?}: the patch's four edges are covered");
    }
}

/// A face whose adjacent edges lie on boundaries with different gaps (0, 20 and 75 micrometres at
/// the corners) raises each edge to three times its own gap and each vertex to the largest of the
/// edges that meet it, covering the shared corner of two raised edges by the larger; the solid is
/// closed, the kernel is asked for nothing, and the block's other vertices are not touched. A
/// corner also lies its own gap off the patch, the patch's corner control point standing that far
/// above it, and the record check holds a vertex's gap from a face to a quarter of its tolerance
/// (tangency-labs/solidcore#3508): a corner whose own gap is past a quarter of what its edges give
/// it (the 75 micrometre one, 3 x 75 from its edges) covers it, with at most 6 times its gap
/// (`CHECKED_GAP_FACTOR` x `VERTEX_GAP_MARGIN`).
#[test]
fn vertices_shared_by_raised_boundary_edges_hold_the_larger_tolerance() {
    let offs = [0.0, 2e-5, 7.5e-5, 0.0];
    let ex = block_under_a_patch(offs, [false; 4], false);
    let kernel = OnPatch(Default::default());
    let r = read_solids_with(&ex, &kernel);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(kernel.0.load(std::sync::atomic::Ordering::Relaxed), 0);
    let s = one_solid(&ex);
    assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8]);
    let b = &s.brep;
    let tolerance_at = |p: V| b.vertices.iter().find(|v| v.point == p).map(|v| v.tolerance).expect("a vertex");
    // The edge from corner i to i + 1 stands off the patch by the larger of its two corners'.
    let gap = |i: usize| offs[i].max(offs[(i + 1) % 4]);
    let corners = [[0.0, 0.0, 5.0], [10.0, 0.0, 5.0], [10.0, 10.0, 6.0], [0.0, 10.0, 5.0]];
    use crate::assembly::{CHECKED_GAP_FACTOR, VERTEX_GAP_MARGIN};
    for (k, c) in corners.iter().enumerate() {
        let wanted = 3.0 * gap(k).max(gap((k + 3) % 4));
        let own = CHECKED_GAP_FACTOR * VERTEX_GAP_MARGIN * offs[k];
        let got = tolerance_at(*c);
        assert!(got >= wanted * (1.0 - 1e-9) && got <= wanted.max(own) * 1.01, "corner {k}: {got} for edges standing off by {wanted}");
        // The check holds the corner's own gap from the patch to a quarter of its tolerance.
        assert!(got > CHECKED_GAP_FACTOR * offs[k], "corner {k}: {got} for a corner {} off the patch", offs[k]);
    }
    for p in [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0]] {
        assert!(tolerance_at(p) < 2e-5, "{p:?}: {}", tolerance_at(p));
    }
    // The edge between two corners that stand 0 off is not raised past the file's.
    let flat = b.edges.iter().filter(|e| e.tolerance < 2e-5).count();
    assert!(flat >= 9, "{flat}: the edges not on the patch's boundaries keep the file's tolerance, as the edge between the 0 corners");
    let (body, _) = solidcore_ops::body::Body::from_record(b, false).unwrap();
    let volume = body.mass_properties(1e-6).unwrap().volume;
    assert!((volume - 525.0).abs() < 0.05, "{volume}");
}

/// #19756: the note on edges off their faces gives the gap itself, not the tolerance that covers
/// it with a margin, and where the widest is. The kernel's check takes no edge tolerance of 1000
/// times the body's or more (`LARGE_SMALL_SIZE_RATIO`), and the record has three times the gap
/// (`SURFACE_GAP_MARGIN`), so in a file that states 1e-5 mm the check refuses it from a gap of
/// 1000 / 3 x 1e-5 = 0.0033333 mm: 0.0033 mm is just below (tolerance 0.0099 mm, under the limit
/// of 0.01) and 0.00337 mm just above (0.01011 mm). The note says the same on both sides: that a
/// part is refused, and what to do then, is for the check's caller to say (#37379). 5e-6 mm is
/// under the stated 1e-5 mm and noted all the same, as three times it is over: the note must not
/// say that the gap is more than the file states. The plane of the block's wall at x = 10 stands
/// the whole gap off the wall's four edges.
#[test]
fn the_note_on_edges_off_their_faces_gives_the_gap_and_leaves_the_verdict_to_the_check() {
    let relative = "Edge tolerance relative to brep tolerance";
    for (off, held) in [(5e-6, true), (7.5e-5, true), (0.0033, true), (0.00337, false), (0.02, false)] {
        let s = one_solid(&block_with_a_wall_at(10.0 + off, [0.0; 4], [false; 4], false));
        let note = s.notes.iter().find(|n| n.contains("edges lie off their faces' surfaces")).unwrap_or_else(|| panic!("{off}: {:?}", s.notes));
        assert!(note.starts_with("4 edges lie off their faces' surfaces (up to "), "{note}");
        let gap: f64 = note.split("(up to ").nth(1).and_then(|t| t.split(" mm").next()).unwrap().parse().unwrap();
        assert!(gap >= off * 0.999 && gap <= off * 1.01, "the gap of {off} mm, not its tolerance: {note}");
        assert!(note.contains("the edge from (10.000, 0.000, 0.000) to (10.000, 10.000, 0.000)"), "an edge of the wall: {note}");
        assert!(note.ends_with("): their tolerances cover the gaps"), "no verdict on the part: {note}");
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, true).unwrap();
        let check = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(!held || check.is_valid(), "{off}: {check}");
        let report = check.to_string();
        assert_eq!(report.contains(relative), !held, "{off}: {report}");
    }
}

/// tangency-labs/solidcraft#38418: a trim the kernel attaches raises an edge to four times its gap in
/// the record, and the check refuses an edge of 1000 times the body's tolerance. In a file that
/// states 1e-5 mm that is a gap of 0.0025 mm, though the edge as read, three times its gap, is taken
/// up to 0.00333 mm. Between the two the body is given the tolerance its loosest edge needs, 1.02 x
/// 4 x gap / 1000; below and above it keeps the file's.
#[test]
fn a_body_with_edges_too_loose_for_a_trim_is_given_the_tolerance_they_need() {
    for (off, needs) in [(0.0024, None), (0.0026, Some(1.0608e-5)), (0.0033, Some(1.3464e-5)), (0.00337, None)] {
        let s = one_solid(&block_with_a_wall_at(10.0 + off, [0.0; 4], [false; 4], false));
        let got = s.brep.tolerance;
        let wanted = needs.unwrap_or(1e-5);
        assert!((got - wanted).abs() <= 0.011 * wanted, "{off}: {got} against {wanted}");
        if needs.is_none() {
            assert!((got - 1e-5).abs() < 1e-18, "{off}: {got}");
        }
        assert!(s.brep.edges.iter().all(|e| e.tolerance >= got) && s.brep.vertices.iter().all(|v| v.tolerance >= got), "{off}");
    }
}

/// One edge of a [`patch_sheet`]'s loop: the line between two points on the patch, or the curved
/// edge from (0, 10, 5) to (0, 0, 5) that bulges 2 mm in x: the patch's own curve u = 0.8 t (1 - t),
/// v = 1 - t, exactly (a cubic).
enum Run {
    Line(V, V),
    Bulge,
}

/// A sheet of one face on the twisted patch of [`block_under_a_patch`], (x, y, z) = (10 u, 10 v,
/// 5 + u v) with its control points `off` mm above, whose loops (the first the outer one) are `loops`.
fn patch_sheet(off: f64, loops: &[Vec<Run>]) -> p21::Exchange {
    let mut w = W::default();
    let model = patch_model(&mut w, off, loops);
    w.file_with_uncertainty(&[model], 1e-5)
}

/// The surface model of a [`patch_sheet`], written into `w`.
fn patch_model(w: &mut W, off: f64, loops: &[Vec<Run>]) -> u64 {
    let mut vertices: Vec<(V, u64)> = Vec::new();
    let mut vertex = |w: &mut W, p: V| -> (u64, V) {
        if let Some((_, id)) = vertices.iter().find(|(q, _)| *q == p) {
            return (*id, p);
        }
        let id = w.vertex(p);
        vertices.push((p, id));
        (id, p)
    };
    let mut bounds = Vec::new();
    for (i, l) in loops.iter().enumerate() {
        let mut oes = Vec::new();
        for run in l {
            let e = match run {
                Run::Line(a, b) => {
                    let (va, vb) = (vertex(w, *a), vertex(w, *b));
                    w.line_edge(va, vb, true, len3(sub3(*b, *a)))
                }
                Run::Bulge => {
                    let (va, vb) = (vertex(w, [0.0, 10.0, 5.0]), vertex(w, [0.0, 0.0, 5.0]));
                    let poles = [[0.0, 10.0, 5.0], [8.0 / 3.0, 20.0 / 3.0, 5.0 + 0.8 / 3.0], [8.0 / 3.0, 10.0 / 3.0, 5.0], [0.0, 0.0, 5.0]];
                    let ids: Vec<u64> = poles.iter().map(|p| w.pt(*p)).collect();
                    let c = w.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.)", list(&ids)));
                    w.add(format!("EDGE_CURVE('',#{},#{},#{c},.T.)", va.0, vb.0))
                }
            };
            oes.push(w.oe(e, true));
        }
        bounds.push(w.bound(&oes, i == 0, true));
    }
    let mut at = |x: f64, y: f64, z: f64| w.pt([x, y, z + off]);
    let (p00, p01, p10, p11) = (at(0.0, 0.0, 5.0), at(0.0, 10.0, 5.0), at(10.0, 0.0, 5.0), at(10.0, 10.0, 6.0));
    let patch = w.add(format!(
        "B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#{p00},#{p01}),(#{p10},#{p11})),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.)"
    ));
    let face = w.face(&bounds, patch, true);
    let open = w.add(format!("OPEN_SHELL('',(#{face}))"));
    w.add(format!("SHELL_BASED_SURFACE_MODEL('patch',(#{open}))"))
}

/// The four corners of [`patch_sheet`]'s patch, counter-clockwise in (u, v).
const PATCH_CORNERS: [V; 4] = [[0.0, 0.0, 5.0], [10.0, 0.0, 5.0], [10.0, 10.0, 6.0], [0.0, 10.0, 5.0]];

/// The patch's four sides, each a line between two corners.
fn patch_sides() -> Vec<Run> {
    (0..4).map(|k| Run::Line(PATCH_CORNERS[k], PATCH_CORNERS[(k + 1) % 4])).collect()
}

/// A sheet read with the stand-in kernel: its brep, and the number of pcurves the kernel made. How
/// many edges the proof of a boundary raised to three times their gap (to `off`'s 3 times, to a
/// hair): the raise the importer makes for the proof, and for the kernel's own measure of a gap
/// past half the file's tolerance (solidcore#3388).
fn read_sheet(ex: &p21::Exchange, off: f64) -> (Brep, usize, usize) {
    let kernel = OnPatch(Default::default());
    let r = read_solids_with(ex, &kernel);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    let b = r.solids.into_iter().next().expect("a sheet").brep;
    let raised = b.edges.iter().filter(|e| e.tolerance >= 3.0 * off && e.tolerance <= 3.0 * off * 1.001).count();
    (b, kernel.0.load(std::sync::atomic::Ordering::Relaxed), raised)
}

/// The caller's fuel and "Certify geometry" hold on every thread the solids are read on: a
/// [`Trims`] asked there for a pcurve sees them, as it does on the calling thread.
#[test]
fn solids_read_on_several_threads_are_read_under_the_callers_settings() {
    use solidcore_ops::fuel::{self, Fuel};
    use solidcore_ops::session::{certifies, certifying};
    struct Seen(OnPatch, std::sync::Mutex<Vec<(std::thread::ThreadId, bool, Fuel)>>);
    impl Trims for Seen {
        fn trims(&self, face: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
            self.1.lock().unwrap().push((std::thread::current().id(), certifies(), fuel::current()));
            self.0.trims(face)
        }
    }
    let mut w = W::default();
    let models: Vec<u64> = (0..6)
        .map(|_| {
            let mut trimmed: Vec<Run> = patch_sides().into_iter().take(3).collect();
            trimmed.push(Run::Bulge);
            patch_model(&mut w, 2e-5, &[trimmed])
        })
        .collect();
    let ex = w.file_with_uncertainty(&models, 1e-5);
    let here = std::thread::current().id();
    for (certify, limit) in [(false, Fuel::Limit(1 << 40)), (true, Fuel::Times(3))] {
        let read = |threads| {
            let seen = Seen(OnPatch(Default::default()), std::sync::Mutex::default());
            let solids = certifying(certify, || fuel::within(limit, || read_solids_in(&ex, Some(&seen), threads, MAX_FILE_FACES)));
            assert_eq!((solids.solids.len(), solids.failures.len()), (models.len(), 0), "{:?}", solids.failures);
            (format!("{solids:?}"), seen.1.into_inner().unwrap())
        };
        let ((one, on_one), (several, on_several)) = (read(1), read(4));
        assert_eq!(several, one);
        assert_eq!((on_one.len(), on_several.len()), (models.len(), models.len()), "each sheet asks once");
        for (thread, certified, fuel) in on_one.iter().chain(&on_several) {
            assert_eq!((*certified, *fuel), (certify, limit), "{thread:?}");
        }
        assert!(on_one.iter().all(|s| s.0 == here));
        #[cfg(not(target_arch = "wasm32"))]
        assert!(on_several.iter().all(|s| s.0 != here), "read on the threads");
    }
}

/// A face is raised for the proof only as a whole patch: exactly one loop of four uses on the
/// patch's four sides. The whole patch is (no kernel, its four edges covered); three sides of it
/// with a fourth that bulges 2 mm into the patch is not, and neither is a face of its four sides
/// with a hole, or a face of two sides and a curve across: the kernel is asked for every use's
/// pcurve, none taken in closed form at a proof's raise. (The tolerance does not tell the two
/// apart: since solidcore#3388 the kernel's measured gap, 2e-5 mm here, past half the file's
/// 1e-5, is covered at three times too, so that the record check, which takes half, passes.)
#[test]
fn a_boundary_gap_is_covered_only_where_the_face_is_the_whole_patch() {
    let off = 2e-5;
    let (b, calls, raised) = read_sheet(&patch_sheet(off, &[patch_sides()]), off);
    assert_eq!((calls, raised, b.edges.len()), (0, 4, 4), "the whole patch: no kernel, four edges covered");

    // Three sides and a fourth 2 mm inside the patch at its middle.
    let mut trimmed: Vec<Run> = patch_sides().into_iter().take(3).collect();
    trimmed.push(Run::Bulge);
    let (_, calls, _) = read_sheet(&patch_sheet(off, &[trimmed]), off);
    assert_eq!(calls, 4, "the kernel makes every pcurve of a trimmed face");

    // The four sides and a hole of straight lines on the patch, clockwise about its middle.
    let hole = [[4.0, 4.0, 5.16], [4.0, 6.0, 5.24], [6.0, 6.0, 5.36], [6.0, 4.0, 5.24]];
    let inner = (0..4).map(|k| Run::Line(hole[k], hole[(k + 1) % 4])).collect();
    let (_, calls, _) = read_sheet(&patch_sheet(off, &[patch_sides(), inner]), off);
    assert_eq!(calls, 8, "a face with a hole is not the whole patch");

    // Two sides whole and a diagonal across: three uses.
    let triangle = vec![
        Run::Line(PATCH_CORNERS[0], PATCH_CORNERS[1]),
        Run::Line(PATCH_CORNERS[1], PATCH_CORNERS[2]),
        Run::Line(PATCH_CORNERS[2], PATCH_CORNERS[0]),
    ];
    let (_, calls, _) = read_sheet(&patch_sheet(off, &[triangle]), off);
    assert_eq!(calls, 3, "three uses are no whole patch");
}

/// A face that does not qualify is read as it was: a patch whose edges stand 0.5 mm off its
/// boundary (past what a tolerance may be raised to) takes its pcurves from the kernel, exactly as
/// the kernel makes them, and its edges' tolerance is the one the measured gap of those pcurves
/// gives (1.5 times it: three times would pass [`MAX_TOLERANCE`](crate::assembly::MAX_TOLERANCE)),
/// with no raise for a proof that did not hold. A rational patch (weights 2, the same surface) is
/// no polynomial net: its pcurves are the kernel's too, with the tolerance their measured gap
/// gives; and with no kernel neither is read.
#[test]
fn a_patch_that_does_not_qualify_is_read_as_before() {
    let far = block_with_a_twisted_patch(0.5);
    let kernel = OnPatch(Default::default());
    let r = read_solids_with(&far, &kernel);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(kernel.0.load(std::sync::atomic::Ordering::Relaxed), 4, "the kernel made the patch's four pcurves");
    let s = &r.solids[0];
    let (sides, _) = patch_lines(&s.brep);
    assert_eq!(sides.len(), 4);
    let top: Vec<f64> = s.brep.edges.iter().filter(|e| e.tolerance > 1e-4).map(|e| e.tolerance).collect();
    assert_eq!(top.len(), 4);
    assert!(top.iter().all(|t| (t - 0.75).abs() < 1e-9), "{top:?}: 1.5 times the 0.5 mm the pcurves are measured off");
    assert!(!read_solids(&far).failures.is_empty(), "no kernel, no pcurves");

    // A rational patch, as a polynomial one (the same surface) 20 micrometres off the edges: no
    // closed form takes the line at the file's tolerance, so the kernel makes the pcurves, and
    // the raise proves their gap (#17740).
    let rational = block_under_a_patch([2e-5; 4], [false; 4], true);
    let kernel = OnPatch(Default::default());
    let r = read_solids_with(&rational, &kernel);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(kernel.0.load(std::sync::atomic::Ordering::Relaxed), 4, "a rational patch goes to the kernel");
    let s = &r.solids[0];
    assert_eq!(patch_lines(&s.brep).0.len(), 4);
    let top: Vec<f64> = s.brep.edges.iter().filter(|e| e.tolerance > 2e-5).map(|e| e.tolerance).collect();
    assert_eq!(top.len(), 4);
    // solidcore#3388: the kernel's 20 micrometre gap is past half the file's 10, so it is covered,
    // and the record check, which takes half, passes. #17740: the gap is proved at every
    // parameter, so the tolerance is twice the bound: at least twice the gap, and at most twice
    // the gap with the bisection's closing allowance (a thousandth of it, plus its floor, a
    // hundredth of the file's 1e-5 mm, `GAP_PROOF_FLOOR`).
    let most = 2.0 * (2e-5 * (1.0 + 1e-3) + 1e-2 * 1e-5);
    assert!(top.iter().all(|t| (4e-5..=most).contains(t)), "{top:?}: twice the 20 micrometres the pcurves are proved off");
    assert!(!read_solids(&rational).failures.is_empty(), "no kernel, no pcurves");
    // The same gap on a polynomial patch is proved: no kernel, and 3 times the gap.
    let proved = block_under_a_patch([2e-5; 4], [false; 4], false);
    let kernel = OnPatch(Default::default());
    assert!(read_solids_with(&proved, &kernel).failures.is_empty());
    assert_eq!(kernel.0.load(std::sync::atomic::Ordering::Relaxed), 0);
}

/// A pcurve kernel that must not be asked: it counts its calls and refuses them.
struct RefusedTrims(std::sync::atomic::AtomicUsize);

impl Trims for RefusedTrims {
    fn trims(&self, _: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Err("the pcurve kernel was asked".into())
    }
}

/// A 20 mm cube whose 12 edges and 8 corners are rounded with conics (rho 0.4, radius 3 mm): 6
/// planes, 12 rational quadratic strips and 8 corner patches (a biquadratic net with one side
/// collapsed to a point). Its 48 edges are curves of their own, the conic ones 30 nm off the
/// boundary of the patch they bound, and the file carries no pcurves. Every face is read in
/// closed form: the planes' own, and the strips' and corners' as the straight lines along their
/// boundary curves, with the kernel never asked. (Before rational patches had the proof, 20
/// of the 26 faces went to the kernel, 1.4 to 4 s in all.)
#[test]
fn a_cube_with_conic_rounded_edges_and_corners_is_read_without_the_pcurve_kernel() {
    let ex = p21::parse(include_str!("../tests/fixtures/rounded-cube-conic-corners.step")).unwrap();
    let trims = RefusedTrims(std::sync::atomic::AtomicUsize::new(0));
    let read = read_solids_with(&ex, &trims);
    assert!(read.failures.is_empty(), "{:?}", read.failures);
    assert_eq!(read.solids.len(), 1);
    let s = &read.solids[0];
    assert!(!s.sheet);
    assert_eq!(s.brep.faces.len(), 26);
    assert_eq!(s.brep.edges.len(), 48);
    assert_eq!(trims.0.load(std::sync::atomic::Ordering::Relaxed), 0, "the kernel was asked");
    // The edges the proof covered hold their gap: raised past 30 nm, and still within a micrometre.
    let raised = s.brep.edges.iter().filter(|e| e.tolerance > 3e-5).count();
    assert!(raised >= 24, "{raised} edges raised");
    assert!(s.brep.edges.iter().all(|e| e.tolerance < 1e-3));
}

/// A 40 x 10 mm block whose top is one ruled spline patch (cubic along, 40 poles), the two long
/// edges of which are separate splines refitted through points of the patch's own boundary at a
/// warped pace (`make_ruled_patch_fixture.py --poles 40 --period 20 --edge-warp 0.006`): they lie
/// on the boundary to a few micrometres but are 0.16 mm from it at equal parameter, so no
/// straight line in (u, v) is their pcurve. The reader gives each the line along the boundary at
/// the edge's own pace, with the pcurve kernel never asked, and holds the edges' tolerance to the
/// geometric gap, not the parametric one.
#[test]
fn an_edge_refitted_at_its_own_pace_along_a_patch_boundary_is_read_without_the_pcurve_kernel() {
    let ex = p21::parse(include_str!("../tests/fixtures/ruled-spline-patch-reparametrised.step")).unwrap();
    let trims = RefusedTrims(std::sync::atomic::AtomicUsize::new(0));
    let read = read_solids_with(&ex, &trims);
    assert!(read.failures.is_empty(), "{:?}", read.failures);
    assert_eq!(read.solids.len(), 1);
    let s = &read.solids[0];
    assert!(!s.sheet);
    assert_eq!(s.brep.faces.len(), 6);
    assert_eq!(trims.0.load(std::sync::atomic::Ordering::Relaxed), 0, "the kernel was asked");
    // Covered by the gap the proof found (a few micrometres), nowhere near the 0.16 mm at equal parameter.
    let widest = s.brep.edges.iter().map(|e| e.tolerance).fold(0.0_f64, f64::max);
    assert!(widest < 1e-3, "an edge tolerance of {widest} mm");
    // A small fitted gap alone does not establish that the imported solid is valid.
    // Check the reader's body before any later boolean or healing can change it.
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, true).unwrap();
    let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "refitted patch boundary: {report}");
}

/// A bracket bent through a loft, as SolidCraft 0.71.0 writes it: the loft's face is a rational
/// patch whose end rows are quarter circles, quartics of two spans, and its edge at z = 57 is the
/// extrusion's circle, the same arc as the row (every point of the row is 5 mm from the axis, to
/// 4.4e-15) at another pace: the circle's rational quadratic is 0.0414 mm from the row at equal
/// parameter a third of the way along, and on it at both ends and in the middle. No straight line
/// in (u, v) is its pcurve. The kernel's trim is the row's straight line, which the iso drop takes
/// from its two stations, 0.0408 mm off the circle: the read gives way to the row's line at the
/// circle's own pace (`boundary_paced`), its map proved within the boundary proof's cap
/// (`BOUNDARY_GAP_CAP`, 1e-3 mm) and covered `PROVED_GAP_FACTOR` (2) times: no tolerance past
/// 3e-3 mm, a note of at most 1e-3 mm, and a body the check takes. Before, the read raised the
/// circle's tolerance to 0.122 mm to cover the straight line: the check refused that.
#[test]
fn a_circle_along_a_loft_row_at_another_pace_reads_on_its_map_onto_the_row() {
    let ex = p21::parse(include_str!("../tests/fixtures/lofted-bend-arc-on-a-loft-row.step")).unwrap();
    let read = read_solids_with(&ex, &solidcore_ops::pcurve::KernelTrims);
    assert!(read.failures.is_empty(), "{:?}", read.failures);
    assert_eq!(read.solids.len(), 1);
    let s = &read.solids[0];
    for note in s.notes.iter().filter(|n| n.contains("lie off their faces")) {
        let gap: f64 = note.split("(up to ").nth(1).and_then(|t| t.split(" mm").next()).unwrap().parse().unwrap();
        assert!(gap <= 1e-3, "{note}");
    }
    let widest = s.brep.edges.iter().map(|e| e.tolerance).fold(0.0_f64, f64::max);
    assert!(widest <= 3e-3, "an edge tolerance of {widest} mm");
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, true).unwrap();
    let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
}

/// A U section (a half circle closed by three lines, radius 8) extruded 10 mm and lofted to a U of
/// radius 7, as SolidCraft 0.71.0 writes it: the loft's face is a rational patch whose end rows
/// are the half circles, and its edges there are the extrusion's circle and the end's, the same
/// arcs as the rows at another pace. The kernel's trims of those edges lie within the file's
/// tolerance (2e-5 mm), so the read keeps them, as one without the row's line at an edge's own
/// pace does: no note, no tolerance past the file's, and a body the check takes. The row's line at
/// the circles' pace (`boundary_paced`) is proved only within 1e-4 mm, farther off than the
/// kernel's trims, and taking it raised both circles' tolerances with a note.
#[test]
fn a_loft_rim_the_kernel_trims_within_the_tolerance_keeps_its_trim() {
    let ex = p21::parse(include_str!("../tests/fixtures/u-section-loft-half-circle-rims.step")).unwrap();
    let read = read_solids_with(&ex, &solidcore_ops::pcurve::KernelTrims);
    assert!(read.failures.is_empty(), "{:?}", read.failures);
    assert_eq!(read.solids.len(), 1);
    let s = &read.solids[0];
    assert!(s.notes.iter().all(|n| !n.contains("lie off their faces")), "{:?}", s.notes);
    // The file's uncertainty, as written.
    let stated = 2.000000000391887e-5;
    let widest = s.brep.edges.iter().map(|e| e.tolerance).fold(0.0_f64, f64::max);
    assert!(widest <= stated, "an edge tolerance of {widest} mm");
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, true).unwrap();
    let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
}

/// The review's part 76: two lens profiles (each two arcs) lofted 50.34 mm, with an extrusion on
/// top, as SolidCraft 0.72.0 writes it. The loft's rims are the lens arcs, on its face's end rows
/// at another pace, and the kernel's trims of them lie within the file's tolerance (2e-5 mm): the
/// read keeps them, as one without the row's line at an edge's own pace does. No note, no
/// tolerance past the file's, a body the check takes, and a shell 0.4 mm thick open at the bottom
/// builds. The rows' lines at the arcs' pace, proved only within about 1e-4 mm, raised the rims'
/// tolerances with a note, and the shell then refused a merged vertex those raises reached.
#[test]
fn a_lens_loft_whose_rims_the_kernel_trims_within_the_tolerance_reads_clean_and_shells() {
    let ex = p21::parse(include_str!("../tests/fixtures/lens-loft-rims-the-kernel-trims-hold.step")).unwrap();
    let read = read_solids_with(&ex, &solidcore_ops::pcurve::KernelTrims);
    assert!(read.failures.is_empty(), "{:?}", read.failures);
    assert_eq!(read.solids.len(), 1);
    let s = &read.solids[0];
    assert!(s.notes.iter().all(|n| !n.contains("lie off their faces")), "{:?}", s.notes);
    // The file's uncertainty, as written.
    let stated = 2.0000000010048594e-5;
    let widest = s.brep.edges.iter().map(|e| e.tolerance).fold(0.0_f64, f64::max);
    assert!(widest <= stated, "an edge tolerance of {widest} mm");
    let (body, order) = solidcore_ops::body::Body::from_record(&s.brep, true).unwrap();
    assert!(body.check(solidcore_ops::check::CheckLevel::All).unwrap().is_valid());
    // The bottom: the plane through z = 0 (the first lens's sketch plane).
    let bottom = s
        .brep
        .faces
        .iter()
        .position(|f| matches!(f.surface, BSurface::Plane { origin, u_axis, v_axis } if origin[2] == 0.0 && u_axis[2] == 0.0 && v_axis[2] == 0.0))
        .expect("the bottom face");
    solidcore_ops::offset::shell(&body, &order, &[bottom], -0.4).unwrap();
    assert!(body.check(solidcore_ops::check::CheckLevel::All).unwrap().is_valid());
}

/// `text` with the reference direction of every conical surface's placement turned about its axis by `angle`.
fn cone_frames_turned(text: &str, angle: f64) -> String {
    let refs = |s: &str| -> Vec<u64> {
        s.split_once('=')
            .map_or("", |(_, r)| r)
            .split('#')
            .skip(1)
            .filter_map(|t| t.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok())
            .collect()
    };
    let lines: std::collections::HashMap<u64, &str> = text
        .lines()
        .filter_map(|l| {
            let (id, _) = l.strip_prefix('#')?.split_once('=')?;
            Some((id.trim().parse().ok()?, l))
        })
        .collect();
    let numbers = |l: &str| -> Vec<f64> {
        l.rsplit_once(",(").map_or(vec![], |(_, r)| r.trim_end_matches([')', ';']).split(',').filter_map(|x| x.trim().parse().ok()).collect())
    };
    let mut out = text.to_string();
    for l in lines.values().filter(|l| l.contains("=CONICAL_SURFACE(")) {
        let placement = refs(l)[0];
        let [_, z, x] = refs(lines[&placement])[..] else { panic!("placement {placement}") };
        let (zd, xd) = (numbers(lines[&z]), numbers(lines[&x]));
        let y = [zd[1] * xd[2] - zd[2] * xd[1], zd[2] * xd[0] - zd[0] * xd[2], zd[0] * xd[1] - zd[1] * xd[0]];
        let t: [f64; 3] = std::array::from_fn(|i| xd[i] * det::cos(angle) + y[i] * det::sin(angle));
        out = out.replace(lines[&x], &format!("#{x}=DIRECTION('',({:?},{:?},{:?}));", t[0], t[1], t[2]));
    }
    out
}

/// solidcore#3253: a whole-turn cone face whose seam lies a hair (well within the face's
/// tolerance, far beyond rounding) beside a quarter line kept its form starting on that
/// line, a quarter away from the seam, and the block read back without its stepped hole.
#[test]
fn whole_turn_cone_faces_close_on_their_seam_beside_a_quarter_line() {
    let text = include_str!("../tests/fixtures/stepped_tapered_hole.step");
    let slope = det::tan(4.0_f64.to_radians());
    let frustum = |r: f64, h: f64| std::f64::consts::PI * h * (r * r + r * (r + h * slope) + det::powi(r + h * slope, 2)) / 3.0;
    let exact = 9.0 * 24.0 * 18.0 - frustum(1.35, 5.0) - frustum(2.65, 3.5);
    let wrong: Vec<String> = [0.0, 1e-12, -1e-12, 1e-7, 1e-6, 1e-5, -1e-6, -1e-5]
        .into_iter()
        .filter_map(|angle| {
            let ex = p21::parse(&cone_frames_turned(text, angle)).unwrap();
            let s = one_solid(&ex);
            let volume = solidcore_ops::body::Body::from_record(&s.brep, false)
                .map_err(|e| format!("{e:?}"))
                .and_then(|(body, _)| body.mass_properties(1e-6).map_err(|e| format!("{e:?}")))
                .map(|m| m.volume);
            match volume {
                Ok(v) if (v - exact).abs() < 1e-6 * exact => None,
                other => Some(format!("frames turned {angle:e}: {other:?} vs {exact}")),
            }
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A drafted cone wall round 285° of its axis, closed across the rest by a ruled patch: its
/// side edge at one end of the turn bulges 3° into the gap mid-way down (each side edge a cubic
/// spline on the cone). The file's frame puts the wall across five quarters, so its frame is
/// turned to where the wall starts: the bulge, not a vertex. The seam there touched that edge,
/// whose fitted pcurve ([`Fitted`], as SMLib fits it) reaches past it: the check failed the face
/// (an edge near its seam; in SolidCraft the loop came out a turn past the form, 1371 mm³). The
/// same file with its cone's frame in the gap needs no turn.
#[test]
fn a_cone_face_whose_turned_frame_starts_inside_an_edge_keeps_its_loop_on_its_form() {
    let text = include_str!("../tests/fixtures/cone-wall-side-edge-bulging-into-its-gap.step");
    let read = |angle: f64| {
        let r = read_solids_with(&p21::parse(&cone_frames_turned(text, angle)).unwrap(), &Fitted);
        assert!(r.failures.is_empty(), "frame turned {angle}: {:?}", r.failures);
        assert_eq!(r.solids.len(), 1, "frame turned {angle}");
        let s = &r.solids[0];
        solidcore_ops::record_check::validate(&s.brep).unwrap();
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
        let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "frame turned {angle}: {report}");
        body.mass_properties(1e-6).unwrap().volume
    };
    let (turned, in_gap) = (read(0.0), read((-130f64).to_radians()));
    assert!((turned - in_gap).abs() < 1e-5 * in_gap, "{turned} vs {in_gap}");
    assert!((in_gap - 3114.0).abs() < 1.0, "{in_gap}");
}

/// The same wall without the bulge (it starts at its rim vertex), its file's tolerance 0.01 mm:
/// its form is a whole closed turn, and the frame turn put the seam through that vertex, along
/// the side edge leaving it to within the edges' tolerance for a stretch. SMLib's check failed
/// the face (SmFace test 31, a seam within it that no edge marks). The turn now puts the seam in
/// the middle of the gap, as the file's frame in the gap does.
#[test]
fn a_cone_face_starting_at_a_vertex_on_a_whole_turn_form_gets_its_seam_in_its_gap() {
    let text = include_str!("../tests/fixtures/cone-wall-starting-at-a-vertex-coarse-tolerance.step");
    let read = |angle: f64| {
        let r = read_solids_with(&p21::parse(&cone_frames_turned(text, angle)).unwrap(), &Fitted);
        assert!(r.failures.is_empty(), "frame turned {angle}: {:?}", r.failures);
        assert_eq!(r.solids.len(), 1, "frame turned {angle}");
        let s = &r.solids[0];
        let cone = s.brep.faces.iter().find(|f| matches!(f.surface, BSurface::Cone { .. })).unwrap();
        let [u0, u1] = cone.domain[0];
        assert!(u0 > 0.2 && u1 < 3.8, "frame turned {angle}: the seam touches the face, domain u {u0}..{u1}");
        solidcore_ops::record_check::validate(&s.brep).unwrap();
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
        let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "frame turned {angle}: {report}");
        body.mass_properties(1e-6).unwrap().volume
    };
    let (turned, in_gap) = (read(0.0), read((-130f64).to_radians()));
    assert!((turned - in_gap).abs() < 1e-5 * in_gap, "{turned} vs {in_gap}");
    assert!((in_gap - 3099.6).abs() < 1.0, "{in_gap}");
}

/// A kernel fitting each missing pcurve as SMLib does, through points of its edge projected onto
/// the face's form one after another: a C1 cubic through 256 of them (Catmull-Rom), whose control
/// points reach a little past the curve where it turns, as a fitted spline's do.
struct Fitted;

impl Trims for Fitted {
    fn trims(&self, face: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
        const N: usize = 256;
        let on = SurfaceEval::new(face.nurbs.unwrap_or(face.surface)).map_err(|m| m.to_string())?;
        let mut out = Vec::new();
        for l in &face.loops {
            let mut pcs = Vec::new();
            for u in l {
                if let Some(pc) = &u.pcurve {
                    pcs.push(pc.clone());
                    continue;
                }
                let e = face.edges.get(u.edge as usize).ok_or("edge")?;
                let eval = CurveEval::new(e.nurbs.unwrap_or(e.curve)).map_err(|m| m.to_string())?;
                let [t0, t1] = e.interval;
                let mut p: Vec<[f64; 2]> = Vec::with_capacity(N + 1);
                for i in 0..=N {
                    let q = eval.point(t0 + (t1 - t0) * i as f64 / N as f64).ok_or("a point")?;
                    p.push(on.project(q, p.last().copied(), f64::INFINITY).ok_or("a projection")?);
                }
                // Each piece's inner control points along the chord between its ends' neighbours.
                let mut points = vec![p[0]];
                let mut knots = vec![t0; 4];
                for i in 0..N {
                    let (before, after) = (p[i.saturating_sub(1)], p[(i + 2).min(N)]);
                    points.push(std::array::from_fn(|d| p[i][d] + (p[i + 1][d] - before[d]) / 6.0));
                    points.push(std::array::from_fn(|d| p[i + 1][d] - (after[d] - p[i][d]) / 6.0));
                    points.push(p[i + 1]);
                    let t = t0 + (t1 - t0) * (i + 1) as f64 / N as f64;
                    knots.extend(if i + 1 == N { [t1; 4].to_vec() } else { vec![t; 3] });
                }
                pcs.push(Curve2::Spline { knots, points });
            }
            out.push(pcs);
        }
        Ok(out)
    }
}

#[test]
fn a_solid_is_read_finer_while_its_shortest_edge_is_under_twice_the_stated_tolerance() {
    // A cube 10 x 20 x 30: its shortest edge is 10 mm, so a stated tolerance of 5 mm or less
    // keeps its two vertices' tolerance balls apart and it is read as stated, also when twice
    // the stated tolerance lands a rounding above the edge's length. Over 5 mm the balls
    // overlap (#3212), and it is read at a quarter of the edge, also while the edge is still
    // longer than the stated tolerance itself.
    let brep = one_solid(&cube(BoxStyle::default())).brep;
    assert_eq!(feature_tolerance(&brep, 1.0), None);
    assert_eq!(feature_tolerance(&brep, 5.0), None);
    assert_eq!(feature_tolerance(&brep, 5.0 * (1.0 + 1e-12)), None);
    assert_eq!(feature_tolerance(&brep, 5.1), Some(2.5));
    assert_eq!(feature_tolerance(&brep, 7.0), Some(2.5));
    assert_eq!(feature_tolerance(&brep, 20.0), Some(2.5));
}

#[test]
fn a_finer_read_holds_only_while_no_edge_gap_reaches_the_shortest_edge() {
    // A cube 10 x 20 x 30: its shortest edge is 10 mm. Read finer, an edge that lies off its
    // faces keeps its gap as its tolerance; once a gap is as long as the shortest edge, the finer
    // read tells nothing apart that the stated one did not (issue #18848: an Inventor plate read at
    // 1.6e-6 mm for an edge of 6.2e-6 mm kept gaps of 2.6e-4 mm, and the next boolean on its face
    // failed SMLib's coincident-edge test).
    let mut brep = one_solid(&cube(BoxStyle::default())).brep;
    let shortest = shortest_edge(&brep);
    assert_eq!(shortest, 10.0);
    assert!(fine_read_holds(&brep, shortest));
    brep.edges[3].tolerance = 9.99;
    assert!(fine_read_holds(&brep, shortest));
    brep.edges[3].tolerance = 10.0;
    assert!(!fine_read_holds(&brep, shortest));
}

/// A 10 mm box whose top steps up by `step` along y = 5, as a file stating `uncertainty`, with
/// the corner at (10, 0, 0) written `gap` above where its three edges' LINEs and the bottom's
/// PLANE put it.
fn hair_step_with_a_corner_off(step: f64, gap: f64, uncertainty: f64) -> p21::Exchange {
    hair_step(step, gap, 0.0, uncertainty)
}

/// [`hair_step_with_a_corner_off`], its bottom PLANE written `lift` above the four LINEs and
/// vertices that bound it, as [`cube_with_its_top_plane_lifted`] lifts its top.
fn hair_step(step: f64, gap: f64, lift: f64, uncertainty: f64) -> p21::Exchange {
    let h = 10.0 + step;
    let corners: [V; 12] = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 5.0, 10.0],
        [0.0, 5.0, 10.0],
        [0.0, 5.0, h],
        [10.0, 5.0, h],
        [10.0, 10.0, h],
        [0.0, 10.0, h],
    ];
    // Each face's corners counter-clockwise seen from outside.
    let cycles: [&[usize]; 8] =
        [&[0, 3, 2, 1], &[4, 5, 6, 7], &[7, 6, 9, 8], &[8, 9, 10, 11], &[0, 1, 5, 4], &[2, 3, 11, 10], &[1, 2, 10, 9, 6, 5], &[0, 4, 7, 8, 11, 3]];
    let mut w = W::default();
    let vertices: Vec<u64> = corners.iter().enumerate().map(|(i, &p)| w.vertex(if i == 1 { [p[0], p[1], gap] } else { p })).collect();
    let mut edges: std::collections::HashMap<(usize, usize), u64> = Default::default();
    let mut faces = Vec::new();
    for (f, cycle) in cycles.into_iter().enumerate() {
        let mut oes = Vec::new();
        for (k, &a) in cycle.iter().enumerate() {
            let z = cycle[(k + 1) % cycle.len()];
            let (lo, hi) = (a.min(z), a.max(z));
            let e = *edges.entry((lo, hi)).or_insert_with(|| w.line_edge((vertices[lo], corners[lo]), (vertices[hi], corners[hi]), true, 1.0));
            oes.push(w.oe(e, a == lo));
        }
        let [p, q, r] = [corners[cycle[0]], corners[cycle[1]], corners[cycle[2]]];
        let x = sub3(q, p);
        let normal = crate::geom::cross(x, sub3(r, q));
        let bound = w.bound(&oes, true, true);
        let origin = if f == 0 { [p[0], p[1], p[2] + lift] } else { p };
        let plane = w.plane(origin, normal, x);
        faces.push(w.face(&[bound], plane, true));
    }
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('stepped',#{shell})"));
    w.file_with_uncertainty(&[solid], uncertainty)
}

/// tangency-labs/solidcraft#22579: a solid with an edge shorter than the tolerance its file
/// states is read again at a quarter of that edge, and a vertex off its edges' curves takes a
/// tolerance from its gap. 1.5 times the gap was less than the kernel's check asks (it holds a
/// vertex's gap to half its zone, and its zone is half the record's tolerance), so a gap the
/// stated tolerance covers failed the check once the solid was read finer, as SolidCraft's own
/// export of a bent strip did. Read finer, the gap stays covered up to what the file states; a
/// gap past a quarter of that is no more covered than as stated, and the check still fails it.
#[test]
fn a_vertex_gap_the_stated_tolerance_covers_stays_covered_when_read_finer() {
    let check = |gap: f64, uncertainty: f64| {
        let s = one_solid(&hair_step_with_a_corner_off(3e-4, gap, uncertainty));
        assert!(s.notes.iter().any(|n| n.ends_with("read at 7.500e-5 mm")), "{:?}", s.notes);
        // Trusted, so the kernel's healer leaves the tolerances as the reader made them.
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, true).unwrap();
        // The box and the riser: 10 x 10 x 10 + 10 x 5 x 3e-4 (the corner's gap moves no face).
        let volume = body.mass_properties(1e-9).unwrap().volume;
        assert!((volume - 1000.015).abs() < 1e-9, "{gap} {uncertainty}: {volume}");
        body.check(solidcore_ops::check::CheckLevel::All).unwrap()
    };
    for (gap, uncertainty) in [(0.0, 1e-3), (1e-4, 1e-3), (2.4e-4, 1e-3), (1e-4, 5e-4)] {
        let report = check(gap, uncertainty);
        assert!(report.is_valid(), "{gap} {uncertainty}: {report}");
    }
    for (gap, uncertainty) in [(2.6e-4, 1e-3), (1.3e-4, 5e-4)] {
        assert!(!check(gap, uncertainty).is_valid(), "{gap} {uncertainty}");
    }
}

/// Two cylinders, one on the other: the lower of radius `r` about the z axis from z = 0 to `h`,
/// the upper of radius `r2` about (`d`, 0) from `h` to 2`h`, as a file stating `uncertainty`
/// (`d` > |`r2` - `r`|). At z = `h` their circles cross and leave two strips, each between an
/// arc of one circle and an arc of the other: the lower's top, facing up round x = -`r`, and the
/// upper's bottom, facing down round x = `d` + `r2`, `d` - (`r2` - `r`) and `d` + (`r2` - `r`)
/// wide at y = 0. Each arc is split at y = 0, so each strip has four edges, as the reported part's
/// has. The cylinders carry no seam edges. With `flip` the upper circle at `h` is written about
/// -z and its arcs against its sense, as the reported part writes one of its two circles.
fn cylinders_offset_by_a_strip(r: f64, r2: f64, h: f64, d: f64, flip: bool, uncertainty: f64) -> p21::Exchange {
    let (z, x) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let mut w = W::default();
    let ring = |w: &mut W, c: V, r: f64| {
        let v = w.vertex([c[0] + r, c[1], c[2]]);
        let k = w.circle(c, z, x, r);
        w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"))
    };
    let (base, cap) = (ring(&mut w, [0.0; 3], r), ring(&mut w, [d, 0.0, 2.0 * h], r2));
    // The circles' crossings: above the axis, then below it.
    let cross_x = d / 2.0 + (r * r - r2 * r2) / (2.0 * d);
    let y = (r * r - cross_x * cross_x).sqrt();
    let (above, below) = (w.vertex([cross_x, y, h]), w.vertex([cross_x, -y, h]));
    // Each circle's arcs, counter-clockwise about +z: from the crossing above round x < cross_x
    // through y = 0 to the one below, and from below round x > cross_x through y = 0 back to
    // above. A circle about -z runs the other way, so its arcs run against it.
    let arcs = |w: &mut W, c: V, r: f64, flip: bool| {
        let k = w.circle(c, if flip { [0.0, 0.0, -1.0] } else { z }, x, r);
        let (left, right) = (w.vertex([c[0] - r, 0.0, h]), w.vertex([c[0] + r, 0.0, h]));
        let mut arc = |from: u64, to: u64| w.add(format!("EDGE_CURVE('',#{from},#{to},#{k},{})", b(!flip)));
        ([arc(above, left), arc(left, below)], [arc(below, right), arc(right, above)])
    };
    let ([ll1, ll2], [lr1, lr2]) = arcs(&mut w, [0.0, 0.0, h], r, false);
    let ([ul1, ul2], [ur1, ur2]) = arcs(&mut w, [d, 0.0, h], r2, flip);
    let cylinder = |w: &mut W, c: V, r: f64| {
        let a = w.axis(c, z, x);
        w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(r)))
    };
    let (lower, upper) = (cylinder(&mut w, [0.0; 3], r), cylinder(&mut w, [d, 0.0, 0.0], r2));
    let face = |w: &mut W, loops: &[&[(u64, bool)]], surface: u64, same_sense: bool| {
        let bounds: Vec<u64> = loops
            .iter()
            .enumerate()
            .map(|(i, uses)| {
                let oes: Vec<u64> = uses.iter().map(|&(e, o)| w.oe(e, o)).collect();
                w.bound(&oes, i == 0, true)
            })
            .collect();
        w.face(&bounds, surface, same_sense)
    };
    // The sides face out: each bottom runs +u about +z, each top -u.
    let lower_side = face(&mut w, &[&[(base, true)], &[(lr2, false), (lr1, false), (ll2, false), (ll1, false)]], lower, true);
    let upper_side = face(&mut w, &[&[(ur1, true), (ur2, true), (ul1, true), (ul2, true)], &[(cap, false)]], upper, true);
    let bottom_plane = w.plane([0.0; 3], z, x);
    let bottom = face(&mut w, &[&[(base, false)]], bottom_plane, false);
    let top_plane = w.plane([d, 0.0, 2.0 * h], z, x);
    let top = face(&mut w, &[&[(cap, true)]], top_plane, true);
    // The strips, each with the material on its loop's left seen from its outside.
    let step = w.plane([0.0, 0.0, h], z, x);
    let up = face(&mut w, &[&[(ll1, true), (ll2, true), (ul2, false), (ul1, false)]], step, true);
    let step = w.plane([0.0, 0.0, h], z, x);
    let down = face(&mut w, &[&[(ur2, false), (ur1, false), (lr1, true), (lr2, true)]], step, false);
    let shell = closed_shell(&mut w, &[bottom, lower_side, up, down, upper_side, top]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('offset cylinders',#{shell})"));
    w.file_with_uncertainty(&[solid], uncertainty)
}

/// tangency-labs/solidcraft#25974: a Fusion part with a plane face between two coplanar circles
/// of radius 17.65 mm whose centres lie 1.07 um apart, in a file stating 0.01 mm. Its shortest
/// edge is 0.38 mm, so the solid was read as stated, the strip's two side arcs lay within that
/// tolerance of each other from end to end, and SMLib's check failed the face (SmFace test 34,
/// partially coincident edges), so the part needed Repair Part before modelling. Two coplanar
/// circles whose centres are `d` apart and whose radii differ by `e` are never more than `d` +
/// `e` apart, so a strip between them is a feature that wide at most: read at a quarter of it,
/// the two cylinders here, offset by `d` = 1 um, come in valid, with their volume, whether the
/// upper circle has the lower's radius or 0.2 um more and whether it is written about +z or -z.
/// (The app's test of `tests/step-regressions/cylinders_offset_by_a_strip.step`, this helper's
/// first case, shows SMLib's check failing it on main.)
#[test]
fn a_strip_between_two_circles_narrower_than_the_stated_tolerance_is_read_finer() {
    let (r, h, d) = (17.65, 10.0, 1e-3);
    for (r2, flip, note) in [
        (r, false, "faces as narrow as 1.000e-3 mm: read at 2.500e-4 mm"),
        (r, true, "faces as narrow as 1.000e-3 mm: read at 2.500e-4 mm"),
        (r + 2e-4, false, "faces as narrow as 1.200e-3 mm: read at 3.000e-4 mm"),
        (r + 2e-4, true, "faces as narrow as 1.200e-3 mm: read at 3.000e-4 mm"),
    ] {
        let s = one_solid(&cylinders_offset_by_a_strip(r, r2, h, d, flip, 0.01));
        // As written, with a seam edge added to each side face.
        assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8], "{r2} {flip}");
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
        let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{r2} {flip}: {report}");
        // The strips have no thickness: the two cylinders' volumes.
        let volume = body.mass_properties(1e-9).unwrap().volume;
        let exact = std::f64::consts::PI * (r * r + r2 * r2) * h;
        assert!((volume - exact).abs() < 1e-6 * exact, "{r2} {flip}: {volume} vs {exact}");
        assert!(s.notes.iter().any(|n| n.ends_with(note)), "{r2} {flip}: {:?}", s.notes);
    }
}

/// A plate `t` thick whose outline is two circles of radius `r` whose centres lie `d` apart,
/// joined where they cross: each plane face's loop runs from an arc of one circle straight onto
/// an arc of the other, which leaves their crossing the other way.
fn two_discs_joined(r: f64, d: f64, t: f64) -> p21::Exchange {
    let (z, x) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let mut w = W::default();
    let (cx, cy) = (d / 2.0, (r * r - d * d / 4.0).sqrt());
    let [p, q] = [cy, -cy].map(|y| [cx, y, 0.0]);
    let [pt, qt] = [p, q].map(|v| [v[0], v[1], t]);
    let [vp, vq, vpt, vqt] = [p, q, pt, qt].map(|v| w.vertex(v));
    // Counter-clockwise about +z: the first circle's outer arc from p round x < 0 to q, the
    // second's from q round x > d to p.
    let arc = |w: &mut W, c: V, z0: f64, from: u64, to: u64| {
        let k = w.circle([c[0], c[1], z0], z, x, r);
        w.add(format!("EDGE_CURVE('',#{from},#{to},#{k},.T.)"))
    };
    let (a0, b0) = (arc(&mut w, [0.0; 3], 0.0, vp, vq), arc(&mut w, [d, 0.0, 0.0], 0.0, vq, vp));
    let (a1, b1) = (arc(&mut w, [0.0; 3], t, vpt, vqt), arc(&mut w, [d, 0.0, 0.0], t, vqt, vpt));
    let (up_p, up_q) = (w.line_edge((vp, p), (vpt, pt), true, t), w.line_edge((vq, q), (vqt, qt), true, t));
    let face = |w: &mut W, uses: &[(u64, bool)], surface: u64, same_sense: bool| {
        let oes: Vec<u64> = uses.iter().map(|&(e, o)| w.oe(e, o)).collect();
        let bound = w.bound(&oes, true, true);
        w.face(&[bound], surface, same_sense)
    };
    let bottom_plane = w.plane([0.0; 3], z, x);
    let bottom = face(&mut w, &[(b0, false), (a0, false)], bottom_plane, false);
    let top_plane = w.plane([0.0, 0.0, t], z, x);
    let top = face(&mut w, &[(a1, true), (b1, true)], top_plane, true);
    let cylinder = |w: &mut W, c: V| {
        let a = w.axis(c, z, x);
        w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(r)))
    };
    let (ca, cb) = (cylinder(&mut w, [0.0; 3]), cylinder(&mut w, [d, 0.0, 0.0]));
    let side_a = face(&mut w, &[(a0, true), (up_q, true), (a1, false), (up_p, false)], ca, true);
    let side_b = face(&mut w, &[(b0, true), (up_p, true), (b1, false), (up_q, false)], cb, true);
    let shell = closed_shell(&mut w, &[bottom, top, side_a, side_b]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('two discs',#{shell})"));
    w.file_with_uncertainty(&[solid], 0.01)
}

/// Two arcs in a row on two circles are a strip only where the loop turns back between them. On
/// the outline of two joined discs each loop runs from one circle's arc onto the other's, which
/// leaves their crossing away from the first: no strip, though the circles' centres lie 5 mm apart
/// and the bound would count them so.
#[test]
fn arcs_of_two_circles_in_a_row_that_do_not_turn_back_are_no_strip() {
    let s = one_solid(&two_discs_joined(10.0, 5.0, 1.0));
    assert_eq!(counts(&s.brep), [2, 1, 4, 6, 4]);
    assert_eq!(narrowest_strip(&s.brep), f64::INFINITY);
    assert!(s.notes.is_empty(), "{:?}", s.notes);
}

/// Issue #6591: a solid read finer for its short edges goes back to the tolerance its file
/// states only where that read takes in every edge's gap. The hair step's riser is 3e-4 mm in a
/// file stating 1e-3 mm, read at 7.5e-5 mm; its bottom PLANE lies `lift` above its four edges,
/// which hold three times that (`SURFACE_GAP_MARGIN`) in either read, at least the riser. At a
/// lift of 2e-4 mm (6e-4 mm, under the stated 1e-3 mm) the stated read takes those gaps in, and
/// is kept (#18848). At 4e-4 mm (1.2e-3 mm) the stated read holds them as wide as the finer one
/// does and would only lose the riser, so the finer read stays, and the kernel's check passes it.
#[test]
fn a_finer_read_is_given_up_only_for_a_stated_read_that_takes_in_every_gap() {
    let read = |lift: f64| one_solid(&hair_step(3e-4, 0.0, lift, 1e-3));
    let s = read(2e-4);
    assert!(s.notes.iter().any(|n| n.ends_with("so it is read as stated")), "{:?}", s.notes);
    let s = read(4e-4);
    // Trusted, so the kernel's healer leaves the tolerances as the reader made them.
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, true).unwrap();
    let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(s.notes.iter().any(|n| n.ends_with("read at 7.500e-5 mm")), "{:?}\n{report}", s.notes);
    assert!(report.is_valid(), "{report}");
}

/// Issue #27097: where the stated read takes in every edge's gap, a finer read that an edge's own
/// gap would undo is not tried. The hair step's riser is 3e-4 mm in a file stating 1e-3 mm; its
/// bottom PLANE lies 3.2e-4 mm above its four edges, which the stated read holds at the stated
/// 1e-3 mm (three times the lift, 9.6e-4 mm, is under it). Their LINEs lie 3.2e-4 mm off that
/// PLANE, more than the riser, so no finer read could hold them under it: the stated read stays,
/// with the finer one at 7.5e-5 mm skipped.
#[test]
fn a_finer_read_an_edge_gap_undoes_is_skipped_where_the_stated_read_takes_in_every_gap() {
    let s = one_solid(&hair_step(3e-4, 0.0, 3.2e-4, 1e-3));
    assert!(
        s.notes.iter().any(|n| n.contains("skipping the finer read at 7.500e-5 mm because an edge lies 3.200e-4 mm off its face")),
        "{:?}",
        s.notes
    );
}

/// A 10 mm cube as a file stating `uncertainty`, its top face's PLANE written `lift` above the
/// four LINEs and vertices that bound it: those edges lie `lift` off the top face's surface along
/// their whole length, ends included, and the four top corners `lift` off it too.
fn cube_with_its_top_plane_lifted(lift: f64, uncertainty: f64) -> p21::Exchange {
    let corners: [V; 8] = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 10.0, 10.0],
        [0.0, 10.0, 10.0],
    ];
    // Each face's corners counter-clockwise seen from outside; the top one is the second.
    let cycles: [[usize; 4]; 6] = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]];
    let mut w = W::default();
    let vertices: Vec<u64> = corners.iter().map(|&p| w.vertex(p)).collect();
    let mut edges: std::collections::HashMap<(usize, usize), u64> = Default::default();
    let mut faces = Vec::new();
    for (f, cycle) in cycles.iter().enumerate() {
        let mut oes = Vec::new();
        for (k, &a) in cycle.iter().enumerate() {
            let z = cycle[(k + 1) % cycle.len()];
            let (lo, hi) = (a.min(z), a.max(z));
            let e = *edges.entry((lo, hi)).or_insert_with(|| w.line_edge((vertices[lo], corners[lo]), (vertices[hi], corners[hi]), true, 1.0));
            oes.push(w.oe(e, a == lo));
        }
        let [p, q, r] = [corners[cycle[0]], corners[cycle[1]], corners[cycle[2]]];
        let x = sub3(q, p);
        let normal = crate::geom::cross(x, sub3(r, q));
        let bound = w.bound(&oes, true, true);
        let origin = if f == 1 { [p[0], p[1], p[2] + lift] } else { p };
        let plane = w.plane(origin, normal, x);
        faces.push(w.face(&[bound], plane, true));
    }
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('lifted top',#{shell})"));
    w.file_with_uncertainty(&[solid], uncertainty)
}

/// tangency-labs/solidcore#3508: a vertex at the end of an edge whose curve lies off a face's
/// surface lies off that surface too. The edge's tolerance covers its gap (three times it,
/// `SURFACE_GAP_MARGIN`: the record check holds an edge's gap to its zone, half the record's
/// tolerance), and the edge's vertices took that tolerance; but the check holds a vertex's gap
/// from each face it bounds to half the vertex's zone, a quarter of its record tolerance
/// ([`crate::assembly::CHECKED_GAP_FACTOR`]), so each such vertex failed SMLib's Vertex/Face
/// tests (#1 and #3), as on the NIST CTC files (offset 1.3 times the tolerance printed). Here
/// the cube's top PLANE lies `lift` above its top edges, a hundred times what the file states,
/// so only the edges' own gap can cover the corners: each of the four top corners lies `lift`
/// off the top face and needs a record tolerance past four times that; the cover is at most
/// `CHECKED_GAP_FACTOR` x `VERTEX_GAP_MARGIN` (6) times the edge's gap at its end, `lift`. The
/// bottom four corners lie on all their faces and keep the file's tolerance.
#[test]
fn a_vertex_on_an_edge_off_its_face_covers_its_gap_from_the_face() {
    use crate::assembly::{CHECKED_GAP_FACTOR, VERTEX_GAP_MARGIN};
    for (lift, uncertainty) in [(1e-3, 1e-5), (1e-2, 1e-4)] {
        let s = one_solid(&cube_with_its_top_plane_lifted(lift, uncertainty));
        assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8]);
        let (top, bottom): (Vec<_>, Vec<_>) = s.brep.vertices.iter().partition(|v| v.point[2] > 5.0);
        assert_eq!((top.len(), bottom.len()), (4, 4));
        for v in top {
            assert!(v.tolerance > CHECKED_GAP_FACTOR * lift, "{lift}: {v:?}");
            assert!(v.tolerance <= CHECKED_GAP_FACTOR * VERTEX_GAP_MARGIN * lift * (1.0 + 1e-9), "{lift}: {v:?}");
        }
        for v in bottom {
            assert_eq!(v.tolerance, uncertainty, "{lift}: {v:?}");
        }
        // Trusted, so the kernel's healer leaves the tolerances as the reader made them.
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, true).unwrap();
        let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{lift}: {report}");
    }
}

/// tangency-labs/solidcore#3508 on a round: a cylinder of radius 5 and height 10 whose top PLANE
/// is written `lift` above its top circle, in a file stating 1e-5 mm. The top circle is a closed
/// edge on the cylinder's NURBS form, its one vertex on the seam the side uses twice; that vertex
/// lies `lift` off the top face, and the circle `lift` off it along its whole length, so the
/// vertex needs a record tolerance past four times `lift`. The bottom vertex lies on its faces
/// and keeps the file's tolerance.
#[test]
fn a_vertex_on_a_circle_off_its_cap_covers_its_gap_from_the_cap() {
    use crate::assembly::{CHECKED_GAP_FACTOR, VERTEX_GAP_MARGIN};
    let lift = 1e-3;
    let mut w = W::default();
    let c = cylinder(&mut w, [1.0, 2.0], 5.0, [0.0, 10.0]);
    let side_face = side(&mut w, &c, true);
    let ob = w.oe(c.circles[0], false);
    let bottom_bound = w.bound(&[ob], true, true);
    let bottom_plane = w.plane([1.0, 2.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let bottom = w.face(&[bottom_bound], bottom_plane, false);
    let ot = w.oe(c.circles[1], true);
    let top_bound = w.bound(&[ot], true, true);
    let top_plane = w.plane([1.0, 2.0, 10.0 + lift], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let top = w.face(&[top_bound], top_plane, true);
    let shell = closed_shell(&mut w, &[bottom, side_face, top]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('lifted cap',#{shell})"));
    let s = one_solid(&w.file_with_uncertainty(&[solid], 1e-5));
    assert_eq!(counts(&s.brep), [2, 1, 3, 3, 2]);
    let (top, bottom): (Vec<_>, Vec<_>) = s.brep.vertices.iter().partition(|v| v.point[2] > 5.0);
    assert_eq!((top.len(), bottom.len()), (1, 1));
    assert!(top[0].tolerance > CHECKED_GAP_FACTOR * lift, "{:?}", top[0]);
    assert!(top[0].tolerance <= CHECKED_GAP_FACTOR * VERTEX_GAP_MARGIN * lift * (1.0 + 1e-9), "{:?}", top[0]);
    assert_eq!(bottom[0].tolerance, 1e-5, "{:?}", bottom[0]);
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, true).unwrap();
    let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
}

/// A 10 mm cube as a file stating `uncertainty`, whose top edge from the corner (10, 10, 10) to
/// (0, 10, 10) is written as the LINE from (10, 10, 10 - `dip`) to (0, 10, 10): that edge lies in
/// its side face's plane, and off the top face's surface by up to `dip`, at the corner's end. The
/// corner's vertex is written `lift` above the top face. Every other edge runs between the
/// corners as written.
fn cube_with_a_top_edge_dipping_at_a_corner(dip: f64, lift: f64, uncertainty: f64) -> p21::Exchange {
    let corners: [V; 8] = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 10.0, 10.0],
        [0.0, 10.0, 10.0],
    ];
    let cycles: [[usize; 4]; 6] = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]];
    let mut w = W::default();
    let vertices: Vec<u64> = corners.iter().enumerate().map(|(i, &p)| w.vertex(if i == 6 { [p[0], p[1], p[2] + lift] } else { p })).collect();
    let mut edges: std::collections::HashMap<(usize, usize), u64> = Default::default();
    let mut faces = Vec::new();
    for cycle in &cycles {
        let mut oes = Vec::new();
        for (k, &a) in cycle.iter().enumerate() {
            let z = cycle[(k + 1) % cycle.len()];
            let (lo, hi) = (a.min(z), a.max(z));
            let start = if (lo, hi) == (6, 7) { [10.0, 10.0, 10.0 - dip] } else { corners[lo] };
            let e = *edges.entry((lo, hi)).or_insert_with(|| w.line_edge((vertices[lo], start), (vertices[hi], corners[hi]), true, 1.0));
            oes.push(w.oe(e, a == lo));
        }
        let [p, q, r] = [corners[cycle[0]], corners[cycle[1]], corners[cycle[2]]];
        let x = sub3(q, p);
        let normal = crate::geom::cross(x, sub3(r, q));
        let bound = w.bound(&oes, true, true);
        let plane = w.plane(p, normal, x);
        faces.push(w.face(&[bound], plane, true));
    }
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('dipping edge',#{shell})"));
    w.file_with_uncertainty(&[solid], uncertainty)
}

/// The mirror of `a_vertex_on_an_edge_off_its_face_covers_its_gap_from_the_face`: a vertex on its
/// faces, at the end of an edge whose curve ends off one of them, lies off that curve's end by
/// the edge's gap. The edge's tolerance covers that gap, but the vertex's cover from its curve
/// reached only what the file states, so the record check refused the vertex (SmBrep tests #0
/// and #2, Edge/Vertex gap), and so did the first feature on the imported part (#29152: the
/// 14 x 9 x 5 box, an edge dipping 1.8568221e-6 mm at a vertex written 7e-13 mm above its face,
/// the file stating 5e-7 mm). The corner (10, 10, 10) lies off the dipping edge's end by its
/// distance from that edge's LINE, `(dip + lift) 10 / sqrt(100 + dip^2)`, which needs a record
/// tolerance past four times that. It takes the least the check takes (twice
/// `geom::tol::vertex_tol_covering_gap`), no more, so it stays well inside
/// `CHECKED_GAP_FACTOR` x `VERTEX_GAP_MARGIN` (6) times the edge's gap at that end, `dip`. The
/// dipping edge's other end, (0, 10, 10), takes the raised edge's tolerance; the six corners off
/// that edge lie on their curves' ends (`lift` off for the edges written to the corner, which
/// the file's tolerance covers) and keep the file's tolerance.
#[test]
fn a_vertex_on_its_faces_off_its_edges_end_covers_its_gap_from_that_end() {
    use crate::assembly::{CHECKED_GAP_FACTOR, VERTEX_GAP_MARGIN};
    for (dip, lift, uncertainty) in [(1.8568221e-6, 7e-13, 5e-7), (1e-5, 1e-8, 1e-7), (1e-3, 0.0, 1e-5)] {
        let s = one_solid(&cube_with_a_top_edge_dipping_at_a_corner(dip, lift, uncertainty));
        assert_eq!(counts(&s.brep), [2, 1, 6, 12, 8]);
        let (corner, others): (Vec<_>, Vec<_>) = s.brep.vertices.iter().partition(|v| v.point[0] > 5.0 && v.point[1] > 5.0 && v.point[2] > 5.0);
        assert_eq!((corner.len(), others.len()), (1, 7));
        let gap = (dip + lift) * 10.0 / (100.0 + dip * dip).sqrt();
        let [x, y, z] = corner[0].point;
        let least = 2.0 * solidcore::geom::tol::vertex_tol_covering_gap(dip + lift, solidcore::geom::vector3d::Vec3::new(x, y, z));
        assert!(corner[0].tolerance > CHECKED_GAP_FACTOR * gap, "{dip}: {:?}", corner[0]);
        assert!(corner[0].tolerance <= least * (1.0 + 1e-9), "{dip}: {:?} past {least}", corner[0]);
        assert!(least < CHECKED_GAP_FACTOR * VERTEX_GAP_MARGIN * dip, "{dip}: {least}");
        let off_the_edge: Vec<_> = others.iter().filter(|v| !(v.point[0] < 5.0 && v.point[1] > 5.0 && v.point[2] > 5.0)).collect();
        assert_eq!(off_the_edge.len(), 6);
        for v in off_the_edge {
            assert_eq!(v.tolerance, uncertainty, "{dip}: {v:?}");
        }
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, true).unwrap();
        let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{dip}: {report}");
    }
}

/// #21738: a closed shell written consistently but facing inward (the outer shell of a solid
/// given through an ORIENTED_CLOSED_SHELL with orientation `.F.`) is an inside-out solid. It was
/// read as it came; now its side is certified and it is turned outward.
#[test]
fn an_inside_out_outer_shell_is_read_facing_out() {
    let mut w = W::default();
    let faces = box_faces(&mut w, [0.0; 3], [10.0, 20.0, 30.0], BoxStyle::default(), &mut |_, _| Vec::new());
    let shell = closed_shell(&mut w, &faces);
    let oriented = w.add(format!("ORIENTED_CLOSED_SHELL('',*,#{shell},.F.)"));
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('cube',#{oriented})"));
    let s = one_solid(&w.file(&[solid]));
    faces_away(&s.brep, 0, |_| [5.0, 10.0, 15.0]);
    assert!(s.notes.iter().any(|n| n.contains("turned outward")), "{:?}", s.notes);
}

/// The stepped block of #25731, written at an uncertainty of 1e-5 mm: the section (0,0) (10,0)
/// (10,2) (5,2) (5,1) (0,1) in (y, z), extruded from x = 0 to 10, so 15 mm² × 10 = 150 mm³. With
/// `lens` the radius of a circular arc: the step face (y = 5) meets the lower top face (z = 1)
/// along an edge that, between x = 4.9999 and 5, is two edges between the same two vertices, a
/// line the top face uses and that arc (in y = 5, bulging up by its sagitta) the step face uses,
/// and a face of the plane y = 5 between them. Without, one plain edge.
fn stepped_block(lens: Option<f64>) -> p21::Exchange {
    let mut w = W::default();
    let section = [("A", 0.0, 0.0), ("B", 10.0, 0.0), ("C", 10.0, 2.0), ("D", 5.0, 2.0), ("E", 5.0, 1.0), ("F", 0.0, 1.0)];
    let mut verts: HashMap<String, (u64, V)> = HashMap::new();
    for (x, tag) in [(0.0, "0"), (10.0, "1")] {
        for (n, y, z) in section {
            let p = [x, y, z];
            verts.insert(format!("{n}{tag}"), (w.vertex(p), p));
        }
    }
    let (x1, x2) = (4.9999, 5.0);
    if lens.is_some() {
        for (n, x) in [("V1", x1), ("V2", x2)] {
            let p = [x, 5.0, 1.0];
            verts.insert(n.to_string(), (w.vertex(p), p));
        }
    }
    let v = |n: &str| verts[n];
    let key = |a: &str, b: &str| if a < b { format!("{a}-{b}") } else { format!("{b}-{a}") };
    // Each edge by its key: the vertex it starts at, and its entity.
    let mut edges: HashMap<String, (String, u64)> = HashMap::new();
    let mut line = |w: &mut W, a: &str, b: &str, k: String| {
        let e = w.line_edge(v(a), v(b), true, 1.0);
        edges.insert(k, (a.to_string(), e));
    };
    for i in 0..6 {
        let (n, m) = (section[i].0, section[(i + 1) % 6].0);
        for t in ["0", "1"] {
            let (a, b) = (format!("{n}{t}"), format!("{m}{t}"));
            line(&mut w, &a, &b, key(&a, &b));
        }
    }
    for (n, ..) in section {
        if n == "E" && lens.is_some() {
            continue;
        }
        let (a, b) = (format!("{n}0"), format!("{n}1"));
        line(&mut w, &a, &b, key(&a, &b));
    }
    if let Some(r) = lens {
        line(&mut w, "E0", "V1", key("E0", "V1"));
        line(&mut w, "V2", "E1", key("V2", "E1"));
        line(&mut w, "V1", "V2", "lens-line".into());
        // The circle in y = 5 through V1 and V2, centred below them, run over the top from V1
        // to V2 (about +y, from +z towards +x).
        let half = 0.5 * (x2 - x1);
        let centre = [0.5 * (x1 + x2), 5.0, 1.0 - (r * r - half * half).sqrt()];
        let circle = w.circle(centre, [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], r);
        let (va, vb) = (v("V1").0, v("V2").0);
        let e = w.add(format!("EDGE_CURVE('',#{va},#{vb},#{circle},.T.)"));
        edges.insert("lens-arc".into(), ("V1".into(), e));
    }
    let mut faces = Vec::new();
    // A planar face through the named vertices, `outward` its normal; `special` names the edge
    // between V1 and V2 where the face uses one.
    let face = |w: &mut W, names: &[String], outward: V, origin: V, special: Option<&str>| {
        let pts: Vec<V> = names.iter().map(|n| v(n).1).collect();
        let mut nw = [0.0; 3];
        for (i, p) in pts.iter().enumerate() {
            let q = pts[(i + 1) % pts.len()];
            nw[0] += (p[1] - q[1]) * (p[2] + q[2]);
            nw[1] += (p[2] - q[2]) * (p[0] + q[0]);
            nw[2] += (p[0] - q[0]) * (p[1] + q[1]);
        }
        let mut names = names.to_vec();
        if nw[0] * outward[0] + nw[1] * outward[1] + nw[2] * outward[2] < 0.0 {
            names.reverse();
        }
        let mut oes = Vec::new();
        for (i, a) in names.iter().enumerate() {
            let b = &names[(i + 1) % names.len()];
            let k = match special {
                Some(s) if key(a, b) == key("V1", "V2") => s.to_string(),
                _ => key(a, b),
            };
            let (start, e) = edges[&k].clone();
            oes.push(w.oe(e, &start == a));
        }
        let bound = w.bound(&oes, true, true);
        let reference = if outward[0].abs() < 0.5 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let plane = w.plane(origin, outward, reference);
        w.face(&[bound], plane, true)
    };
    let names = |ns: &[&str]| ns.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let side = |a: &str, b: &str, extra: &[&str]| {
        let mut ns = vec![format!("{a}0")];
        ns.extend(extra.iter().map(|n| n.to_string()));
        ns.extend([format!("{a}1"), format!("{b}1"), format!("{b}0")]);
        ns
    };
    faces.push(face(&mut w, &section.iter().map(|s| format!("{}0", s.0)).collect::<Vec<_>>(), [-1.0, 0.0, 0.0], [0.0; 3], None));
    faces.push(face(&mut w, &section.iter().map(|s| format!("{}1", s.0)).collect::<Vec<_>>(), [1.0, 0.0, 0.0], [10.0, 0.0, 0.0], None));
    faces.push(face(&mut w, &side("A", "B", &[]), [0.0, 0.0, -1.0], [0.0; 3], None));
    faces.push(face(&mut w, &side("B", "C", &[]), [0.0, 1.0, 0.0], [0.0, 10.0, 0.0], None));
    faces.push(face(&mut w, &side("C", "D", &[]), [0.0, 0.0, 1.0], [0.0, 10.0, 2.0], None));
    if lens.is_some() {
        faces.push(face(&mut w, &names(&["D0", "E0", "V1", "V2", "E1", "D1"]), [0.0, -1.0, 0.0], [0.0, 5.0, 2.0], Some("lens-arc")));
        faces.push(face(&mut w, &names(&["E0", "F0", "F1", "E1", "V2", "V1"]), [0.0, 0.0, 1.0], [0.0, 5.0, 1.0], Some("lens-line")));
        // Line V1 to V2, arc back.
        let (l, a) = (edges["lens-line"].1, edges["lens-arc"].1);
        let oes = [w.oe(l, true), w.oe(a, false)];
        let bound = w.bound(&oes, true, true);
        let plane = w.plane([x1, 5.0, 1.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
        faces.push(w.face(&[bound], plane, true));
    } else {
        faces.push(face(&mut w, &side("D", "E", &[]), [0.0, -1.0, 0.0], [0.0, 5.0, 2.0], None));
        faces.push(face(&mut w, &side("E", "F", &[]), [0.0, 0.0, 1.0], [0.0, 5.0, 1.0], None));
    }
    faces.push(face(&mut w, &side("F", "A", &[]), [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], None));
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('Lens',#{shell})"));
    w.file_with_uncertainty(&[solid], 1e-5)
}

/// The arc radius whose sagitta over the lens's chord of 1e-4 mm is `s`: R = (h² + s²) / (2s),
/// h the half chord.
fn lens_radius(s: f64) -> f64 {
    let h = 5e-5;
    (h * h + s * s) / (2.0 * s)
}

/// A record's volume and SMLib's full check of it, as the kernel reads it.
fn volume_and_check(s: &Solid) -> (f64, solidcore_ops::check::CheckReport) {
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, true).unwrap();
    (body.mass_properties(1e-9).unwrap().volume, body.check(solidcore_ops::check::CheckLevel::All).unwrap())
}

/// #25731: a face between two edges on the same two vertices that lie within the tolerance of
/// each other is left out as it is read, its two edges made one, whether or not the read would
/// have taken it: kept, the body fails SMLib's check (Face tests #33, #34) and every operation
/// after it. The lens's arc bulges R − √(R² − h²) off its line (h = 5e-5): 1.54e-9 mm at the
/// file's R = 0.8128, and 5e-6 (half the tolerance) at R = 2.525e-4. Either reads as the plain
/// block, 8 faces, 150 mm³, and passes the check; the edge of the step face the arc was part of
/// is the line now, so the record has 20 edges and 14 vertices (V1 and V2 stay on it). An arc
/// bulging past the tolerance, 1.05e-5 or 2e-5, bounds a face the check takes: it is kept.
#[test]
fn a_face_between_two_edges_within_the_tolerance_is_left_out_as_read() {
    let plain = one_solid(&stepped_block(None));
    assert_eq!((plain.brep.faces.len(), plain.brep.edges.len(), plain.brep.vertices.len()), (8, 18, 12));
    let (volume, check) = volume_and_check(&plain);
    assert!((volume - 150.0).abs() < 1e-9 && check.is_valid(), "{volume} {check}");
    for (what, r) in [("as written", 0.8128), ("half the tolerance", lens_radius(5e-6))] {
        let s = one_solid(&stepped_block(Some(r)));
        assert_eq!((s.brep.faces.len(), s.brep.edges.len(), s.brep.vertices.len()), (8, 20, 14), "{what}: {:?}", s.notes);
        assert!(s.notes.iter().any(|n| n.starts_with("1 faces between two edges")), "{what}: {:?}", s.notes);
        for e in &s.brep.edges {
            assert_eq!(e.uses.len(), 2, "{what}: every edge bounds two faces");
        }
        let (volume, check) = volume_and_check(&s);
        assert!((volume - 150.0).abs() < 1e-9, "{what}: {volume}");
        assert!(check.is_valid(), "{what}: {check}");
    }
    for s in [1.05e-5, 2e-5] {
        let kept = one_solid(&stepped_block(Some(lens_radius(s))));
        assert_eq!(kept.brep.faces.len(), 9, "{s}: {:?}", kept.notes);
        assert!(!kept.notes.iter().any(|n| n.contains("faces between two edges")), "{s}: {:?}", kept.notes);
        let (volume, check) = volume_and_check(&kept);
        assert!((volume - 150.0).abs() < 1e-9, "{s}: {volume}");
        assert!(check.is_valid(), "{s}: {check}");
    }
}

/// #25731: on a sphere a loop of two edges bounds either what lies between them or all the rest
/// of the sphere, so a face of two coincident edges there is never taken for one to leave out.
/// The sphere of radius 10 is three faces here: a lens between V1 = 10 (cos δ, −sin δ, 0) and
/// V2 = 10 (cos δ, sin δ, 0) (δ = 1e-3, a chord of 0.02) split in two by a middle arc C, and the
/// rest of the sphere round it, bounded by the lens's two outer arcs A and B. The three arcs are
/// minor arcs of circles through V1 and V2 in planes turned −0.3, 0 and 0.3 rad about the chord
/// from the equator's, so they lie within 3.1e-6 of each other (their sagittas, 5e-6 and 5.23e-6,
/// turned 0.3 rad apart): the rest's two edges are each used
/// by one other face, a different one, as a lens's are; so is each half of the lens. All three
/// faces are kept (what the reader then makes of the rest, its seams and side, is as before).
#[test]
fn the_rest_of_a_sphere_round_a_lens_is_not_left_out() {
    let (rho, delta) = (10.0_f64, 1e-3_f64);
    let mut w = W::default();
    let p1 = [rho * det::cos(delta), -rho * det::sin(delta), 0.0];
    let p2 = [rho * det::cos(delta), rho * det::sin(delta), 0.0];
    let (v1, v2) = (w.vertex(p1), w.vertex(p2));
    // The arc from V1 to V2 on the circle in the plane through the chord whose normal is
    // (cos φ, 0, sin φ), φ = π/2 + tilt: its centre d n, d = n · V1, its frame's x towards the
    // chord's midpoint, so its parameter runs from V1 to V2 over the short way.
    let arc = |w: &mut W, tilt: f64| {
        let phi = std::f64::consts::FRAC_PI_2 + tilt;
        let n = [det::cos(phi), 0.0, det::sin(phi)];
        let d = n[0] * p1[0] + n[2] * p1[2];
        let centre = [d * n[0], 0.0, d * n[2]];
        let to_mid = sub3([rho * det::cos(delta), 0.0, 0.0], centre);
        let x = to_mid.map(|c| c / len3(to_mid));
        let circle = w.circle(centre, n, x, (rho * rho - d * d).sqrt());
        w.add(format!("EDGE_CURVE('',#{v1},#{v2},#{circle},.T.)"))
    };
    let (a, c, b) = (arc(&mut w, -0.3), arc(&mut w, 0.0), arc(&mut w, 0.3));
    let frame = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let sphere = w.add(format!("SPHERICAL_SURFACE('',#{frame},{})", real(rho)));
    // Seen from outside the lens runs A out along its lower side (z < 0), back along its upper.
    let face = |w: &mut W, out: u64, back: u64| {
        let oes = [w.oe(out, true), w.oe(back, false)];
        let bound = w.bound(&oes, true, true);
        w.face(&[bound], sphere, true)
    };
    // The rest first, so it is the first face the new pass would look at.
    let faces = [face(&mut w, b, a), face(&mut w, a, c), face(&mut w, c, b)];
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('ball',#{shell})"));
    let r = read_solids(&w.file_with_uncertainty(&[solid], 1e-5));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    let [s] = r.solids.as_slice() else { panic!("{} solids", r.solids.len()) };
    assert!(!s.notes.iter().any(|n| n.contains("faces between two edges")), "{:?}", s.notes);
    let mut kept = s.face_origin.clone();
    kept.sort_unstable();
    assert_eq!(kept, faces.to_vec(), "{:?}", s.notes);
}

/// #25731: a blind hole of radius 0.4 mm, 5 mm deep, in a 10 mm cube, in a file of 1 mm
/// uncertainty, its wall written as two half cylinders and its floor as a disc bounded by the
/// two halves of its rim. The two halves lie within the uncertainty of each other as sets (no
/// point of either is farther than the diameter, 0.8 mm, from the other, which the kernel
/// proves), and each is longer than it (πr = 1.26 mm), but they run opposite ways round the
/// floor, not alongside each other: the floor is no sliver, and is kept (nor does a wall take
/// the other half of the rim). 9 faces: the cube's 6, the two half walls and the floor; the
/// cube less the hole, 1000 − 5πr² = 1000 − 0.8π mm³.
#[test]
fn the_floor_of_a_hole_narrower_than_the_tolerance_is_kept() {
    let (r, c, top, floor) = (0.4_f64, [5.0, 5.0], 10.0, 5.0);
    let mut w = W::default();
    let p = |theta: f64, h: f64| [c[0] + r * det::cos(theta), c[1] + r * det::sin(theta), h];
    let pi = std::f64::consts::PI;
    // At angle 0 (P1, Q1) and π (P0, Q0), on the rim (P) and the floor (Q).
    let (p1, p0, q1, q0) = (p(0.0, top), p(pi, top), p(0.0, floor), p(pi, floor));
    let (vp1, vp0, vq1, vq0) = (w.vertex(p1), w.vertex(p0), w.vertex(q1), w.vertex(q0));
    // Each half of a circle about +z from angle 0 (the back, y > 5, from 0 to π) or from π
    // (the front, from π to 2π).
    let half = |w: &mut W, h: f64, from: u64, to: u64| {
        let k = w.circle([c[0], c[1], h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
        w.add(format!("EDGE_CURVE('',#{from},#{to},#{k},.T.)"))
    };
    let (top_back, top_front) = (half(&mut w, top, vp1, vp0), half(&mut w, top, vp0, vp1));
    let (floor_back, floor_front) = (half(&mut w, floor, vq1, vq0), half(&mut w, floor, vq0, vq1));
    // The seams, floor to rim.
    let s0 = w.line_edge((vq0, q0), (vp0, p0), true, 1.0);
    let s1 = w.line_edge((vq1, q1), (vp1, p1), true, 1.0);
    let mut inner = |w: &mut W, up: f64| {
        if up < 0.0 {
            return Vec::new();
        }
        // Clockwise about the top's normal: the angle falling.
        let oes = [w.oe(top_front, false), w.oe(top_back, false)];
        vec![w.bound(&oes, false, true)]
    };
    let mut faces = box_faces(&mut w, [0.0; 3], [10.0; 3], BoxStyle::default(), &mut inner);
    let a = w.axis([c[0], c[1], 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let cylinder = w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(r)));
    // Each half wall faces the axis (out of the material): its ring counter-clockwise in
    // (angle, height) about the cylinder's own normal, run the other way.
    for ring in [[(floor_back, true), (s0, true), (top_back, false), (s1, false)], [(floor_front, true), (s1, true), (top_front, false), (s0, false)]]
    {
        let oes: Vec<u64> = ring.iter().rev().map(|&(e, o)| w.oe(e, !o)).collect();
        let bound = w.bound(&oes, true, true);
        faces.push(w.face(&[bound], cylinder, false));
    }
    // The floor faces up, into the hole: the angle rising.
    let oes = [w.oe(floor_back, true), w.oe(floor_front, true)];
    let bound = w.bound(&oes, true, true);
    let plane = w.plane([c[0], c[1], floor], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    faces.push(w.face(&[bound], plane, true));
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('block',#{shell})"));
    let s = one_solid(&w.file_with_uncertainty(&[solid], 1.0));
    assert!(!s.notes.iter().any(|n| n.contains("faces between two edges")), "{:?}", s.notes);
    assert_eq!(s.brep.faces.len(), 9, "{:?}", s.notes);
    let (volume, check) = volume_and_check(&s);
    let expected = 1000.0 - 0.8 * pi;
    assert!((volume - expected).abs() < 1e-9 * expected, "{volume} vs {expected}");
    assert!(check.is_valid(), "{check}");
}

/// #25511: a closed solid whose wall is a surface of revolution written as two 180-degree
/// rational B-spline halves is recognised as its exact surface: a cylinder when the profile is
/// straight, a torus when the profile is a circular arc, and a canonicalised `PlacedRevolution`
/// when the profile is a general curve (a parabolic barrel), with valid solids and exact volumes.
#[test]
fn rational_bspline_revolution_halves_recognise_cylinder_torus_and_barrel() {
    let build_halves = |profile, circle| revolution_half_fixture(profile, circle, false);

    // 1. Straight-profile rational B-spline cylinder halves (R = 20, H = 30).
    let cyl = one_solid(&build_halves([([20.0, 0.0], 1.0), ([20.0, 15.0], 1.0), ([20.0, 30.0], 1.0)], None));
    let cyl_walls: Vec<_> =
        cyl.brep.faces.iter().filter(|f| matches!(f.surface, BSurface::Cylinder { radius, .. } if (radius - 20.0).abs() < 1e-6)).collect();
    assert_eq!(cyl_walls.len(), 2, "{:?}", cyl.brep.faces.iter().map(|f| &f.surface).collect::<Vec<_>>());
    let (cyl_body, _) = solidcore_ops::body::Body::from_record(&cyl.brep, false).unwrap();
    assert!(cyl_body.check(solidcore_ops::check::CheckLevel::All).unwrap().is_valid());
    let cyl_vol = cyl_body.mass_properties(1e-6).unwrap().volume;
    assert!((cyl_vol - PI * 400.0 * 30.0).abs() < 1e-3, "cyl volume {cyl_vol}");

    // 2. Tapered-profile rational B-spline cone frustum halves (r = 20 -> 10, H = 30).
    let cone = one_solid(&build_halves([([20.0, 0.0], 1.0), ([15.0, 15.0], 1.0), ([10.0, 30.0], 1.0)], None));
    let expected_half = det::atan(10.0_f64 / 30.0_f64);
    let cone_walls: Vec<_> = cone
        .brep
        .faces
        .iter()
        .filter(|f| matches!(f.surface, BSurface::Cone { half_angle, .. } if (half_angle - expected_half).abs() < 1e-6))
        .collect();
    assert_eq!(cone_walls.len(), 2, "{:?}", cone.brep.faces.iter().map(|f| &f.surface).collect::<Vec<_>>());
    let (cone_body, _) = solidcore_ops::body::Body::from_record(&cone.brep, false).unwrap();
    assert!(cone_body.check(solidcore_ops::check::CheckLevel::All).unwrap().is_valid());

    // 3. Spherical-belt rational B-spline halves (R = 20, -45°..+45° about z = 20).
    let s2 = std::f64::consts::FRAC_1_SQRT_2;
    let sphere = one_solid(&build_halves(
        [([20.0 * s2, 20.0 - 20.0 * s2], 1.0), ([20.0 * std::f64::consts::SQRT_2, 20.0], s2), ([20.0 * s2, 20.0 + 20.0 * s2], 1.0)],
        Some((0.0, 20.0, 20.0)),
    ));
    let sphere_walls: Vec<_> =
        sphere.brep.faces.iter().filter(|f| matches!(f.surface, BSurface::Sphere { radius, .. } if (radius - 20.0).abs() < 1e-6)).collect();
    assert_eq!(sphere_walls.len(), 2, "{:?}", sphere.brep.faces.iter().map(|f| &f.surface).collect::<Vec<_>>());
    let (sphere_body, _) = solidcore_ops::body::Body::from_record(&sphere.brep, false).unwrap();
    assert!(sphere_body.check(solidcore_ops::check::CheckLevel::All).unwrap().is_valid());

    // 4. Circular-arc rational B-spline torus halves (R_maj = 20, r_min = 10, 90° outer belt).
    let torus = one_solid(&build_halves(
        [
            ([20.0 + 10.0 * s2, 10.0 - 10.0 * s2], 1.0),
            ([20.0 + 10.0 * std::f64::consts::SQRT_2, 10.0], s2),
            ([20.0 + 10.0 * s2, 10.0 + 10.0 * s2], 1.0),
        ],
        Some((20.0, 10.0, 10.0)),
    ));
    let torus_walls: Vec<_> = torus
        .brep
        .faces
        .iter()
        .filter(|f| matches!(f.surface, BSurface::Torus { major_radius, minor_radius, .. } if (major_radius - 20.0).abs() < 1e-6 && (minor_radius - 10.0).abs() < 1e-6))
        .collect();
    assert_eq!(torus_walls.len(), 2, "{:?}", torus.brep.faces.iter().map(|f| &f.surface).collect::<Vec<_>>());
    let (torus_body, _) = solidcore_ops::body::Body::from_record(&torus.brep, false).unwrap();
    assert!(torus_body.check(solidcore_ops::check::CheckLevel::All).unwrap().is_valid());

    // 5. Parabolic barrel rational B-spline halves (R = 20, bulge 4, H = 30).
    let barrel = one_solid(&build_halves([([20.0, 0.0], 1.0), ([24.0, 15.0], 1.0), ([20.0, 30.0], 1.0)], None));
    let barrel_walls: Vec<_> = barrel.brep.faces.iter().filter(|f| matches!(f.surface, BSurface::PlacedRevolution { .. })).collect();
    assert_eq!(barrel_walls.len(), 2, "{:?}", barrel.brep.faces.iter().map(|f| &f.surface).collect::<Vec<_>>());
    let (barrel_body, _) = solidcore_ops::body::Body::from_record(&barrel.brep, false).unwrap();
    assert!(barrel_body.check(solidcore_ops::check::CheckLevel::All).unwrap().is_valid());

    // 6. OFFSET_SURFACE of a rational B-spline barrel must still succeed at both distance 0
    // (returning the recognised PlacedRevolution) and non-zero distance (offsetting the basis
    // spline instead of refusing PlacedRevolution).
    let mut w = W::default();
    let dir_xy = [(1.0, 0.0, 1.0), (1.0, 1.0, s2), (0.0, 1.0, 1.0), (-1.0, 1.0, s2), (-1.0, 0.0, 1.0)];
    let prof = [([20.0, 0.0], 1.0), ([24.0, 15.0], 1.0), ([20.0, 30.0], 1.0)];
    let mut rows = Vec::new();
    let mut wrows = Vec::new();
    for (ux, uy, wu) in dir_xy {
        let mut rpts = Vec::new();
        let mut rwts = Vec::new();
        for ([r, z], wv) in prof {
            let pid = w.pt([ux * r, uy * r, z]);
            rpts.push(format!("#{pid}"));
            rwts.push(real(wu * wv));
        }
        rows.push(format!("({})", rpts.join(",")));
        wrows.push(format!("({})", rwts.join(",")));
    }
    let sf = w.add(format!(
        "(BOUNDED_SURFACE()B_SPLINE_SURFACE(2,2,({}),.UNSPECIFIED.,.F.,.F.,.F.)B_SPLINE_SURFACE_WITH_KNOTS((3,2,3),(3,3),(0.,0.5,1.),(0.,1.),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({}))REPRESENTATION_ITEM('')SURFACE())",
        rows.join(","),
        wrows.join(",")
    ));
    let off0 = w.add(format!("OFFSET_SURFACE('',#{sf},0.,.F.)"));
    let off1 = w.add(format!("OFFSET_SURFACE('',#{sf},1.,.F.)"));
    let ex = parse(&w.s);
    let mut r = crate::read::Reader::new(&ex, crate::read::Units::default());
    let s0 = r.surface(off0).unwrap();
    let s1 = r.surface(off1).unwrap();
    let ext = swept::Extent { points: Vec::new(), seam: Vec::new(), walks: Vec::new(), curves: Vec::new() };
    let (m0, _) = swept::map_surface(&s0, &ext, 1e-3, true).unwrap();
    assert!(matches!(m0, BSurface::PlacedRevolution { .. }), "{m0:?}");
    let (m1, _) = swept::map_surface(&s1, &ext, 1e-3, true).unwrap();
    assert!(matches!(m1, BSurface::Spline { .. } | BSurface::RationalSpline { .. }), "{m1:?}");
}

/// Clamped knot vector of `degree` over `count` control points: multiplicity `degree + 1` at each end.
fn clamped_knots(count: usize, degree: usize) -> Vec<f64> {
    let mut knots = Vec::with_capacity(count + degree + 1);
    let end = (count - degree) as f64;
    knots.extend(std::iter::repeat_n(0.0, degree + 1));
    for i in 1..count - degree {
        knots.push(i as f64);
    }
    knots.extend(std::iter::repeat_n(end, degree + 1));
    knots
}

/// Distinct knots and multiplicities of a clamped degree-2 spline, as a STEP knot list writes them.
fn degree2_step_knots(count: usize) -> (String, String) {
    let distinct = count - 1;
    let mut mults = String::new();
    let mut knots = String::new();
    for k in 0..distinct {
        if k > 0 {
            mults.push(',');
            knots.push(',');
        }
        let m = if k == 0 || k + 1 == distinct { 3 } else { 1 };
        let _ = write!(mults, "{m}");
        let _ = write!(knots, "{k}");
    }
    (mults, knots)
}

/// One open degree-2 B-spline on the line from the origin along x, `count` control points a millimetre apart.
/// An open line does not close a shell, so the curve is the file's only geometry item.
fn step_degree2_line(count: usize) -> (p21::Exchange, u64) {
    let mut w = W::default();
    for i in 0..count {
        w.pt([i as f64, 0.0, 0.0]);
    }
    let mut refs = String::new();
    for i in 1..=count {
        if i > 1 {
            refs.push(',');
        }
        let _ = write!(refs, "#{i}");
    }
    let (mults, knots) = degree2_step_knots(count);
    let curve = w.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',2,({refs}),.UNSPECIFIED.,.F.,.F.,({mults}),({knots}),.UNSPECIFIED.)"));
    (w.file(&[curve]), curve)
}

/// The record curve of [`step_degree2_line`]: the parsed B-spline, then the same knot expansion an edge uses.
fn map_step_spline(count: usize) -> Result<BCurve, String> {
    let (ex, id) = step_degree2_line(count);
    let geom = crate::read::Reader::new(&ex, crate::read::Units { len: 1.0, ang: 1.0 }).curve(id)?;
    let crate::geom::Curve::BSpline(b) = geom.as_ref() else {
        return Err("parsed curve is not a B-spline".into());
    };
    if b.points.len() != count {
        return Err(format!("parsed curve kept {} control points", b.points.len()));
    }
    let knots = super::full_knots(&b.knots, &b.multiplicities, b.points.len(), b.degree)?;
    crate::assembly::spline_curve(b.degree, knots, &b.points, b.weights.as_deref())
}

fn spline_controls(curve: &BCurve) -> usize {
    match curve {
        BCurve::Spline { points, .. } => points.len(),
        BCurve::RationalSpline { homogeneous, .. } => homogeneous.len(),
        _ => 0,
    }
}

#[test]
fn a_spline_at_the_record_cap_imports_and_one_past_it_is_refused() {
    let at_cap = map_step_spline(131_072);
    let past = map_step_spline(131_073);
    let mut problems = String::new();
    match at_cap.as_ref().map(spline_controls) {
        Ok(131_072) => {}
        Ok(n) => {
            let _ = write!(problems, "at the cap kept {n} controls; ");
        }
        Err(e) => {
            let _ = write!(problems, "at the cap: {e}; ");
        }
    }
    match &past {
        Err(e) if e.contains("131073") || e.contains("131_073") => {}
        Err(e) => {
            let _ = write!(problems, "one past: {e}");
        }
        Ok(c) => {
            let _ = write!(problems, "one past imported {} controls", spline_controls(c));
        }
    }
    assert!(problems.is_empty(), "{problems}");
}

/// A quadratic open strip, 10 mm wide: two long degree-2 edges, two short lines, one 5001 by 2 spline surface.
fn quadratic_open_strip(count: usize) -> p21::Exchange {
    let mut w = W::default();
    let width = 10.0;
    let mut low = Vec::with_capacity(count);
    let mut high = Vec::with_capacity(count);
    for i in 0..count {
        let x = i as f64;
        low.push(w.pt([x, 0.0, 0.0]));
        high.push(w.pt([x, width, 0.0]));
    }
    let (mults, knots) = degree2_step_knots(count);
    let curve = |w: &mut W, ids: &[u64]| {
        w.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',2,({}),.UNSPECIFIED.,.F.,.F.,({mults}),({knots}),.UNSPECIFIED.)", list(ids)))
    };
    let (bottom_c, top_c) = (curve(&mut w, &low), curve(&mut w, &high));
    let (x0, x1) = (0.0, (count - 1) as f64);
    let (p00, p10, p11, p01) = ([x0, 0.0, 0.0], [x1, 0.0, 0.0], [x1, width, 0.0], [x0, width, 0.0]);
    let (v00, v10, v11, v01) = (w.vertex(p00), w.vertex(p10), w.vertex(p11), w.vertex(p01));
    let bottom = w.add(format!("EDGE_CURVE('',#{v00},#{v10},#{bottom_c},.T.)"));
    let top = w.add(format!("EDGE_CURVE('',#{v01},#{v11},#{top_c},.T.)"));
    let far = w.line_edge((v10, p10), (v11, p11), true, width);
    let near = w.line_edge((v00, p00), (v01, p01), true, width);
    let uses = [w.oe(bottom, true), w.oe(far, true), w.oe(top, false), w.oe(near, false)];
    let bound = w.bound(&uses, true, true);
    let rows = low.iter().zip(&high).map(|(a, b)| format!("(#{a},#{b})")).collect::<Vec<_>>().join(",");
    let surface =
        w.add(format!("B_SPLINE_SURFACE_WITH_KNOTS('',2,1,({rows}),.UNSPECIFIED.,.F.,.F.,.F.,({mults}),(2,2),({knots}),(0.,1.),.UNSPECIFIED.)"));
    let face = w.face(&[bound], surface, true);
    let shell = w.add(format!("OPEN_SHELL('',(#{face}))"));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('strip',(#{shell}))"));
    w.file(&[model])
}

#[test]
fn a_spline_strip_above_4096_control_points_imports_with_every_point() {
    let count = 2 * 2500 + 1;
    let s = one_solid(&quadratic_open_strip(count));
    assert!(s.sheet);
    assert_eq!(s.brep.faces.len(), 1);
    let BSurface::Spline { points, .. } = &s.brep.faces[0].surface else { panic!("the face is not a spline surface") };
    assert_eq!((points.len(), points[0].len()), (5001, 2));
}

/// A net of 520 × 520 points (270,400, past the evaluator's old cap of 2^18, which refused
/// it) is a valid surface of 8.7 MB: it is taken whole, every point kept.
#[test]
fn a_spline_surface_of_520_by_520_control_points_is_taken_whole() {
    let n = 520;
    let knots = clamped_knots(n, 1);
    let net: Vec<Vec<[f64; 3]>> = (0..n).map(|i| (0..n).map(|j| [i as f64, j as f64, 0.0]).collect()).collect();
    match crate::assembly::spline_surface([1, 1], [knots.clone(), knots], &net, None) {
        Ok(BSurface::Spline { points, .. }) => {
            assert_eq!((points.len(), points[0].len()), (n, n));
            assert_eq!(points[n - 1][n - 1], [(n - 1) as f64, (n - 1) as f64, 0.0]);
        }
        other => panic!("a 520 by 520 net was not taken as a spline: {other:?}"),
    }
}

/// A net past the STEP reader's own bound of `MAX_CTRL` points (1,000,000, which stays) is
/// refused by name: 1001 × 1000 points.
#[test]
fn a_spline_surface_past_the_readers_point_bound_is_refused() {
    let (nu, nv) = (1001, 1000);
    let net: Vec<Vec<[f64; 3]>> = (0..nu).map(|i| (0..nv).map(|j| [i as f64, j as f64, 0.0]).collect()).collect();
    match crate::assembly::spline_surface([1, 1], [clamped_knots(nu, 1), clamped_knots(nv, 1)], &net, None) {
        Err(err) => assert!(err.contains("1001") && err.contains("control points"), "{err}"),
        Ok(_) => panic!("a 1001 by 1000 net was accepted"),
    }
}

#[test]
fn a_closed_spline_at_the_record_cap_refuses_a_knot_inserted_off_a_knot() {
    let count = 131_072;
    let degree = 2;
    let mut points = Vec::with_capacity(count);
    let turns = (count - 1) as f64;
    for i in 0..count - 1 {
        let t = std::f64::consts::TAU * (i as f64) / turns;
        points.push([10.0 * det::cos(t), 10.0 * det::sin(t), 0.0]);
    }
    let first = points[0];
    points.push(first);
    let curve = BCurve::Spline { knots: clamped_knots(count, degree), points };
    let err = crate::kernel::restart_curve(&curve, 0.500123456).unwrap_err();
    assert!(err.contains("control points"), "{err}");
}

/// A closed clamped spline of `count` points (the first point repeated last) of `degree`.
fn closed_clamped_circle(count: usize, degree: usize) -> BCurve {
    let turns = (count - 1) as f64;
    let mut points: Vec<[f64; 3]> = (0..count - 1)
        .map(|i| {
            let t = std::f64::consts::TAU * (i as f64) / turns;
            [10.0 * det::cos(t), 10.0 * det::sin(t), 0.0]
        })
        .collect();
    points.push(points[0]);
    BCurve::Spline { knots: clamped_knots(count, degree), points }
}

/// Restarting off a knot cuts the curve at the seam into a tail over [start, end] and a head over
/// [0, start]. With the knots 0, 1, 2, ... and the seam in the first span, the tail keeps all
/// `count - degree - 1` interior knots and gains `degree + 1` at the seam, so it has `count`
/// points; the head has no interior knot, so `degree + 1`; they share the seam point. The curve
/// restarted has `count + degree` points. A record never holds one past the cap: the count is
/// refused by the same message as an imported curve's, before any record is made.
#[test]
fn a_restart_that_grows_a_spline_past_the_record_cap_is_refused_with_its_count() {
    for degree in [2, 3, 16] {
        let grown = 131_072 + degree;
        let curve = closed_clamped_circle(131_072, degree);
        let err = crate::kernel::restart_curve(&curve, 0.500123456).unwrap_err();
        assert_eq!(err, format!("a B-spline with {grown} control points"), "degree {degree}");
    }
    // One point short of that growth lands on the cap exactly, and is a record.
    for degree in [2, 3] {
        let curve = closed_clamped_circle(131_072 - degree, degree);
        match crate::kernel::restart_curve(&curve, 0.500123456) {
            Ok(BCurve::Spline { points, .. }) => assert_eq!(points.len(), 131_072, "degree {degree}"),
            other => panic!("degree {degree}: {other:?}"),
        }
    }
}

/// Clamping an unclamped spline cuts it to [knots[degree], knots[count]], inserting a knot to full
/// multiplicity at each end. The cut keeps the `count - degree - 1` knots between its ends at
/// most, and adds `degree + 1`, so it never has more than `count` points: a spline within the cap
/// stays within it, and one past the cap is refused with its count.
#[test]
fn clamping_never_grows_a_spline_past_the_record_cap() {
    let degree = 2;
    let uniform = |count: usize| (0..count + degree + 1).map(|i| i as f64).collect::<Vec<_>>();
    let points = |count: usize| (0..count).map(|i| [i as f64, (i % 7) as f64, 0.0, 1.0]).collect::<Vec<_>>();
    let (knots, controls) = crate::assembly::clamped(degree, uniform(131_072), points(131_072)).unwrap();
    assert_eq!(controls.len(), 131_072);
    assert_eq!(knots.len(), 131_072 + degree + 1);
    let err = crate::assembly::clamped(degree, uniform(131_073), points(131_073)).unwrap_err();
    assert!(err.contains("a B-spline with 131073 control points"), "{err}");
}

/// A block `poles - 1` x 10 x 10 mm whose top is one cubic B-spline surface of `poles` x 2
/// control points a millimetre apart, at height 10 + sin(x / 40); its two long edges cubic
/// B-spline curves on those poles, its other faces planes. Faces face out of the material.
fn spline_lid_block(poles: usize) -> p21::Exchange {
    spline_lid_block_with_orientation(poles, true)
}

fn spline_lid_block_with_orientation(poles: usize, outward: bool) -> p21::Exchange {
    spline_lid_block_with_top(poles, outward, &|x| 10.0 + det::sin(x / 40.0))
}

/// [`spline_lid_block_with_orientation`] with the lid's control points at heights `top(x)`.
fn spline_lid_block_with_top(poles: usize, outward: bool, top: &dyn Fn(f64) -> f64) -> p21::Exchange {
    let mut w = W::default();
    let length = (poles - 1) as f64;
    let corners: [V; 4] = [[0.0, 0.0, 0.0], [length, 0.0, 0.0], [length, 10.0, 0.0], [0.0, 10.0, 0.0]];
    let lids: [V; 4] = [[0.0, 0.0, top(0.0)], [length, 0.0, top(length)], [length, 10.0, top(length)], [0.0, 10.0, top(0.0)]];
    let low: Vec<(u64, V)> = corners.iter().map(|p| (w.vertex(*p), *p)).collect();
    let high: Vec<(u64, V)> = lids.iter().map(|p| (w.vertex(*p), *p)).collect();
    let (spans, degree) = (poles - 3, 3);
    let mults = (0..=spans).map(|i| if i == 0 || i == spans { degree + 1 } else { 1 }.to_string()).collect::<Vec<_>>().join(",");
    let knots = (0..=spans).map(|i| format!("{i}.")).collect::<Vec<_>>().join(",");
    let rows: Vec<Vec<u64>> = [0.0, 10.0].iter().map(|&y| (0..poles).map(|i| w.pt([i as f64, y, top(i as f64)])).collect()).collect();
    let curve = |w: &mut W, ids: &[u64]| {
        w.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',{degree},({}),.UNSPECIFIED.,.F.,.F.,({mults}),({knots}),.UNSPECIFIED.)", list(ids)))
    };
    let (front_c, back_c) = (curve(&mut w, &rows[0]), curve(&mut w, &rows[1]));
    let front = w.add(format!("EDGE_CURVE('',#{},#{},#{front_c},.T.)", high[0].0, high[1].0));
    let back = w.add(format!("EDGE_CURVE('',#{},#{},#{back_c},.T.)", high[3].0, high[2].0));
    let mut line = |a: (u64, V), z: (u64, V)| {
        let d = sub3(z.1, a.1);
        w.line_edge(a, z, true, len3(d))
    };
    let (ab, bc, dc, da) = (line(low[0], low[1]), line(low[1], low[2]), line(low[3], low[2]), line(low[3], low[0]));
    let (a_up, b_up, c_up, d_up) = (line(low[0], high[0]), line(low[1], high[1]), line(low[2], high[2]), line(low[3], high[3]));
    let (top_left, top_right) = (line(high[0], high[3]), line(high[1], high[2]));
    let net = rows[0].iter().zip(&rows[1]).map(|(f, k)| format!("(#{f},#{k})")).collect::<Vec<_>>().join(",");
    let lid = w
        .add(format!("B_SPLINE_SURFACE_WITH_KNOTS('',{degree},1,({net}),.UNSPECIFIED.,.F.,.F.,.F.,({mults}),(2,2),({knots}),(0.,1.),.UNSPECIFIED.)"));
    let face = |w: &mut W, uses: &[(u64, bool)], surface: u64| {
        let oes: Vec<u64> = uses.iter().map(|&(e, o)| w.oe(e, o)).collect();
        let bound = w.bound(&oes, true, true);
        w.face(&[bound], surface, true)
    };
    let mut faces = vec![face(&mut w, &[(front, true), (top_right, true), (back, false), (top_left, false)], lid)];
    let planes: [(V, V, V, [(u64, bool); 4]); 5] = [
        ([0.0, 0.0, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [(da, false), (dc, true), (bc, false), (ab, false)]),
        ([0.0, 0.0, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [(ab, true), (b_up, true), (front, false), (a_up, false)]),
        ([0.0, 10.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [(d_up, true), (back, true), (c_up, false), (dc, false)]),
        ([0.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [(a_up, true), (top_left, true), (d_up, false), (da, true)]),
        ([length, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [(bc, true), (c_up, true), (top_right, false), (b_up, false)]),
    ];
    for (o, z, x, uses) in planes {
        let p = w.plane(o, z, x);
        faces.push(face(&mut w, &uses, p));
    }
    let shell = w.add(format!("CLOSED_SHELL('',({}))", list(&faces)));
    let shell = if outward { shell } else { w.add(format!("ORIENTED_CLOSED_SHELL('',*,#{shell},.F.)")) };
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('spline lid',#{shell})"));
    w.file(&[solid])
}

/// #25446 let a spline of more than 4096 control points in; the orientation check of a solid
/// holding one evaluated every cell of its volume enclosure first (27,000 for this block,
/// 1.5 s; 1,300 s for one real assembly). A shell with such a net is now checked within a work
/// budget: past it, its sign is not certified and the shell is kept as the file writes it,
/// as any shell whose sign is not certified is, so the block still reads whole and facing
/// out (`a_block_with_a_4400_point_spline_lid_imports_whole_facing_out` in the kernel crate
/// measures it). A shell of small nets is certified as before.
#[test]
fn a_shell_with_a_net_past_4096_controls_is_oriented_within_a_work_budget() {
    let s = one_solid(&spline_lid_block(4_400));
    assert_eq!(s.brep.faces.len(), 6);
    let BSurface::Spline { points, .. } = &s.brep.faces[0].surface else { panic!("the lid is not a spline surface") };
    assert_eq!((points.len(), points[0].len()), (4_400, 2));
    let (big, estimate) = crate::kernel::sign_cells_estimate(&s.brep, 0);
    assert!(big && estimate > 6 * 4_000, "{estimate}");
    let err = crate::kernel::shell_volume_positive(&s.brep, 0).unwrap_err();
    assert!(err.contains("work budget"), "{err}");

    let small = one_solid(&spline_lid_block(1_000));
    assert!(!crate::kernel::sign_cells_estimate(&small.brep, 0).0);
    assert_eq!(crate::kernel::shell_volume_positive(&small.brep, 0), Ok(true));
}

/// A long spline can need many enclosure cells even when each net fits the old size limit.
/// Both blocks have consistently inward faces. Only the cheaper sign check turns its shell.
#[test]
fn a_solid_is_turned_outward_only_within_a_work_budget() {
    let budget = 1 << 14;
    for (poles, turns_outward) in [(3_500, false), (1_000, true)] {
        let solid = one_solid(&spline_lid_block_with_orientation(poles, false));
        assert!(!solid.sheet);
        assert_eq!(counts(&solid.brep), [2, 1, 6, 12, 8]);
        assert!(solid.turned.is_empty(), "the file's faces already agree");
        let (big, estimate) = crate::kernel::sign_cells_estimate(&solid.brep, 0);
        assert!(!big, "each spline net fits the old limit");
        assert_eq!(estimate <= budget, turns_outward, "{poles} poles: {estimate} estimated cells, budget {budget}");
        let Shell::Faces { faces, .. } = &solid.brep.shells[0] else { panic!("expected a closed shell of faces") };
        assert!(
            faces.iter().all(|face| face.forward == turns_outward),
            "{poles} poles: {estimate} estimated cells, budget {budget}; import notes: {:?}",
            solid.notes
        );
    }
}

/// #24948: a solid without voids that the file writes consistently is kept facing as written on a
/// quadrature estimate of its volume when that agrees with the file; only an estimate that
/// disagrees (or is near 0) asks for the certified sign, and only a certified negative sign turns
/// it. The estimate of the 10 x 20 x 30 cube is its 6000 mm³, negated with its faces turned. The
/// outward spline-lid block's certified sign runs out of its work budget (on a coil or a twisted
/// fluted rod that took some 0.5 s per solid and still kept the file's sides); its estimate keeps
/// it facing out with no enclosure. The inward one is still certified, and turned only within the
/// budget (`a_solid_is_turned_outward_only_within_a_work_budget`).
#[test]
fn a_consistent_solid_facing_out_is_kept_on_its_volume_estimate() {
    let s = one_solid(&cube(BoxStyle::default()));
    let (volume, flux) = crate::kernel::shell_volume_estimate(&s.brep, 0).unwrap();
    assert!((volume - 6000.0).abs() < 1e-6 * 6000.0, "{volume}");
    assert!(flux >= volume, "{flux} {volume}");
    assert_eq!(crate::kernel::solid_faces_out(&s.brep, 0), Ok(true));

    let mut turned = s.brep.clone();
    let Shell::Faces { faces, .. } = &mut turned.shells[0] else { panic!("expected a closed shell of faces") };
    for side in faces {
        side.forward = !side.forward;
    }
    let (volume, _) = crate::kernel::shell_volume_estimate(&turned, 0).unwrap();
    assert!((volume + 6000.0).abs() < 1e-6 * 6000.0, "{volume}");
    assert_eq!(crate::kernel::solid_faces_out(&turned, 0), Ok(false), "a cube facing in is proved to");

    let lid = one_solid(&spline_lid_block_with_orientation(3_500, true));
    let Shell::Faces { faces, .. } = &lid.brep.shells[0] else { panic!("expected a closed shell of faces") };
    assert!(faces.iter().all(|face| face.forward));
    // its starting cells alone pass the budget
    assert!(crate::kernel::shell_volume_positive_within_budget(&lid.brep, 0).is_err());
    let (volume, flux) = crate::kernel::shell_volume_estimate(&lid.brep, 0).unwrap();
    assert!(volume > flux / 16.0, "{volume} {flux}");
    assert_eq!(crate::kernel::solid_faces_out(&lid.brep, 0), Ok(true));
}

/// #24948 with #21738: a solid the file writes inside out (a cube given through an
/// ORIENTED_CLOSED_SHELL `.F.`, and the curved spline-lid block written facing in) is still read
/// facing out. Its sides as written have a negative volume estimate, so the estimate never keeps
/// them; the certified check proves them inward and they are turned.
#[test]
fn an_inside_out_solid_is_still_turned_with_the_volume_estimate_first() {
    let mut w = W::default();
    let faces = box_faces(&mut w, [0.0; 3], [10.0, 20.0, 30.0], BoxStyle::default(), &mut |_, _| Vec::new());
    let shell = closed_shell(&mut w, &faces);
    let oriented = w.add(format!("ORIENTED_CLOSED_SHELL('',*,#{shell},.F.)"));
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('cube',#{oriented})"));
    let cube = one_solid(&w.file(&[solid]));
    let lid = one_solid(&spline_lid_block_with_orientation(1_000, false));
    for (name, s) in [("cube", cube), ("spline lid", lid)] {
        assert!(s.notes.iter().any(|n| n.contains("turned outward")), "{name}: {:?}", s.notes);
        let (volume, flux) = crate::kernel::shell_volume_estimate(&s.brep, 0).unwrap();
        assert!(volume > flux / 16.0, "{name} read: {volume} {flux}");
        // its sides as the file wrote them
        let mut written = s.brep.clone();
        let Shell::Faces { faces, .. } = &mut written.shells[0] else { panic!("expected a closed shell of faces") };
        for side in faces {
            side.forward = !side.forward;
        }
        let (volume, flux) = crate::kernel::shell_volume_estimate(&written, 0).unwrap();
        assert!(volume < -flux / 16.0, "{name} as written: {volume} {flux}");
        assert_eq!(crate::kernel::solid_faces_out(&written, 0), Ok(false), "{name}");
    }
}

/// #24948: the volume estimate is resolved to the knot spans a pcurve crosses, so a narrow
/// feature of a spline face between two of a fixed number of samples is not missed. The lid of
/// this 999 x 10 x 10 block, written facing in, has two of its 1,000 control points 4,000 mm up
/// (a spike some 2 mm wide near x = 983): 99,900 mm³ of block and 80,000 of spike (each interior
/// cubic basis integrates to 1 mm). The estimate of the sides as written is within 1% of
/// -179,900 mm³, so it never keeps them: the shell goes to the certified check.
#[test]
fn the_volume_estimate_sees_a_narrow_spike_on_a_spline_face() {
    let spike = |x: f64| if (982.5..984.5).contains(&x) { 4_010.0 } else { 10.0 };
    let s = one_solid(&spline_lid_block_with_top(1_000, false, &spike));
    let mut written = s.brep.clone();
    if s.notes.iter().any(|n| n.contains("turned outward")) {
        let Shell::Faces { faces, .. } = &mut written.shells[0] else { panic!("expected a closed shell of faces") };
        for side in faces {
            side.forward = !side.forward;
        }
    }
    let (volume, flux) = crate::kernel::shell_volume_estimate(&written, 0).unwrap();
    assert!((volume + 179_900.0).abs() < 0.01 * 179_900.0, "{volume} {flux}");
    assert_ne!(crate::kernel::solid_faces_out(&written, 0), Ok(true));
}

/// A 40 × 30 × 10 mm block with a pocket `depth` deep over x 10..30, y 10..20, its corners
/// rounded at `round` (0 for sharp), written as some writers write a step they find too shallow
/// to matter: the pocket's side walls left out, its floor (the plane z = 10 − depth) bounded by
/// the edges of the top's hole themselves, which lie in z = 10.
fn pocket_without_walls(depth: f64, round: f64) -> p21::Exchange {
    let mut w = W::default();
    let (x0, x1, y0, y1, h) = (10.0, 30.0, 10.0, 20.0, 10.0);
    // The rim, counter-clockwise about +z: four lines, and between them the corners' quarter arcs.
    let corners = [
        ([x1 - round, y0 + round], -FRAC_PI_2),
        ([x1 - round, y1 - round], 0.0),
        ([x0 + round, y1 - round], FRAC_PI_2),
        ([x0 + round, y0 + round], PI),
    ];
    let at = |c: [f64; 2], a: f64| [c[0] + round * det::cos(a), c[1] + round * det::sin(a), h];
    let mut points = Vec::new();
    for (c, a) in corners {
        points.push(at(c, a));
        if round > 0.0 {
            points.push(at(c, a + FRAC_PI_2));
        }
    }
    let vs: Vec<(u64, V)> = points.iter().map(|&p| (w.vertex(p), p)).collect();
    let n = vs.len();
    let mut rim = Vec::new();
    for k in 0..n {
        let (a, b) = (vs[k], vs[(k + 1) % n]);
        let e = if round > 0.0 && k % 2 == 0 {
            let (c, _) = corners[k / 2];
            let circle = w.circle([c[0], c[1], h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], round);
            w.add(format!("EDGE_CURVE('',#{},#{},#{circle},.T.)", a.0, b.0))
        } else {
            w.line_edge(a, b, true, 1.0)
        };
        rim.push(e);
    }
    let mut faces = box_faces(&mut w, [0.0; 3], [40.0, 30.0, h], BoxStyle::default(), &mut |w, sign| {
        if sign < 0.0 {
            return Vec::new();
        }
        let oes: Vec<u64> = rim.iter().rev().map(|&e| w.oe(e, false)).collect();
        vec![w.bound(&oes, false, true)]
    });
    let oes: Vec<u64> = rim.iter().map(|&e| w.oe(e, true)).collect();
    let bound = w.bound(&oes, true, true);
    let floor = w.plane([x0, y0, h - depth], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    faces.push(w.face(&[bound], floor, true));
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('pocket',#{shell})"));
    w.file_with_uncertainty(&[solid], 1e-5)
}

/// A rod of radius 10 about z from z = 0 to 30 with a flat `depth` deep cut in it from z = 10 to
/// 20 (the plane x = depth − 10), its two end walls (each a circular segment in z = 10 and
/// z = 20) left out: the flat is bounded by the rod's lines along it and by the rod's own arcs
/// at its ends, which lie up to `depth` off it.
fn flat_without_end_walls(depth: f64) -> p21::Exchange {
    let mut w = W::default();
    let (r, l) = (10.0, 30.0);
    let (x, c) = (r - depth, (r * r - (r - depth) * (r - depth)).sqrt());
    let circle = |w: &mut W, z: f64| w.circle([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r);
    // The rims, each one closed edge from (r, 0) round counter-clockwise about +z.
    let rims: Vec<u64> = [0.0, l]
        .into_iter()
        .map(|z| {
            let v = w.vertex([r, 0.0, z]);
            let k = circle(&mut w, z);
            w.add(format!("EDGE_CURVE('',#{v},#{v},#{k},.T.)"))
        })
        .collect();
    // The window, about the angle π: A (y c, z 10), B (c, 20), C (−c, 20), D (−c, 10).
    let corner = |y: f64, z: f64| [-x, y, z];
    let [a, b, cc, d] = [corner(c, 10.0), corner(c, 20.0), corner(-c, 20.0), corner(-c, 10.0)].map(|p| (w.vertex(p), p));
    let ab = w.line_edge(a, b, true, 1.0);
    let cd = w.line_edge(cc, d, true, 1.0);
    let k20 = circle(&mut w, 20.0);
    let bc = w.add(format!("EDGE_CURVE('',#{},#{},#{k20},.T.)", b.0, cc.0));
    let k10 = circle(&mut w, 10.0);
    let ad = w.add(format!("EDGE_CURVE('',#{},#{},#{k10},.T.)", a.0, d.0));
    let mut faces = Vec::new();
    for (k, z) in [0.0, l].into_iter().enumerate() {
        let plane = w.plane([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let oe = w.oe(rims[k], k == 1);
        let bound = w.bound(&[oe], true, true);
        faces.push(w.face(&[bound], plane, k == 1));
    }
    let rod = {
        let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        w.add(format!("CYLINDRICAL_SURFACE('',#{a},{})", real(r)))
    };
    let (bottom, top) = (w.oe(rims[0], true), w.oe(rims[1], false));
    let window = [w.oe(ab, true), w.oe(bc, true), w.oe(cd, true), w.oe(ad, false)];
    let bounds = [w.bound(&[bottom], true, true), w.bound(&[top], false, true), w.bound(&window, false, true)];
    faces.push(w.face(&bounds, rod, true));
    let flat = w.plane([-x, 0.0, 15.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]);
    let around = [w.oe(ab, false), w.oe(ad, true), w.oe(cd, false), w.oe(bc, false)];
    let bound = w.bound(&around, true, true);
    faces.push(w.face(&[bound], flat, true));
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('flat',#{shell})"));
    w.file_with_uncertainty(&[solid], 1e-5)
}

/// A shallow step whose walls the file leaves out, its floor bounded by the edges of the face
/// above it 0.5 mm or more off the floor, past any tolerance (3 × 0.5 > 1 mm): the floor was left
/// out and the solid came in open. The walls are built again along the floor's normal, so the
/// solid is closed with exact geometry and passes the check; its volume is the formula's, by the
/// divergence theorem V = ∮ z n_z dA (the walls are vertical: they add nothing whether written or
/// not): 40 · 30 · 10 − depth · A, A the pocket's area, 20 · 10 − (4 − π) round² with its
/// corners rounded. The 0.1 mm pocket, covered by its edges' tolerances, is read as before (no
/// walls, its floor's edges given 0.15 mm tolerances, which SMLib's check still names).
#[test]
fn a_pocket_whose_side_walls_the_file_leaves_out_gets_them_back() {
    for (depth, round, walls) in [(0.5, 0.0, 4), (2.0, 0.0, 4), (0.5, 2.0, 8), (1.0, 3.0, 8), (0.1, 0.0, 0)] {
        let case = format!("depth {depth}, corners {round}");
        let s = one_solid(&pocket_without_walls(depth, round));
        assert!(!s.sheet, "{case}: {:?}", s.notes);
        let built = s.notes.iter().any(|n| n.starts_with(&format!("{walls} walls of steps")));
        assert_eq!(built, walls > 0, "{case}: {:?}", s.notes);
        let (volume, check) = volume_and_check(&s);
        let expected = 40.0 * 30.0 * 10.0 - depth * (200.0 - (4.0 - PI) * round * round);
        assert!((volume - expected).abs() <= 1e-6 * expected, "{case}: {volume} for {expected}");
        if walls > 0 {
            assert!(check.is_valid(), "{case}: {check}");
            // Every edge lies on both its faces: the walls take no raised tolerance.
            assert!(s.brep.edges.iter().all(|e| e.tolerance < 1e-3), "{case}: {:?}", s.notes);
        } else {
            // SMLib's check names this one's tolerances: only the faces say that no wall was added.
            assert_eq!(s.brep.faces.len(), 7, "{case}: {:?}", s.notes);
        }
    }
}

/// A flat cut 0.5 mm deep in a rod of radius 10, its two end walls (circular segments) left out
/// so the flat is bounded by the rod's arcs, which lie up to 0.5 mm off it: the flat was left out
/// and the rod came in open. Each end wall is built again in the arc's own plane, between the arc
/// and its chord on the flat. Volume: the rod, π r² 30, less the flat's 10 mm of circular segment
/// of height d, r² acos((r − d) / r) − (r − d) √(2 r d − d²).
#[test]
fn a_flat_on_a_rod_whose_end_walls_the_file_leaves_out_gets_them_back() {
    for depth in [0.5, 1.5] {
        let s = one_solid(&flat_without_end_walls(depth));
        assert!(!s.sheet, "{depth}: {:?}", s.notes);
        assert_eq!(s.brep.faces.len(), 6, "{depth}: {:?}", s.notes);
        assert!(s.notes.iter().any(|n| n.starts_with("2 walls of steps")), "{depth}: {:?}", s.notes);
        let (volume, check) = volume_and_check(&s);
        let r: f64 = 10.0;
        let segment = r * r * det::acos((r - depth) / r) - (r - depth) * (2.0 * r * depth - depth * depth).sqrt();
        let expected = PI * r * r * 30.0 - 10.0 * segment;
        assert!((volume - expected).abs() <= 1e-6 * expected, "{depth}: {volume} for {expected}");
        assert!(check.is_valid(), "{depth}: {check}");
    }
}

/// A step deeper than the walls built again (5 mm at most) is no wall left out: its floor
/// keeps the refusal, and the solid comes in open as before.
#[test]
fn a_floor_further_off_than_a_shallow_step_keeps_its_refusal() {
    let r = read_solids(&pocket_without_walls(6.0, 0.0));
    let refused = r.failures.iter().any(|f| f.message.contains("off the face's surface")) || r.solids.iter().any(|s| s.sheet);
    assert!(refused, "{:?} {:?}", r.failures, r.solids.iter().map(|s| &s.notes).collect::<Vec<_>>());
}

/// The block of [`pocket_without_walls`] with a round pocket of radius 5 about (20, 15), `depth`
/// deep, its wall left out: the floor's one edge is the top's closed circle.
fn round_pocket_without_wall(depth: f64) -> p21::Exchange {
    let mut w = W::default();
    let h = 10.0;
    let v = w.vertex([25.0, 15.0, h]);
    let circle = w.circle([20.0, 15.0, h], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 5.0);
    let rim = w.add(format!("EDGE_CURVE('',#{v},#{v},#{circle},.T.)"));
    let mut faces = box_faces(&mut w, [0.0; 3], [40.0, 30.0, h], BoxStyle::default(), &mut |w, sign| {
        if sign < 0.0 {
            return Vec::new();
        }
        let oe = w.oe(rim, false);
        vec![w.bound(&[oe], false, true)]
    });
    let oe = w.oe(rim, true);
    let bound = w.bound(&[oe], true, true);
    let floor = w.plane([20.0, 15.0, h - depth], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    faces.push(w.face(&[bound], floor, true));
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('round pocket',#{shell})"));
    w.file_with_uncertainty(&[solid], 1e-5)
}

/// A round pocket whose wall the file leaves out gets it back as a band of the cylinder about
/// the floor's normal through its rim: one closed solid of 8 faces, 40 · 30 · 10 − depth · 25 π.
#[test]
fn a_round_pocket_whose_wall_the_file_leaves_out_gets_it_back() {
    for depth in [0.5, 3.0] {
        let s = one_solid(&round_pocket_without_wall(depth));
        assert!(!s.sheet, "{depth}: {:?}", s.notes);
        assert_eq!(s.brep.faces.len(), 8, "{depth}: {:?}", s.notes);
        assert!(s.notes.iter().any(|n| n.starts_with("1 walls of steps")), "{depth}: {:?}", s.notes);
        let (volume, check) = volume_and_check(&s);
        let expected = 12000.0 - depth * 25.0 * PI;
        assert!((volume - expected).abs() <= 1e-6 * expected, "{depth}: {volume} for {expected}");
        assert!(check.is_valid(), "{depth}: {check}");
    }
}

/// Formula-generated exact half-revolution walls and planar caps.
/// `transpose` swaps the parameter directions and compensates the face sense.
fn revolution_half_fixture(profile: [([f64; 2], f64); 3], meridian_circle: Option<(f64, f64, f64)>, transpose: bool) -> p21::Exchange {
    let mut w = W::default();
    let s2 = std::f64::consts::FRAC_1_SQRT_2;
    let ([r0, z0], w0) = profile[0];
    let ([r1, z1], w1) = profile[1];
    let ([r2, z2], w2) = profile[2];
    let va = w.vertex([r0, 0.0, z0]);
    let vb = w.vertex([-r0, 0.0, z0]);
    let vc = w.vertex([r2, 0.0, z2]);
    let vd = w.vertex([-r2, 0.0, z2]);
    let c_bot = w.circle([0.0, 0.0, z0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r0);
    let c_top = w.circle([0.0, 0.0, z2], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r2);
    let e1 = w.add(format!("EDGE_CURVE('',#{va},#{vb},#{c_bot},.T.)"));
    let e2 = w.add(format!("EDGE_CURVE('',#{vb},#{va},#{c_bot},.T.)"));
    let e3 = w.add(format!("EDGE_CURVE('',#{vc},#{vd},#{c_top},.T.)"));
    let e4 = w.add(format!("EDGE_CURVE('',#{vd},#{vc},#{c_top},.T.)"));
    let meridian_curve = |w: &mut W, sign: f64| {
        if let Some((rc, zc, rad)) = meridian_circle {
            // Circle in the xz-plane centred at (sign * rc, 0, zc), sweeping from z0 to z2.
            return w.circle([sign * rc, 0.0, zc], [0.0, -sign, 0.0], [sign, 0.0, 0.0], rad);
        }
        let p0 = w.pt([sign * r0, 0.0, z0]);
        let p1 = w.pt([sign * r1, 0.0, z1]);
        let p2 = w.pt([sign * r2, 0.0, z2]);
        if (w1 - 1.0).abs() < 1e-12 {
            w.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',2,(#{p0},#{p1},#{p2}),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.)"))
        } else {
            w.add(format!(
                "(BOUNDED_CURVE()B_SPLINE_CURVE(2,(#{p0},#{p1},#{p2}),.UNSPECIFIED.,.F.,.F.)B_SPLINE_CURVE_WITH_KNOTS((3,3),(0.,1.),.UNSPECIFIED.)CURVE()GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_CURVE(({},{},{}))REPRESENTATION_ITEM(''))",
                real(w0),
                real(w1),
                real(w2)
            ))
        }
    };
    let sc0 = meridian_curve(&mut w, 1.0);
    let sc1 = meridian_curve(&mut w, -1.0);
    let s0 = w.add(format!("EDGE_CURVE('',#{va},#{vc},#{sc0},.T.)"));
    let s1 = w.add(format!("EDGE_CURVE('',#{vb},#{vd},#{sc1},.T.)"));

    let half_surface = |w: &mut W, sign: f64| {
        let dir_xy = [(1.0, 0.0, 1.0), (1.0, 1.0, s2), (0.0, 1.0, 1.0), (-1.0, 1.0, s2), (-1.0, 0.0, 1.0)];
        let mut rows = Vec::new();
        let mut wrows = Vec::new();
        for (ux, uy, wu) in dir_xy {
            let mut rpts = Vec::new();
            let mut rwts = Vec::new();
            for ([r, z], wv) in profile {
                let pid = w.pt([sign * ux * r, sign * uy * r, z]);
                rpts.push(format!("#{pid}"));
                rwts.push(real(wu * wv));
            }
            rows.push(format!("({})", rpts.join(",")));
            wrows.push(format!("({})", rwts.join(",")));
        }
        if transpose {
            let transpose_rows = |rows: Vec<String>| {
                let cells: Vec<Vec<&str>> = rows.iter().map(|r| r.trim_matches(['(', ')']).split(',').collect()).collect();
                (0..3).map(|j| format!("({})", cells.iter().map(|r| r[j]).collect::<Vec<_>>().join(","))).collect::<Vec<_>>()
            };
            rows = transpose_rows(rows);
            wrows = transpose_rows(wrows);
        }
        let (um, vm, uk, vk) = if transpose { ("3,3", "3,2,3", "0.,1.", "0.,0.5,1.") } else { ("3,2,3", "3,3", "0.,0.5,1.", "0.,1.") };
        w.add(format!(
            "(BOUNDED_SURFACE()B_SPLINE_SURFACE(2,2,({}),.UNSPECIFIED.,.F.,.F.,.F.)B_SPLINE_SURFACE_WITH_KNOTS(({um}),({vm}),({uk}),({vk}),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({}))REPRESENTATION_ITEM('')SURFACE())",
            rows.join(","), wrows.join(",")
        ))
    };
    let sf0 = half_surface(&mut w, 1.0);
    let sf1 = half_surface(&mut w, -1.0);
    let b0_es = [w.oe(e1, true), w.oe(s1, true), w.oe(e3, false), w.oe(s0, false)];
    let b1_es = [w.oe(e2, true), w.oe(s0, true), w.oe(e4, false), w.oe(s1, false)];
    let b0 = w.bound(&b0_es, true, true);
    let b1 = w.bound(&b1_es, true, true);
    let f0 = w.face(&[b0], sf0, !transpose);
    let f1 = w.face(&[b1], sf1, !transpose);
    let p_bot = w.plane([0.0, 0.0, z0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let p_top = w.plane([0.0, 0.0, z2], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let b_bot_es = [w.oe(e2, false), w.oe(e1, false)];
    let b_top_es = [w.oe(e3, true), w.oe(e4, true)];
    let b_bot = w.bound(&b_bot_es, true, true);
    let b_top = w.bound(&b_top_es, true, true);
    let f_bot = w.face(&[b_bot], p_bot, false);
    let f_top = w.face(&[b_top], p_top, true);
    let shell = closed_shell(&mut w, &[f0, f1, f_bot, f_top]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('part',#{shell})"));
    w.file(&[solid])
}

fn revolution_sector_fixture(
    profile: [([f64; 2], f64); 3],
    meridian_circle: Option<(f64, f64, f64)>,
    transpose: bool,
    angles: [f64; 2],
    loop_start: usize,
    full_circle: bool,
    unit_spans: bool,
) -> p21::Exchange {
    let mut w = W::default();
    use solidcore::math::det::{cos, sin};
    let [a, b] = angles;
    let point = |r: f64, t: f64, z: f64| [r * cos(t), r * sin(t), z];
    let ([r0, z0], w0) = profile[0];
    let ([r1, z1], w1) = profile[1];
    let ([r2, z2], w2) = profile[2];
    let va = w.vertex(point(r0, a, z0));
    let vb = w.vertex(point(r0, b, z0));
    let vc = w.vertex(point(r2, a, z2));
    let vd = w.vertex(point(r2, b, z2));
    let angular_curve = |w: &mut W, radius: f64, z: f64| {
        if !unit_spans {
            return w.circle([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], radius);
        }
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for i in 0..9 {
            let weight = if i % 2 == 0 { 1.0 } else { std::f64::consts::FRAC_1_SQRT_2 };
            let t = f64::from(i) * PI / 4.0;
            let p = w.pt([radius * cos(t) / weight, radius * sin(t) / weight, z]);
            points.push(format!("#{p}"));
            weights.push(real(weight));
        }
        w.add(format!("(BOUNDED_CURVE()B_SPLINE_CURVE(2,({}),.UNSPECIFIED.,.T.,.F.)B_SPLINE_CURVE_WITH_KNOTS((3,2,2,2,3),(0.,1.,2.,3.,4.),.UNSPECIFIED.)CURVE()GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_CURVE(({}))REPRESENTATION_ITEM(''))", points.join(","), weights.join(",")))
    };
    let c_bot = angular_curve(&mut w, r0, z0);
    let c_top = angular_curve(&mut w, r2, z2);
    let e1 = w.add(format!("EDGE_CURVE('',#{va},#{vb},#{c_bot},.T.)"));
    let vmid = w.vertex(point(r2, if unit_spans { (a + b) / 2.0 } else { 0.0 }, z2));
    let e3 = w.add(format!("EDGE_CURVE('',#{vc},#{vmid},#{c_top},.T.)"));
    let e5 = w.add(format!("EDGE_CURVE('',#{vmid},#{vd},#{c_top},.T.)"));
    let meridian_curve = |w: &mut W, t: f64| {
        if let Some((rc, zc, rad)) = meridian_circle {
            // Circle in the xz-plane centred at (sign * rc, 0, zc), sweeping from z0 to z2.
            return w.circle(point(rc, t, zc), [sin(t), -cos(t), 0.0], [cos(t), sin(t), 0.0], rad);
        }
        let p0 = w.pt(point(r0, t, z0));
        let p1 = w.pt(point(r1, t, z1));
        let p2 = w.pt(point(r2, t, z2));
        if (w1 - 1.0).abs() < 1e-12 {
            w.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',2,(#{p0},#{p1},#{p2}),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.)"))
        } else {
            w.add(format!(
                "(BOUNDED_CURVE()B_SPLINE_CURVE(2,(#{p0},#{p1},#{p2}),.UNSPECIFIED.,.F.,.F.)B_SPLINE_CURVE_WITH_KNOTS((3,3),(0.,1.),.UNSPECIFIED.)CURVE()GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_CURVE(({},{},{}))REPRESENTATION_ITEM(''))",
                real(w0),
                real(w1),
                real(w2)
            ))
        }
    };
    let sc0 = meridian_curve(&mut w, a);
    let sc1 = meridian_curve(&mut w, b);
    let s0 = w.add(format!("EDGE_CURVE('',#{va},#{vc},#{sc0},.T.)"));
    let s1 = w.add(format!("EDGE_CURVE('',#{vb},#{vd},#{sc1},.T.)"));

    let half_surface = |w: &mut W, start: f64, end: f64| {
        let (start, end, count) = if full_circle { (0.0, 2.0 * PI, 9) } else { (start, end, 5) };
        let step = (end - start) / f64::from(count - 1);
        let dir_xy: Vec<_> = (0..count)
            .map(|i| {
                let t = start + f64::from(i) * step;
                let weight = if i % 2 == 0 { 1.0 } else { cos(step) };
                (cos(t) / weight, sin(t) / weight, weight)
            })
            .collect();
        let mut rows = Vec::new();
        let mut wrows = Vec::new();
        for (ux, uy, wu) in dir_xy {
            let mut rpts = Vec::new();
            let mut rwts = Vec::new();
            for ([r, z], wv) in profile {
                let pid = w.pt([ux * r, uy * r, z]);
                rpts.push(format!("#{pid}"));
                rwts.push(real(wu * wv));
            }
            rows.push(format!("({})", rpts.join(",")));
            wrows.push(format!("({})", rwts.join(",")));
        }
        if transpose {
            let transpose_rows = |rows: Vec<String>| {
                let cells: Vec<Vec<&str>> = rows.iter().map(|r| r.trim_matches(['(', ')']).split(',').collect()).collect();
                (0..3).map(|j| format!("({})", cells.iter().map(|r| r[j]).collect::<Vec<_>>().join(","))).collect::<Vec<_>>()
            };
            rows = transpose_rows(rows);
            wrows = transpose_rows(wrows);
        }
        let (cm, ck) = if unit_spans {
            ("3,2,2,2,3", "0.,1.,2.,3.,4.")
        } else if full_circle {
            ("3,2,2,2,3", "0.,0.25,0.5,0.75,1.")
        } else {
            ("3,2,3", "0.,0.5,1.")
        };
        let (uc, vc) = if full_circle && transpose {
            (".F.", ".T.")
        } else if full_circle {
            (".T.", ".F.")
        } else {
            (".F.", ".F.")
        };
        let (um, vm, uk, vk) = if transpose { ("3,3", cm, "0.,1.5707963267948966", ck) } else { (cm, "3,3", ck, "0.,1.5707963267948966") };
        w.add(format!(
            "(BOUNDED_SURFACE()B_SPLINE_SURFACE(2,2,({}),.UNSPECIFIED.,{uc},{vc},.F.)B_SPLINE_SURFACE_WITH_KNOTS(({um}),({vm}),({uk}),({vk}),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({}))REPRESENTATION_ITEM('')SURFACE())",
            rows.join(","), wrows.join(",")
        ))
    };
    let sf0 = half_surface(&mut w, a, b);
    let mut b0_es = [w.oe(s1, true), w.oe(e5, false), w.oe(e3, false), w.oe(s0, false), w.oe(e1, true)];
    b0_es.rotate_left(loop_start);
    let b0 = w.bound(&b0_es, true, true);
    let f0 = w.face(&[b0], sf0, !transpose);
    let pb = [0.0, 0.0, z0];
    let pt = [0.0, 0.0, z2];
    let vbase = w.vertex(pb);
    let vtop = w.vertex(pt);
    let lb0 = w.line_edge((vbase, pb), (va, point(r0, a, z0)), true, 1.0);
    let lb1 = w.line_edge((vbase, pb), (vb, point(r0, b, z0)), true, 1.0);
    let lt0 = w.line_edge((vtop, pt), (vc, point(r2, a, z2)), true, 1.0);
    let lt1 = w.line_edge((vtop, pt), (vd, point(r2, b, z2)), true, 1.0);
    let axis_edge = w.line_edge((vbase, pb), (vtop, pt), true, 1.0);
    let p_bot = w.plane(pb, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let p_top = w.plane(pt, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let b_bot_es = [w.oe(e1, false), w.oe(lb0, false), w.oe(lb1, true)];
    let b_top_es = [w.oe(e3, true), w.oe(e5, true), w.oe(lt1, false), w.oe(lt0, true)];
    let b_bot = w.bound(&b_bot_es, true, true);
    let b_top = w.bound(&b_top_es, true, true);
    let f_bot = w.face(&[b_bot], p_bot, false);
    let f_top = w.face(&[b_top], p_top, true);
    let p_a = w.plane(pb, [sin(a), -cos(a), 0.0], [cos(a), sin(a), 0.0]);
    let p_b = w.plane(pb, [sin(b), -cos(b), 0.0], [cos(b), sin(b), 0.0]);
    let a_es = [w.oe(lb0, true), w.oe(s0, true), w.oe(lt0, false), w.oe(axis_edge, false)];
    let b_es = [w.oe(axis_edge, true), w.oe(lt1, true), w.oe(s1, false), w.oe(lb1, false)];
    let a_bound = w.bound(&a_es, true, true);
    let b_bound = w.bound(&b_es, true, true);
    let f_a = w.face(&[a_bound], p_a, true);
    let f_b = w.face(&[b_bound], p_b, false);
    let shell = closed_shell(&mut w, &[f0, f_bot, f_top, f_a, f_b]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('part',#{shell})"));
    // Rigidly rotate the formula-generated points and directions: +Z becomes +Y.
    w.s =
        w.s.lines()
            .map(|line| {
                for tag in ["CARTESIAN_POINT('',(", "DIRECTION('',("] {
                    if let Some((prefix, tail)) = line.split_once(tag) {
                        let (coords, suffix) = tail.split_once(')').unwrap();
                        let c: Vec<f64> = coords.split(',').map(|n| n.parse().unwrap()).collect();
                        return format!("{prefix}{tag}{},{},{}){suffix}\n", real(c[0]), real(c[2]), real(-c[1]));
                    }
                }
                format!("{line}\n")
            })
            .collect();
    w.file(&[solid])
}

/// Swapping u and v reverses the surface normal. Negating same_sense preserves
/// the same material and boundary: a closed cylinder or parabolic barrel.
#[test]
fn rational_revolution_transposed_halves_remain_closed() {
    for bulge in [20.0, 24.0] {
        let ex = revolution_half_fixture([([20.0, 0.0], 1.0), ([bulge, 15.0], 1.0), ([20.0, 30.0], 1.0)], None, true);
        let solid = one_solid(&ex);
        let (body, _) = solidcore_ops::body::Body::from_record(&solid.brep, false).unwrap();
        assert!(body.check(solidcore_ops::check::CheckLevel::All).unwrap().is_valid());
    }
}

/// Exact quarter-round meridian, with a 195-degree sector crossing angle zero.
#[test]
fn rational_revolution_quarter_round_crosses_zero() {
    for loop_start in 0..5 {
        for angles in [[-2.4, 1.0], [-1.0, 2.4], [-3.0, 0.4], [-0.4, 3.0], [-2.0, 1.4]] {
            let ex = revolution_sector_fixture(
                [([15.0, 0.0], 1.0), ([15.0, 10.0], std::f64::consts::FRAC_1_SQRT_2), ([5.0, 10.0], 1.0)],
                Some((5.0, 0.0, 10.0)),
                true,
                angles,
                loop_start,
                false,
                false,
            );
            let (&id, _) = ex.entities.iter().find(|(_, e)| e.record("RATIONAL_B_SPLINE_SURFACE").is_some()).unwrap();
            let source = crate::read::Reader::new(&ex, crate::read::Units::default()).surface(id).unwrap();
            let ext = swept::Extent { points: Vec::new(), seam: Vec::new(), walks: Vec::new(), curves: Vec::new() };
            let (mapped, _) = swept::map_surface(&source, &ext, DEFAULT_TOLERANCE, true).unwrap();
            assert!(matches!(mapped, BSurface::PlacedRevolution { forward: false, .. }), "{mapped:?}");
            let eval = SurfaceEval::new(&mapped).unwrap();
            let start = eval.project(v3(source.point(0.5, 0.0).unwrap()), None, f64::INFINITY).unwrap();
            let end = eval.project(v3(source.point(0.5, 1.0).unwrap()), None, f64::INFINITY).unwrap();
            // The recognized angle crosses zero, rather than merely the source spline's parameter.
            assert!(start[0] > PI && end[0] > 0.0 && end[0] < PI);
            let solid = one_solid(&ex);
            let (body, _) = solidcore_ops::body::Body::from_record(&solid.brep, false).unwrap();
            assert!(body.check(solidcore_ops::check::CheckLevel::All).unwrap().is_valid());
        }
    }
}

/// A full-circle source trimmed across zero, with inner radii of 5–10% of
/// the meridian radius. All dimensions are synthetic.
#[test]
fn rational_revolution_near_axis_full_circle_crosses_zero() {
    for inner in [0.5, 0.8, 1.0] {
        for loop_start in 0..5 {
            let ex = revolution_sector_fixture(
                [([inner + 10.0, 0.0], 1.0), ([inner + 10.0, 10.0], std::f64::consts::FRAC_1_SQRT_2), ([inner, 10.0], 1.0)],
                Some((inner, 0.0, 10.0)),
                true,
                [-2.4, 1.0],
                loop_start,
                true,
                false,
            );
            let (&id, _) = ex.entities.iter().find(|(_, e)| e.record("RATIONAL_B_SPLINE_SURFACE").is_some()).unwrap();
            let source = crate::read::Reader::new(&ex, crate::read::Units::default()).surface(id).unwrap();
            let ext = swept::Extent { points: Vec::new(), seam: Vec::new(), walks: Vec::new(), curves: Vec::new() };
            let (mapped, _) = swept::map_surface(&source, &ext, DEFAULT_TOLERANCE, true).unwrap();
            assert!(matches!(mapped, BSurface::PlacedRevolution { forward: false, .. }), "{mapped:?}");
            let solid = one_solid(&ex);
            let (body, _) = solidcore_ops::body::Body::from_record(&solid.brep, false).unwrap();
            assert!(body.check(solidcore_ops::check::CheckLevel::All).unwrap().is_valid());
        }
    }
}

/// Four unit angular knot spans; the long sector ends on the source seam.
#[test]
fn rational_revolution_full_circle_sector_ends_on_seam() {
    for inset in [0.0, 1e-14] {
        for angles in [[-1.7 * PI, -inset], [0.3 * PI, 2.0 * PI - inset]] {
            for loop_start in 0..5 {
                let ex = revolution_sector_fixture(
                    [([14.0, 0.0], 1.0), ([14.0, 9.0], std::f64::consts::FRAC_1_SQRT_2), ([5.0, 9.0], 1.0)],
                    Some((5.0, 0.0, 9.0)),
                    true,
                    angles,
                    loop_start,
                    true,
                    true,
                );
                let (&id, _) = ex.entities.iter().find(|(_, e)| e.record("RATIONAL_B_SPLINE_SURFACE").is_some()).unwrap();
                let source = crate::read::Reader::new(&ex, crate::read::Units::default()).surface(id).unwrap();
                let ext = swept::Extent { points: Vec::new(), seam: Vec::new(), walks: Vec::new(), curves: Vec::new() };
                let (mapped, _) = swept::map_surface(&source, &ext, DEFAULT_TOLERANCE, true).unwrap();
                assert!(matches!(mapped, BSurface::PlacedRevolution { forward: false, .. }), "{mapped:?}");
                let solid = one_solid(&ex);
                let (body, _) = solidcore_ops::body::Body::from_record(&solid.brep, false).unwrap();
                assert!(body.check(solidcore_ops::check::CheckLevel::All).unwrap().is_valid());
            }
        }
    }
}

/// Control lines whose reversal has equal-length steps (`[A, B, A, A]`) or a multi-point zigzag
/// within `tol` are straightened by the chord-straightening pass within `tol`, while keeping every
/// point within `tol` of the original control net and clearing non-monotonicity checks.
#[test]
fn an_equal_length_foldback_and_zigzag_in_control_net_are_unfolded() {
    use solidcore::math::Point3;
    use solidcore::surface::surface::assert_valid::grid_has_non_monotonic_points_to_rounding;

    let tol = 1e-3;
    let check_case = |row: Vec<[f64; 3]>| {
        let straight = vec![[0.0, 2.0, 0.0], [1.0, 2.0, 0.0], [2.0, 2.0, 0.0], [3.0, 2.0, 0.0], [4.0, 2.0, 0.0], [5.0, 2.0, 0.0]];
        let net = BSurface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 1.0, 1.0, 1.0, 1.0],
            points: vec![straight, row.clone()],
        };
        let (unfolded, moved) = unfolded_surface(&net, tol).expect("foldback within tolerance");
        assert!(moved >= 1);
        let BSurface::Spline { points, .. } = &unfolded else { panic!("a spline") };
        for (p, orig) in points[1].iter().zip(&row) {
            let d = (det::powi(p[0] - orig[0], 2) + det::powi(p[1] - orig[1], 2) + det::powi(p[2] - orig[2], 2)).sqrt();
            assert!(d <= tol + 1e-12, "point moved {d} > {tol}");
        }
        let flat: Vec<Point3> = points.iter().flatten().map(|p| Point3::new(p[0], p[1], p[2])).collect();
        assert!(!grid_has_non_monotonic_points_to_rounding(&flat, 6, false, false).unwrap());
        assert!(unfolded_surface(&unfolded, tol).is_none());
    };

    // Equal-length out-and-back foldback (`x = 2.0 -> 2.0005 -> 2.0 -> 2.0`).
    check_case(vec![[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0005, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 0.0, 0.0], [5.0, 0.0, 0.0]]);

    // Multi-point zigzag whose returning step exceeds the prior step, all within `tol`.
    check_case(vec![[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0004, 0.0, 0.0], [1.9997, 0.0, 0.0], [2.0005, 0.0, 0.0], [5.0, 0.0, 0.0]]);

    // An equal-length out-and-back exceeding `tol` is left untouched.
    let far_net = BSurface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 1.0, 1.0, 1.0, 1.0],
        points: vec![
            vec![[0.0, 2.0, 0.0], [1.0, 2.0, 0.0], [2.0, 2.0, 0.0], [3.0, 2.0, 0.0], [4.0, 2.0, 0.0], [5.0, 2.0, 0.0]],
            vec![[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.002, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 0.0, 0.0], [5.0, 0.0, 0.0]],
        ],
    };
    assert!(unfolded_surface(&far_net, tol).is_none());

    // Overflowing homogeneous rehomogenization (`q * w_h -> inf`) must be rejected.
    let overflow_knots = vec![0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 1.0, 1.0, 1.0, 1.0];
    let w_big = 8.988e307;
    let overflow_curve = BCurve::RationalSpline {
        knots: overflow_knots.clone(),
        homogeneous: vec![
            [0.0, 0.0, 0.0, 1.0],
            [2.0, 0.0, 0.0, 1.0],
            [2.0004, 0.0, 0.0, 1.0],
            [1.9997 * w_big, 0.0, 0.0, w_big],
            [2.0005, 0.0, 0.0, 1.0],
            [5.0, 0.0, 0.0, 1.0],
        ],
    };
    if let Some((BCurve::RationalSpline { homogeneous, .. }, _)) = unfolded_curve(&overflow_curve, tol) {
        assert!(homogeneous.iter().flatten().all(|v| v.is_finite()), "produced non-finite pole: {homogeneous:?}");
    }

    // Long unfixable polygon stays bounded and returns cleanly.
    let n = 2_000usize;
    let long_pts: Vec<[f64; 3]> = (0..n).map(|i| [i as f64 + if i % 2 == 1 { -0.5 } else { 0.0 }, 0.0, 0.0]).collect();
    let mut long_knots = vec![0.0, 0.0, 0.0, 0.0];
    for i in 1..=(n - 4) {
        long_knots.push(i as f64 / (n - 3) as f64);
    }
    long_knots.extend([1.0, 1.0, 1.0, 1.0]);
    let long_curve = BCurve::Spline { knots: long_knots, points: long_pts };
    assert!(unfolded_curve(&long_curve, tol).is_none());
}

/// #28425: a whole-turn `SURFACE_OF_REVOLUTION` face (stretched torus: ellipse of radii 8 and 16
/// turned about Z at radius 30) imports closed with exact Pappus volume and area and passes
/// SMLib's validity check regardless of which meridian carries its seam edge.
#[test]
fn surface_of_revolution_whole_turn_with_oblique_seam_meridian() {
    let step_at = |theta_deg: f64| -> String {
        let th = theta_deg.to_radians();
        let (c, s) = (solidcore::math::det::cos(th), solidcore::math::det::sin(th));
        format!(
            "ISO-10303-21;\n\
             HEADER;\n\
             FILE_DESCRIPTION(('t'),'2;1');\n\
             FILE_NAME('t.step','2026-01-01T00:00:00',(''),(''),'','','');\n\
             FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\n\
             ENDSEC;\n\
             DATA;\n\
             #1=CARTESIAN_POINT('',(30.,0.,0.));\n\
             #2=DIRECTION('',(0.,-1.,0.));\n\
             #3=DIRECTION('',(1.,0.,0.));\n\
             #4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n\
             #5=ELLIPSE('',#4,8.,16.);\n\
             #6=CARTESIAN_POINT('',(0.,0.,0.));\n\
             #7=DIRECTION('',(0.,0.,1.));\n\
             #8=AXIS1_PLACEMENT('',#6,#7);\n\
             #9=SURFACE_OF_REVOLUTION('',#5,#8);\n\
             #10=CARTESIAN_POINT('',({:.15},{:.15},0.));\n\
             #11=VERTEX_POINT('',#10);\n\
             #12=CARTESIAN_POINT('',({:.15},{:.15},0.));\n\
             #13=DIRECTION('',({:.15},{:.15},0.));\n\
             #14=DIRECTION('',({:.15},{:.15},0.));\n\
             #15=AXIS2_PLACEMENT_3D('',#12,#13,#14);\n\
             #16=ELLIPSE('',#15,8.,16.);\n\
             #17=CARTESIAN_POINT('',(0.,0.,0.));\n\
             #18=DIRECTION('',(0.,0.,1.));\n\
             #19=DIRECTION('',({:.15},{:.15},0.));\n\
             #20=AXIS2_PLACEMENT_3D('',#17,#18,#19);\n\
             #21=CIRCLE('',#20,38.);\n\
             #22=EDGE_CURVE('',#11,#11,#16,.T.);\n\
             #23=EDGE_CURVE('',#11,#11,#21,.T.);\n\
             #24=ORIENTED_EDGE('',*,*,#22,.F.);\n\
             #25=ORIENTED_EDGE('',*,*,#23,.T.);\n\
             #26=ORIENTED_EDGE('',*,*,#22,.T.);\n\
             #27=ORIENTED_EDGE('',*,*,#23,.F.);\n\
             #28=EDGE_LOOP('',(#24,#25,#26,#27));\n\
             #29=FACE_OUTER_BOUND('',#28,.T.);\n\
             #30=ADVANCED_FACE('',(#29),#9,.T.);\n\
             #31=CLOSED_SHELL('',(#30));\n\
             #32=MANIFOLD_SOLID_BREP('torus',#31);\n\
             #33=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n\
             #34=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\n\
             #35=(NAMED_UNIT(*)SOLID_ANGLE_UNIT()SI_UNIT($,.STERADIAN.));\n\
             #36=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(4.E-5),#33,'distance_accuracy_value','confusion accuracy');\n\
             #37=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#36))GLOBAL_UNIT_ASSIGNED_CONTEXT((#33,#34,#35))REPRESENTATION_CONTEXT('c','3D'));\n\
             #38=ADVANCED_BREP_SHAPE_REPRESENTATION('torus',(#32),#37);\n\
             ENDSEC;\n\
             END-ISO-10303-21;\n",
            38.0 * c,
            38.0 * s,
            30.0 * c,
            30.0 * s,
            s,
            -c,
            c,
            s,
            c,
            s
        )
    };
    let expected_vol = 2.0 * PI * 30.0 * PI * 8.0 * 16.0;
    // Pappus surface area: 2π * R * perimeter(ellipse(a=16, b=8)), where the ellipse perimeter
    // uses the exact Gauss-Kummer series π(a+b) * Σ (binom(1/2, n))^2 * h^n with h = ((a-b)/(a+b))^2.
    let (a, b) = (16.0_f64, 8.0_f64);
    let h = ((a - b) / (a + b)) * ((a - b) / (a + b));
    let mut series = 1.0_f64;
    let mut term = 1.0_f64;
    for n in 1..25 {
        let c = (0.5 - (n - 1) as f64) / (n as f64);
        term *= c * c * h;
        series += term;
    }
    let expected_area = 2.0 * PI * 30.0 * PI * (a + b) * series;
    for deg in [0.0, 45.0, 53.13010235415598, 90.0, 135.0, 217.0] {
        let s = one_solid(&p21::parse(&step_at(deg)).unwrap());
        assert!(s.notes.is_empty(), "deg={deg}: unexpected notes {:?}", s.notes);
        let (body, _) = solidcore_ops::Body::from_record(&s.brep, false).unwrap();
        let check = body.check(solidcore_ops::CheckLevel::All).unwrap();
        assert_eq!(check.failures, 0, "deg={deg}: check failed: {check:?}");
        let vol = body.volume(1e-7).unwrap();
        let area = body.area(1e-7).unwrap();
        assert!((vol - expected_vol).abs() / expected_vol < 1e-6, "deg={deg}: vol {vol} vs {expected_vol}");
        assert!((area - expected_area).abs() / expected_area < 1e-6, "deg={deg}: area {area} vs {expected_area}");
    }
}

/// The recovery API must name even an unreadable face it was asked to omit.
#[test]
fn an_unbuildable_face_left_out_is_named_in_import_notes() {
    struct NoTrims;
    impl Trims for NoTrims {
        fn trims(&self, _: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
            Err("no trims".into())
        }
    }
    let mut w = W::default();
    let mut faces = box_faces(&mut w, [0.0; 3], [10.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
    // A plane without a boundary cannot determine a finite face extent.
    let plane = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let bad = w.face(&[], plane, true);
    faces.push(bad);
    let shell = closed_shell(&mut w, &faces);
    let item = w.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
    let ex = w.file(&[item]);
    let failure = read_solid(&ex, item, units::Context::default()).unwrap_err();
    assert!(failure.contains(&format!("face #{bad}")), "{failure}");
    let skip = HashSet::from([bad]);
    let solid = read_solid_without(&ex, item, units::Context::default(), &NoTrims, &skip).unwrap();
    assert!(solid.notes.iter().any(|n| n.contains(&format!("face #{bad} not imported:"))), "{:?}", solid.notes);
}

/// Diagnostic provenance must not undo a successful recovery read. All six box
/// faces remain; the extra shell entry has no geometry and is explicitly excluded.
#[test]
fn unresolved_excluded_shell_faces_do_not_refuse_import() {
    struct NoTrims;
    impl Trims for NoTrims {
        fn trims(&self, _: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
            Err("no trims".into())
        }
    }
    for case in 0..3 {
        let mut w = W::default();
        let mut faces = box_faces(&mut w, [0.0; 3], [10.0; 3], BoxStyle::default(), &mut |_, _| Vec::new());
        // No entity, a malformed wrapper, and a wrapper with a missing element.
        let missing = 1_000_000;
        let bad = match case {
            0 => missing,
            1 => w.add("ORIENTED_FACE('',*,$,.T.)"),
            _ => w.add(format!("ORIENTED_FACE('',*,#{missing},.T.)")),
        };
        // Repeated listings must still produce only one diagnostic for this id.
        faces.extend([bad, bad]);
        let shell = closed_shell(&mut w, &faces);
        let item = w.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
        let ex = w.file(&[item]);
        let solid = read_solid_without(&ex, item, units::Context::default(), &NoTrims, &HashSet::from([bad])).unwrap();
        solidcore_ops::record_check::validate(&solid.brep).unwrap();
        // A box has six faces, twelve edges and eight vertices.
        assert_eq!(counts(&solid.brep)[2..], [6, 12, 8]);
        assert_eq!(solid.notes.len(), 1, "case {case}: {:?}", solid.notes);
        assert!(solid.notes[0].starts_with(&format!("face #{bad} not imported:")), "{:?}", solid.notes);
    }
}

/// An upper half-tube sector straddling the torus's U=0 seam. Its boundary consists of
/// two parallels and two meridians; an annular sector and two half-disks close it.
/// All curves are circles or lines, independent of any imported reference data.
#[test]
fn a_trimmed_torus_sector_across_its_seam_imports_closed() {
    let (major, minor, angle) = (20.0, 5.0, 0.2_f64);
    let mut w = W::default();
    let a = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let torus = w.add(format!("TOROIDAL_SURFACE('',#{a},{major},{minor})"));
    let point = |radius: f64, u: f64| [radius * det::cos(u), radius * det::sin(u), 0.0];
    let outer = [point(major + minor, -angle), point(major + minor, angle)];
    let inner = [point(major - minor, -angle), point(major - minor, angle)];
    let vo = outer.map(|p| w.vertex(p));
    let vi = inner.map(|p| w.vertex(p));
    let parallel = |w: &mut W, radius: f64, vertices: [u64; 2]| {
        let c = w.circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], radius);
        w.add(format!("EDGE_CURVE('',#{},#{},#{c},.T.)", vertices[0], vertices[1]))
    };
    let outside = parallel(&mut w, major + minor, vo);
    let inside = parallel(&mut w, major - minor, vi);
    let mut meridians = Vec::new();
    let mut radii = Vec::new();
    let mut planes = Vec::new();
    for (i, u) in [-angle, angle].into_iter().enumerate() {
        let radial = [det::cos(u), det::sin(u), 0.0];
        let normal = [det::sin(u), -det::cos(u), 0.0];
        let c = w.circle(point(major, u), normal, radial, minor);
        meridians.push(w.add(format!("EDGE_CURVE('',#{},#{},#{c},.T.)", vo[i], vi[i])));
        radii.push(w.line_edge((vo[i], outer[i]), (vi[i], inner[i]), true, 1.0));
        planes.push(w.plane(point(major, u), normal, radial));
    }
    let face = |w: &mut W, edges: &[(u64, bool)], surface, same_sense| {
        let uses: Vec<_> = edges.iter().map(|&(e, forward)| w.oe(e, forward)).collect();
        let bound = w.bound(&uses, true, true);
        w.face(&[bound], surface, same_sense)
    };
    let tube = face(&mut w, &[(outside, true), (meridians[1], true), (inside, false), (meridians[0], false)], torus, true);
    let plane = w.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let bottom = face(&mut w, &[(outside, false), (radii[0], true), (inside, true), (radii[1], false)], plane, false);
    let left = face(&mut w, &[(meridians[0], true), (radii[0], false)], planes[0], true);
    let right = face(&mut w, &[(meridians[1], false), (radii[1], true)], planes[1], false);
    let shell = closed_shell(&mut w, &[tube, bottom, left, right]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('trimmed torus',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    assert!(!s.sheet);
    assert!(!s.notes.iter().any(|note| note.contains("left out")), "{:?}", s.notes);
    assert_eq!(s.brep.faces.len(), 4);
    let (body, _) = solidcore_ops::Body::from_record(&s.brep, false).unwrap();
    let check = body.check(solidcore_ops::CheckLevel::All).unwrap();
    assert_eq!(check.failures, 0, "{check:?}");
    // Integrate r(R+r cos(v)) over u in [-a,a], v in [0,π], then add
    // the annular sector (4aRr) and the two half-disks (πr²).
    let expected = 2.0 * angle * major * minor * (PI + 2.0) + PI * minor * minor;
    let area = body.area(1e-7).unwrap();
    assert!((area - expected).abs() < 1e-6 * expected, "{area} versus {expected}");
}

/// A STEP `OFFSET_SURFACE` of a spline or swept-spline surface must refuse offsets that fold
/// or collapse past the base surface's radius of curvature (#33611), while continuing to accept
/// regular offsets within curvature.
#[test]
fn issue_33611_offset_of_spline_past_curvature_is_refused() {
    const TOL: f64 = 1e-6;
    let header = "#1=CARTESIAN_POINT('',(0.,0.,0.));#2=DIRECTION('',(0.,0.,1.));#3=DIRECTION('',(1.,0.,0.));#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);";

    let map_offset = |basis: &str, us: (f64, f64), vs: (f64, f64), d: f64| -> R<BSurface> {
        let data = format!("{header}{basis}#10=OFFSET_SURFACE('',#11,{},.F.);\n", real(d));
        let exch = parse(&data);
        let s = crate::read::Reader::new(&exch, crate::read::Units::default()).surface(10).unwrap();
        let n = 8;
        let grid: Vec<(f64, f64)> = (0..=n)
            .flat_map(|i| (0..=n).map(move |j| (us.0 + (us.1 - us.0) * i as f64 / n as f64, vs.0 + (vs.1 - vs.0) * j as f64 / n as f64)))
            .collect();
        let ext = swept::Extent {
            points: grid.iter().map(|&(u, v)| v3(s.point(u, v).unwrap())).collect(),
            seam: Vec::new(),
            walks: Vec::new(),
            curves: Vec::new(),
        };
        swept::map_surface(&s, &ext, TOL, false).map(|(b, _)| b)
    };

    // 1. Extruded ELLIPSE(a=9, b=4) along +z: outward normal at u=0, radius of curvature
    // R(0) = b^2 / a = 16/9 ≈ 1.7778.
    let ellipse = "#7=ELLIPSE('',#4,9.,4.);#8=VECTOR('',#2,1.);#11=SURFACE_OF_LINEAR_EXTRUSION('',#7,#8);";
    // Over u in [-1, 2] (contains the apex u = 0):
    let err_fold = map_offset(ellipse, (-1.0, 2.0), (0.0, 4.0), -2.5).unwrap_err();
    assert!(err_fold.contains("fold") || err_fold.contains("curvature"), "d=-2.5: {err_fold}");
    let err_collapse = map_offset(ellipse, (-1.0, 2.0), (0.0, 4.0), -16.0 / 9.0).unwrap_err();
    assert!(err_collapse.contains("fold") || err_collapse.contains("curvature") || err_collapse.contains("regular"), "d=-16/9: {err_collapse}");
    // Within curvature (-1.0) and outward (+2.5) must succeed.
    assert!(matches!(map_offset(ellipse, (-1.0, 2.0), (0.0, 4.0), -1.0), Ok(BSurface::Spline { .. } | BSurface::RationalSpline { .. })));
    assert!(matches!(map_offset(ellipse, (-1.0, 2.0), (0.0, 4.0), 2.5), Ok(BSurface::Spline { .. } | BSurface::RationalSpline { .. })));

    // 2. Polynomial B-spline parabolic arch z(x) = -x^2 / 4 over x in [-1, 1], y in [0, 4]:
    // normal is +z at x=0, minimum radius of curvature R(0) = 1 / |z''(0)| = 2.0 towards -z.
    let arch = "#20=CARTESIAN_POINT('',(-1.,0.,-0.25));#21=CARTESIAN_POINT('',(-1.,4.,-0.25));\
#22=CARTESIAN_POINT('',(0.,0.,0.25));#23=CARTESIAN_POINT('',(0.,4.,0.25));\
#24=CARTESIAN_POINT('',(1.,0.,-0.25));#25=CARTESIAN_POINT('',(1.,4.,-0.25));\
#11=B_SPLINE_SURFACE_WITH_KNOTS('',2,1,((#20,#21),(#22,#23),(#24,#25)),.UNSPECIFIED.,.F.,.F.,.F.,(3,3),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);";
    let err_arch = map_offset(arch, (0.05, 0.95), (0.05, 0.95), -2.5).unwrap_err();
    assert!(err_arch.contains("fold") || err_arch.contains("curvature"), "arch d=-2.5: {err_arch}");
    let err_arch_at = map_offset(arch, (0.05, 0.95), (0.05, 0.95), -2.0).unwrap_err();
    assert!(err_arch_at.contains("fold") || err_arch_at.contains("curvature") || err_arch_at.contains("regular"), "arch d=-2.0: {err_arch_at}");
    assert!(matches!(map_offset(arch, (0.05, 0.95), (0.05, 0.95), -1.5), Ok(BSurface::Spline { .. } | BSurface::RationalSpline { .. })));
    assert!(matches!(map_offset(arch, (0.05, 0.95), (0.05, 0.95), 3.0), Ok(BSurface::Spline { .. } | BSurface::RationalSpline { .. })));

    // Same parabola restricted away from the apex to x in [1, 2]:
    // minimum radius of curvature is R(1) = 2 * (1 + 1/4)^(3/2) = 5*sqrt(5)/4 ≈ 2.795.
    let flank = "#20=CARTESIAN_POINT('',(1.,0.,-0.25));#21=CARTESIAN_POINT('',(1.,4.,-0.25));\
#22=CARTESIAN_POINT('',(1.5,0.,-0.5));#23=CARTESIAN_POINT('',(1.5,4.,-0.5));\
#24=CARTESIAN_POINT('',(2.,0.,-1.));#25=CARTESIAN_POINT('',(2.,4.,-1.));\
#11=B_SPLINE_SURFACE_WITH_KNOTS('',2,1,((#20,#21),(#22,#23),(#24,#25)),.UNSPECIFIED.,.F.,.F.,.F.,(3,3),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);";
    assert!(matches!(map_offset(flank, (0.05, 0.95), (0.05, 0.95), -2.5), Ok(BSurface::Spline { .. } | BSurface::RationalSpline { .. })));
    let err_flank = map_offset(flank, (0.05, 0.95), (0.05, 0.95), -3.0).unwrap_err();
    assert!(err_flank.contains("fold") || err_flank.contains("curvature"), "flank d=-3.0: {err_flank}");

    // 3. Regular offset whose regularity proof is inconclusive (`NotCertified` with no collapse)
    // must still import via main's certified-fit offset path, not be refused.
    // Non-degenerate rational Bezier equatorial ellipsoid patch (a = 2.0, c = 2.001, theta in
    // [0, pi/2], phi in [-pi/4, pi/4]): differs from a sphere by 1e-3 (1000x TOL) so canonical()
    // keeps it as a rational spline and routes it through spline_offset(). Everywhere on the patch,
    // both principal radii of curvature exceed 1.9995. At d = -1.999 (well clear of 1.9995 - TOL),
    // the offset is strictly regular (`least_wall > |d| + TOL`), yet Q stays ~1e-7 across the
    // whole 2D patch and spends `certify_regular`'s patch budget (`NotCertified`). STEP import
    // must still build the certified offset spline just as on main.
    {
        use solidcore::nurbs::math::CPoint;
        use solidcore::nurbs::srf_basic::Surface as Nurb;
        use solidcore::offset::construction::sheets::{Regularity, certify_regular, least_wall};

        let d_tight = -1.999;
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let (a, c) = (2.0, 2.001);
        let u_arc = [(1.0, 0.0, 1.0), (1.0, 1.0, w), (0.0, 1.0, 1.0)];
        let v_arc = [(w, -w, 1.0), (std::f64::consts::SQRT_2, 0.0, w), (w, w, 1.0)];
        let net: Vec<Vec<CPoint>> = u_arc
            .iter()
            .map(|&(ux, uy, uw)| {
                v_arc
                    .iter()
                    .map(|&(vr, vz, vw)| {
                        let wt = uw * vw;
                        CPoint::new(a * vr * ux * wt, a * vr * uy * wt, c * vz * wt, wt)
                    })
                    .collect()
            })
            .collect();
        let ku = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let kv = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let patch = Nurb::new(net, 2, 2, ku, kv).unwrap();
        let k = solidcore::kernel::Kernel::default();
        assert_eq!(certify_regular(&k, &patch, d_tight, None).unwrap(), Regularity::NotCertified);
        let wall = least_wall(&solidcore::kernel::Kernel::default(), &patch, d_tight, None).unwrap();
        assert!(wall.is_some_and(|m| m > d_tight.abs() + TOL), "wall={wall:?}");

        let mut pts = String::new();
        let mut idx = 20;
        for &(ux, uy, _) in &u_arc {
            for &(vr, vz, _) in &v_arc {
                pts.push_str(&format!("#{idx}=CARTESIAN_POINT('',({},{},{}));", real(a * vr * ux), real(a * vr * uy), real(c * vz)));
                idx += 1;
            }
        }
        let ellipsoid_patch = format!(
            "{pts}#11=(BOUNDED_SURFACE()B_SPLINE_SURFACE(2,2,((#20,#21,#22),(#23,#24,#25),(#26,#27,#28)),.UNSPECIFIED.,.F.,.F.,.F.)\
             B_SPLINE_SURFACE_WITH_KNOTS((3,3),(3,3),(0.,1.),(0.,1.),.UNSPECIFIED.)\
             GEOMETRIC_REPRESENTATION_ITEM()\
             RATIONAL_B_SPLINE_SURFACE(((1.,{w},1.),({w},0.5,{w}),(1.,{w},1.)))\
             REPRESENTATION_ITEM('')SURFACE());",
            w = real(w),
        );
        let mapped = map_offset(&ellipsoid_patch, (0.05, 0.95), (0.05, 0.95), d_tight).unwrap();
        assert!(matches!(mapped, BSurface::Spline { .. } | BSurface::RationalSpline { .. }), "ellipsoid patch offset: {mapped:?}");
    }

    // 4. A B_SPLINE_SURFACE with a gentle arch on u in [0, 1] (R > 10) and a sharp bend on
    // u in [3, 4] (R ≈ 0.53), offset by d = -1.5 (between the two radii):
    // - A face covering only the gentle part (via Extent alone, or via RECTANGULAR_TRIMMED_SURFACE
    //   inside or outside OFFSET_SURFACE) is regular where the face uses it and must still import.
    // - A face over the sharp bend at the same d = -1.5 must be refused.
    {
        let two_bend = "#20=CARTESIAN_POINT('',(0.,0.,0.));#21=CARTESIAN_POINT('',(0.,4.,0.));\
#22=CARTESIAN_POINT('',(2.,0.,0.1));#23=CARTESIAN_POINT('',(2.,4.,0.1));\
#24=CARTESIAN_POINT('',(4.,0.,0.));#25=CARTESIAN_POINT('',(4.,4.,0.));\
#26=CARTESIAN_POINT('',(6.,0.,0.));#27=CARTESIAN_POINT('',(6.,4.,0.));\
#28=CARTESIAN_POINT('',(7.,0.,1.5));#29=CARTESIAN_POINT('',(7.,4.,1.5));\
#30=CARTESIAN_POINT('',(8.,0.,0.));#31=CARTESIAN_POINT('',(8.,4.,0.));\
#11=B_SPLINE_SURFACE_WITH_KNOTS('',2,1,((#20,#21),(#22,#23),(#24,#25),(#26,#27),(#28,#29),(#30,#31)),.UNSPECIFIED.,.F.,.F.,.F.,(3,1,1,1,3),(2,2),(0.,1.,2.,3.,4.),(0.,1.),.UNSPECIFIED.);";
        let d_mid = -1.5;

        // Bare B_SPLINE_SURFACE with face Extent over only the gentle span [0.05, 0.95]: imports.
        let gentle = map_offset(two_bend, (0.05, 0.95), (0.05, 0.95), d_mid).unwrap();
        assert!(matches!(gentle, BSurface::Spline { .. } | BSurface::RationalSpline { .. }), "gentle face: {gentle:?}");

        // Same B_SPLINE_SURFACE and same d = -1.5 with face Extent over the sharp bend [3.05, 3.95]: refused.
        let err_sharp = map_offset(two_bend, (3.05, 3.95), (0.05, 0.95), d_mid).unwrap_err();
        assert!(err_sharp.contains("fold") || err_sharp.contains("curvature"), "sharp bend d={d_mid}: {err_sharp}");

        // RECTANGULAR_TRIMMED_SURFACE inside OFFSET_SURFACE restricting to the gentle span: imports
        // even with an empty Extent.
        let trimmed_basis = format!(
            "{header}{two_bend}#12=RECTANGULAR_TRIMMED_SURFACE('',#11,0.05,0.95,0.05,0.95,.T.,.T.);#10=OFFSET_SURFACE('',#12,{},.F.);\n",
            real(d_mid)
        );
        let exch = parse(&trimmed_basis);
        let s = crate::read::Reader::new(&exch, crate::read::Units::default()).surface(10).unwrap();
        let mapped = swept::map_surface(&s, &swept::Extent::default(), TOL, false).unwrap().0;
        assert!(matches!(mapped, BSurface::Spline { .. } | BSurface::RationalSpline { .. }), "trimmed basis: {mapped:?}");

        // RECTANGULAR_TRIMMED_SURFACE wrapping OFFSET_SURFACE restricting to the gentle span: imports.
        let trimmed_offset = format!(
            "{header}{two_bend}#12=OFFSET_SURFACE('',#11,{},.F.);#10=RECTANGULAR_TRIMMED_SURFACE('',#12,0.05,0.95,0.05,0.95,.T.,.T.);\n",
            real(d_mid)
        );
        let exch = parse(&trimmed_offset);
        let s = crate::read::Reader::new(&exch, crate::read::Units::default()).surface(10).unwrap();
        let mapped = swept::map_surface(&s, &swept::Extent::default(), TOL, false).unwrap().0;
        assert!(matches!(mapped, BSurface::Spline { .. } | BSurface::RationalSpline { .. }), "trimmed offset: {mapped:?}");

        // RECTANGULAR_TRIMMED_SURFACE over the sharp bend [3.05, 3.95]: refused.
        let trimmed_sharp = format!(
            "{header}{two_bend}#12=RECTANGULAR_TRIMMED_SURFACE('',#11,3.05,3.95,0.05,0.95,.T.,.T.);#10=OFFSET_SURFACE('',#12,{},.F.);\n",
            real(d_mid)
        );
        let exch = parse(&trimmed_sharp);
        let s = crate::read::Reader::new(&exch, crate::read::Units::default()).surface(10).unwrap();
        let err_trimmed_sharp = swept::map_surface(&s, &swept::Extent::default(), TOL, false).unwrap_err();
        assert!(err_trimmed_sharp.contains("fold") || err_trimmed_sharp.contains("curvature"), "trimmed sharp bend: {err_trimmed_sharp}");

        // Two-point Extent along one u line inside the gentle span (as `curve_from_faces` passes
        // for an iso-parametric edge): the inverted UV box is flat in u, so the region is unknown
        // and the import keeps main's certified-offset path rather than checking the whole spline.
        let bare = format!("{header}{two_bend}#10=OFFSET_SURFACE('',#11,{},.F.);\n", real(d_mid));
        let exch = parse(&bare);
        let s = crate::read::Reader::new(&exch, crate::read::Units::default()).surface(10).unwrap();
        let flat_ext = swept::Extent {
            points: vec![v3(s.point(0.5, 0.1).unwrap()), v3(s.point(0.5, 0.9).unwrap())],
            seam: Vec::new(),
            walks: Vec::new(),
            curves: Vec::new(),
        };
        let mapped = swept::map_surface(&s, &flat_ext, TOL, false).unwrap().0;
        assert!(matches!(mapped, BSurface::Spline { .. } | BSurface::RationalSpline { .. }), "flat u-line extent: {mapped:?}");
    }

    // 5. Regular rectangular face on a 3x1 spline whose offset distance (36.968539) is larger
    // than the curvature radius of a sharp bend elsewhere on the spline (u in [2, 3]), so the
    // nearest point on the base spline lands on the distant bend with `S + d n` far from the
    // boundary point. The inversion must reject mismatched `S + d n` solutions and import cleanly.
    {
        let rows: [[(f64, f64, f64); 2]; 7] = [
            [(0.00000, 0.00000, 0.00000), (0.00000, 28.59267, 0.00000)],
            [(1.85610, 0.00000, -0.07781), (1.85610, 28.59267, -0.10115)],
            [(3.71220, 0.00000, -0.15561), (3.71220, 28.59267, -0.20230)],
            [(5.56830, 0.00000, -0.15561), (5.56830, 28.59267, -0.20230)],
            [(7.42440, 0.00000, -1.44065), (7.42440, 28.59267, -1.87284)],
            [(9.28050, 0.00000, -0.15561), (9.28050, 28.59267, -0.20230)],
            [(11.13660, 0.00000, 0.00000), (11.13660, 28.59267, 0.00000)],
        ];
        let mut pts = String::new();
        let mut grid = Vec::new();
        let mut id = 20;
        for row in &rows {
            let mut ids = Vec::new();
            for &(x, y, z) in row {
                pts.push_str(&format!("#{id}=CARTESIAN_POINT('',({},{},{}));", real(x), real(y), real(z)));
                ids.push(format!("#{id}"));
                id += 1;
            }
            grid.push(format!("({})", ids.join(",")));
        }
        let basis = format!(
            "{pts}#11=B_SPLINE_SURFACE_WITH_KNOTS('',3,1,({}),.UNSPECIFIED.,.F.,.F.,.F.,(4,1,1,1,4),(2,2),(0.,1.,2.,3.,4.),(0.,1.),.UNSPECIFIED.);",
            grid.join(",")
        );
        let d = 36.968539;
        let data = format!("{header}{basis}#10=OFFSET_SURFACE('',#11,{},.F.);\n", real(d));
        let exch = parse(&data);
        let s = crate::read::Reader::new(&exch, crate::read::Units::default()).surface(10).unwrap();
        let corners = [(0.350770, 0.050000), (1.789062, 0.050000), (1.789062, 0.950000), (0.350770, 0.950000)];
        let mut walk = Vec::new();
        for i in 0..corners.len() {
            let (u0, v0) = corners[i];
            let (u1, v1) = corners[(i + 1) % corners.len()];
            for k in 0..8 {
                let t = f64::from(k) / 8.0;
                walk.push(v3(s.point(u0 + (u1 - u0) * t, v0 + (v1 - v0) * t).unwrap()));
            }
        }
        walk.push(walk[0]);
        let ext = swept::Extent { points: walk.clone(), seam: Vec::new(), walks: vec![walk], curves: Vec::new() };
        let mapped = swept::map_surface(&s, &ext, TOL, false).unwrap().0;
        assert!(matches!(mapped, BSurface::Spline { .. } | BSurface::RationalSpline { .. }), "distant bend regular face: {mapped:?}");
    }

    // 6. Regular L-shaped face on a 3x3 spline at d = -14.770139 whose missing corner contains a
    // tight bend: the UV bounding box covers the bend, but the face's 6-corner L outline leaves it
    // out, so the L-shaped face must import while the full rectangular box is refused.
    {
        let rows: [[(f64, f64, f64); 4]; 7] = [
            [(0.00000, 0.00000, 0.00000), (0.00000, 4.85857, 0.00000), (0.00000, 9.71714, 0.00000), (0.00000, 14.57571, 0.00000)],
            [(1.54597, 0.00000, -0.05098), (1.54597, 4.85857, -0.05098), (1.54597, 9.71714, -0.07851), (1.54597, 14.57571, -0.09687)],
            [(3.09195, 0.00000, -0.08157), (3.09195, 4.85857, -0.08157), (3.09195, 9.71714, -0.13663), (3.09195, 14.57571, -0.17334)],
            [(4.63792, 0.00000, -0.09177), (4.63792, 4.85857, -0.09177), (4.63792, 9.71714, -0.14683), (4.63792, 14.57571, -0.18354)],
            [(6.18389, 0.00000, -0.08157), (6.18389, 4.85857, -0.08157), (6.18389, 9.71714, -0.52421), (6.18389, 14.57571, -0.81931)],
            [(7.72986, 0.00000, -0.05098), (7.72986, 4.85857, -0.05098), (7.72986, 9.71714, -0.10604), (7.72986, 14.57571, -0.14275)],
            [(9.27584, 0.00000, 0.00000), (9.27584, 4.85857, 0.00000), (9.27584, 9.71714, 0.00000), (9.27584, 14.57571, 0.00000)],
        ];
        let mut pts = String::new();
        let mut grid = Vec::new();
        let mut id = 20;
        for row in &rows {
            let mut ids = Vec::new();
            for &(x, y, z) in row {
                pts.push_str(&format!("#{id}=CARTESIAN_POINT('',({},{},{}));", real(x), real(y), real(z)));
                ids.push(format!("#{id}"));
                id += 1;
            }
            grid.push(format!("({})", ids.join(",")));
        }
        let basis = format!(
            "{pts}#11=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,({}),.UNSPECIFIED.,.F.,.F.,.F.,(4,1,1,1,4),(4,4),(0.,1.,2.,3.,4.),(0.,1.),.UNSPECIFIED.);",
            grid.join(",")
        );
        let d = -14.770139;
        let data = format!("{header}{basis}#10=OFFSET_SURFACE('',#11,{},.F.);\n", real(d));
        let exch = parse(&data);
        let s = crate::read::Reader::new(&exch, crate::read::Units::default()).surface(10).unwrap();
        let l_corners =
            [(0.050000, 0.030000), (3.950000, 0.030000), (3.950000, 0.343543), (1.316947, 0.343543), (1.316947, 0.970000), (0.050000, 0.970000)];
        let mut walk = Vec::new();
        for i in 0..l_corners.len() {
            let (u0, v0) = l_corners[i];
            let (u1, v1) = l_corners[(i + 1) % l_corners.len()];
            for k in 0..8 {
                let t = f64::from(k) / 8.0;
                walk.push(v3(s.point(u0 + (u1 - u0) * t, v0 + (v1 - v0) * t).unwrap()));
            }
        }
        walk.push(walk[0]);
        let ext = swept::Extent { points: walk.clone(), seam: Vec::new(), walks: vec![walk], curves: Vec::new() };
        let mapped = swept::map_surface(&s, &ext, TOL, false).unwrap().0;
        assert!(matches!(mapped, BSurface::Spline { .. } | BSurface::RationalSpline { .. }), "L-shaped regular face: {mapped:?}");

        // Full rectangular box covering the missing corner must still refuse.
        let err_full = map_offset(&basis, (0.05, 3.95), (0.03, 0.97), d).unwrap_err();
        assert!(err_full.contains("fold") || err_full.contains("curvature"), "full box over bend: {err_full}");
    }

    // 7. Gentle crown with a sharp boss at (30, 20) over 40 x 30 mm (2 mm spans), offset by -3 mm
    // and -4 mm: a round hole removing the boss, an L-shaped outline, and a slanting cut all stay
    // regular and must import, while the untrimmed rectangle covering the boss must be refused.
    {
        let u_knots: Vec<f64> = [0.0, 0.0, 0.0].into_iter().chain((0..=20).map(|i| 2.0 * i as f64)).chain([40.0, 40.0, 40.0]).collect();
        let v_knots: Vec<f64> = [0.0, 0.0, 0.0].into_iter().chain((0..=15).map(|i| 2.0 * i as f64)).chain([30.0, 30.0, 30.0]).collect();
        let greville = |ks: &[f64]| -> Vec<f64> { (0..ks.len() - 4).map(|i| (ks[i + 1] + ks[i + 2] + ks[i + 3]) / 3.0).collect() };
        let gx = greville(&u_knots);
        let gy = greville(&v_knots);
        let mut pts = String::new();
        let mut grid = Vec::new();
        let mut id = 20;
        for &x in &gx {
            let mut ids = Vec::new();
            for &y in &gy {
                let (dx, dy) = (x - 30.0, y - 20.0);
                let z = -(x - 20.0) * (x - 20.0) / 160.0 + 3.0 * solidcore::math::det::exp(-(dx * dx + dy * dy) / 12.5);
                pts.push_str(&format!("#{id}=CARTESIAN_POINT('',({},{},{}));", real(x), real(y), real(z)));
                ids.push(format!("#{id}"));
                id += 1;
            }
            grid.push(format!("({})", ids.join(",")));
        }
        let u_mults = std::iter::once("4").chain(std::iter::repeat_n("1", 19)).chain(std::iter::once("4")).collect::<Vec<_>>().join(",");
        let v_mults = std::iter::once("4").chain(std::iter::repeat_n("1", 14)).chain(std::iter::once("4")).collect::<Vec<_>>().join(",");
        let u_vals = (0..=20).map(|i| real(2.0 * i as f64)).collect::<Vec<_>>().join(",");
        let v_vals = (0..=15).map(|i| real(2.0 * i as f64)).collect::<Vec<_>>().join(",");
        let basis = format!(
            "{pts}#11=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,({}),.UNSPECIFIED.,.F.,.F.,.F.,({u_mults}),({v_mults}),({u_vals}),({v_vals}),.UNSPECIFIED.);",
            grid.join(",")
        );
        let poly_walk = |s: &crate::geom::Surface, corners: &[(f64, f64)]| -> Vec<Vec3> {
            let mut w = Vec::new();
            for i in 0..corners.len() {
                let (u0, v0) = corners[i];
                let (u1, v1) = corners[(i + 1) % corners.len()];
                for k in 0..8 {
                    let t = f64::from(k) / 8.0;
                    w.push(v3(s.point(u0 + (u1 - u0) * t, v0 + (v1 - v0) * t).unwrap()));
                }
            }
            w.push(w[0]);
            w
        };
        for d in [-3.0, -4.0] {
            let data = format!("{header}{basis}#10=OFFSET_SURFACE('',#11,{},.F.);\n", real(d));
            let exch = parse(&data);
            let s = crate::read::Reader::new(&exch, crate::read::Units::default()).surface(10).unwrap();

            // Outer rectangle [2..38] x [2..28] with round hole of radius 7 at (30, 20): imports.
            let outer = poly_walk(&s, &[(2.0, 2.0), (38.0, 2.0), (38.0, 28.0), (2.0, 28.0)]);
            let mut hole: Vec<Vec3> = (0..32)
                .map(|k| {
                    let th = std::f64::consts::TAU * f64::from(k) / 32.0;
                    v3(s.point(30.0 + 7.0 * solidcore::math::det::cos(th), 20.0 + 7.0 * solidcore::math::det::sin(th)).unwrap())
                })
                .collect();
            hole.push(hole[0]);
            let mut pts_all = outer.clone();
            pts_all.extend_from_slice(&hole);
            let ext_hole = swept::Extent { points: pts_all, seam: Vec::new(), walks: vec![outer.clone(), hole], curves: Vec::new() };
            let mapped = swept::map_surface(&s, &ext_hole, TOL, false).unwrap().0;
            assert!(matches!(mapped, BSurface::Spline { .. } | BSurface::RationalSpline { .. }), "round hole d={d}: {mapped:?}");

            // L-shaped outline leaving the boss out: imports.
            let l_walk = poly_walk(&s, &[(2.0, 2.0), (38.0, 2.0), (38.0, 12.0), (22.0, 12.0), (22.0, 28.0), (2.0, 28.0)]);
            let ext_l = swept::Extent { points: l_walk.clone(), seam: Vec::new(), walks: vec![l_walk], curves: Vec::new() };
            let mapped_l = swept::map_surface(&s, &ext_l, TOL, false).unwrap().0;
            assert!(matches!(mapped_l, BSurface::Spline { .. } | BSurface::RationalSpline { .. }), "L-shape d={d}: {mapped_l:?}");

            // Slanting cut leaving the boss out (x + y <= 44, > 4.2 mm clear of the boss peak at (30, 20)): imports.
            let slant_walk = poly_walk(&s, &[(2.0, 2.0), (38.0, 2.0), (38.0, 6.0), (16.0, 28.0), (2.0, 28.0)]);
            let ext_slant = swept::Extent { points: slant_walk.clone(), seam: Vec::new(), walks: vec![slant_walk], curves: Vec::new() };
            let mapped_slant = swept::map_surface(&s, &ext_slant, TOL, false).unwrap().0;
            assert!(matches!(mapped_slant, BSurface::Spline { .. } | BSurface::RationalSpline { .. }), "slanting d={d}: {mapped_slant:?}");

            // Full rectangle covering the boss: refused.
            let ext_full = swept::Extent { points: outer.clone(), seam: Vec::new(), walks: vec![outer], curves: Vec::new() };
            let err_boss = swept::map_surface(&s, &ext_full, TOL, false).unwrap_err();
            assert!(err_boss.contains("fold") || err_boss.contains("curvature"), "boss on face d={d}: {err_boss}");
        }

        // 8. Curved hole edge passing just beside the fold at offset -6 (centre (29.6, 20.3),
        // radius 3.657860, starting at 4.871049 rad CW): the 32-segment chord dips into the fold,
        // so adaptive curve refinement from `ext.curves` is required for both two half-circles and
        // a single full-circle edge.
        {
            let data = format!("{header}{basis}#10=OFFSET_SURFACE('',#11,-6., .F.);\n");
            let exch = parse(&data);
            let s = crate::read::Reader::new(&exch, crate::read::Units::default()).surface(10).unwrap();
            let outer = poly_walk(&s, &[(2.0, 2.0), (38.0, 2.0), (38.0, 28.0), (2.0, 28.0)]);
            let (cx, cy, r, start) = (29.6_f64, 20.3_f64, 3.657_860_f64, 4.871_049_f64);
            let hole_pt = |th: f64| v3(s.point(cx + r * solidcore::math::det::cos(th), cy + r * solidcore::math::det::sin(th)).unwrap());
            // Fit a smooth cubic B-spline on the offset surface along the arc (stays well within TOL).
            let fit_curve = |a0: f64, a1: f64, segs: usize| -> (solidcore_record::brep::Curve, [f64; 2]) {
                let params: Vec<f64> = (0..=segs).map(|k| k as f64 / segs as f64).collect();
                let pts: Vec<[f64; 3]> = (0..=segs)
                    .map(|k| {
                        let th = a0 + (a1 - a0) * (k as f64) / (segs as f64);
                        let p = hole_pt(th);
                        [p.x, p.y, p.z]
                    })
                    .collect();
                let fit = solidcore_nurbs::interpolation::curve(&params, &pts, 3).unwrap();
                (solidcore_record::brep::Curve::Spline { knots: fit.knots, points: fit.controls }, [0.0, 1.0])
            };
            let sample_32 = |curve: &solidcore_record::brep::Curve, [lo, hi]: [f64; 2]| -> Vec<Vec3> {
                let ce = crate::kernel::CurveEval::new(curve).unwrap();
                (0..32).map(|k| ce.point(lo + (hi - lo) * f64::from(k) / 32.0).unwrap()).collect()
            };

            // Two CW half-circles starting at 4.871049 rad.
            let c1 = fit_curve(start, start - std::f64::consts::PI, 64);
            let c2 = fit_curve(start - std::f64::consts::PI, start - std::f64::consts::TAU, 64);
            let mut hole_half = sample_32(&c1.0, c1.1);
            hole_half.extend(sample_32(&c2.0, c2.1));
            hole_half.push(hole_half[0]);
            let mut pts_half = outer.clone();
            pts_half.extend_from_slice(&hole_half);
            // Without `ext.curves`, the 32-segment chord dips into the fold and is refused.
            let ext_half_coarse =
                swept::Extent { points: pts_half.clone(), seam: Vec::new(), walks: vec![outer.clone(), hole_half.clone()], curves: Vec::new() };
            assert!(swept::map_surface(&s, &ext_half_coarse, TOL, false).is_err(), "coarse 32-segment half-circle chord should dip into the fold");
            // With `ext.curves`, adaptive curve refinement follows the true round edge and accepts.
            let ext_half = swept::Extent { points: pts_half, seam: Vec::new(), walks: vec![outer.clone(), hole_half], curves: vec![c1, c2] };
            let mapped_half = swept::map_surface(&s, &ext_half, TOL, false).unwrap().0;
            assert!(
                matches!(mapped_half, BSurface::Spline { .. } | BSurface::RationalSpline { .. }),
                "tight half-circle hole at d=-6: {mapped_half:?}"
            );

            // Single full CW circle starting at 4.871049 rad (4x larger 32-segment chord dip).
            let c_full = fit_curve(start, start - std::f64::consts::TAU, 128);
            let mut hole_full = sample_32(&c_full.0, c_full.1);
            hole_full.push(hole_full[0]);
            let mut pts_full = outer.clone();
            pts_full.extend_from_slice(&hole_full);
            let ext_full_coarse =
                swept::Extent { points: pts_full.clone(), seam: Vec::new(), walks: vec![outer.clone(), hole_full.clone()], curves: Vec::new() };
            assert!(swept::map_surface(&s, &ext_full_coarse, TOL, false).is_err(), "coarse 32-segment full-circle chord should dip into the fold");
            let ext_full = swept::Extent { points: pts_full, seam: Vec::new(), walks: vec![outer.clone(), hole_full], curves: vec![c_full] };
            let mapped_full = swept::map_surface(&s, &ext_full, TOL, false).unwrap().0;
            assert!(
                matches!(mapped_full, BSurface::Spline { .. } | BSurface::RationalSpline { .. }),
                "tight full-circle hole at d=-6: {mapped_full:?}"
            );

            // Slightly off-surface edge curve (midpoints > TOL off the offset surface, so
            // refinement cannot invert every midpoint): must not falsely refuse.
            let c_off = {
                let pts: Vec<[f64; 3]> = (0..=128)
                    .map(|k| {
                        let th = start - std::f64::consts::TAU * (k as f64) / 128.0;
                        let p = hole_pt(th);
                        // Exact at 32-step vertices so the coarse walk matches, slightly off
                        // surface (2e-4 mm > TOL) at midpoints between them.
                        let off = if k % 4 == 0 { 0.0 } else { 2e-4 };
                        [p.x, p.y, p.z + off]
                    })
                    .collect();
                let params: Vec<f64> = (0..=128).map(|k| k as f64 / 128.0).collect();
                let fit = solidcore_nurbs::interpolation::curve(&params, &pts, 3).unwrap();
                (solidcore_record::brep::Curve::Spline { knots: fit.knots, points: fit.controls }, [0.0, 1.0])
            };
            let mut hole_off = sample_32(&c_off.0, c_off.1);
            hole_off.push(hole_off[0]);
            let mut pts_off = outer.clone();
            pts_off.extend_from_slice(&hole_off);
            let ext_off = swept::Extent { points: pts_off, seam: Vec::new(), walks: vec![outer, hole_off], curves: vec![c_off] };
            let mapped_off = swept::map_surface(&s, &ext_off, TOL, false).unwrap().0;
            assert!(
                matches!(mapped_off, BSurface::Spline { .. } | BSurface::RationalSpline { .. }),
                "slightly off-surface edge at d=-6 must not falsely refuse: {mapped_off:?}"
            );
        }

        // 9. Ten-times-larger boss (offset -60, rectangle (20, 20)..(380, 280), single full CW
        // circle hole at (296, 203), radius 36.701823, starting at 4.919767 rad): large hole
        // needs > 8192 points at fine chord tolerances and must still import cleanly, while a
        // large hole that leaves the boss on the face is still refused.
        {
            let u_knots10: Vec<f64> = [0.0, 0.0, 0.0].into_iter().chain((0..=20).map(|i| 20.0 * i as f64)).chain([400.0, 400.0, 400.0]).collect();
            let v_knots10: Vec<f64> = [0.0, 0.0, 0.0].into_iter().chain((0..=15).map(|i| 20.0 * i as f64)).chain([300.0, 300.0, 300.0]).collect();
            let gx10 = greville(&u_knots10);
            let gy10 = greville(&v_knots10);
            let mut pts10 = String::new();
            let mut grid10 = Vec::new();
            let mut id10 = 20;
            for &x in &gx10 {
                let mut ids = Vec::new();
                for &y in &gy10 {
                    let (dx, dy) = (x / 10.0 - 30.0, y / 10.0 - 20.0);
                    let z = 10.0 * (-(x / 10.0 - 20.0) * (x / 10.0 - 20.0) / 160.0 + 3.0 * solidcore::math::det::exp(-(dx * dx + dy * dy) / 12.5));
                    pts10.push_str(&format!("#{id10}=CARTESIAN_POINT('',({},{},{}));", real(x), real(y), real(z)));
                    ids.push(format!("#{id10}"));
                    id10 += 1;
                }
                grid10.push(format!("({})", ids.join(",")));
            }
            let u_vals10 = (0..=20).map(|i| real(20.0 * i as f64)).collect::<Vec<_>>().join(",");
            let v_vals10 = (0..=15).map(|i| real(20.0 * i as f64)).collect::<Vec<_>>().join(",");
            let basis10 = format!(
                "{pts10}#11=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,({}),.UNSPECIFIED.,.F.,.F.,.F.,({u_mults}),({v_mults}),({u_vals10}),({v_vals10}),.UNSPECIFIED.);",
                grid10.join(",")
            );
            let data10 = format!("{header}{basis10}#10=OFFSET_SURFACE('',#11,-60.,.F.);\n");
            let exch10 = parse(&data10);
            let s10 = crate::read::Reader::new(&exch10, crate::read::Units::default()).surface(10).unwrap();
            let outer10 = poly_walk(&s10, &[(20.0, 20.0), (380.0, 20.0), (380.0, 280.0), (20.0, 280.0)]);
            let fit_circle10 = |cx: f64, cy: f64, r: f64, start: f64| -> (solidcore_record::brep::Curve, [f64; 2]) {
                let segs = 128usize;
                let params: Vec<f64> = (0..=segs).map(|k| k as f64 / segs as f64).collect();
                let pts: Vec<[f64; 3]> = (0..=segs)
                    .map(|k| {
                        let th = start - std::f64::consts::TAU * (k as f64) / (segs as f64);
                        let p = v3(s10.point(cx + r * solidcore::math::det::cos(th), cy + r * solidcore::math::det::sin(th)).unwrap());
                        [p.x, p.y, p.z]
                    })
                    .collect();
                let fit = solidcore_nurbs::interpolation::curve(&params, &pts, 3).unwrap();
                (solidcore_record::brep::Curve::Spline { knots: fit.knots, points: fit.controls }, [0.0, 1.0])
            };
            let sample_32 = |curve: &solidcore_record::brep::Curve, [lo, hi]: [f64; 2]| -> Vec<Vec3> {
                let ce = crate::kernel::CurveEval::new(curve).unwrap();
                (0..32).map(|k| ce.point(lo + (hi - lo) * f64::from(k) / 32.0).unwrap()).collect()
            };

            // Regular hole closely surrounding the 10x boss: must import cleanly.
            let c_big = fit_circle10(296.0, 203.0, 36.701_823, 4.919_767);
            let mut hole_big = sample_32(&c_big.0, c_big.1);
            hole_big.push(hole_big[0]);
            let mut pts_big = outer10.clone();
            pts_big.extend_from_slice(&hole_big);
            let ext_big = swept::Extent { points: pts_big, seam: Vec::new(), walks: vec![outer10.clone(), hole_big], curves: vec![c_big] };
            let mapped_big = swept::map_surface(&s10, &ext_big, 1e-4, false).unwrap().0;
            assert!(
                matches!(mapped_big, BSurface::Spline { .. } | BSurface::RationalSpline { .. }),
                "10x tight full-circle hole at d=-60: {mapped_big:?}"
            );

            // Large hole shifted away from the boss so the fold stays on the face: still refused.
            let c_away = fit_circle10(120.0, 120.0, 36.701_823, 4.919_767);
            let mut hole_away = sample_32(&c_away.0, c_away.1);
            hole_away.push(hole_away[0]);
            let mut pts_away = outer10.clone();
            pts_away.extend_from_slice(&hole_away);
            let ext_away = swept::Extent { points: pts_away, seam: Vec::new(), walks: vec![outer10, hole_away], curves: vec![c_away] };
            let err_away = swept::map_surface(&s10, &ext_away, 1e-4, false).unwrap_err();
            assert!(err_away.contains("fold") || err_away.contains("curvature"), "10x boss still on face: {err_away}");
        }
    }
}

/// Runs `there` and each of `each`'s workers on threads of their own, catching a panic there as
/// the kernel's threads do (`kernel-solidcore`'s `join_beside` and `map_on_threads`).
struct Threads;

impl Beside for Threads {
    fn join(&self, here: &mut dyn FnMut(), there: &mut (dyn FnMut() + Send)) {
        std::thread::scope(|s| {
            s.spawn(move || {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(there));
            });
            here();
        });
    }

    fn each(&self, count: usize, work: &(dyn Fn(usize) + Sync)) {
        std::thread::scope(|s| {
            for i in 0..count {
                s.spawn(move || {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(i)));
                });
            }
        });
    }
}

/// The file's one solid item and the context it is read in, as [`read_solids`] finds them.
fn the_item(ex: &p21::Exchange) -> (u64, units::Context) {
    let item = ex.entities.iter().filter(|(_, e)| SOLID_ITEMS.contains(&e.name())).map(|(id, _)| *id).min().unwrap();
    let context = Index::new(ex).context.get(&item).map(|&c| units::context(ex, c)).unwrap_or_default();
    (item, context)
}

/// A solid's record, notes and face origins, bit for bit, or why it was refused.
fn read_as_text(read: R<Solid>) -> String {
    match read {
        Ok(s) => format!("{:?}\n{:?}\n{:?}", s.brep, s.notes, s.face_origin),
        Err(why) => format!("refused: {why}"),
    }
}

/// A solid read with its faces' pcurves and its finer read made ahead, on threads, is the solid
/// read one face and one read after the other: the hair step read finer for its riser (the
/// finer read made beside the stated one and taken), the cube whose top edges lie off its PLANE,
/// and the block whose patch's edges stand 0.5 mm off it (its pcurves made by the kernel, here
/// [`OnPatch`], for each face ahead).
#[test]
fn a_solid_read_with_work_made_ahead_is_the_solid_read_in_order() {
    let files = [hair_step(3e-4, 0.0, 4e-4, 1e-3), cube_with_its_top_plane_lifted(1e-3, 1e-5), block_with_a_twisted_patch(0.5)];
    for ex in &files {
        let (item, context) = the_item(ex);
        let in_order = OnPatch(Default::default());
        let alone = read_as_text(read_solid_with(ex, item, context, &in_order));
        assert!(!alone.starts_with("refused"), "{alone}");
        for _ in 0..3 {
            let ahead = OnPatch(Default::default());
            assert_eq!(read_as_text(read_solid_with_beside(ex, item, context, &ahead, &Threads)), alone);
        }
    }
    let (item, context) = the_item(&files[0]);
    let s = read_solid_with_beside(&files[0], item, context, &OnPatch(Default::default()), &Threads).unwrap();
    assert!(s.notes.iter().any(|n| n.ends_with("read at 7.500e-5 mm")), "{:?}", s.notes);
}

/// [`OnPatch`], panicking the first time it is asked on a thread other than the test's own.
struct PanicsAhead(OnPatch, std::sync::atomic::AtomicBool);

impl Trims for PanicsAhead {
    fn trims(&self, face: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
        if std::thread::current().name().is_none() && !self.1.swap(true, std::sync::atomic::Ordering::Relaxed) {
            panic!("a face made ahead panics");
        }
        self.0.trims(face)
    }
}

/// A face whose making ahead panics is made again in order: the read neither waits on it for
/// ever nor differs from the read made in order.
#[test]
fn a_face_whose_making_ahead_panics_is_made_again_in_order() {
    let ex = block_with_a_twisted_patch(0.5);
    let (item, context) = the_item(&ex);
    let alone = read_as_text(read_solid_with(&ex, item, context, &OnPatch(Default::default())));
    let panics = PanicsAhead(OnPatch(Default::default()), Default::default());
    assert_eq!(read_as_text(read_solid_with_beside(&ex, item, context, &panics, &Threads)), alone);
    assert!(panics.1.load(std::sync::atomic::Ordering::Relaxed), "the kernel was asked ahead");
}

/// #32903: a shelled 270-degree revolve with a sphere cut exported to STEP and imported back
/// through the kernel trim dropper must keep every edge's pcurve within the edge's tolerance
/// on every face it bounds (edge 23 on the spherical face used to drift 8.4e-5 mm off its
/// 3D curve at t ~= 0.478 while its tolerance was 3.9e-5 mm).
#[test]
fn shelled_revolve_with_sphere_cut_step_round_trip_pcurves_stay_within_edge_tolerance() {
    use solidcore::kernel::Kernel;
    use solidcore_ops::Body;
    use solidcore_ops::boolean::{BooleanOp, boolean};
    use solidcore_ops::offset::shell;
    use solidcore_ops::pcurve::{TrimFace, Trims};
    use solidcore_ops::pick;
    use solidcore_ops::sweep::{Curve, revolve};
    use solidcore_record::brep::{self as b, EdgeUseRef, Loop, OrientedEdge, OrientedFace, Region, Shell, Vertex};

    struct KernelTrims;
    impl Trims for KernelTrims {
        fn trims(&self, face: &TrimFace<'_>) -> Result<Vec<Vec<Curve2>>, String> {
            let mut edges: Vec<b::Edge> = face
                .edges
                .iter()
                .map(|e| b::Edge {
                    curve: e.curve.clone(),
                    nurbs: e.nurbs.cloned().map(Into::into),
                    interval: e.interval,
                    vertices: e.vertices,
                    tolerance: e.tolerance,
                    uses: Vec::new(),
                })
                .collect();
            let mut bare = Vec::new();
            let mut loops = Vec::new();
            for (li, l) in face.loops.iter().enumerate() {
                let mut uses = Vec::new();
                for (p, u) in l.iter().enumerate() {
                    edges[u.edge as usize].uses.push(EdgeUseRef { face: 0, r#loop: li as u32, position: p as u32, upper: !u.forward });
                    let pcurve = match &u.pcurve {
                        Some(pc) => pc.clone(),
                        None => {
                            bare.push((0u32, li as u32, p as u32));
                            Curve2::Spline {
                                knots: vec![edges[u.edge as usize].interval[0]; 2]
                                    .into_iter()
                                    .chain(vec![edges[u.edge as usize].interval[1]; 2])
                                    .collect(),
                                points: vec![[0.0; 2]; 2],
                            }
                        }
                    };
                    uses.push(OrientedEdge { edge: u.edge, forward: u.forward, pcurve: pcurve.into() });
                }
                loops.push(Loop::Edges { edges: uses });
            }
            let vertices = face.vertices.iter().map(|&point| Vertex { point, tolerance: face.tolerance }).collect();
            let record = b::Brep {
                version: b::VERSION,
                tolerance: face.tolerance,
                regions: vec![Region { shells: vec![0], void: false }],
                shells: vec![Shell::Faces { faces: vec![OrientedFace { face: 0, forward: true }], wires: Vec::new() }],
                faces: vec![b::Face { surface: face.surface.clone(), nurbs: face.nurbs.cloned().map(Into::into), domain: face.domain, loops }],
                edges,
                vertices,
            };
            let mut k = Kernel::default();
            let (mut brep, order_in) =
                solidcore_convert::brep::to_kernel_with_bare_uses(&mut k, &record, true, &bare).map_err(|e| format!("{e:?}"))?;
            let (out, order_out) = k.with_sampled_trim_raise(|k| solidcore_convert::brep::to_record(k, &mut brep)).map_err(|e| format!("{e:?}"))?;
            let made = &out.faces[0];
            let made_uses: Vec<&OrientedEdge> = made
                .loops
                .iter()
                .flat_map(|l| match l {
                    Loop::Edges { edges } => edges.as_slice(),
                    Loop::Vertex { .. } => &[],
                })
                .collect();
            let edge_of = |u: u32| order_out.edges.iter().position(|&id| id == order_in.edges[u as usize]).unwrap();
            let ours = face.loops.iter().flatten();
            let once = ours.clone().find(|u| ours.clone().filter(|v| v.edge == u.edge).count() == 1).unwrap();
            let at = edge_of(once.edge);
            let reversed = made_uses.iter().find(|m| m.edge as usize == at).unwrap().forward != once.forward;
            let mut result = Vec::new();
            for l in &face.loops {
                let mut pcs = Vec::new();
                for u in l {
                    let e = edge_of(u.edge);
                    let found = made_uses.iter().find(|m| m.edge as usize == e && m.forward == (u.forward != reversed)).unwrap();
                    pcs.push((*found.pcurve).clone());
                }
                result.push(pcs);
            }
            Ok(result)
        }
    }

    let pts = [[5.0, 0.0, 0.0], [25.0, 0.0, 0.0], [25.0, 0.0, -5.0], [5.0, 0.0, -5.0]];
    let loop_curves: Vec<Curve> = (0..4).map(|i| Curve::Line { start: pts[i], end: pts[(i + 1) % 4] }).collect();
    let rev = revolve(&loop_curves, [0.0; 3], [0.0, 0.0, 1.0], 1.5 * PI, true).unwrap();
    let (rev_rec, _) = rev.to_record().unwrap();
    let (rev, _) = Body::from_record(&rev_rec, true).unwrap();
    let sphere = solidcore_ops::make_sphere([-2.5, 5.0, -2.5], 10.0).unwrap();
    let (sph_rec, _) = sphere.to_record().unwrap();
    let (sphere, _) = Body::from_record(&sph_rec, true).unwrap();
    let cut = boolean(rev, sphere, BooleanOp::Subtract).unwrap().unwrap();
    let (cut_rec, _) = cut.to_record().unwrap();
    let (cut, _) = Body::from_record(&cut_rec, true).unwrap();
    let open = pick::faces(&cut, &[[0.0, -15.0, -2.5]], 1e-2).unwrap().unwrap();
    let order = cut.own_order();
    shell(&cut, &order, &open, -1.0).unwrap();
    let (rec, _) = cut.to_record().unwrap();

    let body = crate::write::product::ExportBody {
        name: "shelled".into(),
        record: &rec,
        color: None,
        faces: Vec::new(),
        layer: String::new(),
        material: None,
    };
    let text = crate::write::product::bodies(vec![body], &crate::write::product::Header::default()).unwrap();
    let ex = p21::parse(&text).unwrap();
    let imported = read_solids_with(&ex, &KernelTrims);
    assert!(imported.failures.is_empty(), "{:?}", imported.failures);
    assert_eq!(imported.solids.len(), 1);
    let back = &imported.solids[0].brep;

    for (ei, e) in back.edges.iter().enumerate() {
        let curve = solidcore_ops::eval_curve::ExactCurve::read(e.nurbs.as_deref().unwrap_or(&e.curve)).unwrap();
        let [t0, t1] = e.interval;
        for u in &e.uses {
            let f = &back.faces[u.face as usize];
            let surf = SurfaceEval::new(f.nurbs.as_deref().unwrap_or(&f.surface)).unwrap();
            let Loop::Edges { edges } = &f.loops[u.r#loop as usize] else { continue };
            let used = &edges[u.position as usize];
            let mut smax = 0.0_f64;
            let mut worst_frac = 0.0_f64;
            for i in 0..=2000 {
                let frac = i as f64 / 2000.0;
                let t = t0 + (t1 - t0) * frac;
                if let (Some(p), Some(uv)) = (curve.point(t), solidcore_ops::pcurve::eval(&used.pcurve, t))
                    && let Some(ps) = surf.point(uv)
                {
                    let d = p.dist(ps);
                    if d > smax {
                        smax = d;
                        worst_frac = frac;
                    }
                }
            }
            assert!(
                smax <= e.tolerance,
                "edge {ei} on face {}: pcurve gap {smax:.4e} at frac {worst_frac:.3} exceeds edge tolerance {:.4e}",
                u.face,
                e.tolerance,
            );
        }
    }
}

/// STEP `RECTANGULAR_TRIMMED_SURFACE` flips its basis normal iff `usense != vsense`
/// (ISO 10303-42 §4.4.129). Covers surface mapping, `Surface::normal`, nested
/// `OFFSET_SURFACE` / `SURFACE_OF_LINEAR_EXTRUSION` / nested trims, an open cylinder band
/// whose two circle loops do not uniquely pick the normal side, and a closed cylinder.
#[test]
fn issue_33643_rectangular_trimmed_surface_honours_senses() {
    let step_bool = |b: bool| if b { ".T." } else { ".F." };

    // 1. Direct surface mapping, eval::Surface::normal, and nested OFFSET_SURFACE / extrusion.
    for (usense, vsense) in [(true, true), (false, true), (true, false), (false, false)] {
        let flipped = usense != vsense;
        let (us, vs) = (step_bool(usense), step_bool(vsense));

        // Trimmed plane (basis normal +z).
        let plane = format!("#11=PLANE('',#4);#10=RECTANGULAR_TRIMMED_SURFACE('',#11,0.,10.,0.,10.,{us},{vs});");
        same_surface(&plane, (1.0, 9.0), (1.0, 9.0));
        let ex = parse(&format!(
            "#1=CARTESIAN_POINT('',(0.,0.,0.));#2=DIRECTION('',(0.,0.,1.));#3=DIRECTION('',(1.,0.,0.));#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);{plane}\n"
        ));
        let s = crate::read::Reader::new(&ex, crate::read::Units::default()).surface(10).unwrap();
        let n = v3(s.normal(5.0, 5.0).unwrap());
        let expected_z = if flipped { -1.0 } else { 1.0 };
        assert!((n.z - expected_z).abs() < 1e-9, "plane ({us},{vs}): normal {n:?}");
        let ext = swept::Extent { points: vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 0.0)], ..Default::default() };
        let (_, rev) = swept::map_surface(&s, &ext, DEFAULT_TOLERANCE, true).unwrap();
        assert_eq!(rev, flipped, "plane ({us},{vs}): reversed");

        // Trimmed cylinder (basis normal outward +r) and an OFFSET_SURFACE(+1) over it.
        let cyl = format!("#11=CYLINDRICAL_SURFACE('',#4,5.);#10=RECTANGULAR_TRIMMED_SURFACE('',#11,0.,6.283185307179586,0.,10.,{us},{vs});");
        same_surface(&cyl, (0.2, 6.0), (1.0, 9.0));
        let off = format!(
            "#12=CYLINDRICAL_SURFACE('',#4,5.);#11=RECTANGULAR_TRIMMED_SURFACE('',#12,0.,6.283185307179586,0.,10.,{us},{vs});#10=OFFSET_SURFACE('',#11,1.,.F.);"
        );
        let want_r = if flipped { 4.0 } else { 6.0 };
        assert!(
            matches!(same_surface(&off, (0.2, 6.0), (1.0, 9.0)), BSurface::Cylinder { radius, .. } if (radius - want_r).abs() < 1e-12),
            "offset(trimmed cyl) ({us},{vs}): want radius {want_r}"
        );

        // Trimmed extrusion of a circle along -z (canonical() already flips basis normal to inward).
        let ext_cyl = format!(
            "#7=DIRECTION('',(0.,0.,-1.));#8=CIRCLE('',#4,5.);#9=VECTOR('',#7,3.);#11=SURFACE_OF_LINEAR_EXTRUSION('',#8,#9);#10=RECTANGULAR_TRIMMED_SURFACE('',#11,0.,6.283185307179586,0.,3.,{us},{vs});"
        );
        same_surface(&ext_cyl, (0.2, 6.0), (0.2, 2.8));
        let ext_off = ext_cyl.replace("#10=RECTANGULAR", "#12=RECTANGULAR") + "#10=OFFSET_SURFACE('',#12,1.,.F.);";
        let want_ext_r = if flipped { 6.0 } else { 4.0 };
        assert!(
            matches!(same_surface(&ext_off, (0.2, 6.0), (0.2, 2.8)), BSurface::Cylinder { radius, .. } if (radius - want_ext_r).abs() < 1e-12),
            "offset(trimmed -z extrusion) ({us},{vs}): want radius {want_ext_r}"
        );
    }

    // Double-nested trimmed surfaces: two flips cancel back to the basis normal.
    let double_off = "#13=CYLINDRICAL_SURFACE('',#4,5.);\
#12=RECTANGULAR_TRIMMED_SURFACE('',#13,0.,6.283185307179586,0.,10.,.F.,.T.);\
#11=RECTANGULAR_TRIMMED_SURFACE('',#12,0.,6.283185307179586,0.,10.,.T.,.F.);\
#10=OFFSET_SURFACE('',#11,1.,.F.);";
    assert!(matches!(same_surface(double_off, (0.2, 6.0), (1.0, 9.0)), BSurface::Cylinder { radius, .. } if (radius - 6.0).abs() < 1e-12));

    // 2. Open cylinder band (two full circle loops, no seam edge): loops do not decide the side.
    for outward in [true, false] {
        for (usense, vsense) in [(true, true), (false, true), (true, false), (false, false)] {
            let flipped = usense != vsense;
            let (us, vs) = (step_bool(usense), step_bool(vsense));
            let mut w = W::default();
            let c = cylinder(&mut w, [0.0, 0.0], 5.0, [0.0, 10.0]);
            let trimmed = w.add(format!("RECTANGULAR_TRIMMED_SURFACE('',#{},0.,6.283185307179586,0.,10.,{us},{vs})", c.surface));
            // Outward normal (+r): bottom circle CCW (+u), top circle CW (-u).
            let ob = w.oe(c.circles[0], outward);
            let ot = w.oe(c.circles[1], !outward);
            let b0 = w.bound(&[ob], true, true);
            let b1 = w.bound(&[ot], false, true);
            let same_sense = outward != flipped;
            let face = w.face(&[b0, b1], trimmed, same_sense);
            let open = w.add(format!("OPEN_SHELL('',(#{face}))"));
            let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('band',(#{open}))"));
            let s = one_solid(&w.file(&[model]));
            assert!(s.sheet, "outward={outward} ({us},{vs})");
            assert!(!s.notes.iter().any(|n| n.contains("turned over")), "outward={outward} ({us},{vs}): unexpected notes {:?}", s.notes);
            let Shell::Faces { faces, .. } = &s.brep.shells[0] else { panic!("expected face shell") };
            assert_eq!(faces.len(), 1);
            let eval = SurfaceEval::new(&s.brep.faces[faces[0].face as usize].surface).unwrap();
            let uv = eval.project(Vec3::new(5.0, 0.0, 5.0), None, f64::INFINITY).unwrap();
            let (_, su, sv) = eval.derivs(uv[0], uv[1]).unwrap();
            let nat = su.cross(sv).normalized().unwrap();
            let face_n = if faces[0].forward { nat } else { -nat };
            let want_x = if outward { 1.0 } else { -1.0 };
            assert!(
                (face_n.x - want_x).abs() < 1e-9 && face_n.y.abs() < 1e-9 && face_n.z.abs() < 1e-9,
                "outward={outward} ({us},{vs}): got normal {face_n:?}, want ({want_x}, 0, 0)"
            );
        }
    }

    // 3. Closed cylinder whose side uses RECTANGULAR_TRIMMED_SURFACE(.F., .T.) with same_sense=.F.:
    // reads closed with exact volume and zero "faces turned over" notes.
    {
        let mut w = W::default();
        let c = cylinder(&mut w, [0.0, 0.0], 5.0, [0.0, 10.0]);
        let trimmed = w.add(format!("RECTANGULAR_TRIMMED_SURFACE('',#{},0.,6.283185307179586,0.,10.,.F.,.T.)", c.surface));
        let ring = [(c.circles[0], true), (c.seam, true), (c.circles[1], false), (c.seam, false)];
        let oes: Vec<u64> = ring.iter().map(|&(e, o)| w.oe(e, o)).collect();
        let side_bound = w.bound(&oes, true, true);
        let side_face = w.face(&[side_bound], trimmed, false);
        let ob = w.oe(c.circles[0], false);
        let bottom_bound = w.bound(&[ob], true, true);
        let bottom_plane = w.plane([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let bottom = w.face(&[bottom_bound], bottom_plane, false);
        let ot = w.oe(c.circles[1], true);
        let top_bound = w.bound(&[ot], true, true);
        let top_plane = w.plane([0.0, 0.0, 10.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let top = w.face(&[top_bound], top_plane, true);
        let shell = closed_shell(&mut w, &[bottom, side_face, top]);
        let solid = w.add(format!("MANIFOLD_SOLID_BREP('trimmed cyl',#{shell})"));
        let s = one_solid(&w.file(&[solid]));
        assert!(!s.sheet);
        assert!(s.notes.is_empty(), "unexpected notes {:?}", s.notes);
        let (body, _) = solidcore_ops::Body::from_record(&s.brep, false).unwrap();
        let check = body.check(solidcore_ops::CheckLevel::All).unwrap();
        assert_eq!(check.failures, 0, "{check:?}");
        let expected_vol = PI * 25.0 * 10.0;
        let vol = body.volume(1e-7).unwrap();
        assert!((vol - expected_vol).abs() < 1e-6 * expected_vol, "{vol} vs {expected_vol}");
    }

    // 4. Open cylinder band on OFFSET_SURFACE(RECTANGULAR_TRIMMED_SURFACE(CYL(R=5), .F., .T.), 1.0):
    // offset moves inward along the trimmed surface's flipped normal to radius 4.0.
    {
        let mut w = W::default();
        let band_edges = cylinder(&mut w, [0.0, 0.0], 4.0, [0.0, 10.0]);
        let base_a = w.axis([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let base_cyl = w.add(format!("CYLINDRICAL_SURFACE('',#{base_a},5.)"));
        let trimmed = w.add(format!("RECTANGULAR_TRIMMED_SURFACE('',#{base_cyl},0.,6.283185307179586,0.,10.,.F.,.T.)"));
        let off = w.add(format!("OFFSET_SURFACE('',#{trimmed},1.,.F.)"));
        let ob = w.oe(band_edges.circles[0], true);
        let ot = w.oe(band_edges.circles[1], false);
        let b0 = w.bound(&[ob], true, true);
        let b1 = w.bound(&[ot], false, true);
        let face = w.face(&[b0, b1], off, false);
        let open = w.add(format!("OPEN_SHELL('',(#{face}))"));
        let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('offset trimmed band',(#{open}))"));
        let s = one_solid(&w.file(&[model]));
        assert!(s.sheet);
        assert!(!s.notes.iter().any(|n| n.contains("turned over")), "unexpected notes {:?}", s.notes);
        let BSurface::Cylinder { radius, .. } = s.brep.faces[0].surface else {
            panic!("expected cylinder, got {:?}", s.brep.faces[0].surface);
        };
        assert!((radius - 4.0).abs() < 1e-12, "radius {radius}");
        let Shell::Faces { faces, .. } = &s.brep.shells[0] else { panic!("expected face shell") };
        assert!(faces[0].forward, "expected outward face normal");
    }
}

/// A fixed sequence of random numbers (xorshift).
struct Random(u64);

impl Random {
    fn random_below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    fn random_between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.random_below(1 << 20) as f64 / f64::from(1 << 20)
    }
}

/// Solids of cells of a ring, as [`ring_cells`] writes them.
struct RingCells {
    file: p21::Exchange,
    /// Its faces, the patch on the outer cylinder and the patch on the inner one first.
    faces: Vec<u64>,
    /// Each EDGE_CURVE written as its arc's chord: the start, the middle and the end of the arc.
    chords: std::collections::BTreeMap<u64, [V; 3]>,
    volume: f64,
}

/// A direction in the frame the ring stands in: tilted, and exact (thirds).
fn ring_turned([x, y, z]: V) -> V {
    let axes: [V; 3] = [[2.0 / 3.0, -2.0 / 3.0, 1.0 / 3.0], [1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0], [-2.0 / 3.0, -1.0 / 3.0, 2.0 / 3.0]];
    std::array::from_fn(|i| axes[0][i] * x + axes[1][i] * y + axes[2][i] * z)
}

/// The point of that frame at radius `r`, angle `t` (degrees) and height `z`.
fn ring_point(r: f64, t: f64, z: f64) -> V {
    let p = ring_turned([r * det::cos(t.to_radians()), r * det::sin(t.to_radians()), z]);
    [40.0 + p[0], p[1] - 25.0, p[2] + 15.0]
}

/// A solid of cells of a ring (radii 10 and 6 mm) about a tilted axis away from the origin, its
/// arcs written as the straight LINEs between their vertices, as the bracket of #14207 is. `rows`
/// are its layers, the top one first, between two of `heights` each, with a `#` for each cell the
/// solid has: the sector from `angles[k]` to `angles[k + 1]` degrees, the last one closing the
/// turn. The cells must hang together, no two of them at a corner alone. Its faces are the patch
/// on each cylinder, one for each run of level sides, and one for each run of sides through the
/// axis; every other edge is written from its end. With `random`, one point in four along a run
/// has a vertex, and one arc in four is written as the CIRCLE it is on.
fn ring_cells(angles: &[f64], heights: &[f64], rows: &[String], uncertainty: f64, mut random: Option<&mut Random>) -> RingCells {
    type Uses = Vec<(u64, bool)>;
    let back = |uses: &Uses| -> Uses { uses.iter().rev().map(|&(e, along)| (e, !along)).collect() };
    let mut one_in_four = || random.as_mut().is_some_and(|r| r.random_below(4) == 0);
    let radii = [10.0, 6.0];
    let (n, m) = (angles.len(), rows.len());
    let span = |k: usize| if k + 1 < n { angles[k + 1] - angles[k] } else { angles[0] + 360.0 - angles[n - 1] };
    // Layer `l` lies between the heights `l - 1` and `l`.
    let has = |k: usize, l: usize| (1..=m).contains(&l) && rows[m - l].as_bytes()[k % n] == b'#';
    // Along height `j` in sector `k`: 1 where the solid lies below it, -1 above. Along angle `k` in
    // layer `l`: 1 where it lies clockwise of it, -1 counterclockwise.
    let level = |k: usize, j: usize| i32::from(has(k, j)) - i32::from(has(k, j + 1));
    let upright = |k: usize, l: usize| i32::from(has(k + n - 1, l)) - i32::from(has(k, l));
    let turns = |k: usize, j: usize| level(k + n - 1, j) != level(k, j) || upright(k, j) != upright(k, j + 1);
    let mut w = W::default();
    let mut corners = std::collections::BTreeMap::new();
    for (wall, r) in radii.into_iter().enumerate() {
        for (j, &z) in heights.iter().enumerate() {
            // A whole circle has two vertices all the same.
            let whole = level(0, j) != 0 && (0..n).all(|k| level(k, j) == level(0, j));
            for (k, &t) in angles.iter().enumerate() {
                let bounds = turns(k, j) || level(k, j) != 0 || upright(k, j) != 0;
                if bounds && (turns(k, j) || whole && (k == 0 || k == n / 2) || one_in_four()) {
                    corners.insert((wall, k, j), (w.vertex(ring_point(r, t, z)), ring_point(r, t, z)));
                }
            }
        }
    }
    // The edges of the walls: from each corner counterclockwise, and up, to the next one.
    let (mut around, mut up) = (std::collections::BTreeMap::new(), std::collections::BTreeMap::new());
    let mut chords = std::collections::BTreeMap::new();
    for (&(wall, k, j), &(v, p)) in &corners {
        let (r, z) = (radii[wall], heights[j]);
        let from_end = (around.len() + up.len()) % 2 == 1;
        if level(k, j) != 0 {
            let steps = (1..=n).find(|s| corners.contains_key(&(wall, (k + s) % n, j))).unwrap();
            let turn: f64 = (0..steps).map(|s| span((k + s) % n)).sum();
            let end = (k + steps) % n;
            let (ends, along) = if from_end { ([corners[&(wall, end, j)], (v, p)], ".F.") } else { ([(v, p), corners[&(wall, end, j)]], ".T.") };
            let edge = if one_in_four() {
                let circle = w.circle(ring_point(0.0, 0.0, z), ring_turned([0.0, 0.0, 1.0]), ring_turned([1.0, 0.0, 0.0]), r);
                w.add(format!("EDGE_CURVE('',#{},#{},#{circle},{along})", ends[0].0, ends[1].0))
            } else {
                let edge = w.line_edge(ends[0], ends[1], true, 1.0);
                let mut arc = [0.0, 0.5, 1.0].map(|f| ring_point(r, angles[k] + f * turn, z));
                if from_end {
                    arc.reverse();
                }
                chords.insert(edge, arc);
                edge
            };
            around.insert((wall, k, j), ((edge, !from_end), end, turn));
        }
        if upright(k, j + 1) != 0 {
            let end = (j + 1..=m).find(|&j| corners.contains_key(&(wall, k, j))).unwrap();
            let edge = w.line_edge((v, p), corners[&(wall, k, end)], true, 1.0);
            up.insert((wall, k, j), ((edge, true), end));
        }
    }
    let mut out = std::collections::BTreeMap::new();
    for k in 0..n {
        for j in 0..=m {
            if turns(k, j) {
                out.insert((k, j), (w.line_edge(corners[&(1, k, j)], corners[&(0, k, j)], true, 1.0), true));
            }
        }
    }
    let mut faces = Vec::new();
    let mut face = |w: &mut W, loops: &[(Uses, bool)], surface: u64, same_sense: bool| {
        let bounds: Vec<u64> = loops
            .iter()
            .map(|(uses, outer)| {
                let oes: Vec<u64> = uses.iter().map(|&(e, along)| w.oe(e, along)).collect();
                w.bound(&oes, *outer, true)
            })
            .collect();
        faces.push(w.face(&bounds, surface, same_sense));
    };
    let axis = w.axis(ring_point(0.0, 0.0, 0.0), ring_turned([0.0, 0.0, 1.0]), ring_turned([1.0, 0.0, 0.0]));
    for (wall, r) in radii.into_iter().enumerate() {
        // The edge from each corner that has the solid to its left, seen from outside the ring.
        let mut next = std::collections::BTreeMap::new();
        let mut side = |(from, to): ((usize, usize), (usize, usize)), (edge, along): (u64, bool), turn: f64, forward: bool| {
            let (from, to, turn) = if forward { (from, to, turn) } else { (to, from, -turn) };
            next.insert(from, ((edge, along == forward), to, turn));
        };
        for (&(_, k, j), &(edge, end, turn)) in around.iter().filter(|((on, ..), _)| *on == wall) {
            side(((k, j), (end, j)), edge, turn, level(k, j) == -1);
        }
        for (&(_, k, j), &(edge, end)) in up.iter().filter(|((on, ..), _)| *on == wall) {
            side(((k, j), (k, end)), edge, 0.0, upright(k, j + 1) == 1);
        }
        let mut loops = Vec::new();
        while let Some((&start, _)) = next.first_key_value() {
            // The outline's loop turns by nothing in all and has its inside to its left; a window's has it to its right.
            let (mut at, mut uses, mut turned, mut area) = (start, Uses::new(), 0.0, 0.0);
            while let Some((edge, end, turn)) = next.remove(&at) {
                uses.push(edge);
                (turned, area) = (turned + turn, area - turn * heights[at.1]);
                at = end;
            }
            assert_eq!(at, start, "{rows:?}: a loop closes");
            loops.push((if wall == 0 { uses } else { back(&uses) }, turned.abs() < 1.0 && area > 0.0));
        }
        let cylinder = w.add(format!("CYLINDRICAL_SURFACE('',#{axis},{})", real(r)));
        face(&mut w, &loops, cylinder, wall == 0);
    }
    let round = |wall: usize, k0: usize, k1: usize, j: usize| {
        let (mut uses, mut k) = (Uses::new(), k0);
        loop {
            let (edge, end, _) = around[&(wall, k, j)];
            uses.push(edge);
            k = end;
            if k == k1 {
                return uses;
            }
        }
    };
    let rise = |wall: usize, k: usize, j0: usize, j1: usize| {
        let (mut uses, mut j) = (Uses::new(), j0);
        while j < j1 {
            let (edge, end) = up[&(wall, k, j)];
            uses.push(edge);
            j = end;
        }
        uses
    };
    let ways = |uses: Uses, turned: bool| if turned { back(&uses) } else { uses };
    for (j, &z) in heights.iter().enumerate() {
        let below = |k: usize| level(k, j) == -1;
        let plane = |w: &mut W, k: usize| {
            w.plane(ring_point(0.0, 0.0, z), ring_turned([0.0, 0.0, if below(k) { -1.0 } else { 1.0 }]), ring_turned([1.0, 0.0, 0.0]))
        };
        if level(0, j) != 0 && (0..n).all(|k| level(k, j) == level(0, j)) {
            let surface = plane(&mut w, 0);
            let rims = [ways(round(0, 0, 0, j), below(0)), ways(back(&round(1, 0, 0, j)), below(0))];
            face(&mut w, &rims.map(|uses| (uses, false)), surface, true);
            continue;
        }
        for k0 in (0..n).filter(|&k| level(k, j) != 0 && level(k + n - 1, j) != level(k, j)) {
            let k1 = (1..=n).map(|s| (k0 + s) % n).find(|&k| level(k, j) != level(k0, j)).unwrap();
            let mut uses = round(0, k0, k1, j);
            uses.push((out[&(k1, j)].0, false));
            uses.extend(back(&round(1, k0, k1, j)));
            uses.push(out[&(k0, j)]);
            let surface = plane(&mut w, k0);
            face(&mut w, &[(ways(uses, below(k0)), true)], surface, true);
        }
    }
    for (k, &t) in angles.iter().enumerate() {
        for j0 in (0..m).filter(|&j| upright(k, j + 1) != 0 && upright(k, j) != upright(k, j + 1)) {
            let j1 = (j0 + 1..=m).find(|&j| upright(k, j + 1) != upright(k, j0 + 1)).unwrap();
            let mut uses = vec![out[&(k, j0)]];
            uses.extend(rise(0, k, j0, j1));
            uses.push((out[&(k, j1)].0, false));
            uses.extend(back(&rise(1, k, j0, j1)));
            let clockwise = upright(k, j0 + 1) == 1;
            let (c, s) = (det::cos(t.to_radians()), det::sin(t.to_radians()));
            let normal = if clockwise { [-s, c, 0.0] } else { [s, -c, 0.0] };
            let surface = w.plane(ring_point(0.0, 0.0, 0.0), ring_turned(normal), ring_turned([0.0, 0.0, 1.0]));
            face(&mut w, &[(ways(uses, clockwise), true)], surface, true);
        }
    }
    let cells = (0..n).flat_map(|k| (1..=m).map(move |l| (k, l))).filter(|&(k, l)| has(k, l));
    let volume = cells.map(|(k, l)| span(k).to_radians() / 2.0 * (radii[0] * radii[0] - radii[1] * radii[1]) * (heights[l] - heights[l - 1])).sum();
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('ring cells',#{shell})"));
    RingCells { file: w.file_with_uncertainty(&[solid], uncertainty), faces, chords, volume }
}

/// `rows` of [`ring_cells`].
fn ring_rows(rows: &[&str]) -> Vec<String> {
    rows.iter().map(|r| r.to_string()).collect()
}

/// The one solid of `file` read closed, with `arcs` straight edges read as arcs and the volume
/// `volume`; `what` names it.
fn reads_closed_with_arcs(what: &str, file: &p21::Exchange, arcs: usize, volume: f64) -> Solid {
    let read = read_solids_with(file, &FoldedTrims);
    assert!(read.failures.is_empty(), "{what}: {:?}", read.failures);
    let s = read.solids.into_iter().next().unwrap();
    assert!(!s.sheet, "{what}: {:?}", s.notes);
    let note = format!("{arcs} straight edges across a cylinder read as the arcs they are the chords of");
    assert!(s.notes.iter().any(|n| n == &note), "{what}: not {arcs} arcs: {:?}", s.notes);
    solidcore_ops::record_check::validate(&s.brep).unwrap();
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
    assert!(body.is_manifold_solid().unwrap(), "{what}");
    let read = body.mass_properties(1e-8).unwrap().volume;
    assert!((read - volume).abs() <= 1e-5 * volume, "{what}: {read} vs {volume}");
    s
}

/// #14207: a bracket's arcs are written as the straight lines between their vertices, up to a
/// whole radius off the cylinders they bound. Those cylinders' faces were left out ("an edge lies
/// 0.4686 mm off the face's surface") and the parts came in open. Each such edge is the arc where
/// its cylinder meets the plane across it, on the side the cylinder's face says. The solids turn
/// by a quarter, by a half (both arcs are as long), by three quarters (the arc is the longer
/// one), up and down stairs, round windows of 90, 180 and 270 degrees, where the wall lies to both
/// sides of an edge, and all the way round over a step whose lower rim is 100 degrees and its
/// upper one the other 260, where the seam a whole turn gets cuts one arc of each rim in two. Each
/// reads as a closed solid whose volume is its cells', theta / 2 (R^2 - r^2) h each: the other arc
/// of any one edge would leave it open or far off.
#[test]
fn an_arc_written_as_its_chord_is_read_as_the_arc_its_faces_meet_in() {
    for (angles, heights, rows, arcs, cut) in [
        (&[0.0, 90.0][..], &[0.0, 12.0][..], &["#."][..], 4, 0),
        (&[20.0, 200.0], &[0.0, 12.0], &["#."], 4, 0),
        (&[-35.0, 235.0], &[0.0, 12.0], &["#."], 4, 0),
        (&[0.0, 90.0, 180.0], &[0.0, 5.0, 12.0], &[".#.", "##."], 6, 0),
        (&[10.0, 80.0, 190.0, 280.0], &[0.0, 4.0, 9.0, 12.0], &["#...", "#.#.", "###."], 8, 0),
        (&[0.0, 20.0, 110.0, 130.0, 310.0, 340.0], &[0.0, 4.0, 8.0, 12.0], &["#####.", "#.#.#.", "#####."], 12, 0),
        (&[0.0, 35.0, 305.0, 340.0], &[0.0, 4.0, 8.0, 12.0], &["###.", "#.#.", "###."], 8, 0),
        (&[0.0, 100.0], &[0.0, 1.0, 12.0], &["##", "#."], 8, 4),
    ] {
        let ring = ring_cells(angles, heights, &ring_rows(rows), TOL_Q, None);
        let what = format!("{rows:?} at {angles:?}");
        assert_eq!(ring.chords.len(), arcs, "{what}");
        let s = reads_closed_with_arcs(&what, &ring.file, arcs, ring.volume);
        let round = s.brep.edges.iter().filter(|e| matches!(e.curve, solidcore_record::brep::Curve::Circle { .. })).count();
        assert_eq!((round, s.brep.faces.len()), (arcs + cut, ring.faces.len()), "{what}");
    }
}

/// Which of a circle's two arcs a chord stands for follows from the wall's outline, whatever that
/// is: on 400 random ones (3 to 7 sectors in 1 to 4 layers, with windows, steps, whole turns,
/// vertices along straight runs and arcs written as circles), the arc of every chord runs through
/// its middle, and from its edge's start. Neither the shorter arc nor the wall's lowest and
/// highest vertices would do: they gave 9 % of such outlines a wrong one. Every twentieth is read
/// whole, closed and with its cells' volume.
#[test]
fn a_chord_is_the_arc_beside_the_face_on_any_outline() {
    let random = &mut Random(14207);
    let (mut wrong, mut count) = (Vec::new(), 0);
    for round in 0..400 {
        let (n, m) = (3 + random.random_below(5), 1 + random.random_below(4));
        // A walk from cell to cell, and the corners two cells alone meet at filled in.
        let mut filled = vec![vec![false; n]; m];
        let (mut l, mut k) = (random.random_below(m), random.random_below(n));
        for _ in 0..=random.random_below(2 * n * m) {
            filled[l][k] = true;
            (l, k) = match random.random_below(4) {
                0 => (l, (k + 1) % n),
                1 => (l, (k + n - 1) % n),
                2 => ((l + 1).min(m - 1), k),
                _ => (l.saturating_sub(1), k),
            };
        }
        while let Some((l, k)) = (1..m).flat_map(|l| (0..n).map(move |k| (l, k))).find(|&(l, k)| {
            let [a, b, c, d] = [filled[l - 1][k], filled[l - 1][(k + 1) % n], filled[l][k], filled[l][(k + 1) % n]];
            a == d && b == c && a != b
        }) {
            (filled[l][k], filled[l][(k + 1) % n]) = (true, true);
        }
        let rows: Vec<String> = filled.iter().map(|row| row.iter().map(|c| if *c { '#' } else { '.' }).collect()).collect();
        // Sectors of 40 degrees or more: every chord is past what a tolerance covers.
        let first = random.random_between(0.0, 360.0);
        let mut angles: Vec<f64> = (0..n).map(|_| random.random_between(0.0, 360.0 - 40.0 * n as f64)).collect();
        angles.sort_by(f64::total_cmp);
        let angles: Vec<f64> = angles.iter().enumerate().map(|(k, a)| first + 40.0 * k as f64 + a).collect();
        let mut heights = vec![random.random_between(-5.0, 5.0)];
        for l in 0..m {
            heights.push(heights[l] + random.random_between(0.5, 4.0));
        }
        let ring = ring_cells(&angles, &heights, &rows, TOL_Q, Some(&mut *random));
        let what = format!("{rows:?} at {angles:?}, {heights:?}");
        with_builder(&ring.file, |b| {
            let arcs = b.chord_arcs(&ring.faces);
            for (edge, points) in &ring.chords {
                let fits = arcs.get(edge).is_some_and(|arc| {
                    let Mapped { curve, interval: [low, high], with_step, .. } = arc.mapped();
                    let eval = CurveEval::new(&curve).unwrap();
                    let (from, to) = if with_step { (low, high) } else { (high, low) };
                    let at = |f: f64| eval.point(from + f * (to - from)).unwrap();
                    points.iter().zip([0.0, 0.5, 1.0]).all(|(p, f)| at(f).dist(v3(*p)) < 1e-9)
                });
                count += 1;
                if !fits {
                    wrong.push(format!("#{edge} of {what}: {:?}", arcs.get(edge)));
                }
            }
        });
        if wrong.is_empty() && round % 20 == 0 && !ring.chords.is_empty() {
            reads_closed_with_arcs(&what, &ring.file, ring.chords.len(), ring.volume);
        }
    }
    assert!(wrong.is_empty() && count > 2000, "{} of {count} chords are not their arcs, the first {:?}", wrong.len(), wrong.first());
}

/// The bracket of #14207 states an accuracy of 8 mm, more than some of its walls are high or wide.
/// How near a chord's ends lie to the arc is measured instead: the arcs of a half turn half a
/// millimetre high, and of a step 5 degrees (0.87 mm) wide beside a longer one, are read at that
/// accuracy as at any other.
///
/// That step's ends are one point to a read at 1 mm, the most it takes of the 8, and its rim's trim
/// missed one of them: the wall was refused ("an edge lies 0.8724 mm off the face's surface"), as
/// it was where the file writes the arcs as circles. The part is read again at an accuracy that
/// tells them apart, and says so.
#[test]
fn a_chord_is_read_as_its_arc_however_loose_the_stated_accuracy() {
    for uncertainty in [TOL_Q, 8.0] {
        for (angles, heights, rows, arcs) in
            [(&[20.0, 200.0][..], &[0.0, 0.5][..], &["#."][..], 4), (&[0.0, 90.0, 95.0], &[0.0, 6.0, 12.0], &["#..", "##."], 6)]
        {
            let ring = ring_cells(angles, heights, &ring_rows(rows), uncertainty, None);
            reads_closed_with_arcs(&format!("{rows:?} at {angles:?} to {uncertainty} mm"), &ring.file, arcs, ring.volume);
        }
    }
    // A `Random` of 0 stays 0: every arc is written as the circle it is on.
    let ring = ring_cells(&[0.0, 90.0, 95.0], &[0.0, 6.0, 12.0], &ring_rows(&["#..", "##."]), 8.0, Some(&mut Random(0)));
    let read = read_solids_with(&ring.file, &FoldedTrims);
    assert!(ring.chords.is_empty() && read.failures.is_empty(), "{:?}", read.failures);
    let s = &read.solids[0];
    let finer = "a face with edges as short as 8.724e-1 mm has an edge off its surface: read at 2.181e-1 mm";
    assert!(!s.sheet && s.notes.iter().any(|n| n.contains(finer)), "{:?}", s.notes);
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
    let volume = body.mass_properties(1e-8).unwrap().volume;
    assert!((volume - ring.volume).abs() <= 1e-5 * ring.volume, "{volume} vs {}", ring.volume);
}

/// A quarter (x >= 0, y >= 0) of a rod of radius 1.6 mm, as thick as those of #14207, from z = 0 up
/// to the plane z = `h` + `a` x + `b` y, in a file that states an accuracy of 8 mm. Every edge is
/// written as the LINE between its vertices, but the one where the wall meets the upper plane as
/// `rim` writes it, from (1.6, 0) to (0, 1.6). Returns the file and the rod's volume.
fn cut_rod([h, a, b]: V, rim: impl FnOnce(&mut W) -> Option<u64>) -> (p21::Exchange, f64) {
    let r = 1.6;
    let mut w = W::default();
    let points = [[0.0; 3], [r, 0.0, 0.0], [0.0, r, 0.0], [0.0, 0.0, h], [r, 0.0, h + a * r], [0.0, r, h + b * r]];
    let v = points.map(|p| (w.vertex(p), p));
    let mut edges = std::collections::HashMap::new();
    if let Some(curve) = rim(&mut w) {
        edges.insert((4, 5), w.add(format!("EDGE_CURVE('',#{},#{},#{curve},.T.)", v[4].0, v[5].0)));
    }
    let axis = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let wall = w.add(format!("CYLINDRICAL_SURFACE('',#{axis},{})", real(r)));
    let up = 1.0 / (1.0 + a * a + b * b).sqrt();
    let surfaces = [
        wall,
        w.plane([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
        w.plane(points[3], [-a * up, -b * up, up], [0.0, 1.0, 0.0]),
        w.plane([0.0; 3], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]),
        w.plane([0.0; 3], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ];
    let loops: [&[usize]; 5] = [&[1, 2, 5, 4], &[0, 2, 1], &[3, 4, 5], &[0, 1, 4, 3], &[0, 3, 5, 2]];
    let faces: Vec<u64> = loops
        .into_iter()
        .zip(surfaces)
        .map(|(corners, surface)| {
            let next = corners.iter().cycle().skip(1);
            let uses: Vec<(u64, bool)> = corners
                .iter()
                .zip(next)
                .map(|(&p, &q)| match edges.get(&(q, p)) {
                    Some(&e) => (e, false),
                    None => (*edges.entry((p, q)).or_insert_with(|| w.line_edge(v[p], v[q], true, 1.0)), true),
                })
                .collect();
            let oes: Vec<u64> = uses.into_iter().map(|(e, along)| w.oe(e, along)).collect();
            let bound = w.bound(&oes, true, true);
            w.face(&[bound], surface, true)
        })
        .collect();
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('cut rod',#{shell})"));
    (w.file_with_uncertainty(&[solid], 8.0), h * PI * r * r / 4.0 + (a + b) * r * r * r / 3.0)
}

/// Where a slanted plane cuts a cylinder they meet in an ellipse, and its chord stays the line the
/// file writes, so the wall is refused as before, whatever accuracy the file states: on a rod cut
/// by a plane leaning 10 degrees about the chord, which is within 0.47 mm of the whole circle
/// through its ends, and by one that leans along it, whose ends are half a millimetre apart in
/// height. Both are within the 1 mm the reader takes of the 8 mm stated here. Without the wall the
/// rod reads open, with no chord read as an arc: how far up the ellipse runs is not known, so the
/// wall's outline does not settle the square end's either. Cut square, the same rod reads closed
/// with both.
#[test]
fn a_chord_of_a_slanted_cut_stays_a_line_at_any_stated_accuracy() {
    let tilt = det::tan(10.0f64.to_radians()) * std::f64::consts::FRAC_1_SQRT_2;
    for (what, cut) in [("about the chord", [5.0 + 1.6 * tilt, -tilt, -tilt]), ("along it", [5.25, -0.25 / 1.6, 0.25 / 1.6])] {
        let (file, _) = cut_rod(cut, |_| None);
        let read = read_solids_with(&file, &FoldedTrims);
        let [refused] = read.failures.as_slice() else { panic!("{what}: {:?} read", read.solids.iter().map(|s| &s.notes).collect::<Vec<_>>()) };
        assert!(refused.message.contains("off the face's surface"), "{what}: {}", refused.message);
        let context = units::Context { uncertainty: Some(8.0), ..units::Context::default() };
        let s = read_solid_without(&file, refused.item, context, &FoldedTrims, &named_face(&refused.message).into_iter().collect()).unwrap();
        assert!(s.sheet && s.brep.faces.len() == 4 && !s.notes.iter().any(|n| n.contains("chords")), "{what}: {:?}", s.notes);
    }
    let (file, volume) = cut_rod([5.0, 0.0, 0.0], |_| None);
    reads_closed_with_arcs("square", &file, 2, volume);
}

/// A curve of another kind in the wall's outline hides the heights it runs through, and no others:
/// under a slanted cut written as the ELLIPSE it is, or as the rational spline that is the same
/// curve, the rod's lower chord is read as its arc and the rod closed. Beside a cut that dips
/// below both chords of a wall and rises above them, neither chord says which way round it goes
/// (the wall lies below them, though no vertex of it does), so they stay lines.
#[test]
fn a_chord_beside_a_curve_of_another_kind_is_an_arc_only_where_that_settles_it() {
    let ellipse = |w: &mut W, r: f64, [h, a, b]: V| {
        let slope = (a * a + b * b).sqrt();
        let long = (1.0 + slope * slope).sqrt();
        let place = w.axis([0.0, 0.0, h], [-a / long, -b / long, 1.0 / long], [a / slope / long, b / slope / long, slope / long]);
        w.add(format!("ELLIPSE('',#{place},{},{})", real(r * long), real(r)))
    };
    let cut = [5.0, 0.5, -1.25];
    let (file, volume) = cut_rod(cut, |w| Some(ellipse(w, 1.6, cut)));
    reads_closed_with_arcs("under an ellipse", &file, 1, volume);
    let (file, volume) = cut_rod(cut, |w| {
        let [h, a, b] = cut;
        let poles = [[1.6, 0.0], [1.6, 1.6], [0.0, 1.6]].map(|[x, y]| w.pt([x, y, h + a * x + b * y]));
        Some(w.add(format!(
            "(BOUNDED_CURVE()B_SPLINE_CURVE(2,({}),.UNSPECIFIED.,.F.,.F.)B_SPLINE_CURVE_WITH_KNOTS((3,3),(0.,1.),.UNSPECIFIED.)CURVE()GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_CURVE((1.,{},1.))REPRESENTATION_ITEM(''))",
            list(&poles),
            real(std::f64::consts::FRAC_1_SQRT_2)
        )))
    });
    reads_closed_with_arcs("under a spline", &file, 1, volume);

    // Highest at 260 degrees: from 0 degrees at height 0 to 200 degrees at height 5.4, and 6.6 mm below 0 on the way.
    let highest = 260.0f64.to_radians();
    let dip = [-8.0 * det::cos(highest), 0.8 * det::cos(highest), 0.8 * det::sin(highest)];
    let mut w = W::default();
    let across = |t: f64| [10.0 * det::cos(t.to_radians()), 10.0 * det::sin(t.to_radians())];
    let top = dip[0] + dip[1] * across(200.0)[0] + dip[2] * across(200.0)[1];
    let v = [(0.0, 0.0), (100.0, 0.0), (100.0, top), (200.0, top)].map(|(t, z)| {
        let [x, y] = across(t);
        (w.vertex([x, y, z]), [x, y, z])
    });
    let (low, riser, high) = (w.line_edge(v[0], v[1], true, 1.0), w.line_edge(v[1], v[2], true, 1.0), w.line_edge(v[2], v[3], true, 1.0));
    let rim = ellipse(&mut w, 10.0, dip);
    let rim = w.add(format!("EDGE_CURVE('',#{},#{},#{rim},.T.)", v[0].0, v[3].0));
    let axis = w.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let wall = w.add(format!("CYLINDRICAL_SURFACE('',#{axis},10.)"));
    let planes = [0.0, top].map(|z| w.plane([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]));
    let faces = [(&[(rim, true), (high, false), (riser, false), (low, false)][..], wall), (&[(low, true)], planes[0]), (&[(high, true)], planes[1])]
        .map(|(uses, surface)| {
            let oes: Vec<u64> = uses.iter().map(|&(e, along)| w.oe(e, along)).collect();
            let bound = w.bound(&oes, true, true);
            w.face(&[bound], surface, true)
        });
    let arcs = with_builder(&w.file(&faces), |b| b.chord_arcs(&faces));
    assert!(arcs.is_empty(), "{arcs:?}");
}

/// A shell may name a face any number of times, a few bytes each, and is refused only when its
/// faces are read. Before that, each is looked through for chords once, and none once the read is
/// cancelled.
#[test]
fn a_face_is_looked_through_for_chords_once_however_often_its_shell_names_it() {
    use solidcore_ops::cancel::{CancelToken, within};

    let ring = ring_cells(&[0.0, 90.0], &[0.0, 12.0], &ring_rows(&["#."]), TOL_Q, None);
    let looked = |faces: &[u64]| with_builder(&ring.file, |b| (b.chord_arcs(faces).len(), b.chord_faces));
    let named: Vec<u64> = ring.faces.iter().copied().cycle().take(1000 * ring.faces.len()).collect();
    let (arcs, faces) = looked(&ring.faces);
    assert_eq!(arcs, 4);
    assert_eq!(looked(&named), (arcs, faces), "{} faces named", named.len());
    // Its third poll finds the token cancelled.
    assert_eq!(within(&CancelToken::after_polls(3), || looked(&named)), (0, 2));
}

/// Adds a copy of entity `from` with its parameter `at` set to `param`, and returns its id.
fn add_copy(ex: &mut p21::Exchange, from: u64, at: usize, param: Param) -> u64 {
    let mut e = ex.get(from).unwrap().clone();
    e.records[0].params[at] = param;
    let id = ex.entities.keys().next_back().unwrap() + 1;
    ex.entities.insert(id, e);
    id
}

/// A face names a loop in a few bytes, so faces that share a long one come to far more uses of
/// edges than the file has entities. They are counted before a face is looked through, and past two
/// for each entity the shell's edges stay as written: 100 faces on the wall of a quarter ring that
/// name one loop of 1000 uses are not looked through at all, where each was. The ring itself is.
#[test]
fn faces_that_share_a_long_loop_are_not_all_looked_through_for_chords() {
    let mut ring = ring_cells(&[0.0, 90.0], &[0.0, 12.0], &ring_rows(&["#."]), TOL_Q, None);
    let ex = &mut ring.file;
    let wall = ring.faces[0];
    let bound = ex.get(wall).unwrap().params()[1].as_list().unwrap()[0].as_ref_id().unwrap();
    let edges = ex.get(bound).unwrap().params()[1].as_ref_id().unwrap();
    let uses: Vec<Param> = ex.get(edges).unwrap().params()[1].as_list().unwrap().iter().cycle().take(1000).cloned().collect();
    let edges = add_copy(ex, edges, 1, Param::List(uses));
    let bound = add_copy(ex, bound, 1, Param::Ref(edges));
    let sharing: Vec<u64> = (0..100).map(|_| add_copy(ex, wall, 1, Param::List(vec![Param::Ref(bound)]))).collect();
    let looked = |faces: &[u64]| with_builder(&ring.file, |b| (b.chord_arcs(faces).len(), b.chord_faces));
    assert_eq!(looked(&sharing), (0, 0));
    assert_eq!(looked(&ring.faces).0, 4);
}

/// An edge names a spline in a few bytes, so a wall's edges can come to far more control points than
/// the file has entities. A curve that several edges of a wall share is gone through once: 60 edges
/// on one spline of 1000 points cost 1000, not 60 000, and all four chords are read as arcs. With a
/// spline each, their points end at four for each entity, and the last one started: that wall's two
/// chords, beside curves that may then lie anywhere, stay as written, and the other wall's are arcs.
#[test]
fn splines_that_many_edges_share_are_not_gone_through_for_each() {
    let ring = ring_cells(&[0.0, 90.0], &[0.0, 12.0], &ring_rows(&["#."]), TOL_Q, None);
    let looked = |splines: usize| {
        let mut file = ring.file.clone();
        let of = |file: &p21::Exchange, id: u64, at: usize| file.get(id).unwrap().params()[at].as_ref_id().unwrap();
        let bound = file.get(ring.faces[0]).unwrap().params()[1].as_list().unwrap()[0].as_ref_id().unwrap();
        let wire = of(&file, bound, 1);
        let mut uses = file.get(wire).unwrap().params()[1].as_list().unwrap().to_vec();
        let used = uses[0].as_ref_id().unwrap();
        let edge = of(&file, used, 3);
        let vertex = of(&file, edge, 1);
        let corner = of(&file, vertex, 1);
        // Closed edges at a corner of the wall, on splines that stay there.
        let splines: Vec<u64> = (0..splines)
            .map(|_| {
                let id = add_copy(&mut file, edge, 0, Param::Str(String::new()));
                let spline = &mut file.entities.get_mut(&id).unwrap().records[0];
                spline.name = "QUASI_UNIFORM_CURVE".into();
                let no = || Param::Enum("F".into());
                spline.params = vec![
                    Param::Str(String::new()),
                    Param::Int(1),
                    Param::List(vec![Param::Ref(corner); 1000]),
                    Param::Enum("UNSPECIFIED".into()),
                    no(),
                    no(),
                ];
                id
            })
            .collect();
        for spline in splines.iter().cycle().take(60) {
            let closed = add_copy(&mut file, edge, 2, Param::Ref(vertex));
            file.entities.get_mut(&closed).unwrap().records[0].params[3] = Param::Ref(*spline);
            uses.push(Param::Ref(add_copy(&mut file, used, 3, Param::Ref(closed))));
        }
        file.entities.get_mut(&wire).unwrap().records[0].params[1] = Param::List(uses);
        let (arcs, points) = with_builder(&file, |b| (b.chord_arcs(&ring.faces).len(), b.chord_points));
        (arcs, points, file.entities.len())
    };
    let (arcs, points, _) = looked(1);
    assert_eq!((arcs, points), (4, 1000), "one spline for all");
    let (arcs, points, entities) = looked(60);
    assert_eq!(arcs, 2, "a spline each: {points} points");
    assert!(points < 4 * entities + 1000 && points < 30_000, "{points} points for {entities} entities");
}

/// The entity that `text` writes. The spaces after it stand for the rest of a real file: a list of
/// points as short as `#9` is denser alone than the parser takes a text of its length to be.
fn entity_of(text: &str) -> p21::Entity {
    let rest = " ".repeat(text.len());
    let file = format!("ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1={text}{rest};\nENDSEC;\nEND-ISO-10303-21;\n");
    p21::parse(&file).unwrap().get(1).unwrap().clone()
}

/// Which faces hold an edge's arc is told by the kind of their surfaces, and a spline's is not read
/// for it: a face on a net of 100 control points with impossible knots, whose loop uses one chord 20
/// times, costs none of them, where reading it at each use went through 2000. That chord has uses on
/// no cylinder and no plane now, so it stays as written, and with it the other one of its wall, whose
/// outline is not known any more; the two of the other wall are arcs.
#[test]
fn a_faces_spline_surface_is_not_read_to_look_for_chords() {
    let mut ring = ring_cells(&[0.0, 90.0], &[0.0, 12.0], &ring_rows(&["#."]), TOL_Q, None);
    let ex = &mut ring.file;
    let bound = ex.get(ring.faces[0]).unwrap().params()[1].as_list().unwrap()[0].as_ref_id().unwrap();
    let wire = ex.get(bound).unwrap().params()[1].as_ref_id().unwrap();
    let uses = ex.get(wire).unwrap().params()[1].as_list().unwrap().to_vec();
    let edge_of = |used: &Param| ex.get(used.as_ref_id().unwrap()).unwrap().params()[3].as_ref_id().unwrap();
    let chord = uses.iter().find(|used| ring.chords.contains_key(&edge_of(used))).unwrap().clone();
    let start = ex.get(edge_of(&chord)).unwrap().params()[1].as_ref_id().unwrap();
    let corner = ex.get(start).unwrap().params()[1].as_ref_id().unwrap();
    let row = format!("({})", vec![format!("#{corner}"); 50].join(","));
    let surface = ex.entities.keys().next_back().unwrap() + 1;
    let net = format!("B_SPLINE_SURFACE_WITH_KNOTS('',1,1,({row},{row}),.UNSPECIFIED.,.F.,.F.,.F.,(9,9),(9,9),(0.,1.),(0.,1.),.UNSPECIFIED.)");
    ex.entities.insert(surface, entity_of(&net));
    let wire = add_copy(ex, wire, 1, Param::List(vec![chord; 20]));
    let bound = add_copy(ex, bound, 1, Param::Ref(wire));
    let face = add_copy(ex, ring.faces[0], 1, Param::List(vec![Param::Ref(bound)]));
    ex.entities.get_mut(&face).unwrap().records[0].params[2] = Param::Ref(surface);
    let faces: Vec<u64> = ring.faces.iter().copied().chain([face]).collect();
    let (arcs, controls, why) = with_builder(&ring.file, |b| {
        let arcs = b.chord_arcs(&faces).len();
        (arcs, b.reader.controls, [b.reader.surface(surface).err(), b.reader.surface(surface).err()])
    });
    assert_eq!((arcs, controls), (2, 0));
    // It is a surface that does not read, and says why again without another look at its points.
    assert!(why[0].is_some() && why[0] == why[1], "{why:?}");
    assert_eq!(with_builder(&ring.file, |b| ([(); 3].map(|()| b.reader.surface(surface).is_err()), b.reader.controls)), ([true; 3], 100));
}

/// A spline whose knots do not fit is found out only after its control points were gone through. One
/// of 1000, under a trimmed curve of its own in each of 60 edges on both walls, is gone through once
/// for all of them, not again for the second wall. Of 60 such splines, one for each edge, their points
/// end at four for each entity, and the last one started, as those of splines that read do. The
/// chords beside a curve that does not read stay as written: here all four, of both walls.
#[test]
fn a_spline_that_does_not_read_is_gone_through_once_and_counted() {
    let ring = ring_cells(&[0.0, 90.0], &[0.0, 12.0], &ring_rows(&["#."]), TOL_Q, None);
    let looked = |splines: usize| {
        let mut file = ring.file.clone();
        let mut broken = Vec::new();
        for wall in 0..2 {
            let of = |file: &p21::Exchange, id: u64, at: usize| file.get(id).unwrap().params()[at].as_ref_id().unwrap();
            let bound = file.get(ring.faces[wall]).unwrap().params()[1].as_list().unwrap()[0].as_ref_id().unwrap();
            let wire = of(&file, bound, 1);
            let mut uses = file.get(wire).unwrap().params()[1].as_list().unwrap().to_vec();
            let used = uses[0].as_ref_id().unwrap();
            let edge = of(&file, used, 3);
            let vertex = of(&file, edge, 1);
            let corner = of(&file, vertex, 1);
            for i in 0..30 {
                if broken.len() < splines {
                    let id = file.entities.keys().next_back().unwrap() + 1;
                    let points = vec![format!("#{corner}"); 1000].join(",");
                    let text = format!("B_SPLINE_CURVE_WITH_KNOTS('',1,({points}),.UNSPECIFIED.,.F.,.F.,(9,9),(0.,1.),.UNSPECIFIED.)");
                    file.entities.insert(id, entity_of(&text));
                    broken.push(id);
                }
                let spline = broken[(30 * wall + i) % broken.len()];
                let trimmed = file.entities.keys().next_back().unwrap() + 1;
                let text = format!("TRIMMED_CURVE('',#{spline},(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(1.)),.T.,.PARAMETER.)");
                file.entities.insert(trimmed, entity_of(&text));
                let closed = add_copy(&mut file, edge, 2, Param::Ref(vertex));
                file.entities.get_mut(&closed).unwrap().records[0].params[3] = Param::Ref(trimmed);
                uses.push(Param::Ref(add_copy(&mut file, used, 3, Param::Ref(closed))));
            }
            file.entities.get_mut(&wire).unwrap().records[0].params[1] = Param::List(uses);
        }
        let (arcs, controls) = with_builder(&file, |b| (b.chord_arcs(&ring.faces).len(), b.reader.controls));
        (arcs, controls, file.entities.len())
    };
    let (arcs, controls, _) = looked(1);
    assert_eq!((arcs, controls), (0, 1000), "one spline for all");
    let (arcs, controls, entities) = looked(60);
    assert_eq!(arcs, 0, "a spline each: {controls} control points");
    assert!(controls >= 1000 && controls < 4 * entities + 1000, "{controls} control points for {entities} entities");
}

/// Stairs of five steps, one 90 degrees wide and four 29. The chords of the narrow ones lie 0.19 and
/// 0.32 mm off their cylinders in the middle, which an edge's tolerance covers, and those of the
/// wide one 1.8 and 2.9 mm, which none does. All are arcs written the same way, so all are read as
/// arcs, and the solid has the volume of its cells. Kept as a line, each narrow one takes the sliver
/// between line and arc off its step or adds it: 4 % of the step's face in all.
#[test]
fn a_short_chord_beside_a_long_one_is_its_arc_too() {
    let rows = ring_rows(&["#.....", "##....", "###...", "####..", "#####."]);
    let ring = ring_cells(&[0.0, 90.0, 119.0, 148.0, 177.0, 206.0], &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0], &rows, TOL_Q, None);
    // One chord along the bottom and one on each step, on both walls.
    assert_eq!(ring.chords.len(), 12);
    reads_closed_with_arcs("stairs", &ring.file, 12, ring.volume);
}

/// Some writers put a trimmed surface round a face's, and a trimmed curve round an edge's line. The
/// chords below them are arcs as well. A quarter turn is read with every surface and every line of
/// its file wrapped, and the wrapped surfaces' normals kept, or turned round by their senses and
/// each face's own sense with them: the same part. Taken for the wall's other side, the arcs would
/// go the long way round.
#[test]
fn chords_under_trimmed_surfaces_and_curves_are_arcs_too() {
    let ring = ring_cells(&[0.0, 90.0], &[0.0, 12.0], &ring_rows(&["#."]), TOL_Q, None);
    let named = |names: &[&str]| -> Vec<u64> { ring.file.entities.iter().filter(|(_, e)| names.contains(&e.name())).map(|(&id, _)| id).collect() };
    // `id` becomes the wrapper, round a copy of what it was, so every reference to it finds the wrapper.
    let wrap = |ex: &mut p21::Exchange, id: u64, name: &str, rest: &str| {
        let copy = ex.entities.keys().next_back().unwrap() + 1;
        let was = ex.get(id).unwrap().clone();
        ex.entities.insert(copy, was);
        let text = format!("ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1={name}('',#{copy},{rest});\nENDSEC;\nEND-ISO-10303-21;\n");
        let wrapper = p21::parse(&text).unwrap().get(1).unwrap().clone();
        ex.entities.insert(id, wrapper);
    };
    for (senses, turned) in [(".T.,.T.", false), (".F.,.F.", false), (".F.,.T.", true), (".T.,.F.", true)] {
        let mut file = ring.file.clone();
        for surface in named(&["CYLINDRICAL_SURFACE", "PLANE"]) {
            wrap(&mut file, surface, "RECTANGULAR_TRIMMED_SURFACE", &format!("0.,1.,0.,1.,{senses}"));
        }
        for line in named(&["LINE"]) {
            wrap(&mut file, line, "TRIMMED_CURVE", "(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(1.)),.T.,.PARAMETER.");
        }
        for &face in ring.faces.iter().filter(|_| turned) {
            let sense = &mut file.entities.get_mut(&face).unwrap().records[0].params[3];
            *sense = Param::Enum(if sense.as_bool().unwrap() { "F" } else { "T" }.into());
        }
        reads_closed_with_arcs(senses, &file, 4, ring.volume);
    }
}

/// The solid of `ring`'s file, and its shell.
fn ring_item(ring: &RingCells) -> (u64, u64) {
    let (&item, e) = ring.file.entities.iter().find(|(_, e)| e.name() == "MANIFOLD_SOLID_BREP").unwrap();
    (item, e.params()[1].as_ref_id().unwrap())
}

/// How many edges of `record` are on circles.
fn circle_edges(record: &Brep) -> usize {
    record.edges.iter().filter(|e| matches!(e.curve, solidcore_record::brep::Curve::Circle { .. })).count()
}

/// A face read on its own, as it is where the kernel refuses its part, has the arcs its part has:
/// each bounds a wall and the plane across it. With the line the file writes, each wall was refused
/// by itself, and left out of the surface body such a part comes in as.
#[test]
fn a_face_read_alone_has_the_arcs_of_its_item() {
    let ring = ring_cells(&[0.0, 90.0, 180.0], &[0.0, 5.0, 12.0], &ring_rows(&[".#.", "##."]), TOL_Q, None);
    let faces = read_faces_with(&ring.file, ring_item(&ring).0, units::Context::default(), &FoldedTrims).unwrap();
    assert_eq!(faces.iter().map(|f| f.face).collect::<Vec<_>>(), ring.faces);
    let round: usize = faces.iter().map(|f| circle_edges(f.record.as_ref().unwrap())).sum();
    assert_eq!(round, 2 * ring.chords.len());
    // Each says which of its edges they are, as one body of them all counts an edge of two once.
    let said: Vec<u64> = faces.iter().flat_map(|f| f.chords.iter().copied()).collect();
    assert_eq!(said.len(), 2 * ring.chords.len());
    assert_eq!(said.into_iter().collect::<std::collections::BTreeSet<_>>(), ring.chords.keys().copied().collect());
}

/// A surface model lists the walls in one open shell and the flat faces in another, so each arc has
/// one use in either. The arcs are settled from both shells at once, and are the same whichever is
/// listed first. From one shell alone an edge has one face, which settles nothing: it stayed the
/// line the file writes and the walls were left out.
#[test]
fn shells_that_share_an_edge_read_it_as_one_arc() {
    let ring = ring_cells(&[0.0, 90.0, 180.0], &[0.0, 5.0, 12.0], &ring_rows(&[".#.", "##."]), TOL_Q, None);
    let (item, shell) = ring_item(&ring);
    let (walls, flat) = ring.faces.split_at(2);
    for shells in [[walls, flat], [flat, walls]] {
        let mut file = ring.file.clone();
        let shells = shells.map(|faces| {
            let open = add_copy(&mut file, shell, 1, Param::List(faces.iter().map(|&f| Param::Ref(f)).collect()));
            file.entities.get_mut(&open).unwrap().records[0].name = "OPEN_SHELL".into();
            Param::Ref(open)
        });
        let model = &mut file.entities.get_mut(&item).unwrap().records[0];
        model.name = "SHELL_BASED_SURFACE_MODEL".into();
        model.params[1] = Param::List(shells.to_vec());
        let read = read_solids_with(&file, &FoldedTrims);
        assert!(read.failures.is_empty(), "{:?}", read.failures);
        let [s] = read.solids.as_slice() else { panic!("{} items", read.solids.len()) };
        assert_eq!((s.brep.faces.len(), circle_edges(&s.brep)), (ring.faces.len(), ring.chords.len()), "{:?}", s.notes);
    }
}

/// Where cells of a part share an edge it has more than two faces, and is its arc where every one
/// of them says so. A second face on the outer wall of a quarter ring, with that wall's loop, says
/// the same of the wall's two chords as the first. They stay lines, and the inner wall's two are
/// arcs still, where the second face lies on the other side of its loop (the way round is the
/// longer one), or on a thinner cylinder through the same rulings. Where a face with the bottom's
/// loop lies on a plane along the axis, no circle is on all the faces of the bottom's two chords;
/// how far up their curves run is not known, so nothing settles the top's two either.
#[test]
fn an_edge_of_many_faces_is_its_arc_where_they_all_say_so() {
    let ring = ring_cells(&[0.0, 90.0], &[0.0, 12.0], &ring_rows(&["#."]), TOL_Q, None);
    let (outer, bottom, side) = (ring.faces[0], ring.faces[2], ring.faces[4]);
    let surface = |ex: &p21::Exchange, face: u64| ex.get(face).unwrap().params()[2].as_ref_id().unwrap();
    let count = |add: &dyn Fn(&mut p21::Exchange) -> u64| {
        let mut file = ring.file.clone();
        let faces = [ring.faces.as_slice(), &[add(&mut file)]].concat();
        with_builder(&file, |b| b.chord_arcs(&faces).len())
    };
    assert_eq!(count(&|ex| add_copy(ex, outer, 3, Param::Enum("T".into()))), 4, "another face on the same side");
    assert_eq!(count(&|ex| add_copy(ex, outer, 3, Param::Enum("F".into()))), 2, "one on the other side");
    // The chord's middle is 10 / sqrt(2) from the ring's axis, and sqrt(8^2 - 50) from the thinner one's.
    let thinner = |ex: &mut p21::Exchange| {
        let wall = surface(ex, outer);
        let axis = ex.get(wall).unwrap().params()[1].as_ref_id().unwrap();
        let point = ex.get(axis).unwrap().params()[1].as_ref_id().unwrap();
        let foot = ring_point(50.0f64.sqrt() - 14.0f64.sqrt(), 45.0, 0.0);
        let point = add_copy(ex, point, 1, Param::List(foot.map(Param::Real).to_vec()));
        let axis = add_copy(ex, axis, 1, Param::Ref(point));
        let wall = add_copy(ex, wall, 1, Param::Ref(axis));
        ex.entities.get_mut(&wall).unwrap().records[0].params[2] = Param::Real(8.0);
        add_copy(ex, outer, 2, Param::Ref(wall))
    };
    assert_eq!(count(&thinner), 2, "one on another cylinder");
    assert_eq!(count(&|ex| add_copy(ex, bottom, 2, Param::Ref(surface(ex, side)))), 0, "one on a plane along the axis");
}

/// A face that names one loop in bound after bound is a few bytes a bound, but each names every edge
/// of the loop again. Its uses are not collected past [`MAX_LOOP`] on the way to the arcs written
/// as chords, and its loop is collected once wherever else its edges are asked for: at the limit
/// they are, and the file is refused as before.
#[test]
fn a_loop_named_by_many_bounds_is_not_collected_past_the_limit() {
    let per_loop = MAX_LOOP / 4;
    let face = |bounds: usize| {
        // As long as references in a real file are: the parser refuses a text of too many parameters
        // for its length.
        let edges = vec!["#1000001"; per_loop].join(",");
        let bounds = vec!["#3"; bounds].join(",");
        let text = format!(
            "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1000001=ORIENTED_EDGE('',*,*,#9,.F.);\n#2=EDGE_LOOP('',({edges}));\n\
             #3=FACE_BOUND('',#2,.T.);\n#4=ADVANCED_FACE('',({bounds}),#8,.T.);\nENDSEC;\nEND-ISO-10303-21;\n"
        );
        p21::parse(&text).unwrap()
    };
    let at = face(4);
    let uses = face_edge_uses(&at, at.get(4).unwrap()).unwrap();
    assert!(uses.len() == 4 * per_loop && uses.iter().all(|u| *u == (9, false)));
    let past = face(5);
    assert!(face_edge_uses(&past, past.get(4).unwrap()).is_none(), "{} uses", 5 * per_loop);
    assert_eq!(face_edge_loops(&past, past.get(4).unwrap()), [vec![9; per_loop]]);
}

/// A face of more edges than the reader takes is left out, and the face beside it is still read:
/// where the edge between them is written with no curve, that is where their two surfaces meet, and
/// the oversized face still has one.
#[test]
fn a_face_of_too_many_edges_still_gives_its_neighbour_the_curve_between_them() {
    let mut ex = quarter_rod(&["wall line"], false);
    let item = *ex.entities.iter().find(|(_, e)| e.name() == "MANIFOLD_SOLID_BREP").unwrap().0;
    let read = |ex: &p21::Exchange| -> Vec<bool> {
        let faces = read_faces_with(ex, item, units::Context::default(), &FoldedTrims).unwrap();
        faces.into_iter().map(|f| f.record.is_ok()).collect()
    };
    assert_eq!(read(&ex), [true; 5]);
    // The plane y = 0 names its loop of four edges often enough to pass the limit.
    let (shell, _) = item_shells(&ex, item).unwrap();
    let flat_y = shell_faces(&ex, shell[0]).unwrap().0[3];
    let Param::List(bounds) = &mut ex.entities.get_mut(&flat_y).unwrap().records[0].params[1] else { panic!("bounds") };
    let bound = bounds[0].clone();
    bounds.resize(MAX_LOOP / 4 + 1, bound);
    assert_eq!(read(&ex), [true, true, true, false, true]);
}

/// A chord within what an edge's tolerance covers stays the line the file writes, so a file whose
/// curves are drawn in short segments reads as it did: over 8 degrees the outer wall's chord lies
/// 10 (1 - cos 4 degrees) = 0.0244 mm off it.
#[test]
fn a_chord_an_edge_tolerance_covers_stays_a_line() {
    let ring = ring_cells(&[0.0, 8.0], &[0.0, 12.0], &ring_rows(&["#."]), TOL_Q, None);
    let read = read_solids_with(&ring.file, &FoldedTrims);
    assert!(read.failures.is_empty(), "{:?}", read.failures);
    let s = &read.solids[0];
    assert!(!s.sheet, "{:?}", s.notes);
    assert!(s.brep.edges.iter().all(|e| matches!(e.curve, solidcore_record::brep::Curve::Line { .. })), "every edge is a line");
    assert!(!s.notes.iter().any(|n| n.contains("chords")), "{:?}", s.notes);
}

/// A 40 x 30 x 20 block whose four corners are cubic walls (handles 0.6 of the way to the
/// corner), each a `B_SPLINE_SURFACE_WITH_KNOTS` of three spans: the side continued, the corner,
/// the side continued, its face the middle span (it ends on the two inner knots). With `bulge`,
/// the continued sides bend off their line by `bulge k^2` of the corner's length at `k` along
/// them, so the surface turns at the face's edges: a crease beyond the face, none in it.
fn cubic_cornered_block(bulge: f64) -> String {
    cubic_cornered_block_written(bulge, 0.0, &|x| format!("{x:?}"))
}

/// [`cubic_cornered_block`] moved by `(at, -at, at)`, every number written by `num` (as an
/// exporter rounds them).
fn cubic_cornered_block_written(bulge: f64, at: f64, num: &dyn Fn(f64) -> String) -> String {
    let (rx, ry, wd, dp, ht) = (0.2, 0.12, 40.0, 30.0, 20.0);
    let mut l: Vec<String> = Vec::new();
    let mut e = |x: String| -> String {
        l.push(x);
        format!("#{}", l.len())
    };
    let n3 = |v: [f64; 3]| format!("({},{},{})", num(v[0]), num(v[1]), num(v[2]));
    let q = [(rx, 0.0), (wd - rx, 0.0), (wd, ry), (wd, dp - ry), (wd - rx, dp), (rx, dp), (0.0, dp - ry), (0.0, ry)];
    let tip = |i: usize| match i {
        1 => Some((wd, 0.0)),
        3 => Some((wd, dp)),
        5 => Some((0.0, dp)),
        7 => Some((0.0, 0.0)),
        _ => None,
    };
    let mv = |a: (f64, f64), t: (f64, f64), f: f64| (a.0 + (t.0 - a.0) * f, a.1 + (t.1 - a.1) * f);
    let pt = |e: &mut dyn FnMut(String) -> String, p: [f64; 3]| e(format!("CARTESIAN_POINT('',{})", n3([p[0] + at, p[1] - at, p[2] + at])));
    let ctrl = |i: usize| -> Vec<(f64, f64)> {
        let (a, b, t) = (q[i], q[(i + 1) % 8], tip(i).unwrap_or_default());
        let off = |p: (f64, f64), k: f64| {
            let (x, y) = mv(p, t, -k);
            let (sx, sy) = (p.0 - t.0, p.1 - t.1);
            (x - sy * bulge * k * k, y + sx * bulge * k * k)
        };
        let mut c: Vec<(f64, f64)> = [1.0, 2.0 / 3.0, 1.0 / 3.0].iter().map(|&k| off(a, k)).collect();
        c.extend([a, mv(a, t, 0.6), mv(b, t, 0.6), b]);
        c.extend([1.0 / 3.0, 2.0 / 3.0, 1.0].iter().map(|&k| off(b, k)));
        c
    };
    let vx = |e: &mut dyn FnMut(String) -> String, z: f64, i: usize| {
        let p = pt(e, [q[i].0, q[i].1, z]);
        e(format!("VERTEX_POINT('',{p})"))
    };
    let lo: Vec<String> = (0..8).map(|i| vx(&mut e, 0.0, i)).collect();
    let hi: Vec<String> = (0..8).map(|i| vx(&mut e, ht, i)).collect();
    let line = |e: &mut dyn FnMut(String) -> String, a: [f64; 3], b: [f64; 3], va: &str, vb: &str| {
        let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let dir = e(format!("DIRECTION('',{})", n3([d[0] / len, d[1] / len, d[2] / len])));
        let v = e(format!("VECTOR('',{dir},1.)"));
        let p = pt(e, a);
        let c = e(format!("LINE('',{p},{v})"));
        e(format!("EDGE_CURVE('',{va},{vb},{c},.T.)"))
    };
    let (mut lo_e, mut hi_e, mut up) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..8 {
        let (j, a, b) = ((i + 1) % 8, q[i], q[(i + 1) % 8]);
        up.push(line(&mut e, [a.0, a.1, 0.0], [a.0, a.1, ht], &lo[i], &hi[i]));
        for (z, vs, out) in [(0.0, &lo, &mut lo_e), (ht, &hi, &mut hi_e)] {
            let edge = if let Some(t) = tip(i) {
                let ps: Vec<String> = [a, mv(a, t, 0.6), mv(b, t, 0.6), b].iter().map(|p| pt(&mut e, [p.0, p.1, z])).collect();
                let c = e(format!("B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.)", ps.join(",")));
                e(format!("EDGE_CURVE('',{},{},{c},.T.)", vs[i], vs[j]))
            } else {
                line(&mut e, [a.0, a.1, z], [b.0, b.1, z], &vs[i], &vs[j])
            };
            out.push(edge);
        }
    }
    let face = |e: &mut dyn FnMut(String) -> String, oes: Vec<String>, s: String| {
        let lp = e(format!("EDGE_LOOP('',({}))", oes.join(",")));
        let b = e(format!("FACE_OUTER_BOUND('',{lp},.T.)"));
        e(format!("ADVANCED_FACE('',({b}),{s},.T.)"))
    };
    let ax = |e: &mut dyn FnMut(String) -> String, o: [f64; 3], z: [f64; 3], x: [f64; 3]| {
        let p = pt(e, o);
        let (dz, dx) = (e(format!("DIRECTION('',{})", n3(z))), e(format!("DIRECTION('',{})", n3(x))));
        e(format!("AXIS2_PLACEMENT_3D('',{p},{dz},{dx})"))
    };
    let mut faces = Vec::new();
    for i in 0..8 {
        let (j, a, b) = ((i + 1) % 8, q[i], q[(i + 1) % 8]);
        let s = if tip(i).is_some() {
            let rows: Vec<String> = ctrl(i)
                .iter()
                .map(|p| {
                    let (p0, p1) = (pt(&mut e, [p.0, p.1, 0.0]), pt(&mut e, [p.0, p.1, ht]));
                    format!("({p0},{p1})")
                })
                .collect();
            e(format!(
                "B_SPLINE_SURFACE_WITH_KNOTS('',3,1,({}),.UNSPECIFIED.,.F.,.F.,.F.,(4,3,3,4),(2,2),(0.,1.,2.,3.),(0.,1.),.UNSPECIFIED.)",
                rows.join(",")
            ))
        } else {
            let len = det::hypot(b.0 - a.0, b.1 - a.1);
            let d = [(b.0 - a.0) / len, (b.1 - a.1) / len, 0.0];
            let p = ax(&mut e, [a.0, a.1, 0.0], [d[1], -d[0], 0.0], d);
            e(format!("PLANE('',{p})"))
        };
        let oes = vec![
            e(format!("ORIENTED_EDGE('',*,*,{},.T.)", lo_e[i])),
            e(format!("ORIENTED_EDGE('',*,*,{},.T.)", up[j])),
            e(format!("ORIENTED_EDGE('',*,*,{},.F.)", hi_e[i])),
            e(format!("ORIENTED_EDGE('',*,*,{},.F.)", up[i])),
        ];
        faces.push(face(&mut e, oes, s));
    }
    let bottom: Vec<String> = (0..8).rev().map(|i| e(format!("ORIENTED_EDGE('',*,*,{},.F.)", lo_e[i]))).collect();
    let p = ax(&mut e, [0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
    let s = e(format!("PLANE('',{p})"));
    faces.push(face(&mut e, bottom, s));
    let top: Vec<String> = (0..8).map(|i| e(format!("ORIENTED_EDGE('',*,*,{},.T.)", hi_e[i]))).collect();
    let p = ax(&mut e, [0.0, 0.0, ht], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let s = e(format!("PLANE('',{p})"));
    faces.push(face(&mut e, top, s));
    let shell = e(format!("CLOSED_SHELL('',({}))", faces.join(",")));
    let solid = e(format!("MANIFOLD_SOLID_BREP('block',{shell})"));
    let unit = e("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))".into());
    let angle = e("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))".into());
    let solid_angle = e("(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT())".into());
    let un = e(format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6),{unit},'distance_accuracy_value','')"));
    let ctx = e(format!(
        "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT(({un}))GLOBAL_UNIT_ASSIGNED_CONTEXT(({unit},{angle},{solid_angle}))REPRESENTATION_CONTEXT('',''))"
    ));
    let o = ax(&mut e, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    e(format!("ADVANCED_BREP_SHAPE_REPRESENTATION('',({o},{solid}),{ctx})"));
    let mut t = String::from(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','',(''),(''),'','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n",
    );
    for (i, x) in l.iter().enumerate() {
        let _ = writeln!(t, "#{}={x};", i + 1);
    }
    t.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    t
}

/// The side of a cubic corner of [`cubic_cornered_block`] continued from the corner's end `p`, away
/// from its tip `t`, `k` of the corner's length along it, bent off its line by `bulge k^2` of that
/// length. The control row before the corner's knot (`k = 1/3`) turns the surface there by
/// `atan(bulge / 3)`. The same continuation `cubic_cornered_block_written` writes (its `off`), for the
/// tests below.
fn continued_side(p: (f64, f64), t: (f64, f64), bulge: f64, k: f64) -> (f64, f64) {
    let (sx, sy) = (p.0 - t.0, p.1 - t.1);
    (p.0 + (t.0 - p.0) * -k - sy * bulge * k * k, p.1 + (t.1 - p.1) * -k + sx * bulge * k * k)
}

/// The volume of [`cubic_cornered_block`] shelled with its top open at wall `w`: the block less its
/// inside, the profile's inner parallel at `w` raised from `w` to the top. The profile is convex
/// and its corners' radius of curvature is at least 0.088, so for `w` below that its inner parallel
/// has area `A - P w + pi w^2` (Steiner), `A` and `P` the profile's area and perimeter. A corner's
/// Bezier `B` cuts `|integral of (B x B') / 2|`, less the triangle to its tip, from the block's
/// corner (exact by three-point Gauss-Legendre, the integrand of degree 5), and is `integral |B'|`
/// long (five-point Gauss-Legendre over 64 pieces, far below the volume's own accuracy).
fn cubic_cornered_block_shelled(w: f64) -> f64 {
    let (rx, ry, wd, dp, ht) = (0.2, 0.12, 40.0, 30.0, 20.0);
    let p = [(0.0, ry), (0.0, 0.4 * ry), (0.4 * rx, 0.0), (rx, 0.0)];
    let at = |s: f64| {
        let c = [(1.0 - s) * (1.0 - s) * (1.0 - s), 3.0 * s * (1.0 - s) * (1.0 - s), 3.0 * s * s * (1.0 - s), s * s * s];
        let d = [3.0 * (1.0 - s) * (1.0 - s), 6.0 * s * (1.0 - s), 3.0 * s * s];
        let b = (0..4).fold((0.0, 0.0), |a, i| (a.0 + c[i] * p[i].0, a.1 + c[i] * p[i].1));
        let db = (0..3).fold((0.0, 0.0), |a, i| (a.0 + d[i] * (p[i + 1].0 - p[i].0), a.1 + d[i] * (p[i + 1].1 - p[i].1)));
        (b, db)
    };
    let gauss = |f: &dyn Fn(f64) -> f64, nodes: &[(f64, f64)], pieces: usize| {
        (0..pieces)
            .map(|j| {
                let (a, h) = (j as f64 / pieces as f64, 0.5 / pieces as f64);
                nodes.iter().map(|&(x, wt)| wt * h * f(a + h * (1.0 + x))).sum::<f64>()
            })
            .sum::<f64>()
    };
    let three = [(-(0.6f64.sqrt()), 5.0 / 9.0), (0.0, 8.0 / 9.0), (0.6f64.sqrt(), 5.0 / 9.0)];
    let r2 = 70.0f64.sqrt();
    let (x1, x2) = ((5.0 - 2.0 * r2 / 7.0).sqrt() / 3.0, (5.0 + 2.0 * r2 / 7.0).sqrt() / 3.0);
    let (w1, w2) = ((322.0 + 13.0 * r2) / 900.0, (322.0 - 13.0 * r2) / 900.0);
    let five = [(-x2, w2), (-x1, w1), (0.0, 128.0 / 225.0), (x1, w1), (x2, w2)];
    let swept = gauss(
        &|s| {
            let ((x, y), (dx, dy)) = at(s);
            0.5 * (x * dy - y * dx)
        },
        &three,
        1,
    );
    let cut = swept.abs();
    let long = gauss(&|s| det::hypot(at(s).1.0, at(s).1.1), &five, 64);
    let area = wd * dp - 4.0 * cut;
    let perimeter = 2.0 * (wd + dp) - 4.0 * (rx + ry) + 4.0 * long;
    let inner = area - perimeter * w + std::f64::consts::PI * w * w;
    area * ht - inner * (ht - w)
}

/// A block whose cubic corner walls are each the middle span of a spline creased at the face's
/// edges (`cubic_cornered_block`) reads back through solidcore's record import as a valid solid,
/// each corner face on the piece of its spline between the creases, and shells with its top
/// open at walls of 0.02, 0.04 and 0.06 to the volumes of the same block whose continued sides
/// are straight (no crease), to 1e-9. Before, the creased surface failed the check's
/// `SmSurface` Test #4 and the shell refused the body as not a valid solid.
#[test]
fn a_block_whose_corner_splines_crease_beyond_their_faces_reads_back_valid_and_shells() {
    use solidcore_ops::{Body, CheckLevel};
    let read = |bulge: f64| {
        let s = one_solid(&p21::parse(&cubic_cornered_block(bulge)).unwrap());
        Body::from_record(&s.brep, false).unwrap()
    };
    let shell = |bulge: f64, w: f64| {
        let (b, order) = read(bulge);
        let top = b.face_at(&order, [20.0, 15.0, 20.0], 1e-6).unwrap().unwrap();
        solidcore_ops::offset::shell(&b, &order, &[top], -w).unwrap();
        assert_eq!(b.check(CheckLevel::All).unwrap().failures, 0, "bulge {bulge} wall {w}");
        b.mass_properties(1e-6).unwrap().volume
    };
    assert_eq!(read(0.3).0.check(CheckLevel::All).unwrap().failures, 0);
    for w in [0.02, 0.04, 0.06] {
        let (v, want) = (shell(0.3, w), shell(0.0, w));
        assert!((v - want).abs() <= 1e-9 * want, "wall {w}: {v} against {want}");
    }
}

/// The cubic-cornered block written as exporters write their numbers, a thousand millimetres
/// from the origin: rounded to 1e-8 mm, to 1e-7 mm and to ten significant digits, beside its
/// exact form at the origin. Rounding leaves each corner face's edges a little past the creases
/// at its first and last knots, within the edges' tolerances in 3D: each reads with its four
/// corner faces kept to the span [1, 2], valid through solidcore's record import, and shells at a
/// wall of 0.02. Its volume is the exact block's within the area of its faces times how far
/// rounding can move a face: half a coordinate's last digit, `sqrt 3 / 2` of it over three
/// coordinates, and the turn of a plane's normal, rounded the same way in its own digits, over
/// the 54 mm across the block from the plane's point.
#[test]
fn a_cubic_cornered_block_written_to_an_exporters_precision_keeps_its_corner_faces_to_their_spans() {
    use solidcore_ops::{Body, CheckLevel};
    let exact = |x: f64| format!("{x:?}");
    let area = 2.0 * (40.0 * 30.0 + 20.0 * 70.0);
    let across = det::hypot(det::hypot(40.0, 30.0), 20.0);
    let volume_of = |b: &Body| b.mass_properties(1e-6).unwrap().volume;
    let want = volume_of(&Body::from_record(&one_solid(&p21::parse(&cubic_cornered_block(0.3)).unwrap()).brep, false).unwrap().0);
    type Num = Box<dyn Fn(f64) -> String>;
    // each: where, how written, a coordinate's last digit and a normal's
    let cases: [(f64, Num, f64, f64); 4] = [
        (0.0, Box::new(exact), 0.0, 0.0),
        (1000.0, Box::new(|x| format!("{x:.8}")), 1e-8, 1e-8),
        (1000.0, Box::new(|x| format!("{x:.7}")), 1e-7, 1e-7),
        (1000.0, Box::new(|x| format!("{x:.9E}")), 1e-6, 1e-9),
    ];
    for (at, num, digit, turn) in cases {
        let s = one_solid(&p21::parse(&cubic_cornered_block_written(0.3, at, &*num)).unwrap());
        assert!(s.notes.iter().any(|n| n.starts_with("4 spline faces kept")), "{digit}: {:?}", s.notes);
        let corners: Vec<[f64; 2]> = s
            .brep
            .faces
            .iter()
            .filter_map(|f| match &f.surface {
                BSurface::Spline { u_knots, .. } => Some([u_knots[0], u_knots[u_knots.len() - 1]]),
                _ => None,
            })
            .collect();
        assert_eq!(corners, [[1.0, 2.0]; 4], "{digit}");
        let (b, order) = Body::from_record(&s.brep, false).unwrap();
        assert_eq!(b.check(CheckLevel::All).unwrap().failures, 0, "{digit}");
        let moved = 3f64.sqrt() / 2.0 * (digit + turn * across);
        let v = volume_of(&b);
        assert!((v - want).abs() <= area * moved + 1e-9 * want, "{digit}: {v} against {want}");
        let top = b.face_at(&order, [20.0 + at, 15.0 - at, 20.0 + at], 1e-6).unwrap().unwrap();
        solidcore_ops::offset::shell(&b, &order, &[top], -0.02).unwrap();
        assert_eq!(b.check(CheckLevel::All).unwrap().failures, 0, "{digit}: shelled");
    }
}

/// The cubic-cornered block whose continued sides turn the surface at each corner face's edges by
/// `theta`: not at all, or by less than `calculate_continuities` reads as a crease (iso curves'
/// tangents within half a degree, or one-sided normals within one). The body is valid and shells
/// with its top open at a wall of 0.02 to the closed-form volume ([`cubic_cornered_block_shelled`])
/// within the measure's asked relative accuracy, 1e-6, its corner faces kept to their spans, their
/// knots being of the degree's multiplicity. Before, a face beside a turn under the check's degree
/// kept the whole surface, and an offset by `d` across the turn at its edge opens a gap of
/// `2 |d| sin(theta / 2)`: Shell refused the body where that passed its tolerance, from 5.1e-4
/// degrees at this wall.
#[test]
fn a_cubic_cornered_block_turning_by_less_than_the_checks_degree_keeps_its_corner_faces_to_their_spans() {
    use solidcore_ops::{Body, CheckLevel};
    let want = cubic_cornered_block_shelled(0.02);
    let mut wrong = Vec::new();
    for theta in [0.0, 1e-6, 1e-3, 0.05, 0.38, 0.75] {
        let bulge = 3.0 * det::tan(theta * std::f64::consts::PI / 180.0);
        let s = one_solid(&p21::parse(&cubic_cornered_block(bulge)).unwrap());
        let (b, order) = Body::from_record(&s.brep, false).unwrap();
        let failures = b.check(CheckLevel::All).unwrap().failures;
        if failures != 0 {
            wrong.push(format!("{theta}: {failures} check failures"));
        }
        let top = b.face_at(&order, [20.0, 15.0, 20.0], 1e-6).unwrap().unwrap();
        match solidcore_ops::offset::shell(&b, &order, &[top], -0.02) {
            Err(e) => wrong.push(format!("{theta}: shell refused: {e}")),
            Ok(_) => {
                let failures = b.check(CheckLevel::All).unwrap().failures;
                let v = b.mass_properties(1e-6).unwrap().volume;
                if failures != 0 || (v - want).abs() > 1e-6 * want {
                    wrong.push(format!("{theta}: shelled, {failures} check failures, volume {v} against {want}"));
                }
            }
        }
        if !s.notes.iter().any(|n| n.starts_with("4 spline faces kept")) {
            wrong.push(format!("{theta}: notes {:?}", s.notes));
        }
    }
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}

/// The reader's cut points on a spline (`with_full_knots`): the kernel's creases and each inner knot
/// of the degree's multiplicity, read from the record's knots, in u and with the net transposed in
/// v. A cubic net tangent at its triple knots 1 and 2 (the cubic-cornered block's corner, its sides
/// going straight on) is cut at both; a rational quadratic circle at its double quarter knots; a
/// cubic net's single knot (where it is twice differentiable) is not added.
#[test]
fn the_readers_cut_points_are_the_knots_of_the_degrees_multiplicity_in_either_direction() {
    let (a, b, t) = ((0.0, 0.12), (0.2, 0.0), (0.0, 0.0));
    let mv = |p: (f64, f64), f: f64| (p.0 + (t.0 - p.0) * f, p.1 + (t.1 - p.1) * f);
    let mut c: Vec<(f64, f64)> = [1.0, 2.0 / 3.0, 1.0 / 3.0].iter().map(|&k| continued_side(a, t, 0.0, k)).collect();
    c.extend([a, mv(a, 0.6), mv(b, 0.6), b]);
    c.extend([1.0 / 3.0, 2.0 / 3.0, 1.0].iter().map(|&k| continued_side(b, t, 0.0, k)));
    let rows: Vec<Vec<[f64; 3]>> = c.iter().map(|p| vec![[p.0, p.1, 0.0], [p.0, p.1, 20.0]]).collect();
    let cubic = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0];
    let line = vec![0.0, 0.0, 1.0, 1.0];
    let transposed = |r: &Vec<Vec<[f64; 3]>>| (0..r[0].len()).map(|j| r.iter().map(|row| row[j]).collect()).collect::<Vec<Vec<[f64; 3]>>>();
    let cut = |s: &BSurface, domain: [[f64; 2]; 2]| {
        let mut creases = crate::kernel::spline_creases(s, domain).unwrap().unwrap();
        crate::assembly::with_full_knots(&mut creases, s);
        creases
    };
    let along = BSurface::Spline { u_knots: cubic.clone(), v_knots: line.clone(), points: rows.clone() };
    assert_eq!(cut(&along, [[0.0, 3.0], [0.0, 1.0]]), [([0.0, 3.0], vec![1.0, 2.0]), ([0.0, 1.0], vec![])]);
    let across = BSurface::Spline { u_knots: line.clone(), v_knots: cubic.clone(), points: transposed(&rows) };
    assert_eq!(cut(&across, [[0.0, 1.0], [0.0, 3.0]]), [([0.0, 1.0], vec![]), ([0.0, 3.0], vec![1.0, 2.0])]);
    // the kernel reads these knots as tangent continuous: only the multiplicity cuts them
    let kernel = crate::kernel::spline_creases(&along, [[0.0, 3.0], [0.0, 1.0]]).unwrap().unwrap();
    assert_eq!(kernel, [([0.0, 3.0], vec![]), ([0.0, 1.0], vec![])]);
    // the same net bent off by 5.7 degrees at its triple knots: the kernel reads creases there, and
    // the cut points hold each knot once
    let mut c: Vec<(f64, f64)> = [1.0, 2.0 / 3.0, 1.0 / 3.0].iter().map(|&k| continued_side(a, t, 0.3, k)).collect();
    c.extend([a, mv(a, 0.6), mv(b, 0.6), b]);
    c.extend([1.0 / 3.0, 2.0 / 3.0, 1.0].iter().map(|&k| continued_side(b, t, 0.3, k)));
    let bent = BSurface::Spline {
        u_knots: cubic.clone(),
        v_knots: line.clone(),
        points: c.iter().map(|p| vec![[p.0, p.1, 0.0], [p.0, p.1, 20.0]]).collect(),
    };
    let kernel = crate::kernel::spline_creases(&bent, [[0.0, 3.0], [0.0, 1.0]]).unwrap().unwrap();
    assert_eq!(kernel, [([0.0, 3.0], vec![1.0, 2.0]), ([0.0, 1.0], vec![])]);
    assert_eq!(cut(&bent, [[0.0, 3.0], [0.0, 1.0]]), [([0.0, 3.0], vec![1.0, 2.0]), ([0.0, 1.0], vec![])]);
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let circle = [
        (1.0, 0.0, 1.0),
        (1.0, 1.0, h),
        (0.0, 1.0, 1.0),
        (-1.0, 1.0, h),
        (-1.0, 0.0, 1.0),
        (-1.0, -1.0, h),
        (0.0, -1.0, 1.0),
        (1.0, -1.0, h),
        (1.0, 0.0, 1.0),
    ];
    let homogeneous = circle.iter().map(|&(x, y, w)| vec![[4.0 * x * w, 4.0 * y * w, 0.0, w], [4.0 * x * w, 4.0 * y * w, 5.0 * w, w]]).collect();
    let quarters =
        BSurface::RationalSpline { u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0], v_knots: line.clone(), homogeneous };
    assert_eq!(cut(&quarters, [[0.0, 4.0], [0.0, 1.0]]), [([0.0, 4.0], vec![1.0, 2.0, 3.0]), ([0.0, 1.0], vec![])]);
    let single = BSurface::Spline { u_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0, 2.0], v_knots: line, points: rows[..5].to_vec() };
    assert_eq!(cut(&single, [[0.0, 2.0], [0.0, 1.0]]), [([0.0, 2.0], vec![]), ([0.0, 1.0], vec![])]);
}

/// Sheets on one B-spline surface entity, cubic in u over `ctrl.len() / 3` spans of unit length
/// (every inner knot of multiplicity 3) and straight in v from z = 0 to 2. Each `spans` entry is
/// one face from the first span to the last of its list, bounded by the spans' own curves and
/// the lines between them; a list back at its first span's start is the whole closed tube, its
/// line used twice. Faces share the lines they meet at.
fn sheets_on_one_spline(ctrl: &[[f64; 2]], closed: bool, spans: &[&[usize]]) -> p21::Exchange {
    let mut w = W::default();
    let n = ctrl.len() / 3;
    let rows: Vec<String> = ctrl.iter().map(|p| format!("({})", list(&[w.pt([p[0], p[1], 0.0]), w.pt([p[0], p[1], 2.0])]))).collect();
    let mults: Vec<&str> = (0..=n).map(|i| if i == 0 || i == n { "4" } else { "3" }).collect();
    let knots: Vec<String> = (0..=n).map(|i| real(i as f64)).collect();
    let surface = w.add(format!(
        "B_SPLINE_SURFACE_WITH_KNOTS('',3,1,({}),.UNSPECIFIED.,{},.F.,.F.,({}),(2,2),({}),(0.,1.),.UNSPECIFIED.)",
        rows.join(","),
        b(closed),
        mults.join(","),
        knots.join(",")
    ));
    let joints = if closed { n } else { n + 1 };
    let ends: Vec<[(u64, V); 2]> = (0..joints).map(|i| [0.0, 2.0].map(|z| [ctrl[3 * i][0], ctrl[3 * i][1], z]).map(|p| (w.vertex(p), p))).collect();
    let lines: Vec<u64> = ends.iter().map(|&[lo, hi]| w.line_edge(lo, hi, true, 1.0)).collect();
    let mut faces = Vec::new();
    for face in spans {
        let mut sides = [Vec::new(), Vec::new()];
        for &s in *face {
            for (k, side) in sides.iter_mut().enumerate() {
                let z = 2.0 * k as f64;
                let pts: Vec<u64> = ctrl[3 * s..=3 * s + 3].iter().map(|p| w.pt([p[0], p[1], z])).collect();
                let c = w.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.)", list(&pts)));
                side.push(w.add(format!("EDGE_CURVE('',#{},#{},#{c},.T.)", ends[s][k].0, ends[(s + 1) % joints][k].0)));
            }
        }
        let [bottom, top] = sides;
        let (from, to) = (face[0], (face[face.len() - 1] + 1) % joints);
        let mut oes: Vec<u64> = bottom.iter().map(|&e| w.oe(e, true)).collect();
        oes.push(w.oe(lines[to], true));
        oes.extend(top.iter().rev().map(|&e| w.oe(e, false)));
        oes.push(w.oe(lines[from], false));
        let bound = w.bound(&oes, true, true);
        faces.push(w.face(&[bound], surface, true));
    }
    let shell = w.add(format!("OPEN_SHELL('',({}))", list(&faces)));
    let model = w.add(format!("SHELL_BASED_SURFACE_MODEL('',(#{shell}))"));
    w.file(&[model])
}

/// The first and last u knot of each face's spline.
fn u_ranges(s: &Solid) -> Vec<[f64; 2]> {
    s.brep
        .faces
        .iter()
        .map(|f| {
            let BSurface::Spline { u_knots, .. } = &f.surface else { panic!("{:?}", f.surface) };
            [u_knots[0], u_knots[u_knots.len() - 1]]
        })
        .collect()
}

/// The face on the middle span of a creased spline (`ctrl`), given the whole spline (`weight` on
/// its points inside each span, 1 a polynomial net), every edge's tolerance 1e-3, and the use on
/// its line at u = 1 moved back by `back` to start before the crease, its edge's tolerance
/// `tolerance`: the number of faces kept to a piece, the record, the moved use's edge and its
/// pcurve before the move.
fn moved_back(ctrl: &[[f64; 2]], weight: f64, back: f64, tolerance: f64) -> (usize, Brep, usize, Curve2) {
    let whole = one_solid(&sheets_on_one_spline(ctrl, false, &[&[0, 1, 2]])).brep.faces[0].surface.clone();
    let whole = weighted(&whole, weight);
    let mut b = one_solid(&sheets_on_one_spline(ctrl, false, &[&[1]])).brep;
    b.faces[0].surface = whole;
    b.faces[0].domain = [[0.0, 3.0], [0.0, 1.0]];
    b.edges.iter_mut().for_each(|e| e.tolerance = 1e-3);
    let Loop::Edges { edges } = &mut b.faces[0].loops[0] else { panic!("vertex loop") };
    let u = edges.iter_mut().find(|u| matches!(&*u.pcurve, Curve2::Spline { points, .. } if points.iter().all(|p| p[0] == 1.0))).unwrap();
    let Curve2::Spline { points, .. } = &mut *u.pcurve else { panic!("{:?}", u.pcurve) };
    points.iter_mut().for_each(|p| p[0] = 1.0 - back);
    let (edge, before) = (u.edge as usize, (*u.pcurve).clone());
    b.edges[edge].tolerance = tolerance;
    let kept = crate::assembly::keep_smooth_pieces(&mut b, 0.0).unwrap();
    (kept, b, edge, before)
}

/// Spline `s` with `weight` on its points inside each span (not on its knots' rows, every third
/// from the first, through which the surface passes), as a rational spline; `s` itself at 1.
fn weighted(s: &BSurface, weight: f64) -> BSurface {
    let BSurface::Spline { u_knots, v_knots, points } = s else { panic!("{s:?}") };
    if weight == 1.0 {
        return s.clone();
    }
    let homogeneous = points
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let w = if i % 3 == 0 { 1.0 } else { weight };
            row.iter().map(|p| [p[0] * w, p[1] * w, p[2] * w, w]).collect()
        })
        .collect();
    BSurface::RationalSpline { u_knots: u_knots.clone(), v_knots: v_knots.clone(), homogeneous }
}

/// The bound the reader takes on the move of pcurve `before` (on the whole spline `whole`) onto
/// u = 1 ([`crate::assembly::move_bound`]).
fn move_onto_one(whole: &BSurface, before: &Curve2) -> f64 {
    let Curve2::Spline { points, .. } = before else { panic!("{before:?}") };
    let x = points[0][0];
    let eval = SurfaceEval::new(whole).unwrap();
    crate::assembly::move_bound(&eval, [[x, x], [0.0, 1.0]], [[1.0, 1.0], [0.0, 1.0]], [1.0 - x, 0.0]).unwrap()
}

/// The face on the middle span of a creased spline, given the whole spline and the use on its
/// line at u = 1 moved back to start `over` times its edge's tolerance (1e-6) before the crease
/// in 3D by the surface's speed along u there, every other edge's tolerance loose (1e-3): within
/// it (0.75), the face is kept to the span [1, 2], the use's points put on u = 1 and its edge's
/// tolerance raised so that the kernel's zone of it (half of it) grows by exactly the bound on
/// that move, which holds the move of its curve on the surface; at twice it, the
/// crease is the face's own: the face keeps the whole spline and the edge its tolerance, the
/// other edges' looser tolerances notwithstanding, and the check fails the surface's tangent
/// continuity as before. The same on the spline with weights 1.5 inside its spans: the kernel's
/// bound holds with weights.
#[test]
fn a_spline_face_is_kept_to_its_piece_only_where_each_edge_past_the_crease_is_within_its_own_tolerance() {
    use solidcore::curve::from_parameters::zone_tolerance;
    let ctrl = [[-3.0, 0.5], [-2.0, 0.0], [-1.0, 0.5], [0.0, 0.0], [1.0, 0.4], [2.0, 0.4], [3.0, 0.0], [4.0, 0.5], [5.0, 0.0], [6.0, 0.5]];
    let tolerance = 1e-6;
    for weight in [1.0, 1.5] {
        let whole = weighted(&one_solid(&sheets_on_one_spline(&ctrl, false, &[&[0, 1, 2]])).brep.faces[0].surface, weight);
        let eval = SurfaceEval::new(&whole).unwrap();
        // the speed along u just before the crease
        let speed = eval.piece_shift_bound(0, [1.0 - 1e-3, 1.0], [0.0, 1.0], 1.0).unwrap();
        for (over, cut) in [(0.75, true), (2.0, false)] {
            let back = over * tolerance / speed;
            let (kept, b, edge, before) = moved_back(&ctrl, weight, back, tolerance);
            assert_eq!(kept, usize::from(cut), "{weight} {over}");
            let (u_knots, raised) = match &b.faces[0].surface {
                BSurface::Spline { u_knots, .. } | BSurface::RationalSpline { u_knots, .. } => (u_knots, b.edges[edge].tolerance),
                other => panic!("{other:?}"),
            };
            if !cut {
                assert_eq!([u_knots[0], u_knots[u_knots.len() - 1]], [0.0, 3.0]);
                assert_eq!(raised, tolerance);
                if weight == 1.0 {
                    let report = solidcore_ops::Body::from_record(&b, false).unwrap().0.check(solidcore_ops::CheckLevel::All).unwrap();
                    assert!(report.text.contains("SmSurface::Test #4"), "{}", report.text);
                }
                continue;
            }
            assert_eq!([u_knots[0], u_knots[u_knots.len() - 1]], [1.0, 2.0]);
            let Loop::Edges { edges } = &b.faces[0].loops[0] else { panic!("vertex loop") };
            for u in edges {
                let Curve2::Spline { points, .. } = &*u.pcurve else { panic!("{:?}", u.pcurve) };
                assert!(points.iter().all(|p| (1.0..=2.0).contains(&p[0])), "{points:?}");
            }
            let move_bound = move_onto_one(&whole, &before);
            assert!(move_bound <= tolerance, "{move_bound}");
            assert_eq!(zone_tolerance(raised), zone_tolerance(tolerance) + move_bound);
            let [t0, t1] = before.interval().unwrap();
            for i in 0..=16 {
                let [x, y] = solidcore_ops::pcurve::eval(&before, t0 + (t1 - t0) * f64::from(i) / 16.0).unwrap();
                let moved = eval.point([x, y]).unwrap().dist(eval.point([1.0, y]).unwrap());
                assert!(moved <= move_bound, "{moved} past {move_bound}");
            }
            if weight == 1.0 {
                solidcore_ops::record_check::agreement(&b).unwrap();
            }
        }
    }
}

/// The face on the middle span of a creased spline, its use on the line at u = 1 moved back
/// before the crease by a move well within its edge's tolerance, that tolerance just under the
/// most a record's edge may have: where the raise its move needs keeps the tolerance at
/// [`MAX_TOLERANCE`](crate::assembly::MAX_TOLERANCE), the face is kept to its span; where it would
/// pass it, the face keeps the whole spline and the edge its tolerance.
#[test]
fn a_spline_face_keeps_its_whole_spline_where_the_raise_would_pass_the_largest_tolerance() {
    use crate::assembly::MAX_TOLERANCE;
    use solidcore::curve::from_parameters::zone_tolerance;
    let ctrl = [[-3.0, 0.5], [-2.0, 0.0], [-1.0, 0.5], [0.0, 0.0], [1.0, 0.4], [2.0, 0.4], [3.0, 0.0], [4.0, 0.5], [5.0, 0.0], [6.0, 0.5]];
    let whole = one_solid(&sheets_on_one_spline(&ctrl, false, &[&[0, 1, 2]])).brep.faces[0].surface.clone();
    let back = 1e-3;
    let line = Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[1.0 - back, 0.0], [1.0 - back, 1.0]] };
    let raise = move_onto_one(&whole, &line) / zone_tolerance(1.0);
    let at = MAX_TOLERANCE - raise;
    assert!(at + raise <= MAX_TOLERANCE && raise < 0.1, "{raise}");
    for (tolerance, cut) in [(at, true), (at + 1e-9, false)] {
        let (kept, b, edge, _) = moved_back(&ctrl, 1.0, back, tolerance);
        assert_eq!(kept, usize::from(cut), "{tolerance}");
        let BSurface::Spline { u_knots, .. } = &b.faces[0].surface else { panic!("{:?}", b.faces[0].surface) };
        let raised = b.edges[edge].tolerance;
        if cut {
            assert_eq!([u_knots[0], u_knots[u_knots.len() - 1]], [1.0, 2.0]);
            assert_eq!(raised, tolerance + raise);
            assert!(raised <= MAX_TOLERANCE);
        } else {
            assert_eq!([u_knots[0], u_knots[u_knots.len() - 1]], [0.0, 3.0]);
            assert_eq!(raised, tolerance);
        }
    }
}

/// The face on the middle span of a creased spline, its surface replaced by one of degree 1 in u
/// through the rows of the spline's knots (u = 0, 1, 2, 3, every one a crease) with a second knot
/// before the crease at u = 1, at `1 - gap`, its row 0.1 off the face's line. At `gap = 5e-9`,
/// within the extraction's `PATCH_SNAP_TOL` of 1, the kernel's knot fix-up has spread the two
/// knots more than `PATCH_SNAP_TOL` apart, about their middle, so the crease the face meets is
/// the kernel's knot just past 1: the face is kept to the piece from it, which starts on the
/// face's line to within the bound on its pcurves' move onto it (the zone its edge's tolerance
/// gains), not 0.1 off it as a piece cut from the other knot and scaled back would. At
/// `gap = 0.5` it is kept to the span [1, 2], which starts on that line.
#[test]
fn a_spline_face_whose_crease_has_a_second_knot_beside_it_is_cut_on_the_kernels_knot() {
    use solidcore::curve::from_parameters::zone_tolerance;
    let ctrl = [[-3.0, 0.5], [-2.0, 0.0], [-1.0, 0.5], [0.0, 0.0], [1.0, 0.4], [2.0, 0.4], [3.0, 0.0], [4.0, 0.5], [5.0, 0.0], [6.0, 0.5]];
    let whole = one_solid(&sheets_on_one_spline(&ctrl, false, &[&[0, 1, 2]])).brep.faces[0].surface.clone();
    let BSurface::Spline { v_knots, points, .. } = &whole else { panic!("{whole:?}") };
    // the face's line at u = 1
    let line = SurfaceEval::new(&whole).unwrap().point([1.0, 0.0]).unwrap();
    for gap in [5e-9, 0.5] {
        let off: Vec<[f64; 3]> = points[3].iter().map(|p| [p[0], p[1] - 0.1, p[2]]).collect();
        let rows = vec![points[0].clone(), off, points[3].clone(), points[6].clone(), points[9].clone()];
        let u_knots = vec![0.0, 0.0, 1.0 - gap, 1.0, 2.0, 3.0, 3.0];
        let surface = BSurface::Spline { u_knots, v_knots: v_knots.clone(), points: rows };
        let creases = crate::kernel::spline_creases(&surface, [[0.0, 3.0], [0.0, 1.0]]).unwrap().unwrap();
        let [below, at, _] = creases[0].1[..] else { panic!("{creases:?}") };
        let mut b = one_solid(&sheets_on_one_spline(&ctrl, false, &[&[1]])).brep;
        b.faces[0].surface = surface;
        b.faces[0].domain = [[0.0, 3.0], [0.0, 1.0]];
        let before: Vec<f64> = b.edges.iter().map(|e| e.tolerance).collect();
        assert_eq!(crate::assembly::keep_smooth_pieces(&mut b, 0.0).unwrap(), 1, "{gap}");
        let BSurface::Spline { u_knots, .. } = &b.faces[0].surface else { panic!("{:?}", b.faces[0].surface) };
        assert_eq!([u_knots[0], u_knots[u_knots.len() - 1]], [at, 2.0], "{gap}");
        let start = SurfaceEval::new(&b.faces[0].surface).unwrap().point([at, 0.0]).unwrap();
        let gained = b.edges.iter().zip(&before).map(|(e, t)| zone_tolerance(e.tolerance) - zone_tolerance(*t)).fold(0.0, f64::max);
        if gap < 1e-3 {
            assert!(at - below > 1e-8 && below < 1.0 && at > 1.0, "{below} {at}");
            assert!(start.dist(line) <= gained && gained < 1e-6, "{}: {gained}", start.dist(line));
        } else {
            assert_eq!(at, 1.0);
            assert_eq!(gained, 0.0);
            assert!(start.dist(line) <= 1e-12, "{start:?}");
        }
    }
}

/// A rational pcurve with a weight that is not positive and finite need not lie in its control
/// points' box, so it gives a face no box (and its spline is kept whole).
#[test]
fn a_rational_pcurve_without_positive_weights_gives_no_box() {
    let pc = |w: f64| Curve2::RationalSpline {
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        homogeneous: vec![[1.0, 0.0, 1.0], [1.5 * w, 0.5 * w, w], [2.0, 1.0, 1.0]],
    };
    assert_eq!(crate::assembly::pcurve_hull(&[vec![pc(0.5)]]), Some([[1.0, 2.0], [0.0, 1.0]]));
    for w in [0.0, -0.5, f64::INFINITY, f64::NAN] {
        assert_eq!(crate::assembly::pcurve_hull(&[vec![pc(w)]]), None, "weight {w}");
    }
}

/// Cancelling a read stops it in the reader's look at a spline's creases and in its cut of the
/// spline, as an error, not as a spline kept whole.
#[test]
fn cancelling_step_import_stops_the_spline_crease_cut() {
    use solidcore_ops::cancel::{CancelToken, within};
    let ctrl = [[-3.0, 0.5], [-2.0, 0.0], [-1.0, 0.5], [0.0, 0.0], [1.0, 0.4], [2.0, 0.4], [3.0, 0.0], [4.0, 0.5], [5.0, 0.0], [6.0, 0.5]];
    let whole = one_solid(&sheets_on_one_spline(&ctrl, false, &[&[0, 1, 2]])).brep.faces[0].surface.clone();
    let domain = [[0.0, 3.0], [0.0, 1.0]];
    let creases = crate::kernel::spline_creases(&whole, domain).unwrap().unwrap();
    assert_eq!(creases[0].1, [1.0, 2.0]);
    let token = CancelToken::new();
    token.cancel();
    let error = within(&token, || crate::kernel::spline_creases(&whole, domain)).unwrap_err();
    assert!(error.contains("cancelled"), "{error}");
    let error = within(&token, || crate::kernel::spline_piece(&whole, domain, [[1.0, 2.0], [0.0, 1.0]])).unwrap_err();
    assert!(error.contains("cancelled"), "{error}");
}

/// Faces of one file on one creased spline entity each keep their own piece of it: two faces on
/// neighbouring spans, the crease between them at the edge they share, get a span each; a face
/// over every span, the creases inside it, keeps the whole surface.
#[test]
fn faces_sharing_one_creased_spline_each_keep_their_own_piece() {
    let ctrl = [[-3.0, 0.5], [-2.0, 0.0], [-1.0, 0.5], [0.0, 0.0], [1.0, 0.4], [2.0, 0.4], [3.0, 0.0], [4.0, 0.5], [5.0, 0.0], [6.0, 0.5]];
    let s = one_solid(&sheets_on_one_spline(&ctrl, false, &[&[1], &[0]]));
    let mut ranges = u_ranges(&s);
    ranges.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(ranges, [[0.0, 1.0], [1.0, 2.0]]);
    let (body, _) = solidcore_ops::Body::from_record(&s.brep, false).unwrap();
    assert_eq!(body.check(solidcore_ops::CheckLevel::All).unwrap().failures, 0);
    let s = one_solid(&sheets_on_one_spline(&ctrl, false, &[&[0, 1, 2]]));
    assert_eq!(u_ranges(&s), [[0.0, 3.0]]);
}

/// A closed spline tube of four spans, creased between them but smooth across its seam: a face
/// on one span keeps that span, a face round the whole tube keeps the closed surface, and a face
/// across the seam, divided there, keeps a span on either side of it, and its body is valid.
#[test]
fn a_face_on_a_closed_creased_spline_keeps_what_it_needs_of_it() {
    let ctrl = [
        [10.0, 0.0],
        [10.0, 5.5],
        [5.5, 10.0],
        [0.0, 10.0],
        [-5.5, 9.0],
        [-10.0, 5.5],
        [-10.0, 0.0],
        [-9.0, -5.5],
        [-5.5, -10.0],
        [0.0, -10.0],
        [5.5, -9.0],
        [10.0, -5.5],
        [10.0, 0.0],
    ];
    let one = one_solid(&sheets_on_one_spline(&ctrl, true, &[&[1]]));
    assert_eq!(u_ranges(&one), [[1.0, 2.0]]);
    let whole = one_solid(&sheets_on_one_spline(&ctrl, true, &[&[0, 1, 2, 3]]));
    assert_eq!(u_ranges(&whole), [[0.0, 4.0]]);
    let across = one_solid(&sheets_on_one_spline(&ctrl, true, &[&[3, 0]]));
    let mut ranges = u_ranges(&across);
    ranges.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(ranges, [[0.0, 1.0], [3.0, 4.0]]);
    let (body, _) = solidcore_ops::Body::from_record(&across.brep, false).unwrap();
    assert_eq!(body.check(solidcore_ops::CheckLevel::All).unwrap().failures, 0);
}

/// A record made before the reader cut the surface (an import kept as records in a design)
/// holds the whole creased spline, its box the padded one that reader wrote: read back, the
/// body is valid all the same.
#[test]
fn a_record_kept_with_the_whole_creased_spline_reads_back_valid() {
    let ctrl = [[-3.0, 0.5], [-2.0, 0.0], [-1.0, 0.5], [0.0, 0.0], [1.0, 0.4], [2.0, 0.4], [3.0, 0.0], [4.0, 0.5], [5.0, 0.0], [6.0, 0.5]];
    let whole = one_solid(&sheets_on_one_spline(&ctrl, false, &[&[0, 1, 2]])).brep.faces[0].surface.clone();
    let mut kept = one_solid(&sheets_on_one_spline(&ctrl, false, &[&[1]])).brep;
    kept.faces[0].surface = whole;
    kept.faces[0].domain = [[1.0 - 2e-6, 2.0 + 2e-6], [0.0, 1.0]];
    solidcore_ops::record_check::validate(&kept).unwrap();
    let (body, _) = solidcore_ops::Body::from_record(&kept, false).unwrap();
    assert_eq!(body.check(solidcore_ops::CheckLevel::All).unwrap().failures, 0);
}

/// A closed quadratic rational profile retained by the revolution form must retain its knot
/// domain too, even when a boundary projection unwraps it one period below that domain.
#[test]
fn a_revolution_form_keeps_its_spline_profiles_knot_domain() {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let profile = BCurve::RationalSpline {
        knots: vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.],
        homogeneous: vec![
            [4., 0., 0., 1.],
            [4. * w, 0., w, w],
            [3., 0., 1., 1.],
            [2. * w, 0., w, w],
            [2., 0., 0., 1.],
            [2. * w, 0., -w, w],
            [3., 0., -1., 1.],
            [4. * w, 0., -w, w],
            [4., 0., 0., 1.],
        ],
    };
    for forward in [false, true] {
        let surface = BSurface::PlacedRevolution {
            profile: Box::new(profile.clone()),
            origin: [0.; 3],
            axis: [0., 0., 1.],
            matrix: [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]],
            forward,
        };
        let extent = if forward { [[-4., 0.], [0., PI]] } else { [[0., PI], [-4., 0.]] };
        let (form, domain) = crate::kernel::form::surface_within(&surface, extent, 1e-6).unwrap();
        let natural = solidcore_ops::label::surface_natural(&form);
        let axis = usize::from(!forward);
        assert_eq!(domain[axis], [0., 4.]);
        assert_eq!(natural[axis], Natural::Range(0., 4.));
    }
}

/// Four patches of a torus, all using one closed quadratic rational surface. Each boundary
/// has four cubic rational edges; reversing one face and its bound preserves the solid.
#[test]
fn closed_rational_spline_faces_with_cubic_boundaries_close() {
    let mut w = W::default();
    let q = std::f64::consts::FRAC_1_SQRT_2;
    let circle = [(1., 0., 1.), (1., 1., q), (0., 1., 1.), (-1., 1., q), (-1., 0., 1.), (-1., -1., q), (0., -1., 1.), (1., -1., q), (1., 0., 1.)];
    let mut rows = Vec::new();
    let mut weights = Vec::new();
    for (x, y, a) in circle {
        let mut row = Vec::new();
        let mut ws = Vec::new();
        for (c, z, b) in circle {
            row.push(w.pt([(3. + c) * x, (3. + c) * y, z]));
            ws.push(real(a * b));
        }
        rows.push(format!("({})", list(&row)));
        weights.push(format!("({})", ws.join(",")));
    }
    let surface = w.add(format!("(BOUNDED_SURFACE()B_SPLINE_SURFACE(2,2,({}),.UNSPECIFIED.,.T.,.T.,.F.)B_SPLINE_SURFACE_WITH_KNOTS((3,2,2,2,3),(3,2,2,2,3),(0.,1.,2.,3.,4.),(0.,1.,2.,3.,4.),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({}))REPRESENTATION_ITEM('')SURFACE())", rows.join(","), weights.join(",")));
    let mut vertices = [[0; 2]; 2];
    for (i, row) in vertices.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = w.vertex([if i == 0 { 1. } else { -1. } * if j == 0 { 4. } else { 2. }, 0., 0.]);
        }
    }
    let mut ue = [[0; 2]; 2];
    let mut ve = [[0; 2]; 2];
    for direction in 0..2 {
        for fixed in 0..2 {
            for half in 0..2 {
                // Elevate each rational quadratic quarter in homogeneous coordinates:
                // Q0=P0, Q1=(P0+2P1)/3, Q2=(2P1+P2)/3, Q3=P2.
                let mut hs = Vec::new();
                for quarter in 0..2 {
                    let at = 4 * half + 2 * quarter;
                    let mut h = Vec::new();
                    for &(c, s, weight) in &circle[at..=at + 2] {
                        let p = if direction == 0 {
                            let r = if fixed == 0 { 4. } else { 2. };
                            [r * c, r * s, 0.]
                        } else {
                            let sign = if fixed == 0 { 1. } else { -1. };
                            [sign * (3. + c), 0., s]
                        };
                        h.push([p[0] * weight, p[1] * weight, p[2] * weight, weight]);
                    }
                    if quarter == 0 {
                        hs.push(h[0]);
                    }
                    hs.push(std::array::from_fn(|k| (h[0][k] + 2. * h[1][k]) / 3.));
                    hs.push(std::array::from_fn(|k| (2. * h[1][k] + h[2][k]) / 3.));
                    hs.push(h[2]);
                }
                let pts: Vec<_> = hs.iter().map(|h| w.pt([h[0] / h[3], h[1] / h[3], h[2] / h[3]])).collect();
                let ws: Vec<_> = hs.iter().map(|h| real(h[3])).collect();
                let curve = w.add(format!("(BOUNDED_CURVE()B_SPLINE_CURVE(3,({}),.UNSPECIFIED.,.F.,.F.)B_SPLINE_CURVE_WITH_KNOTS((4,3,4),(0.,1.,2.),.UNSPECIFIED.)CURVE()GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_CURVE(({}))REPRESENTATION_ITEM(''))", list(&pts), ws.join(",")));
                let (a, b) = if direction == 0 {
                    (vertices[half][fixed], vertices[1 - half][fixed])
                } else {
                    (vertices[fixed][half], vertices[fixed][1 - half])
                };
                let edge = w.add(format!("EDGE_CURVE('',#{a},#{b},#{curve},.T.)"));
                if direction == 0 {
                    ue[half][fixed] = edge;
                } else {
                    ve[fixed][half] = edge;
                }
            }
        }
    }
    let mut faces = Vec::new();
    for i in 0..2 {
        for j in 0..2 {
            let es = [w.oe(ue[i][j], true), w.oe(ve[1 - i][j], true), w.oe(ue[i][1 - j], false), w.oe(ve[i][j], false)];
            let same = i != 0 || j != 0;
            let bound = w.bound(&es, true, same);
            faces.push(w.face(&[bound], surface, same));
        }
    }
    let shell = closed_shell(&mut w, &faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
    let imported = one_solid(&w.file(&[solid]));
    assert!(!imported.sheet, "{:?}", imported.notes);
    assert_eq!(imported.brep.faces.len(), 4);
}

/// A small cylinder written to STEP and read back passes the kernel's check wherever it stands
/// (#35560): at the origin upright and tilted, and moved 1,000, 5,000 and 10,000 from it along
/// axes given by small integers. Read back far out, its cylinder's polar circle is rebuilt from
/// points about 1e4 out, whose rounding over the radius 0.1 turns each quarter's span up to
/// 1.2e-9 degrees; the converter did not flag such a span exact, so the reader kept the circle's
/// drifted knots instead of the form's quarters, past `SmSurfOfRevolution` Test #7's tolerance.
#[test]
fn a_small_cylinder_far_from_the_origin_reads_back_from_step_valid() {
    use solidcore_ops::check::CheckLevel;
    let (r, h) = (0.1, 0.1);
    let unit = |v: [f64; 3]| {
        let n = det::hypot(det::hypot(v[0], v[1]), v[2]);
        [v[0] / n, v[1] / n, v[2] / n]
    };
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let dirs = [
        [1.0, 2.0, 2.0],
        [2.0, -3.0, 6.0],
        [-4.0, 1.0, 8.0],
        [3.0, 4.0, -12.0],
        [6.0, -2.0, -3.0],
        [-2.0, -6.0, 9.0],
        [7.0, 4.0, -4.0],
        [1.0, -8.0, 4.0],
        [-9.0, 2.0, 6.0],
        [8.0, 1.0, 4.0],
    ];
    let mut placements = vec![([0.0; 3], [0.0, 0.0, 1.0]), ([0.0; 3], unit(dirs[0]))];
    for d in [1000.0, 5000.0, 10000.0] {
        for (i, &axis) in dirs.iter().enumerate() {
            let o = unit(dirs[(i + 3) % dirs.len()]);
            placements.push(([o[0] * d, o[1] * d, o[2] * d], unit(axis)));
        }
    }
    let mut failed = Vec::new();
    for (origin, z) in placements {
        let x = unit(cross(z, if z[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }));
        let y = cross(z, x);
        let c = solidcore_ops::make_cylinder([0.0; 3], r, h).unwrap();
        c.transform(&[[x[0], x[1], x[2], 0.0], [y[0], y[1], y[2], 0.0], [z[0], z[1], z[2], 0.0], [origin[0], origin[1], origin[2], 1.0]]).unwrap();
        let (record, _) = c.to_record().unwrap();
        let body = crate::write::product::ExportBody {
            name: "pin".into(),
            record: &record,
            color: None,
            faces: Vec::new(),
            layer: String::new(),
            material: None,
        };
        let text = crate::write::product::bodies(vec![body], &crate::write::product::Header::default()).unwrap();
        let s = one_solid(&p21::parse(&text).unwrap());
        let (back, _) = solidcore_ops::Body::from_record(&s.brep, false).unwrap();
        let check = back.check(CheckLevel::All).unwrap();
        if check.failures != 0 {
            failed.push(format!("{origin:?} {z:?}: {}", check.text));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A solid read from `w`'s closed shell of `faces`: the body, its faces and volume.
fn read_shell(mut w: W, faces: &[u64]) -> (solidcore_ops::body::Body, usize, f64) {
    let shell = closed_shell(&mut w, faces);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('Part',#{shell})"));
    let s = one_solid(&w.file(&[solid]));
    assert!(!s.sheet, "{:?}", s.notes);
    let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
    let volume = body.mass_properties(1e-6).unwrap().volume;
    (body, s.brep.faces.len(), volume)
}

/// #37222: a face's inner bound that walks lines branching from a point (a Y, a cross, a branch
/// off a branch) out and back encloses nothing: the block is the plain 20 x 20 x 10 block.
#[test]
fn a_branched_slit_in_a_face_takes_nothing_from_it() {
    let at = [[5.0, 5.0, 10.0], [8.0, 5.0, 10.0], [10.0, 7.0, 10.0], [10.0, 3.0, 10.0], [8.0, 9.0, 10.0], [12.0, 9.0, 10.0]];
    // each branch by its two ends, then the walk: a branch by its place, out or back
    let y = (vec![(0, 1), (1, 2), (1, 3)], vec![(0, true), (1, true), (1, false), (2, true), (2, false), (0, false)]);
    let cross =
        (vec![(0, 1), (1, 2), (1, 3), (1, 4)], vec![(1, true), (1, false), (0, false), (0, true), (2, true), (2, false), (3, true), (3, false)]);
    let twice =
        (vec![(0, 1), (1, 2), (1, 3), (2, 5)], vec![(0, true), (2, true), (2, false), (1, true), (3, true), (3, false), (1, false), (0, false)]);
    for (label, (branches, walk)) in [("Y", y), ("cross", cross), ("branch off a branch", twice)] {
        let mut w = W::default();
        let faces = box_faces(&mut w, [0.0; 3], [20.0, 20.0, 10.0], BoxStyle::default(), &mut |w, side| {
            if side < 0.0 {
                return Vec::new();
            }
            let vs: Vec<(u64, V)> = at.iter().map(|&p| (w.vertex(p), p)).collect();
            let edges: Vec<u64> = branches.iter().map(|&(a, b): &(usize, usize)| w.line_edge(vs[a], vs[b], true, 1.0)).collect();
            let oes: Vec<u64> = walk.iter().map(|&(e, out): &(usize, bool)| w.oe(edges[e], out)).collect();
            vec![w.bound(&oes, false, true)]
        });
        let (body, faces, volume) = read_shell(w, &faces);
        assert_eq!(faces, 6, "{label}");
        let report = body.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{label}: {report}");
        assert!((volume - 4000.0).abs() < 1e-6, "{label}: {volume}");
    }
}

/// #37222: a cavity of triangular section (4 wide, 6 deep, 10 long: 120 mm³) whose upper edge
/// lies in the block's top face, that line written as one, two or three pieces, each with an edge
/// for either side of the cavity. The top face's inner bound walks out on one side's edges and
/// back on the other's. With that bound left out no edge joins the cavity to the block, so the
/// shell the file wrote is two; the import splits it after this read, whichever way it is written.
#[test]
fn a_cavity_touching_a_face_along_a_line_in_pieces_keeps_the_face() {
    for cuts in [vec![], vec![9.0], vec![7.0, 12.0]] {
        let mut w = W::default();
        let line: Vec<(u64, V)> = [5.0].iter().chain(&cuts).chain(&[15.0]).map(|&x| [x, 10.0, 10.0]).map(|p| (w.vertex(p), p)).collect();
        // The cavity's two sides' own edges on the line.
        let mut twins = [Vec::new(), Vec::new()];
        for side in &mut twins {
            for ends in line.windows(2) {
                side.push(w.line_edge(ends[0], ends[1], true, 1.0));
            }
        }
        let [x, y] = twins;
        let mut faces = box_faces(&mut w, [0.0; 3], [20.0, 20.0, 10.0], BoxStyle::default(), &mut |w, side| {
            if side < 0.0 {
                return Vec::new();
            }
            let out: Vec<u64> = y.iter().map(|&e| w.oe(e, true)).collect();
            let back: Vec<u64> = x.iter().rev().map(|&e| w.oe(e, false)).collect();
            vec![w.bound(&[out, back].concat(), false, true)]
        });
        let low: Vec<(u64, V)> = [[5.0, 8.0, 4.0], [15.0, 8.0, 4.0], [5.0, 12.0, 4.0], [15.0, 12.0, 4.0]].map(|p| (w.vertex(p), p)).to_vec();
        let (start, end) = (line[0], line[line.len() - 1]);
        let [a, b, c, d] = [(low[0], low[1]), (low[2], low[3]), (low[0], low[2]), (low[1], low[3])].map(|(p, q)| w.line_edge(p, q, true, 1.0));
        let [a0, a1, b0, b1] = [(start, low[0]), (end, low[1]), (start, low[2]), (end, low[3])].map(|(p, q)| w.line_edge(p, q, true, 1.0));
        let along = |es: &[u64]| es.iter().map(|&e| (e, true)).collect::<Vec<_>>();
        let against = |es: &[u64]| es.iter().rev().map(|&e| (e, false)).collect::<Vec<_>>();
        // Each face's normal points out of the part, into the cavity.
        for (ring, origin, normal, x_axis) in [
            ([along(&x), vec![(a1, true), (a, false), (a0, false)]].concat(), low[0].1, [0.0, 6.0, -2.0], [1.0, 0.0, 0.0]),
            ([against(&y), vec![(b0, true), (b, true), (b1, false)]].concat(), low[2].1, [0.0, -6.0, -2.0], [1.0, 0.0, 0.0]),
            (vec![(a, true), (d, true), (b, false), (c, false)], low[0].1, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            (vec![(a0, true), (c, true), (b0, false)], low[0].1, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            (vec![(b1, true), (d, false), (a1, false)], low[1].1, [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ] {
            let oes: Vec<u64> = ring.iter().map(|&(e, forward)| w.oe(e, forward)).collect();
            let (bound, plane) = (w.bound(&oes, true, true), w.plane(origin, normal, x_axis));
            faces.push(w.face(&[bound], plane, true));
        }
        let (_, count, volume) = read_shell(w, &faces);
        assert_eq!(count, 11, "cuts {cuts:?}");
        assert!((volume - 3880.0).abs() < 1e-6, "cuts {cuts:?}: {volume}");
    }
}

/// #35994: a cylinder of radius 15 and height 40 with a hole of radius 4 right across it, as
/// Open CASCADE writes it: both rims of the hole are splines on both cylinders, whose pcurves
/// the kernel makes ([`KernelTrims`]). Its sheets were healed first and their trims proved, which
/// took most of the read, and the rims came in with 150 times the gap they have. The work is the
/// kernel's own count of its checks for a stop, the same on every machine. The volume is the
/// cylinder's less the two cylinders' common part, ∫ 4 √(r² − y²) √(R² − y²) dy across the hole.
#[test]
fn a_cross_hole_s_spline_rims_are_read_without_healing_its_faces() {
    let (big, small, height) = (15.0_f64, 4.0_f64, 40.0_f64);
    let n = 2000;
    let slice = |k: i32| {
        let at = (f64::from(k) + 0.5) * PI / f64::from(n) - FRAC_PI_2;
        let (s, c) = (det::sin(at), det::cos(at));
        4.0 * small * small * c * c * (big * big - small * small * s * s).sqrt()
    };
    let common = (0..n).map(slice).sum::<f64>() * PI / f64::from(n);
    let ex = p21::parse(include_str!("../tests/fixtures/cylinder-cross-hole-occ.step")).unwrap();
    let work = solidcore_ops::cancel::CancelToken::after_polls(u64::MAX);
    let s = solidcore_ops::cancel::within(&work, || one_solid(&ex));
    let (volume, report) = volume_and_check(&s);
    let whole = PI * big * big * height - common;
    assert!((volume - whole).abs() < 1e-6 * whole, "{volume} vs {whole}");
    assert!(report.is_valid(), "{report}");
    let widest = s.brep.edges.iter().map(|e| e.tolerance).fold(0.0, f64::max);
    let polls = work.polls().unwrap();
    // 1.98e-5 mm and 150,003 checks as it was; 2.0e-7 mm and 50,891 now.
    assert!(widest < 1e-6, "{widest}");
    assert!(polls < 100_000, "{polls}");
}

/// #37028: a cone between a circle of radius 1200 and one of radius 50, 300 mm up and 400 mm aside,
/// its side one spline face of degree 12 by 1 on the knots 0, π and 2π as they are written to 12
/// digits, with no pcurves of its own. Each rim's pcurve is a fitted cubic with a knot a rounding
/// off the face's knot at π. The proof of its gap moved the piece there into its patch by a share
/// of the span, which alone cost 2.9e-8 mm of the 5e-8 mm a rim may lie off in the issue's file, so
/// both its rims were bisected, into 50,000 pieces. This cone is that file's, but for the half
/// circle, which is the polynomial through `cos πs` and `sin πs` at nine interior places, with
/// their values and slopes at the ends: 4.1e-8 mm off at radius 1200.
/// The pcurve is fitted to 5e-8 mm, and its largest gap, 4.9995e-8 mm, is nearer to that than the
/// roundings of a proof at 1200 mm, some 1e-11 mm. So the large rim's tolerance is twice a bound
/// within a hundredth of the file's 1e-7 mm of it, and the 1e-9 mm of room every proved gap has
/// (#42762): at most 2 (5e-8 + 1e-9 + 1e-9) = 1.04e-7 mm. The other edges keep the file's.
/// The work is the kernel's own count of its checks for a stop, the same on every machine. The
/// section at each height is a circle whose radius runs evenly from one to the other, so the
/// volume is `π h (R² + R r + r²) / 3`.
#[test]
fn an_oblique_cone_s_rims_are_proved_on_its_spline_face_without_bisecting_them() {
    // (the first seven of the half circle's thirteen points; the others mirror them in x)
    const HALF: [V; 7] = [
        [1.0, 0.0, 0.0],
        [1.0, 0.261_799_387_799_149_46, 0.0],
        [0.925_230_268_187_360_8, 0.523_598_775_716_136_7, 0.0],
        [0.775_690_819_606_073_1, 0.761_908_558_818_454_9, 0.0],
        [0.559_580_995_497_183_1, 0.953_239_142_089_194_2, 0.0],
        [0.293_299_900_192_381_1, 1.077_320_789_688_992, 0.0],
        [0.0, 1.120_323_732_556_823_2, 0.0],
    ];
    let half = |i: usize| if i <= 6 { HALF[i] } else { [-HALF[12 - i][0], HALF[12 - i][1], 0.0] };
    // (each half without its point at π: the knot there is written 11 times, so the two halves
    // join with one slope and that point lies in the middle of its neighbours)
    let round: Vec<V> = (0..12).map(half).chain((1..=12).map(|i| neg(half(i)))).collect();
    let (big, small, height, aside) = (1200.0, 50.0, 300.0, 400.0);
    let bottom_at = |p: V| [big * p[0], big * p[1], 0.0];
    let top_at = |p: V| [aside + small * p[0], small * p[1], height];
    let mut w = W::default();
    let rows: Vec<String> = round
        .iter()
        .map(|&p| {
            let (a, b) = (w.pt(bottom_at(p)), w.pt(top_at(p)));
            format!("(#{a},#{b})")
        })
        .collect();
    let surface = w.add(format!(
        "B_SPLINE_SURFACE_WITH_KNOTS('',12,1,({}),.UNSPECIFIED.,.T.,.F.,.F.,(13,11,13),(2,2),(0.,3.14159265359,6.28318530718),(0.,1.),.UNSPECIFIED.)",
        rows.join(",")
    ));
    let (up, x) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let (p0, p1) = (bottom_at(HALF[0]), top_at(HALF[0]));
    let (v0, v1) = (w.vertex(p0), w.vertex(p1));
    let (c0, c1) = (w.circle([0.0; 3], up, x, big), w.circle([aside, 0.0, height], up, x, small));
    let bottom = w.add(format!("EDGE_CURVE('',#{v0},#{v0},#{c0},.T.)"));
    let top = w.add(format!("EDGE_CURVE('',#{v1},#{v1},#{c1},.T.)"));
    let seam = w.line_edge((v0, p0), (v1, p1), true, len3(sub3(p1, p0)));
    let uses = [w.oe(bottom, true), w.oe(seam, true), w.oe(top, false), w.oe(seam, false)];
    let bx = w.bound(&uses, true, true);
    let side = w.face(&[bx], surface, true);
    let mut cap = |edge: u64, z: f64, upwards: bool| {
        let plane = w.plane([0.0, 0.0, z], up, x);
        let u = w.oe(edge, upwards);
        let bx = w.bound(&[u], true, true);
        w.face(&[bx], plane, upwards)
    };
    let caps = [cap(bottom, 0.0, false), cap(top, height, true)];
    let shell = closed_shell(&mut w, &[side, caps[0], caps[1]]);
    let solid = w.add(format!("MANIFOLD_SOLID_BREP('oblique cone',#{shell})"));
    let ex = w.file(&[solid]);
    let work = solidcore_ops::cancel::CancelToken::after_polls(u64::MAX);
    let s = solidcore_ops::cancel::within(&work, || one_solid_with(&ex, &solidcore_ops::pcurve::KernelTrims));
    let polls = work.polls().unwrap();
    assert_eq!(counts(&s.brep), [2, 1, 3, 3, 2]);
    assert!(s.notes.is_empty(), "{:?}", s.notes);
    let mut tolerances: Vec<f64> = s.brep.edges.iter().map(|e| e.tolerance).collect();
    tolerances.sort_by(f64::total_cmp);
    assert_eq!(tolerances[..2], [1e-7; 2], "the file's");
    assert!((1e-7..=1.04e-7).contains(&tolerances[2]), "{tolerances:?}");
    let (volume, report) = volume_and_check(&s);
    let whole = PI * height * (big * big + big * small + small * small) / 3.0;
    assert!((volume - whole).abs() < 1e-9 * whole, "{volume} vs {whole}");
    assert!(report.is_valid(), "{report}");
    assert!(polls < 20_000, "{polls}");
}

/// #35994: a torus with a hole through it at an angle, from a file with no pcurves. On the hole's
/// cylinder the sheet taken as it is gives a rim whose pcurve lies on the edge but runs 0.11 mm
/// ahead of it in one short span, and the edge came in 0.22 mm wide to cover that. The healed
/// sheet's pcurve is the nearer one ([`solidcore_ops::pcurve::KernelTrims`]) and the edge stays as tight as it was. The
/// solid is the one written.
#[test]
fn a_pcurve_that_runs_ahead_of_its_edge_is_made_from_the_healed_sheet() {
    use solidcore_ops::boolean::{BooleanOp, boolean};
    let torus = solidcore_ops::make_torus([0.0; 3], 682.680_231_867_409_4, 217.732_557_792_603_2).unwrap();
    let corner = [65.933_653_554_030_03, 65.924_257_239_163_3, -2_932.680_231_867_409_5];
    let hole = solidcore_ops::make_cylinder(corner, 134.030_618_066_052_77, 5_865.360_463_734_819).unwrap();
    let axis = [-0.781_879_557_807_259, 0.623_429_512_521_764_7, 0.0];
    hole.transform(&solidcore_ops::affine::rotation([0.0; 3], axis, 0.865_331_081_779_57).unwrap()).unwrap();
    let cut = boolean(torus, hole, BooleanOp::Subtract).unwrap().unwrap();
    let written_volume = cut.mass_properties(1e-6).unwrap().volume;
    let (record, _) = cut.to_record().unwrap();
    let mut w = Writer::new();
    crate::write::topology::brep(&mut GeomWriter::new(&mut w), &record, "drilled torus").unwrap();
    let text = w.file("drilled torus", "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF");
    assert!(!text.contains("PCURVE("), "the file has pcurves of its own");
    let read = read_solids_with(&p21::parse(&text).unwrap(), &solidcore_ops::pcurve::KernelTrims);
    assert!(read.failures.is_empty(), "{:?}", read.failures);
    let [s] = read.solids.as_slice() else { panic!("{} solids", read.solids.len()) };
    let (volume, report) = volume_and_check(s);
    assert!((volume - written_volume).abs() < 1e-6 * written_volume, "{volume} vs {written_volume}");
    assert!(report.is_valid(), "{report}");
    let widest = s.brep.edges.iter().map(|e| e.tolerance).fold(0.0, f64::max);
    // 0.001 mm with the healed sheet, 0.22 mm with the sheet as it is.
    assert!(widest < 2e-3, "{widest}");
}
