//! A saved cable route can hold the installation the user accepted (part of #3719): an
//! `accepted` record on the route with each span's solved centreline in world mm where the
//! parts were placed when `route.accept` ran, and the anchors' world points and directions
//! there. A later solve — Route Check's pose chain, and the Cable body's rebuild — is seeded
//! from it, so a cable with two mirror shapes follows the side the user installed instead of
//! starting cold. Older designs need no transformation: they have no such record, and solve as
//! they did. Editing the route's anchors or lengths clears it.
