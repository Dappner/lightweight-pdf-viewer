# Contributing

Bug reports and pull requests are welcome. For anything larger than a fix, open an issue first so we can agree on the approach.

## Building

Follow the [platform setup instructions](README.md#install), then use `cargo run --release -- some.pdf` to run the app. On macOS, `./scripts/bundle.sh` builds `Lightweight PDF.app`.

Linux uses Poppler for PDF geometry and rendering. Platforms without a native backend use a synthetic engine for portable tests. `cargo check --target aarch64-apple-darwin` type-checks the macOS code from Linux.

## Before sending a pull request

```sh
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
```

The tests that open real PDFs through PDFKit run on macOS only. Changes to rendering, memory or search should come with numbers from the benchmarks in the README; [docs/performance.md](docs/performance.md) records what has already been tried.

The app's point is to stay small and cheap: an idle tab should cost next to nothing, and nothing should redraw unless something changed. Features that cost memory or CPU while idle are unlikely to be accepted.
