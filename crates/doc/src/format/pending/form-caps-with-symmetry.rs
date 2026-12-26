//! A Form may hold derived quad caps and symmetry at once: refined Erase and Fill caps the copies
//! of a region too, and symmetry can be turned on where every cap has a cap as its copy and the
//! hidden points under the erased faces match too. No field is new: `quad_cap`,
//! `additional_quad_caps` and `symmetry` are written as before, but no Form saved before has both,
//! so older designs keep their meaning. The last release opens such a design with a warning about
//! the newer format number. It reads the Form whole, but reports "a derived quad cap requires an
//! independent Form without symmetry" when it evaluates that feature, so the Form makes no body
//! there. Saving keeps everything.
