/// Why a band cannot be raised where it would leave no sound face beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LipRefusal {
    /// The band is as wide as the rim (to within the model's tolerance): no face would be left.
    #[error("the band is as wide as the rim, so no face is left beside it")]
    BandFillsRim,
    /// The band's far edge crosses the rim's other edge in some places only.
    #[error("the band's far edge crosses the rim's other edge in part, so the face left beside it has no single side")]
    BandCrossesRim,
    /// The band's far edge crosses itself, where the face is narrower than twice the band.
    #[error("the band's far edge crosses itself where the face is narrower than twice the band")]
    BandCrossesItself,
    /// A rim edge of a curve the band cannot follow, such as the ellipse a tilted cut leaves.
    #[error("not supported yet: a rim edge that is {0}; a lip follows only lines and arcs")]
    RimCurve(&'static str),
}
