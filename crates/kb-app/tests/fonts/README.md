The fonts the snapshot tests draw with, so every machine renders the same
glyphs whatever fonts it has installed.

- Inter 4.0 (Regular, Medium, SemiBold, Bold, Italic), from Debian's
  fonts-inter package. SIL Open Font License 1.1, see Inter-COPYRIGHT.txt.
- DejaVu Sans Mono 2.37 (Book, Bold), from Debian's fonts-dejavu-mono
  package. Bitstream Vera license, see DejaVu-COPYRIGHT.txt.

They are used by `tests/snapshots.rs` only and are not shipped with the app.
