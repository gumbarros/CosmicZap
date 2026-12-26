<p align="center">
  <img src="packaging/icons/cosmiczap.svg" alt="CosmicZap logo" width="88" height="88">
</p>

<h1 align="center">CosmicZap</h1>

<p align="center">A native WhatsApp client for the <a href="https://system76.com/cosmic">COSMIC</a> desktop, in Rust.</p>

<img src="docs/screenshot.png" alt="CosmicZap showing a chat list and a conversation">

**CosmicZap is built from [ZapFast](https://github.com/crmne/zapfast) by
[Carmine Paolino](https://github.com/crmne) and its contributors.** The WhatsApp
engine, the encrypted archive, calls, audio, translations and the application's
behaviour are theirs. CosmicZap replaces the egui interface with
[libcosmic](https://github.com/pop-os/libcosmic), so the app looks and behaves
like the rest of your desktop: your theme, accent, font and window controls.

## What it does

- Text with formatting, replies, edits, reactions, forwards, mentions, polls,
  stars and pins.
- Photos, videos, documents, voice messages, stickers, GIFs, contacts and
  locations, with a picture editor.
- Voice and video calls, status updates, channels and communities.
- Several WhatsApp numbers in one window.
- An encrypted archive on your computer, search, and chat export.
- Locked chats, an app lock, a tray icon and notifications.
- Keyboard shortcuts for almost everything: press `Ctrl+/` for the list.

## Status

This is a first version. It was checked with synthetic chats, the automated
tests, and a real start up to WhatsApp's linking code; **it has not yet been
used with a linked account**. Linux with COSMIC
is what it is made for. The code for other desktops, macOS and Windows is kept
from ZapFast but is not tested here.

## Build and install

For Ubuntu 26.04 and compatible systems, download the amd64 `.deb` from
[GitHub releases](https://github.com/gumbarros/CosmicZap/releases) and install it
with `sudo apt install ./cosmiczap_VERSION_amd64.deb`. Release tags must match
the application version (for example, `v0.1.0` for version `0.1.0`).

You need Rust (the version in `rust-toolchain.toml` is fetched by rustup) and,
on Pop!\_OS, Ubuntu or Debian:

```sh
sudo apt install libxkbcommon-dev libwayland-dev libgl1-mesa-dev \
  libasound2-dev libpipewire-0.3-dev clang libclang-dev cmake perl pkg-config
```

Then:

```sh
git clone https://github.com/gumbarros/CosmicZap
cd CosmicZap
cargo build --release --locked
packaging/install-user.sh
```

That installs to `~/.local` and adds CosmicZap to the launcher. To look around
without an account, run `cargo run --features demo -- --demo`.

## Link your phone

Open CosmicZap, then on the phone open WhatsApp, **Settings > Linked devices >
Link a device**, and scan the code. You can link with a phone number instead.

CosmicZap keeps its own folders and keyring entries. It does not import from
ZapFast or touch its data, and both can be installed at once.

## Read more

- [Files and privacy](docs/files-and-privacy.md)
- [What WhatsApp is told about this device](docs/linked-device.md)
- [Themes](docs/themes.md)
- [Contributing](CONTRIBUTING.md)

## Credits

- [ZapFast](https://github.com/crmne/zapfast) and
  [fastframe](https://github.com/crmne/fastframe), by Carmine Paolino and
  contributors (MIT)
- [libcosmic](https://github.com/pop-os/libcosmic), by System76 (MPL-2.0)
- [whatsapp-rust](https://github.com/oxidezap/whatsapp-rust)
- [Lucide](https://lucide.dev) icons (ISC), Noto Color Emoji (OFL), and
  [Pidgin](https://pidgin.im)'s notification sounds (GPL-2.0, see
  [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md))

CosmicZap is unofficial and not affiliated with WhatsApp, Meta, System76 or
ZapFast. Using an unofficial client may be against WhatsApp's terms of service
and could get an account restricted or banned. Use it at your own risk.

[MIT License](LICENSE).
