# omadraw

## Before committing and pushing

1. Run `./bin/test` (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`) and `./bin/build` (`cargo build --release`). All commands must exit 0.
2. Install the rebuilt release binary locally (`install -Dm755 target/release/omadraw ~/.local/bin/omadraw`, plus desktop/icon assets from `share/` if changed).
3. Push to `origin`, then watch the triggered GitHub Actions `CI` workflow (`gh run watch --exit-status`) until it finishes green.

A change is complete only when the local binary is installed, the remote commit is up to date, and its `CI` workflow run succeeds.
