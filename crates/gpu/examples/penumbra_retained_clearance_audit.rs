//! Audit the runtime clearance predicate on privately staged Float32 triangles.
//! Does not admit an image job, change geometry, or claim application capture.
#[path = "../src/wavefront/closed_mesh.rs"]
#[allow(dead_code)]
mod closed_mesh;
#[path = "../src/wavefront/optical_components.rs"]
mod optical_components;
#[path = "../src/wavefront/retained_separation.rs"]
#[allow(dead_code)]
mod retained_separation;
mod core {
    pub(super) type V3 = [f32; 3];
}

use optical_components::Triangle as Retained;
use retained_separation::{SeparationBudget, certify_pair, clearance_if_close};
use solidcraft_kernel_api::Vec3;
use solidcraft_render::job::{CancelToken, ErrorCode, JobError};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
};

// The standalone example shares pair and clearance code. These never enter the
// runtime validate() entrypoint, which requires the renderer's packed records.
#[allow(dead_code)]
struct Triangle {
    occurrence: u32,
    vertices: [[f32; 3]; 3],
}
#[allow(dead_code)]
struct OpticalVolume {
    body: usize,
    mesh: bool,
}
fn scene_error(message: &str) -> JobError {
    JobError::new(ErrorCode::InvalidScene, message)
}

type Bounds = ([f64; 3], [f64; 3]);
struct Body {
    id: String,
    glass: bool,
    triangles: Vec<Retained>,
    bounds: Bounds,
}
fn load(p: &Path) -> Result<(Vec<Retained>, Bounds), Box<dyn Error>> {
    let len = fs::metadata(p)?.len();
    if !(44..=8 + 100_000 * 36).contains(&len) || !(len - 8).is_multiple_of(36) {
        return Err("invalid size for private retained triangle payload".into());
    }
    let bytes = fs::read(p)?;
    if bytes.get(..8) != Some(b"PENCERT1") || bytes.len() as u64 != len {
        return Err("invalid or changing private retained triangle payload".into());
    }
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let mut tris = Vec::with_capacity((bytes.len() - 8) / 36);
    for tri in bytes[8..].chunks_exact(36) {
        let t: Retained = std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                let at = (i * 3 + j) * 4;
                f32::from_le_bytes(tri[at..at + 4].try_into().unwrap()) as f64
            })
        });
        for p in t {
            for (k, v) in p.into_iter().enumerate() {
                if !v.is_finite() || v.abs() > 8192.0 {
                    return Err("retained capture outside finite audit domain".into());
                }
                lo[k] = lo[k].min(v);
                hi[k] = hi[k].max(v);
            }
        }
        tris.push(t);
    }
    Ok((tris, (lo, hi)))
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let p = PathBuf::from(
        args.next()
            .ok_or("usage: penumbra_retained_clearance_audit PRIVATE_DIRECTORY")?,
    );
    if args.next().is_some() {
        return Err("expected one private directory".into());
    }
    let manifest = p.join("private-retained-manifest.txt");
    if fs::metadata(&manifest)?.len() > 64 * 1024 {
        return Err("manifest too large".into());
    }
    let mut bodies = Vec::<Body>::new();
    let mut tri_count = 0;
    for line in fs::read_to_string(manifest)?.lines() {
        let (kind, name) = line.split_once(' ').ok_or("expected role and basename")?;
        if bodies.len() == 1024
            || !matches!(kind, "glass" | "opaque")
            || name.len() > 32
            || !name.ends_with(".world32")
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.'))
            || bodies.iter().any(|b| b.id == name)
        {
            return Err("invalid private capture manifest".into());
        }
        let (triangles, bounds) = load(&p.join(name))?;
        tri_count += triangles.len();
        if tri_count > 2_000_000 {
            return Err("private capture triangle limit".into());
        }
        bodies.push(Body {
            id: name.into(),
            glass: kind == "glass",
            triangles,
            bounds,
        });
    }
    let cancel = CancelToken::default();
    let mut certified = vec![false; bodies.len()];
    let mut n_glass = 0;
    for (i, b) in bodies.iter().enumerate().filter(|(_, body)| body.glass) {
        n_glass += 1;
        if n_glass > 64 {
            return Err("private capture optical body limit".into());
        }
        let v: Vec<_> = b
            .triangles
            .iter()
            .map(|t| t.map(|p| Vec3::new(p[0], p[1], p[2])))
            .collect();
        let status = closed_mesh::certify_placed_optical_shell(&v, &cancel);
        certified[i] = status.is_ok();
        println!(
            "shell\t{}\t{}\t{}\t{}",
            b.id,
            b.triangles.len(),
            certified[i],
            status.err().map(|e| e.message).unwrap_or_default()
        );
    }
    if n_glass == 0 {
        return Err("no optical bodies in the capture".into());
    }
    let mut n_candidates = 0;
    let mut budget = SeparationBudget::default();
    let (query_limit, membership_limit) = budget.remaining();
    for (i, a) in bodies.iter().enumerate().filter(|(_, body)| body.glass) {
        for (j, b) in bodies.iter().enumerate() {
            if i == j || (b.glass && j < i) {
                continue;
            }
            let Some(clearance) = clearance_if_close(a.bounds, b.bounds) else {
                continue;
            };
            n_candidates += 1;
            if n_candidates > 4096 {
                return Err("private capture pair limit".into());
            }
            let (before_queries, before_membership) = budget.remaining();
            let verdict = if certified[i] && (!b.glass || certified[j]) {
                match certify_pair(
                    &a.triangles,
                    &b.triangles,
                    b.glass,
                    clearance,
                    &mut budget,
                    &cancel,
                ) {
                    Ok(()) => "certified".into(),
                    Err(e) => e.message,
                }
            } else {
                "uncertified closed shell".into()
            };
            let (queries_left, membership_left) = budget.remaining();
            println!(
                "pair\t{}\t{}\t{:0.9}\t{}\t{}\t{}",
                a.id,
                b.id,
                clearance,
                before_queries - queries_left,
                verdict,
                before_membership - membership_left
            );
        }
    }
    let (queries_left, membership_left) = budget.remaining();
    println!(
        "summary\t{}\t{}\t{}\t{}\t{}\t{}",
        bodies.len(),
        tri_count,
        n_glass,
        n_candidates,
        query_limit - queries_left,
        membership_limit - membership_left
    );
    Ok(())
}
