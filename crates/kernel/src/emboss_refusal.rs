//! Why an emboss along a face's normal, stopped at a face's edge or on several faces is refused
//! (#21423). The maths that decides it is the plastic feature crate's
//! (`solidcraft_features_plastic::emboss_direction`); the kernel error carries it.

/// Why an emboss raised along a face's normal, stopped at a face's edge or put on several faces
/// is refused, in words that say what to change.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum EmbossRefusal {
    /// No target face was given.
    #[error("needs at least one target face")]
    NoTargetFace,
    /// More target faces than one emboss takes.
    #[error("at most 64 target faces")]
    TooManyFaces,
    /// The depth or the number of profiles is out of range.
    #[error("needs finite nonzero depth and 1..4096 profiles")]
    DepthOrProfiles,
    /// The sketch's frame or the pick cannot be used: axes not square, or not finite.
    #[error("invalid sketch frame or selected point")]
    BadSketchFrame,
    /// The target face is not one of the body's.
    #[error("selected face")]
    NoSuchFace,
    /// Normal to face: the line along the sketch's normal through the middle of the profiles
    /// misses the target face's surface.
    #[error("the middle of the profiles is not over the target face along the sketch's normal: move the profiles over the face")]
    MiddleOffFace,
    /// Normal to face on a cylinder wall: the sketch faces the other side of the wall.
    #[error("the sketch faces away from this side of the wall: pick the side of the wall the sketch faces, or flip the sketch")]
    FacesAwayFromWall,
    /// Normal to face on a sphere: the sketch faces the other side of it.
    #[error("the sketch faces away from this side of the sphere: pick the side the sketch faces, or flip the sketch")]
    FacesAwayFromSphere,
    /// Normal to face on a cone, torus or freeform face: the sketch faces its other side.
    #[error("the sketch faces away from this side of the face: pick the side the sketch faces, or flip the sketch")]
    FacesAwayFromFace,
    /// A sketch touching an outside wall from inside, which the wrap cannot take.
    #[error("sketch normal must point outwards from the exterior wall")]
    SketchFacesIntoWall,
    /// Stop at face edge on a cylinder wall: the sketch's normal runs along the wall's axis.
    #[error(
        "the sketch's normal runs along the wall's axis, so the profiles never reach the wall"
    )]
    NormalAlongAxis,
    /// Normal to face on a plane: the profiles run off it onto more than one round tangent to it.
    #[error("the profiles run off the target face onto {count} rounds beside it, and an emboss carries on onto one: move them so they run onto one round, or pick it")]
    OntoSeveralWalls {
        /// How many rounds the profiles run onto.
        count: usize,
    },
    /// Normal to face on a sphere: a deboss as deep as the radius.
    #[error("the depth reaches the sphere's centre: make it smaller")]
    DepthReachesCentre,
    /// Normal to face on a sphere: the profiles reach so far from their middle that a length
    /// would shrink by more than a tenth (`SIZE_TOLERANCE` in features-plastic).
    #[error("on this sphere a profile keeps its size within 10% only within {most:.2} mm of the middle of the profiles, and they reach {reach:.2} mm: make them smaller, or use Normal to sketch")]
    ShrinksOnSphere {
        /// How far from the middle a profile may reach.
        most: f64,
        /// How far the profiles reach.
        reach: f64,
    },
    /// Normal to face on a cone, torus or freeform face: the face's normal turns so far under the
    /// profiles that a length would change by more than a tenth (`SIZE_TOLERANCE` in features-plastic).
    #[error("this face curves too much under the profiles for them to keep their size within 10%: make them smaller, or use Normal to sketch")]
    CurvesTooMuch,
    /// Normal to face: the face has no normal at a point under the profiles.
    #[error("the target face has no normal under the profiles")]
    NoNormal,
    /// Normal to face without the stop: profiles (numbered from 1, of `of`; none named when the
    /// face does not say which) run off the target face.
    #[error("{} the target face: move {} onto the face, or turn on Stop at face edge to trim {}", runs_off(profiles, *of), them(profiles), them(profiles))]
    RunsOffFace {
        /// The profiles that run off, numbered from 1; empty when not known one by one.
        profiles: Vec<usize>,
        /// How many profiles there are.
        of: usize,
    },
    /// Stop at face edge: nothing of the profiles lies over the target face.
    #[error("no part of the profiles lies on the target face")]
    NothingOnFace,
    /// The face cannot be offset to the depth, so the emboss has no slab to keep.
    #[error("this face could not be offset to the emboss's depth ({0}): try a smaller depth, or Normal to sketch")]
    NotOffset(String),
    /// Several target faces: a profile lies over none of them along the sketch's normal.
    #[error(
        "a profile lies over none of the target faces along the sketch's normal: move it over one"
    )]
    OverNoTargetFace,
    /// The profiles would cut the whole body away.
    #[error("the profiles would leave nothing of the body")]
    NothingLeft,
}

fn runs_off(profiles: &[usize], of: usize) -> String {
    let names: Vec<String> = profiles.iter().map(ToString::to_string).collect();
    match names.split_last() {
        None => "a profile runs off".to_owned(),
        Some((last, [])) => format!("profile {last} of {of} runs off"),
        Some((last, rest)) => format!("profiles {} and {last} of {of} run off", rest.join(", ")),
    }
}

fn them(profiles: &[usize]) -> &'static str {
    if profiles.len() > 1 {
        "them"
    } else {
        "it"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_name_the_profiles_that_run_off() {
        let one = EmbossRefusal::RunsOffFace {
            profiles: vec![1],
            of: 2,
        };
        assert_eq!(one.to_string(), "profile 1 of 2 runs off the target face: move it onto the face, or turn on Stop at face edge to trim it");
        let two = EmbossRefusal::RunsOffFace {
            profiles: vec![1, 3],
            of: 3,
        };
        assert!(two
            .to_string()
            .starts_with("profiles 1 and 3 of 3 run off the target face: move them"));
        let any = EmbossRefusal::RunsOffFace {
            profiles: vec![],
            of: 3,
        };
        assert!(any
            .to_string()
            .starts_with("a profile runs off the target face: move it"));
    }
}
