//! The size of a fillet the general builder is asked for where the size asked does not fit: the largest that
//! builds, found in few whole beads, and its telling in mm (AlexanderMech, 22 Dec: refused only where none
//! fits), W377. The direct prisms and rings have their own ([`super::fitted`]).

use std::f64::consts::FRAC_1_SQRT_2;

use solidcraft_kernel::Body;

use super::{END_FIT, FilletFace, FilletPick, FilletSize, WeldNotice, dot, face_fit, fillet_size, joint_faces, leg_room, over_round, quick_fillet};
use crate::weld::WeldSettings;

/// The share of a size that ends right on a face's edge tried where that size itself does not build, as the
/// size a kernel's refusal names always was.
const UNDER: f64 = 0.98;

/// The smallest share of the size tried where neither a face's edge nor the kernel says how far a leg reaches,
/// and the smallest that all the joints of a weld take for the sake of a narrow one ([`one_size`]).
pub(super) const LEAST: f64 = 0.5;

/// The most whole beads built between one that fits and one that does not: from the steps of a quarter of the
/// size to a 64th of it. Each takes a tenth of a second on a straight joint, seconds on a round one.
const MOST_HALVINGS: usize = 4;

/// The sizes to try, as shares of the size asked.
pub(super) struct Tries {
    /// Largest first.
    steps: Vec<f64>,
    /// The shares whose leg ends on a face's edge, or that the kernel names: none larger than the largest
    /// that built fits.
    ends: Vec<f64>,
    /// The longer leg of the size asked (mm).
    leg: f64,
}

/// The sizes to try along `picks`, one for them all: where the first leg runs off its face ([`leg_room`]) or as
/// long as the kernel's refusal says (`told`, mm: the leg along the one face it runs off, which the words do
/// not name, so of two unequal legs the shorter, else the longer; only a try where that face goes on in a
/// rounding), a little under it, the thinner sheet's thickness (`sheet`),
/// the shares a bend tighter than the leg leaves (`bends`, an end where the bead is swept round it: true), and
/// three quarters and half of the size.
pub(super) fn tries(
    picks: &[FilletPick],
    parts: &[(&str, &Body)],
    size: FilletSize,
    face: FilletFace,
    told: Option<f64>,
    sheet: Option<f64>,
    (bends, swept): (Vec<f64>, bool),
) -> Tries {
    // half the corner's angle as its cosine: a throat, and a concave face's dip, over its legs
    let half = picks
        .iter()
        .find_map(|pick| joint_faces(pick, parts))
        .map(|(_, on)| ((1.0 - dot(on[0].2, on[1].2)) / 2.0).max(0.0).sqrt())
        .filter(|half| *half > 1e-6)
        .unwrap_or(FRAC_1_SQRT_2);
    let dip = if let FilletFace::Concave { depth } = face { depth } else { 0.0 };
    let (leg, share): (f64, Box<dyn Fn(f64) -> f64>) = match size {
        FilletSize::Legs([z1, z2]) => (z1.max(z2), Box::new(move |leg| leg / z1.max(z2))),
        FilletSize::Throat(a) => ((a + dip) / half, Box::new(move |leg| (leg * half - dip) / a)),
    };
    let fits = |k: &f64| *k > 0.0 && *k < 1.0;
    let rooms = picks.iter().filter_map(|pick| leg_room(pick, parts, size, face)).map(|room| room.share);
    let named: Vec<f64> = match (told, size) {
        (Some(leg), FilletSize::Legs([z1, z2])) => [leg / z1.min(z2), leg / z1.max(z2)].into_iter().filter(fits).collect(),
        (Some(leg), FilletSize::Throat(_)) => vec![share(leg)],
        (None, _) => Vec::new(),
    };
    let on_round = told.is_some_and(|leg| picks.iter().any(|pick| over_round::starts_at(pick, parts, leg)));
    let room = rooms.reduce(f64::min);
    // (the kernel's search stops up to END_FIT, its own fit tolerance, short of an edge it cannot prove a toe to
    // lie right on: the leg it names there is the edge's, which builds a hair shorter and is told in full)
    let legs = |k: f64| match size {
        FilletSize::Legs([z1, z2]) => [k * z1, k * z2],
        FilletSize::Throat(a) => [(k * a + dip) / half; 2],
    };
    let at_edge = told.zip(room).is_some_and(|(leg, k): (f64, f64)| legs(k).iter().any(|own| (own - leg).abs() <= 1.1 * END_FIT));
    let limit = named.iter().copied().filter(|_| !on_round && !at_edge).reduce(f64::max);
    let end = room.into_iter().chain(limit).chain(bends.iter().copied().filter(|_| swept).reduce(f64::max)).filter(fits).reduce(f64::min);
    let ends: Vec<f64> = end.into_iter().chain(named.iter().copied().filter(|_| !on_round)).collect();
    let mut steps: Vec<f64> = end.into_iter().chain(named).flat_map(|k| [k, UNDER * k]).chain([0.75, LEAST]).collect();
    steps.extend(bends);
    // (a sheet's thickness is read to a hundredth: the least it may be too)
    steps.extend(sheet.into_iter().flat_map(|t| [share(t), share(t - 0.5 * END_FIT)]));
    steps.retain(|k| fits(k) && end.is_none_or(|end| *k <= end));
    steps.sort_by(|a, b| b.total_cmp(a));
    steps.dedup();
    Tries { steps, ends, leg }
}

impl Tries {
    /// These sizes and no others, largest first.
    pub(super) fn only(steps: Vec<f64>) -> Self {
        Self { ends: steps.first().copied().into_iter().collect(), steps, leg: 0.0 }
    }

    /// The largest share `build` makes a bead of, and that bead. One or two builds where an
    /// edge or the kernel names the end and it holds, at most eight steps and [`MOST_HALVINGS`] more otherwise.
    pub(super) fn largest<T>(&self, mut build: impl FnMut(f64) -> Option<T>) -> Option<(f64, T)> {
        let mut bad = 1.0;
        let (mut good, mut made) = self.steps.iter().find_map(|&k| {
            let made = build(k);
            if made.is_none() {
                bad = k;
            }
            Some((k, made?))
        })?;
        // (at an end named, or just under it)
        if self.ends.iter().any(|end| (UNDER * end..=*end).contains(&good)) {
            return Some((good, made));
        }
        for _ in 0..MOST_HALVINGS {
            if (bad - good) * self.leg <= END_FIT {
                break;
            }
            let k = 0.5 * (good + bad);
            match build(k) {
                Some(larger) => (good, made) = (k, larger),
                None => bad = k,
            }
        }
        Some((good, made))
    }
}

/// Whether joints too narrow for `size` still take half of it or more, each where a face's edge ends its leg:
/// all of `picks` are then laid at one size that fits, none left bare (B12-6).
pub(super) fn one_size(picks: &[FilletPick], parts: &[(&str, &Body)], size: FilletSize, face: FilletFace) -> bool {
    picks.iter().filter_map(|pick| leg_room(pick, parts, size, face)).map(|room| room.share).reduce(f64::min).is_some_and(|k| k >= LEAST)
}

/// The bead of each of `picks` alone where its own narrow face ends its leg, its convex or concave face as
/// high or deep as fits there, and the notices that name both; those with no such bead left out.
pub(super) fn each_alone(picks: &[FilletPick], parts: &[(&str, &Body)], size: FilletSize, face: FilletFace) -> Vec<(Body, Vec<WeldNotice>)> {
    let alone = |pick: &FilletPick| {
        let own = face_fit::own(pick, parts, size, face);
        let face = own.as_ref().map_or(face, |(lower, _)| *lower);
        let on_flats = || {
            let room = leg_room(pick, parts, size, face).filter(|room| room.share < 1.0)?;
            let part = parts.get(room.part)?.0.to_owned();
            let bead = quick_fillet(pick, parts, over_round::scaled(size, room.share), face, None)?;
            Some((bead, vec![WeldNotice::LegCapped { part, rising: room.rising, asked: room.asked, legs: room.fits }]))
        };
        // (a leg that runs on over a rounded edge)
        let over = || over_round::quick(pick, parts, size, face).filter(|(_, k, _)| *k < 1.0).map(|(bead, _, told)| (bead, told));
        let (bead, mut told) = on_flats().or_else(over)?;
        told.extend(own.map(|(_, lowered)| lowered));
        Some((bead, told))
    };
    picks.iter().filter_map(alone).collect()
}

/// How the size built is named after the notice that it is not the one asked.
pub(crate) const NAMED: &str = "The largest size that fits";

/// Said beside [`WeldNotice::SizeReduced`] where only some of the weld's joints are that small ([`on_some`]).
pub(crate) const ON_SOME: &str = "The weld's other joints have more room: their beads are larger, up to the size asked.";

/// [`ON_SOME`], where the `shares` of the size asked that the joints are laid at are not all one. `leg` (mm): the leg
/// asked; two that fit are each found to [`END_FIT`].
pub(super) fn on_some(shares: impl IntoIterator<Item = f64>, leg: f64) -> Option<WeldNotice> {
    let (least, most) = shares.into_iter().fold((f64::INFINITY, 0.0_f64), |(least, most), k| (least.min(k), most.max(k)));
    ((most - least) * leg > 2.0 * END_FIT).then(|| WeldNotice::Curved(ON_SOME.to_owned()))
}

/// The smallest share of the size asked that `notices` tell of.
pub(super) fn share_told(notices: &[WeldNotice]) -> f64 {
    notices.iter().filter_map(|n| if let WeldNotice::SizeReduced { share } = n { Some(*share) } else { None }).fold(1.0, f64::min)
}

/// The size in mm said beside `notices`' [`WeldNotice::SizeReduced`], and which side it is where the other
/// (`far`) may have its own (B41-10). Said again, the new one stands.
pub(super) fn told(s: &WeldSettings, far: bool, notices: &mut Vec<WeldNotice>) {
    notices.retain(|n| !matches!(n, WeldNotice::Curved(words) if words.starts_with(NAMED)));
    let reduced = |(i, n): (usize, &WeldNotice)| if let WeldNotice::SizeReduced { share } = n { Some((i, *share)) } else { None };
    let (Some((at, share)), Ok(size)) = (notices.iter().enumerate().find_map(reduced), fillet_size(s)) else { return };
    // (down to a hundredth: typed as the size, it fits)
    let mm = |asked: f64| (100.0 * share * asked + 1e-6).floor() / 100.0;
    let words = match size {
        FilletSize::Throat(a) => format!("a {:.2} mm, not {a:.2} mm", mm(a)),
        FilletSize::Legs([z, wide]) if (z - wide).abs() < 1e-9 => format!("z {:.2} mm, not {z:.2} mm", mm(z)),
        FilletSize::Legs([z1, z2]) => format!("z1 {:.2} and z2 {:.2} mm, not {z1:.2} and {z2:.2} mm", mm(z1), mm(z2)),
    };
    let side = match (far, s.both_sides) {
        (true, _) => " on the other side",
        (false, true) => " on the arrow side",
        (false, false) => "",
    };
    notices.insert(at + 1, WeldNotice::Curved(format!("{NAMED}{side}: {words}.")));
}
