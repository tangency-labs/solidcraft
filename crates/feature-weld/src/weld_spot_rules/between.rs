//! The pitch between the spots of two welds, by the rule [`super`] keeps inside one. A weld is built
//! alone, so the caller, which knows the others and the sheets they share, asks with what each told.

use super::{Metal, Short, SpotLaid, cut_down, len, pitch_source, sub};
use crate::weld_build::WeldNotice;

/// The spots a weld's builder told it laid.
pub fn spots_laid(notices: &[WeldNotice]) -> Vec<SpotLaid> {
    notices.iter().filter_map(|n| if let WeldNotice::SpotLaid(laid) = n { Some(SpotLaid::clone(laid)) } else { None }).collect()
}

/// A spot of a weld too near one of another.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpotsNear {
    own: u32,
    other: u32,
    found: Short,
    sheet: f64,
    metal: Metal,
    source: &'static str,
}

impl SpotsNear {
    /// How much of the pitch asked they keep: the least is the worst pair.
    pub fn share(&self) -> f64 {
        self.found.is / self.found.least
    }

    /// The rule in words, for the weld the first spot is of; `weld` names the other.
    pub fn text(&self, weld: &str) -> String {
        let Self { own, other, found, sheet, metal, source } = self;
        format!(
            "Spot {own} lies {:.2} mm from spot {other} of {weld}, centre to centre: {} sheets {sheet:.2} mm thick ask for at least \
             {:.2} mm ({source}). A notice only, the weld is not changed for it.",
            cut_down(found.is, 100.0),
            metal.word(),
            found.least
        )
    }
}

/// The worst pair of a weld's spots `own` and those another weld's builder told in `notices`, `None` where all
/// keep their pitch, by what the parts are made of, as `made_of` says. Of two spots on sheets of their own the
/// larger pitch is asked, as inside one weld.
pub fn spots_too_near(own: &[SpotLaid], notices: &[WeldNotice], made_of: impl Fn(&str) -> Option<Metal>) -> Option<SpotsNear> {
    let near = |a: &SpotLaid, b: &SpotLaid| {
        // (most lie far enough apart on any metal: what theirs is is not asked)
        let apart = len(sub(a.at, b.at));
        if a.over(b) || [a, b].iter().filter_map(|x| x.most_pitch()).all(|most| most <= apart) {
            return None;
        }
        let b = &b.clone().by_metal(&made_of);
        let asks = if b.pitch > a.pitch { b } else { a };
        let found = Short::of(len(sub(a.at, b.at)), asks.pitch?)?;
        Some(SpotsNear {
            own: a.spot,
            other: b.spot,
            found,
            sheet: asks.sheet,
            metal: asks.metal,
            source: pitch_source(asks.aws, asks.three, asks.metal),
        })
    };
    let others: Vec<&SpotLaid> = notices.iter().filter_map(|n| if let WeldNotice::SpotLaid(laid) = n { Some(&**laid) } else { None }).collect();
    let near = &near;
    own.iter().flat_map(|a| others.iter().filter_map(move |b| near(a, b))).min_by(|a, b| a.share().total_cmp(&b.share()))
}
