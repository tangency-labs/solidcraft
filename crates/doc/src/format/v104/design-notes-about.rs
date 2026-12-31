//! A design note (#33142) can name features it is about without having changed them: `about`, a list
//! of feature ids in an entry of `design_notes`, saved only when it isn't empty. Older designs have
//! none and nothing changes for them. 0.72.0 opens a design that has it with the notice about a newer
//! format.
