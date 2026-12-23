//! One centered row of through holes. The authored feature owns a native
//! Hole and Rectangular Pattern, including when only the seed is present.
use crate::{
    identity::{Registry, seed_name},
    margin,
    replay::{Input, Slots, execute},
    values,
};
use serde_json::json;
use solidcraft_doc::{DocError, PatternDistance, PatternRowValues, expr, pattern_row};
use solidcraft_engine::Session;
use solidscript_lab::{ExprKind, Item, Kind};
use std::collections::HashSet;

type Result<T> = std::result::Result<T, String>;

struct Row {
    length: String,
    width: String,
    height: String,
    first_x: String,
    y: String,
    diameter: String,
    count: String,
    pitch: String,
}

impl Row {
    fn read(input: &Input<'_>, known: &HashSet<String>, item: &Item) -> Result<Self> {
        // Input::row has checked that these are the only two features.
        let stock = input.part()?.items.iter().find(|i| i.kind == Kind::Feature).ok_or("missing stock")?;
        let (_, stock_args) = input.operation(stock)?;
        let mut block = Slots::new(stock_args, &["length", "width", "height"])?;
        let (_, hole_args) = input.operation(item)?;
        let mut hole = Slots::new(hole_args, &["face", "at", "d"])?;
        match input.kind(hole.require("face")?)? {
            ExprKind::Member { base, member } if input.spelling(*base)? == stock.name && member == "top" => {}
            _ => return Err(format!("expected {}.top for a linear row", stock.name)),
        }
        let mut linear = match input.kind(hole.require("at")?)? {
            ExprKind::Call { callee, args } if input.spelling(*callee)? == "linear" => Slots::new(args, &["count", "pitch", "center"])?,
            _ => return Err("expected at: linear(count: ..., pitch: ..., center: [x, y])".into()),
        };
        let [x, y] = (match input.kind(linear.require("center")?)? {
            ExprKind::List(ids) => ids.as_slice(),
            _ => &[],
        }) else {
            return Err("linear center must be [x, y]".into());
        };
        let formula = |id| values::formula(input.text, &input.file, id, known);
        let count = formula(linear.require("count")?)?;
        let pitch = formula(linear.require("pitch")?)?;
        // Right alignment includes the seed. Keeping every driver as an
        // expression lets native edits recenter rows with odd or even counts.
        let first_x = format!("({}) - (({count}) - 1) * ({pitch}) / 2", formula(*x)?);
        Ok(Self {
            length: formula(block.require("length")?)?,
            width: formula(block.require("width")?)?,
            height: formula(block.require("height")?)?,
            first_x,
            y: formula(*y)?,
            diameter: formula(hole.require("d")?)?,
            count,
            pitch,
        })
    }

    fn resolve(&self, session: &Session) -> Result<Expected> {
        let (params, errors) = session.doc.param_values();
        if let Some((name, error)) = errors.first_key_value() {
            return Err(format!("{name}: {error}"));
        }
        // Use the native command's own count, spacing and placement rules.
        let given = PatternRowValues {
            distance: PatternDistance::CountSpacing,
            count: Some(&self.count),
            spacing: Some(&self.pitch),
            extent: None,
            spacing_list: &[],
            copy_at_end: false,
        };
        let right = Default::default(); // PatternAlignment::Right
        let row = pattern_row(&params, given, right).map_err(|e| e.to_string())?;
        if !(1..=128).contains(&row.count) {
            return Err("linear count must be an integer from 1 to 128".into());
        }
        let length = |text: &str, vars: &[(&str, expr::Value)]| {
            expr::eval_with_vars(text, vars, &|k| params.get(k).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter '{k}'"))))
                .and_then(|v| v.to_kind(expr::Kind::Length))
                .map_err(|e| e.to_string())
        };
        let diameter = length(&self.diameter, &[])?;
        if diameter <= 0.0 || row.step <= 0.0 {
            return Err("diameter and pitch must be positive".into());
        }
        if row.count > 1 && row.step <= diameter {
            return Err("linear holes must not overlap or touch".into());
        }
        // Check the requested dimensions before cutting. Actual edge margin
        // comes independently from the rebuilt body's rims and outer walls.
        let mm = expr::Value::length;
        let inside = |position: f64, size: f64| {
            length("stock_size / 2 - abs(site) - bore / 2", &[("stock_size", mm(size)), ("site", mm(position)), ("bore", mm(diameter))])
                .map(|remaining| remaining > 0.0)
        };
        let first = length(&self.first_x, &[])?;
        let span = length(&self.length, &[])?;
        let y = length(&self.y, &[])?;
        let z = length(&self.height, &[])?;
        if !inside(y, length(&self.width, &[])?)? {
            return Err("linear holes must lie strictly inside the stock width".into());
        }
        let mut centers = Vec::with_capacity(row.count);
        for offset in row.offsets(right, false) {
            let x = length("seed_x + shift_x", &[("seed_x", mm(first)), ("shift_x", mm(offset))])?;
            if !inside(x, span)? {
                return Err("linear holes must lie strictly inside the stock length".into());
            }
            centers.push([x, y, z]);
        }
        Ok(Expected { centers, diameter })
    }
}

struct Expected {
    centers: Vec<[f64; 3]>,
    diameter: f64,
}

impl Expected {
    fn verify(&self, session: &Session) -> Result<()> {
        let actual = margin::measure(session)?;
        let same = |a: f64, b: f64| (a - b).abs() <= 1e-6;
        if actual.centers.len() != self.centers.len() || !same(actual.diameter, self.diameter) {
            return Err("rebuilt hole count or diameter differs from the linear row".into());
        }
        // Both lists are sorted along +X. The measured rims must be on top
        // of the stock, including after changes to the height expression.
        for (i, (expected, measured)) in self.centers.iter().zip(actual.centers).enumerate() {
            if !expected.iter().zip(measured).all(|(&a, b)| same(a, b)) {
                return Err(format!("rebuilt hole {} has a different top center from the linear row", i + 1));
            }
        }
        Ok(())
    }
}

pub(crate) fn build(input: &Input<'_>, session: &mut Session, known: &HashSet<String>, item: &Item, ids: &Registry) -> Result<()> {
    let row = Row::read(input, known, item)?;
    let expected = row.resolve(session)?;
    let seed = seed_name(&item.name);
    ids.prepare(session, &seed)?;
    execute(
        session,
        "solid.hole",
        json!({
            "name": seed,
            "position": [row.first_x, row.y, row.height],
            "direction": [0, 0, -1],
            "diameter": row.diameter,
        }),
    )?;
    ids.prepare(session, &item.name)?;
    execute(
        session,
        "solid.pattern.rectangular",
        json!({
            "name": item.name,
            "features": [seed],
            "dir1": [1, 0, 0],
            "count1": row.count,
            "spacing1": row.pitch,
            "alignment": "right",
        }),
    )?;
    expected.verify(session)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROW: &str = "solidscript 1
part Sample {
    blank = solid.box(height: 4mm, width: 26mm, length: 1280mm)
    holes = solid.hole(blank.top, d: 4mm, at: linear(count: 128, pitch: 10mm, center: [0mm, 6mm]))
}";

    fn resolve(source: &str) -> Result<Expected> {
        let input = Input::new(source)?;
        let name = input.row()?.ok_or("no row")?;
        let item = input.part()?.items.iter().find(|i| i.name == name).ok_or("missing item")?;
        Row::read(&input, &HashSet::new(), item)?.resolve(&Session::default())
    }

    #[test]
    fn preflight_checks_both_edges_diameter_spacing_count_and_target() {
        let valid = resolve(ROW).unwrap();
        assert_eq!(valid.centers.len(), 128);
        assert_eq!(valid.centers.first(), Some(&[-635.0, 6.0, 4.0]));
        assert_eq!(valid.centers.last(), Some(&[635.0, 6.0, 4.0]));
        for (from, to) in [
            ("128,", "129,"),
            ("128,", "3mm,"),
            ("128,", "1.5,"),
            ("10mm,", "4mm,"),
            ("10mm,", "-10mm,"),
            ("4mm, at", "0mm, at"),
            ("0mm, 6mm", "3mm, 6mm"),
            ("0mm, 6mm", "-3mm, 6mm"),
            ("0mm, 6mm", "0mm, -11mm"),
            ("0mm, 6mm", "0mm, 11mm"),
            ("0mm, 6mm", "0mm"),
            ("0mm, 6mm", "0mm, 6mm, 1mm"),
            ("0mm, 6mm", "0mm, 6deg"),
            ("blank.top", "blank.bottom"),
            ("blank.top", "missing.top"),
            ("linear(", "other("),
            ("center:", "origin:"),
            ("d: 4mm", "d: 4mm, depth: 2mm"),
        ] {
            let changed = ROW.replace(from, to);
            assert_ne!(changed, ROW);
            assert!(resolve(&changed).is_err(), "{changed}");
        }
    }

    #[test]
    fn native_parameter_changes_move_the_seed_and_every_copy() {
        let source = "solidscript 1
part Sample {
    param gauge = 5mm
    blank = box(120mm, 30mm, gauge)
    param qty = 1
    param pitch = 24mm
    param bias = 0mm
    param bore = 6mm
    holes = hole(blank.top, at: linear(count: qty, pitch: pitch, center: [bias + 1mm, 2mm]), d: bore)
}";
        let input = Input::new(source).unwrap();
        let mut ids = Registry::plan(&input, None, None).unwrap();
        let mut session = input.run(None, &mut ids).unwrap();
        Expected { centers: vec![[1.0, 2.0, 5.0]], diameter: 6.0 }.verify(&session).unwrap();
        // No source replay between these changes and the second measurement.
        for (name, expression) in [("qty", "4"), ("pitch", "20 mm"), ("bias", "2 mm"), ("gauge", "8 mm"), ("bore", "5 mm")] {
            session.execute("parameters.change", &json!({"name":name,"expression":expression})).unwrap();
        }
        Expected { centers: vec![[-27.0, 2.0, 8.0], [-7.0, 2.0, 8.0], [13.0, 2.0, 8.0], [33.0, 2.0, 8.0]], diameter: 5.0 }.verify(&session).unwrap();
    }
}
