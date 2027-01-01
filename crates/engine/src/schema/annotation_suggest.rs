//! Contracts and replies for what faces are for (`cmd/annotation_role.rs`) and the PMI suggested
//! from it (`cmd/annotation_suggest.rs`), #36625.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use solidcraft_doc::face_roles::{Load, Role, ValueSource};

use super::drawing_dimension::FaceParam;
use super::drawing_gdt::DatumRefParam;

/// A point or a direction in mm, in the design's frame.
pub type Xyz = [f64; 3];

/// What a face is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FunctionParam {
    /// The part rests on it.
    Support,
    /// It puts the part in the middle.
    Centring,
    /// It stops the part turning.
    LocatingPin,
    /// The part slides along it.
    SlidingGuide,
    /// It holds another part by interference.
    PressFit,
    /// The part comes up against it.
    Stop,
    /// A seal runs or sits on it.
    Seal,
    /// A screw or nut holds on it.
    Thread,
    /// A bearing or a hub sits on it.
    BearingSeat,
    /// A key drives it.
    Keyway,
    /// A retaining ring sits in it.
    RetainingGroove,
    /// Nothing touches it.
    Free,
}

macro_rules! same_words {
    ($param:ident, $model:ident: $($word:ident),+) => {
        impl From<$param> for $model {
            fn from(p: $param) -> $model {
                match p { $($param::$word => $model::$word),+ }
            }
        }
        impl From<$model> for $param {
            fn from(m: $model) -> $param {
                match m { $($model::$word => $param::$word),+ }
            }
        }
    };
}
same_words!(FunctionParam, Role: Support, Centring, LocatingPin, SlidingGuide, PressFit, Stop, Seal, Thread, BearingSeat, Keyway, RetainingGroove, Free);

/// How the load on a seat turns, seen from the seat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LoadParam {
    /// It turns against the seat.
    Rotating,
    /// It stays on one place of the seat.
    Stationary,
    /// Not known: a fit that depends on it stays open.
    Unknown,
}

impl From<Option<Load>> for LoadParam {
    fn from(load: Option<Load>) -> LoadParam {
        match load {
            Some(Load::Rotating) => LoadParam::Rotating,
            Some(Load::Stationary) => LoadParam::Stationary,
            None => LoadParam::Unknown,
        }
    }
}

impl LoadParam {
    pub(crate) fn load(self) -> Option<Load> {
        match self {
            LoadParam::Rotating => Some(Load::Rotating),
            LoadParam::Stationary => Some(Load::Stationary),
            LoadParam::Unknown => None,
        }
    }
}

/// Where a value comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SourceParam {
    /// Chosen for this design.
    #[default]
    Chosen,
    /// Required by the function, a standard or a customer.
    Required,
    /// What the supplier can hold: a capability, not a need.
    Supplier,
}
same_words!(SourceParam, ValueSource: Chosen, Required, Supplier);

/// A fit chosen on purpose: its class (`H7`, `k6`), where it comes from and why.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct FitParam {
    /// The class, such as `H7` or `k6`. An empty one takes the choice away.
    pub fit: String,
    #[serde(default)]
    pub source: SourceParam,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
}

/// How [`FaceParam`] is written: a point on the face, or its index among the body's faces.
#[derive(Clone, Debug, JsonSchema)]
#[schemars(untagged, deny_unknown_fields)]
pub enum FacePick {
    /// A point on the face, in the design's frame.
    At(Xyz),
    Point {
        point: Xyz,
        /// The occurrences from the root to the face's own, where its part is placed more than once.
        #[schemars(default)]
        path: Vec<u64>,
    },
    Index {
        /// The body's name.
        body: String,
        /// The face's index, as `model.faces` lists them.
        index: usize,
        #[schemars(default)]
        path: Vec<u64>,
    },
}

/// What is said about a function. A field left out keeps what a changed function has.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct RoleSet {
    /// The component the faces belong to (default 0, the design's root). Only for a new function.
    pub component: Option<u64>,
    /// The faces, 1 to 16. Giving others moves the function to them and keeps the rest.
    #[schemars(with = "Option<Vec<FacePick>>")]
    pub faces: Option<Vec<FaceParam>>,
    pub function: Option<FunctionParam>,
    /// Take the other pieces of a split plane or cylinder too, such as the other half of a cut bore. Without
    /// it they are only named in `compatible`.
    #[serde(default)]
    pub with_compatible: bool,
    /// The face of another part it works with.
    #[schemars(with = "Option<FacePick>")]
    pub mates_with: Option<FaceParam>,
    pub load: Option<LoadParam>,
    pub fit: Option<FitParam>,
    /// How much the tolerances on it may take together, in mm. 0 takes the budget away.
    pub budget_mm: Option<f64>,
}

/// What `annotation.role.set` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct RoleSetParams {
    /// The function to change; without it a new one is made.
    #[serde(default)]
    pub role: Option<u64>,
    pub set: RoleSet,
    #[serde(default)]
    pub dry_run: bool,
}

/// What `annotation.role.clear` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct RoleClearParams {
    pub role: u64,
}

/// What `annotation.role.list` takes.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct RoleListParams {
    /// Only this component's.
    #[serde(default)]
    pub component: Option<u64>,
}

/// A face of a function: its body, persistent name and a point on it.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct RoleFaceResult {
    pub body: String,
    pub name: String,
    pub path: Vec<u64>,
    pub at: Xyz,
}

/// The shape a function's faces have together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ContactWord {
    Flat,
    /// A cylinder inside material: a hole.
    Bore,
    /// A cylinder outside it: a shaft.
    Shaft,
    Other,
}

/// An annotation that was accepted from a function's suggestions and is still there.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct MadeResult {
    /// Which suggestion it was: `position`, `size`.
    pub suggestion: String,
    /// `datum`, `frame` or `dimension`.
    pub kind: String,
    /// The datum's or frame's id, or the dimension's.
    pub id: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plane: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceParam>,
}

/// One function.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct RoleResult {
    pub role: u64,
    pub component: u64,
    pub function: FunctionParam,
    pub faces: Vec<RoleFaceResult>,
    /// `ok` or `lost`: one of its faces is gone. Nothing is suggested for a lost one.
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shape: Option<ContactWord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mates_with: Option<RoleFaceResult>,
    pub load: LoadParam,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fit: Option<FitParam>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_mm: Option<f64>,
    /// Other faces on the same cylinder that aren't part of it: the other half of a cut bore.
    pub compatible: Vec<RoleFaceResult>,
    pub made: Vec<MadeResult>,
}

/// What `annotation.role.set` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RoleSetResult {
    #[serde(flatten)]
    pub role: RoleResult,
    pub changed: bool,
    pub dry_run: bool,
}

/// What `annotation.role.clear` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RoleClearResult {
    pub role: u64,
    /// The annotations accepted from it, which stay.
    pub kept: Vec<MadeResult>,
}

/// What `annotation.role.list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RoleListResult {
    pub roles: Vec<RoleResult>,
}

/// A function that isn't saved yet, or a change to a saved one that isn't.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DraftParam {
    /// What the suggestions call it: a short word of the caller's own. The suggestions of a changed
    /// one keep the saved function's id.
    #[serde(default)]
    pub key: Option<String>,
    /// The saved function it changes.
    #[serde(default)]
    pub role: Option<u64>,
    pub set: RoleSet,
}

/// A suggestion the person picked, with what they gave it.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct AcceptParam {
    /// The suggestion's id, such as `position:52`.
    pub id: String,
    /// A frame's tolerance, or the deviation each way (±) of a size or distance, in mm. SolidCraft
    /// never fills it in.
    #[serde(default)]
    pub value_mm: Option<f64>,
    /// Where the value comes from.
    #[serde(default)]
    pub source: SourceParam,
    /// A datum's letters, as they were shown.
    #[serde(default)]
    pub letters: Option<String>,
    /// Name these datums instead of the suggested ones.
    #[serde(default)]
    pub datums: Option<Vec<DatumRefParam>>,
    /// Its place on its plane, in mm.
    #[serde(default)]
    pub at: Option<[f64; 2]>,
}

/// What `annotation.suggest` takes.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct SuggestParams {
    /// The component (default 0, the design's root).
    #[serde(default)]
    pub component: u64,
    /// Only these saved functions (default: every one of the component).
    #[serde(default)]
    pub roles: Option<Vec<u64>>,
    /// Functions that aren't saved yet, or unsaved changes to saved ones.
    #[serde(default)]
    pub draft: Vec<DraftParam>,
    /// Saved functions to leave out, as if they were cleared.
    #[serde(default)]
    pub clear: Vec<u64>,
    /// The datum order, instead of the suggested one: up to three datums, each a list of functions
    /// (an id as text, or a draft's key). Two or more in one list are a common datum (A-B).
    #[serde(default)]
    pub order: Option<Vec<Vec<String>>>,
    /// The plane to put annotations on that can lie on any.
    #[serde(default)]
    pub plane: Option<u64>,
    /// The suggestions picked so far: `issues` says what stands in their way.
    #[serde(default)]
    pub accept: Vec<AcceptParam>,
}

/// What `annotation.suggest.accept` takes: what `annotation.suggest` does.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct SuggestAcceptParams {
    /// The component (default 0, the design's root).
    #[serde(default)]
    pub component: u64,
    #[serde(default)]
    pub roles: Option<Vec<u64>>,
    /// Unsaved functions, saved in the same step.
    #[serde(default)]
    pub draft: Vec<DraftParam>,
    /// Saved functions taken away in the same step. Their annotations stay.
    #[serde(default)]
    pub clear: Vec<u64>,
    #[serde(default)]
    pub order: Option<Vec<Vec<String>>>,
    #[serde(default)]
    pub plane: Option<u64>,
    /// The suggestions to make. None saves the functions alone.
    pub accept: Vec<AcceptParam>,
    /// Make everything, check it and take it back.
    #[serde(default)]
    pub dry_run: bool,
}

impl SuggestAcceptParams {
    pub(crate) fn suggest(self) -> SuggestParams {
        let SuggestAcceptParams { component, roles, draft, clear, order, plane, accept, dry_run: _ } = self;
        SuggestParams { component, roles, draft, clear, order, plane, accept }
    }
}

/// What a suggestion makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SuggestionKind {
    Datum,
    /// A feature control frame.
    Frame,
    /// A diameter.
    Size,
    /// A distance from a datum's face.
    Distance,
    /// A surface texture.
    Finish,
}

/// How a suggestion stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SuggestionState {
    /// It can be accepted as it is.
    Ready,
    /// It can be once it has a value.
    NeedsValue,
    /// The model has it already.
    Present,
    /// The model has another annotation for the same thing. That one is never changed.
    Conflict,
    /// It can't be made; `reason` says why.
    NotAvailable,
}

/// Which plane a suggestion goes on: one the component has, or a new one square to a view.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SuggestionPlane {
    Plane(u64),
    View(String),
}

/// One command that would make a suggestion.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct SuggestedCommand {
    pub command: String,
    pub params: serde_json::Value,
}

/// One suggestion.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct Suggestion {
    /// Its kind and function: `position:52`. The same on every call.
    pub id: String,
    /// The function it comes from: its id as text, or the draft's key.
    pub role: String,
    pub kind: SuggestionKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub characteristic: Option<String>,
    pub state: SuggestionState,
    /// Why it is suggested, or why it can't be made.
    pub reason: String,
    /// What to do about one that can't be made or meets another annotation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remedy: Option<String>,
    /// What stays open: `fit` for a size without one, `value` for a frame. Never filled in.
    pub open: Vec<String>,
    /// Why the fit stays open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_reason: Option<String>,
    /// The fit it has, when one was chosen for the function.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fit: Option<FitParam>,
    /// A diameter (⌀) zone.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub diameter: bool,
    /// A datum's letters: the next free ones, or those the model's datum has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub letters: Option<String>,
    /// The suggestions it needs, or annotations in their place.
    pub needs: Vec<String>,
    /// The datums it names: compartments, each the letters of its datums.
    pub datums: Vec<Vec<String>>,
    /// The annotation the model has: with `present` the same, with `conflict` another.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_model: Option<MadeResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plane: Option<SuggestionPlane>,
    /// Its place on that plane, in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 2]>,
    /// The commands that would make it alone, without a value it still needs.
    pub commands: Vec<SuggestedCommand>,
}

/// A turn a part can still make: about the line through `point` along `axis`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FreeTurnResult {
    pub axis: Xyz,
    pub point: Xyz,
}

/// What stays free.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FreeResult {
    /// Directions it can slide in.
    pub slides: Vec<Xyz>,
    pub turns: Vec<FreeTurnResult>,
    /// The same in words.
    pub text: String,
}

/// One datum of the order.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct OrderStep {
    /// Its functions; two or more are a common datum.
    pub roles: Vec<String>,
    pub letters: Vec<String>,
    /// Its suggestions.
    pub suggestions: Vec<String>,
    /// How many of the six movements it adds to those held before it.
    pub adds: usize,
    /// How many are held with it.
    pub holds: usize,
    pub free: FreeResult,
    pub reason: String,
}

/// Another datum order.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct OrderChoice {
    /// As `order` takes it.
    pub order: Vec<Vec<String>>,
    /// What each datum adds.
    pub adds: Vec<usize>,
    pub holds: usize,
    pub reason: String,
}

/// A way past an issue.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Remedy {
    #[serde(rename = "do")]
    pub act: RemedyAct,
    /// The suggestion it acts on.
    pub suggestion: String,
    /// The letters it names or uses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub letters: Option<String>,
    /// The datums the suggestion would name then, as `accept` takes them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub datums: Option<serde_json::Value>,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RemedyAct {
    /// Accept that suggestion too.
    Restore,
    /// Name a datum the model has.
    Bind,
    /// Leave the suggestion out.
    Omit,
    /// Use other letters.
    Letters,
    /// Give a value.
    Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IssueCode {
    /// No suggestion has this id now.
    Unknown,
    /// It is given twice.
    Twice,
    NeedsValue,
    BadValue,
    /// A datum was accepted without its letters.
    NeedsLetters,
    /// Its letters are another datum's now.
    LetterTaken,
    /// It names a datum that isn't accepted and isn't on the model.
    NeedsDatum,
    /// It controls a size that isn't accepted and isn't on the model.
    NeedsSize,
    /// The model has the same annotation already.
    Duplicate,
    /// The model has another annotation for the same thing.
    Conflict,
    NotAvailable,
    /// Its datums don't fit what it asks for.
    DoesNotFit,
    /// The command that makes it refused it.
    Refused,
    /// The tolerances on the function take more than its budget. Only a warning.
    OverBudget,
}

/// What stands in the way of an accepted suggestion, or should be looked at.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Issue {
    pub suggestion: String,
    pub code: IssueCode,
    /// Nothing is made while one of these is there.
    pub blocks: bool,
    pub reason: String,
    pub remedies: Vec<Remedy>,
}

/// A function in a suggestion's reply.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct SuggestedRole {
    /// Its id as text, or the draft's key.
    pub key: String,
    pub saved: bool,
    pub function: FunctionParam,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shape: Option<ContactWord>,
    pub faces: Vec<RoleFaceResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mates_with: Option<RoleFaceResult>,
    pub compatible: Vec<RoleFaceResult>,
}

/// What `annotation.suggest` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SuggestResult {
    pub component: u64,
    /// `iso` or `asme`: the standard the suggestions follow.
    pub standard: String,
    pub roles: Vec<SuggestedRole>,
    pub order: Vec<OrderStep>,
    /// How many of the six movements the order holds, and what stays free.
    pub holds: usize,
    pub free: FreeResult,
    pub alternatives: Vec<OrderChoice>,
    /// Where the faces alone don't decide.
    pub ambiguities: Vec<String>,
    pub suggestions: Vec<Suggestion>,
    /// About the suggestions in `accept`, and conflicts with the model's annotations.
    pub issues: Vec<Issue>,
}

/// What `annotation.suggest.accept` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SuggestAcceptResult {
    /// `false`: nothing at all was changed, and `issues` says why.
    pub applied: bool,
    pub dry_run: bool,
    pub created: Vec<Created>,
    /// The planes made for them.
    pub planes: Vec<u64>,
    /// The functions saved with them, by their ids.
    pub roles: Vec<u64>,
    pub issues: Vec<Issue>,
}

/// One annotation made from a suggestion.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct Created {
    pub suggestion: String,
    pub kind: String,
    pub id: serde_json::Value,
    pub plane: u64,
}
