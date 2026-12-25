# CosmicZap agent guide

CosmicZap is a native WhatsApp client for the COSMIC desktop. It is ZapFast
with its egui interface replaced by [libcosmic](https://github.com/pop-os/libcosmic).

## Layout

- `crates/cosmiczap/`: the application. The window, every view, the keyboard,
  the tray and the clipboard. Pure libcosmic; it never names egui.
- `src/` (crate `cosmiczap-core`): ZapFast's engine. Protocol worker, archive,
  calls, audio, settings, translations and `app::App`, the application state.
  [docs/core-architecture.md](docs/core-architecture.md) describes it.
- `src/ui/`: ZapFast's views. No window paints them. They stay because their
  rules and text helpers are shared, and because the core's tests drive `App`
  through them.

## How the two meet

- Views read `&Model` and send `Message::Do(model::Action)`. `App::apply` runs
  the actions. Views never change application state themselves.
- `src/app/host.rs` drives `App` with an `egui::Context` that is never painted,
  so timers, repaint requests and wake-ups keep working.
- `Edit` closures (`model::edit`, `edit_task`, `toggle`) change what belongs to
  the window only: open menus, hover, scroll, drafts.
- Use `menu::context` for right-click menus. libcosmic's own `context_menu`
  opens in the wrong place inside a scrolled list; `menu/anchored.rs` says why.
- `Button::Transparent` hides unstyled text; tiles with text use
  `look::row_class()`.

## Product boundaries

- No browser engine, telemetry, hosted backend or account system.
- No automation: no bots, API, or scripted reading or sending of messages.
- The protocol comes from whatsapp-rust. Do not reimplement parts of it here.
- CosmicZap has its own folders, keyring entries, instance lock and app id
  (`src/identity.rs`). It never reads or changes ZapFast's.
- Never claim that the client cannot be detected or banned. See
  [docs/linked-device.md](docs/linked-device.md).

## Privacy

Do not read chat rows, message bodies, contacts, or other user content out of
`archive.db` or any exported log, not even read-only. Schema and row counts are
fine. Never log message contents, phone numbers, keys or QR payloads.

## Checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features
cargo test --workspace --all-features
cargo run --features demo -- --demo            # synthetic chats, no account
cargo run --features demo -- --demo --demo-page settings
```

The arms of `apply_flags` in `src/demo.rs` name the demo pages.

---

# Reversa

> Framework de Engenharia Reversa instalado neste projeto.

## Como usar

Use o fluxo adequado no chat:

- `reversa` — descobrir e documentar um sistema existente
- `reversa-new` — criar PRD e specs para um projeto novo
- `reversa-forward` — implementar ou evoluir código a partir das specs
- `reversa-migrate` — planejar a migração de um sistema legado
- `reversa-docs` — gerar o mini-site visual da documentação
- `impeccable` — design de front-end: criticar, auditar e polir interfaces (Impeccable, Apache 2.0)
- `reversa-debugger`: time Bugs, registrar e triar bugs; depois `reversa-debugger-fix`, `reversa-debugger-debate`, `reversa-depth-inspection` e `reversa-debugger-graph`
- `reversa-refactor`: time Code Quality, achar e priorizar melhorias no código; depois `reversa-restructure`, `reversa-modularize`, `reversa-decouple`, `reversa-optimize`, `reversa-simplify`, `reversa-standardize` e `reversa-prune`
- `reversa-agents-help` — consultar o catálogo completo de agentes

## Comportamento ao ativar

Quando o usuário digitar `reversa` sozinho em uma mensagem:

1. Ative o skill `reversa` disponível em `.agents/skills/reversa/SKILL.md`
2. Leia o SKILL.md na íntegra e siga exatamente as instruções do Reversa

## Regra não-negociável

Por padrão, nunca apague, modifique ou sobrescreva arquivos pré-existentes do projeto legado:
o Reversa escreve apenas em `.reversa/`, `_reversa_sdd/`, `_reversa_docs/`, `_reversa_forward/`, `_reversa_bugs/`, `_reversa_refactor/` e `_reversa_n8n/`.
A única exceção é a política configurável abaixo, controlada exclusivamente pelo usuário.

Antes de criar, modificar ou apagar qualquer arquivo fora das pastas próprias do Reversa, leia `.reversa/reversa-config.json` e obedeça ao resultado:

- Arquivo ausente, JSON inválido ou campo com tipo errado: trate como `allowLegacyEdits: false` (falha segura, nenhuma escrita fora das pastas do Reversa).
- `allowLegacyEdits: false`: recuse a escrita, informando o caminho recusado, o estado atual da config e o que o usuário deve editar para liberar.
- `allowLegacyEdits: true` com `allowedPaths` não vazio: escreva apenas em caminhos que casem com algum glob da lista (globs relativos à raiz do projeto, com `/`, suportando `*` e `**`).
- `allowLegacyEdits: true` com `allowedPaths` vazio ou ausente: projeto liberado; avise uma vez por sessão que a liberação é irrestrita.

Nunca crie nem edite `.reversa/reversa-config.json` por iniciativa própria: pedido na conversa não é liberação implícita, alterações nesse arquivo são ato exclusivo do usuário.
