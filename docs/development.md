# Development guide

CosmicZap is a native WhatsApp client for the COSMIC desktop. It is ZapFast
with its egui interface replaced by libcosmic. It runs on Linux only: do not add
code, dependencies, or packaging for macOS or Windows.

## Project layout

The repository is a Cargo workspace. The root `Cargo.toml` is only the
workspace: it holds the version, every shared dependency, and the build
profiles. All code is in `crates/`, one folder per crate.

| Crate | Contents | Uses |
| --- | --- | --- |
| `cosmiczap` | The application: window, views, keyboard, and clipboard, in libcosmic | `core` |
| `core` | Application state, accounts, notifications, app lock, demo, and `ui/` (toolkit-independent rules and text helpers) | everything below |
| `backend` | The protocol worker, stickers, and wallpaper import | everything below |
| `calls` | Call state, call audio, echo cancellation, and video rate control | `media`, `model`, `engine` |
| `archive` | The encrypted archive, application folders, and custom sounds | `model`, `engine` |
| `messages` | Reading protobufs and history chunks into application types, and media file names | `model` |
| `model` | Application types, settings, themes, markup, and text rules | `net`, `i18n`, `engine` |
| `media` | Audio, video, animations, and the camera | `engine` |
| `net` | TLS, proxies, the WebSocket transport, and updates | |
| `i18n` | Translations, compiled from `assets/i18n`, and bidirectional text | |
| `engine` | Small window-independent types, picture editing, and the voice codec | |

Package names carry a `cosmiczap-` prefix, except the application's own.
[Core architecture](core-architecture.md) describes how the host, model,
backend, and views fit together.

### Working across crates

- Dependencies only go down the table. When two crates need the same type, put
  it in the lower one; `devices.rs` in `model` exists for this reason.
- A crate's `lib.rs` names the modules it uses from lower crates, so code says
  `crate::settings` wherever that module is. The application depends on
  `cosmiczap-core` alone, which re-exports the rest.
- Put new code in the lowest crate that can hold it. A change rebuilds its own
  crate and every crate above it, so `model` and `engine` cost the most to
  change.
- `cfg(test)` is off in a crate built for another crate's tests. Fixtures that
  other crates' tests use take `cfg(any(test, feature = "test-support"))`, and
  those crates enable the feature under `[dev-dependencies]`. Never enable it
  under `[dependencies]`.
- Name a new dependency's version in the root `[workspace.dependencies]` and
  take it with `workspace = true`.
- List a source that asks for a translation in `assets/i18n/POTFILES`.

To work on one crate, check or test it alone:

```sh
cargo check -p cosmiczap-archive
cargo test -p cosmiczap-archive
```

The first such run is slow: Cargo builds the shared dependencies again with only
the features that crate needs. Later runs reuse them.

`cargo build --timings` writes a report of where a build spends its time.

## UI and core boundary

Views read `&Model` and send `Message::Do(model::Action)`. The core host runs
those actions and returns window commands, clipboard text, and wake deadlines.
`crates/core/src/app/host.rs` advances the same application state with or without a window;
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
  (`crates/engine/src/identity.rs`). It never reads or changes ZapFast's.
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

The arms of `apply_flags` in `crates/core/src/demo.rs` name the demo pages. Demo mode uses
synthetic chats and does not need an account.
