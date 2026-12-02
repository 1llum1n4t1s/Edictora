<p align="center">
  <img src="icon/app_icon.png" alt="Edictora icon" width="128">
</p>

# Edictora

English | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

**A Windows tool that reads, compares and updates your Chrome Web Store listings in bulk, using source files kept in each extension's repository.**

The CWS API has no way to read or write listings, so Edictora drives Chrome with a dedicated profile over CDP and edits the Developer Dashboard.

> [!IMPORTANT]
> Verified with the dashboard in **Japanese** (English is recognized but unverified). If a field or button can't be found, Edictora stops without changing anything.

## Install

Requires Windows 10/11 (x86_64), Google Chrome and a CWS developer account.

Run `Edictora-win-Setup.exe`: it installs to `%LOCALAPPDATA%\Edictora` without admin rights and adds `edictora` to your user `Path`. At sign-in, `edictora-updater.exe` installs newer versions; run `edictora update` to update by hand. The Portable zip doesn't update at sign-in; run `current\edictora.exe update`. Uninstalling keeps your data and settings.

## Commands

- `pull`: read current values. `diff` (default): show differences.
- `push`: rewrite only differing fields, **save as draft**, reload and verify. Writes only with `--yes`.
- `submit --item <id> --yes`: submit one item for review.
- `login`: sign in to Google in the dedicated profile (`--wait 1-120` minutes).
- `update`: install a newer version.

```powershell
edictora diff
edictora push --item <id> --locale en --yes
edictora diff --only privacy --item <id>
```

Chrome runs windowless; an expired sign-in opens a window. Don't use `--show-browser` from AI agents or scripts; use the error message and the page snapshot in `%LOCALAPPDATA%\Edictora.Data\diagnostics`.

Exit codes: 0 success, 1 error, 2 invalid arguments/config (Chrome not opened), 3 differences, 4 write aborted, 5 sign-in required, 130 interrupted.

## Configuration

`%APPDATA%\Edictora\config.json` (or `--config`). **Fields you leave out are never touched.** Unknown keys are errors; comments allowed.

```jsonc
{
  "items": [{
    "itemId": "abcdefghijklmnopabcdefghijklmnop",
    "baseDir": "D:\\Dev\\MyExtension",
    "category": "productivity",
    "locales": { "en": {
      "description": { "file": "webstore/listing.en.txt", "sectionStart": "^■ Description", "sectionEnd": "^■ Category" },
      "homepageUrl": "https://example.com/", "supportUrl": ""
    }},
    "images": { "icon": "icons/icon-128.png", "smallTile": "tile-small.png", "marquee": "marquee.png",
      "globalScreenshots": { "dir": "webstore/images/en" }, "localizedScreenshots": { "ja": { "dir": "webstore/images/ja" } } }
  }]
}
```

- Sections are the lines between the headings (Rust `regex`, no lookaround); `""` means empty.
- Images: PNG, checked before Chrome. Compared by decoded pixels; deleting an image takes effect immediately, so rerun a stopped push.
- `privacy` (single purpose, permission justifications, data usage, policy URL): texts ≤1,000 chars; a permission-set mismatch stops `push`. `remoteCode` is unsupported. Category, images and privacy require the Japanese dashboard.

## Safeguards

Every field is verified before and after saving; on mismatch it stops. Items pending review are never written. The profile is never deleted, and one edictora uses it at a time. No bulk submit.

## MCP server

`edictora mcp` (stdio) exposes `edictora_list_items`, `edictora_diff`, `edictora_pull`, `edictora_push` (needs `confirm: true`) and `edictora_submit`. Setup registers it with Claude Code and Codex when `claude.exe` / `codex.exe` are on `PATH`, unless Toolport already serves it (`mcpRegistration`: `auto`, `direct`, `off`). See [Registering by hand](docs/readme/mcp-registration.md).

## Display language

Nine languages; set `EDICTORA_LANGUAGE` (`ja`, `en`, `zh-CN`, `zh-TW`, `ko`, `es`, `fr`, `de`, `pt-BR`), else locale variables, else Windows. `edictora mcp` answers in English.

## Files

Config `%APPDATA%\Edictora`; profile, logs and diagnostics `%LOCALAPPDATA%\Edictora.Data`.

## Building

`cargo build --release`, `cargo test`. Bun is needed only to change `page-scripts/`. Releases: Cloudflare R2 `https://edictora.kagayoi.com` (Velopack `win`); see [docs/release.md](docs/release.md).

## License

See [LICENSE](LICENSE) and [PRIVACY_POLICY.md](PRIVACY_POLICY.md).
