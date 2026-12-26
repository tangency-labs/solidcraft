//! A Rib or Web can save `limit_bodies`, each stop's name and creating feature (#36491).
//! A stop follows its pinned output slot through a rename in an older reader, even
//! when a sibling reuses the old name. The creator must always match.
//! Older designs omit the list and keep using all bodies. The last release opens a newer design
//! with a warning and preserves the list it cannot read when saving.
