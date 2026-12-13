//! A drawing saves `"scale_notation"` (`"architectural"`: its view labels and title blocks write a
//! scale as inches to the foot, `1/2" = 1'-0"`, and a view given no scale is fitted at the
//! architectural scales) and `"scales"` (its own scales, `[{"scale": "1:2", "name": "HALF SIZE"}]`,
//! offered with the presets and written by their names). `drawing.set` sets both, and a template
//! carries them. Each is saved only when set: an older drawing has neither and keeps writing its
//! scales as ratios, so nothing in it is rewritten. The last release does not know the keys: it
//! opens a drawing that has them with a warning about the newer format, writes its scales as
//! ratios, and keeps the keys through a save.
