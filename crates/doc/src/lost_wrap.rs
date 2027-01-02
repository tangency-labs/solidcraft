//! What a wrapped sketch says when one of its picks must be made again: what is wrong, which features
//! made what is gone, and what to do. The interface reads it back here to say it in its language.

const MADE_BY: &str = " (made by ";

/// What is wrong with a pick of a wrapped sketch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WrapLoss {
    FaceUnnamed,
    FaceGone,
    /// The face's name finds faces that are not on one cylinder or cone.
    FaceSeveral,
    CornerGone,
    EdgeGone,
    PointGone,
    CornerSeveral,
    /// The edge gives neither a height on the face nor a way round it.
    EdgeOff,
    /// The face's axis is square to the way that was up.
    UpLost,
    /// The sketch looks along the axis.
    FacesAlong,
    /// The sketch's x axis runs along the axis.
    RightAlong,
    /// With nothing picked to place it by, it is at the cone's tip or past it.
    PastTip,
    CornerPastTip,
    PointPastTip,
    CornerOnAxis,
    PointOnAxis,
    /// The face is a spline's now, with no axis, and nothing is picked to place the sketch by.
    NoAxis,
    /// On a spline face: where its straight lines meet, or past that.
    PlaceNarrow,
    /// On a spline face: as near to two places of it.
    PlaceTwice,
    /// On a spline face: past an end of it, across its straight lines.
    PlacePastEnd,
}

impl WrapLoss {
    pub const ALL: &[WrapLoss] = &[
        WrapLoss::FaceUnnamed,
        WrapLoss::FaceGone,
        WrapLoss::FaceSeveral,
        WrapLoss::CornerGone,
        WrapLoss::EdgeGone,
        WrapLoss::PointGone,
        WrapLoss::CornerSeveral,
        WrapLoss::EdgeOff,
        WrapLoss::UpLost,
        WrapLoss::FacesAlong,
        WrapLoss::RightAlong,
        WrapLoss::PastTip,
        WrapLoss::CornerPastTip,
        WrapLoss::PointPastTip,
        WrapLoss::CornerOnAxis,
        WrapLoss::PointOnAxis,
        WrapLoss::NoAxis,
        WrapLoss::PlaceNarrow,
        WrapLoss::PlaceTwice,
        WrapLoss::PlacePastEnd,
    ];

    /// What is wrong, as the words before and after the name of the face's body.
    fn wrong(self) -> (&'static str, &'static str) {
        match self {
            WrapLoss::FaceUnnamed => ("the face of the sketch wrapped round `", "` was not saved by name"),
            WrapLoss::FaceGone => ("the face the sketch wrapped round `", "` lies on is gone"),
            WrapLoss::FaceSeveral => ("the face the sketch wrapped round `", "` lies on is several round faces now"),
            WrapLoss::CornerGone => ("the corner the sketch wrapped round `", "` is placed by is gone"),
            WrapLoss::EdgeGone => ("the edge the sketch wrapped round `", "` is placed by is gone"),
            WrapLoss::PointGone => ("the sketch point the sketch wrapped round `", "` is placed by is gone"),
            WrapLoss::CornerSeveral => ("the corner the sketch wrapped round `", "` is placed by is several corners now"),
            WrapLoss::EdgeOff => ("the edge the sketch wrapped round `", "` is placed by no longer runs round the face or along it at one place"),
            WrapLoss::UpLost => ("the face the sketch wrapped round `", "` lies on has turned square to the way that was up for the sketch"),
            WrapLoss::FacesAlong => ("the sketch wrapped round `", "` now faces along the face's axis, which gives no side to lay it on"),
            WrapLoss::RightAlong => ("the sketch wrapped round `", "` now has its x axis along the face's axis, which gives no side to lay it on"),
            WrapLoss::PastTip => ("the sketch wrapped round `", "` would lie level with the cone's tip or past it"),
            WrapLoss::CornerPastTip => ("the corner the sketch wrapped round `", "` is placed by is at the cone's tip or past it"),
            WrapLoss::PointPastTip => ("the sketch point the sketch wrapped round `", "` is placed by is at the cone's tip or past it"),
            WrapLoss::CornerOnAxis => ("the corner the sketch wrapped round `", "` is placed by is on the face's axis"),
            WrapLoss::PointOnAxis => ("the sketch point the sketch wrapped round `", "` is placed by is on the face's axis"),
            WrapLoss::NoAxis => ("the face the sketch wrapped round `", "` lies on has no axis now to lay the sketch by"),
            WrapLoss::PlaceNarrow => ("what the sketch wrapped round `", "` is placed by is where the face narrows to a point, or past that"),
            WrapLoss::PlaceTwice => ("what the sketch wrapped round `", "` is placed by is as near to two places of the face"),
            WrapLoss::PlacePastEnd => ("what the sketch wrapped round `", "` is placed by lies past the end of the face"),
        }
    }

    /// What to do.
    #[must_use]
    pub fn then(self) -> WrapRepair {
        match self {
            WrapLoss::FaceUnnamed | WrapLoss::FaceGone | WrapLoss::FaceSeveral => WrapRepair::PickFace,
            WrapLoss::CornerGone | WrapLoss::EdgeGone | WrapLoss::PointGone | WrapLoss::CornerSeveral | WrapLoss::EdgeOff => WrapRepair::PickAnother,
            WrapLoss::UpLost => WrapRepair::ChooseUp,
            WrapLoss::FacesAlong
            | WrapLoss::RightAlong
            | WrapLoss::PastTip
            | WrapLoss::CornerPastTip
            | WrapLoss::PointPastTip
            | WrapLoss::CornerOnAxis
            | WrapLoss::PointOnAxis
            | WrapLoss::NoAxis
            | WrapLoss::PlaceNarrow
            | WrapLoss::PlaceTwice
            | WrapLoss::PlacePastEnd => WrapRepair::PlaceIt,
        }
    }
}

/// What mends a [`WrapLoss`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WrapRepair {
    PickFace,
    PickAnother,
    PlaceIt,
    ChooseUp,
}

impl WrapRepair {
    fn says(self) -> &'static str {
        match self {
            WrapRepair::PickFace => "edit the wrap and pick the face again, or undo what removed it",
            WrapRepair::PickAnother => "edit the wrap and pick another corner, edge or sketch point, or undo what removed it",
            WrapRepair::PlaceIt => "edit the wrap and pick a corner, an edge or a sketch point to place it by",
            WrapRepair::ChooseUp => "edit the wrap to choose the way up again",
        }
    }
}

/// A wrapped sketch that must have a pick made again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LostWrap<'a> {
    pub loss: WrapLoss,
    /// The body of its face.
    pub body: &'a str,
    /// The features that made what is gone, `Extrude1, Fillet2`; empty where that is not known.
    pub from: &'a str,
}

impl<'a> LostWrap<'a> {
    /// The whole sentence.
    #[must_use]
    pub fn sentence(&self) -> String {
        let (before, after) = self.loss.wrong();
        let from = if self.from.is_empty() { String::new() } else { format!("{MADE_BY}{})", self.from) };
        format!("{before}{}{after}{from}: {}", self.body, self.loss.then().says())
    }

    /// A [`Self::sentence`] read back.
    fn read(text: &'a str) -> Option<Self> {
        WrapLoss::ALL.iter().find_map(|&loss| {
            let (before, after) = loss.wrong();
            let rest = text.strip_prefix(before)?.strip_suffix(loss.then().says())?.strip_suffix(": ")?;
            if let Some(body) = rest.strip_suffix(after) {
                return Some(LostWrap { loss, body, from: "" });
            }
            // Where the sentence itself goes on: a name can have the same words in it.
            let (body, from) = rest.strip_suffix(')')?.split_once(&format!("{after}{MADE_BY}"))?;
            Some(LostWrap { loss, body, from })
        })
    }

    /// The sentences of several wraps, joined with `; `.
    fn read_all(mut text: &'a str) -> Option<Vec<Self>> {
        let mut out = Vec::new();
        loop {
            // The shortest first: read whole, two that begin and end alike look like one with a long body.
            let next = text.match_indices("; ").find_map(|(at, joint)| Some((Self::read(text.get(..at)?)?, text.get(at + joint.len()..)?)));
            let Some((one, rest)) = next else {
                out.push(Self::read(text)?);
                return Some(out);
            };
            out.push(one);
            text = rest;
        }
    }

    /// What a sketch says that lost picks of wraps and nothing else: its name (with what a downstream
    /// feature put before it; empty where the text has none) and each wrap. `None` for any other text.
    #[must_use]
    pub fn read_message(text: &'a str) -> Option<(&'a str, Vec<Self>)> {
        if let Some(wraps) = Self::read_all(text) {
            return Some(("", wraps));
        }
        text.match_indices(": ").find_map(|(at, colon)| Some((text.get(..at)?, Self::read_all(text.get(at + colon.len()..)?)?)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every sentence reads back as what it says, alone, with the features that made what is gone, under
    /// a sketch's name and beside others.
    #[test]
    fn what_a_lost_wrap_says_reads_back() {
        for &loss in WrapLoss::ALL {
            for (body, from) in [
                ("Bar", ""),
                ("A: b; c (d) `e`", "Extrude1, Fillet2"),
                ("Bar (made by me)", "Cut (made by owner)"),
                ("Bar (made by me)", ""),
                ("Bar", "Cut; deep: 2, Cut (made by owner), a: b; c"),
            ] {
                let wrap = LostWrap { loss, body, from };
                let other = LostWrap { loss: WrapLoss::EdgeGone, body: "Jar", from: "Cut (1)" };
                let (one, two) = (wrap.sentence(), other.sentence());
                assert_eq!(LostWrap::read_message(&one), Some(("", vec![wrap])));
                assert_eq!(LostWrap::read_message(&format!("My: marks: {one}")), Some(("My: marks", vec![wrap])));
                assert_eq!(LostWrap::read_message(&format!("Marks: {one}; {two}; {one}")), Some(("Marks", vec![wrap, other, wrap])));
                assert_eq!(LostWrap::read_message(&format!("Marks: {one}; and more")), None);
            }
        }
        for other in ["", "; ", ": ", "Marks: the face the sketch wrapped round `Bar` lies on is gone"] {
            assert_eq!(LostWrap::read_message(other), None, "{other}");
        }
    }
}
