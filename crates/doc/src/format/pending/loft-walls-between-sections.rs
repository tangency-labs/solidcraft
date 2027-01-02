//! A loft can keep its walls between its sections (Keep walls between sections): a `loft` feature's
//! `walls_between_sections: true`, saved only when it is on. Off, as every loft saved before it: the
//! walls follow one smooth curve through every section, which can swing out past them where the sections
//! change size or turn unevenly. On, a wall between two sections hardly passes them, and its
//! curvature can jump at a section. Older designs need no transformation: without the field the loft
//! is built as it always was. The last release warns about the newer format, opens what it can read,
//! builds the loft with the walls it always had, and keeps the field it cannot read when saving.
