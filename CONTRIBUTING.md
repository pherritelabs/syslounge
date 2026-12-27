# Contributing to SysLounge

## Building

Rust work does not require Node.js:

```sh
cargo build --locked
```

Without a built web page, `syslounge`, `syslounge serve`, and `syslounge demo` require `--page <folder>`.

To build the web page and pack it into the binary:

```sh
(cd web && npm ci && npm run build)
cargo build --release --locked
```

## Tests

Run the standard checks before opening a pull request:

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --release --locked --lib --bins
cargo test --release --locked --test commands --test server --test autostart --test installer --test privacy
sh -n install.sh
```

If you changed `web/`, also run:

```sh
(cd web && npm test)
```

`tests/accuracy.rs` and `tests/limits.rs` measure real Linux accounting and CPU overhead and need a quiet PC:

```sh
cargo test --release --locked --test accuracy -- --test-threads=1 --nocapture
cargo test --release --locked --test limits -- --test-threads=1 --nocapture
```

## Privacy in samples and tests

Never commit or paste real agent logs, session transcripts, command histories, environment variables, or private paths. Any test fixture must be synthetic or scrubbed so it contains no user data.

## Commit sign-off

Commits must include a `Signed-off-by` line (Developer Certificate of Origin):

```sh
git commit -s
```
