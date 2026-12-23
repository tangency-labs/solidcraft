//! Save that lists the weld symbols hidden in the 3D view (#24180, W18): `visibility.hidden_weld_symbols`,
//! weld graphic ids, left out of the file while the list is empty. Older designs have none, so every
//! symbol shows as before. The last release warns about the newer format and preserves the view
//! state it cannot read when saving.
