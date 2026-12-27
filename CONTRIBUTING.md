# Contributing to birdokulo

Thank you for helping. The rules for every birdokulo repository – sign-off, licences, everything included, no
telemetry – are in the [organisation's CONTRIBUTING.md](https://github.com/birdokulo/.github/blob/main/CONTRIBUTING.md).
This file adds how to work on this one.

## Build and test

Rust from `rust-toolchain.toml`, Node 26 and pnpm (the version in `web/package.json`).

```sh
(cd web && pnpm install && pnpm build)
cargo fmt --check && cargo clippy --all-targets && cargo test
cargo run -q -p birdokulo -- openapi > api/openapi.json && (cd web && pnpm api)   # after changing the API
(cd web && pnpm check)
cargo deny check
scripts/check-age.py                                                  # after changing Cargo.lock
```

## Rules

- **One core, many interfaces:** the terminal interface, the API and the command line work through `birdokulo-service`
  only; the web app and the apps use the API.
- **Dependencies:** open ranges in `Cargo.toml` (`"1.0.228"`, not `"=1.0.228"`), pinned by `Cargo.lock` – only
  `birdokulo-map-ffi` and `-map-wasm`, which are not on crates.io, name exact versions; exact versions in
  `package.json`. Each the newest that is at least 14 days old – `scripts/check-age.py` for Cargo, `minimumReleaseAge`
  in `web/pnpm-workspace.yaml` for pnpm; a fix for a security advisory and falkOSS's own packages may be younger. What
  comes from outside the falkOSS stack stands in `dependencies.toml` with its reason: own code and kernoid's crates come
  first.
- **The TUI** can be used with the keyboard alone and with the mouse: a click does what the key does.
- **Changelog:** a change others notice gets a line under `## [Unreleased]` in `CHANGELOG.md`; what an app
  embedding the map or a server's operator sees change goes under **For hosts:** – a release without that part is
  refused. New visible behaviour of the map engine comes as an option, off by default, first
  ([stability](docs/stability.md#rules-before-10)).
