//! Packaged component and joint lowering. A named pose is inert until explicitly selected.
mod check;
mod joint;
mod parts;
mod step;

use super::part_history;
use cad_values::Vec3;
use solidcraft_doc::{
    Document, FeatureKind, IDENTITY, Mat, Model, ModelState, apply_point, apply_vector,
    expr::Kind as Unit,
    joints::{self, Joint, JointKind, JointOrigin, MotionLink, NamedOrigin, Snap},
    mat_mul,
    part_source::PartSource,
};
use solidscript_lab::{
    Argument, DefinitionKind, Dialect, ExprId, ExprKind, Item, Kind, SourceFile, edit, generator::Evaluator, parse_file, split_quantity,
};
use std::collections::{BTreeMap, BTreeSet};
type Result<T> = std::result::Result<T, String>;
type Options<'a> = BTreeMap<&'a str, ExprId>;

fn options(args: &[Argument]) -> Result<Options<'_>> {
    let mut out = BTreeMap::new();
    for arg in args {
        let key = arg.label.as_deref().ok_or("expected a named argument")?;
        if out.insert(key, arg.value).is_some() {
            return Err(format!("repeated argument {key}"));
        }
    }
    Ok(out)
}

fn consumed(args: &Options<'_>) -> Result<()> {
    match args.keys().next() {
        Some(key) => Err(format!("unsupported option {key}")),
        None => Ok(()),
    }
}

fn value(item: &Item) -> Result<ExprId> {
    let [id] = item.values.as_slice() else { return Err(format!("expected one expression at byte {}", item.span.start)) };
    Ok(*id)
}

struct Reader<'a> {
    package: &'a PartSource,
    file: SourceFile,
}

impl Reader<'_> {
    fn kind(&self, id: ExprId) -> Result<&ExprKind> {
        self.file.expressions.get(id).map(|e| &e.kind).ok_or_else(|| "invalid expression".into())
    }

    fn text(&self, id: ExprId) -> Result<&str> {
        self.file.expressions.get(id).and_then(|e| self.package.root.get(e.span.clone())).ok_or_else(|| "invalid source range".into())
    }

    fn root(&self) -> Result<&solidscript_lab::Definition> {
        let [def] = self.file.definitions.as_slice() else { return Err("expected a single definition".into()) };
        if self.file.dialect != Dialect::Partdown3 {
            return Err("expected Partdown 3".into());
        }
        Ok(def)
    }

    fn call(&self, id: ExprId) -> Result<(&str, &[Argument])> {
        let ExprKind::Call { callee, args } = self.kind(id)? else { return Err("expected call".into()) };
        Ok((self.text(*callee)?, args))
    }

    fn list(&self, id: ExprId) -> Result<&[ExprId]> {
        let ExprKind::List(entries) = self.kind(id)? else { return Err("expected list".into()) };
        Ok(entries)
    }

    fn boolean(&self, id: ExprId) -> Result<bool> {
        self.text(id)?.parse().map_err(|_| "expected true or false".into())
    }

    fn evaluator(&self) -> Result<Evaluator<'_>> {
        let mut evaluator = Evaluator::new(&self.package.root, &self.file);
        for item in &self.root()?.items {
            evaluator.bind(item)
        }
        Ok(evaluator)
    }

    fn number(&self, id: ExprId, unit: Unit) -> Result<f64> {
        let unit = match unit {
            Unit::Length => "mm",
            Unit::Angle => "rad",
            Unit::Unitless => "",
            _ => return Err("unexpected unit".into()),
        };
        self.evaluator()?.in_unit(id, unit).map_err(String::from)
    }

    fn range(&self, id: ExprId, unit: Unit) -> Result<(f64, f64)> {
        let ExprKind::Binary { left, op, right } = self.kind(id)? else { return Err("expected a range".into()) };
        let (_, suffix) = split_quantity(self.text(*right)?).ok_or("expected literal upper bound")?;
        if op != ".." || suffix.is_empty() {
            return Err("expected a range with a trailing unit".into());
        }
        let min = match split_quantity(self.text(*left)?) {
            Some((n, "")) => solidscript_lab::measure::convert(
                n.parse().map_err(|_| "invalid bound")?,
                suffix,
                if unit == Unit::Angle { "rad" } else { "mm" },
                false,
            )?,
            _ => self.number(*left, unit)?,
        };
        let max = self.number(*right, unit)?;
        if min > max {
            return Err("limits out of order".into());
        }
        Ok((min, max))
    }

    fn lower(&self, select: Option<&str>) -> Result<Document> {
        let root = self.root()?;
        if root.kind != DefinitionKind::Assembly {
            return Err("expected assembly".into());
        }
        let mut doc = Document::new(&root.name);
        let mut frames = parts::Frames::default();
        let mut poses = BTreeMap::new();
        if root.items.len() > 512 {
            return Err("assembly too large".into());
        }
        for item in &root.items {
            match item.kind {
                Kind::Use => self.component(&mut doc, &mut frames, item)?,
                Kind::Frame => frames.frame(&item.name, 0, self.place(value(item)?)?)?,
                Kind::Joint => self.joint(&mut doc, &frames, item)?,
                Kind::Pose => {
                    if poses.insert(item.name.as_str(), self.pose(&doc, item)?).is_some() {
                        return Err("duplicate pose".into());
                    }
                }
                Kind::Check => {}
                _ => return Err(format!("unsupported {:?} in assembly at byte {}", item.kind, item.span.start)),
            }
        }
        if let Some(name) = select {
            let positions = poses.get(name).ok_or_else(|| format!("unknown pose {name}"))?;
            for (&(joint, axis), &v) in positions {
                *doc.assembly.joints.get_mut(joint).and_then(|j| j.values.get_mut(axis)).ok_or("missing pose axis")? = v;
            }
        }
        joint::validate_tree(&mut doc)?;
        solve(&mut doc)?;
        Ok(doc)
    }
}

// All origins are explicit occurrence-local frames. Solving therefore
// requires no geometry, including for non-default poses.
fn solve(doc: &mut Document) -> Result<()> {
    let solution = joints::solve(doc, &ModelState::default());
    if !solution.errors.is_empty()
        || !solution.conflicts.is_empty()
        || doc.occurrences.iter().any(|o| o.parent == 0 && !o.grounded && !solution.world.contains_key(&o.id))
    {
        return Err(format!("could not solve assembly: {:?} {:?}", solution.errors, solution.conflicts));
    }
    doc.apply_joint_solution(&solution);
    Ok(())
}

fn reader(source: &PartSource) -> Result<Reader<'_>> {
    Ok(Reader { package: source, file: parse_file(&source.root).map_err(|e| e.to_string())? })
}
pub(super) fn document(source: &PartSource) -> Result<Document> {
    reader(source)?.lower(None)
}
pub(super) fn posed(source: &PartSource, name: &str) -> Result<Document> {
    reader(source)?.lower(Some(name))
}
pub(super) fn checks(source: &PartSource, doc: &Document, model: &Model) -> Result<Vec<String>> {
    reader(source)?.run_checks(doc, model)
}
#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = include_str!("../../tests/partdown/fixture.asm");
    const STRIP: &str = include_str!("../../tests/partdown/strip.part");

    fn package() -> PartSource {
        PartSource {
            root: ROOT.replace("    check no_collisions(sweep: [])\n", ""),
            modules: BTreeMap::from([("strip.part".into(), STRIP.into())]),
            ..Default::default()
        }
    }

    #[test]
    fn two_pitch_variants_align_their_named_top_frames() {
        let source = package();
        let doc = document(&source).unwrap();
        assert_eq!(doc, document(&source).unwrap());
        let [lower, upper] = doc.occurrences.as_slice() else { panic!("expected two placements") };
        assert!(lower.grounded && !upper.grounded);
        assert_ne!(lower.component, upper.component);
        assert_eq!(doc.assembly.joints.len(), 1);
        assert_eq!(doc.assembly.joints[0].name, "pivot");
        assert_eq!(doc.assembly.origins.len(), 2);
        // The first holes are 32 and 36 mm left of each center. Both axes
        // start at the top, so at rest the second plate meets z=6 upside down.
        let p = solidcraft_doc::apply_point(&upper.transform, Vec3::new(-36., 0., 6.));
        assert_eq!(p, Vec3::new(-32., 0., 6.));
        assert_eq!(solidcraft_doc::apply_point(&upper.transform, Vec3::ZERO), Vec3::new(4., 0., 12.));
        assert_eq!(source.modules["strip.part"], STRIP);
    }

    #[test]
    fn assembly_projection_never_claims_an_unchecked_result() {
        for (from, to) in [
            ("18 mm", "88 mm"),
            ("18 mm", "18 cm"),
            ("upper.mount[0]", "upper.mount[5]"),
            ("lower.mount[0]", "lower.other[0]"),
            ("at: 0 deg", "at: 90 deg"),
            ("pivot: 0 deg", "pivot: 31 deg"),
            ("revolute", "fixed"),
            ("strip.part", "missing.part"),
        ] {
            let mut source = package();
            source.root = source.root.replace(from, to);
            assert!(document(&source).is_err(), "{to}");
        }
    }

    fn variant(joint: &str, extra: &str) -> PartSource {
        let mut source = package();
        let start = ROOT.find("revolute(").unwrap();
        source.root = format!("{}{}\n{}\n}}\n", &ROOT[..start], joint, extra);
        source
    }

    #[test]
    fn a_pose_is_a_named_configuration_not_an_immediate_move() {
        let mut source = package();
        source.root = source.root.replace("[pivot: 0 deg]", "[pivot: -20 deg]");
        let rest = document(&source).unwrap();
        let selected = posed(&source, "home").unwrap();
        assert_eq!(rest.assembly.joints[0].values, [0.]);
        assert_ne!(rest.occurrences[1].transform, selected.occurrences[1].transform);
        assert_eq!(rest, document(&source).unwrap());
        assert!(posed(&source, "missing").is_err());
    }

    #[test]
    fn native_motion_traces_the_named_axes() {
        for (kind, arguments, pose, dofs) in [
            ("prismatic", "limit: 0..20 mm", "pivot: 5 mm", 1),
            ("cylindrical", "limit_z: 0..20 mm", "pivot.z: 5 mm", 2),
            ("pin_slot", "limit_x: -10..10 mm", "pivot.x: 5 mm", 2),
            ("planar", "limit_y: 0..8 mm", "pivot.y: 5 mm", 3),
            ("parallel", "limit_z: 0..10 mm", "pivot.z: 5 mm", 4),
        ] {
            let source = variant(&format!("{kind}(lower.mount[0], upper.mount[0], {arguments})"), &format!("pose far = [{pose}]"));
            let rest = document(&source).unwrap();
            let selected = posed(&source, "far").unwrap();
            assert_eq!(rest.assembly.joints[0].values.len(), dofs);
            assert_ne!(rest.occurrences[1].transform, selected.occurrences[1].transform);
        }
    }

    #[test]
    fn an_entire_frame_set_can_hold_copies_of_one_definition() {
        let mut source = variant("fixed(lower.mount, upper.mount[0])", "");
        source.root = source.root.replace("pitch: 18 mm", "pitch: 18 mm, copies: 5").replace("upper.mount[0]", "upper.mount");
        // Both parts have five frames: twenty-five on a group of five copies.
        assert!(document(&source).is_err());
        source.root = source.root.replace("upper.mount)", "upper.mount[1])");
        assert!(document(&source).is_err());
    }

    #[test]
    fn world_and_a_second_joint_can_drive_several_parts() {
        let mut source = variant(
            "fixed(world,lower.mount[0],same_way:true)",
            "joint spin = revolute(lower.mount[1], upper.mount[1])\njoint lift = prismatic(lower.mount[2], extra.mount[2], follows: spin, per_turn: 10 mm)\npose high = [spin: 180 deg]",
        );
        source.root = source.root.replace("joint pivot", "use extra = part(\"strip.part\")\njoint pivot");
        let doc = posed(&source, "high").unwrap();
        let values = joints::joint_values(&doc.assembly);
        assert_eq!(values[&doc.assembly.joints[2].id], [5.]);
        assert_eq!(doc.components.len(), 3);
        assert!(doc.occurrences.iter().all(|o| !o.grounded));
    }

    #[cfg(feature = "solidcore")]
    fn run(source: &PartSource) -> Result<Vec<String>> {
        let doc = document(source)?;
        let mut model = Model::new();
        model.evaluate(&doc);
        checks(source, &doc, &model)
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn the_native_history_builds_one_stock_per_component() {
        let source = PartSource { root: ROOT.to_owned(), ..package() };
        let doc = document(&source).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        assert!(model.param_errors.is_empty());
        assert_eq!(model.state().bodies.len(), 2);
        assert_eq!(checks(&source, &doc, &model).unwrap().len(), 1);
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn check_real_material_and_transforms_not_display_meshes() {
        let touching = variant(
            "fixed(lower.mount[0],upper.mount[0])",
            "check no_collisions()\ncheck size.z < 13 mm\ncheck volume > 1000 mm3\ncheck area > 100 mm2",
        );
        assert_eq!(run(&touching).unwrap().len(), 4);
        let overlap = variant("fixed(lower.mount[0], upper.mount[0], same_way: true)", "check no_collisions(sweep: [])");
        assert!(run(&overlap).unwrap_err().contains("collision between"));
        let gap =
            variant("fixed(lower.mount[0], upper.mount[0], offset_a: place(origin: [0,0,2 mm], z: [0,0,1]))", "check clearance(lower,upper) > 1 mm");
        assert_eq!(run(&gap).unwrap().len(), 1);
        let mut failed = gap;
        failed.root = failed.root.replace("> 1 mm", "> 4 mm");
        assert!(run(&failed).unwrap_err().contains("check failed"));
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn current_pose_and_whole_range_checks_are_distinct() {
        let source = PartSource { root: ROOT.replace("sweep: []", ""), ..package() };
        assert_eq!(run(&source).unwrap().len(), 1);
        let multi = variant("planar(lower.mount[0], upper.mount[0], limit_x: 0..6 mm, limit_y: 0..6 mm)", "check no_collisions()");
        assert!(run(&multi).unwrap_err().contains("multi-axis"));
        let unsupported = variant("fixed(lower.mount[0], upper.mount[0])", "check no_collisions(until: [[lower, upper]])");
        assert!(run(&unsupported).unwrap_err().contains("unsupported option"));
    }
}
#[cfg(all(test, feature = "solidcore"))]
mod full_checks {
    use super::*;
    fn run(source: &PartSource) -> Result<Vec<String>> {
        let doc = if reader(source)?.root()?.kind == DefinitionKind::Part { part_history::document(source)? } else { document(source)? };
        let mut model = Model::new();
        model.evaluate(&doc);
        for r in &model.results {
            if let Some(error) = &r.error {
                return Err(error.clone());
            }
        }
        checks(source, &doc, &model)
    }

    // A shouldered spindle with an annular clearance to a slotted lever.
    // The spindle is rotationally invariant about the hinge over the full turn.
    #[test]
    fn rotary_joint_preserves_floor_gap_and_pin_clearance() {
        let spindle = r#"partdown 3
part "Swivel" {
    param shaft = 6 mm in 5..8 mm "Shaft"
    sketch pad on xy { disc = circle(d: 34 mm) }
    flange = extrude(pad, 9 mm)
    sketch shaft_plan on flange.top { shaft_face = circle(d: shaft) }
    boss = extrude(shaft_plan, 11 mm)
    frame bearing = place(flange.top, at: [0,0])
}"#;
        let lever = r#"partdown 3
part "Lever" {
    use shaft_dims = part("swivel.part")
    sketch finger on xy { rim = slot(from: [0,0], to: [46 mm,0], width: 20 mm) }
    handle = extrude(finger, 7 mm)
    fit_hole = hole(handle.top, at: [0,0], d: shaft_dims.shaft + 0.5 mm)
    frame pivot_point = axis(fit_hole, at: handle.bottom)
}"#;
        let assembly = r#"partdown 3
assembly "Lever travel" {
    use base = part("swivel.part")
    use lever = part("lever.part")
    joint travel = revolute(base.bearing, lever.pivot_point, limit: -85..105 deg, at: 15 deg)
    check no_collisions()
    check clearance(lever, ground) >= 8 mm
    check size.z <= 21 mm
}"#;
        let source = PartSource {
            root: assembly.into(),
            modules: BTreeMap::from([("swivel.part".into(), spindle.into()), ("lever.part".into(), lever.into())]),
            ..Default::default()
        };
        let reports = run(&source).unwrap();
        assert_eq!(reports.len(), 3);
        let gap = reports[1].split_whitespace().rev().nth(1).unwrap().parse::<f64>().unwrap();
        assert!((gap - 9.).abs() < 1e-6, "{:?}", reports);
    }

    #[test]
    fn stated_part_mass_wins_over_the_native_material() {
        let mut source = PartSource {
            root: r#"partdown 3
part "Measured" {
    material "6061-T6"
    mass 42 g
    sketch base on xy { edge = rect(20 mm,20 mm) }
    plate = extrude(base,5 mm)
    check mass < 43 g
    check mass > 41 g
}"#
            .into(),
            ..Default::default()
        };
        assert_eq!(run(&source).unwrap().len(), 2);
        source.root = source.root.replace("mass 42 g", "");
        assert!(run(&source).unwrap_err().contains("check failed"));
    }
}
