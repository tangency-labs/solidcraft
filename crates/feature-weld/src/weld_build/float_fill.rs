//! A floating weld's section filled as asked: a groove's cap and root bead (B27-U6) and a fillet's face
//! in two halves (B27-U7), as the same welds have them on parts. What does not fit is as high as fits,
//! and the user told.
use cad_values::{Region2, Vec2};

use super::{WeldNotice, lying};
use crate::weld_fillet::{FilletFace, FilletSize};

/// `region`, a fillet's section with a flat face from toe to toe (`toes`) between `legs` at `angle`, its root at
/// the origin and one leg along y = 0, with each half's own of `faces`: toes, legs and faces with the user's
/// first half first. A half that does not fit is lowered, in words for the user; the faces as laid. A convex one does not
/// hang over its side past the toe, as it does not on parts that touch (W559). `None` where one still passes a toe.
pub(crate) fn in_halves(
    region: &Region2,
    toes: [Vec2; 2],
    legs: [f64; 2],
    angle: f64,
    faces: [FilletFace; 2],
) -> (Option<Region2>, [FilletFace; 2], Vec<String>) {
    let mut told = Vec::new();
    let square = std::f64::consts::FRAC_PI_2;
    let stands = |k: usize, height: f64| cad_geom::crowned_face::toe_angles(legs, angle, height, 0.5).is_some_and(|at| at[k] >= square);
    let faces = halves_lowered(FilletSize::Legs(legs), angle, faces, stands, &mut told);
    let laid = if faces == [FilletFace::Flat; 2] { Some(region.clone()) } else { lying::halved(region, toes, faces, Vec2::ZERO, 0.0) };
    (laid, faces, told.iter().filter_map(WeldNotice::text).collect())
}

/// The two halves' `faces` of a fillet of `size` between legs at `angle`, each at most a little less than what fits
/// its half of the face, as on parts ([`super::halves_to_fit`]).
pub(super) fn halves_that_fit(size: FilletSize, angle: f64, faces: [FilletFace; 2], notices: &mut Vec<WeldNotice>) -> [FilletFace; 2] {
    halves_lowered(size, angle, faces, |_, _| true, notices)
}

/// [`halves_that_fit`], a convex half (0 or 1) no higher than `stands` allows as well.
fn halves_lowered(
    size: FilletSize,
    angle: f64,
    faces: [FilletFace; 2],
    stands: impl Fn(usize, f64) -> bool,
    notices: &mut Vec<WeldNotice>,
) -> [FilletFace; 2] {
    let part = |face: FilletFace, share: f64| match face {
        FilletFace::Convex { height } => FilletFace::Convex { height: height * share },
        FilletFace::Concave { depth } => FilletFace::Concave { depth: depth * share },
        FilletFace::Flat => FilletFace::Flat,
    };
    let mut out = faces;
    for (k, half) in ["first", "second"].into_iter().enumerate() {
        let fits = |share: f64| {
            let mut alone = [FilletFace::Flat; 2];
            alone[k] = part(faces[k], share);
            lying::legs_of_halves(size, angle, alone).is_some() && !matches!(alone[k], FilletFace::Convex { height } if !stands(k, height))
        };
        if fits(1.0) {
            continue;
        }
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..40 {
            let middle = (low + high) / 2.0;
            *(if fits(middle) { &mut low } else { &mut high }) = middle;
        }
        out[k] = part(faces[k], 0.98 * low);
        let told = match (faces[k], out[k]) {
            (FilletFace::Convex { height: asked }, FilletFace::Convex { height: used }) => Some(("convex", "high", asked, used)),
            (FilletFace::Concave { depth: asked }, FilletFace::Concave { depth: used }) => Some(("concave", "deep", asked, used)),
            _ => None,
        };
        notices.extend(told.map(|(shape, by, asked, used)| {
            WeldNotice::Curved(format!(
                "The {half} half's {shape} face, {asked:.2} mm {by}, does not fit on this narrow weld: it is drawn {used:.2} mm {by}, the most that fits."
            ))
        }));
        // (on a side its flat face hangs over already, none fits)
        if low <= 0.0 {
            out[k] = FilletFace::Flat;
        }
    }
    out
}
