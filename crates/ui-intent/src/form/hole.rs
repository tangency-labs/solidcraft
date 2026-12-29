/// A size the section shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoleDimension {
    /// The counterbore's or the countersink's diameter, across the top.
    TopDiameter,
    CbDepth,
    CsAngle,
    Depth,
    ThreadDepth,
    Diameter,
    TipAngle,
    /// The far-side seat's sizes (#17908), at the bottom: its depth or angle, then its diameter
    /// across the face the hole comes out of. A rear recess (#37693) has the material left between
    /// it and the hole in place of the depth.
    FarDepth,
    FarAngle,
    FarDiameter,
}

impl HoleDimension {
    /// The field's name, as the rows had it (scenarios find `dialog:<name>`). `kind` is the
    /// Hole Type for the near-side sizes, and the Far Side choice for the far ones.
    pub fn label(self, kind: usize) -> &'static str {
        match self {
            HoleDimension::FarDiameter if kind == 2 => "ui.hole_far_cs_diameter",
            HoleDimension::FarDiameter if kind == 3 => "ui.hole_recess_diameter",
            HoleDimension::FarDepth if kind == 3 => "ui.hole_recess_wall",
            HoleDimension::FarDiameter => "ui.hole_far_cb_diameter",
            HoleDimension::FarDepth => "ui.hole_far_cb_depth",
            HoleDimension::FarAngle => "ui.hole_far_cs_angle",
            HoleDimension::TopDiameter if kind == 2 => "Countersink Ø",
            HoleDimension::TopDiameter => "Counterbore Ø",
            HoleDimension::CbDepth => "Counterbore depth",
            HoleDimension::CsAngle => "Countersink angle",
            HoleDimension::Depth => "Depth",
            HoleDimension::ThreadDepth => "Thread depth",
            HoleDimension::Diameter => "Diameter",
            HoleDimension::TipAngle => "Tip Angle",
        }
    }
}

/// What the picture is drawn from.
#[derive(Clone, Debug)]
pub struct HoleSection {
    pub kind: usize,
    pub through: bool,
    pub to_object: bool,
    pub angled: bool,
    pub tapped: bool,
    /// A clearance hole: the bolt's shank is drawn through it.
    pub clearance: bool,
    /// A schematic fraction: known blind extents use the entered lengths. To Object and
    /// Through All have no typed drill length, so partial tapping is shown as a shorter span.
    pub thread_fraction: f32,
    /// The bore's diameter over the counterbore's or countersink's (1 for a simple hole).
    pub ratio: f32,
    /// Head-clearance pocket depth divided by the countersink diameter; zero without a pocket.
    pub head_clearance: f32,
    /// How far the counterbore's wall leans out from the hole's axis, as drawn (radians, #37694): 0
    /// for a straight one. Its diameter is then the one at its floor.
    pub cb_lean: f32,
    /// Half the countersink's and the tip's angles (radians).
    pub cs_half: f32,
    pub tip_half: f32,
    /// The far-side seat (#17908): 0 none, 1 counterbore, 2 countersink, 3 a recess behind a blind
    /// hole (#37693), drawn when the hole isn't `through`; the bore's diameter over
    /// the seat's, and half the far countersink's angle (radians).
    pub far: usize,
    pub far_ratio: f32,
    pub far_half: f32,
    /// The far counterbore's `cb_lean`.
    pub far_lean: f32,
}
