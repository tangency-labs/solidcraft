//! The size that fits, where the builder made one smaller or left a joint out for it: as a value, for the command
//! that takes it over (the words are rounded, and may be in another unit).
use std::collections::BTreeMap;

use super::WeldNotice;
use crate::weld::WeldSettings;

/// A size that fits, in mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SizeFit {
    /// The size it is: one of [`crate::weld::size_keys`], or `leg`, a fillet's leg however it is sized.
    pub key: &'static str,
    /// The size asked that is too large, where the builder says it.
    pub asked: Option<f64>,
    /// The largest that fits.
    pub fits: f64,
    /// Whose size it is: the other side's, or the arrow side's; None: not said, or both sides'.
    pub other: Option<bool>,
}

impl SizeFit {
    /// A size told by the builder; none where nothing of any size fits.
    fn told(key: &'static str, asked: Option<f64>, fits: f64) -> Option<Self> {
        (fits > 0.0).then_some(Self { key, asked, fits, other: None })
    }

    /// `mm` as a size box in units of `mm_per_unit` mm holds it: cut down to 0.01 mm, or as fine in a larger unit.
    /// Rounded up it would not fit.
    fn in_box(mm: f64, mm_per_unit: f64) -> f64 {
        let parts = if mm_per_unit > 100.0 {
            100_000.0
        } else if mm_per_unit > 1.0 {
            10_000.0
        } else {
            100.0
        };
        crate::weld_spot::cut_down(mm / mm_per_unit, parts)
    }

    /// Make the sizes of one side, a weld of `weld_type`, no larger than this one.
    fn put(&self, weld_type: &str, size: &mut BTreeMap<String, f64>, legs_per_throat: f64, mm_per_unit: f64) {
        // (within half of the hundredth it is told to, the size asked)
        let was_asked = |now: f64| self.asked.is_none_or(|asked| (now - asked).abs() <= 0.005);
        let mut least = |key: &str, mm: f64| {
            let most = Self::in_box(mm, mm_per_unit) * mm_per_unit;
            if let Some(now) = size.get_mut(key).filter(|now| most > 0.0 && **now > most + 1e-9 && was_asked(**now)) {
                *now = most;
            }
        };
        match self.key {
            "leg" if weld_type != "fillet" => {}
            "leg" => {
                ["z", "z1", "z2"].into_iter().for_each(|key| least(key, self.fits));
                least("a", self.fits / legs_per_throat);
            }
            "h" => ["h", "h2"].into_iter().for_each(|key| least(key, self.fits)),
            key => least(key, self.fits),
        }
    }

    /// Each of the sizes `asked` that was `drawn` smaller.
    pub(crate) fn drawn(asked: &BTreeMap<String, f64>, drawn: &BTreeMap<String, f64>, other: Option<bool>) -> impl Iterator<Item = Self> {
        ["a", "z", "z1", "z2", "s", "w", "d"].into_iter().filter_map(move |key| {
            let (asked, fits) = (*asked.get(key)?, *drawn.get(key)?);
            (fits > 0.0 && fits < asked - 1e-9).then_some(Self { key, asked: None, fits, other })
        })
    }
}

impl WeldSettings {
    /// These settings at the sizes that fit ([`Self::sizes_that_fit`]), each as a box in units of `mm_per_unit` mm holds it.
    /// `legs_per_throat`: how many times its throat a fillet's leg is, on the arrow side and on the other. None where
    /// they change nothing.
    pub fn at_fits(&self, fits: &[SizeFit], legs_per_throat: [f64; 2], mm_per_unit: f64) -> Option<Self> {
        let mut at = self.clone();
        for fit in fits {
            let own = at.other_side.as_mut().filter(|_| self.both_sides);
            // (one size for both sides is the arrow side's)
            if own.is_none() || fit.other != Some(true) {
                fit.put(&self.weld_type, &mut at.size, legs_per_throat[0], mm_per_unit);
            }
            if let Some(other) = own.filter(|_| fit.other != Some(false)) {
                fit.put(&other.weld_type, &mut other.size, legs_per_throat[1], mm_per_unit);
            }
        }
        (at != *self).then_some(at)
    }
}

impl WeldNotice {
    /// The size that would build what this left out or made smaller, where it names one.
    pub fn fit(&self) -> Option<SizeFit> {
        match *self {
            Self::JointsTooNarrow { fits, .. } => SizeFit::told("leg", None, fits?),
            Self::FaceHeightReduced { asked, height } => SizeFit::told("h", Some(asked), height),
            Self::FaceDepthReduced { asked, depth } => SizeFit::told("h", Some(asked), depth),
            _ => None,
        }
    }
}
