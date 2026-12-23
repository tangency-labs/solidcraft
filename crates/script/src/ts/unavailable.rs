//! The TypeScript runtime on targets QuickJS isn't built for (32-bit Windows and FreeBSD: rquickjs-sys
//! has no bindings for them; see this crate's Cargo.toml). The profile is checked as everywhere, so a
//! host's mistake still shows; every run is refused with a message that says why.

use super::strip::strip;
use super::{OPERATIONS_PER_CHECK, TsLimits, TsProfile};
use crate::error::{ProfileError, ScriptError};
use crate::{Outcome, Run};

/// What a run says on these targets.
pub const UNAVAILABLE: &str = "TypeScript scripts aren't available on this platform (32-bit Windows and FreeBSD builds have no script runtime); use the 64-bit Windows, macOS or Linux build";

/// A profile, checked, that refuses every run: there is no QuickJS on this target.
pub struct TsRuntime {
    limits: TsLimits,
}

impl TsRuntime {
    /// Check the profile and strip its preludes, as on every other target.
    pub fn new(profile: TsProfile) -> Result<TsRuntime, ProfileError> {
        profile.check()?;
        for (file, source) in &profile.preludes {
            strip(source).map_err(|e| ProfileError::Prelude { file: file.clone(), line: e.line, column: e.column, message: e.message })?;
        }
        let TsProfile { limits, maths: _, functions: _, preludes: _ } = profile;
        let _ = OPERATIONS_PER_CHECK;
        Ok(TsRuntime { limits })
    }

    pub fn limits(&self) -> &TsLimits {
        &self.limits
    }

    /// Refused: there is no script runtime on this target.
    pub fn run(&self, _source: &str, _run: &Run) -> Result<Outcome, ScriptError> {
        Err(ScriptError::Refused { kind: "unavailable".into(), message: UNAVAILABLE.into() })
    }
}
