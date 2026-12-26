# What WhatsApp is told about this device

CosmicZap links as a companion device through
[whatsapp-rust](https://github.com/oxidezap/whatsapp-rust), like WhatsApp Web.
ZapFast sent its own name when it linked, so its accounts could be told apart
from every other client by that name alone
([crmne/zapfast#774](https://github.com/crmne/zapfast/issues/774)).

CosmicZap registers with:

| Field | Value |
| --- | --- |
| Operating system | `Linux` |
| Platform | `CHROME`, the browser kind that matches the rest of the handshake |
| Application name | not sent |
| Application version | not set by CosmicZap |
| Computer name | not sent |

The tests of `linked_device` in `crates/backend/src/backend/worker/tests/connection.rs` hold it to that.
On the phone, **Linked devices** therefore shows a browser on your system
rather than "CosmicZap".

## What this does not do

This removes a name. It does not make the client invisible, and it does not
make an account safe from being restricted or banned.

- whatsapp-rust fills in a default version for the fields left unset, which is
  not a real browser's version.
- The TLS and WebSocket handshakes are those of a native program, not of
  Chrome.
- How a client behaves on the wire can still differ from WhatsApp Web.
- What was registered stays registered. A device linked before a change keeps
  the old values until you unlink it and link again.

Using an unofficial client may be against WhatsApp's terms of service. Use it
at your own risk.
