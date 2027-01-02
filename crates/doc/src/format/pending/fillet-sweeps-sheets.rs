//! A fillet saves `swept_sheets` with `turn: swept` (#46634): it sweeps the corners of a surface body
//! too. Releases up to 0.80.0 mitred those and said nothing. A swept fillet saved without the field
//! goes on mitring them, and is refused where the mitre is, also when it is edited, until its turn is
//! chosen anew; older designs need no step. The last release opens a design that has it with a
//! warning about the newer format, and mitres the corners of its surface bodies as it always did.
