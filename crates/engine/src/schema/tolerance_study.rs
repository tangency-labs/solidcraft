//! Contract and reply types for `tolerance.study.evaluate` in `cmd/tolerance_study.rs` (#36586).
//!
//! Unknown fields are refused in every parameter-check mode: a misspelt limit that is ignored would
//! pass for a met requirement.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What a size's numbers are in.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyUnit {
    /// A length in mm.
    Mm,
    /// An angle in degrees.
    Deg,
}

/// Where a variable's nominal size comes from.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyNominalInput {
    /// A length expression: a value with its unit (`"30 mm"`), a design parameter or a formula
    /// (`"span - 2 mm"`), evaluated now. A number without a unit is in mm. An angle (`"90 deg"`) makes
    /// the variable an angle, for the turns of a `chain`; it stays within two whole turns.
    Expression(String),
}

/// Two sizes of the variable's kind, the lower one first.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyLimitPair {
    /// The lower one, as an expression (`"-0.3 mm"`, `"-1 deg"`).
    pub lower: String,
    /// The upper one, as an expression. Must not be below `lower`.
    pub upper: String,
}

/// What the drawing allows.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyLimitsInput {
    /// Signed deviations from the nominal size: a shaft with -0.02/-0.05 has a `lower` of `"-0.05 mm"`
    /// and an `upper` of `"-0.02 mm"`.
    Deviations(StudyLimitPair),
    /// The smallest and the largest allowed size.
    Sizes(StudyLimitPair),
    /// The size does not vary.
    Exact,
}

/// One physical size that differs from build to build. Two parts made to one drawing are two
/// variables.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyVariableInput {
    /// Unique id, by which equations and the reply refer to this variable (at most 200 characters).
    pub id: String,
    /// Unique name for messages and the reply (at most 200 characters). Default: the id.
    #[serde(default)]
    pub name: Option<String>,
    /// The nominal size.
    pub nominal: StudyNominalInput,
    /// What the drawing allows. There is no default, so that a forgotten tolerance is not taken for a
    /// perfect part: a size without variation is `"exact"`.
    pub limits: StudyLimitsInput,
}

/// A variable times a factor: a row of a sum, or how far a step of a chain goes.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyTermInput {
    /// The id of one of the study's variables.
    pub variable: String,
    /// The factor the variable is taken with, finite and not 0. A positive one opens the gap, a
    /// negative one closes it.
    pub factor: f64,
}

/// How far a step of a chain goes.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum StudyAmountInput {
    /// Always this far, as an expression: a length in a move (`"100 mm"`), an angle in a turn
    /// (`"90 deg"`).
    Fixed(String),
    /// As far as a variable: a length in a move, an angle in a turn. The factor is 1 when left out.
    Variable(StudyStepVariable),
}

/// A variable in a step of a chain.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyStepVariable {
    /// The id of one of the study's variables.
    pub variable: String,
    /// The factor the variable is taken with, finite and not 0. Default: 1.
    #[serde(default)]
    pub factor: Option<f64>,
}

/// An axis.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyAxis {
    X,
    Y,
    Z,
}

/// The plane a flat chain keeps to.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyPlane {
    Xy,
    Yz,
    Zx,
}

/// A move along the current axes. Give at least one.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyMoveInput {
    /// Along x. Default: not at all.
    #[serde(default)]
    pub x: Option<StudyAmountInput>,
    /// Along y. Default: not at all.
    #[serde(default)]
    pub y: Option<StudyAmountInput>,
    /// Along z. Default: not at all.
    #[serde(default)]
    pub z: Option<StudyAmountInput>,
}

/// A turn about one axis through the current point, by the right-hand rule. To turn about another
/// point, move there, turn and move back.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyTurnInput {
    /// The axis.
    pub about: StudyAxis,
    /// The angle.
    pub by: StudyAmountInput,
}

/// One step of a chain, seen from where the steps before it have led.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyStepInput {
    /// A move.
    Move(StudyMoveInput),
    /// A turn.
    Turn(StudyTurnInput),
}

/// What is read at a chain's end.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyReadInput {
    /// The distance from the base.
    Distance,
    /// The position along a direction [x, y, z] of the base's frame; its length does not matter.
    Along([f64; 3]),
}

/// A run of moves and turns from a base to the measured point, in a plane or in space.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyChainInput {
    /// Makes the chain flat: a step that leaves this plane is refused. Default: free in space.
    #[serde(default)]
    pub plane: Option<StudyPlane>,
    /// 1 to 256 steps over at most 62 variables; a move counts once for each of its axes. A variable
    /// in several steps is one size.
    pub steps: Vec<StudyStepInput>,
    /// What is read at the end.
    pub read: StudyReadInput,
}

/// How variables make up a measure: either `constant` plus the rows of `linear`, or a `chain`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyEquationInput {
    /// 1 to 256 rows, each a variable times its factor. A variable in several rows is one size: its
    /// factors add up first, so x - x is 0. Not with `chain`.
    #[serde(default)]
    pub linear: Option<Vec<StudyTermInput>>,
    /// A fixed length, as an expression (`"11 mm"`), only with `linear`. Default: 0.
    #[serde(default)]
    pub constant: Option<String>,
    /// Moves and turns from a base to the measured point. Not with `linear`.
    #[serde(default)]
    pub chain: Option<StudyChainInput>,
}

/// What a measure must keep to. Reaching a limit meets it; a side left out is not checked.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyRequirementInput {
    /// Smallest allowed value, as a length expression. Default: no lower limit.
    #[serde(default)]
    pub lower: Option<String>,
    /// Largest allowed value, as a length expression. Default: no upper limit.
    #[serde(default)]
    pub upper: Option<String>,
    /// The value aimed at, as a length expression. It never decides whether the requirement is met.
    #[serde(default)]
    pub target: Option<String>,
}

/// Whether a round fit is read across its diameter or its radius. A label only: a factor of 1/2
/// belongs in the equation.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyReading {
    /// Across the diameter.
    Diametral,
    /// On one side.
    Radial,
}

/// A resulting gap, overlap or offset: the closing dimension of a chain.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyMeasureInput {
    /// Unique id (at most 200 characters).
    pub id: String,
    /// Unique name for messages and the reply (at most 200 characters). Default: the id.
    #[serde(default)]
    pub name: Option<String>,
    /// How it is made up of the variables.
    pub equation: StudyEquationInput,
    /// What it must keep to. Default: nothing; it is then evaluated and not checked.
    #[serde(default)]
    pub requirement: Option<StudyRequirementInput>,
    /// Label for a round fit. Default: none.
    #[serde(default)]
    pub reading: Option<StudyReading>,
}

/// A complete study: the sizes that vary and what they result in.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyDefinition {
    /// The study's name, returned with the result. Default: none.
    #[serde(default)]
    pub name: Option<String>,
    /// 1 to 256 sizes that vary.
    pub variables: Vec<StudyVariableInput>,
    /// 1 to 64 measures to evaluate.
    pub measures: Vec<StudyMeasureInput>,
}

/// `tolerance.study.evaluate`: nominal value and worst case of the gaps a study describes, checked
/// against both limits of their requirements.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToleranceStudyParams {
    /// The study to evaluate. Nothing is saved.
    pub definition: StudyDefinition,
}

/// Where in its limits a size is.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyPlace {
    /// At the lower limit.
    Lower,
    /// At the upper limit.
    Upper,
    /// Between them, where a turn has its extreme.
    Inside,
}

/// A lower or an upper limit.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyLimit {
    /// The lower limit.
    Lower,
    /// The upper limit.
    Upper,
}

/// How a worst case stands to a requirement.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyStatus {
    /// Every limit is kept.
    Met,
    /// A limit is reached and none is passed. This meets the requirement.
    AtLimit,
    /// A limit is passed.
    Violated,
    /// A limit lies between the worst values found and the guaranteed ones of a `chain`, and none is
    /// known to be passed. This does not meet the requirement.
    Undecided,
    /// No limit is given.
    Open,
}

/// The lowest and the highest value in mm.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
pub struct StudyRange {
    /// The lowest value.
    pub lower: f64,
    /// The highest value.
    pub upper: f64,
}

/// A value in mm for each limit the requirement has.
#[derive(Debug, Clone, Copy, Default, Serialize, JsonSchema)]
pub struct StudySides {
    /// For the lower limit. Absent when it is open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lower: Option<f64>,
    /// For the upper limit. Absent when it is open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upper: Option<f64>,
}

/// A chain as a straight-line equation near nominal: `constant` plus each variable times its
/// `factor`, angles in radians. An estimate only: it can miss the worst case either way.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
pub struct StudyLinearEstimate {
    /// The part no variable changes, in mm.
    pub constant: f64,
    /// The estimate's lowest value in mm.
    pub lower: f64,
    /// The estimate's highest value in mm.
    pub upper: f64,
}

/// The value aimed at.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
pub struct StudyTarget {
    /// The target in mm.
    pub value: f64,
    /// Nominal value less target, in mm. It decides nothing.
    pub distance: f64,
}

/// What one variable adds to a measure, and its size at either end of the worst case.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyContribution {
    /// The variable's id.
    pub variable: String,
    /// The variable's name.
    pub name: String,
    /// What its sizes here are in.
    pub unit: StudyUnit,
    /// How far the measure moves at nominal for each mm of the variable, or for each radian of an
    /// angle. In a sum, its factors added up. Absent for a distance that is 0 at nominal, which has no
    /// direction to change in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub factor: Option<f64>,
    /// Its nominal size, as evaluated now.
    pub nominal: f64,
    /// Its size where the measure is lowest.
    pub size_at_lower: f64,
    /// Its size where the measure is highest.
    pub size_at_upper: f64,
    /// How far it moves the measure from nominal to its lowest value, in mm. In a `chain`: how far
    /// the lowest value comes back with this variable alone at nominal, so these need not add up.
    pub to_lower: f64,
    /// How far it moves the measure from nominal to its highest value, in mm.
    pub to_upper: f64,
}

/// One variable behind a violated limit.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyCause {
    /// The variable's id.
    pub variable: String,
    /// The variable's name.
    pub name: String,
    /// Where in its own limits the variable is in this worst case.
    pub at: StudyPlace,
    /// The variable's size there, in mm or degrees.
    pub size: f64,
    /// How far it moves the measure towards the limit, in mm, with its sign, as in `contributions`.
    pub shift: f64,
}

/// A limit of the requirement that the worst case passes.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyViolation {
    /// Which limit.
    pub limit: StudyLimit,
    /// The limit's value in mm.
    pub required: f64,
    /// The worst value found on that side in mm.
    pub actual: f64,
    /// How far `actual` is past `required`, in mm, above 0.
    pub by: f64,
    /// Whether the nominal value is past the limit too. Where every variable's limits enclose its
    /// nominal size, tighter tolerances alone cannot meet it then.
    pub nominal_outside: bool,
    /// The variables whose tolerance moves the measure towards this limit, the largest move first.
    /// Empty when only the nominal value is wrong.
    pub causes: Vec<StudyCause>,
}

/// One evaluated measure.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyMeasureReport {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The request's label for a round fit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reading: Option<StudyReading>,
    /// Its value in mm with every variable at nominal.
    pub nominal: f64,
    /// Every build within the drawing limits falls in here. In a sum both ends can occur; in a `chain`
    /// they enclose what can, see `found`.
    pub worst_case: StudyRange,
    /// For a `chain`: the worst values that real sizes within the limits were found to give, at
    /// `size_at_lower` and `size_at_upper`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub found: Option<StudyRange>,
    /// For a `chain`: its straight-line estimate, which decides nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linear_estimate: Option<StudyLinearEstimate>,
    /// The limits it was checked against, in mm. Empty when all are open.
    pub required: StudySides,
    /// How far the worst case keeps inside each limit, in mm. Below 0 is violated or
    /// undecided, 0 is at the limit.
    pub margins: StudySides,
    /// The target and the nominal value's distance from it. Absent without a target.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<StudyTarget>,
    /// How the worst case stands to the requirement.
    pub status: StudyStatus,
    /// The violated limits, the lower one first, with the variables behind them.
    pub violations: Vec<StudyViolation>,
    /// The undecided limits, the lower one first. Absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub undecided: Vec<StudyLimit>,
    /// What each variable of the equation adds, in the equation's order.
    pub contributions: Vec<StudyContribution>,
}

/// `tolerance.study.evaluate`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudyReply {
    /// The definition's name. Absent when it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether no measure is violated or undecided. True also when no limit is given.
    pub satisfied: bool,
    /// The measures in the definition's order.
    pub measures: Vec<StudyMeasureReport>,
}
