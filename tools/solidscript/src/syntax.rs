//! Semantic constraints of the source forms that introduce local names.
//! Keep the AST and all spans in the original file, including its header.
use crate::{Argument, Dialect, Error, ExprId, ExprKind, Item, Kind, SourceFile, at, split_quantity};
use std::collections::{HashMap, HashSet};

pub(crate) fn spelling<'a>(source: &'a str, file: &SourceFile, id: ExprId) -> &'a str {
    file.expressions.get(id).and_then(|e| source.get(e.span.clone())).unwrap_or_default()
}

pub(crate) fn named(args: &[Argument], name: &str) -> Option<ExprId> {
    args.iter().find(|a| a.label.as_deref() == Some(name)).map(|a| a.value)
}

/// A generator's locals are visible in its body, never in its bounds.
/// The caller has validated the call's shape before consulting this table.
pub(crate) fn binder<'a>(callee: &str, args: &'a [Argument]) -> Option<(&'a [Argument], ExprId)> {
    let label = match callee {
        "formula" => "is",
        "plot" => "at",
        _ => return None,
    };
    let formal = args.partition_point(|a| a.label.is_none());
    Some((args.get(..formal)?, named(args, label)?))
}

pub(crate) fn instance<'a>(src: &'a str, file: &SourceFile, item: &Item) -> Option<(&'a str, usize, ExprId)> {
    let [target, offset] = item.values.as_slice() else { return None };
    let ExprKind::Index { base, index } = file.expressions.get(*target)?.kind else { return None };
    if file.expressions.get(base)?.kind != ExprKind::Name || file.expressions.get(index)?.kind != ExprKind::Number {
        return None;
    }
    let index = spelling(src, file, index).parse::<usize>().ok()?;
    Some((spelling(src, file, base), index, *offset))
}

fn literal(text: &str) -> Option<(f64, &str)> {
    let (number, unit) = split_quantity(text)?;
    let value = number.parse::<f64>().ok()?;
    value.is_finite().then_some((value, unit))
}

fn parameter(src: &str, file: &SourceFile, item: &Item) -> Result<(), Error> {
    let Some(spec) = &item.parameter else { return Ok(()) };
    let bad = |message| at(src, item.rhs.start, message);
    if file.dialect == Dialect::SolidScript1 && spec.kind.is_none() && spec.range.is_none() && spec.label.is_none() {
        return Ok(());
    }
    let (v, unit) = literal(src.get(item.rhs.clone()).unwrap_or_default()).ok_or_else(|| bad("expected a finite literal parameter"))?;
    let count = spec.kind.as_deref() == Some("count");
    match spec.kind.as_deref() {
        Some("count") if unit.is_empty() && v.fract() == 0.0 => {}
        Some("ratio") if unit.is_empty() => {}
        None if !unit.is_empty() || file.dialect == Dialect::SolidScript1 => {}
        _ => return Err(bad("expected a dimensioned parameter or a unitless count or ratio")),
    }
    if let Some(id) = spec.range {
        let Some(ExprKind::Binary { left, op, right }) = file.expressions.get(id).map(|v| &v.kind) else {
            return Err(bad("expected a lower..upper range"));
        };
        let lower = literal(spelling(src, file, *left));
        let upper = literal(spelling(src, file, *right));
        let (Some((lo, "")), Some((hi, suffix))) = (lower, upper) else { return Err(bad("expected finite range with unit at end")) };
        if op != ".." || suffix != unit || lo > hi || (count && (lo.fract() != 0.0 || hi.fract() != 0.0)) {
            return Err(bad("invalid range or mismatched parameter units"));
        }
        if !(lo..=hi).contains(&v) {
            return Err(bad("parameter outside inclusive range"));
        }
    }
    Ok(())
}

fn items(src: &str, file: &SourceFile, list: &[Item], formulas: &mut HashSet<ExprId>, ranges: &mut HashSet<ExprId>) -> Result<bool, Error> {
    let mut overrides = false;
    let mut owners = HashMap::new();
    let mut instances = HashSet::new();
    for item in list {
        if item.kind == Kind::Let
            && let [id] = item.values.as_slice()
        {
            if matches!(item.name.as_str(), "plot" | "formula" | "linear" | "row" | "grid" | "ring" | "sin" | "cos" | "tan")
                && let ExprKind::Call { callee, .. } = file.expressions[*id].kind
                && spelling(src, file, callee) == "formula"
            {
                return Err(at(src, item.span.start, "formula would shadow a built-in function"));
            }
            formulas.insert(*id);
        }
        if let Some(r) = item.parameter.as_ref().and_then(|s| s.range) {
            ranges.insert(r);
        }
        parameter(src, file, item)?;
        if item.kind == Kind::InstanceOverride {
            overrides = true;
            let bad = |message| at(src, item.span.start, message);
            let Some((name, index, id)) = instance(src, file, item) else { return Err(bad("expected name[zero_based_integer]")) };
            if !matches!(owners.get(name), Some(Kind::Feature | Kind::Entity | Kind::Pattern | Kind::Occurrence)) {
                return Err(bad("override must target a prior feature or pattern in this scope"));
            }
            if !instances.insert((name, index)) {
                return Err(bad("duplicate instance override"));
            }
            if !matches!(file.expressions.get(id).map(|v|&v.kind),Some(ExprKind::List(v)) if matches!(v.len(),2|3)) {
                return Err(bad("expected a 2D or 3D offset vector"));
            }
        }
        if !item.name.is_empty() {
            owners.insert(item.name.as_str(), item.kind);
        }
        if !item.children.is_empty() {
            overrides |= items(src, file, &item.children, formulas, ranges)?;
        }
    }
    Ok(overrides)
}

pub(super) fn validate(src: &str, file: &SourceFile) -> Result<(), Error> {
    let mut formulas = HashSet::new();
    let mut ranges = HashSet::new();
    let mut overrides = false;
    for def in &file.definitions {
        overrides |= items(src, file, &def.items, &mut formulas, &mut ranges)?;
    }
    for (id, expr) in file.expressions.iter().enumerate() {
        let bad = |message| at(src, expr.span.start, message);
        if file.dialect == Dialect::SolidScript1 && matches!(&expr.kind,ExprKind::Binary{op,..} if op=="..") && !ranges.contains(&id) {
            return Err(bad("range outside a parameter declaration"));
        }
        let ExprKind::Call { callee, args } = &expr.kind else { continue };
        let name = spelling(src, file, *callee);
        if !matches!(name, "plot" | "formula") {
            continue;
        }
        let Some((locals, _)) = binder(name, args) else { return Err(bad("expected plot(..., at: ...) or formula(..., is: ...)")) };
        if name == "formula" && (!formulas.contains(&id) || args.len() != locals.len() + 1 || locals.len() > 16) {
            return Err(bad("formula requires a let binding, up to 16 inputs and one is: expression"));
        }
        if name == "plot" && (args.len() != 5 || locals.len() != 1 || ["from", "to", "count"].iter().any(|k| named(args, k).is_none())) {
            return Err(bad("plot requires an index, from, to, count and at"));
        }
        let mut seen = HashSet::new();
        for arg in locals {
            if !matches!(file.expressions.get(arg.value).map(|e| &e.kind), Some(ExprKind::Name)) || !seen.insert(spelling(src, file, arg.value)) {
                return Err(bad("expected distinct local identifiers"));
            }
        }
    }
    if overrides {
        crate::generator::validate(src, file)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{edit, generator, links, parse_file, rename};

    const PART: &str = include_str!("../../../docs/solidscript/examples/strip.part");
    const ASM: &str = include_str!("../../../docs/solidscript/examples/fixture.asm");

    #[test]
    fn annotated_parameter_edits_preserve_every_unrelated_byte() {
        let input = PART.replace('\n', "\r\n").replace("Pitch\"", "Pitch\" // 16 mm ✨");
        let parsed = parse_file(&input).unwrap();
        assert_eq!(parsed.dialect, Dialect::Partdown3);
        let title = &parsed.definitions[0];
        assert_eq!(title.name, "Index strip");
        let first = &title.items[0];
        assert_eq!(&input[first.rhs.clone()], "16 mm");
        let spec = first.parameter.as_ref().unwrap();
        assert_eq!(&input[spec.label.clone().unwrap()], "\"Pitch\"");
        assert_eq!(spelling(&input, &parsed, spec.range.unwrap()), "12..20 mm");
        for number in ["12", "20"] {
            let edited = edit::set_literal(&input, &input, "Index strip.pitch", number).unwrap();
            assert_eq!(edited, input.replacen("16 mm", &format!("{number} mm"), 1));
            assert_eq!(edit::set_literal(&edited, &edited, "pitch", "16").unwrap(), input);
        }
        for (field, number) in [("pitch", "11.999"), ("pitch", "21"), ("count", "3.5"), ("count", "7")] {
            assert!(edit::set_literal(&input, &input, field, number).is_err());
        }
        let points = generator::points(&input, "Index strip.holes").unwrap();
        assert_eq!(points[3].generated, [16., 0.]);
        assert!(edit::set_offset(&input, &input, "Index strip.holes[1]", Some("[1mm,0]")).is_err());
    }

    #[test]
    fn dotted_titles_are_one_component_in_edit_paths() {
        let input = PART.replace("Index strip", "Index strip v1.2");
        let edited = edit::set_literal(&input, &input, "Index strip v1.2.pitch", "18").unwrap();
        let renamed = rename::rename(&edited, &edited, "Index strip v1.2.holes", "ports").unwrap();
        assert_eq!(generator::points(&renamed, "Index strip v1.2.ports").unwrap()[3].position, [18., 0.]);
        assert!(rename::rename(&input, &input, "Index strip v1.2.site", "linear").is_err());
    }

    #[test]
    fn assemblies_link_to_the_original_file_and_keep_their_pose() {
        let files = [("strip.part", PART), ("fixture.asm", ASM)];
        let graph = links::analyze(&files).unwrap();
        assert_eq!(graph.links.len(), 2);
        let output = rename::project(&files, "strip.part", "Index strip.pitch", "step").unwrap();
        assert_eq!(output[0], PART.replace("pitch", "step"));
        assert_eq!(output[1], ASM.replace("pitch:", "step:"));
        let output = rename::project(&files, "fixture.asm", "Index fixture.pivot", "shaft").unwrap();
        assert_eq!(output[1], ASM.replace("pivot", "shaft"));
        let output = rename::project(&files, "strip.part", "Index strip.mount", "seat").unwrap();
        assert_eq!(output[1], ASM.replace(".mount[0]", ".seat[0]"));
    }

    #[test]
    fn pd_headers_maps_and_marks_are_syntax_not_geometry() {
        let part = "partdown 3\npart \"Drill\" {
  use pin = part(\"pin.part\")
  sketch face on xy at [0,0,0] { shape = polygon([[0,0],[~10 mm,0],[0, 10 mm]]) }
  //off cutout = cut(face)
  blank = extrude(face, 3 mm)
  datum A = face(blank.bottom)
  tolerance width = size(blank.wall,fit:\"H7\")
}";
        assert!(parse_file(part).is_ok());
        let assembly = "partdown 3\nassembly \"Lift\" {
  use base = assembly(\"lift.step\", without: [cap], replace: [post: part(\"pin.part\")])
  frame seat = place(origin:[0,0,0])
  joint slide = prismatic(seat,base.world,limit:-15..10 mm, offset_b:[[2,place(origin:[1 mm,0,0])]])
  physics resistance = damper(slide,damping:1)
}";
        assert!(parse_file(assembly).is_ok());
        for bad in [
            PART.replace("partdown 3", "partdown 2"),
            PART.replace("\"Index strip\"", "Strip"),
            format!("{PART}part \"Second\" {{}}"),
            PART.replace("12..20 mm", "20..12 mm"),
            PART.replace("12..20 mm", "12..20 cm"),
            PART.replace("2..6", "2..6..8"),
            PART.replace("16 mm", "3 mm"),
            PART.replace("count: count", "count: count; injected"),
        ] {
            assert!(parse_file(&bad).is_err(), "{bad}");
        }
        assert!(parse_file("solidscript 1\npart Plate {param inch = 1 in - 2 in}").is_ok());
        assert!(parse_file("solidscript 1\npart Plate {param inch = 1..5}").is_err());
    }
}
