//! Rib and Web can save new_body to keep the fitted walls separate. Older designs
//! omit it and still join the walls. The previous release warns about the newer
//! format and preserves the unknown field on save, but evaluates a join.
//! The optional model cache for separate walls uses its own format so an older
//! reader rebuilds instead of replacing the live walls with frozen copies.
