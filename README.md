<p align="center">
  <img src="icon/app_icon.png" alt="Edictora icon" width="128">
</p>

# Edictora

English | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

**A Windows tool that reads, compares and updates your Chrome Web Store and Firefox add-ons (AMO) listings in bulk, using source files kept in each extension's repository.**

The CWS API can't read or write listings, so Edictora drives the Developer Dashboard in its own Chrome profile over CDP. Firefox add-ons (AMO) go through the AMO API v5 directly (`edictora amo`, no Chrome).

> [!IMPORTANT]
> Verified with the dashboard in **Japanese** (English is recognized but unverified). If a field or button can't be found, it stops without changing anything.

## Install

Requires Windows 10/11 (x86_64), Chrome and a CWS developer account. `Edictora-win-Setup.exe` installs to `%LOCALAPPDATA%\Edictora` without admin rights and adds it to your user `Path`. It updates at sign-in or via `edictora update`; uninstalling keeps your data.

## Commands

- `pull`: read current values. `diff` (default): show differences.
- `push`: rewrite only differing fields, **save as draft**, reload and verify (needs `--yes`).
- `submit --item <id> --yes`: submit one item for review.
- `create --package <zip> --yes`: create a new CWS item (draft) from a Manifest V3 package and print its ID and next steps. A draft can't be deleted; an item with the same name or a reached limit stops with exit code 4. After exit code 6, don't rerun: check the item list. Japanese dashboard only; not available over MCP.
- `amo pull|diff|push|create`: Firefox add-ons (AMO) listings and new add-ons, no Chrome. See [Firefox add-ons (AMO)](#firefox-add-ons-amo).
- `login`: sign in to Google in the dedicated profile (`--wait 1-120` minutes). `update`: install a newer version.
- `api <action> --item <id>`: call the Chrome Web Store API directly (no Chrome, no `config.json`). Actions: `status`, `upload`, `publish`, `upload-and-publish`, `cancel-submission`, `deploy-percentage`, `rollback`, `reviews`, `rating-summary`, `metrics`. Writes need `--yes` (`rollback --validate-only` doesn't).

```powershell
edictora diff
edictora push --item <id> --locale en --yes
edictora api upload-and-publish --item <id> --zip build\ext.zip --yes
```

`api` reads `CWS_CLIENT_ID`, `CWS_CLIENT_SECRET`, `CWS_REFRESH_TOKEN` (OAuth; service accounts aren't supported) and `CWS_PUBLISHER_ID` from the environment; the endpoints can't be changed. A missing or invalid variable stops with exit code 2 before any request. Not yet verified against the live API. `CWS_PUBLISHER_ID` must be your real publisher ID (not `me`; at least 8 characters).

Chrome runs windowless; AI agents shouldn't use `--show-browser` (read the error and the snapshot in `Edictora.Data\diagnostics`).

Exit codes: 0 success, 1 error, 2 invalid arguments/config or missing `CWS_*` / `AMO_JWT_*` variables (Chrome not opened), 3 differences, 4 write aborted (`amo`: not an enabled extension that is public, nominated or incomplete, check with `amo diff`; `amo create`: the GUID already exists; `create`: same name or item limit), 5 sign-in required, 6 outcome unknown or partly applied (`api` and `amo` writes, `create`), 130 interrupted.

## Configuration

`%APPDATA%\Edictora\config.json` (or `--config`). **Omitted fields are never touched.** Unknown keys error; comments allowed.

```jsonc
{
  "items": [{
    "itemId": "abcdefghijklmnopabcdefghijklmnop",
    "baseDir": "D:\\Dev\\MyExtension",
    "locales": { "en": {
      "description": { "file": "webstore/listing.en.txt", "sectionStart": "^■ Description", "sectionEnd": "^■ Category" },
      "homepageUrl": "https://example.com/", "supportUrl": ""
    }},
    "images": { "icon": "icons/icon-128.png", "globalScreenshots": { "dir": "webstore/images/en" } }
  }]
}
```

- `googleAccount` (optional, top level): email of the account owning your items, for profiles signed in to several accounts. The dashboard opens with `authuser`; commands stop before writing if the signed-in account differs. Malformed: exit code 2.
- URL fields: omit to leave alone; `""` means empty. **`homepageUrl` is required to submit for review**: if empty, `submit` stops with a dedicated error, and `push` / `diff` warn.
- Sections are the lines between the headings (Rust `regex`, no lookaround); `""` means empty.
- Images: PNG, checked before Chrome, compared by decoded pixels. Deleting an image takes effect immediately, so rerun a stopped push.
- `privacy` (single purpose, permission justifications, data usage, policy URL): texts ≤1,000 chars; a permission-set mismatch stops `push`. `remoteCode` is unsupported. Category, images and privacy need the Japanese dashboard.
- `language` (optional, items without `_locales` only): the option value of the Language field (`ja`, `en`, `en_US`); set before the description, and `locales` must be that one language.
- `visibility` (optional): `public` or `unlisted` on the Distribution tab (`--only distribution`). Pricing and regions are not handled. Writing `language` and `visibility` needs the Japanese dashboard.

## Firefox add-ons (AMO)

`edictora amo pull|diff|push [--item <addon>]... [--locale <code>]... [--config <file>]` manages listings on addons.mozilla.org through the AMO API v5. It uses no Chrome, profile or sign-in, and reads `amoAddons[]` in the same `config.json` (independent of `items[]`; omitted fields are never touched, and an empty string is an error).

```jsonc
{
  "amoAddons": [{
    "addon": "my-addon",              // slug, GUID or numeric id
    "baseDir": "D:\\Dev\\MyExtension",
    "locales": { "en-US": {
      "name": "My Addon", "summary": "Does one thing well.",
      "description": { "file": "store/en.md", "sectionStart": "^# Description", "sectionEnd": "^# " },
      "homepage": "https://example.com/", "supportUrl": "https://example.com/support",
      "supportEmail": "support@example.com", "privacyPolicy": { "file": "PRIVACY.md" }
    }},
    "categories": ["bookmarks"], "tags": ["notes"],
    "screenshots": [{ "file": "shots/1.png", "caption": { "en-US": "Main view" } }],
    "icon": "icons/icon-128.png"
  }]
}
```

- `name` and `summary` take a string or the same `file` / `sectionStart` / `sectionEnd` object as `description`. `description` and `privacyPolicy` are plain text: Markdown symbols are escaped so they appear as written, and URLs that AMO turns into links still compare as equal.
- Auth: `AMO_JWT_ISSUER` and `AMO_JWT_SECRET` (your AMO API key) from the environment; the endpoint can't be changed. Missing or invalid values stop with exit code 2 before any request. A JWT is made per request and is never sent when fetching images.
- `pull` and `diff` only display. `diff` exits 3 on differences, 1 if a field can't be compared (for example an icon served at another size).
- `push` needs exactly one `--item` and `--yes`, always reads and compares first, and writes only enabled extensions that are public, nominated (awaiting review) or incomplete (otherwise exit code 4). Order: fields, privacy policy, screenshots (create, reorder, delete the rest), icon. It reads back and verifies afterwards. **AMO may publish these writes immediately, without a review.**
- Exit code 6 (outcome unknown or partly applied) means: run `edictora amo diff` before retrying. Writes are never retried automatically.
- `amo create --item <guid> --package <file> --license <slug> [--source <archive>] --yes` creates a new listed add-on (this submits its first version for review), then writes the listing like `push`. The config entry whose `addon` is that GUID needs `categories` and a locale with `name` and with `summary`; the package's `manifest.json` must declare the same `browser_specific_settings.gecko.id`. `--source` (`.zip`, `.tar.gz`, `.tgz`, `.tar.bz2`) attaches the source code, which AMO requires for bundled or minified code. An existing GUID stops with exit code 4; after exit code 6, check with `edictora amo pull` first.
- Not yet verified against the live AMO API (for example deleting previews, image hosts, icon resizing, and all of `amo create`).

## Safeguards

Fields are verified before and after saving. Items pending review are never written. The profile is never deleted and is used by one edictora at a time. No bulk submit. Listing writes never cancel a review; only `api cancel-submission --yes` does. On exit code 6, run `api status` before retrying and never re-upload.

## MCP server

`edictora mcp` (stdio) exposes 18 tools: `edictora_list_items`, `_diff`, `_pull`, `_push` (needs `confirm: true`) and `_submit`, `edictora_amo_pull`, `_diff` and `_push` (needs `item` and `confirm: true`; reads `AMO_JWT_*` from the server's env), plus ten `edictora_api_*` (`status`, `upload`, `publish`, `upload_and_publish`, `cancel_submission`, `deploy_percentage`, `rollback`, `reviews`, `rating_summary`, `metrics`; the six writes need `confirm: true`, `rollback` not with `validateOnly: true`). The `api` tools read `CWS_*` from the server's env, which Setup's direct registration doesn't set (they exit 2 there; add the variables to the Toolport entry's env). Setup registers it with Claude Code and Codex on `PATH`, unless Toolport serves it (`mcpRegistration`: `auto`/`direct`/`off`). Manually:

```powershell
claude mcp add --scope user edictora -- "$env:LOCALAPPDATA\Edictora\current\edictora.exe" mcp
```

Codex (`codex mcp add edictora -- <exe> mcp`) and JSON clients (`"args": ["mcp"]`) use the same exe. On a gateway such as Toolport, raise the per-call timeout (e.g. `requestTimeoutMs: 1800000`); 30 s cuts off diff and push.

## Display language

Nine languages; set `EDICTORA_LANGUAGE` (`ja`, `en`, `zh-CN`, `zh-TW`, `ko`, `es`, `fr`, `de`, `pt-BR`), else locale variables, else Windows. `edictora mcp` answers in English. Config: `%APPDATA%\Edictora`; profile, logs, diagnostics: `%LOCALAPPDATA%\Edictora.Data`.

## Building

`cargo build --release`, `cargo test`. Releases: [docs/release.md](docs/release.md).

## License

See [LICENSE](LICENSE) and [PRIVACY_POLICY.md](PRIVACY_POLICY.md).
