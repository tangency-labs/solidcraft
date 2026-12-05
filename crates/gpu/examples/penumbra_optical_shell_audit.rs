//! Audit retained, individually recentered optical meshes; never starts a render.
use solidcraft_geom::Vec3Geom;
use solidcraft_gpu::wavefront::{OpticalShellAudit, audit_optical_shell};
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    job::{CancelToken, ErrorCode},
    optical_boundary::{ContactIndex, forbidden_contact},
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
    let tet = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]
        .map(|f| f.map(|i| Vec3::new(p[i][0] as f64, p[i][1] as f64, p[i][2] as f64)));
    assert!((winding_at(&tet, Vec3::new(1., 1., 1.)).unwrap().abs() - 1.).abs() < 1e-12);
    assert!(winding_at(&tet, Vec3::new(-1., 1., 1.)).unwrap().abs() < 1e-12);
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
// Diagnostic size for an already-known contact. Bound the intersection
// by independently clipping each triangle to the other triangle's plane.
fn crossing_length(a: [Vec3; 3], b: [Vec3; 3]) -> Option<f64> {
    let n = |t: [Vec3; 3]| (t[1] - t[0]).cross(t[2] - t[0]);
    let line = n(a).cross(n(b)).normalized()?;
    let section = |poly: [Vec3; 3], plane: [Vec3; 3]| {
        let d = poly.map(|p| (p - plane[0]).dot(n(plane)));
        let mut points = Vec::new();
        for (i, j) in [(0, 1), (1, 2), (2, 0)] {
            if (d[i] < 0. && d[j] > 0.) || (d[i] > 0. && d[j] < 0.) {
                let t = d[i] / (d[i] - d[j]);
                points.push((poly[i] + (poly[j] - poly[i]) * t).dot(line));
            }
        }
        let [x, y] = points.as_slice() else {
            return None;
        };
        Some((x.min(*y), x.max(*y)))
    };
    let ((a0, a1), (b0, b1)) = (section(a, b)?, section(b, a)?);
    Some((a1.min(b1) - a0.max(b0)).max(0.0))
}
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
    if let Some([a, b]) = contact {
        if let Some(length) = crossing_length(tris[a], tris[b]) {
            println!("clipped_crossing_length_mm {length:.12}");
        }
    }
    Ok(())
}
// Distinct shell surfaces: unlike self-contact, sharing even one exact
// endpoint is physical contact here. This does not classify containment.
fn winding_at(shell: &[[Vec3; 3]], point: Vec3) -> Option<f64> {
    let (mut sum, mut carry) = (0.0, 0.0);
    for &tri in shell {
        let [a, b, c] = tri.map(|p| p - point);
        let [la, lb, lc] = [a.len(), b.len(), c.len()];
        if [la, lb, lc].into_iter().any(|d| d == 0.0 || !d.is_finite()) {
            return None;
        }
        let denominator = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
        let omega = 2.0 * a.dot(b.cross(c)).atan2(denominator);
        if !omega.is_finite() {
            return None;
        }
        let delta = omega - carry;
        let next = sum + delta;
        carry = (next - sum) - delta;
        sum = next;
    }
    Some(sum / (4.0 * std::f64::consts::PI))
}
fn containment_witness(subject: &[[Vec3; 3]], boundary: &[[Vec3; 3]]) -> (&'static str, f64) {
    let mut result = None;
    let mut max_residual = 0.0_f64;
    for i in [0, subject.len() / 2, subject.len() - 1] {
        let [a, b, c] = subject[i];
        let Some(w) = winding_at(boundary, (a + b + c) * (1. / 3.)) else {
            return ("uncertain", max_residual);
        };
        let magnitude = w.abs();
        let class = if magnitude < 1e-6 {
            "outside"
        } else if (1.0 - magnitude).abs() < 1e-6 {
            "inside"
        } else {
            return ("uncertain", max_residual);
        };
        max_residual = max_residual.max((magnitude - magnitude.round()).abs());
        if result.is_some_and(|p| p != class) {
            return ("uncertain", max_residual);
        }
        result = Some(class);
    }
    (result.unwrap_or("uncertain"), max_residual)
}
#[path = "penumbra_contact_geometry/contact_geometry.rs"]
mod contact_geometry;
#[path = "penumbra_contact_geometry/contact_reference.rs"]
mod contact_reference;

fn pair(paths: [&Path; 2], packed: bool, classify_all: bool) -> Result<(), Box<dyn Error>> {
    fn world(p: &Path, packed: bool) -> Result<Vec<[Vec3; 3]>, Box<dyn Error>> {
        if packed {
            return Ok(load(p)?
                .into_iter()
                .map(|t| t.map(|q| Vec3::new(q[0].into(), q[1].into(), q[2].into())))
                .collect());
        }
        let count = fs::metadata(p)?.len();
        if count > 8 + 100_000 * 72 {
            return Err("world pair payload exceeds face cap".into());
        }
        let b = fs::read(p)?;
        if b.get(..8) != Some(b"PENWIT01") || !(b.len() - 8).is_multiple_of(72) {
            return Err("invalid world pair payload".into());
        }
        Ok(b[8..]
            .chunks_exact(72)
            .map(|t| {
                std::array::from_fn(|i| {
                    let at = |j| {
                        let a = (i * 3 + j) * 8;
                        f64::from_le_bytes(t[a..a + 8].try_into().unwrap())
                    };
                    Vec3::new(at(0), at(1), at(2))
                })
            })
            .collect())
    }
    let (a, b) = (world(paths[0], packed)?, world(paths[1], packed)?);
    if a.is_empty() || b.is_empty() {
        return Err("empty world pair".into());
    }
    if classify_all && a.iter().chain(&b).flatten().flat_map(|p| [p.x,p.y,p.z])
        .any(|v| !v.is_finite() || v.abs()>1e12 || (v!=0. && v.abs()<2.0_f64.powi(-128))) {
        return Err("inter-body classification input outside exact predicate domain".into());
    }
    if classify_all && a.iter().chain(&b).any(|&t| !contact_geometry::nondegenerate(t)) {
        return Err("inter-body classification requires nondegenerate retained primitives".into());
    }
    let cancel = CancelToken::default();
    let mut index = ContactIndex::new(b.len())?;
    let mut ready = false;
    for _ in 0..b.len() * 32 + 64 {
        if index.step(|i| b.get(i).copied(), &cancel)? {
            ready = true;
            break;
        }
    }
    if !ready {
        return Err("pair index build budget exceeded".into());
    }
    let mut visits = 0usize;
    let mut tested = 0usize;
    let mut contact = None;
    let mut subclasses = [0usize;4];
    'all: for (i, &t) in a.iter().enumerate() {
        let mut query = index.query(t)?;
        loop {
            visits += 1;
            if visits > 80_000_000 {
                return Err("pair search budget exceeded".into());
            }
            let Some(entry) = index.query_step(&mut query, &cancel)? else {
                break;
            };
            let Some(j) = entry else {
                continue;
            };
            tested += 1;
            if classify_all {
                use contact_geometry::Contact;
                let kind = match contact_geometry::classify(t, b[j]) {
                    Contact::None => continue,
                    Contact::Transverse => 0,
                    Contact::CoplanarArea => 1,
                    Contact::CoplanarBoundary => 2,
                    Contact::BoundaryOrUnresolved => 3,
                };
                subclasses[kind] += 1;
                contact.get_or_insert([i,j]);
            } else if forbidden_contact(t, b[j], false) {
                contact = Some([i, j]);
                break 'all;
            }
        }
    }
    println!(
        "pair\t{}\t{}\t{}\t{}\t{}\t{:?}",
        if packed { "f32" } else { "f64" },
        a.len(),
        b.len(),
        visits,
        tested,
        contact
    );
    if classify_all {
        println!("contact_classes\t{}\t{}\t{}\t{}",subclasses[0],subclasses[1],subclasses[2],subclasses[3]);
        let bounds = |mesh: &[[Vec3; 3]]| {
            let mut lo = [f64::INFINITY; 3];
            let mut hi = [f64::NEG_INFINITY; 3];
            for v in mesh.iter().flatten() {
                for (i,c) in [v.x,v.y,v.z].into_iter().enumerate() {
                    lo[i]=lo[i].min(c);
                    hi[i]=hi[i].max(c);
                }
            }
            (lo,hi)
        };
        let (alo,ahi)=bounds(&a);
        let (blo,bhi)=bounds(&b);
        let same_support=(0..3).filter(|&i| ahi[i]==blo[i] || bhi[i]==alo[i]).count();
        println!("support_plane_matches\t{same_support}");
    }
    if contact.is_none() {
        let (ab, res_ab) = containment_witness(&a, &b);
        let (ba, res_ba) = containment_witness(&b, &a);
        println!("containment_witness\t{ab}\t{ba}\t{res_ab:e}\t{res_ba:e}");
    }
    Ok(())
}
fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() == 3
        && [
            std::ffi::OsStr::new("--pair-f32"),
            std::ffi::OsStr::new("--pair-f64"),
            std::ffi::OsStr::new("--classify-contact-f32"),
            std::ffi::OsStr::new("--classify-contact-f64"),
        ]
        .contains(&args[0].as_os_str())
    {
        return pair(
            [Path::new(&args[1]), Path::new(&args[2])],
            args[0] == "--pair-f32" || args[0] == "--classify-contact-f32",
            args[0] == "--classify-contact-f32" || args[0] == "--classify-contact-f64",
        );
    }
    if args.len() == 1 && args[0] == "--opaque-contact-reference" {
        let v = contact_reference::reference_control();
        println!("opaque_contact_reference\t{}\t{}\t{}",v[0],v[1],v[2]);
        let v = contact_reference::bonded_reference_control();
        println!("bonded_contact_reference\t{}\t{}\t{}",v[0],v[1],v[2]);
        return Ok(());
    }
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
