<p align="center">
  <img src="icon/app_icon.png" alt="Edictora icon" width="128">
</p>

# Edictora

English | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

**A Windows tool that reads, compares and updates your Chrome Web Store and Firefox add-ons (AMO) listings in bulk, using source files kept in each extension's repository.**

The CWS API can't read or write listings, so Edictora drives the Developer Dashboard in its own Chrome profile. Firefox add-ons use the AMO API v5 directly, without Chrome.

> [!IMPORTANT]
> Verified with the dashboard in **Japanese** (English is recognized but unverified). If a field or button can't be found, it stops without changing anything.

## Install

Requires Windows 10/11 (x86_64), plus Chrome and a CWS developer account for CWS listings. `Edictora-win-Setup.exe` installs to `%LOCALAPPDATA%\Edictora` without admin rights and adds it to your user `Path`. It updates at sign-in or via `edictora update`; uninstalling keeps your data.

## Commands

- `pull`: read current values. `diff` (default): show differences.
- `push`: rewrite only differing fields, **save as draft**, reload and verify (needs `--yes`).
- `submit --item <id> --yes`: submit one item for review.
- `create --package <zip> --yes`: create a new CWS draft from a Manifest V3 package and print its ID and next steps. Drafts can't be deleted, so a duplicate name or reached item limit stops with exit code 4; after exit code 6, check the item list instead of rerunning. Japanese dashboard only.
- `amo pull|diff|push|create`: Firefox listings and new add-ons. See [Firefox add-ons (AMO)](#firefox-add-ons-amo).
- `login`: sign in to Google in the dedicated profile (`--wait 1-120` minutes). `update`: install a newer version.
- `api <action> --item <id>`: call the CWS API directly (no Chrome or `config.json`). Actions: `status`, `upload`, `publish`, `upload-and-publish`, `cancel-submission`, `deploy-percentage`, `rollback`, `reviews`, `rating-summary`, `metrics`. Writes need `--yes` (`rollback --validate-only` doesn't).

```powershell
edictora diff
edictora push --item <id> --locale en --yes
edictora api upload-and-publish --item <id> --zip build\ext.zip --yes
```

`api` reads `CWS_CLIENT_ID`, `CWS_CLIENT_SECRET`, `CWS_REFRESH_TOKEN` (OAuth; no service accounts) and `CWS_PUBLISHER_ID` (your real publisher ID, not `me`) from the environment. Read actions are verified against the live API; writes are not yet.

Chrome runs windowless; AI agents should read the error and the snapshot in `Edictora.Data\diagnostics` instead of using `--show-browser`.

Exit codes: 0 success, 1 error, 2 invalid arguments, config or `CWS_*` / `AMO_JWT_*` variables (nothing opened or sent), 3 differences, 4 write refused, 5 sign-in required, 6 outcome unknown or partly applied (`api` and `amo` writes, `create`), 130 interrupted.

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

- `googleAccount` (optional, top level): email of the account owning your items, for profiles signed in to several accounts. Commands stop before writing if the signed-in account differs.
- URL fields: omit to leave alone; `""` means empty. **`homepageUrl` is required to submit for review**: if empty, `submit` stops with a dedicated error, and `push` / `diff` warn.
- Sections are the lines between the headings (Rust `regex`, no lookaround); `""` means empty.
- Images: PNG, checked before Chrome, compared by decoded pixels. Deleting an image takes effect immediately, so rerun a stopped push.
- `privacy` (single purpose, permission justifications, data usage, policy URL): texts ≤1,000 chars; a permission-set mismatch stops `push`. `remoteCode` is unsupported.
- `language` (optional, items without `_locales` only): the option value of the Language field (`ja`, `en`, `en_US`); set before the description, and `locales` must be that one language.
- `visibility` (optional): `public` or `unlisted` on the Distribution tab (`--only distribution`). Pricing and regions are not handled.
- Category, privacy, `visibility`, and writing images or `language` need the Japanese dashboard.

## Firefox add-ons (AMO)

`edictora amo pull|diff|push [--item <addon>]... [--locale <code>]... [--config <file>]` manages addons.mozilla.org listings from `amoAddons[]` in the same `config.json`. Omitted fields are never touched; an empty string is an error.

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

- `name` and `summary` take a string or the same `file` / `sectionStart` / `sectionEnd` object as `description`. `description` and `privacyPolicy` are plain text: Markdown symbols appear as written.
- Auth: `AMO_JWT_ISSUER` and `AMO_JWT_SECRET` (your AMO API key) from the environment.
- `pull` and `diff` only display. `diff` exits 3 on differences, 1 if a field can't be compared.
- `push` needs exactly one `--item` and `--yes`, always reads and compares first, and writes only enabled extensions that are public, nominated (awaiting review) or incomplete (otherwise exit code 4). It reads back and verifies afterwards. **AMO may publish these writes immediately, without a review.**
- After exit code 6, run `edictora amo diff` before retrying. Writes are never retried automatically.
- `amo create --item <guid> --package <file> --license <slug> [--source <archive>] --yes` creates a new listed add-on (this submits its first version for review), then writes the listing like `push`. The config entry whose `addon` is that GUID needs `categories`, plus both `name` and `summary` in the language AMO will use as the default locale (the `default_locale` of `manifest.json`, or `en-US` if there is none or AMO does not offer that language); the package's `manifest.json` must declare the same `browser_specific_settings.gecko.id`. `--source` (`.zip`, `.tar.gz`, `.tgz`, `.tar.bz2`) attaches the source code, which AMO requires for bundled or minified code. An existing GUID stops with exit code 4; after exit code 6, run `edictora amo pull` first.
- Not yet verified against the live AMO API.

## Safeguards

Fields are verified before and after saving. CWS items pending review are never written. The profile is never deleted and is used by one edictora at a time. Listing writes never cancel a review; only `api cancel-submission --yes` does. After exit code 6 from `api`, run `api status` before retrying or re-uploading.

## MCP server

`edictora mcp` (stdio) exposes 18 tools: `edictora_list_items`, `_diff`, `_pull`, `_push` and `_submit` (both need `confirm: true`), `edictora_amo_pull`, `_diff` and `_push` (needs `item` and `confirm: true`), plus ten `edictora_api_*`, one per `api` action (the six writes need `confirm: true`, except `rollback` with `validateOnly: true`). `create` and `amo create` are CLI only. The `api` and `amo` tools read `CWS_*` / `AMO_JWT_*` from the server's env; Setup's direct registration doesn't set them, so add them yourself (otherwise exit code 2). Setup registers the server with Claude Code and Codex on `PATH`, unless Toolport serves it (`mcpRegistration`: `auto`/`direct`/`off`). Manually:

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
