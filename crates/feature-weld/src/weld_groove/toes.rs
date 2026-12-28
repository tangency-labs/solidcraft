//! Blended toes on the bead of a straight T joint's groove, and on a fillet over one (B21-U6). The fill's
//! own blended face runs out over two plates side by side; on a T one part's side goes on in line with
//! the face and the other stands up beside it. The bead is filled with sharp toes, and its face is then
//! put in from the same face with each toe run out over its own part. Over the groove alone it is one curve from the stem round
//! to the through part (H128, [`blended_curve`]), as round every joint whose skins stand at an angle ([`toe_runs::laid_over`]).

use cad_geom::blended_curve;
use cad_values::{Region2, Seg2, Vec2};
use solidcraft_kernel::{ChannelFill, Contour, FillOptions, affine, fill_channel};

use super::{ALLOWANCE, GroovePick, GrooveRefusal, Piece, Result, WeldNote, ends, near, on_face_along, whole_under};
use crate::weld_build::toe_runs;

/// How far below the face's chord, as a share of its length, the stem's side is taken to run on: the
/// fill's run-out needs to be told which side of a line along the chord is the open one. Billionths of a
/// millimetre: the toe lies on the stem's side as well as any point read there does.
const IN_LINE: f64 = 1e-9;

const NO_ROOM: GrooveRefusal = GrooveRefusal::Invalid("blended toes with no room beside either toe to run out on");

/// `options` with sharp toes, and how far they are asked to run out (`None`: sharp as asked).
pub(super) fn sharp(options: &FillOptions, zone: f64) -> (FillOptions, Option<f64>) {
    match options.face {
        Contour::ConvexBlended { height, overlap } => {
            (FillOptions { face: Contour::Convex { height }, ..*options }, Some(overlap).filter(|&o| o > zone))
        }
        _ => (*options, None),
    }
}

/// The corner under the face of a T joint's groove between the `stem`'s wall and the `through` part's: each
/// wall starts along its part's side, where that toe runs out, and both end at the root.
///
/// # Errors
/// [`GrooveRefusal::Invalid`] for walls that are not a groove beside a face.
pub(super) fn groove_corner(stem: &[Seg2], through: &[Seg2]) -> Result<[Vec<Seg2>; 2]> {
    let (Some(first), Some(&Seg2::Line { a: right, b: root })) = (stem.first(), through.first()) else {
        return Err(GrooveRefusal::Invalid("a T joint's walls that are not a groove beside a face"));
    };
    let left = ends(first).0;
    // (the chord runs along the frame's x: [`super::through_wall`])
    let inward = cad_geom::section_points::below_middle(left, right, IN_LINE);
    Ok([vec![Seg2::Line { a: left, b: inward }, Seg2::Line { a: inward, b: root }], vec![Seg2::Line { a: right, b: root }]])
}

/// Runs the toes of `fill`'s sharp face, of contour `face`, out `asked` over the stem and the through part
/// of `picks`, or as far as each has room, which the note tells. `corner`: the two walls under the face,
/// each from its toe along the side it runs out on; `stem_toe`: where the stem's own side starts, for a
/// toe on the groove's flush face below it, on a fillet over the groove.
///
/// # Errors
/// [`GrooveRefusal::Invalid`] where neither toe has room.
pub(super) fn run_out(
    fill: &mut ChannelFill,
    picks: [&GroovePick<'_>; 2],
    corner: &[Vec<Seg2>; 2],
    stem_toe: Option<Vec2>,
    face: Contour,
    asked: f64,
    piece: &Piece<'_>,
) -> Result<Option<WeldNote>> {
    let tol = piece.zone * ALLOWANCE;
    let (Some(first), Some(&Seg2::Line { a: right, b: under })) = (corner[0].first(), corner[1].first()) else { return Err(NO_ROOM) };
    let toes = [ends(first).0, right];
    let alone = stem_toe.is_none();
    let stem_toe = stem_toe.unwrap_or(toes[0]);
    let whole = |run_out: Option<f64>| -> Option<Region2> {
        let options = FillOptions { face, second_face: None, depth: None, run_out };
        Some(fill_channel(&corner[0], &corner[1], None, &options).ok()?.ok()?.region)
    };
    // whether a part's side is there from the toe to where the bead runs out to, all along the joint
    let side = |pick: &GroovePick<'_>, from: Vec2, to: Vec2| {
        on_face_along(pick, pick.outer, to, piece).unwrap_or(false) && whole_under(pick, pick.outer, from, to, piece).unwrap_or(false)
    };
    let up_the_stem = |run: f64| {
        let to = Vec2::new(toes[0].x - run, toes[0].y);
        to.x >= stem_toe.x - tol || side(picks[0], Vec2::new(toes[0].x.min(stem_toe.x), toes[0].y), to)
    };
    let away = affine::directed_unit((right - under).extend(0.0).into());
    let on_the_plate = |run: f64| {
        away.map(|away| {
            let [x, y, _] = affine::parallelogram_point([right.x, right.y, 0.0], away, [0.0; 3], run, 0.0);
            Vec2::new(x, y)
        })
    };
    let over_the_plate = |run: f64| on_the_plate(run).is_some_and(|to| side(picks[1], right, to));
    if alone
        && let Contour::Convex { height } = face
        && let foot = blended_curve::foot(height, asked, cad_geom::section_points::right_of(toes[0], right))
        && let (Some(up), Some(out)) = (toe_runs::longest(asked, up_the_stem), toe_runs::longest(foot, over_the_plate))
        && let Some(on_plate) = on_the_plate(out)
        && toe_runs::laid_over(&mut fill.region, toes, [Vec2::new(toes[0].x - up, toes[0].y), on_plate], tol).is_some()
    {
        let told = toe_runs::told(asked, [Some(up), Some(out.min(asked))]).and_then(|told| told.text());
        return Ok(told.map(|text| WeldNote { text, warning: false }));
    }
    let runs = toe_runs::fitted(asked, whole, [&up_the_stem, &over_the_plate]).ok_or(NO_ROOM)?;
    let blended = toe_runs::section(toes, runs, whole).ok_or(NO_ROOM)?.outer.segs;
    // both loops run counter-clockwise: over the face from the right toe to the left one
    let start = |s: &Seg2| near(ends(s).0, toes[1], tol);
    let end = |s: &Seg2| near(ends(s).1, toes[0], tol);
    let from = blended.iter().position(start).ok_or(NO_ROOM)?;
    let mut over: Vec<Seg2> = Vec::new();
    for s in blended.iter().cycle().skip(from).take(blended.len()) {
        over.push(*s);
        if end(s) {
            break;
        }
    }
    let segs = &mut fill.region.outer.segs;
    let at = segs.iter().position(|s| start(s) && end(s)).ok_or(NO_ROOM)?;
    segs.splice(at..=at, over);
    let told = toe_runs::told(asked, runs).and_then(|told| told.text());
    Ok(told.map(|text| WeldNote { text, warning: false }))
}
