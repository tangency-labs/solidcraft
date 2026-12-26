//! A failed operation's kernel case ([`KernelCase`]): the failing kernel call and the calls that
//! made its operands, written as one entry of the kernel's own rig with the operand records
//! beside it, so the kernel alone can replay the failure. The kernel that ran the operation
//! makes it (the router's `kernel_case`); the application only carries the bytes, to a report
//! whose box is ticked.

use crate::ErrorCode;

/// A kernel case: its name, its entry (`<name>.json`) and its operand records
/// (`<name>.bodies.json.gz`), and the failing call's stable code.
#[derive(Clone, Debug, PartialEq)]
pub struct KernelCase {
    pub name: String,
    pub entry: Vec<u8>,
    pub bodies: Vec<u8>,
    pub code: Option<ErrorCode>,
}

impl KernelCase {
    /// The entry's file name.
    #[must_use]
    pub fn entry_name(&self) -> String {
        format!("{}.json", self.name)
    }

    /// The operand records' file name.
    #[must_use]
    pub fn bodies_name(&self) -> String {
        format!("{}.bodies.json.gz", self.name)
    }
}
