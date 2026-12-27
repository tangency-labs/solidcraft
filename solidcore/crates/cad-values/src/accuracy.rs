//! How exactly a drawn curve stands for its source: the accuracy a drawing or section carries
//! with each curve, as data. Scaling it with a view is a kernel's.

use serde::{Deserialize, Serialize};

/// How exactly a drawn curve stands for its source.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CurveAccuracy {
    /// An analytic representation without fitting; not a certificate about the source or
    /// topology.
    Analytic,
    /// A producer-established bound, not merely a requested fitting tolerance.
    Bounded {
        /// The bound (mm).
        max_deviation_mm: f64,
    },
    /// A deviation measured at samples only, with no bound between them. Zero remains sampled.
    Sampled {
        /// The largest deviation measured (mm).
        max_sample_deviation_mm: f64,
    },
}

impl<'de> Deserialize<'de> for CurveAccuracy {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let reader = crate::tagged::TaggedReader::deserialize_from(deserializer)?;
        Self::deserialize_tagged(reader).map_err(serde::de::Error::custom)
    }
}

impl CurveAccuracy {
    #[inline(never)]
    fn deserialize_tagged(
        mut r: crate::tagged::TaggedReader,
    ) -> Result<Self, crate::tagged::TaggedError> {
        let tag = r.take_tag("kind")?;
        match tag.as_str() {
            "analytic" => {
                r.deny_unknown(&[])?;
                Ok(Self::Analytic)
            }
            "bounded" => {
                let max_deviation_mm = r.req("max_deviation_mm")?;
                r.deny_unknown(&["max_deviation_mm"])?;
                Ok(Self::Bounded { max_deviation_mm })
            }
            "sampled" => {
                let max_sample_deviation_mm = r.req("max_sample_deviation_mm")?;
                r.deny_unknown(&["max_sample_deviation_mm"])?;
                Ok(Self::Sampled {
                    max_sample_deviation_mm,
                })
            }
            other => Err(crate::tagged::TaggedReader::unknown_variant(
                other,
                &["analytic", "bounded", "sampled"],
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::CurveAccuracy;

    /// The serde form: a `kind` tag in snake case, the fields by name, nothing else accepted.
    #[test]
    fn the_serde_form_is_tagged_by_kind() {
        let cases = [
            (CurveAccuracy::Analytic, r#"{"kind":"analytic"}"#),
            (
                CurveAccuracy::Bounded {
                    max_deviation_mm: 0.5,
                },
                r#"{"kind":"bounded","max_deviation_mm":0.5}"#,
            ),
            (
                CurveAccuracy::Sampled {
                    max_sample_deviation_mm: 0.0,
                },
                r#"{"kind":"sampled","max_sample_deviation_mm":0.0}"#,
            ),
        ];
        for (accuracy, json) in cases {
            assert_eq!(serde_json::to_string(&accuracy).unwrap(), json);
            assert_eq!(
                serde_json::from_str::<CurveAccuracy>(json).unwrap(),
                accuracy
            );
        }
        for bad in [
            r#"{"kind":"exact"}"#,
            r#"{"kind":"bounded","max_deviation_mm":0.1,"exact":true}"#,
            r#"{"max_deviation_mm":0.1}"#,
        ] {
            assert!(serde_json::from_str::<CurveAccuracy>(bad).is_err(), "{bad}");
        }
    }
}
