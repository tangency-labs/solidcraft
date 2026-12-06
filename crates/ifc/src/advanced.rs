//! Curved advanced B-reps read as the exact shapes they are. IFC4's advanced B-rep and
//! shell-based surface model are ISO 10303-42 geometry and topology under IFC names (the
//! exporter writes them so, [`crate::export::NativeBrep`]): such an item goes back to the STEP
//! entities it stands for, the kernel reads them as an exact solid or surface, and that is
//! meshed as finely as the reader samples a circle. Read by its edges alone ([`crate::shapes`]),
//! a face on a curved surface would only be known by its corners, and a whole circle by one point.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};

use solidcraft_kernel::MeshTolerance;
use solidcraft_kernel::watch::{self as kernel_watch, Watch as KernelWatch};

use crate::export::{ADVANCED_BREP_ENTITIES, MAX_GEOMETRY_DEPTH, ifc_brep_entity_name};
use crate::geometry::{CIRCLE_SIDES, Mesh};
use crate::shapes::Scales;
use crate::step::{StepEntity, StepFile, StepValue, complex_line, e, entity_line, file_text, r, rf, s, typed};

/// Most entities of one item handed to the kernel.
const MAX_ENTITIES: usize = 250_000;

/// The application protocol the kernel reads the item as.
const SCHEMA: &str = "AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }";

/// Entities an IFC writer may use in an advanced B-rep besides those SolidCraft writes.
const ALSO_READ: &[(&str, usize)] = &[("AXIS2_PLACEMENT_2D", 3), ("TRIMMED_CURVE", 6), ("FACE_SURFACE", 4)];

/// IFC's measure types in geometry and the STEP ones they are.
const MEASURES: &[(&str, &str)] = &[
    ("IFCPARAMETERVALUE", "PARAMETER_VALUE"),
    ("IFCLENGTHMEASURE", "LENGTH_MEASURE"),
    ("IFCPOSITIVELENGTHMEASURE", "POSITIVE_LENGTH_MEASURE"),
    ("IFCPLANEANGLEMEASURE", "PLANE_ANGLE_MEASURE"),
];

/// Each IFC entity name and the STEP entity it is, with how many attributes the IFC one has
/// (the STEP one has its name before them).
static STEP_OF: LazyLock<HashMap<String, (&'static str, usize)>> =
    LazyLock::new(|| ADVANCED_BREP_ENTITIES.iter().chain(ALSO_READ).map(|&(step, count)| (ifc_brep_entity_name(step), (step, count - 1))).collect());

/// An item read exactly: its mesh in the item's own coordinates (millimetres), and whether it
/// is a surface rather than a solid.
pub(crate) struct Exact {
    pub mesh: Mesh,
    pub open: bool,
}

/// `item` read as the exact shape it is, or `None` when it is no advanced B-rep or shell-based
/// surface model, holds an entity there is no STEP twin for here, or the kernel cannot make
/// every face of it.
pub(crate) fn read(file: &StepFile, s: &Scales, item: &StepEntity) -> Option<Exact> {
    let solid = match item.name.as_str() {
        "IFCADVANCEDBREP" | "IFCADVANCEDBREPWITHVOIDS" => true,
        "IFCSHELLBASEDSURFACEMODEL" => false,
        _ => return None,
    };
    if s.watch.cancelled() {
        return None;
    }
    let mut step = Step::of(file, item)?;
    let text = step.text(file, item.id, solid, s)?;
    // Only meshed, never modelled on: SMLib's check of the solid would cost as much as its read.
    let imported = match kernel_watch::current() {
        Some(outer) => kernel_watch::watching(Arc::new(Quiet(outer)), || solidcraft_kernel::step_import_unchecked(&text)),
        None => solidcraft_kernel::step_import_unchecked(&text),
    }
    .ok()?;
    if imported.bodies.is_empty() {
        return None;
    }
    let mut made: HashSet<u64> = HashSet::new();
    let mut mesh = Mesh::default();
    for body in &imported.bodies {
        if body.refused.is_some() || (solid && !body.closed) {
            return None;
        }
        made.extend(&body.face_origin);
        let tolerance = MeshTolerance { chord: (body.body.size() * 1e-3).max(1e-3), angle: Some(std::f64::consts::TAU / CIRCLE_SIDES as f64) };
        let triangles = body.body.mesh(&tolerance).ok()?;
        // A face the kernel could not mesh is missing from the mesh too.
        if triangles.faces_with_triangles() != body.body.face_count() {
            return None;
        }
        mesh.append(&triangles.faceted());
    }
    // Every face of the file is one of the shape's: none was left out.
    if made != step.faces {
        return None;
    }
    mesh.weld().ok()?;
    (!mesh.is_empty()).then_some(Exact { mesh, open: step.open })
}

/// The kernel's watch over the import, kept from filling its bar: an item is a small part of
/// the import it is in, and its own read would tell the bar it is all of it.
struct Quiet(Arc<dyn KernelWatch>);

impl KernelWatch for Quiet {
    fn cancelled(&self) -> bool {
        self.0.cancelled()
    }

    fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
}

/// An item's entities as the STEP entities they are, by their own ids.
struct Step {
    lines: Vec<String>,
    /// Its faces' ids.
    faces: HashSet<u64>,
    /// Whether one of its shells is open.
    open: bool,
}

impl Step {
    fn of(file: &StepFile, item: &StepEntity) -> Option<Step> {
        let mut step = Step { lines: Vec::new(), faces: HashSet::new(), open: false };
        let mut seen: HashSet<u64> = HashSet::from([item.id]);
        let mut next = vec![item.id];
        while let Some(id) = next.pop() {
            if seen.len() > MAX_ENTITIES {
                return None;
            }
            let entity = file.get(id)?;
            let mut refs = Vec::new();
            step.lines.push(line(file, entity, &mut refs)?);
            match entity.name.as_str() {
                "IFCADVANCEDFACE" | "IFCFACESURFACE" => {
                    step.faces.insert(id);
                }
                "IFCOPENSHELL" => step.open = true,
                _ => {}
            }
            next.extend(refs.into_iter().filter(|id| seen.insert(*id)));
        }
        Some(step)
    }

    /// The whole STEP file: the entities, and a representation of `root` in a context whose
    /// units are the file's.
    fn text(&mut self, file: &StepFile, root: u64, solid: bool, scales: &Scales) -> Option<String> {
        let first = file.entities.keys().next_back()?.checked_add(1)?;
        let [rep, context, mm, length_measure, length, radian, angle_measure, angle] = std::array::from_fn(|k| first + k as u64);
        let representation = if solid { "ADVANCED_BREP_SHAPE_REPRESENTATION" } else { "MANIFOLD_SURFACE_SHAPE_REPRESENTATION" };
        let entity = |id, name: &str, attrs| entity_line(&StepEntity { id, name: name.into(), attrs });
        let derived = [StepValue::Derived];
        self.lines.extend([
            entity(rep, representation, vec![s(""), StepValue::List(vec![rf(root)]), rf(context)]),
            complex_line(
                context,
                &[
                    ("GEOMETRIC_REPRESENTATION_CONTEXT", &[StepValue::Integer(3)]),
                    ("GLOBAL_UNIT_ASSIGNED_CONTEXT", &[StepValue::List(vec![rf(length), rf(angle)])]),
                    ("REPRESENTATION_CONTEXT", &[s(""), s("")]),
                ],
            ),
            complex_line(mm, &[("LENGTH_UNIT", &[]), ("NAMED_UNIT", &derived), ("SI_UNIT", &[e("MILLI"), e("METRE")])]),
            entity(length_measure, "LENGTH_MEASURE_WITH_UNIT", vec![typed("LENGTH_MEASURE", r(scales.length)), rf(mm)]),
            complex_line(length, &[("CONVERSION_BASED_UNIT", &[s("IFC"), rf(length_measure)]), ("LENGTH_UNIT", &[]), ("NAMED_UNIT", &derived)]),
            complex_line(radian, &[("NAMED_UNIT", &derived), ("PLANE_ANGLE_UNIT", &[]), ("SI_UNIT", &[StepValue::Null, e("RADIAN")])]),
            entity(angle_measure, "PLANE_ANGLE_MEASURE_WITH_UNIT", vec![typed("PLANE_ANGLE_MEASURE", r(scales.angle)), rf(radian)]),
            complex_line(angle, &[("CONVERSION_BASED_UNIT", &[s("IFC"), rf(angle_measure)]), ("NAMED_UNIT", &derived), ("PLANE_ANGLE_UNIT", &[])]),
        ]);
        Some(file_text(SCHEMA, "", &self.lines))
    }
}

/// One entity as the STEP entity it is, adding the entities it refers to to `refs`.
fn line(file: &StepFile, entity: &StepEntity, refs: &mut Vec<u64>) -> Option<String> {
    let &(name, count) = STEP_OF.get(&entity.name)?;
    if entity.attrs.len() != count {
        return None;
    }
    let attrs: Vec<StepValue> = entity.attrs.iter().map(|value| step_value(file, value, refs, 0)).collect::<Option<_>>()?;
    let named = || std::iter::once(s("")).chain(attrs.iter().cloned()).collect::<Vec<_>>();
    Some(match name {
        // IFC keeps a rational B-spline as one entity; STEP as the complex entity of its parts.
        "RATIONAL_B_SPLINE_CURVE_WITH_KNOTS" => complex_line(
            entity.id,
            &[
                ("BOUNDED_CURVE", &[]),
                ("B_SPLINE_CURVE", attrs.get(..5)?),
                ("B_SPLINE_CURVE_WITH_KNOTS", attrs.get(5..8)?),
                ("CURVE", &[]),
                ("GEOMETRIC_REPRESENTATION_ITEM", &[]),
                ("RATIONAL_B_SPLINE_CURVE", attrs.get(8..)?),
                ("REPRESENTATION_ITEM", &[s("")]),
            ],
        ),
        "RATIONAL_B_SPLINE_SURFACE_WITH_KNOTS" => complex_line(
            entity.id,
            &[
                ("BOUNDED_SURFACE", &[]),
                ("B_SPLINE_SURFACE", attrs.get(..7)?),
                ("B_SPLINE_SURFACE_WITH_KNOTS", attrs.get(7..12)?),
                ("GEOMETRIC_REPRESENTATION_ITEM", &[]),
                ("RATIONAL_B_SPLINE_SURFACE", attrs.get(12..)?),
                ("REPRESENTATION_ITEM", &[s("")]),
                ("SURFACE", &[]),
            ],
        ),
        _ => entity_line(&StepEntity { id: entity.id, name: name.into(), attrs: named() }),
    })
}

/// An attribute value as STEP has it: a reference to a surface curve made one to its 3D curve,
/// which is all an advanced face's edge is, and an IFC measure made the STEP one.
fn step_value(file: &StepFile, value: &StepValue, refs: &mut Vec<u64>, depth: usize) -> Option<StepValue> {
    if depth > MAX_GEOMETRY_DEPTH {
        return None;
    }
    Some(match value {
        StepValue::Ref(id) => {
            let mut id = *id;
            let mut hops = 0;
            while let Some(curve) = file.get(id).filter(|c| matches!(c.name.as_str(), "IFCSURFACECURVE" | "IFCSEAMCURVE" | "IFCINTERSECTIONCURVE")) {
                hops += 1;
                if hops > MAX_GEOMETRY_DEPTH {
                    return None;
                }
                id = curve.attr(0).as_ref_id()?;
            }
            refs.push(id);
            StepValue::Ref(id)
        }
        StepValue::List(values) => StepValue::List(values.iter().map(|v| step_value(file, v, refs, depth + 1)).collect::<Option<_>>()?),
        StepValue::Typed(name, inner) => {
            let &(_, step) = MEASURES.iter().find(|(ifc, _)| ifc == name)?;
            typed(step, step_value(file, inner, refs, depth + 1)?)
        }
        other => other.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch::Unwatched;

    /// A cylinder 50 mm round and 200 mm tall written in metres, its ends whole circles, as an
    /// IFC4 advanced B-rep (#37).
    const CYLINDER: &[&str] = &[
        "#1=IFCCARTESIANPOINT((0.,0.,0.));",
        "#2=IFCDIRECTION((0.,0.,1.));",
        "#3=IFCDIRECTION((1.,0.,0.));",
        "#4=IFCAXIS2PLACEMENT3D(#1,#2,#3);",
        "#5=IFCCYLINDRICALSURFACE(#4,0.05);",
        "#6=IFCCIRCLE(#4,0.05);",
        "#7=IFCCARTESIANPOINT((0.,0.,0.2));",
        "#8=IFCAXIS2PLACEMENT3D(#7,#2,#3);",
        "#9=IFCCIRCLE(#8,0.05);",
        "#10=IFCCARTESIANPOINT((0.05,0.,0.));",
        "#11=IFCVERTEXPOINT(#10);",
        "#12=IFCCARTESIANPOINT((0.05,0.,0.2));",
        "#13=IFCVERTEXPOINT(#12);",
        "#14=IFCEDGECURVE(#11,#11,#6,.T.);",
        "#15=IFCEDGECURVE(#13,#13,#9,.T.);",
        "#16=IFCVECTOR(#2,1.);",
        "#17=IFCLINE(#10,#16);",
        "#18=IFCEDGECURVE(#11,#13,#38,.T.);",
        "#19=IFCORIENTEDEDGE(*,*,#14,.T.);",
        "#20=IFCORIENTEDEDGE(*,*,#18,.T.);",
        "#21=IFCORIENTEDEDGE(*,*,#15,.F.);",
        "#22=IFCORIENTEDEDGE(*,*,#18,.F.);",
        "#23=IFCEDGELOOP((#19,#20,#21,#22));",
        "#24=IFCFACEOUTERBOUND(#23,.T.);",
        "#25=IFCADVANCEDFACE((#24),#5,.T.);",
        "#26=IFCPLANE(#4);",
        "#27=IFCORIENTEDEDGE(*,*,#14,.F.);",
        "#28=IFCEDGELOOP((#27));",
        "#29=IFCFACEOUTERBOUND(#28,.T.);",
        "#30=IFCADVANCEDFACE((#29),#26,.F.);",
        "#31=IFCPLANE(#8);",
        "#32=IFCORIENTEDEDGE(*,*,#15,.T.);",
        "#33=IFCEDGELOOP((#32));",
        "#34=IFCFACEOUTERBOUND(#33,.T.);",
        "#35=IFCADVANCEDFACE((#34),#31,.T.);",
        "#36=IFCCLOSEDSHELL((#25,#30,#35));",
        "#37=IFCADVANCEDBREP(#36);",
        // The seam as a surface curve, which is its 3D line to an advanced face.
        "#38=IFCSEAMCURVE(#17,(),.CURVE3D.);",
    ];

    fn file(lines: &[&str]) -> StepFile {
        let lines: Vec<String> = lines.iter().map(|line| (*line).to_string()).collect();
        crate::step::parse(&file_text("IFC4", "cylinder.ifc", &lines)).unwrap()
    }

    #[test]
    fn a_cylinder_with_whole_circle_edges_is_read_round_and_closed_in_millimetres() {
        let file = file(CYLINDER);
        let scales = Scales { length: 1000.0, angle: 1.0, watch: &Unwatched };
        let exact = read(&file, &scales, file.get(37).unwrap()).expect("read exactly");
        assert!(!exact.open);
        assert!(exact.mesh.is_closed());
        let volume = std::f64::consts::PI * 50.0 * 50.0 * 200.0;
        assert!((exact.mesh.volume_mm3() / volume - 1.0).abs() < 0.01, "{} of {volume}", exact.mesh.volume_mm3());
        let (_, max) = exact.mesh.bounds().unwrap();
        assert!((max[2] - 200.0).abs() < 1e-6 && (max[0] - 50.0).abs() < 1e-6, "{max:?}");
    }

    #[test]
    fn an_entity_without_a_step_twin_is_left_to_the_faceted_reader() {
        let mut lines = CYLINDER.to_vec();
        lines[4] = "#5=IFCSURFACEOFLINEAREXTRUSION(#39,#4,#2,0.2);";
        lines.push("#39=IFCCIRCLEPROFILEDEF(.AREA.,$,$,0.05);");
        let file = file(&lines);
        let scales = Scales { length: 1000.0, angle: 1.0, watch: &Unwatched };
        assert!(read(&file, &scales, file.get(37).unwrap()).is_none());
    }
}
