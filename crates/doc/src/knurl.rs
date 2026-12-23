//! Pattern identities for the native Knurl feature.

use serde::{Deserialize, Serialize};

// Each entry defines the native spelling, display order and availability.
macro_rules! knurl_patterns {
    ($( $(#[$attr:meta])* $pattern:ident => ($id:literal, $available:literal) ),+ $(,)?) => {
        /// The arrangement of grooves on the selected cylindrical face.
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
        pub enum KnurlPattern {
            $(
                $(#[$attr])*
                #[serde(rename = $id)]
                $pattern,
            )+
        }

        impl KnurlPattern {
            /// Implemented and planned patterns, in presentation order.
            pub const ALL: [Self; 7] = [$(Self::$pattern),+];

            /// The stable identifier used by commands and native designs.
            pub const fn id(self) -> &'static str {
                match self { $(Self::$pattern => $id),+ }
            }

            /// Match a stable identifier, including those for planned patterns.
            pub fn from_id(id: &str) -> Option<Self> {
                match id { $($id => Some(Self::$pattern),)+ _ => None }
            }

            /// Whether this version can produce geometry for the pattern.
            pub const fn is_available(self) -> bool {
                match self { $(Self::$pattern => $available),+ }
            }

            /// The message ID for the pattern's display name.
            pub const fn label_key(self) -> &'static str {
                match self { $(Self::$pattern => concat!("knurl.pattern.", $id)),+ }
            }

            /// The message ID for the reason a planned pattern is disabled.
            pub const fn unavailable_label_key(self) -> Option<&'static str> {
                if self.is_available() { None } else { Some("knurl.pattern_not_implemented") }
            }
        }
    };
}

knurl_patterns! {
    /// Straight V-grooves running along the cylinder axis.
    #[default]
    Straight => ("straight", true),
    DiagonalLeft => ("diagonal_left", false),
    DiagonalRight => ("diagonal_right", false),
    DiamondRaised => ("diamond_raised", false),
    DiamondRecessed => ("diamond_recessed", false),
    CrossRaised => ("cross_raised", false),
    CrossRecessed => ("cross_recessed", false),
}
