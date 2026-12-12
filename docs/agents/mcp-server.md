# MCP サーバー

`edictora mcp`。詳細は [DESIGN.md](../../DESIGN.md)「MCP サーバー」。

**CLI の薄い皮にする**。

- ツールは 18 個だけ。Chrome Web Store の掲載情報の `edictora_list_items` / `edictora_diff` / `edictora_pull` / `edictora_push` / `edictora_submit`、Firefox アドオン（AMO）の掲載情報の `edictora_amo_pull` / `edictora_amo_diff` / `edictora_amo_push`（`push` は `item` 1 件と `confirm: true` が必須。`item`・`locale` は `--item=<値>` / `--locale=<値>` の 1 引数で渡す。認証の `AMO_JWT_*` は `main` が読んで値で渡し、Setup による直接登録には env が付かないので、その経路では終了コード 2 で終わる）と、API の `edictora_api_*` 10 個（`status` / `upload` / `publish` / `upload_and_publish` / `cancel_submission` / `deploy_percentage` / `rollback` / `reviews` / `rating_summary` / `metrics`）。中身は `CliApp::run` を呼び出力をメモリで受ける（手順・安全策・終了コード・伏せ字を二重に持たない）。ツールを足すときは同じ薄い皮にし、ツール数を数えるテストと README の表を直す。
- **API ツール**: 書き込みの 6 つ（upload・publish・upload_and_publish・cancel_submission・deploy_percentage・rollback）は `confirm: true` が無ければ CLI を呼ぶ前に誤りにする（rollback は `validateOnly: true` なら不要）。値は `--opt=value` の 1 引数で渡し、`zipPath` は絶対パスだけ。認証の `CWS_*` は `main` が読んで値で渡す。**Setup による Claude Code・Codex への直接登録には env が付かない**ので、その経路の API ツールは終了コード 2 で終わる（Toolport の登録の env に足す）。
- **画面表示・login・update・プロファイル・chrome.exe の指定はツールに持たせない**（再ログイン時に CLI 側が表示つきの Chrome を自動で開く動きだけは例外で、説明文・INSTRUCTIONS に英語で書く。スキーマは `additionalProperties: false`）。
- push / submit（と API の書き込み）は `confirm: true` が無ければ書かず、`destructiveHint` を付ける。終了コード 3 は `isError: false`。
- 呼び出しは作業スレッド 1 本で順に実行し、`notifications/cancelled` で中断する。標準出力には JSON-RPC 以外を書かない。
- **実行中ロックはサーバーの生存期間中ずっと共有で持つ**（`main.rs`）。プロファイルのロック（排他）は `CliApp::run` がツールの実行中だけ持つ。
- 説明文には英語の検索語（Chrome Web Store・Firefox add-ons・AMO・store listing・description）を入れ、ASCII だけにする（テストで固定）。
- **Setup 版はフックで Claude Code・Codex へ自動登録・解除する**（`install/connect.rs`）。公式 CLI の `.exe` だけを時間制限つきで呼ぶ、既に自分を指す登録は触らない、解除は自分の exe を指す登録だけ、Portable 版は登録しない。テストはスタブ。
