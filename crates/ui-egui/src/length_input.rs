//! Lengths at the UI boundary. Bare values use the current design unit; explicit units and
//! parameter expressions keep their meaning. The engine and saved geometry remain in mm.

use cad_geom::det::DetMath;
use solidcraft_engine::doc::{
    Document,
    expr::{Kind, unit_info},
};

pub(crate) fn unit(doc: &Document) -> &str {
    solidcraft_engine::doc::expr::length_unit_or_mm(&doc.units)
}

/// The starting distance a new Extrude dialog opens with, whose number is millimetres: a bare
/// `10` used to become `10 in` in an imperial design, an extrude 10 in deep instead of 10 mm
/// (#7407). Converting gives `0.394 in`, which is right but reads like a measured size, so the
/// value snaps to a round number of the design's unit instead: `0.5 in`. A millimetre design
/// keeps the number. Other dialogs' starting numbers are in the design's unit by design
/// (#12418) and go through [`in_design_unit`] instead.
pub(crate) fn default(doc: &Document, number: &str) -> String {
    match number.trim().parse::<f64>() {
        Ok(mm) if mm.is_finite() => {
            let name = unit(doc);
            let scale = unit_info(name).map(|(_, scale)| scale).unwrap_or(1.0);
            let mm = if name == "mm" { mm } else { round_default(mm / scale) * scale };
            shown(doc, mm)
        }
        _ => format!("{} {}", number.trim(), unit(doc)),
    }
}

/// A number already meant in the design's unit, with the unit written out, its size unchanged:
/// a stored bare diameter (kept as the design read it before #779) and the legacy Fillet radius
/// preference, which deliberately keeps the old design-unit default. New-field defaults go
/// through [`default`] instead.
pub(crate) fn in_design_unit(doc: &Document, number: &str) -> String {
    format!("{} {}", number.trim(), unit(doc))
}

/// The nearest round number in a design unit: `1`, `2` or `5` times a power of ten, so `0.394`
/// lands on `0.5` and `0.787` on `1`. Values that are not usable numbers come back unchanged.
fn round_default(value: f64) -> f64 {
    if !(value > 0.0) || !value.is_finite() {
        return value;
    }
    let decade = 10f64.det_powf(value.det_log10().floor());
    [1.0, 2.0, 5.0, 10.0].iter().map(|multiple| multiple * decade).min_by(|a, b| (a - value).abs().total_cmp(&(b - value).abs())).unwrap_or(value)
}

/// Apply the design unit to numeric defaults from declarative dialog descriptors.
/// Called only for new dialogs; stored expressions keep their original units.
pub(crate) fn defaults(doc: &Document, mut kind: crate::dialogs::Kind) -> crate::dialogs::Kind {
    for value in fields(doc, &mut kind) {
        if let Some(number) = value.strip_suffix(" mm")
            && solidcraft_engine::doc::expr::is_literal(number)
        {
            *value = in_design_unit(doc, number);
        }
    }
    kind
}

/// Freeze the unit of UI input before handing it to an API that reads bare lengths in mm.
/// Keep named and dimensional expressions intact so they remain driving expressions.
pub(crate) fn expression(doc: &Document, text: &str, kind: Kind) -> String {
    let text = text.trim();
    // A definition's value is frozen the same way; the name stays (#4071).
    if let Some((name, rhs)) = solidcraft_engine::doc::expr::definition(text)
        && !rhs.is_empty()
    {
        return format!("{name} = {}", expression(doc, rhs, kind));
    }
    let normalized = doc.with_design_unit(text, kind);
    if kind == Kind::Length && unit(doc) != "mm" && normalized == text && doc.eval(text, Kind::Unitless).is_ok() {
        format!("({text}) * 1 {}", unit(doc))
    } else {
        normalized
    }
}

/// Whether `text` is a number, or a sum of numbers, with no unit and no parameter: its size is
/// that of the design it is read in.
fn takes_design_unit(doc: &Document, text: &str) -> bool {
    solidcraft_engine::doc::expr::references(text).is_empty() && doc.eval(text, Kind::Unitless).is_ok()
}

/// A typed length as it is remembered for a later dialog, perhaps in another design: one with no
/// unit gets the unit it was typed in. Anything else stays as typed.
pub(crate) fn with_unit(doc: &Document, text: &str) -> String {
    let text = text.trim();
    if !takes_design_unit(doc, text) {
        text.into()
    } else if solidcraft_engine::doc::expr::is_bare_number(text) {
        in_design_unit(doc, text)
    } else {
        eval(doc, text, Kind::Length).map_or_else(|_| text.into(), |mm| model(doc, mm))
    }
}

/// `text`, typed in a design whose length unit was `typed_in`, as it reads in this one: a length
/// with no unit keeps its size (a remembered `3` typed in millimetres is not 3 in).
pub(crate) fn carried(doc: &Document, typed_in: &str, text: &mut String) {
    if typed_in == unit(doc) || !takes_design_unit(doc, text) {
        return;
    }
    let scale = unit_info(typed_in).map(|(_, scale)| scale).unwrap_or(1.0);
    if let Ok(value) = doc.eval(text, Kind::Unitless) {
        *text = model(doc, value * scale);
    }
}

/// For a field whose command takes only a number, which keeps no expression to name: a typed
/// `name = value` is refused with the way to name it, rather than defining nothing (#4071).
pub(crate) fn no_definition(text: &str, label: &str) -> Result<(), String> {
    match solidcraft_engine::doc::expr::definition(text) {
        Some((name, _)) => Err(format!("{label} keeps no expression, so it cannot define `{name}`: add `{name}` in Parameters, then type `{name}`")),
        None => Ok(()),
    }
}

/// What a typed `text` comes to, in mm or radians. A length is read as the features read it: a bare
/// number is in the design's unit, beside a parameter too (`w + 1/8`, #9015).
pub(crate) fn eval(doc: &Document, text: &str, kind: Kind) -> solidcraft_engine::doc::Result<f64> {
    doc.eval_in_design_unit(&expression(doc, text, kind), kind)
}

/// How a command reads the text of a field: [`eval`], [`eval_joint`] or [`eval_bare_mm`].
pub(crate) type Read = fn(&Document, &str, Kind) -> solidcraft_engine::doc::Result<f64>;

/// [`eval`] for a command that reads a bare number beside a parameter in mm.
pub(crate) fn eval_bare_mm(doc: &Document, text: &str, kind: Kind) -> solidcraft_engine::doc::Result<f64> {
    doc.eval(&expression(doc, text, kind), kind)
}

/// [`eval`] of a joint's value, offset or limit, and of a distance a component is moved or copied
/// by, read as their commands read it: a bare number beside a parameter is in mm. #37197 gives
/// those commands the design's unit, and this with them.
pub(crate) fn eval_joint(doc: &Document, text: &str, kind: Kind) -> solidcraft_engine::doc::Result<f64> {
    doc.eval(&expression(doc, text, kind), kind)
}

/// [`eval`] of a size typed while sketching. A sketch on a drawing sheet is on paper, where the
/// sketch commands read a bare number beside a parameter in mm.
pub(crate) fn eval_in_sketch(s: &solidcraft_engine::Session, text: &str, kind: Kind) -> solidcraft_engine::doc::Result<f64> {
    let read: Read = if s.sheet_sketching() { eval_bare_mm } else { eval };
    read(&s.doc, text, kind)
}

/// [`eval`] of a size that goes to its sketch command as text: the radius of a fillet, of a rounded
/// rectangle's corners and of a 2-tangent circle, and the distances of an offset. The command reads a
/// bare number in the design's unit only where the text names a parameter: the 1/8 of `1 in + 1/8` is
/// in mm. When #43711 is fixed, [`eval`] takes the place of this.
pub(crate) fn eval_sketch_size(s: &solidcraft_engine::Session, text: &str, kind: Kind) -> solidcraft_engine::doc::Result<f64> {
    if solidcraft_engine::doc::expr::references(text).is_empty() { eval_bare_mm(&s.doc, text, kind) } else { eval_in_sketch(s, text, kind) }
}

/// Evaluate a value field where blank text means "not typed" (`None`), never handing `""` to
/// the expression parser (#28157).
pub(crate) fn eval_optional(doc: &Document, text: &str, kind: Kind) -> Option<solidcraft_engine::doc::Result<f64>> {
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| eval(doc, trimmed, kind))
}

/// Evaluate a zero-defaulted value field: blank text evaluates to `0.0` instead of an empty
/// expression error (#28157).
pub(crate) fn eval_or_zero(doc: &Document, text: &str, kind: Kind) -> solidcraft_engine::doc::Result<f64> {
    eval_optional(doc, text, kind).unwrap_or(Ok(0.0))
}

/// Text to send to a command for a zero-defaulted value field: blank text becomes `0` in the
/// field's unit so an emptied field never sends `""` to the expression parser (#28157).
pub(crate) fn or_zero(doc: &Document, text: &str, kind: Kind) -> String {
    if text.trim().is_empty() {
        match kind {
            Kind::Length => default(doc, "0"),
            Kind::Angle => "0 deg".to_string(),
            _ => "0".to_string(),
        }
    } else {
        text.to_string()
    }
}

/// Legacy bare literals are millimetres, including decimal-comma literals. An unchanged
/// edit must identify that unit before the UI applies its current design-unit default.
pub(crate) fn stored(doc: &Document, text: &str) -> String {
    if solidcraft_engine::doc::expr::is_literal(text) && doc.eval(text, Kind::Unitless).is_ok() {
        format!("{} mm", text.trim())
    } else {
        text.to_string()
    }
}

/// A computed model-space value written back to an editable field. Keeps 12 significant digits:
/// display precision must never round a value that will be sent back to the model, but binary
/// noise ("2.8000000000000003") must not reach the field or the stored command (#15195). Snapped
/// drag writes go through [`model_drag`] instead (#9035).
pub(crate) fn model(doc: &Document, mm: f64) -> String {
    let unit = unit(doc);
    let scale = unit_info(unit).map(|(_, scale)| scale).unwrap_or(1.0);
    let v = mm / scale;
    if !v.is_finite() || v == 0.0 {
        return format!("{} {unit}", if v == 0.0 { 0.0 } else { v });
    }
    let places = (11 - v.abs().det_log10().floor() as i32).clamp(0, 17) as usize;
    let text = format!("{v:.places$}");
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    format!("{} {unit}", if text == "-0" { "0" } else { text })
}

/// Places that write `step` back as the same number. A power of ten needs its log; 0.125 and
/// 0.254 need one more place than `ceil(-log10)`.
fn places_that_keep(step: f64) -> u8 {
    if !(step.is_finite() && step > 0.0) {
        return 0;
    }
    let mut places = 0u8;
    while places < 8 {
        let scale = 10f64.det_powf(f64::from(places));
        let rounded = (step * scale).round() / scale;
        if (rounded - step).abs() <= step * 1e-9 {
            break;
        }
        places += 1;
    }
    places
}

/// A snapped-drag length for an editable field: rounded to Preferences › Length decimals, but
/// never coarser than the snap step so the written value still matches what the arrow snapped to
/// (#9035). Alt/free drag keeps [`model`]'s full precision.
pub(crate) fn model_drag(doc: &Document, mm: f64, step_mm: f64, decimals: u8) -> String {
    let u = unit(doc);
    let scale = unit_info(u).map(|(_, scale)| scale).unwrap_or(1.0);
    if !mm.is_finite() || !scale.is_finite() || scale <= 0.0 {
        return format!("{mm} {u}");
    }
    let step_u = if step_mm.is_finite() && step_mm > 0.0 { step_mm / scale } else { 0.0 };
    let places = decimals.max(places_that_keep(step_u)).min(8);
    solidcraft_engine::doc::display_units::format_length(mm, u, places)
}

/// A computed length shown in an editable field or a message, in the design's unit, to a
/// millionth of it with trailing zeros dropped ("3 mm", not "3.000000 mm" or 2.9999999999999996):
/// for a value the field shows but sends only once the user edits it.
pub(crate) fn shown(doc: &Document, mm: f64) -> String {
    let unit = unit(doc);
    let scale = unit_info(unit).map(|(_, scale)| scale).unwrap_or(1.0);
    let text = format!("{:.6}", mm / scale);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{} {unit}", if text == "-0" || text.is_empty() { "0" } else { text })
}

/// A computed length written into an editable field that is saved as it stands, in the design's
/// unit: twelve decimals with trailing zeros dropped, so the saved value is the computed one to
/// well under a nanometre and float noise such as 2.8000000000000003 never shows (#6794).
pub(crate) fn precise(doc: &Document, mm: f64) -> String {
    let unit = unit(doc);
    let scale = unit_info(unit).map(|(_, scale)| scale).unwrap_or(1.0);
    let text = format!("{:.12}", mm / scale);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{} {unit}", if text == "-0" || text.is_empty() { "0" } else { text })
}

/// The diameter in a radius worked out from one, `(D) / 2`: what a diameter typed into Cylinder
/// or Sphere is kept as (#6609). `None` for any other radius, such as `(a) / (b) / 2`.
pub(crate) fn diameter_of(radius: &str) -> Option<&str> {
    inside(radius, "(", ") / 2")
}

/// A diameter switched to the radius (`twice` false) or a radius to the diameter, so the size
/// stays: a number keeps its unit (`20 mm` and `10 mm`), a size switched before goes back to its
/// text, and any other expression is wrapped (`(d) / 2`, `2 * (r)`).
pub(crate) fn scaled(text: &str, twice: bool) -> String {
    let text = text.trim();
    let back = if twice { diameter_of(text) } else { inside(text, "2 * (", ")") };
    if let Some(back) = back {
        return back.to_string();
    }
    if text.is_empty() {
        return String::new();
    }
    if solidcraft_engine::doc::expr::is_literal(text) {
        // The unit is the word at the end (`1e3 mm` is a thousand millimetres).
        let number = text.trim_end_matches(char::is_alphabetic);
        let unit = text.get(number.len()..).unwrap_or_default();
        if let Ok(x) = number.replace(char::is_whitespace, "").replace(',', ".").parse::<f64>() {
            let x = if twice { x * 2.0 } else { x / 2.0 };
            return if unit.is_empty() { format!("{x}") } else { format!("{x} {unit}") };
        }
    }
    if twice { format!("2 * ({text})") } else { format!("({text}) / 2") }
}

/// The text between `open` and `close` when they wrap all of `text`: the parenthesis `open` ends
/// with is the one `close` starts with.
fn inside<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let inner = text.trim().strip_prefix(open)?.strip_suffix(close)?;
    let mut depth = 0usize;
    for c in inner.chars() {
        match c {
            '(' => depth = depth.saturating_add(1),
            ')' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    (depth == 0 && !inner.trim().is_empty()).then_some(inner.trim())
}

/// The editable length expressions in a dialog. Counts, angles, ratios, selectors and standard
/// part designations never go through length conversion. Keep this list shared by submission
/// and feature refill, so a bare stored millimetre cannot become inches just by pressing OK.
pub(crate) fn fields<'a>(doc: &Document, kind: &'a mut crate::dialogs::Kind) -> Vec<&'a mut String> {
    use crate::dialogs::Kind as D;
    use crate::dialogs_assembly::Asm;
    use crate::dialogs_plastic::Pl;
    use crate::dialogs_sheet::Sm;
    use crate::dialogs_surface::Surf;
    match kind {
        D::Extrude { distance, distance2, to_offset, to_offset2, start, profile_offset, wall, wall2, .. } => {
            vec![distance, distance2, to_offset, to_offset2, start, profile_offset, wall, wall2]
        }
        D::Fillet { radius, distance2, setback, .. } => {
            // A setback not typed (or emptied) stands for the command's default and stays so.
            let mut lengths = vec![radius, distance2];
            if let Some(setback) = setback.as_mut().filter(|s| !s.trim().is_empty()) {
                lengths.push(setback);
            }
            lengths
        }
        D::Combine { offset, radius, .. } => {
            // An offset or radius not typed (or emptied) stays so: the command leaves it out.
            let mut lengths = Vec::new();
            if !offset.trim().is_empty() {
                lengths.push(offset);
            }
            if !radius.trim().is_empty() {
                lengths.push(radius);
            }
            lengths
        }
        D::Shell { thickness } => vec![thickness],
        D::Dogbone(k) => {
            // A gap not typed stands for the command's default and stays so.
            let mut lengths = vec![&mut k.diameter];
            if !k.gap.trim().is_empty() {
                lengths.push(&mut k.gap);
            }
            lengths
        }
        D::FingerJoint { clearance, edge_offset, .. } => vec![clearance, edge_offset],
        D::PatternRect { spacing, spacing2, extent, extent2, .. } => vec![spacing, spacing2, extent, extent2],
        D::OffsetPlane { offset } | D::Section { offset, .. } => vec![offset],
        D::OffsetFaces { distance } => vec![distance],
        // An empty Distance 2 or 3 stands for Distance and stays so.
        D::VertexChamfer { distance, distance2, distance3 } => {
            [distance, distance2, distance3].into_iter().filter(|text| !text.trim().is_empty()).collect()
        }
        D::TransformFace { translate, origin, .. } => translate.iter_mut().chain(origin).collect(),
        D::MeshConvert { tolerance, .. } => vec![tolerance],
        D::MeshSectionStack { from, to, spacing, .. } => vec![spacing, from, to],
        D::Thread { length, options, .. } => {
            // An offset or a clearance not typed (or emptied) stays so: the command leaves it out.
            let mut lengths = vec![length];
            if !options.offset.trim().is_empty() {
                lengths.push(&mut options.offset);
            }
            if !options.clearance.trim().is_empty() {
                lengths.push(&mut options.clearance);
            }
            lengths
        }
        D::Emboss { depth, offset_x, offset_y, .. } => vec![depth, offset_x, offset_y],
        D::Rib { thickness, depth, fillet, start_offset, end_offset, .. } => vec![thickness, depth, fillet, start_offset, end_offset],
        D::CellGrid(c) => vec![&mut c.size, &mut c.web, &mut c.depth, &mut c.margin],
        D::LivingHinge(h) => vec![&mut h.slot_length, &mut h.bridge, &mut h.row_spacing, &mut h.slot_width, &mut h.margin],
        D::PathPattern { spacing, start, fraction: false, .. } => vec![spacing, start],
        D::PathPattern { spacing, .. } => vec![spacing],
        D::Pipe { diameter, wall, .. } => vec![diameter, wall],
        D::Stock { margin } => vec![margin],
        // A size not typed keeps the bodies' own and stays so.
        D::Scale { size, .. } => size.iter_mut().filter(|v| !v.trim().is_empty()).collect(),
        // An empty Tab and Slot row stands for the command's default and stays so.
        D::TabSlot(t) => [&mut t.spacing, &mut t.tab_width, &mut t.end_distance, &mut t.clearance, &mut t.protrusion]
            .into_iter()
            .filter(|v| !v.trim().is_empty())
            .collect(),
        D::Move { x, y, z, .. } => vec![x, y, z],
        D::CheckBody(c) => vec![&mut c.tiny],
        D::CapturePosition(c) => {
            let mut values = Vec::new();
            for m in &mut c.moves {
                values.extend([&mut m.x, &mut m.y, &mut m.z]);
                if m.has_origin {
                    values.extend([&mut m.ox, &mut m.oy, &mut m.oz]);
                }
            }
            for j in &mut c.joints {
                for (i, v) in j.dofs.iter_mut().enumerate() {
                    if !j.is_angle.get(i).copied().unwrap_or(false) && j.initial_dofs.get(i).is_some_and(|init| init != v) {
                        values.push(v);
                    }
                }
            }
            values
        }
        D::Hole { diameter, depth, cb_diameter, cb_depth, cs_diameter, opts, .. } => {
            vec![
                diameter,
                depth,
                cb_diameter,
                cb_depth,
                cs_diameter,
                &mut opts.head_clearance,
                &mut opts.min_wall,
                &mut opts.bridge,
                &mut opts.far_diameter,
                &mut opts.far_depth,
                &mut opts.allowance,
            ]
        }
        D::Primitive { fields, .. } => fields.iter_mut().filter(|(key, _)| *key != "revolutions").map(|(_, value)| value).collect(),
        D::Surface(k) => match k {
            Surf::Extrude { distance, to_offset, start, .. } => vec![distance, to_offset, start],
            Surf::Offset { distance, tolerance, .. } => {
                // The tolerance once one is typed: its box is folded away, empty for the default.
                let mut values = vec![distance];
                if !tolerance.trim().is_empty() {
                    values.push(tolerance);
                }
                values
            }
            Surf::Ruled { distance, .. } | Surf::Extend { distance, .. } => vec![distance],
            Surf::Thicken { thickness, .. } => vec![thickness],
            Surf::Stitch { tolerance, .. } | Surf::Fair { tolerance, .. } => vec![tolerance],
            Surf::Fillet { radius, .. } => vec![radius],
            // The chamfer's angle is not a length.
            Surf::Chamfer { distance, distance2, .. } => vec![distance, distance2],
            _ => vec![],
        },
        D::Sheet(k) => match k {
            Sm::Flange { height, radius, distance, relief_size, offset, ends, own, segments, .. } => {
                let mut values = vec![height, radius, distance, relief_size, offset];
                values.extend(ends.iter_mut());
                values.extend(own.iter_mut().map(|(_, _, height)| height));
                for (_, list) in segments {
                    for row in list {
                        values.push(&mut row.height);
                        if let Some((_, width, depth)) = &mut row.relief {
                            values.push(width);
                            values.push(depth);
                        }
                    }
                }
                values
            }
            Sm::Hem { length, gap, .. } => vec![length, gap],
            Sm::Fold { radius, .. } => vec![radius],
            Sm::Jog { offset, radius, .. } => vec![offset, radius],
            Sm::Hardware { length, .. } => vec![length],
            // K factor is the only dimensionless sheet rule value.
            Sm::Rules { values, .. } => values.iter_mut().enumerate().filter(|(i, _)| *i != 1).map(|(_, value)| value).collect(),
            _ => vec![],
        },
        D::Plastic(k) => match k {
            Pl::Boss { diameter, height, hole_diameter, hole_depth, fillet, rib_thickness, rib_length, rib_offset, .. } => {
                vec![diameter, height, hole_diameter, hole_depth, fillet, rib_thickness, rib_length, rib_offset]
            }
            Pl::Lip { width, height, gap, .. } => vec![width, height, gap],
            Pl::SnapFit { length, thickness, width, catch_depth, catch_length, base_height, .. } => {
                vec![length, thickness, width, catch_depth, catch_length, base_height]
            }
            Pl::Rest { diameter, width, length, height, thickness, .. } => vec![diameter, width, length, height, thickness],
            Pl::Rules { values, .. } => {
                let kinds = solidcraft_engine::doc::plastic::PlasticRule::library()
                    .first()
                    .map(|rule| rule.fields().iter().map(|(_, _, kind)| *kind).collect::<Vec<_>>())
                    .unwrap_or_default();
                values.iter_mut().skip(1).zip(kinds).filter_map(|(value, kind)| (kind == Kind::Length).then_some(value)).collect()
            }
            _ => vec![],
        },
        D::Assembly(k) => match k {
            Asm::Joint(f) => f.length_fields(),
            Asm::Drive { joint, values, drafts, .. } => {
                let mut fields = Vec::new();
                for (joint, values) in std::iter::once((doc.assembly.joints.get(*joint), values))
                    .chain(drafts.iter_mut().map(|(id, values)| (doc.assembly.joints.iter().find(|j| j.id == *id), values)))
                {
                    if let Some(joint) = joint {
                        fields.extend(values.iter_mut().enumerate().filter_map(|(i, v)| (!joint.kind.is_angle(i)).then_some(v)));
                    }
                }
                fields
            }
            Asm::MotionLink { b, ib, offset, drafts, .. } => {
                let mut fields = Vec::new();
                if doc.assembly.joints.get(*b).is_some_and(|j| !j.kind.is_angle(*ib)) {
                    fields.push(offset);
                }
                for ([_, (id, index)], (_, value)) in drafts {
                    if doc.assembly.joints.iter().find(|j| j.id == *id).is_some_and(|j| !j.kind.is_angle(*index)) {
                        fields.push(value);
                    }
                }
                fields
            }
            Asm::Coupling(f) => f.sizes.iter_mut().collect(),
            Asm::Cam(f) => vec![&mut f.radius],
            Asm::Interference { clearance, .. } => vec![clearance],
            Asm::SocketReach { diameter, length, .. } => vec![diameter, length],
            Asm::Trace(f) => f.length_fields(doc),
            _ => vec![],
        },
        // The offset along the holes picked; emptied, it stays so and the part sits on its face (#31199).
        D::Part(k) if !k.offset.trim().is_empty() => vec![&mut k.offset],
        D::Motion(crate::dialogs_motion::Mo::MotionStudy { tracks, .. }) => tracks.iter_mut().flat_map(|t| t.length_fields(doc)).collect(),
        D::SketchModify(k) => {
            use crate::sketch_modify_ui::Mod;
            match k {
                Mod::Offset { distance, distance2, .. } => vec![distance, distance2],
                Mod::Move { x, y, .. } => vec![x, y],
                Mod::PatternRect { spacing, spacing2, extent, extent2, .. } => vec![spacing, spacing2, extent, extent2],
                Mod::Corner { size, distance2, .. } => vec![size, distance2],
                _ => vec![],
            }
        }
        _ => vec![],
    }
}

/// Lengths of dialogs whose own command reads a bare number, so [`fields`] leaves them alone, but
/// that a remembered value must still carry to a design with another unit.
pub(crate) fn remembered_only(kind: &mut crate::dialogs::Kind) -> Vec<&mut String> {
    use crate::dialogs::Kind as D;
    use crate::dialogs_sheet::Sm;
    use crate::dialogs_surface::Surf;
    match kind {
        D::Dome { height, .. } => vec![height],
        D::Sheet(Sm::Perforate { diameter, pitch, margin, .. }) => vec![diameter, pitch, margin],
        D::EndCap(c) => vec![&mut c.thickness, &mut c.offset, &mut c.chamfer],
        D::Section { thickness, .. } => vec![thickness],
        D::Sheet(Sm::Path { radius }) => vec![radius],
        D::Sheet(Sm::Flange { then, .. }) => then.iter_mut().map(|bend| &mut bend.1).collect(),
        D::CellGrid(c) => vec![&mut c.corner_radius],
        D::TabSlot(t) => vec![&mut t.thickness_clearance, &mut t.width_jitter],
        D::Surface(Surf::Helix(o)) => vec![&mut o.pitch],
        D::Surface(Surf::OffsetCurve(o)) => vec![&mut o.distance, &mut o.tolerance],
        D::Frame(m) => {
            let kinds = solidcraft_engine::doc::frame::profile_kinds();
            let mut lengths: Vec<&mut String> = m.offset.iter_mut().collect();
            lengths.push(&mut m.gap);
            // Every profile's sizes: switching Profile shows the ones typed before.
            for (values, profile) in m.dims.iter_mut().zip(kinds) {
                let names = profile.required.iter().chain(profile.optional);
                lengths.extend(
                    values
                        .iter_mut()
                        .zip(names)
                        .filter(|(_, name)| solidcraft_engine::doc::frame::dimension_kind(name) == Kind::Length)
                        .map(|(value, _)| value),
                );
            }
            lengths
        }
        _ => vec![],
    }
}

/// The counts, angles and ratios of a dialog: the value fields that are not lengths. With
/// [`fields`] (and the other lengths a dialog holds), every text a remembered value may carry a
/// parameter's name in.
pub(crate) fn numbers(kind: &mut crate::dialogs::Kind) -> Vec<&mut String> {
    use crate::dialogs::Kind as D;
    use crate::dialogs_plastic::Pl;
    use crate::dialogs_sheet::Sm;
    use crate::dialogs_surface::Surf;
    match kind {
        D::Extrude { taper, taper2, .. } => vec![taper, taper2],
        D::Revolve { angle, .. } | D::Fillet { angle, .. } | D::Draft { angle, .. } => vec![angle],
        D::AnglePlane { angle, .. } | D::Align { angle, .. } => vec![angle],
        D::PatternRect { count, count2, .. } => vec![count, count2],
        D::PatternCirc { count, angle } => vec![count, angle],
        D::PathPattern { count, start, start_fraction, fraction: true, .. } => vec![count, start, start_fraction],
        D::PathPattern { count, start_fraction, .. } => vec![count, start_fraction],
        D::Scale { factor, factor_x, factor_y, factor_z, .. } => vec![factor, factor_x, factor_y, factor_z],
        D::Emboss { angle, .. } => vec![angle],
        D::Rib { draft, .. } => vec![draft],
        D::TransformFace { angle, custom_axis, .. } => std::iter::once(angle).chain(custom_axis).collect(),
        D::Move { rx, ry, rz, angle, .. } => vec![rx, ry, rz, angle],
        D::Hole { cs_angle, opts, .. } => vec![cs_angle, &mut opts.tip_angle],
        D::Primitive { fields, .. } => fields.iter_mut().filter(|(key, _)| *key == "revolutions").map(|(_, value)| value).collect(),
        D::Section { rx, ry, .. } => vec![rx, ry],
        D::Sweep { opts, .. } => vec![&mut opts.twist, &mut opts.scale, &mut opts.angle_to_faces],
        D::Surface(k) => match k {
            Surf::Extrude { taper, .. } => vec![taper],
            Surf::Revolve { angle, .. } | Surf::Extend { angle, .. } | Surf::Chamfer { angle, .. } | Surf::Ruled { angle, .. } => vec![angle],
            Surf::Morph { scale, .. } => vec![scale],
            Surf::Helix(o) => vec![&mut o.turns, &mut o.start_angle, &mut o.end_angle],
            Surf::Sweep(opts) => vec![&mut opts.twist, &mut opts.scale, &mut opts.angle_to_faces],
            _ => vec![],
        },
        D::Sheet(Sm::Fold { angle, .. } | Sm::Jog { angle, .. }) => vec![angle],
        D::Sheet(Sm::Flange { angle, then, .. }) => std::iter::once(angle).chain(then.iter_mut().map(|bend| &mut bend.0)).collect(),
        D::Plastic(Pl::Boss { draft, ribs, .. }) => vec![draft, ribs],
        D::Plastic(Pl::Rest { draft, .. }) => vec![draft],
        D::Frame(m) => vec![&mut m.angle],
        D::CellGrid(c) => vec![&mut c.sides, &mut c.seed, &mut c.irregularity],
        D::TabSlot(t) => vec![&mut t.count, &mut t.seed],
        D::Dogbone(k) => vec![&mut k.max_angle],
        D::LivingHinge(h) => vec![&mut h.angle],
        _ => vec![],
    }
}

/// What a remembered `text` that names parameters comes to in `doc`, for a design that lacks one
/// of them: a length with its unit, an angle in degrees or a plain number. `None` where it names
/// none, defines one itself, or doesn't evaluate.
pub(crate) fn solved(doc: &Document, params: &std::collections::BTreeMap<String, solidcraft_engine::doc::expr::Value>, text: &str) -> Option<String> {
    use solidcraft_engine::doc::expr;
    if expr::references(text).is_empty() || expr::definition(text).is_some() {
        return None;
    }
    let lookup = |name: &str| params.get(name).copied().ok_or_else(|| solidcraft_engine::doc::DocError::Expr(format!("unknown parameter `{name}`")));
    // As a feature reads it: a bare number beside a length is in the design's units.
    let len = unit_info(unit(doc)).map(|(_, scale)| scale).unwrap_or(1.0);
    let value = expr::eval_with_defaults(text, &lookup, expr::Defaults { len, ..expr::Defaults::default() }).ok()?;
    // Fifteen significant digits: no binary noise from a degree conversion, and a tiny factor
    // stays what it was.
    let plain = |v: f64| format!("{}", format!("{v:.14e}").parse().unwrap_or(v));
    match value.kind()? {
        Kind::Length => Some(model(doc, value.v)),
        Kind::Angle => Some(format!("{} deg", plain(value.v.to_degrees()))),
        Kind::Unitless => Some(plain(value.v)),
        _ => None,
    }
}

/// Extra length expressions of variable fillets and surface extents. Geometric picks and
/// direction vectors are already in model coordinates and must not be converted.
pub(crate) fn extra(extra: &mut serde_json::Map<String, serde_json::Value>, mut convert: impl FnMut(&str) -> String) {
    use serde_json::{Value, json};
    for key in ["radius2", "start_offset", "to_offset", "to_offset2", "distance2", "thickness", "thickness2", "coil_height", "offset1", "offset2"] {
        if let Some(value) = extra.get_mut(key) {
            let text = value.as_str().map(str::to_string).or_else(|| value.as_number().map(ToString::to_string));
            if let Some(text) = text {
                *value = json!(convert(&text));
            }
        }
    }
    // The field's text an edited feature's kept values go with, reworded as the field is.
    for (key, field) in [("kept_edge_radii", "radius"), ("kept_margins", "margin")] {
        if let Some(value) = extra.get_mut(key).and_then(|kept| kept.get_mut(field))
            && let Some(text) = value.as_str()
        {
            *value = json!(convert(text));
        }
    }
    if let Some(Value::Array(radii)) = extra.get_mut("radii") {
        for value in radii {
            if let Some(text) = value.as_str() {
                *value = json!(convert(text));
            }
        }
    }
    if let Some(Value::Array(mid)) = extra.get_mut("mid") {
        for point in mid {
            if let Some(value) = point.as_array_mut().and_then(|p| p.get_mut(1))
                && let Some(text) = value.as_str()
            {
                *value = json!(convert(text));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_imperial_default_is_a_round_inch_number() {
        let inches = Document { units: "in".into(), ..Document::default() };
        for (mm, expected) in [("10", "0.5 in"), ("20", "1 in"), ("2", "0.1 in"), ("1", "0.05 in")] {
            assert_eq!(default(&inches, mm), expected, "{mm} mm");
        }
        // A number meant in the design's unit keeps its size, label only.
        assert_eq!(in_design_unit(&inches, "2"), "2 in");
        // Millimetre designs keep the descriptor's own number.
        let mm = Document::default();
        assert_eq!(unit(&mm), "mm");
        assert_eq!(default(&mm, "10"), "10 mm");
        assert_eq!(default(&mm, "0"), "0 mm");
    }

    #[test]
    fn a_decimal_comma_survives_the_design_unit() {
        // The unit wraps the text in parentheses, where a comma stays decimal (#9408).
        let doc = Document { units: "in".into(), ..Document::default() };
        for (text, inches) in [("2,5", 2.5), ("(2,5)", 2.5), ("-(10-0,5)/2", -4.75), ("2,5 + max(1,2)", 4.5)] {
            let mm = eval(&doc, text, Kind::Length).unwrap();
            assert!((mm - inches * 25.4).abs() < 1e-9, "{text}: {mm}");
        }
    }

    /// Every number typed for a length in an inch design is in inches, beside a parameter or a
    /// length with its unit too, as in the features.
    #[test]
    fn a_number_beside_a_parameter_is_in_the_designs_unit() {
        let mut doc = Document { units: "in".into(), ..Document::default() };
        doc.set_param("w", "1/8 in", None, None).unwrap();
        doc.set_param("n", "2", Some(""), None).unwrap();
        for (text, mm) in [
            ("0.25", 6.35),
            ("1/4", 6.35),
            ("w + 1/8", 6.35),
            ("max(w, 1/4)", 6.35),
            ("w * 2", 6.35),
            ("n / 8", 6.35),
            ("1/4 - w", 3.175),
            ("1 in + 1/8", 28.575),
            ("w + 1 mm", 4.175),
        ] {
            let got = eval(&doc, text, Kind::Length).unwrap();
            assert!((got - mm).abs() < 1e-9, "{text}: {got} mm, not {mm}");
        }
        assert_eq!(eval(&doc, "n + 1", Kind::Unitless).unwrap(), 3.0);
        assert!((eval(&doc, "45", Kind::Angle).unwrap().to_degrees() - 45.0).abs() < 1e-9);
        doc.units = "mm".into();
        let got = eval(&doc, "w + 1/8", Kind::Length).unwrap();
        assert!((got - 3.3).abs() < 1e-9, "a millimetre design: {got}");
    }

    #[test]
    fn empty_value_helpers_never_send_blank_text_to_parser() {
        let mm = Document::default();
        let inches = Document { units: "in".into(), ..Document::default() };
        assert!(eval_optional(&mm, "", Kind::Length).is_none());
        assert!(eval_optional(&mm, "   ", Kind::Angle).is_none());
        assert_eq!(eval_optional(&mm, "12", Kind::Length).unwrap().unwrap(), 12.0);
        assert_eq!(eval_or_zero(&mm, "", Kind::Length).unwrap(), 0.0);
        assert_eq!(eval_or_zero(&mm, "  ", Kind::Angle).unwrap(), 0.0);
        assert_eq!(or_zero(&mm, "", Kind::Length), "0 mm");
        assert_eq!(or_zero(&inches, "  ", Kind::Length), "0 in");
        assert_eq!(or_zero(&mm, "", Kind::Angle), "0 deg");
        assert_eq!(or_zero(&mm, "15 mm", Kind::Length), "15 mm");
    }
}
