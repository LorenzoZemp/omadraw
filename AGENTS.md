# omadraw

## Before committing and pushing

1. Run `./bin/test` (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`) and `./bin/build` (`cargo build --release`). All commands must exit 0.
2. Push to `origin`, then watch the triggered GitHub Actions `CI` workflow (`gh run watch --exit-status`) until it finishes green.

A push is complete only when the remote commit is up to date and its `CI` workflow run succeeds.
