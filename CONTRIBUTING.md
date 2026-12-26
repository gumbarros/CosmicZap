# Contributing to CosmicZap

CosmicZap is ZapFast with a COSMIC interface. A problem in the protocol, the
archive, calls or audio probably exists in
[ZapFast](https://github.com/crmne/zapfast) too, and one in the protocol library
belongs to [whatsapp-rust](https://github.com/oxidezap/whatsapp-rust). Fixing it
there helps everyone.

- Keep a pull request to one change, and say how you tested it.
- Test behaviour that can regress.
- Use the demo for screenshots: `cargo run --features demo -- --demo`. Never
  post real conversations, names, phone numbers, keys or QR codes.
- No browser engine, telemetry, hosted service or automation.
- Crates come from crates.io or from the owners listed in
  `.github/scripts/check-dependency-sources.py`.

Before submitting:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
```

[The development guide](docs/development.md) describes the layout. Contributions are licensed under
the project's MIT License.
