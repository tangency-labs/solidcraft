//! What faces of a part are for (#36625): one support, one bore that centres, a bearing seat. The
//! person says it, and `annotation.suggest` reads it to propose datums, fits and tolerances.
//!
//! - **Only the function is saved**, with what was said about it: the face it mates with, how the
//!   load on a seat turns, a fit chosen on purpose and why, a tolerance budget. Suggestions never
//!   are: they are worked out again each time from the exact model.
//! - **It is not an annotation.** A role changes no datum, frame or dimension, and none of those
//!   changes a role. [`FaceRole::made`] says which annotations were accepted from its suggestions,
//!   so that where they came from can be told; one deleted since is left out by the readers.
//! - **It is kept beside [`Document::annotations`](crate::Document::annotations)**, not in it, so an
//!   older version that doesn't know roles still reads every annotation.
//! - **Lost faces are kept.** A face that is gone makes its role lost; nothing is deleted or moved
//!   to another face.
//!
//! The rules, beside the references' own ([`crate::drawing::dimension`]): 1 to [`MAX_FACES`] faces,
//! each once and each in one role of its component; a fit's text and its reason are short and
//! without control characters; a budget is a positive length; at most [`MAX_ROLES`] roles.

use std::collections::{BTreeSet, HashMap};

use cad_values::Vec3;
use serde::{Deserialize, Serialize};

use crate::drawing::dimension::check_face;
use crate::model_ref::ModelFace;
use crate::{DocError, Result};

/// The most roles a design keeps.
pub const MAX_ROLES: usize = 1_000;
/// The most faces one role has: the pieces of one bore, or of one support.
pub const MAX_FACES: usize = 16;
/// The longest reason for a fit, in bytes.
pub const MAX_WHY_BYTES: usize = 500;
/// The longest fit, in bytes: `H7/g6` has five.
pub const MAX_FIT_BYTES: usize = 16;
/// The largest budget, in mm.
pub const MAX_BUDGET_MM: f64 = 1_000.0;

/// What a face is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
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

impl Role {
    /// Its name in the file and in commands.
    pub fn word(self) -> &'static str {
        match self {
            Role::Support => "support",
            Role::Centring => "centring",
            Role::LocatingPin => "locating_pin",
            Role::SlidingGuide => "sliding_guide",
            Role::PressFit => "press_fit",
            Role::Stop => "stop",
            Role::Seal => "seal",
            Role::Thread => "thread",
            Role::BearingSeat => "bearing_seat",
            Role::Keyway => "keyway",
            Role::RetainingGroove => "retaining_groove",
            Role::Free => "free",
        }
    }
}

/// How the load on a seat turns, seen from the seat: what decides whether its ring may creep.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Load {
    /// The load turns against the seat, as on a turning shaft under a weight.
    Rotating,
    /// The load stays on one place of the seat.
    Stationary,
}

/// Where a value comes from. A value is never SolidCraft's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueSource {
    /// The person chose it for this design.
    Chosen,
    /// The function, a standard or a customer requires it.
    Required,
    /// What the supplier says they can hold: a capability, not a need.
    Supplier,
}

/// A fit chosen for a role on purpose. It stays when the role's faces are swapped.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FitChoice {
    /// Its class, as a dimension's tolerance has it: `H7`, `k6`.
    pub fit: String,
    pub source: ValueSource,
    /// Why, in the person's words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
}

/// One face of a role: its reference and a point on it, where a leader ends.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleFace {
    pub face: ModelFace,
    pub at: Vec3,
}

/// An annotation accepted from a role's suggestions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Made {
    /// Which suggestion it was: `position`, `size`.
    pub suggestion: String,
    pub on: MadeOn,
    /// Where its value came from; none for one without a value of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ValueSource>,
}

/// The annotation itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum MadeOn {
    Datum(u64),
    Frame(u64),
    Dimension { plane: u64, constraint: String },
}

/// What some faces of a component are for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceRole {
    pub id: u64,
    /// The component whose faces these are: 0 is the design's root.
    #[serde(default, skip_serializing_if = "is_root")]
    pub component: u64,
    pub faces: Vec<RoleFace>,
    pub role: Role,
    /// The face of another part it works with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mates_with: Option<RoleFace>,
    /// How the load turns; none: not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load: Option<Load>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<FitChoice>,
    /// How much the tolerances on it may take together, in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub made: Vec<Made>,
}

fn is_root(component: &u64) -> bool {
    *component == 0
}

fn require(ok: bool, why: impl FnOnce() -> String) -> Result<()> {
    if ok { Ok(()) } else { Err(DocError::Invalid(why())) }
}

impl FaceRole {
    /// Its faces and the one it mates with.
    pub fn references_mut(&mut self) -> impl Iterator<Item = &mut ModelFace> {
        self.faces.iter_mut().chain(self.mates_with.as_mut()).map(|f| &mut f.face)
    }

    /// Whether it keeps its rules on its own.
    ///
    /// # Errors
    /// The rule it breaks.
    pub fn validate(&self) -> Result<()> {
        require((1..=MAX_FACES).contains(&self.faces.len()), || format!("a function is on 1 to {MAX_FACES} faces"))?;
        for (i, f) in self.faces.iter().enumerate() {
            check_face(&f.face)?;
            require(f.at.is_finite(), || "a face's point must be finite".into())?;
            require(!self.faces.iter().take(i).any(|other| other.face == f.face), || format!("face `{}` is given twice", f.face.name))?;
        }
        if let Some(mate) = &self.mates_with {
            check_face(&mate.face)?;
            require(mate.at.is_finite(), || "a face's point must be finite".into())?;
        }
        if let Some(fit) = &self.fit {
            let class = !fit.fit.is_empty() && fit.fit.len() <= MAX_FIT_BYTES && fit.fit.chars().all(|c| c.is_ascii_alphanumeric());
            require(class, || "a fit is a class such as H7 or k6".into())?;
            require(fit.why.len() <= MAX_WHY_BYTES && !fit.why.chars().any(char::is_control), || {
                format!("the reason for a fit is at most {MAX_WHY_BYTES} bytes, without control characters")
            })?;
        }
        require(self.budget_mm.is_none_or(|b| b > 0.0), || "a tolerance budget must be a length above 0".into())?;
        require(self.budget_mm.is_none_or(|b| b <= MAX_BUDGET_MM), || format!("a tolerance budget is at most {MAX_BUDGET_MM} mm"))
    }
}

/// Whether `roles` keep their rules together.
///
/// # Errors
/// The first rule one breaks.
pub fn validate(roles: &[FaceRole]) -> Result<()> {
    require(roles.len() <= MAX_ROLES, || format!("a design keeps at most {MAX_ROLES} functions of faces"))?;
    let mut ids = BTreeSet::new();
    let mut taken = std::collections::HashSet::new();
    for role in roles {
        role.validate()?;
        require(ids.insert(role.id), || format!("two functions have the id {}", role.id))?;
        for f in &role.faces {
            let key = (role.component, &f.face.body, f.face.origin_feature, &f.face.name, &f.face.path);
            require(taken.insert(key), || format!("face `{}` has a function already: change that one", f.face.name))?;
        }
    }
    Ok(())
}

/// Reads a design's roles and keeps their rules.
pub(crate) fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Vec<FaceRole>, D::Error> {
    let roles = Vec::<FaceRole>::deserialize(d)?;
    validate(&roles).map_err(serde::de::Error::custom)?;
    Ok(roles)
}

/// Follow simultaneous body renames, old name to new, as the annotations do.
pub(crate) fn rename_bodies(roles: &mut [FaceRole], renames: &HashMap<&str, &str>) {
    for face in roles.iter_mut().flat_map(FaceRole::references_mut) {
        if let Some(&new) = renames.get(face.body.as_str()) {
            face.body = new.to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn role(id: u64, name: &str) -> FaceRole {
        let face = ModelFace { body: "Plate".into(), origin_feature: 1, name: name.into(), path: Vec::new() };
        FaceRole {
            id,
            component: 0,
            faces: vec![RoleFace { face, at: Vec3::new(1.0, 2.0, 3.0) }],
            role: Role::Centring,
            mates_with: None,
            load: None,
            fit: None,
            budget_mm: None,
            made: Vec::new(),
        }
    }

    #[test]
    fn a_role_saves_only_what_was_said() {
        let plain = serde_json::to_value(role(5, "f1:top")).unwrap();
        let keys: Vec<&String> = plain.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["faces", "id", "role"]);
        assert_eq!(plain["role"], "centring");
        let mut full = role(5, "f1:top");
        full.component = 3;
        full.load = Some(Load::Rotating);
        full.fit = Some(FitChoice { fit: "k6".into(), source: ValueSource::Required, why: "bearing maker's table".into() });
        full.budget_mm = Some(0.05);
        let mate = ModelFace { body: "Hub".into(), origin_feature: 2, name: "f2:bore".into(), path: vec![4] };
        full.mates_with = Some(RoleFace { face: mate, at: Vec3::new(0.0, 0.0, 9.0) });
        full.made = vec![Made {
            suggestion: "size".into(),
            on: MadeOn::Dimension { plane: 7, constraint: "d1".into() },
            source: Some(ValueSource::Supplier),
        }];
        let saved = serde_json::to_string(&full).unwrap();
        assert_eq!(serde_json::from_str::<FaceRole>(&saved).unwrap(), full);
    }

    #[test]
    fn a_role_that_breaks_a_rule_is_refused() {
        assert!(validate(&[role(1, "f1:a"), role(2, "f1:b")]).is_ok());
        assert!(validate(&[role(1, "f1:a"), role(1, "f1:b")]).is_err(), "one id twice");
        assert!(validate(&[role(1, "f1:a"), role(2, "f1:a")]).is_err(), "one face in two functions");
        let broken: [fn(&mut FaceRole); 7] = [
            |r| r.faces.clear(),
            |r| r.faces = vec![r.faces[0].clone(), r.faces[0].clone()],
            |r| r.faces[0].at.x = f64::NAN,
            |r| r.budget_mm = Some(0.0),
            |r| r.budget_mm = Some(f64::NAN),
            |r| r.fit = Some(FitChoice { fit: "H7/g6".into(), source: ValueSource::Chosen, why: String::new() }),
            |r| r.fit = Some(FitChoice { fit: "H7".into(), source: ValueSource::Chosen, why: "a\nb".into() }),
        ];
        for (i, change) in broken.iter().enumerate() {
            let mut r = role(1, "f1:a");
            change(&mut r);
            assert!(validate(&[r]).is_err(), "case {i}");
        }
    }

    #[test]
    fn roles_follow_their_bodies_name() {
        let mut roles = vec![role(1, "f1:a")];
        let mate = ModelFace { body: "Hub".into(), origin_feature: 2, name: "f2:b".into(), path: Vec::new() };
        roles[0].mates_with = Some(RoleFace { face: mate, at: Vec3::ZERO });
        rename_bodies(&mut roles, &HashMap::from([("Plate", "Hub"), ("Hub", "Plate")]));
        assert_eq!((roles[0].faces[0].face.body.as_str(), roles[0].mates_with.as_ref().unwrap().face.body.as_str()), ("Hub", "Plate"));
    }
}
