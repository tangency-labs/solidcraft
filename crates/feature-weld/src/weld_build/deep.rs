//! How deep a fillet's penetration (s) may go before its root comes out at the back of a part: a plate
//! 12 mm thick holds no root 14 mm deep (B10-8). A size bigger than the parts allow gets the size that
//! fits, and the user is told (#24180, Fit).

use cad_geom::circle_points;
use cad_geom::det::DetMath as _;
use cad_geom::profile::Seg2Geom as _;
use solidcraft_kernel::api::Vec2;
use solidcraft_kernel::{Body, FaceSurface, face_surface};

use super::{
    WeldNotice, around_picks, arr, comes_out, dot, fillet_face, fillet_joints, fillet_size, joint_faces, picked, root_arc, thick_behind, vadd,
    vscale, vsub, vunit,
};
use crate::weld::WeldSettings;
use crate::weld_fillet::{FilletFace, FilletSize};

/// The settings `s` with its throat with penetration cut to the deepest whole tenth that every part of
/// its joints holds, and the notice that says so. `None` where the one asked fits, or there is none.
pub(super) fn held_in_parts(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(WeldSettings, WeldNotice)> {
    let &asked = s.size.get("s")?;
    let (size, face) = (fillet_size(s).ok()?, fillet_face(s));
    let joints = match s.all_around.then(|| around_picks(s, parts)).flatten() {
        Some(around) => around,
        None => fillet_joints(&picked(s, "line", parts).ok()?, parts).0,
    };
    // the least s of all, the part it is for, and that joint's legs and angle
    let mut least: Option<(f64, &str, [f64; 2], f64)> = None;
    for (pair, on) in joints.iter().filter_map(|pick| joint_faces(pick, parts)) {
        let angle = std::f64::consts::PI - dot(on[0].2, on[1].2).clamp(-1.0, 1.0).det_acos();
        let half = (angle / 2.0).det_cos();
        if half < 1e-6 {
            continue;
        }
        let legs = match (size, face) {
            (FilletSize::Legs(legs), _) => legs,
            (FilletSize::Throat(a), FilletFace::Concave { depth }) => [(a + depth) / half; 2],
            (FilletSize::Throat(a), _) => [a / half; 2],
        };
        for i in [0, 1] {
            let (part, surface, n) = on[i];
            let (name, body) = parts[part];
            let Some(thick) = thickness(body, surface, pair[i], n, on[1 - i].2) else { continue };
            let legs = [legs[i], legs[1 - i]];
            // (no root at that s, smaller than the throat or not to be drawn: nothing comes out)
            let holds = |deep: f64| root_depth(legs, angle, face, deep).is_none_or(|d| d <= thick + 1e-6);
            if holds(asked) {
                continue;
            }
            let (mut fits, mut past) = (0.0, asked);
            for _ in 0..50 {
                let middle = 0.5 * (fits + past);
                if holds(middle) {
                    fits = middle;
                } else {
                    past = middle;
                }
            }
            if least.is_none_or(|l| fits < l.0) {
                least = Some((fits, name, legs, angle));
            }
        }
    }
    let (fits, name, legs, angle) = least?;
    let fits = (10.0 * fits).floor() / 10.0;
    let mut held = s.clone();
    let built = if root_depth(legs, angle, face, fits).is_some() {
        held.size.insert("s".to_owned(), fits);
        format!("it is built {fits:.2} mm deep, the deepest that stays inside")
    } else {
        held.size.remove("s");
        "there is no room for any, and the weld is built without it".to_owned()
    };
    Some((held, WeldNotice::Curved(format!("A throat with penetration (s) of {asked:.2} mm would come out at the back of {name}: {built}."))))
}

/// How deep behind the face its first leg lies on the root of a fillet goes, `legs` long on faces at
/// `angle`, fused to the throat with penetration `deep` ([`root_arc`]). `None` where it has no root.
fn root_depth(legs: [f64; 2], angle: f64, face: FilletFace, deep: f64) -> Option<f64> {
    // the first face along x, the corner at the origin
    let corner = Vec2::new(0.0, 0.0);
    let (sin, cos) = angle.det_sin_cos();
    let (mut p, mut q) = (Vec2::new(legs[0], 0.0), Vec2::new(legs[1] * cos, legs[1] * sin));
    if circle_points::off_chord(p, q, corner)? < 0.0 {
        (p, q) = (q, p);
    }
    Some(-root_arc(p, q, corner, face, deep).ok()?.bounds().min.y)
}

/// How thick `body` is behind its face `face` (outward normal `n`) at `p`: read in from the face, farther
/// from the joint along the other face's normal `other` where the part is cut at a slant there, as
/// [`super::thinner_sheet`] reads it. A round bar or tube standing on the other part holds a root to its
/// axis at most, where the root turned round it meets itself.
pub(crate) fn thickness(body: &Body, face: usize, p: [f64; 3], n: [f64; 3], other: [f64; 3]) -> Option<f64> {
    const OFF: f64 = 0.05;
    let across = vunit(vsub(other, vscale(n, dot(other, n))))?;
    let (inside, back) = (vsub(p, vscale(n, OFF)), vscale(n, -1.0));
    let behind = |step: f64| {
        let (far, _, out) = comes_out(body, vadd(inside, vscale(across, step)), back)?;
        (dot(out, back) > 0.99).then_some(far + OFF)
    };
    let thick = [0.0, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0].into_iter().find_map(behind).or_else(|| thick_behind(body, inside, back, None))?;
    Some(match face_surface(body, face) {
        Some(FaceSurface::Cylinder { origin, radius, .. }) if dot(n, vsub(p, arr(origin))) > 0.0 => thick.min(radius),
        _ => thick,
    })
}
