//! A floating weld's section filled as asked: a groove's cap and root bead (B27-U6) and a fillet's face
//! in two halves (B27-U7), as the same welds have them on parts. What does not fit is as high as fits,
//! and the user told.
use cad_geom::det::DetMath;
use cad_values::{Loop2, Region2, Vec2};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::{Contour, FillFailure, FillOptions, FillSide, profiles};

use super::{
    BLEND_OVERLAP, FACE_HEIGHT, MOST_HALVES_LOWERED, ROOT_BEAD, Result, TOES_PLAIN, WeldBuildRefusal, WeldNotice, contour, lowered_face, lying,
    toes_less,
};
use crate::weld::{FLARE_GROOVES, WeldSettings};
use crate::weld_fillet::{FilletFace, FilletSize};
use crate::weld_float::{FloatRefusal, FloatSection, fill_section, legs_along, mirrored};
use crate::weld_groove::WeldNote;

/// The face of the floating groove `s` and the one on its root side; `both`: a groove open on both faces,
/// always welded from both, whose root lies inside the weld.
pub(super) fn groove_faces(s: &WeldSettings, both: bool, notices: &mut Vec<WeldNotice>) -> (Contour, Option<Contour>) {
    let height = match s.root.as_str() {
        "melt_through" => Some(s.root_height.unwrap_or(ROOT_BEAD)),
        "backing_run" => Some(2.0 * ROOT_BEAD),
        _ => None,
    };
    if both && height.is_some() {
        notices.push(WeldNotice::Curved("This groove is welded from both faces: its root lies inside the weld, with no root bead.".to_owned()));
    }
    // (a flare groove's toes run out along its rounds instead: [`flare_toes`])
    let blended = s.blend_toes && !FLARE_GROOVES.contains(&s.groove.as_str());
    let face = if blended {
        Contour::ConvexBlended { height: s.size.get("h").copied().unwrap_or(FACE_HEIGHT), overlap: s.overlap.unwrap_or(BLEND_OVERLAP) }
    } else {
        contour(s)
    };
    (face, height.filter(|_| !both).map(|height| Contour::Convex { height }))
}

/// How far the blended toes of a flare groove's `sections` run out along its rounds, set in `options`, as on
/// parts ([`super::flare_less_blended`]): as far as `s` asks, half or a quarter as far, else they are plain;
/// less than asked is told.
pub(super) fn flare_toes(s: &WeldSettings, sections: &[FloatSection], options: &mut FillOptions, notices: &mut Vec<WeldNotice>) {
    if !s.blend_toes || !FLARE_GROOVES.contains(&s.groove.as_str()) {
        return;
    }
    let asked = s.overlap.unwrap_or(BLEND_OVERLAP);
    let fits = |o: f64| {
        let mut blended = FillOptions { run_out: Some(o), ..*options };
        sections.iter().all(|section| filled(section, &mut blended, None, &mut Vec::new()).is_ok())
    };
    let run_out = [asked, asked / 2.0, asked / 4.0].into_iter().find(|&o| fits(o));
    let text = match run_out {
        Some(o) if o >= asked => None,
        Some(o) => Some(toes_less(o, asked)),
        None => Some(TOES_PLAIN.to_owned()),
    };
    notices.extend(text.map(|text| WeldNotice::Groove(WeldNote { text, warning: false })));
    options.run_out = run_out;
}

/// The equal legs that leave a floating fillet its throat `a` between legs at `angle` under the face of
/// `options`, as the kernel's bead has them on parts: (a + dip) / cos(angle / 2). A dip deeper than fits is
/// lowered to what still fits at the shorter legs it then has (what fits grows as the legs do), told.
pub(super) fn legs_under_dip(a: f64, angle: f64, options: &mut FillOptions, notices: &mut Vec<WeldNotice>) -> [f64; 2] {
    let legs = |dip: f64| [(a + dip) / (angle / 2.0).det_cos(); 2];
    let Contour::Concave { depth } = options.face else { return legs(0.0) };
    let asked = FloatSection::Fillet { legs: legs(depth), angle, flip_side: false, flip_up: false };
    if let Err(FloatRefusal::Fill { why, fit: Some(fit) }) = fill_section(&asked, options)
        && let Some((Contour::Concave { depth: low }, _)) = lowered_face(options.face, &why, Some(fit))
    {
        // of the throat and its dip together, the dip's share
        let share = low / (a + depth);
        let at_throat = fit * a / ((a + depth) * (1.0 - share));
        if let Some((face, told)) = lowered_face(options.face, &why, Some(at_throat)) {
            options.face = face;
            notices.extend(told);
        }
    }
    legs(if let Contour::Concave { depth } = options.face { depth } else { 0.0 })
}

/// How deep the flare groove `s` of the sketch is filled between its rounds, which are `across` wide: half that, whether
/// it was given as their size t or as a depth s; and what else an AWS size is read from ([`flare_radius`]). None for any
/// other groove.
pub(super) fn flare_depth(s: &WeldSettings, sections: &[FloatSection], across: f64, face: Contour) -> Vec<WeldNotice> {
    if !FLARE_GROOVES.contains(&s.groove.as_str()) {
        return Vec::new();
    }
    let flat = FillOptions { face: Contour::Flat, second_face: None, depth: None, run_out: None };
    let deep = sections.iter().filter_map(|on| fill_section(on, &flat).ok()).map(|fill| fill.filled_depth);
    let Some(built) = deep.reduce(f64::min) else { return Vec::new() };
    let depth = WeldNotice::FlareDepth { asked: (s.penetration == "partial").then_some(across), built };
    std::iter::once(depth).chain(flare_radius(None, built, face)).collect()
}

/// What an AWS size of a flare filled `deep` is read from besides that: the `smaller` round's radius with the one its corner
/// is modelled with, where it is another than that depth, and how far its `face` lies under flush. `None` where nothing
/// changes the size.
pub(super) fn flare_radius(smaller: Option<(f64, Option<f64>)>, deep: f64, face: Contour) -> Option<WeldNotice> {
    let under = if let Contour::Concave { depth } = face { depth } else { 0.0 };
    let (smaller, corner) = smaller.unwrap_or((deep, None));
    ((smaller - deep).abs() > super::TOUCH || corner.is_some() || under > 0.0).then_some(WeldNotice::FlareRadius { smaller, corner, under })
}

/// `section` filled as `options` asks, its face in two `halves` where given.
pub(super) fn filled(
    section: &FloatSection,
    options: &mut FillOptions,
    halves: Option<[FilletFace; 2]>,
    notices: &mut Vec<WeldNotice>,
) -> Result<Region2> {
    // a flare's face run out over its rounds is filled as on parts: from a hair inside each toe, and out of
    // the line between them
    let on_rounds;
    let section = match section {
        FloatSection::Groove { walls, .. } if options.run_out.is_some() => {
            let mut walls = walls.clone();
            crate::weld_flare::inside_toes(&mut walls, profiles::zone_tolerance().map_err(FloatRefusal::from)?);
            on_rounds = FloatSection::Groove { walls, depth_normal: None };
            &on_rounds
        }
        section => section,
    };
    let mut fill = fill_section(section, options);
    for _ in 0..MOST_HALVES_LOWERED {
        let Err(FloatRefusal::Fill { why, fit }) = &fill else { break };
        if matches!(why, FillFailure::ConvexFaceTooHigh { side: FillSide::Second, .. }) {
            let height = fit.filter(|f| *f > 0.0);
            options.second_face = height.map(|height| Contour::Convex { height });
            notices.push(WeldNotice::RootBead { height });
        } else if let Some((low, told)) = lowered_face(options.face, why, *fit) {
            options.face = low;
            notices.extend(told);
        } else {
            break;
        }
        fill = fill_section(section, options);
    }
    let fill = fill?;
    if options.second_face.is_some() && !fill.through {
        notices.push(WeldNotice::RootBead { height: None });
    }
    let (Some(faces), &FloatSection::Fillet { legs, flip_up, .. }, Some([foot, wall])) = (halves, section, legs_along(section)) else {
        return Ok(fill.region);
    };
    // below the sketch it is the bead above it upside down: a half may pass the toe on the wall, as it may there
    let upright = |region: Region2| {
        if flip_up { Region2 { outer: Loop2 { segs: mirrored(&region.outer.segs, 1.0, -1.0) }.ccw(), holes: Vec::new() } } else { region }
    };
    let lift = if flip_up { -1.0 } else { 1.0 };
    let toes = [foot * legs[0], wall * legs[1]].map(|toe| Vec2::new(toe.x, lift * toe.y));
    lying::halved(&upright(fill.region), toes, faces, Vec2::ZERO, 0.0)
        .map(upright)
        .ok_or(WeldBuildRefusal::NotBuiltYet("a face on each half that runs past the bead's toes: make them lower"))
}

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
