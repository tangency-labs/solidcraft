//! Private proof of ordered world geometry at native saved-design extraction.
//! Redirect stdout to a user-private report. This runs no renderer and exports no vertices.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use solidcraft_engine::{Session, geom::Mesh, io, product_scene};
use std::collections::BTreeSet;
use std::error::Error;
use std::fs::{File, symlink_metadata};
use std::io::{BufReader, Read};
use std::path::Path;
use std::sync::Arc;

const SCHEME: &str = "Penumbra/ordered-world-facets/f64le/v1";
const ARCHIVE_MAX: u64 = 256 << 20;
const TRIANGLE_MAX: usize = 2_000_000;
const VERTEX_MAX: usize = 6_000_000;
type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8] = b"0123456789abcdef";
    let mut result = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        result.push(char::from(HEX[usize::from(byte >> 4)]));
        result.push(char::from(HEX[usize::from(byte & 15)]));
    }
    result
}

fn read_archive(path: &Path) -> Result<Vec<u8>> {
    if !symlink_metadata(path)?.is_file() {
        return Err("design archive must be a regular file".into());
    }
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    if len == 0 || len > ARCHIVE_MAX {
        return Err("design archive length exceeds its capture budget".into());
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len as usize)?;
    BufReader::new(file).take(len + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != len {
        return Err("design archive length changed during capture".into());
    }
    Ok(bytes)
}

fn ordered_digest(mesh: &Mesh) -> Result<String> {
    let count = mesh.triangles.len();
    if count == 0 || count > TRIANGLE_MAX || mesh.positions.len() > VERTEX_MAX {
        return Err("world mesh exceeds its digest bounds".into());
    }
    let mut h = Sha256::new();
    h.update(SCHEME);
    h.update([0]);
    h.update((count as u64).to_le_bytes());
    for facet in &mesh.triangles {
        let mut bytes = [0; 72];
        for (corner, &vertex) in facet.iter().enumerate() {
            let p = mesh
                .positions
                .get(vertex as usize)
                .ok_or("world facet index is out of bounds")?;
            for (dim, v) in [p.x, p.y, p.z].into_iter().enumerate() {
                if !v.is_finite() {
                    return Err("world facet has a non-finite coordinate".into());
                }
                let v = if v == 0.0 { 0.0 } else { v };
                let byte = 8 * (3 * corner + dim);
                bytes[byte..byte + 8].copy_from_slice(&v.to_le_bytes());
            }
        }
        h.update(bytes);
    }
    Ok(hex(&h.finalize()))
}

// Separate from ordered XYZ: imported normal and face-index identity does
// not attest actual materials or later GPU normal quantization.
fn shading_channels_digest(mesh: &Mesh) -> Result<String> {
    let mut h = Sha256::new();
    h.update(b"Penumbra/world-facet-corner-normals-and-face-ids/f64le/v1\0");
    h.update((mesh.triangles.len() as u64).to_le_bytes());
    for (i, facet) in mesh.triangles.iter().enumerate() {
        let face = mesh.tri_face.get(i);
        h.update([u8::from(face.is_some())]);
        if let Some(face) = face {
            h.update(face.to_le_bytes());
        }
        for &vertex in facet {
            let normal = mesh.normals.get(vertex as usize);
            h.update([u8::from(normal.is_some())]);
            if let Some(n) = normal {
                for v in [n.x, n.y, n.z] {
                    if !v.is_finite() {
                        return Err("world facet has a non-finite shading normal".into());
                    }
                    h.update((if v == 0.0 { 0.0 } else { v }).to_le_bytes());
                }
            }
        }
    }
    Ok(hex(&h.finalize()))
}

fn capture(bytes: &[u8], shot_name: &str) -> Result<Value> {
    let mut session = Session::new(io::read_design(bytes)?);
    let doc = Arc::clone(&session.doc);
    let shot = session.execute("render.settings.get", &json!({"name":shot_name}))?;
    if shot["name"].as_str() != Some(shot_name) || !shot["setup"]["camera"].is_object() {
        return Err("saved shot reply has no matching resolved camera".into());
    }
    // Read stable target metadata and the native ProductMesh from the same
    // session; neither call may edit the document. No name-only fallback.
    let inventory = session.execute("render.scene", &json!({}))?;
    let scene = product_scene::extract(&session)?;
    let rows = inventory["bodies"]
        .as_array()
        .ok_or("missing native body inventory")?;
    if !Arc::ptr_eq(&doc, &session.doc) || rows.len() != scene.meshes.len() {
        return Err("native metadata and extraction do not describe the same document".into());
    }
    let mut total = 0usize;
    let mut targets = BTreeSet::new();
    let mut bodies = Vec::with_capacity(rows.len());
    for (i, (row, body)) in rows.iter().zip(&scene.meshes).enumerate() {
        let count = body.mesh.triangles.len();
        total = total
            .checked_add(count)
            .filter(|v| *v <= TRIANGLE_MAX)
            .ok_or("world capture exceeds its aggregate triangle budget")?;
        if row["ordinal"].as_u64() != Some(i as u64)
            || row["name"].as_str() != Some(body.name.as_str())
            || row["triangles"].as_u64() != Some(count as u64)
        {
            return Err("native body inventory ordering or geometry changed".into());
        }
        let target = &row["stable_target"];
        if !target.is_null()
            && (!target.is_object() || !targets.insert(serde_json::to_string(target)?))
        {
            return Err("native world capture has an invalid or repeated stable target".into());
        }
        bodies.push(json!({"ordinal":i,"stable_target":target,"triangles":count,
                           "world_f64_sha256":ordered_digest(&body.mesh)?,
                "shading_channels_sha256":shading_channels_digest(&body.mesh)?}));
    }
    // Keep the serializer's exact bytes so an independent consumer can
    // verify the digest without reproducing Rust's f64 JSON formatting.
    let setup_json = serde_json::to_string(&shot["setup"])?;
    let setup_sha256 = hex(&Sha256::digest(setup_json.as_bytes()));
    Ok(json!({
        "scope":"saved_product_scene_world_geometry_not_gpu_dispatch",
        "scheme":SCHEME,
        "archive_sha256":hex(&Sha256::digest(bytes)),
        "saved_shot":{"name":shot_name, "camera":shot["setup"]["camera"],
            "resolved_setup_sha256":setup_sha256, "resolved_setup_json":setup_json},
        "triangles":total,"stable_targets":targets.len(),"bodies":bodies
    }))
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 2 {
        return Err("usage: penumbra_world_capture SAVED_DESIGN SAVED_SHOT_NAME".into());
    }
    let bytes = read_archive(Path::new(&args[0]))?;
    let shot = args[1].to_str().ok_or("saved shot name must be UTF-8")?;
    let receipt = capture(&bytes, shot)?;
    serde_json::to_writer(std::io::stdout().lock(), &receipt)?;
    println!();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corner_normal_and_face_changes_are_distinct_from_xyz() {
        let mut mesh = Mesh {
            positions: [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]]
                .map(Into::into)
                .to_vec(),
            triangles: vec![[0, 1, 2]],
            normals: vec![[0., 0., 1.].into(); 3],
            tri_face: vec![1],
            ..Default::default()
        };
        let xyz = ordered_digest(&mesh).unwrap();
        let channels = shading_channels_digest(&mesh).unwrap();
        mesh.normals[1] = [0., 0.6, 0.8].into();
        assert_eq!(ordered_digest(&mesh).unwrap(), xyz);
        assert_ne!(shading_channels_digest(&mesh).unwrap(), channels);
        mesh.normals[1] = [0., 0., 1.].into();
        mesh.tri_face[0] = 2;
        assert_eq!(ordered_digest(&mesh).unwrap(), xyz);
        assert_ne!(shading_channels_digest(&mesh).unwrap(), channels);
    }
}
