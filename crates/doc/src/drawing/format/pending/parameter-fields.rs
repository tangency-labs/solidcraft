//! A text's field may read a parameter of the design its sheet documents (#19012): a part
//! `{"field": {"source": "parameter", "key": "<the parameter's name>"}}`, in a title block's cell, a
//! note or a symbol's text. It shows the parameter's value in its own unit; a name the design no
//! longer has shows nothing. An older drawing gets nothing new and needs no step. The last release
//! doesn't know the source `parameter`: it warns about the newer format number, opens what it can
//! read and keeps the rest unchanged through a save.
