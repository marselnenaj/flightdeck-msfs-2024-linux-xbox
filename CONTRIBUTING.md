# Contributing to Flightdeck

Thank you for your interest in contributing to Flightdeck!

For the full technical code map, compatibility patch workflow, and release
guidelines, see [docs/contributing.md](docs/contributing.md) and
[BUILDING.md](BUILDING.md).

## Quick Start

1. Keep changes focused and describe the concrete simulator or launcher behavior
   they fix or enable.
2. Never commit real user prefixes, saves, authentication tokens, keyring files,
   raw game logs, or personal filesystem paths. Use synthetic fixtures for tests.
3. Follow the project's Code of Conduct in [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
4. For security issues, follow [SECURITY.md](SECURITY.md) instead of opening a
   public issue or pull request.

## Local Checks Before Opening a PR

Use the pinned Rust toolchain (`1.98.0`) and locked workspace dependencies:

```sh
cargo +1.98.0 fmt --all -- --check
cargo +1.98.0 clippy --locked --workspace --all-targets -- -D warnings
cargo +1.98.0 test --locked --workspace
cargo +1.98.0 run --locked -p flightdeck-tools -- source-check
```

If your changes touch the native UI, also verify software-rendered screenshots
in both German and English (`docs/contributing.md#development-loop`).
Update [docs/changelog.md](docs/changelog.md) and both English/German docs for
user-visible changes.
