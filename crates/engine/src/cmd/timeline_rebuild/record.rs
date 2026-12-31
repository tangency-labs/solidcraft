//! Where the body of a rebuild is from and how it is told from another (#37827).

use cad_geom::shell::Shell;
use cad_geom::turned::{Shape, Triangles};
use cad_values::Vec3;
use sha2::{Digest, Sha256};
use solidcraft_doc::{FeatureKind, ModelBody};

use crate::Session;
use crate::schema::timeline_rebuild::{MeshRegion, SourceRecord};

/// Of every face's surface, area and edges where they are, or of a mesh's triangles: to a
/// millionth of a millimetre, so the same body read again has the same.
pub(super) fn digest(shell: &Shell, mesh: Option<&Triangles>) -> String {
    let mut of = Sha256::new();
    // Beyond any design's size the cast stops at the ends of the range.
    let mut put = |v: f64| of.update(((v * 1e6).round() as i64).to_le_bytes());
    let at = |put: &mut dyn FnMut(f64), p: Vec3| [p.x, p.y, p.z].into_iter().for_each(put);
    if let Some(mesh) = mesh {
        mesh.corners.iter().for_each(|p| at(&mut put, *p));
        mesh.sides.iter().flatten().for_each(|i| put(f64::from(*i)));
    } else {
        for f in &shell.faces {
            // How it is written down is not the body's: a plane's point may be any on it.
            let (kind, sizes) = match f.shape {
                Shape::Plane { normal, .. } => (1.0, vec![normal.x, normal.y, normal.z]),
                Shape::Cylinder { radius, .. } => (2.0, vec![radius]),
                Shape::Cone { apex, half_angle, .. } => (3.0, vec![apex.x, apex.y, apex.z, half_angle]),
                Shape::Sphere { centre, radius, .. } => (4.0, vec![centre.x, centre.y, centre.z, radius]),
                Shape::Torus { centre, major, minor, .. } => (5.0, vec![centre.x, centre.y, centre.z, major, minor]),
                Shape::Other => (0.0, Vec::new()),
            };
            put(kind);
            sizes.into_iter().for_each(&mut put);
            put((f.area * 1e3).round() / 1e3);
            f.rim.iter().for_each(|p| at(&mut put, *p));
        }
    }
    of.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// Runs of numbers one after the other, as from and to.
fn runs(of: &[usize]) -> Vec<[usize; 2]> {
    let mut out: Vec<[usize; 2]> = Vec::new();
    for &i in of {
        match out.last_mut() {
            Some([_, to]) if *to + 1 == i => *to = i,
            _ => out.push([i, i]),
        }
    }
    out
}

/// The body in its design.
pub(super) fn record(s: &Session, body: &ModelBody, shell: &Shell, mesh: Option<&Triangles>, tol: f64) -> SourceRecord {
    let doc = &s.doc;
    let feature = doc.feature(body.feature);
    let file = feature.and_then(|f| match &f.kind {
        // Its name only: where it was on a disk is nobody else's concern.
        FeatureKind::Import { file, .. } => file.rsplit(['/', '\\']).next().map(str::to_owned).filter(|f| !f.is_empty()),
        _ => None,
    });
    let mut occurrence = Vec::new();
    let mut at = doc.model_body_component(body);
    // A component tree is no deeper than it has components.
    for _ in 0..=doc.components.len() {
        let Some(c) = doc.components.iter().find(|c| c.id == at && at != 0) else { break };
        occurrence.insert(0, c.name.clone());
        at = c.parent;
    }
    let regions = mesh.map(|m| shell.regions(m, tol)).unwrap_or_default();
    let one = |(face, r): (usize, &cad_geom::shell::Region)| MeshRegion { face, triangles: runs(&r.triangles), rms_mm: r.rms, max_mm: r.most };
    SourceRecord {
        design: doc.name.clone(),
        file,
        feature: feature.map(|f| f.name.clone()),
        occurrence,
        units: doc.units.clone(),
        transform: *body.source_transform,
        digest: digest(shell, mesh),
        faces: if mesh.is_some() { Vec::new() } else { solidcraft_doc::naming::face_names(body).to_vec() },
        regions: regions.iter().enumerate().map(one).collect(),
    }
}
