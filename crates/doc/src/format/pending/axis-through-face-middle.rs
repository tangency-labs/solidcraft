//! A construction reference can save the middle of a flat face: a `snap` of kind `face_centre`, the
//! centroid of the face's area, found again as the face changes. An axis square to a face made with
//! no point saves it. Older designs have none and open as before. The last release warns about the
//! newer format, opens what it can read and keeps the rest.
