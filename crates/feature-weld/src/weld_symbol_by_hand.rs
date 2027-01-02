//! Values set on a weld's symbol alone (AlexanderMech, 22 Dec 2026: the weld symbol editor "allows it
//! all, but notifies the user"): they change what the symbol says and never the bead. Only what was
//! set is kept, so the rest of the symbol goes on following the weld as it is built; a value cleared
//! follows it again.

use serde::{Deserialize, Deserializer, Serialize};

use crate::symbol_drawing::{Contour, Convention, Intermittent, Invalid, Kind, Result, Size, Weld, WeldSide, to_step};
use crate::weld::WeldSettings;

/// A `null` that is there says "left off the symbol": only a key left out follows the weld.
fn said<'de, T: Deserialize<'de>, D: Deserializer<'de>>(from: D) -> std::result::Result<Option<Option<T>>, D::Error> {
    Option::deserialize(from).map(Some)
}

/// A side given as `null` has nothing set on it.
fn side<'de, D: Deserializer<'de>>(from: D) -> std::result::Result<SideByHand, D::Error> {
    Option::deserialize(from).map(Option::unwrap_or_default)
}

/// What is set by hand on one side of a symbol. Each value: `None` follows the weld, `Some(None)`
/// (`null` in the file) is left off the symbol. Lengths in mm.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SideByHand {
    /// The elementary symbol; `Some(None)`: none on this side.
    #[serde(deserialize_with = "said", skip_serializing_if = "Option::is_none")]
    pub sign: Option<Option<Kind>>,
    #[serde(deserialize_with = "said", skip_serializing_if = "Option::is_none")]
    pub size: Option<Option<Size>>,
    #[serde(deserialize_with = "said", skip_serializing_if = "Option::is_none")]
    pub length_mm: Option<Option<f64>>,
    /// How many lengths; written only beside a pitch.
    #[serde(deserialize_with = "said", skip_serializing_if = "Option::is_none")]
    pub count: Option<Option<u16>>,
    /// Centre to centre; `Some(None)`: continuous.
    #[serde(deserialize_with = "said", skip_serializing_if = "Option::is_none")]
    pub pitch_mm: Option<Option<f64>>,
    #[serde(deserialize_with = "said", skip_serializing_if = "Option::is_none")]
    pub contour: Option<Option<Contour>>,
    /// A groove's root gap.
    #[serde(deserialize_with = "said", skip_serializing_if = "Option::is_none")]
    pub gap_mm: Option<Option<f64>>,
    /// A groove's included angle, degrees.
    #[serde(deserialize_with = "said", skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<Option<f64>>,
}

/// What is set by hand on a weld's symbol (`WeldSettings::symbol_by_hand`); what is left out follows
/// the weld.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SymbolByHand {
    #[serde(deserialize_with = "side", skip_serializing_if = "SideByHand::is_empty")]
    pub arrow_side: SideByHand,
    #[serde(deserialize_with = "side", skip_serializing_if = "SideByHand::is_empty")]
    pub other_side: SideByHand,
    /// The all-around circle, there or not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub all_round: Option<bool>,
    /// The field weld flag, there or not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<bool>,
    /// The lengths on one side opposite the spaces on the other, or not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub staggered: Option<bool>,
    #[serde(deserialize_with = "said", skip_serializing_if = "Option::is_none")]
    pub tail: Option<Option<String>>,
}

impl Kind {
    /// Every sign there is, for a list to choose from.
    pub const SIGNS: &'static [Self] = &[
        Self::Fillet,
        Self::SquareButt,
        Self::SingleVButt,
        Self::SingleBevelButt,
        Self::VBroadRootButt,
        Self::BevelBroadRootButt,
        Self::SingleUButt,
        Self::SingleJButt,
        Self::FlareVButt,
        Self::FlareBevelButt,
        Self::Edge,
        Self::Plug,
        Self::Spot,
        Self::ResistanceSpot,
        Self::Seam,
        Self::ResistanceSeam,
        Self::Stake,
        Self::Stud,
        Self::Surfacing,
        Self::BackingRun,
        Self::BackingStrip,
        Self::MeltThrough,
    ];
}

impl Size {
    /// Its numbers, each with the letter it is written with.
    pub fn parts(self) -> Vec<(&'static str, f64)> {
        match self {
            Self::Leg(z) => vec![("z", z)],
            Self::Throat(a) => vec![("a", a)],
            Self::DeepPenetrationThroat { total_mm, nominal_mm } => vec![("s", total_mm), ("a", nominal_mm)],
            Self::ButtPenetration(s) => vec![("s", s)],
            Self::UnequalLegs { first_mm, second_mm } => vec![("z1", first_mm), ("z2", second_mm)],
            Self::Nominal(v) => vec![("", v)],
            // (a hole filled full has no depth: its number still to be given)
            Self::Hole { wide_mm, slot, depth_mm } => vec![(if slot { "c" } else { "d" }, wide_mm), ("s", depth_mm.unwrap_or(0.0))],
        }
    }

    /// The size with number `n` of [`Self::parts`] changed to `v`.
    #[must_use]
    pub fn with_part(self, n: usize, v: f64) -> Self {
        match self {
            Self::Leg(_) => Self::Leg(v),
            Self::Throat(_) => Self::Throat(v),
            Self::ButtPenetration(_) => Self::ButtPenetration(v),
            Self::Nominal(_) => Self::Nominal(v),
            Self::Hole { slot, depth_mm, .. } if n == 0 => Self::Hole { wide_mm: v, slot, depth_mm },
            Self::Hole { wide_mm, slot, .. } => Self::Hole { wide_mm, slot, depth_mm: Some(v) },
            Self::DeepPenetrationThroat { total_mm, nominal_mm } => {
                let [total_mm, nominal_mm] = if n == 0 { [v, nominal_mm] } else { [total_mm, v] };
                Self::DeepPenetrationThroat { total_mm, nominal_mm }
            }
            Self::UnequalLegs { first_mm, second_mm } => {
                let [first_mm, second_mm] = if n == 0 { [v, second_mm] } else { [first_mm, v] };
                Self::UnequalLegs { first_mm, second_mm }
            }
        }
    }

    /// The size a sign of `kind` carries, its number still to be given; none for a backing. `by_leg`: the
    /// standard gives a fillet by its leg ([`crate::symbol_standard::Standard::by_leg`]).
    pub fn blank(kind: Kind, by_leg: bool) -> Option<Self> {
        Some(match kind {
            Kind::Fillet if by_leg => Self::Leg(0.0),
            Kind::Fillet => Self::Throat(0.0),
            Kind::Plug => Self::Hole { wide_mm: 0.0, slot: false, depth_mm: None },
            _ if kind.is_butt() => Self::ButtPenetration(0.0),
            _ if kind.takes_nominal() => Self::Nominal(0.0),
            _ => return None,
        })
    }
}

impl SideByHand {
    /// Nothing is set on this side.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The side `own` of the weld's own symbol with these values in place of its own.
    fn on(&self, own: Option<&WeldSide>) -> Result<Option<WeldSide>> {
        let mut out = match (self.sign, own) {
            (None, Some(own)) => own.clone(),
            (Some(Some(kind)), Some(own)) => {
                let mut out = WeldSide { kind, ..own.clone() };
                // (what the sign now there cannot carry is not kept from the weld's)
                if out.validate().is_err() {
                    (out.size, out.gap_mm, out.angle_deg, out.fillet, out.groove_depth_mm) = (None, None, None, None, None);
                }
                if out.validate().is_err() {
                    (out.length_mm, out.intermittent) = (None, None);
                }
                out
            }
            (Some(Some(kind)), None) => WeldSide {
                kind,
                size: None,
                length_mm: None,
                intermittent: None,
                contour: None,
                gap_mm: None,
                angle_deg: None,
                fillet: None,
                groove_depth_mm: None,
            },
            (None | Some(None), _) => {
                let rest = Self { sign: None, ..self.clone() };
                return if rest.is_empty() { Ok(None) } else { Err(Invalid("a value is set on a side that has no sign")) };
            }
        };
        out.size = match (self.size, out.size) {
            // (a plain number on a plug is its depth of filling: the hole read from the parts stays)
            (Some(Some(Size::Nominal(depth))), Some(Size::Hole { wide_mm, slot, .. })) => Some(Size::Hole { wide_mm, slot, depth_mm: Some(depth) }),
            (set, own) => set.unwrap_or(own),
        };
        out.length_mm = self.length_mm.unwrap_or(out.length_mm);
        out.contour = self.contour.unwrap_or(out.contour);
        out.gap_mm = self.gap_mm.unwrap_or(out.gap_mm);
        out.angle_deg = self.angle_deg.unwrap_or(out.angle_deg);
        let pitch = self.pitch_mm.unwrap_or(out.intermittent.map(|row| row.pitch_mm));
        let count = self.count.unwrap_or(out.intermittent.and_then(|row| row.count));
        if pitch.is_none() && matches!(self.count, Some(Some(_))) {
            return Err(Invalid("a count needs a pitch"));
        }
        let staggered = out.intermittent.is_some_and(|row| row.staggered);
        out.intermittent = pitch.map(|pitch_mm| Intermittent { count, pitch_mm, staggered });
        out.validate()?;
        Ok(Some(out))
    }

    /// These values on a side whose own sign is `own`, the weld's sign `there` across the line: where the weld has none
    /// here, a sign of its kind set with no size has the weld's, and follows it. (By its process a spot's or a seam's
    /// sign is another one: still its kind.)
    fn following(&self, own: Option<&WeldSide>, there: Option<&WeldSide>) -> Self {
        let seam = |kind: Kind| matches!(kind, Kind::Seam | Kind::ResistanceSeam | Kind::Stake);
        let alike = |a: Kind, b: Kind| a == b || (a.is_spot() && b.is_spot()) || (seam(a) && seam(b));
        let mut out = self.clone();
        if let (None, None, Some(Some(sign)), Some(there)) = (own, self.size, self.sign, there)
            && alike(sign, there.kind)
        {
            out.size = there.size.map(Some);
        }
        out
    }

    /// What `given` says other than `own`, both to a millionth of a mm, with the weld's own sign across the line
    /// `there` ([`Self::following`]); `exact` is `given` unrounded.
    fn between(own: Option<&WeldSide>, there: Option<&WeldSide>, given: Option<&WeldSide>, exact: Option<&WeldSide>) -> Self {
        let (Some(given), Some(exact)) = (given, exact) else {
            return Self { sign: own.map(|_| None), ..Self::default() };
        };
        // (a seam's sign as a stake weld is worked out from the parts, sign and size)
        let stake = given.kind == Kind::Stake && own.is_some_and(|own| matches!(own.kind, Kind::Seam | Kind::ResistanceSeam));
        let mut out = Self::default();
        if !stake && own.is_none_or(|own| own.kind != given.kind) {
            out.sign = Some(Some(given.kind));
        }
        let Ok(Some(base)) = out.following(own, there).on(own) else { return out };
        if !stake && base.size != given.size {
            out.size = Some(exact.size);
        }
        if base.length_mm != given.length_mm {
            out.length_mm = Some(exact.length_mm);
        }
        let pitch = |side: &WeldSide| side.intermittent.map(|row| row.pitch_mm);
        let count = |side: &WeldSide| side.intermittent.and_then(|row| row.count);
        if pitch(&base) != pitch(given) {
            out.pitch_mm = Some(pitch(exact));
        }
        if given.intermittent.is_some() && count(&base) != count(given) {
            out.count = Some(count(exact));
        }
        if base.contour != given.contour {
            out.contour = Some(exact.contour);
        }
        if base.gap_mm != given.gap_mm {
            out.gap_mm = Some(exact.gap_mm);
        }
        if base.angle_deg != given.angle_deg {
            out.angle_deg = Some(exact.angle_deg);
        }
        out
    }
}

impl SymbolByHand {
    /// Nothing is set: the symbol follows the weld.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// These values with each throat as the leg it is in the weld's own corner, where `convention` is AWS's,
    /// which writes no throat (A2.4:2012, Annex F5): the sign drawn takes a square corner. A leg, and every
    /// ISO size, stays as it was typed. `corners` and `mm_per_unit` as for [`WeldSettings::symbol_in_corners`].
    #[must_use]
    pub fn in_corners(&self, convention: Convention, corners: impl FnOnce() -> [Option<f64>; 2], mm_per_unit: f64) -> Self {
        let throat = |size: Option<Option<Size>>| match size.flatten() {
            Some(Size::Throat(a) | Size::DeepPenetrationThroat { nominal_mm: a, .. }) => Some(a),
            _ => None,
        };
        let mut out = self.clone();
        let throats = [throat(self.arrow_side.size), throat(self.other_side.size)];
        if !convention.standard().by_leg || throats == [None; 2] {
            return out;
        }
        for ((side, throat), per_throat) in [&mut out.arrow_side, &mut out.other_side].into_iter().zip(throats).zip(corners()) {
            if let (Some(a), Some(k)) = (throat, per_throat) {
                side.size = Some(Some(Size::Leg(to_step(a * k, convention.standard().size_step(mm_per_unit)))));
            }
        }
        out
    }

    /// A size is set by hand on one of its sides, or left off.
    pub fn sets_size(&self) -> bool {
        self.arrow_side.size.is_some() || self.other_side.size.is_some()
    }

    /// What `given`, a whole symbol, says other than `own`, the weld's.
    pub fn between(own: &Weld, given: &Weld) -> Self {
        // (lengths typed in inches come back a rounding apart)
        let [a, b] = [own, given].map(|w| w.map_lengths(|v| (v * 1e6).round() / 1e6));
        Self {
            arrow_side: SideByHand::between(a.arrow_side.as_ref(), a.other_side.as_ref(), b.arrow_side.as_ref(), given.arrow_side.as_ref()),
            other_side: SideByHand::between(a.other_side.as_ref(), a.arrow_side.as_ref(), b.other_side.as_ref(), given.other_side.as_ref()),
            all_round: (own.all_round != given.all_round).then_some(given.all_round),
            field: (own.field != given.field).then_some(given.field),
            staggered: (given.rows_on_both_sides() && own.is_staggered() != given.is_staggered()).then_some(given.is_staggered()),
            tail: (own.tail != given.tail).then(|| given.tail.clone()),
        }
    }

    /// The weld's `own` symbol with these values in place of its own, and why any of them is not
    /// taken: the side it is on then stays the weld's, or the whole symbol where they do not go
    /// together.
    pub fn on(&self, own: &Weld) -> (Weld, Vec<Invalid>) {
        self.on_if(own, false)
    }

    /// [`Self::on`] a symbol drawn in `convention`, which may let a weld laid in lengths go all round.
    pub fn on_in(&self, own: &Weld, convention: Convention) -> (Weld, Vec<Invalid>) {
        self.on_if(own, convention.standard().layout.round_in_lengths())
    }

    fn on_if(&self, own: &Weld, round_in_lengths: bool) -> (Weld, Vec<Invalid>) {
        let mut out = own.clone();
        let mut refused = Vec::new();
        let sides = [(&self.arrow_side, &mut out.arrow_side, &own.other_side), (&self.other_side, &mut out.other_side, &own.arrow_side)];
        for (by_hand, side, there) in sides {
            if by_hand.is_empty() {
                continue;
            }
            match by_hand.following(side.as_ref(), there.as_ref()).on(side.as_ref()) {
                Ok(set) => *side = set,
                Err(why) => refused.push(why),
            }
        }
        if let Some(staggered) = self.staggered {
            if out.rows_on_both_sides() {
                for row in [&mut out.arrow_side, &mut out.other_side].into_iter().flatten().filter_map(|side| side.intermittent.as_mut()) {
                    row.staggered = staggered;
                }
            } else if staggered {
                refused.push(Invalid("staggered needs lengths with a pitch on both sides"));
            }
        }
        out.all_round = self.all_round.unwrap_or(out.all_round);
        out.field = self.field.unwrap_or(out.field);
        if let Some(tail) = &self.tail {
            out.tail.clone_from(tail);
        }
        match out.valid(round_in_lengths) {
            Ok(()) => (out, refused),
            Err(why) => {
                refused.push(why);
                (own.clone(), refused)
            }
        }
    }
}

/// `value` as the symbol writes it, to a thousandth.
fn number(value: f64) -> String {
    format!("{}", (value * 1000.0).round() / 1000.0)
}

/// What `side` of a symbol says, each thing with its name; `""` where it says none.
fn words(side: &WeldSide) -> [(&'static str, String); 8] {
    let value = |v: Option<f64>| v.map(number).unwrap_or_default();
    let size = side.size.map(|size| {
        size.parts().into_iter().filter(|(_, v)| *v > 0.0).map(|(letter, v)| format!("{letter}{}", number(v))).collect::<Vec<_>>().join(" ")
    });
    let contour = side.contour.map_or("", |contour| match contour {
        Contour::Flush => "flat",
        Contour::Convex => "convex",
        Contour::Concave => "concave",
        Contour::ToesBlended => "toes blended",
    });
    [
        ("sign", side.kind.name().to_owned()),
        ("size", size.unwrap_or_default()),
        ("length", value(side.length_mm)),
        ("count", side.intermittent.and_then(|row| row.count).map(|n| n.to_string()).unwrap_or_default()),
        ("pitch", value(side.intermittent.map(|row| row.pitch_mm))),
        ("contour", contour.to_owned()),
        ("root gap", value(side.gap_mm)),
        ("angle", value(side.angle_deg)),
    ]
}

/// What the symbol `now` says other than `built`, both as they are drawn: "arrow side size a5 (the
/// weld: a3.8)".
fn differences(built: &Weld, now: &Weld) -> Vec<String> {
    let mut out = Vec::new();
    let mut tell = |what: String, now: &str, was: &str| {
        if now != was {
            let or_none = |text: &str| if text.is_empty() { "none".to_owned() } else { text.to_owned() };
            out.push(format!("{what} {} (the weld: {})", or_none(now), or_none(was)));
        }
    };
    for (name, was, now) in [("arrow side", &built.arrow_side, &now.arrow_side), ("other side", &built.other_side, &now.other_side)] {
        let (was, now) = (was.as_ref().map(words), now.as_ref().map(words));
        for n in 0..8 {
            let of =
                |words: &Option<[(&'static str, String); 8]>| words.as_ref().and_then(|w| w.get(n)).map(|(_, text)| text.clone()).unwrap_or_default();
            let Some((what, _)) = was.as_ref().or(now.as_ref()).and_then(|w| w.get(n)) else { continue };
            // (a side with no sign says nothing else)
            if n > 0 && now.is_none() {
                continue;
            }
            tell(format!("{name} {what}"), &of(&now), &of(&was));
        }
    }
    let yes = |on: bool| if on { "yes" } else { "no" };
    tell("all around".to_owned(), yes(now.all_round), yes(built.all_round));
    tell("field weld".to_owned(), yes(now.field), yes(built.field));
    tell("staggered".to_owned(), yes(now.is_staggered()), yes(built.is_staggered()));
    tell("tail".to_owned(), now.tail.as_deref().unwrap_or_default(), built.tail.as_deref().unwrap_or_default());
    out
}

impl WeldSettings {
    /// The convention its symbol is drawn in.
    ///
    /// # Errors
    /// [`Convention::named`]'s, for a standard this build does not know.
    pub fn convention(&self) -> Result<Convention> {
        // (what runs round three sides runs along a joint, and not all round it)
        let three_sides = self.three_sides && !self.all_around && matches!(self.weld_type.as_str(), "fillet" | "butt" | "edge");
        Convention::named(&self.symbol_standard).map(|convention| convention.of_weld(&self.root, three_sides))
    }

    /// These settings with the throats set on the symbol by hand read in the weld's corners
    /// ([`SymbolByHand::in_corners`]): what [`Self::symbol_set_by_hand`] and [`Self::symbol_told`] show.
    #[must_use]
    pub fn by_hand_in_corners(&self, corners: impl FnOnce() -> [Option<f64>; 2], mm_per_unit: f64) -> Self {
        let (Some(set), Ok(convention)) = (&self.symbol_by_hand, self.convention()) else { return self.clone() };
        Self { symbol_by_hand: Some(set.in_corners(convention, corners, mm_per_unit)), ..self.clone() }
    }

    /// `symbol`, the weld's as it is built, with what is set on the symbol by hand in place of its
    /// own. For a symbol to show this comes last, after what is read from the parts.
    #[must_use]
    pub fn symbol_set_by_hand(&self, symbol: Weld) -> Weld {
        match &self.symbol_by_hand {
            Some(by_hand) => self.by_hand_on(by_hand, &symbol).0,
            None => symbol,
        }
    }

    /// `by_hand` on the symbol `own`, in the weld's convention where this build knows it.
    fn by_hand_on(&self, by_hand: &SymbolByHand, own: &Weld) -> (Weld, Vec<Invalid>) {
        self.convention().map_or_else(|_| by_hand.on(own), |convention| by_hand.on_in(own, convention))
    }

    /// Why a value set on the symbol by hand cannot be shown on this weld's symbol.
    pub fn by_hand_refused(&self) -> Option<String> {
        let own = self.own_symbol(1.0).ok()?;
        self.by_hand_on(self.symbol_by_hand.as_ref()?, &own).1.first().map(|why| format!("set on the symbol: {}", why.0))
    }

    /// Where its symbol says something else than the weld, by the values set by hand: `built` is the
    /// symbol as built, before them, and the lengths told are in the design's unit of `mm_per_unit`
    /// mm. None where the two say the same.
    pub fn symbol_told(&self, built: &Weld, mm_per_unit: f64) -> Option<String> {
        let (now, refused) = self.by_hand_on(self.symbol_by_hand.as_ref()?, built);
        let convention = self.convention().ok()?;
        let mut said = differences(&built.shown(convention, mm_per_unit), &now.shown(convention, mm_per_unit));
        said.extend(refused.iter().map(|why| format!("a value set there no longer fits this weld and is not shown ({})", why.0)));
        (!said.is_empty()).then(|| said.join("; "))
    }
}
