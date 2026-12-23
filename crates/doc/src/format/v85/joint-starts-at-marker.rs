//! Save `starts_at` on a joint: the Capture Position marker a joint made by moving its parts holds
//! from, so the timeline before it keeps the parts where they stood (#26617). Older designs have no
//! `starts_at`, and their joints hold from the start of the timeline, as before.
//! The last release warns about the newer format, keeps the field and holds the joint from the start.
