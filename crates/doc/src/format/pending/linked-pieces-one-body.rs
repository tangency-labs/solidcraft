//! A linked component can keep a body made of several separate pieces as one body
//! (`DesignLink::whole_bodies`; left out when false). Older designs' links have none and bring each
//! piece in as a body of its own, as before; nothing is rewritten. The last release warns about the
//! newer format number and opens the design with the body in one piece, as it was saved; it does not
//! know the choice, so its Update Links and Relink Source make a body of each piece again.
