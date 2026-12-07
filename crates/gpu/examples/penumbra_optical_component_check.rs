//! Classifies every exact-vertex connected component after a separate surface-contact audit.
#[path = "../src/wavefront/optical_components.rs"]
mod optical_components;
mod core { pub(super) type V3=[f32;3]; }
#[allow(dead_code)]
#[path = "../src/wavefront/closed_mesh.rs"]
mod closed_mesh;
use solidcraft_kernel_api::Vec3;
use optical_components::{MembershipBudget, Triangle, component_membership};
use solidcraft_render::job::CancelToken;
use std::{error::Error, fs, path::Path};

fn payload(path: &Path) -> Result<(bool, Vec<Triangle>), Box<dyn Error>> {
    if fs::metadata(path)?.len() > 8 + 100_000 * 72 {
        return Err("diagnostic input exceeds triangle limit".into());
    }
    let bytes = fs::read(path)?;
    let (packed, coefficient) = match bytes.get(..8) {
        Some(b"PENCERT1") => (true, 4),
        Some(b"PENWIT01") => (false, 8),
        _ => return Err("invalid diagnostic header".into()),
    };
    let stride = coefficient * 9;
    if !(bytes.len() - 8).is_multiple_of(stride)
        || bytes.len() == 8
        || (bytes.len() - 8) / stride > 100_000
    {
        return Err("invalid diagnostic payload".into());
    }
    let mesh = bytes[8..]
        .chunks_exact(stride)
        .map(|t| {
            std::array::from_fn(|i| {
                std::array::from_fn(|j| {
                    let k = (i * 3 + j) * coefficient;
                    if packed {
                        f64::from(f32::from_le_bytes(t[k..k + 4].try_into().unwrap()))
                    } else {
                        f64::from_le_bytes(t[k..k + 8].try_into().unwrap())
                    }
                })
            })
        })
        .collect();
    Ok((packed, mesh))
}

fn main() -> Result<(), Box<dyn Error>> {
    let a: Vec<_> = std::env::args_os().skip(1).collect();
    if a.len() != 2 {
        return Err("usage: penumbra_optical_component_check GLASS SUBJECT".into());
    }
    if a[0]=="--certify-shell" {
        let (_,shell)=payload(Path::new(&a[1]))?;
        let world:Vec<_>=shell.into_iter().map(|t|t.map(|p|Vec3::new(p[0],p[1],p[2]))).collect();
        match closed_mesh::certify_placed_optical_shell(&world,&CancelToken::default()) {
            Ok(())=>println!("certified"),
            Err(e)=>println!("refused: {e}"),
        }
        return Ok(());
    }
    let (width, shell) = payload(Path::new(&a[0]))?;
    let (other_width, subject) = payload(Path::new(&a[1]))?;
    if width != other_width {
        return Err("precision must match between meshes".into());
    }
    let result = component_membership(&shell, &subject, &mut MembershipBudget::default(), &CancelToken::default())?;
    println!(
        "{}\t{}\t{}\t{}\t{}",
        if width { "f32" } else { "f64" },
        result.outside,
        result.inside,
        result.unresolved,
        result.visits
    );
    Ok(())
}
