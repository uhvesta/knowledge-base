The fonts the app draws with where it can't count on the machine having
them: the browser, whose text system starts with no fonts at all, and the
snapshot tests, so every machine renders the same glyphs whatever fonts it
has installed.

- Inter 4.0 (Regular, Medium, SemiBold, Bold, Italic), from Debian's
  fonts-inter package. SIL Open Font License 1.1, see Inter-COPYRIGHT.txt.
- DejaVu Sans Mono 2.37 (Book, Bold), from Debian's fonts-dejavu-mono
  package. Bitstream Vera license, see DejaVu-COPYRIGHT.txt.

The browser build embeds the Inter faces and DejaVu Sans Mono Book
(`src/fonts.rs`); the desktop app uses the system's fonts.
