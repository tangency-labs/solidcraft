//! A title block's text cell can show its text as a QR code too (`qr_code`: `true`, #25100). It is saved
//! in `paper_words` beside the cell's other new words (`v36/paper-text-messages.rs`), written only when
//! it is on, so the last release reads the cell as the text it is. That release warns about the newer
//! format number, opens the rest, prints the block's labels in English and keeps `paper_words` as it came.
//! An older drawing has no codes and prints as it did.
