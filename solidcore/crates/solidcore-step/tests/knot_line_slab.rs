//! #29195: a STEP solid whose edge's knot lies `8.8e-7 mm` past a `C0` knot line of its
//! face's B-spline surface used to import with a 2D trim the body check refuses as
//! `SmBSplineCurve::Test #15 Bad Repeated CPts`: the drop split the trim at the knot-line
//! crossing a rounding error before the edge's own knot, and the piece between them was
//! flushed as a cubic Hermite span whose four control points lie within the check's pole
//! tolerance. The drop no longer splits a piece that short off, so the file imports and
//! the body checks valid at level 2 (`SmBrep::Full`), with its closed-form volume.
//!
//! The file is #29195's `knot_line_slab.step`: a 10 x 15 slab from `z = -2` up to a
//! bicubic top `z = 3 u (1 - u)`, `u = x / 10`, split into two faces along `x = 5` by an
//! edge whose v knot sits `8.8e-7` past the surface's `C0` knot line at `y = 5`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solidcore::mass::integrator::properties::brep_mass_properties_default;
use solidcore::math::Point3;
use solidcore::nurbs::b_spline_curve::BSplineCurve;
use solidcore::nurbs::b_spline_surface::BSplineSurface;
use solidcore::nurbs::crv_basic::Curve as NurbCurve;
use solidcore::nurbs::math::{CPoint, NOW};
use solidcore::surface::surface::p4::NoObject;
use solidcore::surface::surface::Surface as RichSurface;
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::Kernel;
use solidcore_convert::brep::to_kernel;
use solidcore_ops::pcurve::{TrimFace, Trims};
use solidcore_record::brep::{Curve as RecordCurve, Curve2, Surface as RecordSurface};
use solidcore_record::step::p21;
use solidcore_step::topology::read_solids_with;

/// The importer's trims: a use with no closed-form pcurve is dropped onto its face's
/// surface with the kernel, on the edge's interval (`SmApiDropCurveToSrf`, as
/// SolidCraft's STEP importer makes its UV trims) — the path that used to refuse this
/// file with `SmBSplineCurve::Test #15 Bad Repeated CPts`. The record's expanded knot
/// vectors carry the degrees: `len(knots) = n + degree + 1`.
struct DroppedTrims;

impl Trims for DroppedTrims {
    fn trims(&self, face: &TrimFace<'_>) -> Result<Vec<Vec<Curve2>>, String> {
        face.loops
            .iter()
            .map(|l| {
                l.iter()
                    .map(|u| {
                        if let Some(pc) = &u.pcurve {
                            return Ok(pc.clone());
                        }
                        let e = &face.edges[u.edge as usize];
                        let k = Kernel::default();
                        let surface = match face.nurbs.unwrap_or(face.surface) {
                            RecordSurface::Spline {
                                u_knots,
                                v_knots,
                                points,
                            } => {
                                let u_degree = u_knots.len() - points.len() - 1;
                                let v_degree = v_knots.len() - points[0].len() - 1;
                                let net: Vec<Vec<CPoint>> = points
                                    .iter()
                                    .map(|column| {
                                        column
                                            .iter()
                                            .map(|p| CPoint::new(p[0], p[1], p[2], NOW))
                                            .collect()
                                    })
                                    .collect();
                                RichSurface::from(
                                    BSplineSurface::from_data(
                                        points.len() - 1,
                                        points[0].len() - 1,
                                        u_degree,
                                        v_degree,
                                        u_knots.len() - 1,
                                        v_knots.len() - 1,
                                        &net,
                                        u_knots,
                                        v_knots,
                                    )
                                    .map_err(|e| format!("surface: {e}"))?,
                                )
                            }
                            other => return Err(format!("no drop on {other:?}")),
                        };
                        let (knots, points) = match e.nurbs.unwrap_or(e.curve) {
                            RecordCurve::Spline { knots, points } => {
                                (knots.clone(), points.clone())
                            }
                            RecordCurve::Line { start, end } => {
                                (vec![0.0, 0.0, 1.0, 1.0], vec![*start, *end])
                            }
                            other => return Err(format!("no drop of {other:?}")),
                        };
                        let degree = knots.len() - points.len() - 1;
                        let nurb = NurbCurve::new(
                            points
                                .iter()
                                .map(|p| CPoint::new(p[0], p[1], p[2], NOW))
                                .collect(),
                            degree,
                            knots.clone(),
                        )
                        .map_err(|e| format!("edge curve: {e}"))?;
                        let curve = solidcore::curve::curve::Curve::from(BSplineCurve::from_nurb(
                            nurb, 3, false,
                        ));
                        let dropped = surface
                            .drop_and_trim_curve::<NoObject>(
                                &k,
                                &surface
                                    .natural_uv_domain_with_nurb(&k)
                                    .map_err(|e| format!("domain: {e}"))?,
                                &curve,
                                &curve.natural_interval(),
                                face.tolerance.max(e.tolerance),
                                true,
                                false,
                                None,
                            )
                            .map_err(|e| format!("drop of edge {}: {e}", u.edge))?;
                        let uv = dropped
                            .uv_curves
                            .first()
                            .ok_or_else(|| format!("edge {}: no UV curve", u.edge))?;
                        let solidcore::curve::curve::CurveKind::BSpline(bsp) = uv.kind() else {
                            return Err(format!("edge {}: UV curve is not a B-spline", u.edge));
                        };
                        let canonical = bsp.canonical().map_err(|e| e.to_string())?;
                        let mut knots = Vec::new();
                        for (&kn, &m) in canonical
                            .knots
                            .iter()
                            .zip(canonical.knot_multiplicities.iter())
                        {
                            knots.extend(std::iter::repeat_n(kn, m));
                        }
                        let points = canonical
                            .control_points
                            .iter()
                            .map(|p| [p.x, p.y])
                            .collect();
                        Ok(Curve2::Spline { knots, points })
                    })
                    .collect()
            })
            .collect()
    }
}

/// The slab is 10 x 15 from `z = -2` up to `z = 3 u (1 - u)`:
/// `10 * 15 * 2 + 15 * 3 * int_0^10 u (1 - u) dx = 300 + 75`.
const VOLUME: f64 = 375.0;

const STEP: &str = r#"ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('knot line slab'),'2;1');
FILE_NAME('knot_line_slab.step','2026-12-08T00:00:00',(''),(''),'make_slab.py','make_slab.py','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));
ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.0,0.0,0.0));
#2=CARTESIAN_POINT('',(0.0,1.6666666666666667,0.0));
#3=CARTESIAN_POINT('',(0.0,3.3333333333333335,0.0));
#4=CARTESIAN_POINT('',(0.0,5.0,0.0));
#5=CARTESIAN_POINT('',(0.0,8.333333333333334,0.0));
#6=CARTESIAN_POINT('',(0.0,11.666666666666668,0.0));
#7=CARTESIAN_POINT('',(0.0,15.0,0.0));
#8=CARTESIAN_POINT('',(3.3333333333333335,0.0,1.0));
#9=CARTESIAN_POINT('',(3.3333333333333335,1.6666666666666667,1.0));
#10=CARTESIAN_POINT('',(3.3333333333333335,3.3333333333333335,1.0));
#11=CARTESIAN_POINT('',(3.3333333333333335,5.0,1.0));
#12=CARTESIAN_POINT('',(3.3333333333333335,8.333333333333334,1.0));
#13=CARTESIAN_POINT('',(3.3333333333333335,11.666666666666668,1.0));
#14=CARTESIAN_POINT('',(3.3333333333333335,15.0,1.0));
#15=CARTESIAN_POINT('',(6.666666666666667,0.0,1.0));
#16=CARTESIAN_POINT('',(6.666666666666667,1.6666666666666667,1.0));
#17=CARTESIAN_POINT('',(6.666666666666667,3.3333333333333335,1.0));
#18=CARTESIAN_POINT('',(6.666666666666667,5.0,1.0));
#19=CARTESIAN_POINT('',(6.666666666666667,8.333333333333334,1.0));
#20=CARTESIAN_POINT('',(6.666666666666667,11.666666666666668,1.0));
#21=CARTESIAN_POINT('',(6.666666666666667,15.0,1.0));
#22=CARTESIAN_POINT('',(10.0,0.0,0.0));
#23=CARTESIAN_POINT('',(10.0,1.6666666666666667,0.0));
#24=CARTESIAN_POINT('',(10.0,3.3333333333333335,0.0));
#25=CARTESIAN_POINT('',(10.0,5.0,0.0));
#26=CARTESIAN_POINT('',(10.0,8.333333333333334,0.0));
#27=CARTESIAN_POINT('',(10.0,11.666666666666668,0.0));
#28=CARTESIAN_POINT('',(10.0,15.0,0.0));
#29=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,((#1,#2,#3,#4,#5,#6,#7),(#8,#9,#10,#11,#12,#13,#14),(#15,#16,#17,#18,#19,#20,#21),(#22,#23,#24,#25,#26,#27,#28)),.UNSPECIFIED.,.F.,.F.,.F.,(4,4),(4,3,4),(0.,1.),(0.,1.,2.),.UNSPECIFIED.);
#30=CARTESIAN_POINT('',(0.0,0.0,-2.0));
#31=VERTEX_POINT('',#30);
#32=CARTESIAN_POINT('',(10.0,0.0,-2.0));
#33=VERTEX_POINT('',#32);
#34=CARTESIAN_POINT('',(10.0,15.0,-2.0));
#35=VERTEX_POINT('',#34);
#36=CARTESIAN_POINT('',(0.0,15.0,-2.0));
#37=VERTEX_POINT('',#36);
#38=CARTESIAN_POINT('',(0.0,0.0,0.0));
#39=VERTEX_POINT('',#38);
#40=CARTESIAN_POINT('',(10.0,0.0,0.0));
#41=VERTEX_POINT('',#40);
#42=CARTESIAN_POINT('',(10.0,15.0,0.0));
#43=VERTEX_POINT('',#42);
#44=CARTESIAN_POINT('',(0.0,15.0,0.0));
#45=VERTEX_POINT('',#44);
#46=CARTESIAN_POINT('',(5.0,0.0,0.75));
#47=VERTEX_POINT('',#46);
#48=CARTESIAN_POINT('',(5.0,15.0,0.75));
#49=VERTEX_POINT('',#48);
#50=CARTESIAN_POINT('',(0.0,0.0,0.0));
#51=CARTESIAN_POINT('',(3.3333333333333335,0.0,1.0));
#52=CARTESIAN_POINT('',(6.666666666666667,0.0,1.0));
#53=CARTESIAN_POINT('',(10.0,0.0,0.0));
#54=B_SPLINE_CURVE_WITH_KNOTS('',3,(#50,#51,#52,#53),.UNSPECIFIED.,.F.,.F.,(4,4),(0.0,1.0),.UNSPECIFIED.);
#55=CARTESIAN_POINT('',(0.0,15.0,0.0));
#56=CARTESIAN_POINT('',(3.3333333333333335,15.0,1.0));
#57=CARTESIAN_POINT('',(6.666666666666667,15.0,1.0));
#58=CARTESIAN_POINT('',(10.0,15.0,0.0));
#59=B_SPLINE_CURVE_WITH_KNOTS('',3,(#55,#56,#57,#58),.UNSPECIFIED.,.F.,.F.,(4,4),(0.0,1.0),.UNSPECIFIED.);
#60=CARTESIAN_POINT('',(5.0,0.0,0.75));
#61=CARTESIAN_POINT('',(5.0,5.00000088,0.75));
#62=CARTESIAN_POINT('',(5.0,15.0,0.75));
#63=B_SPLINE_CURVE_WITH_KNOTS('',1,(#60,#61,#62),.UNSPECIFIED.,.F.,.F.,(2,1,2),(0.0,1.0,2.0),.UNSPECIFIED.);
#64=CARTESIAN_POINT('',(0.0,0.0,-2.0));
#65=DIRECTION('',(1.0,0.0,0.0));
#66=VECTOR('',#65,10.0);
#67=LINE('',#64,#66);
#68=EDGE_CURVE('',#31,#33,#67,.T.);
#69=CARTESIAN_POINT('',(10.0,0.0,-2.0));
#70=DIRECTION('',(0.0,1.0,0.0));
#71=VECTOR('',#70,15.0);
#72=LINE('',#69,#71);
#73=EDGE_CURVE('',#33,#35,#72,.T.);
#74=CARTESIAN_POINT('',(10.0,15.0,-2.0));
#75=DIRECTION('',(-1.0,0.0,0.0));
#76=VECTOR('',#75,10.0);
#77=LINE('',#74,#76);
#78=EDGE_CURVE('',#35,#37,#77,.T.);
#79=CARTESIAN_POINT('',(0.0,15.0,-2.0));
#80=DIRECTION('',(0.0,-1.0,0.0));
#81=VECTOR('',#80,15.0);
#82=LINE('',#79,#81);
#83=EDGE_CURVE('',#37,#31,#82,.T.);
#84=CARTESIAN_POINT('',(0.0,0.0,-2.0));
#85=DIRECTION('',(0.0,0.0,1.0));
#86=VECTOR('',#85,2.0);
#87=LINE('',#84,#86);
#88=EDGE_CURVE('',#31,#39,#87,.T.);
#89=CARTESIAN_POINT('',(10.0,0.0,-2.0));
#90=DIRECTION('',(0.0,0.0,1.0));
#91=VECTOR('',#90,2.0);
#92=LINE('',#89,#91);
#93=EDGE_CURVE('',#33,#41,#92,.T.);
#94=CARTESIAN_POINT('',(10.0,15.0,-2.0));
#95=DIRECTION('',(0.0,0.0,1.0));
#96=VECTOR('',#95,2.0);
#97=LINE('',#94,#96);
#98=EDGE_CURVE('',#35,#43,#97,.T.);
#99=CARTESIAN_POINT('',(0.0,15.0,-2.0));
#100=DIRECTION('',(0.0,0.0,1.0));
#101=VECTOR('',#100,2.0);
#102=LINE('',#99,#101);
#103=EDGE_CURVE('',#37,#45,#102,.T.);
#104=EDGE_CURVE('',#39,#47,#54,.T.);
#105=EDGE_CURVE('',#47,#41,#54,.T.);
#106=EDGE_CURVE('',#43,#49,#59,.F.);
#107=EDGE_CURVE('',#49,#45,#59,.F.);
#108=CARTESIAN_POINT('',(10.0,0.0,0.0));
#109=DIRECTION('',(0.0,1.0,0.0));
#110=VECTOR('',#109,15.0);
#111=LINE('',#108,#110);
#112=EDGE_CURVE('',#41,#43,#111,.T.);
#113=CARTESIAN_POINT('',(0.0,15.0,0.0));
#114=DIRECTION('',(0.0,-1.0,0.0));
#115=VECTOR('',#114,15.0);
#116=LINE('',#113,#115);
#117=EDGE_CURVE('',#45,#39,#116,.T.);
#118=EDGE_CURVE('',#47,#49,#63,.T.);
#119=ORIENTED_EDGE('',*,*,#104,.T.);
#120=ORIENTED_EDGE('',*,*,#118,.T.);
#121=ORIENTED_EDGE('',*,*,#107,.T.);
#122=ORIENTED_EDGE('',*,*,#117,.T.);
#123=EDGE_LOOP('',(#119,#120,#121,#122));
#124=FACE_OUTER_BOUND('',#123,.T.);
#125=ADVANCED_FACE('',(#124),#29,.T.);
#126=ORIENTED_EDGE('',*,*,#105,.T.);
#127=ORIENTED_EDGE('',*,*,#112,.T.);
#128=ORIENTED_EDGE('',*,*,#106,.T.);
#129=ORIENTED_EDGE('',*,*,#118,.F.);
#130=EDGE_LOOP('',(#126,#127,#128,#129));
#131=FACE_OUTER_BOUND('',#130,.T.);
#132=ADVANCED_FACE('',(#131),#29,.T.);
#133=CARTESIAN_POINT('',(0.0,0.0,-2.0));
#134=DIRECTION('',(0.0,0.0,-1.0));
#135=DIRECTION('',(1.0,0.0,0.0));
#136=AXIS2_PLACEMENT_3D('',#133,#134,#135);
#137=PLANE('',#136);
#138=ORIENTED_EDGE('',*,*,#83,.F.);
#139=ORIENTED_EDGE('',*,*,#78,.F.);
#140=ORIENTED_EDGE('',*,*,#73,.F.);
#141=ORIENTED_EDGE('',*,*,#68,.F.);
#142=EDGE_LOOP('',(#138,#139,#140,#141));
#143=FACE_OUTER_BOUND('',#142,.T.);
#144=ADVANCED_FACE('',(#143),#137,.T.);
#145=CARTESIAN_POINT('',(0.0,0.0,0.0));
#146=DIRECTION('',(0.0,-1.0,0.0));
#147=DIRECTION('',(1.0,0.0,0.0));
#148=AXIS2_PLACEMENT_3D('',#145,#146,#147);
#149=PLANE('',#148);
#150=ORIENTED_EDGE('',*,*,#68,.T.);
#151=ORIENTED_EDGE('',*,*,#93,.T.);
#152=ORIENTED_EDGE('',*,*,#105,.F.);
#153=ORIENTED_EDGE('',*,*,#104,.F.);
#154=ORIENTED_EDGE('',*,*,#88,.F.);
#155=EDGE_LOOP('',(#150,#151,#152,#153,#154));
#156=FACE_OUTER_BOUND('',#155,.T.);
#157=ADVANCED_FACE('',(#156),#149,.T.);
#158=CARTESIAN_POINT('',(10.0,0.0,0.0));
#159=DIRECTION('',(1.0,0.0,0.0));
#160=DIRECTION('',(0.0,1.0,0.0));
#161=AXIS2_PLACEMENT_3D('',#158,#159,#160);
#162=PLANE('',#161);
#163=ORIENTED_EDGE('',*,*,#73,.T.);
#164=ORIENTED_EDGE('',*,*,#98,.T.);
#165=ORIENTED_EDGE('',*,*,#112,.F.);
#166=ORIENTED_EDGE('',*,*,#93,.F.);
#167=EDGE_LOOP('',(#163,#164,#165,#166));
#168=FACE_OUTER_BOUND('',#167,.T.);
#169=ADVANCED_FACE('',(#168),#162,.T.);
#170=CARTESIAN_POINT('',(0.0,15.0,0.0));
#171=DIRECTION('',(0.0,1.0,0.0));
#172=DIRECTION('',(-1.0,0.0,0.0));
#173=AXIS2_PLACEMENT_3D('',#170,#171,#172);
#174=PLANE('',#173);
#175=ORIENTED_EDGE('',*,*,#78,.T.);
#176=ORIENTED_EDGE('',*,*,#103,.T.);
#177=ORIENTED_EDGE('',*,*,#107,.F.);
#178=ORIENTED_EDGE('',*,*,#106,.F.);
#179=ORIENTED_EDGE('',*,*,#98,.F.);
#180=EDGE_LOOP('',(#175,#176,#177,#178,#179));
#181=FACE_OUTER_BOUND('',#180,.T.);
#182=ADVANCED_FACE('',(#181),#174,.T.);
#183=CARTESIAN_POINT('',(0.0,0.0,0.0));
#184=DIRECTION('',(-1.0,0.0,0.0));
#185=DIRECTION('',(0.0,-1.0,0.0));
#186=AXIS2_PLACEMENT_3D('',#183,#184,#185);
#187=PLANE('',#186);
#188=ORIENTED_EDGE('',*,*,#83,.T.);
#189=ORIENTED_EDGE('',*,*,#88,.T.);
#190=ORIENTED_EDGE('',*,*,#117,.F.);
#191=ORIENTED_EDGE('',*,*,#103,.F.);
#192=EDGE_LOOP('',(#188,#189,#190,#191));
#193=FACE_OUTER_BOUND('',#192,.T.);
#194=ADVANCED_FACE('',(#193),#187,.T.);
#195=CLOSED_SHELL('',(#125,#132,#144,#157,#169,#182,#194));
#196=MANIFOLD_SOLID_BREP('knot_line_slab',#195);
#197=( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );
#198=( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) );
#199=( NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT() );
#200=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-07),#197,'distance_accuracy_value','');
#201=( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#200)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#197,#198,#199)) REPRESENTATION_CONTEXT('','') );
#202=CARTESIAN_POINT('',(0.0,0.0,0.0));
#203=DIRECTION('',(0.0,0.0,1.0));
#204=DIRECTION('',(1.0,0.0,0.0));
#205=AXIS2_PLACEMENT_3D('',#202,#203,#204);
#206=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#205,#196),#201);
#207=APPLICATION_CONTEXT('core data for automotive mechanical design processes');
#208=APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#207);
#209=PRODUCT_CONTEXT('',#207,'mechanical');
#210=PRODUCT('knot_line_slab','knot_line_slab','',(#209));
#211=PRODUCT_DEFINITION_FORMATION('','',#210);
#212=PRODUCT_DEFINITION_CONTEXT('part definition',#207,'design');
#213=PRODUCT_DEFINITION('design','',#211,#212);
#214=PRODUCT_DEFINITION_SHAPE('','',#213);
#215=SHAPE_DEFINITION_REPRESENTATION(#214,#206);
ENDSEC;
END-ISO-10303-21;
"#;

#[test]
fn the_issue_slab_imports_and_checks_valid() {
    let ex = p21::parse(STEP).unwrap();
    let read = read_solids_with(&ex, &DroppedTrims);
    assert!(read.failures.is_empty(), "{:?}", read.failures);
    assert_eq!(read.solids.len(), 1);

    let mut k = Kernel::default();
    let (mut b, _) = to_kernel(&mut k, &read.solids[0].brep, true).unwrap();

    // what used to refuse the import: `SmBSplineCurve::Test #15 Bad Repeated CPts`
    let report = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
    assert!(report.is_valid(), "{:?}", report.lines());

    let mass = brep_mass_properties_default(&k, &mut b, 1e-6, 1.0, Point3::ZERO).unwrap();
    let volume = mass.properties.volume;
    let miss = (volume - VOLUME).abs();
    assert!(miss <= 1e-6 * VOLUME, "volume {volume} misses {VOLUME}");
}
