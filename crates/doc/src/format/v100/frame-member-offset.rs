//! A `frame_member` feature, and each of its `groups`, can hold `offset` (#36638): how far the profile
//! is moved from its `anchor`, [a, b] in mm along its own axes, measured again from the anchor at
//! every rebuild. Older designs need no transformation: a member without it sits at its `locate` point
//! or its `anchor`, as before. The last release warns about the newer format and puts such a member at
//! its `anchor` without the offset, keeping the field, by the member's and its group's place, when it
//! saves the design again. If it gave the member a `locate` meanwhile, that is what counts.
