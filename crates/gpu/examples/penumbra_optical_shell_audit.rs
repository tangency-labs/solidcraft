//! Audit retained, individually recentered optical meshes; never starts a render.
use solidcraft_gpu::wavefront::{OpticalShellAudit, audit_optical_shell};
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    job::{CancelToken, ErrorCode},
    optical_boundary::forbidden_contact,
};
use std::{error::Error, fs, path::Path, time::Instant};
type P = [f32; 3];
type Triangle = [P; 3];
fn divide(mesh: &[Triangle]) -> Vec<Triangle> {
    let mid = |a: P, b: P| std::array::from_fn(|k| (a[k] + b[k]) * 0.5);
    mesh.iter()
        .flat_map(|&[a, b, c]| {
            let (ab, bc, ca) = (mid(a, b), mid(b, c), mid(c, a));
            [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]
        })
        .collect()
}
fn synthetic() -> Result<OpticalShellAudit, Box<dyn Error>> {
    let p = [[0., 0., 0.], [8., 0., 0.], [0., 8., 0.], [0., 0., 8.]];
    let mut m: Vec<_> = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]
        .map(|t| t.map(|i| p[i]))
        .to_vec();
    for _ in 0..7 {
        m = divide(&m);
    }
    let c = CancelToken::default();
    let audit = audit_optical_shell(&m, [-9., 2., 3.], [0.; 3], [8.; 3], &c)?;
    assert_eq!(audit.triangles, 65_536);
    assert_eq!(audit.exact_plane_count, Some(4));
    assert!(!audit.used_robust_plane_fallback);
    assert!((audit.positive_volume_mm3 - 512. / 6.).abs() < 1e-10);
    assert!(audit.exact_pair_tests < m.len() * 10);
    let mut small = divide(&[
        [p[0], p[2], p[1]],
        [p[0], p[1], p[3]],
        [p[0], p[3], p[2]],
        [p[1], p[2], p[3]],
    ]);
    small[0].swap(1, 2);
    assert!(
        audit_optical_shell(&small, [-9., 2., 3.], [0.; 3], [8.; 3], &c)
            .unwrap_err()
            .message
            .contains("winding")
    );
    assert!(audit_optical_shell(&m, [f32::NAN; 3], [0.; 3], [8.; 3], &c).is_err());
    c.cancel();
    assert_eq!(
        audit_optical_shell(&m, [-9., 2., 3.], [0.; 3], [8.; 3], &c)
            .unwrap_err()
            .code,
        ErrorCode::Cancelled
    );
    Ok(audit)
}
fn load(path: &Path) -> Result<Vec<Triangle>, Box<dyn Error>> {
    if fs::metadata(path)?.len() > 3_600_008 {
        return Err("audit payload exceeds 100000 triangles".into());
    }
    let bytes = fs::read(path)?;
    if bytes.get(..8) != Some(b"PENCERT1") || !(bytes.len() - 8).is_multiple_of(36) {
        return Err("invalid audit input".into());
    }
    let tris = bytes[8..]
        .chunks_exact(36)
        .map(|t| {
            std::array::from_fn(|i| {
                std::array::from_fn(|j| {
                    let p = (i * 3 + j) * 4;
                    f32::from_le_bytes(t[p..p + 4].try_into().unwrap())
                })
            })
        })
        .collect();
    Ok(tris)
}
// Independent O(n²) check on the original f64 blob coordinates, with
// no search structure, camera rebase, or conversion to retained f32.
fn witness64(path: &Path) -> Result<(), Box<dyn Error>> {
    if fs::metadata(path)?.len() > 8 + 128 * 72 {
        return Err("only a small original witness is accepted".into());
    }
    let bytes = fs::read(path)?;
    if bytes.get(..8) != Some(b"PENWIT01") || !(bytes.len() - 8).is_multiple_of(72) {
        return Err("invalid original witness header".into());
    }
    let tris = bytes[8..]
        .chunks_exact(72)
        .map(|t| {
            std::array::from_fn(|i| {
                let q = |j: usize| {
                    let a = (i * 3 + j) * 8;
                    f64::from_le_bytes(t[a..a + 8].try_into().unwrap())
                };
                Vec3::new(q(0), q(1), q(2))
            })
        })
        .collect::<Vec<_>>();
    let mut contact = None;
    'outer: for (i, &a) in tris.iter().enumerate() {
        for (j, &b) in tris[..i].iter().enumerate() {
            if forbidden_contact(a, b, true) {
                contact = Some([j, i]);
                break 'outer;
            }
        }
    }
    println!("original_f64_bruteforce {:?} ({})", contact, tris.len());
    Ok(())
}
fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() == 2 && args[0] == "--witness" {
        return witness64(Path::new(&args[1]));
    }
    if args.len() != 1 {
        return Err("usage: penumbra_optical_shell_audit --synthetic|DIRECTORY".into());
    }
    if args[0] == "--synthetic" {
        let a = synthetic()?;
        println!(
            "synthetic\t{}\t{}\t{}\t{}\t{}\t{}",
            a.triangles,
            a.positive_volume_mm3,
            a.exact_plane_count.unwrap(),
            a.contact_index_bytes,
            a.query_steps,
            a.exact_pair_tests
        );
        return Ok(());
    }
    let mut files = fs::read_dir(&args[0])?.collect::<Result<Vec<_>, _>>()?;
    files.sort_by_key(|e| e.file_name());
    for file in files
        .iter()
        .filter(|e| e.path().extension().is_some_and(|s| s == "tri"))
    {
        let input = load(&file.path())?;
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for p in input.iter().flatten() {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let eye = [lo[0] - 10., 0., 0.];
        let label = file.file_name();
        let now = Instant::now();
        match audit_optical_shell(&input, eye, lo, hi, &CancelToken::default()) {
            Ok(a) => println!(
                "{}\tpass\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                label.to_string_lossy(),
                a.triangles,
                a.exact_plane_count
                    .map_or(String::from("none"), |n| n.to_string()),
                a.contact_index_bytes,
                a.query_steps,
                a.exact_pair_tests,
                now.elapsed().as_millis(),
                a.used_robust_plane_fallback
            ),
            Err(e) => println!(
                "{}\trefused\t{}\t{:?}\t{}",
                label.to_string_lossy(),
                input.len(),
                e.code,
                e.message
            ),
        }
    }
    Ok(())
}
