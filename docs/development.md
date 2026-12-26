# Development guide

CosmicZap is a native WhatsApp client for the COSMIC desktop. It is ZapFast
with its egui interface replaced by libcosmic.

## Project layout

- `crates/cosmiczap/` contains the application window, views, keyboard, tray,
  and clipboard integration. It uses libcosmic throughout.
- `src/` is the `cosmiczap-core` crate: the protocol worker, archive, calls,
  audio, settings, translations, and application state.
- `src/ui/` contains toolkit-independent rules, data, and text helpers shared
  by the application and core tests.
- [Core architecture](core-architecture.md) describes how the host, model,
  backend, and views fit together.

## UI and core boundary

Views read `&Model` and send `Message::Do(model::Action)`. The core host runs
those actions and returns window commands, clipboard text, and wake deadlines.
`src/app/host.rs` advances the same application state with or without a window;
core tests use model actions and synthetic host input.

`Edit` closures (`model::edit`, `edit_task`, and `toggle`) change window-only
state such as open menus, hover, scroll, and drafts. Use `menu::context` for
right-click menus: libcosmic's `context_menu` opens in the wrong place inside a
scrolled list; `menu/anchored.rs` documents the reason. `Button::Transparent`
hides unstyled text, so tiles with text use `look::row_class()`.

## Product boundaries

- No browser engine, telemetry, hosted backend, or account system.
- No bots, API, or scripted reading or sending of messages.
- WhatsApp protocol behavior comes from whatsapp-rust; do not reimplement it.
- CosmicZap has its own folders, keyring entries, instance lock, and app id
  (`src/identity.rs`). It never reads or changes ZapFast's.
- Do not claim that the client cannot be detected or banned. See
  [linked device behavior](linked-device.md).

## Privacy

Do not read chat rows, message bodies, contacts, or other user content from
`archive.db` or exported logs, even read-only. Schema and row counts are fine.
Never log message contents, phone numbers, keys, or QR payloads. See
[files and privacy](files-and-privacy.md) for user-facing storage details.

## Checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features
cargo test --workspace --all-features
cargo run --features demo -- --demo
cargo run --features demo -- --demo --demo-page settings
```

The arms of `apply_flags` in `src/demo.rs` name the demo pages. Demo mode uses
synthetic chats and does not need an account.
