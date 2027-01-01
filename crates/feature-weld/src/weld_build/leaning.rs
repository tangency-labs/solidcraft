//! Butt welds on a hollow end whose walls lean off it (B33-6): a hopper of one piece on its spout, a duct on its
//! hopper. The groove readers ask for walls square to the joint ([`super::hollow`]); here nothing is cut to a groove
//! and each wall takes the seam's mark, or the face asked, as two separate sheets do at a knee
//! ([`crate::weld_mitre`]): along the wall picked, or round them all with All around.
//!
//! The other side of a wall is its seam in the bore.

use solidcraft_kernel::Body;

use super::{
    BuiltWeld, GAP_SLACK, Picked, Result, WeldBuildRefusal, WeldNotice, boxes_beyond, dot, groove_name, hollow, in_plain_words, level, mitre_face,
    mitre_told, named, other_side_added, picked, plate_across, rings, run_length, size, through, vsub, within_gap,
};
use crate::weld::WeldSettings;
use crate::weld_joints::DEFAULT_REACH_MM;
use crate::weld_mitre::{WallEdge, corner_gap, wall_edges, wall_seam, walls_weld};
use crate::weld_tolerance::{self, Band, Deviation, Sizes};

const NO_FAR_WALL: WeldBuildRefusal = WeldBuildRefusal::Picks("there is no seam between the two parts' walls on the other side here");

/// Why a butt weld outside on such an end has no root bead: never into a bore (AlexanderMech, 12 Dec), nor moved elsewhere
/// (W117). Its symbol follows ([`WeldSettings::as_built`]).
pub(crate) const NO_ROOT_IN_THE_BORE: &str = "No root bead is laid: the back of this seam lies in the bore between the walls, where it cannot be welded from. The weld is laid from outside only.";

/// A butt joint between two hollow ends, or a cap and one, a wall of the first leaning.
pub(super) struct Joint {
    /// The part whose walls lean, then the other: their places in the weld's parts, and their end faces.
    pub(super) pair: [usize; 2],
    ends: [usize; 2],
    walls: Vec<WallEdge>,
    /// The walls picked.
    chosen: Vec<WallEdge>,
}

impl Joint {
    /// The joint the picks `groove` name; `None` for any other, and for picks that name no wall of it.
    pub(super) fn of(groove: &[Picked], parts: &[(&str, &Body)]) -> Option<Self> {
        let mut groove = groove.to_vec();
        if let Some((part, index)) = plate_across(&groove, parts) {
            groove.push(Picked { part, index, at: None, edge: false });
        }
        let [a, b] = match named(&[&groove])[..] {
            [a, b] => [a, b],
            // (one wall clicked farther up than a groove's plates are looked for: the part at its end)
            [a] => {
                let beside = |i: &usize| *i != a && !boxes_beyond(parts[a].1, parts[*i].1, DEFAULT_REACH_MM);
                [a, (0..parts.len()).filter(beside).find(|&i| hollow::lands(parts[a].1, parts[i].1).is_some())?]
            }
            _ => return None,
        };
        let ([f, g], _) = hollow::lands(parts[a].1, parts[b].1)?;
        let (pair, ends, walls) = [([a, b], [f, g]), ([b, a], [g, f])].into_iter().find_map(|(pair, ends)| {
            let [one, two] = [0, 1].map(|k| (parts[pair[k]].1, ends[k]));
            Some((pair, ends, wall_edges([one, two])?))
        })?;
        let mut chosen: Vec<WallEdge> = Vec::new();
        for p in &groove {
            let (Some(q), Some(k)) = (p.at, pair.iter().position(|&part| part == p.part)) else { continue };
            let body = parts[p.part].1;
            let edges = body.edge_faces_and_points();
            let faces: Vec<usize> = if p.edge { edges.get(p.index)?.0.iter().map(|&f| f as usize).collect() } else { vec![p.index] };
            // the wall's edge at the joint and its face, on the part picked
            let own = |w: &WallEdge| if k == 0 { [w.edge, w.skin] } else { w.mate };
            // (an edge of the joint is itself; the end face names the wall from outside, as on a box section)
            let at_end = faces.contains(&ends[k]);
            let on = |w: &WallEdge| {
                if at_end && p.edge {
                    own(w)[0] == p.index
                } else if at_end {
                    !w.bore
                } else {
                    faces.contains(&own(w)[1])
                }
            };
            let off = |w: &WallEdge| body.closest_to_point(&[], &[own(w)[0]], q).ok().flatten().map_or(f64::INFINITY, |c| c.distance);
            if let Some(wall) = walls.iter().filter(|w| on(w)).min_by(|x, y| off(x).total_cmp(&off(y)))
                && !chosen.contains(wall)
            {
                chosen.push(*wall);
            }
        }
        (!chosen.is_empty()).then_some(Self { pair, ends, walls, chosen })
    }

    /// The walls a bead of `s` lies along on the side picked, or on the other one (`far`). `None` where it has none.
    fn along(&self, s: &WeldSettings, far: bool) -> Option<Vec<WallEdge>> {
        let behind = |w: &WallEdge| {
            let apart = |o: &WallEdge| dot(vsub(o.at, w.at), vsub(o.at, w.at));
            self.walls.iter().filter(|o| o.bore != w.bore && o.flat() == w.flat()).min_by(|x, y| apart(x).total_cmp(&apart(y))).copied()
        };
        let chosen = self.chosen.iter().map(|w| if far { behind(w) } else { Some(*w) }).collect::<Option<Vec<_>>>()?;
        let bore = chosen.first()?.bore;
        Some(if s.all_around { self.walls.iter().filter(|w| w.bore == bore).copied().collect() } else { chosen })
    }

    /// The beads along the walls `on`, one for each run of them that meet.
    fn laid(&self, s: &WeldSettings, parts: &[(&str, &Body)], on: &[WallEdge]) -> Result<BuiltWeld> {
        let picks = [0, 1].map(|k| (parts[self.pair[k]].1, self.ends[k]));
        Ok(mitre_told(s, walls_weld(picks, mitre_face(s)?, on)?))
    }

    /// How far the other part's corners between the walls `on` stand back under the bead (rounded or cut off, the ones of
    /// the part that leans sharp), where that is past the weld's own level, and how far they may: a gap between the parts,
    /// ISO 5817:2023 No. 3.2 (617), or AWS D1.1's for its documents, as at a rounded baffle's (W590b). That row grows with
    /// a fillet's throat; this seam has none, so it is read at none, its least.
    fn open_corners(&self, s: &WeldSettings, parts: &[(&str, &Body)], on: &[WallEdge]) -> Option<(f64, Band)> {
        let air = corner_gap((parts[self.pair[1]].1, self.ends[1]), on, &self.walls);
        let t = on.iter().filter_map(|w| w.thickness).reduce(f64::min)?;
        let sizes = Sizes { t, a: Some(0.0), ..Sizes::default() };
        let band = s.tolerance(weld_tolerance::Joint::Fillet, Deviation::Gap, sizes, level(s))?;
        (air > band.silent + GAP_SLACK).then_some((air, band))
    }

    /// The beads on the side picked, or on the other one (`far`).
    fn beads(&self, s: &WeldSettings, parts: &[(&str, &Body)], far: bool) -> Result<BuiltWeld> {
        let on = self.along(s, far).ok_or(NO_FAR_WALL)?;
        let open = self.open_corners(s, parts, &on);
        let too_wide = open.and_then(|(air, band)| band.refused_past.filter(|most| air > most + GAP_SLACK).map(|most| (air, most, band.source)));
        let why = if let Some((air, most, source)) = too_wide {
            format!("the other part is rounded or cut off there, up to {air:.2} mm inside its walls, past the {most:.2} mm of {source}")
        } else {
            match self.laid(s, parts, &on) {
                Ok(mut built) if !s.all_around || rings(&built.bodies) => {
                    built.notices.extend(open.map(|(air, band)| {
                        WeldNotice::Curved(format!(
                            "At the corners the other part is rounded or cut off, up to {air:.2} mm inside its walls, past the {:.2} mm of {}: the weld runs on over the gap at the size asked.",
                            band.silent, band.source
                        ))
                    }));
                    return Ok(built);
                }
                Ok(_) => "the walls do not run closed round this joint".to_owned(),
                Err(why) if on.len() > 1 => in_plain_words(&why),
                Err(why) => return Err(why),
            }
        };
        // shortcut: walls that lean unlike each other get a bead each, 0.2 mm of the mark open at a corner; one
        // ring when the kernel mitres two sections that differ, or if asked for
        let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
        let mut length = 0.0;
        for wall in on.iter().filter(|w| w.flat()) {
            let one = self.laid(s, parts, std::slice::from_ref(wall))?;
            built.bodies.extend(one.bodies);
            for notice in one.notices {
                match notice {
                    // (no one path to count lengths along: together, for the weld list)
                    WeldNotice::PathRun { ends } => length += run_length(ends),
                    notice if !built.notices.contains(&notice) => built.notices.push(notice),
                    _ => {}
                }
            }
        }
        built.notices.push(WeldNotice::FootLaid { length });
        let why = format!("{}, the corners between them open: {why}", through::EACH_WALL);
        built.notices.push(if s.all_around {
            WeldNotice::AroundNotBuilt { why }
        } else {
            WeldNotice::Curved(format!("The walls picked get {why}."))
        });
        Ok(built)
    }

    /// What becomes of the root bead `s` asks for ([`root_left_out`]).
    fn root_told(&self, s: &WeldSettings) -> Option<WeldNotice> {
        root_left_out(s, self.chosen.first().is_some_and(|w| w.bore) != (s.side == "other"))
    }

    /// The weld `s`: on the side picked, the other one, or both.
    fn weld(&self, s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
        if s.penetration == "partial" {
            size(s, "s")?;
        }
        if !s.both_sides {
            return self.beads(s, parts, s.side == "other");
        }
        let mut built = self.beads(s, parts, false)?;
        let mut far = self.beads(s, parts, true);
        if let Ok(far) = &mut far {
            // (the weld list has the arrow side's length for both, as on any butt weld)
            far.notices.retain(|n| !built.notices.contains(n) && !matches!(n, WeldNotice::FootLaid { .. }));
        }
        other_side_added(&mut built, far, true);
        Ok(built)
    }

    /// The seam along the first wall picked that is flat, on the side `s` is welded on, and the way out there ([`wall_seam`]).
    pub(super) fn seam(&self, s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<([[f64; 3]; 2], [f64; 3])> {
        let picked = WeldSettings { all_around: false, ..s.clone() };
        let on = self.along(&picked, s.side == "other" && !s.both_sides)?;
        wall_seam([0, 1].map(|k| (parts[self.pair[k]].1, self.ends[k])), on.iter().find(|w| w.flat())?)
    }

    /// Whether its walls run closed round it.
    pub(super) fn closes(&self) -> bool {
        self.walls.iter().filter(|w| w.flat() && !w.bore).count() > 2
    }
}

/// What is told of the root bead the butt weld `s` asks for where none is laid, on a seam round a bore with no groove;
/// `inside`: the bead lies in the bore.
pub(super) fn root_left_out(s: &WeldSettings, inside: bool) -> Option<WeldNotice> {
    if !["melt_through", "backing_run"].contains(&s.root.as_str()) {
        return None;
    }
    let why = if s.both_sides {
        "Both welds the back of this seam too, so the root asked for is left out."
    } else if inside {
        "The root is kept with the weld but not drawn: the bead lies in the bore only."
    } else {
        NO_ROOT_IN_THE_BORE
    };
    Some(WeldNotice::Curved(why.to_owned()))
}

/// The butt weld `s` on a hollow end whose walls lean; `None` for any other joint.
pub(super) fn butt(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Result<BuiltWeld>> {
    if s.add_fillet {
        return None;
    }
    let mut picks = picked(s, "groove", parts).ok()?;
    picks.extend(picked(s, "area", parts).ok()?);
    let joint = Joint::of(&picks, parts)?;
    Some(within_gap(s, joint.pair.map(|i| parts[i].1), groove_name(s)).and_then(|()| {
        let mut built = joint.weld(s, parts)?;
        built.notices.extend(joint.root_told(s));
        Ok(built)
    }))
}

/// The edges the bead of `s` runs along on the part whose walls lean, and that part; `None` for any other joint.
pub(super) fn course(s: &WeldSettings, groove: &[Picked], parts: &[(&str, &Body)]) -> Option<(usize, Vec<usize>)> {
    let joint = Joint::of(groove, parts)?;
    let on = joint.along(s, s.side == "other" && !s.both_sides)?;
    Some((joint.pair[0], on.iter().map(|w| w.edge).collect()))
}
