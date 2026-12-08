//! A drawing dimension can show a dimension of one of the model's annotation planes (RFC 0025
//! S2): its `from_model` is `{"annotation": {"plane", "constraint"}}`, and its tolerance is read
//! from the model's dimension. An older drawing has no such dimension. The last release refuses
//! `from_model.annotation` as an unknown variant; it warns about the newer format and keeps the
//! drawing data it cannot read when saving.
