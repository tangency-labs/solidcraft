//! What a weld runs from and to (#24180 W32): a face, a corner of a part or a plane at either end, each
//! with an offset. Saved with the weld and measured along its path at every build
//! ([`crate::weld_build`]), so the weld follows them; [`WeldSettings::extent`] keeps the last
//! numbers measured.

use serde::{Deserialize, Serialize};

use crate::weld::{WeldPick, WeldSettings};

/// The From and To limits of a weld. An end without one keeps the number typed for it: From's the
/// start, To's the length.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WeldLimits {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<WeldLimit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<WeldLimit>,
    /// With From alone and no length typed: the weld runs on to its path's end, however long that
    /// is, a closed path all the way round.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub to_end: bool,
    /// The From/To they measured when the weld was last built, the arrow side's and the other side's: what it
    /// keeps where one of them is gone. Given for each build, never saved.
    #[serde(skip)]
    pub last: Option<[[f64; 2]; 2]>,
}

/// One limit of a weld.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeldLimit {
    pub at: LimitAt,
    /// How much is left unwelded between the limit and the weld, along the path (mm); below 0 the
    /// weld goes past the limit.
    #[serde(default, skip_serializing_if = "none_left")]
    pub offset: f64,
    /// What the limit is on the model as it is now, where only the design can tell: given for each
    /// build, never saved.
    #[serde(skip)]
    pub now: Option<LimitNow>,
}

/// What a weld runs from or to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitAt {
    /// A face of a part: a flat one's whole plane counts, a curved one where the path meets it.
    Face(Box<WeldPick>),
    /// A corner of part `body`, found again by its persistent `name`: the place of the path nearest it.
    Vertex { point: [f64; 3], body: String, name: String },
    /// An origin plane, one of [`ORIGIN_PLANES`].
    Origin(String),
    /// A construction plane, by its feature's id.
    Plane(u64),
}

/// A limit on the model as it is now ([`WeldLimit::now`]).
#[derive(Clone, Debug, PartialEq)]
pub enum LimitNow {
    /// A plane through `point` square to `normal`.
    Plane { point: [f64; 3], normal: [f64; 3] },
    /// It is gone, and why: the weld stays as it was last measured.
    Lost(String),
}

fn none_left(offset: &f64) -> bool {
    *offset == 0.0
}

impl WeldLimits {
    /// Its limits, From's first.
    pub fn each(&self) -> impl Iterator<Item = &WeldLimit> {
        self.from.iter().chain(&self.to)
    }

    pub fn each_mut(&mut self) -> impl Iterator<Item = &mut WeldLimit> {
        self.from.iter_mut().chain(&mut self.to)
    }

    /// The parts its limits are on.
    pub fn bodies(&self) -> impl Iterator<Item = &str> {
        self.each().filter_map(|limit| match &limit.at {
            LimitAt::Face(pick) => pick.body.as_deref(),
            LimitAt::Vertex { body, .. } => Some(body.as_str()),
            LimitAt::Origin(_) | LimitAt::Plane(_) => None,
        })
    }

    /// Gives the parts `renamed` names anew their new names.
    pub fn rename_bodies(&mut self, renamed: impl Fn(&str) -> Option<String>) {
        for limit in self.each_mut() {
            let body = match &mut limit.at {
                LimitAt::Face(pick) => pick.body.as_mut(),
                LimitAt::Vertex { body, .. } => Some(body),
                LimitAt::Origin(_) | LimitAt::Plane(_) => None,
            };
            if let Some(body) = body
                && let Some(new) = renamed(body)
            {
                *body = new;
            }
        }
    }

    /// Without the persistent names, which the Weld panel does not send, and what is only given for a
    /// build.
    pub fn unnamed(&self) -> Self {
        let mut plain = Self { last: None, ..self.clone() };
        for limit in plain.each_mut() {
            limit.now = None;
            match &mut limit.at {
                LimitAt::Face(pick) => pick.name = None,
                LimitAt::Vertex { name, .. } => name.clear(),
                LimitAt::Origin(_) | LimitAt::Plane(_) => {}
            }
        }
        plain
    }

}

impl WeldSettings {
    /// What is typed of [`Self::extent`]: all of it for a weld without limits; else 0 for a number a
    /// limit measures, so two welds asked alike are alike whatever was measured last.
    pub fn extent_typed(&self) -> Option<[f64; 2]> {
        let Some(limits) = &self.limits else { return self.extent };
        let [start, length] = self.extent.unwrap_or_default();
        Some([if limits.from.is_some() { 0.0 } else { start }, if limits.to.is_some() || limits.to_end { 0.0 } else { length }])
    }

    /// Fills in the numbers its limits give with those they measured `last` on each side; a number typed stays
    /// as typed, also where the path's end cut it off.
    pub fn keep_measured(&mut self, last: Option<[[f64; 2]; 2]>) {
        let (Some(limits), Some([[start, length], _])) = (&mut self.limits, last) else { return };
        limits.last = last;
        let typed = self.extent.unwrap_or([0.0, length]);
        self.extent = Some([
            if limits.from.is_some() { start } else { typed[0] },
            if limits.to.is_some() || limits.to_end { length } else { typed[1] },
        ]);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;


    /// The numbers a limit measures count as 0, the ones typed as typed.
    #[test]
    fn only_typed_numbers_are_typed() {
        let limit = || Some(WeldLimit { at: LimitAt::Plane(3), offset: 0.0, now: None });
        let typed = |from, to, to_end| {
            let limits = Some(WeldLimits { from, to, to_end, last: None });
            WeldSettings { extent: Some([5.0, 20.0]), limits, ..WeldSettings::default() }.extent_typed()
        };
        assert_eq!(typed(limit(), None, false), Some([0.0, 20.0]));
        assert_eq!(typed(limit(), None, true), Some([0.0, 0.0]));
        assert_eq!(typed(None, limit(), false), Some([5.0, 0.0]));
        assert_eq!(WeldSettings { extent: Some([5.0, 20.0]), ..WeldSettings::default() }.extent_typed(), Some([5.0, 20.0]));
        let limits = Some(WeldLimits { from: limit(), ..WeldLimits::default() });
        let mut edited = WeldSettings { extent: Some([0.0, 25.0]), limits, ..WeldSettings::default() };
        edited.keep_measured(Some([[30.0, 10.0]; 2]));
        assert_eq!(edited.extent, Some([30.0, 25.0]), "the start as measured last, the length as typed, not the 10 left of the path");
    }
}
