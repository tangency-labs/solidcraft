//! SolidCraft fabrication: tab and slot, finger joints, plate contact, dogbones and machinability.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod dogbone;
pub mod finger_joint;
pub mod machinability;
pub mod ops;
pub mod plate_contact;
pub mod tab_slot;
pub mod dogbone_body;
pub mod finger_joint_body;
pub mod machinability_body;
pub mod tab_slot_body;
