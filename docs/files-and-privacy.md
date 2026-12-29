# Files and privacy

CosmicZap has no telemetry, analytics, crash reports, advertising or server of
its own.

## Where things are

CosmicZap uses its own folders and keyring entries. It does not read, move or
change those of ZapFast, and both can be installed and run at once, each linked
as its own device.

| What | Where on Linux |
| --- | --- |
| Settings | `~/.config/cosmiczap/settings.json` |
| Linked numbers | `~/.config/cosmiczap/accounts.json` |
| Themes | `~/.config/cosmiczap/themes/` |
| Session keys | `~/.local/state/cosmiczap/accounts/<id>/session.db` |
| Messages | `~/.local/state/cosmiczap/accounts/<id>/archive.db` |
| Settings of one number, stickers, wallpaper | the same folder |
| Attachments and profile pictures | `~/.cache/cosmiczap/accounts/<id>/` |
| Log, and the run before's | `~/.local/state/cosmiczap/cosmiczap.log`, `cosmiczap.previous.log` |

`archive.db` is encrypted with SQLCipher. Its key is a random one kept in the
Secret Service, such as GNOME Keyring, under
`io.github.gumbarros.CosmicZap`. Without that entry the archive cannot be read,
so back up both. Everything else is an ordinary file that CosmicZap does not
encrypt: use full-disk encryption to protect it.

The log records warnings, errors and call statistics, never message contents,
phone numbers or keys.

## What it connects to

- **WhatsApp**, while it runs.
- **GitHub**, once a day, to ask for the newest version. Turn off **Check for
  updates** in Settings to stop it. CosmicZap only announces a release; it never
  installs one, because its releases are not signed.
- **A website whose link you write**, to make the preview, unless **Disable link
  previews** is on in WhatsApp on your phone.
- **GIPHY**, only while you use the GIF tab.
- **Signal's sticker CDN**, only when you import a Signal sticker pack.

A proxy set in Settings applies to all of these. Notifications go through your
desktop, which may keep them; **Notification preview** decides what they say.

## App lock

**Settings > Privacy > App lock** hides the window behind a password. It keeps
people at this computer out of your chats. It does not encrypt anything beyond
the archive, and somebody who can edit your files can remove it.

If you forget the password, **Unlink this computer** on the lock screen
unlinks every account and deletes its local chats. The lock stays on if an
archive cannot be opened or cleared. Unlock or restore your keyring if needed,
restart CosmicZap and try again.

![Recovery instructions when the archive cannot be opened](app-lock-refused.png)

## Deleting everything

1. **Settings > Account > Unlink this computer**, for each number.
2. Quit, then delete the three `cosmiczap` folders above.
3. Delete the `io.github.gumbarros.CosmicZap` entries from your keyring.

## Recording a call for diagnosis

`COSMICZAP_CALL_VIDEO_DUMP` and `COSMICZAP_CALL_AUDIO_DUMP`, set to a folder,
make each call write its video or audio there. The files hold both people, so
use them only when the other side agreed, and delete them afterwards.
