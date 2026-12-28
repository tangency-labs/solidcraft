//! How a floating fillet or edge weld turns the outside corners of its sketch path (B27-U9), as the same
//! welds do on parts ([`EdgeCorner`]): mitred, wrapped round, or, an edge weld's cap, bent round its
//! inner edge.
use cad_geom::det::DetMath;
use cad_values::{Region2, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::{PathSeg, affine};

use super::{CORNER_SAME_MM, Result, TOUCH, WeldNotice, corner_of, fillet_corner};
use crate::weld::WeldSettings;
use crate::weld_edge::{EdgeCorner, EdgeCorners, EdgeNotice, sharp_turn};
use crate::weld_fillet::OutsideCorner;
use crate::weld_float::{closes, exact_path, path_length, station, turned_toward, up_at};

/// A rounded corner's bend against half the cap's width: a hair wider, so its inner edge is a small round and
/// not one point the whole cap would turn about.
const BEND: f64 = 1.01;

/// What `lay` builds with an edge weld's corners turned as `s` asks; where it does not build with its sharpest
/// corners wrapped unasked ([`EdgeCorners::wrap_sharp`]), with those mitred.
// shortcut: all of a path's sharpest corners are mitred then; find the ones that do not wrap when a path is met
// where some do
pub(super) fn laid<T>(s: &WeldSettings, lay: impl Fn(&EdgeCorners) -> Result<T>) -> Result<T> {
    let turns = corner_of(s);
    match lay(&turns) {
        Err(why) if turns.wrap_sharp => lay(&EdgeCorners { wrap_sharp: false, ..turns }).map_err(|_| why),
        built => built,
    }
}

/// Where `part`, one of the lengths a weld is laid along, may turn a corner: where its pieces meet, and where it
/// starts if it ends there too.
pub(super) fn corners_in(part: &[PathSeg]) -> Vec<[f64; 3]> {
    let start = |piece: &PathSeg| -> Option<[f64; 3]> {
        match *piece {
            PathSeg::Line { a, .. } | PathSeg::Arc { a, .. } => Some(a.into()),
            _ => None,
        }
    };
    let round = part.len() > 1 && closes(part).unwrap_or(false);
    part.iter().skip(usize::from(!round)).filter_map(start).collect()
}

/// `path` with its corners turned as `s` asks (an edge weld's as `turns` say), `up` at its start, `region` the
/// weld's section: the path to follow, its rounded corners bent, and the corners to mitre. Each outside corner is
/// told, for the Weld panel to show and to be clicked.
// shortcut: beside an arc a corner is wrapped whatever is asked, and says so; run the arc on past its end when a
// mitre is asked for there
pub(super) fn turned(
    s: &WeldSettings,
    turns: &EdgeCorners,
    path: &[PathSeg],
    up: [f64; 3],
    region: &Region2,
    notices: &mut Vec<WeldNotice>,
) -> Result<(Vec<PathSeg>, Vec<Vec3>)> {
    let path = exact_path(path)?;
    let edge = s.weld_type == "edge";
    let asked = |at: [f64; 3], turn: f64| {
        if edge {
            return turns.built(at, turn);
        }
        let own = s.corners_at.iter().find(|c| (0..3).all(|k| (c.at[k] - at[k]).abs() <= CORNER_SAME_MM));
        match fillet_corner(own.map_or(s.corners.as_str(), |c| c.corners.as_str())) {
            OutsideCorner::Mitre => EdgeCorner::Material,
            _ => EdgeCorner::Wrap,
        }
    };
    let reach = |way: Vec2| affine::region_extent_along(region, way, 1e-6).map_or(0.0, |(_, most)| most);
    let wide = [Vec2::new(1.0, 0.0), Vec2::new(-1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(0.0, -1.0)].map(reach).into_iter().fold(0.0, f64::max);
    let long = path.iter().map(|piece| path_length(std::slice::from_ref(piece))).collect::<std::result::Result<Vec<f64>, _>>()?;
    let whole: f64 = long.iter().sum();
    let round = path.len() > 1 && closes(&path)?;
    let unit = |v: Vec3| v * (1.0 / v.len());
    let mut mitres = Vec::new();
    // what the bends take off each piece's two ends, and the bend before each piece
    let mut off = vec![[0.0_f64; 2]; path.len()];
    let mut bends: Vec<Option<PathSeg>> = vec![None; path.len()];
    let mut from = 0.0;
    for (i, piece) in path.iter().enumerate() {
        let start = from;
        from += long[i];
        let (before, start) = match i.checked_sub(1) {
            Some(before) => (before, start),
            None if round => (path.len() - 1, whole),
            None => continue,
        };
        let t = unit(station(std::slice::from_ref(&path[before]), long[before])?.1);
        let (at, next) = station(std::slice::from_ref(piece), 0.0)?;
        let next = unit(next);
        // (a turn nobody sees is none; one straight back splits the weld)
        if wide * next.dist(t) <= TOUCH || (next + t).len() <= 1e-9 {
            continue;
        }
        let (inward, half) = turned_toward(t, unit(up_at(&path, up, start, false)?.into()), next)?;
        let (inside, outside) = (reach(inward), reach(Vec2::new(-inward.x, -inward.y)));
        // (inside the corner the beads only meet)
        if outside <= TOUCH {
            continue;
        }
        let lines = [&path[before], piece].iter().all(|piece| matches!(piece, PathSeg::Line { .. }));
        let bend = BEND * inside;
        let taken = bend * half;
        let room = |k: usize| long[k] - off[k][0] - off[k][1] - taken > TOUCH;
        // a bend stays in the sketch: over a fold the cap turns as it does wrapped, as on parts
        let rounds = edge && lines && inward.y.abs() <= 1e-9 && room(before) && room(i);
        let turn = 2.0 * half.det_atan();
        let corners = match asked(at.into(), turn) {
            EdgeCorner::Material if lines => {
                mitres.push(at);
                if edge && sharp_turn(turn) {
                    notices.push(WeldNotice::Edge(EdgeNotice::Sharp { at: at.into(), slope: half }));
                }
                "mitred"
            }
            EdgeCorner::Round if rounds => {
                (off[before][1], off[i][0]) = (taken, taken);
                let start = at - t * taken;
                let side = unit(cad_geom::about_line::off_line(next, Vec3::ZERO, t));
                let axis = cad_geom::vector::cross(t.into(), side.into()).into();
                bends[i] = Some(PathSeg::Arc { a: start, center: start + side * bend, axis, angle: turn });
                "rounded"
            }
            _ => "wrapped",
        };
        notices.push(WeldNotice::Corner { at: at.into(), corners, swaps: lines, rounds });
    }
    let mut out = Vec::with_capacity(path.len());
    for (i, piece) in path.iter().enumerate() {
        // (the bend at a closed path's start ends it)
        out.extend(bends[i].filter(|_| i > 0));
        out.push(match *piece {
            PathSeg::Line { a, b } if off[i] != [0.0; 2] => {
                let way = unit(b - a);
                PathSeg::Line { a: a + way * off[i][0], b: b - way * off[i][1] }
            }
            whole => whole,
        });
    }
    out.extend(bends.first().copied().flatten());
    Ok((out, mitres))
}
