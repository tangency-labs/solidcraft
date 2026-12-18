use crate::facets::sheets as geo;
use crate::{Mesh, attributes::Attributes};
pub use geo::{DrawnPolygons, triangulate_trims};
use std::{collections::HashMap, fmt::Write};
type Point = [f64; 3];
type Loops = Vec<Vec<usize>>;
pub fn extract(mesh: &Mesh, labels: &mut [usize]) -> Vec<geo::Sheet<String>> {
    geo::extract(mesh, labels, |points, patches| step_model(points, patches, false, false))
}
pub fn faceted_solid(mesh: &Mesh) -> Option<String> {
    geo::faceted_solid(mesh).map(|p| to_step(&p, false))
}
pub fn drawn_polygons(mesh: &Mesh, attrs: &Attributes) -> Option<DrawnPolygons> {
    geo::drawn_polygons(mesh, &attrs.draw_ends, &attrs.polygon_edges)
}
pub fn to_step(p: &DrawnPolygons, precise: bool) -> String {
    step_model(&p.points, &p.patches, p.closed, precise)
}
fn step_model(points: &[Point], patches: &[Loops], closed: bool, precise_trims: bool) -> String {
    let mut text = String::from(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('Planar OSD surfaces'),'2;1');\nFILE_NAME('','',(''),(''),'OSD Importer','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n#2=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\n#3=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());\n",
    );
    // The verified segment endpoints are f64. The default 0.001 mm STEP
    // uncertainty can remove short sides and open an otherwise closed shell.
    let mut id = if precise_trims {
        text.push_str("#5=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-7),#1,'distance_accuracy_value','');\n");
        text.push_str("#4=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#5))GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2,#3))REPRESENTATION_CONTEXT('',''));\n");
        6usize
    } else {
        text.push_str("#4=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2,#3))REPRESENTATION_CONTEXT('',''));\n");
        5usize
    };
    let mut vertices = HashMap::new();
    let mut shells = Vec::new();
    for patch in patches {
        let mut bounds = Vec::new();
        for (k, ring) in patch.iter().enumerate() {
            let mut refs = Vec::new();
            for &v in ring {
                let tag = *vertices.entry(v).or_insert_with(|| {
                    let [x, y, z] = points[v];
                    let tag = id;
                    id += 1;
                    let _ = writeln!(text, "#{tag}=CARTESIAN_POINT('',({x:?},{y:?},{z:?}));");
                    tag
                });
                refs.push(format!("#{tag}"));
            }
            let _ = writeln!(text, "#{id}=POLY_LOOP('',({}));", refs.join(","));
            id += 1;
            let bound = if k == 0 { "FACE_OUTER_BOUND" } else { "FACE_BOUND" };
            let _ = writeln!(text, "#{id}={bound}('',#{},.T.);", id - 1);
            bounds.push(format!("#{id}"));
            id += 1;
        }
        let _ = writeln!(text, "#{id}=FACE('',({}));", bounds.join(","));
        id += 1;
        if closed {
            shells.push(format!("#{}", id - 1));
            continue;
        }
        let _ = writeln!(text, "#{id}=OPEN_SHELL('',(#{}));", id - 1);
        shells.push(format!("#{id}"));
        id += 1;
    }
    if closed {
        let _ = writeln!(text, "#{id}=CLOSED_SHELL('',({}));", shells.join(","));
        id += 1;
        let _ = writeln!(text, "#{id}=FACETED_BREP('Body',#{});", id - 1);
        id += 1;
        let _ = writeln!(text, "#{id}=FACETED_BREP_SHAPE_REPRESENTATION('',(#{}),#4);\nENDSEC;\nEND-ISO-10303-21;", id - 1);
        return text;
    }
    let _ = writeln!(text, "#{id}=SHELL_BASED_SURFACE_MODEL('Sheet',({}));", shells.join(","));
    id += 1;
    let _ = writeln!(text, "#{id}=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#{}),#4);\nENDSEC;\nEND-ISO-10303-21;", id - 1);
    text
}
