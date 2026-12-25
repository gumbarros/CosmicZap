# Themes

By default CosmicZap uses the desktop's COSMIC theme: its colours, accent,
corners, font and light or dark mode, and it changes with them. Choose **Dark**
or **Light** in Settings > Appearance to fix the mode.

A palette of your own is a small JSON file in `~/.config/cosmiczap/themes/`.
**Settings > Appearance > Open themes folder** opens it. Each file appears in
the Theme picker under its name. The built-in palettes are ordinary files there
too; one you delete stays deleted.

```json
{
  "base": "dark",
  "colors": {
    "window": "#282828",
    "panel": "#1d2021",
    "text": "#ebdbb2",
    "accent": "#b8bb26"
  }
}
```

`base` is `dark` (the default) or `light`; colours are `#RRGGBB` or
`#RRGGBBAA`, and what you leave out comes from the base. COSMIC derives the
surfaces, borders and hover colours of the whole window from six of them:

| Name | What it colours |
| --- | --- |
| `window` | The window's background |
| `panel` | Cards, menus and your panes |
| `text` | Main text |
| `accent` | Buttons, selection, links and highlights |
| `danger` | Destructive actions and errors |
| `warning` | Warnings |

Palettes made for ZapFast load as they are. Its other colour names are
accepted, and COSMIC's derived colours are used in their place.

CosmicZap notices a new or changed file by itself; `cosmiczap reload-themes`
asks for it. A file with a mistake is skipped and its reason is in the log.
