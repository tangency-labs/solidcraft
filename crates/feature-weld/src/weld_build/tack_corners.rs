//! Where a floating weld's tacks lie along its sketch path (B27-5, B27-6): spread round a path that closes,
//! and clear of its bends tighter than a tack is wide. Over a corner a tack stays where it was set: the builder
//! bends it round (AlexanderMech, 24 Dec 2026).
use solidcraft_geom::prelude::*;
use solidcraft_kernel::PathSeg;

use super::{Result, TOUCH};
use crate::weld_float::{closes, path_length};
use crate::weld_tack::{LaidTacks, RADIUS, TackNotice, TackPlacement, tack_spans};

/// The tacks of `placement` along `path` (lines and arcs). A path that closes has no ends: by count
/// they are spread evenly round it, half a step in from its start (a tack at the middle of each side of
/// a square); by pitch the last keeps the row's gap from the first, as lengths round a ring do.
pub(super) fn spread(path: &[PathSeg], placement: &TackPlacement) -> Result<LaidTacks> {
    let length = path_length(path)?;
    let (mut spans, mut told) = tack_spans(length, placement)?;
    if closes(path)? {
        match *placement {
            TackPlacement::Count { count, length: l } => {
                let (step, half) = (length / count as f64, l.min(length) / 2.0);
                spans = (0..count).map(|k| (k as f64 + 0.5) * step).map(|at| [at - half, at + half]).collect();
            }
            // (a hair under a whole pitch still fits its tack)
            TackPlacement::Pitch { pitch, .. } => spans.truncate((length / pitch + 1e-9).floor().max(1.0) as usize),
            TackPlacement::Points { .. } => {}
        }
        told.retain(|notice| !matches!(notice, TackNotice::Cut { tack, .. } if *tack >= spans.len()));
    }
    Ok((spans, told))
}

/// `laid` along `path` with every tack on one side of each tight bend: one that would run into it is moved
/// along the path to the nearest place it fits on one of the stretches it lies on, or is made as long as fits
/// there, and the user told. It goes to no other stretch: a row over short steps would pile up on the first
/// long line after them.
pub(super) fn kept_off(path: &[PathSeg], (spans, mut told): LaidTacks) -> Result<LaidTacks> {
    let length = path_length(path)?;
    let turns: &[f64] = if closes(path)? { &[0.0, length, -length] } else { &[0.0] };
    let runs = runs(path)?;
    let mut out = Vec::with_capacity(spans.len());
    for (tack, [a, b]) in spans.into_iter().enumerate() {
        let (middle, wide) = ((a + b) / 2.0, b - a);
        // its place: how long it is there, how far off, and the tack there; the longest of the stretches it
        // lies on, and of two alike the nearest. One wholly on a tight bend goes to the stretch nearest it
        let mut best: Option<(f64, f64, [f64; 2])> = None;
        for lies_on in [true, false] {
            for run in &runs {
                for turn in turns {
                    if lies_on && (run[0] > b + turn - TOUCH || run[1] < a + turn + TOUCH) {
                        continue;
                    }
                    let long = wide.min(run[1] - run[0]);
                    let half = long / 2.0;
                    let at = (middle + turn).max(run[0] + half).min(run[1] - half);
                    let off = (middle + turn - at).abs();
                    // (of two as near, the first)
                    let better = |(most, least, _): (f64, f64, [f64; 2])| {
                        (lies_on && long > most + TOUCH) || ((!lies_on || long > most - TOUCH) && off < least - 1e-9)
                    };
                    if best.is_none_or(better) {
                        best = Some((long, off, [at - half, at + half]));
                    }
                }
            }
            if best.is_some() {
                break;
            }
        }
        // (none: a ring with no tight bend)
        let cut = best.map(|(long, ..)| long).filter(|long| wide - long > TOUCH);
        let (by, span) = best.map_or((0.0, [a, b]), |(_, off, span)| (off, span));
        if by > TOUCH || cut.is_some() {
            told.push(TackNotice::Corner { tack, by, length: cut });
        }
        out.push(span);
    }
    told.retain(|notice| !matches!(notice, TackNotice::Overlap { .. }));
    let (out, over) = crate::weld_tack::clip([f64::NEG_INFINITY, f64::INFINITY], out);
    told.extend(over);
    Ok((out, told))
}

/// The stretches of `path` a tack can lie on, from one bend tighter than a tack is wide to the next, in mm along
/// it (on past a closed path's end where no such bend stands at its start); none for a ring without one. The
/// bend is no stretch unless there is nothing else.
fn runs(path: &[PathSeg]) -> Result<Vec<[f64; 2]>> {
    let tight = |piece: &PathSeg| matches!(piece, PathSeg::Arc { a, center, .. } if (*a - *center).len() <= RADIUS);
    // each piece: where it starts along the path, whether it is tight
    let mut pieces: Vec<(f64, bool)> = Vec::with_capacity(path.len());
    let mut from = 0.0;
    for piece in path {
        pieces.push((from, tight(piece)));
        from += path_length(std::slice::from_ref(piece))?;
    }
    let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else { return Ok(Vec::new()) };
    let mut starts: Vec<(f64, bool)> = Vec::new();
    if !closes(path)? || first.1 != last.1 {
        starts.push(*first);
    }
    starts.extend(pieces.windows(2).filter(|w| w[0].1 != w[1].1).map(|w| w[1]));
    let Some(&(begun, _)) = starts.first() else { return Ok(Vec::new()) };
    let ends = starts.iter().skip(1).map(|start| start.0).chain([begun + from]);
    let all: Vec<([f64; 2], bool)> = starts.iter().zip(ends).map(|(start, end)| ([start.0, end], start.1)).collect();
    let only_tight = all.iter().all(|run| run.1);
    Ok(all.into_iter().filter(|run| only_tight || !run.1).map(|run| run.0).collect())
}
