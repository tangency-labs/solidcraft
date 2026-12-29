//! A curve pick (`"type": "curves"`) saves the curves of each closed outline beside the picked
//! profiles (`beside`, one list for the whole pick), so that the part of a picked profile such an
//! outline comes to cover stays out (#41528). A design without it builds as before. The last release
//! warns about the newer format number, keeps the field, and builds the pick without it.
