//! CAM operations save `disabled: true` when excluded from the program. An absent field means
//! enabled. The previous release warns about the newer format, ignores the field and drops it
//! when saving.
