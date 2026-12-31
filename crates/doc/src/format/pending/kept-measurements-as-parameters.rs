//! A kept measurement saves the name it has in expressions (`param`) and the feature just after
//! which it is measured there (`after`, its id). The number itself is never saved. Both are left out
//! of a measurement that can't be a parameter, and an older design's measurements have neither: they
//! get them when they are renamed or picked again. No step is needed.
//! A version without this opens a design with these with a newer-format warning and keeps them when
//! saving. A feature that uses one fails there with "unknown parameter"; the body stays as saved.
