// Written for solidcorex. Apache-2.0.
//! Opens the bodies SolidCraft saved before it ran on scx, when its kernel was solidcore, as scx
//! bodies. It is a compatibility layer for opening those older files only: every new file holds
//! scx's own records and never one of these. Nothing is written in this form any more.
//!
//! Moved from scx (`crates/scx-import-sc`); the comments' "the pin" is the solidcore version the
//! reader was written against, "research", "PF" and "IS" name scx's notes and work items.
//!
//! solidcore saves a body as the file `SCBREP05`: an eight-byte magic, then one bounded, tagged
//! binary value tree in the shape of a JSON value (null, flags, integers, floats by their bits,
//! text, arrays, objects). [`native`] reads that tree ([`decode_value`]), checking every cap
//! before anything is allocated and refusing with a typed [`DecodeCause`]. The record the tree
//! holds is mapped by hand to plain data by [`record`] ([`read`], [`Saved`]); the body is built
//! from it ([`build`]) and opened as a finished kernel body ([`open`], 86 IS3), exactly or
//! healed ([`Trust`]).
//!
//! The reader is canonical: every tree has one spelling, the one solidcore's writer gives it
//! (object keys in ascending byte order, a non-negative integer as unsigned), and any other is
//! refused. So re-writing a decoded tree gives back the bytes it came from.
//!
//! The standard library only (86 R20): no serde, no JSON crate.

// scx's own bans, which its workspace set for this code.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

/// The digest of this crate's source (build.rs), 32 hex digits. A result stored by a build with
/// another one may hold a body this build's reader makes otherwise, so it is not this build's.
pub const SOURCE: &str = env!("SOLIDCORE_COMPAT_SOURCE");

pub mod build;
pub mod native;
pub mod open;
pub mod record;

pub use native::{DecodeCause, DecodeError, Limits, MAGIC, Object, Value, decode_value};
pub use open::{OpenCause, OpenError, Opened, RecordIndex, Trust, open};
pub use record::{ReadError, RecordCause, RecordError, Saved, read};
