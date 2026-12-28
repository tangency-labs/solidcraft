//! A Frame Member or an Endplate Connector saves the material of the bodies it makes, in `material`
//! on the step: `{"named": "S355J2"}`, or `"member"` for plates that have the material of the member
//! each is on. A body's own entry in `materials` still comes first. An older design has none, and
//! every body in it weighs what it weighed. The last release warns about the newer format number,
//! opens the design, weighs those bodies as `Default` and keeps the setting for the next save.
