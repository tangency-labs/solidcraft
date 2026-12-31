//! Rib and Web can save a draft angle and an optional pull direction. Older designs have
//! neither and keep parallel walls. The previous release warns about the newer format when
//! opening a design with these fields and keeps the fields it cannot read when saving.
//! The optional model cache for drafted walls uses its own format so an older
//! reader rebuilds instead of replacing the live walls with frozen copies.
