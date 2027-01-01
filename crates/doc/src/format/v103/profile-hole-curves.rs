//! A curve pick (`"type": "curves"`) saves the curves of each hole the picked profile had
//! (`holes`, one list per loop), so that a hole other curves come to cut stays out (#40937).
//! A design without it builds as before. The last release warns about the newer format number,
//! keeps the field, and builds the pick without it.
