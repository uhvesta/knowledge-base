# Knowledge Base

Knowledge Base is an open source, personal knowledge base built on structured markdown files. It is designed to feel like a native app on macOS and iOS, with a web version too, and comes with a command line tool, `kb`.

Design proposal: [Knowledge Base app design](https://claude.ai/artifact/9tsYJ1APVTCLj6Cd6kuVpo)

## What it does

Knowledge Base is a structured markdown store, kept simple on purpose.

- **Markdown with metadata:** notes are plain markdown files with structured front matter, and Mermaid diagrams render inline.
- **Graph:** links between notes form a graph you can browse.
- **Status:** every file carries a status, so work in progress is easy to find.
- **History:** every change and event is recorded and can be looked back on.
- **Command line:** the `kb` CLI works with the same notes from a terminal.
- **Everywhere:** desktop (macOS first), mobile (iOS first) and web, and fast on all of them.

## Planned stack

- **Language:** Rust.
- **UI:** a fast, GPU-accelerated Rust UI library such as [iced](https://github.com/iced-rs/iced) or [gpui](https://github.com/zed-industries/zed/tree/main/crates/gpui), styled to feel native on macOS and iOS.
- **Architecture:** our own Rust implementation of The Composable Architecture (TCA): unidirectional data flow with state, actions, reducers and effects, composed per feature and testable in isolation.

## Layout

- `crates/kb`: the `kb` command line tool, published as the `knowledge-base` crate (`cargo install knowledge-base` installs the `kb` binary).

## Status

Early design. See the design proposal above.

## Contributing

Knowledge Base is open source, and contributions are welcome once the first code lands.

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
