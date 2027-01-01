//! Where a command's time goes inside the kernel (#1833), as a value: the wall time spent in
//! booleans and in tessellation ([`KernelTimes`]). Measuring it stays the kernel's.

/// Kernel time spent while a capture ran, in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct KernelTimes {
    /// Wall time in booleans.
    pub boolean_ms: f64,
    /// Wall time in tessellation.
    pub tessellate_ms: f64,
}
