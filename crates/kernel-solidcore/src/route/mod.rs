//! What is left of the adapter's routing: the fallback count ([`held_kernel`]) and the Open
//! CASCADE comparison build's second kernel ([`foreign`]). Which kernel runs an operation is the
//! router's choice (`crates/kernel`), never this crate's (`docs/design/kernel-layer.md` §1);
//! every family's dispatch, the body makers included, and what a report says of the route live
//! there.

pub(crate) mod held_kernel;

#[cfg(feature = "backend-occt")]
pub mod foreign;
