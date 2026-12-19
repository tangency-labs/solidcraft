//! How a caller responds to a failure: [`Response`], a function of the failure's kind
//! ([`crate::ErrorKind::response`]).
//!
//! Upstream: none (solidcore's own; SMLib's statuses carry no class).

/// How a caller responds to a failure of a kind ([`crate::ErrorKind::response`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Response {
    /// The kernel is at fault. Report it with the input.
    Defect,
    /// The geometry cannot be built as asked. A different input is the way out.
    Refusal,
    /// A refusal whose way out is a different size.
    Sized,
    /// The caller stopped the work: cancelled, or out of the fuel it gave.
    Stopped,
    /// Not classed: the kind gives no guidance on what to do. A kernel caller asks the error
    /// first, whether it is a port failure and what its causes are: a solve that asks its
    /// caller to prepare geometry is one to act on, not to show. An ordinary unclassed error is
    /// shown with no way out offered.
    Unclassed,
}

impl Response {
    /// The response's stable name (`snake_case`), as the kinds registry writes it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Defect => "defect",
            Self::Refusal => "refusal",
            Self::Sized => "sized",
            Self::Stopped => "stopped",
            Self::Unclassed => "unclassed",
        }
    }
}

impl core::fmt::Display for Response {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.name())
    }
}
