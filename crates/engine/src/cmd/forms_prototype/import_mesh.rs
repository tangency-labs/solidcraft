//! OBJ, STL and 3MF meshes opened as editable Form cages, staged as a Blender import is.
use super::*;

pub(super) fn import(s: &mut Session, p: &Value) -> Result<Value> {
    let args: params::MeshImport = parse(p)?;
    blend::bounded(&args.path, "choose a bounded mesh file path")?;
    let kind = solidcraft_io::form_mesh::kind(&args.path).ok_or_else(|| EngineError::Other("choose an OBJ, STL or 3MF file".into()))?;
    let mm_per_unit = match &args.units {
        None => 1.0,
        Some(_) if kind == "3mf" => return Err(EngineError::Other("`units` applies to STL and OBJ files only: a 3MF file states its own".into())),
        Some(units) => solidcraft_doc::point_cloud::unit_scale(&units.0).ok_or_else(|| EngineError::Other(format!("unknown unit `{}`", units.0)))?,
    };
    // The meshes named are picked before they are converted ([`solidcraft_io::form_mesh::read`]).
    blend::stage(s, args.path.clone(), &args.objects, solidcraft_io::form_mesh::MAX_FORM_MESH_BYTES, "no supported control cages", |bytes| {
        solidcraft_io::form_mesh::read(bytes, &args.path, mm_per_unit, &args.objects).map_err(|e| EngineError::Other(e.to_string()))
    })
}
