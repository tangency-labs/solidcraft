//! A face reference of a construction feature, or a pattern's end (`"type": "face"`), can save
//! `body`: the body the face was picked on. It is saved only where the face's name alone finds no
//! one face, as on the cut faces of a split body, which both halves name alike (#31340); the face
//! is then that body's face of the name. Designs saved before have no `body`, and their face
//! references resolve by name and point as before. The last release warns about the newer format
//! number, keeps the field it cannot read and resolves such a reference by name alone, so it
//! reports the face as no longer found, as it did when the pick was made.
