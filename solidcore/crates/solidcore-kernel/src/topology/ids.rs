//! The typed ids of a B-rep's entities, and the index conversion every arena uses.
//!
//! They are plain numbers with a type each, so the error types can name an entity without
//! naming the topology that holds it.

use crate::error::EntityRef;

/// Implemented by every typed id: conversion to and from a dense arena index.
pub trait ArenaId: Copy + Eq + core::fmt::Debug {
    /// Builds an id from an arena index.
    fn from_index(index: u32) -> Self;
    /// The arena index of this id.
    fn index(self) -> u32;
    /// This id as an error-context [`EntityRef`].
    fn entity(self) -> EntityRef;
}

/// The index conversions of a typed id, and its [`EntityRef`] variant. The struct is declared
/// beside each use, so a search for `struct FaceId` finds it.
macro_rules! typed_id {
    ($name:ident => $variant:ident) => {
        impl $name {
            /// Builds an id from a raw index. Ids are only meaningful for the B-rep
            /// (or collection) that issued them.
            #[must_use]
            pub const fn from_index(index: u32) -> Self {
                Self(index)
            }

            /// The raw index of this id.
            #[must_use]
            pub const fn index(self) -> u32 {
                self.0
            }
        }

        impl ArenaId for $name {
            fn from_index(index: u32) -> Self {
                Self(index)
            }
            fn index(self) -> u32 {
                self.0
            }
            fn entity(self) -> EntityRef {
                EntityRef::$variant(self)
            }
        }
    };
}

/// Identifies a [`Brep`](crate::topology::Brep) within a caller-owned collection of B-reps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BrepId(u32);
typed_id!(BrepId => Brep);

/// Identifies a [`Shell`](crate::topology::Shell) within its [`Brep`](crate::topology::Brep).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ShellId(u32);
typed_id!(ShellId => Shell);

/// Identifies a [`Face`](crate::topology::Face) within its [`Brep`](crate::topology::Brep).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FaceId(u32);
typed_id!(FaceId => Face);

/// Identifies a [`Loop`](crate::topology::Loop) within its [`Brep`](crate::topology::Brep).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LoopId(u32);
typed_id!(LoopId => Loop);

/// Identifies an [`Edge`](crate::topology::Edge) within its [`Brep`](crate::topology::Brep).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EdgeId(u32);
typed_id!(EdgeId => Edge);

/// Identifies a [`Vertex`](crate::topology::Vertex) within its [`Brep`](crate::topology::Brep).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VertexId(u32);
typed_id!(VertexId => Vertex);

/// Identifies a [`Region`](crate::topology::Region) within its [`Brep`](crate::topology::Brep).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RegionId(u32);
typed_id!(RegionId => Region);

/// Identifies a [`Faceuse`](crate::topology::Faceuse) within its [`Brep`](crate::topology::Brep).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FaceuseId(u32);
typed_id!(FaceuseId => Faceuse);

/// Identifies a [`Loopuse`](crate::topology::Loopuse) within its [`Brep`](crate::topology::Brep).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LoopuseId(u32);
typed_id!(LoopuseId => Loopuse);

/// Identifies an [`Edgeuse`](crate::topology::Edgeuse) within its [`Brep`](crate::topology::Brep).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EdgeuseId(u32);
typed_id!(EdgeuseId => Edgeuse);

/// Identifies a [`Vertexuse`](crate::topology::Vertexuse) within its [`Brep`](crate::topology::Brep).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VertexuseId(u32);
typed_id!(VertexuseId => Vertexuse);
