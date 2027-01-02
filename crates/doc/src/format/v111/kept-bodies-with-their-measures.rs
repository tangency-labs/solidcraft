//! A body kept in its kernel's own words (`own_form`) also has what that kernel measured of it when it
//! was saved: `measured`, with `volume`, `area` and `bounds`, each optional and with its `error`. A
//! later version that reads the body otherwise warns by them. Older designs need no transformation: a
//! form without `measured` is compared with nothing. The last release can build no Import with
//! an `own_form` at all: it warns, opens the rest, and keeps that Import as it is when saving.
