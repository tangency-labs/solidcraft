//! SolidCraft: the variant names the `strum` derives (`IntoStaticStr`, `VariantNames`,
//! `VariantArray`) gave gerber-types 0.7.0, written out with `variant_names!` so the crate builds
//! without the strum and strum_macros crates (one of them a proc-macro). Every name is the one
//! strum produced for that variant; the traits keep strum's names and constants, so code that read
//! `<T as VariantNames>::VARIANTS` reads the same list.

/// Every variant of an enum, in declaration order (strum's `VariantArray`).
pub trait VariantArray: Sized + 'static {
    const VARIANTS: &'static [Self];
}

/// The Gerber name of every variant, in the same order as [`VariantArray::VARIANTS`] (strum's
/// `VariantNames`).
pub trait VariantNames {
    const VARIANTS: &'static [&'static str];
}

/// `variant_names!(Enum { Variant => "name", ... })`: both traits, and `&'static str: From<Enum>`
/// and `From<&Enum>` (strum's `IntoStaticStr`). List every variant, in declaration order.
macro_rules! variant_names {
    ($t:ident { $($v:ident => $s:literal),* $(,)? }) => {
        impl $crate::names::VariantArray for $t {
            const VARIANTS: &'static [Self] = &[$($t::$v),*];
        }
        impl $crate::names::VariantNames for $t {
            const VARIANTS: &'static [&'static str] = &[$($s),*];
        }
        impl From<&$t> for &'static str {
            fn from(value: &$t) -> Self {
                match value {
                    $($t::$v => $s),*
                }
            }
        }
        impl From<$t> for &'static str {
            fn from(value: $t) -> Self {
                (&value).into()
            }
        }
    };
}
