//! Round faces read from STEP: a whole turn bounded by one wire that runs along its seam twice.
//! A boolean whose intersection loop lies wholly inside such a face is exact.
use crate::*;
use cad_geom::det::DetMath;
use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};
use std::f64::consts::PI;

const R: f64 = 4.5;

fn volume(b: &Body) -> f64 {
    measure(b).unwrap().volume
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12)
}

/// `body` written to STEP and read back: its round faces come back whole, as other systems
/// write them.
fn through_step(body: &Body) -> Body {
    step_import(&step_export(&[body], "t").unwrap()).unwrap().bodies.into_iter().next().unwrap().body
}

/// A pin of radius `R` along X, 40 long, centred on the origin.
fn pin() -> Body {
    cylinder(Vec3::new(-20.0, 0.0, 0.0), Vec3::X, R, 40.0).unwrap()
}

/// A block pressed into the top of the pin's side: 10 long, 6 wide, from 2 above the axis up.
fn block() -> Body {
    box_solid(Vec3::new(-5.0, -3.0, 2.0), Vec3::new(5.0, 3.0, 9.0)).unwrap()
}

/// The part of the pin inside [`block`]: the circle's segment above 2 and within 3 of the
/// middle, 10 long.
fn pressed_volume() -> f64 {
    let segment = 3.0 * (R * R - 9.0).sqrt() + R * R * (3.0 / R).det_asin() - 6.0 * 2.0;
    10.0 * segment
}

/// The boolean, which must succeed (SMLib's, exact: there is no other).
fn exact(a: &Body, b: &Body, op: BoolOp) -> Option<Body> {
    boolean(a, b, op).unwrap()
}

#[test]
fn a_block_pressed_into_a_read_pins_side_is_intersected_and_cut_exactly() {
    let (read, block) = (through_step(&pin()), block());
    let want = pressed_volume();
    let shared = exact(&read, &block, BoolOp::Intersect).unwrap();
    assert!(rel(volume(&shared), want) < 1e-3, "{} {want}", volume(&shared));
    let dented = exact(&read, &block, BoolOp::Cut).unwrap();
    assert!(rel(volume(&dented), PI * R * R * 40.0 - want) < 1e-3, "{}", volume(&dented));
    // The operands' faces carry over: the dented pin's round face is still the pin's.
    assert!(dented.history().is_some());
}

#[test]
fn a_ball_pressed_into_a_read_pins_side_matches_the_built_pin() {
    let ball = sphere(Vec3::new(3.0, 1.0, 5.5), 3.0).unwrap();
    let built = volume(&boolean(&pin(), &ball, BoolOp::Intersect).unwrap().unwrap());
    let read = volume(&exact(&through_step(&pin()), &ball, BoolOp::Intersect).unwrap());
    assert!(rel(read, built) < 1e-3, "{read} {built}");
}

/// A cone's side read from STEP is one face along its seam as well.
#[test]
fn a_block_pressed_into_a_read_cones_side_matches_the_built_cone() {
    let outline =
        Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(8.0, 0.0), Vec2::new(5.0, 20.0), Vec2::new(0.0, 20.0)]), holes: vec![] };
    let cone = revolve(&Plane::YZ, &[outline], Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap().pop().unwrap();
    let read = through_step(&cone);
    let block = box_solid(Vec3::new(-2.0, 4.0, 6.0), Vec3::new(2.0, 12.0, 12.0)).unwrap();
    let built = volume(&boolean(&cone, &block, BoolOp::Intersect).unwrap().unwrap());
    let read = volume(&exact(&read, &block, BoolOp::Intersect).unwrap());
    assert!(rel(read, built) < 1e-3, "{read} {built}");
}

/// The heights where the plane `z = 30 + x tan 30` leaves the cone about z of half angle 20
/// degrees with its apex at the origin: along x, `z = 30 / (1 - tan 30 tan 20)` on the high side
/// and `z = 30 / (1 + tan 30 tan 20)` on the low side.
fn slanted_rim_heights() -> (f64, f64) {
    let steep = 30f64.to_radians().det_tan() * 20f64.to_radians().det_tan();
    (30.0 / (1.0 - steep), 30.0 / (1.0 + steep))
}

/// The cone of [`slanted_rim_heights`] below its slanted plane, as a STEP file whose closed rim
/// edge starts `turn` degrees round the ellipse from its highest point. The ellipse has the
/// highest and lowest points as the ends of its long axis, so its centre is their middle.
fn slanted_cone_step(turn: f64) -> String {
    let slope = 20f64.to_radians().det_tan();
    let (high, low) = slanted_rim_heights();
    let (cx, cz) = (0.5 * slope * (high - low), 0.5 * (high + low));
    let (cos, sin) = (30f64.to_radians().det_cos(), 30f64.to_radians().det_sin());
    let long = 0.5 * (high - low) / sin;
    let short = (slope * slope * cz * cz - cx * cx).sqrt();
    let (along, across) = (long * turn.to_radians().det_cos(), short * turn.to_radians().det_sin());
    let (x, y, z) = (cx + along * cos, across, cz + along * sin);
    let half = 20f64.to_radians();
    format!(
        "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('','',(''),(''),'','','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));
ENDSEC;
DATA;
#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#2=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));
#3=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());
#4=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-5),#1,'','');
#5=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#4))GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2,#3))REPRESENTATION_CONTEXT('',''));
#6=CARTESIAN_POINT('',(0.0,0.0,0.0));
#7=DIRECTION('',(0.0,0.0,1.0));
#8=DIRECTION('',(1.0,0.0,0.0));
#9=AXIS2_PLACEMENT_3D('',#6,#7,#8);
#10=CONICAL_SURFACE('',#9,0.0,{half:.15});
#11=CARTESIAN_POINT('',({cx:.15},0.0,{cz:.15}));
#12=DIRECTION('',(-{sin:.15},0.0,{cos:.15}));
#13=DIRECTION('',({cos:.15},0.0,{sin:.15}));
#14=AXIS2_PLACEMENT_3D('',#11,#12,#13);
#15=ELLIPSE('',#14,{long:.15},{short:.15});
#16=PLANE('',#14);
#17=CARTESIAN_POINT('',({x:.15},{y:.15},{z:.15}));
#18=VERTEX_POINT('',#17);
#19=VERTEX_POINT('',#6);
#20=EDGE_CURVE('',#18,#18,#15,.T.);
#21=DIRECTION('',({x:.15},{y:.15},{z:.15}));
#22=VECTOR('',#21,1.0);
#23=LINE('',#6,#22);
#24=EDGE_CURVE('',#19,#18,#23,.T.);
#25=ORIENTED_EDGE('',*,*,#20,.F.);
#26=ORIENTED_EDGE('',*,*,#24,.F.);
#27=ORIENTED_EDGE('',*,*,#24,.T.);
#28=EDGE_LOOP('',(#25,#26,#27));
#29=FACE_OUTER_BOUND('',#28,.T.);
#30=ADVANCED_FACE('',(#29),#10,.T.);
#31=ORIENTED_EDGE('',*,*,#20,.T.);
#32=EDGE_LOOP('',(#31));
#33=FACE_OUTER_BOUND('',#32,.T.);
#34=ADVANCED_FACE('',(#33),#16,.T.);
#35=CLOSED_SHELL('',(#30,#34));
#36=MANIFOLD_SOLID_BREP('Cone',#35);
#37=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#36,#9),#5);
ENDSEC;
END-ISO-10303-21;
"
    )
}

/// A read cone cut at a slant ends at the highest point of its rim, wherever the rim's edge
/// starts in the file (#39413). Five points spread along the edge gave that height only for an
/// edge that starts there, or a quarter, half or three quarters round: 36.05 instead of 37.98
/// from 45 degrees.
#[test]
fn a_read_cones_slanted_end_does_not_depend_on_where_its_rim_starts() {
    let (high, _) = slanted_rim_heights();
    for turn in [0.0, 20.0, 45.0, 60.0, 100.0] {
        let read = step_import(&slanted_cone_step(turn)).unwrap().bodies.into_iter().next().unwrap().body;
        let ends: Vec<_> = (0..read.face_count()).filter_map(|f| cone_face(&read, f)).collect();
        assert_eq!(ends.len(), 1, "from {turn}");
        let (cone, half) = ends[0];
        assert!((half - 20f64.to_radians()).abs() < 1e-9, "from {turn}: {half}");
        assert!(cone.start.abs() < 1e-6, "from {turn}: starts at {}, not at the apex", cone.start);
        assert!((cone.end - high).abs() < 1e-6, "from {turn}: ends at {}, not {high}", cone.end);
    }
}
