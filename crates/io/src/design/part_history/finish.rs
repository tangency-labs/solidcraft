//! Part-wide assignments. Use the native library where possible. A density
//! on the source always takes precedence and is expressed in g/cm³ here.
use super::*;
use solidcraft_doc::{UserMaterial, appearance::Look, valid_density};

pub(in crate::design) fn material(doc: &mut Document, name: String, density: Option<f64>) -> Result<String> {
    if let Some(native) = doc.material_name(&name) {
        if let Some(d) = density
            && doc.material_density(&native) != Some(d)
        {
            return Err(format!("conflicting density for {name}"));
        }
        return Ok(native);
    }
    // Nominal values for common catalogue grades missing in the built-in library.
    let d = match (density, name.as_str()) {
        (Some(d), _) => d,
        (None, "6061-T6") => 2.7,
        (None, "7075-T6") => 2.81,
        (None, "1018 steel") => 7.87,
        (None, "304 stainless") => 8.,
        (None, "360 brass") => 8.5,
        (None, "ABS") => 1.06,
        (None, "PETG") => 1.27,
        (None, "PA12") => 1.01,
        _ => return Err(format!("material {name} needs an explicit density")),
    };
    if !valid_density(d) {
        return Err("unsupported material density".into());
    }
    doc.user_materials.push(UserMaterial { name: name.clone(), density: d, origin: None, appearance: None, physical_card: None });
    Ok(name)
}

pub(super) fn apply(doc: &mut Document, source: &PartSource) -> Result<()> {
    let file = parse_file(&source.root).map_err(|e| e.to_string())?;
    let [part] = file.definitions.as_slice() else { return Err("expected one part".into()) };
    let mut eval = Evaluator::new(&source.root, &file);
    let string = |id: ExprId| -> Result<String> {
        let e = file.expressions.get(id).ok_or("missing literal")?;
        serde_json::from_str(source.root.get(e.span.clone()).ok_or("bad literal")?).map_err(|e| e.to_string())
    };
    let mut mat = None;
    let mut color = None;
    for item in &part.items {
        eval.bind(item);
        match item.kind {
            Kind::Material => {
                let density = item.values.get(1).map(|&id| eval.in_unit(id, "g/cm3")).transpose()?;
                mat = Some(material(doc, string(root(item)?)?, density)?);
            }
            Kind::Color if item.values.len() == 1 => {
                let hex = string(root(item)?)?;
                let value = u32::from_str_radix(hex.strip_prefix('#').ok_or("expected a hex color")?, 16).map_err(|e| e.to_string())?;
                color = Some(Look::custom([(value >> 16) as u8, (value >> 8) as u8, value as u8], 1.0));
            }
            Kind::Mass => {
                if eval.in_unit(root(item)?, "g")? <= 0. {
                    return Err("mass must be positive".into());
                }
            }
            Kind::CenterOfMass => {
                vec3(&eval.point(root(item)?)?)?;
            }
            _ => {}
        }
    }
    for name in doc.features.iter().flat_map(|f| &f.body_names).filter(|n| !n.is_empty()) {
        if let Some(m) = &mat {
            doc.materials.insert(name.clone(), m.clone());
        }
        if let Some(look) = &color {
            doc.appearances.bodies.insert(name.clone(), look.clone());
        }
    }
    Ok(())
}
