---
name: run-edictora
description: Edictora（ストア掲載情報を扱う CLI と MCP サーバー。GUI なし）をビルド・起動・実行し、オフラインの動作確認やテストを行う。
---

`driver.mjs` が debug 版の `edictora mcp` を隔離した保存先と架空の設定で起動し、`initialize`・`tools/list`・`edictora_list_items` まで通す。
Chrome を開かず、ストアにも接続しない。画面は無い。前提は Windows、Rust、Bun。

## 起動して操作（まずこれ）

```powershell
cargo build --locked
bun --no-env-file .claude/skills/run-edictora/driver.mjs
```

最後に `OK` が出れば成功。driver は `EDICTORA_ROAMING_ROOT`・`EDICTORA_LOCAL_ROOT` を一時フォルダーへ向け、`CWS_*`・`AMO_JWT_*` を外して起動し、終わると消す。

## CLI

```powershell
.\target\debug\edictora.exe --help
```

## テスト

```powershell
cargo test --locked --test config_loader
```

全件は `docs/agents/build-and-test.md`。テストと動作確認で Chrome を起動しない。

## 落とし穴

- `login`・`pull`・`diff`・`push`・`submit`・`create` は専用プロファイルの Chrome でダッシュボードに接続する。確認目的では実行しない。`--show-browser` は使わない。
- 保存先の 2 変数を省くと本人の設定とログを使う。
