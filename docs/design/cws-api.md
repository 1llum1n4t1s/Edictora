# Chrome Web Store API（`edictora api`）

[背景と目的](background-and-goals.md)の分担のうち、API で行う側。運用を終える KG.cws-mcp（TypeScript の MCP サーバー）の機能を移した。画面操作（`pull` / `diff` / `push` / `submit`）とは別の経路で、Chrome も `config.json` もプロファイルのロックも使わず、CWS API v2 を WinHTTP（[構成](architecture.md)）で直接呼ぶ。

## 入口

- CLI: `edictora api <action> --item <id> [...]`。action は `status` / `upload` / `publish` / `upload-and-publish` / `cancel-submission` / `deploy-percentage` / `rollback` / `reviews` / `rating-summary` / `metrics`。`--item` は全 action で必須（32 文字の ID を 1 つだけ。一括指定や既定アイテムは持たない）。`--config` / `--profile` / `--chrome` / `--show-browser` / `--locale` / `--only` は受け付けない。
- MCP: `edictora_api_*` の 10 ツール（読み取り 4・書き込み 6）。CLI の引数の配列を作って `CliApp::run` を呼ぶだけの薄い皮（[MCP サーバー](mcp-server.md)）。
- 掲載情報の読み書き（`get` / `update-metadata`）は移していない。掲載情報は `pull` / `push` が受け持つ。

## モジュール（`crates/edictora/src/cws_api/`）

| ファイル | 責務 |
|---|---|
| `endpoints.rs` | 接続先。本番の固定値と、テスト用の 127.0.0.1 の 2 通りだけ |
| `auth.rs` | 環境変数の検査と、OAuth のアクセストークンの取得 |
| `query.rs` | クエリ・本文の組み立て（publish・rollback・deploy-percentage・reviews・metrics） |
| `outcome.rs` | upload の成否判定（`uploadState`・`itemError`）、status の要約、エラーの助言 |
| `redact.rs` | 秘密値の伏せ字（`SecretRedactor`） |
| `actions.rs` | action ごとの手順と、結果から終了コード・出力を決める部分 |
| `mod.rs` | `CwsClient`（トークン付きの GET / POST）、通信の失敗を分類して送る `send_api`（トークン取得・AMO も共有）、`main` が作って渡す `CwsApiSetup` |

引数の解釈は `cli/api_args.rs`（形式の誤りは通信の前に終了コード 2）、実行と出力の整形は `cli/api.rs`。

## 認証と接続先

- 認証は OAuth の refresh token。環境変数 `CWS_CLIENT_ID` / `CWS_CLIENT_SECRET` / `CWS_REFRESH_TOKEN` / `CWS_PUBLISHER_ID` の 4 つが要る。service account の鍵は非対応で、設定されていても読まない。publisherId は `me` に頼らず必須（CLI のオプション・MCP の引数にはしない。形式は `[A-Za-z0-9._-]{8,128}`。`me` は不可。短い値は伏せ字の部分一致が出力全体を壊すため）。
- **環境変数を読むのは `main` だけ**（`CwsApiSetup::from_process_environment`）。CLI・MCP のツール・テストは値で渡された `CwsEnv` だけを見る。不足・不正は通信の前に終了コード 2 で止め、エラー文には変数の名前だけを出す（値は出さない）。
- **接続先を差し替える手段（環境変数・CLI・設定）は意図的に無い。** `EDICTORA_UPDATE_URL` のような口があると、refresh token・client secret・アクセストークンを任意のホストへ送らされうるため。テストはライブラリ API で loopback の接続先を注入する。
- 秘密の行き先を分ける: refresh token と client secret はトークン用の接続先（`oauth2.googleapis.com`）にだけ、`Authorization`（アクセストークン）は API 用の接続先（`chromewebstore.googleapis.com` の `/v2` と `/upload/v2`）にだけ付ける。
- アクセストークンはアクション 1 回につき 1 回だけ取得し、プロセスをまたぐキャッシュは持たない。
- 秘密を持つ型（`CwsEnv`・`SecretRedactor`・`HttpRequest`）は Debug を導出せず、値を出さない。

## 出力と伏せ字

- 標準出力は CWS の生の JSON だけ。`upload-and-publish` だけは各段階をまとめた合成 JSON（`{"steps":[{"step","httpStatus","ok","response"}]}`）。標準エラーは人向けの要約・助言・注意（表示言語の文言）。
- **標準出力・標準エラー・ログへ書く文字列は、例外なく `SecretRedactor` を通す**（`cli/api.rs`）。publisherId は `<publisher>`、client id / client secret / refresh token / アクセストークンは `<secret>` にし（長い値から先に 1 回の走査で置き換える）、続けて `logging::redact` で URL の `publishers/<id>` も伏せる。ログに書くのは action 名・HTTP ステータス・段階だけで、URL・ヘッダー・本文は書かない。

## 通信の失敗と終了コード

- 読み取り（GET）の失敗は確定した失敗で、終了コード 1。
- 書き込み（POST）は、要求を送った後に応答が無いまま通信が切れた・時間切れ・中断のとき、サーバーが処理した後かもしれない。再実行すると二重に反映されうるので **終了コード 6（結果不明・一部だけ反映）**にし、`api status` での確認を促す。送る前の中断だけは 130（ただし `upload-and-publish` で upload が確定した後は 6）。書き込みへの 5xx も、処理済みかもしれないので 6（`rollback --validate-only` は何も変えないので 1）。中断・時間切れの後も常駐する `mcp` では送信が続きうるので、時間を置いて `api status` で確かめる。自動リトライはしない。
- 読み取りの失敗と、書き込みの 4xx は確定した失敗で 1。トークンの取得の失敗も 1。
- 終了コード 2 の意味は「引数・設定の誤り」から「環境変数の不足・不正」まで広がった（どちらも通信の前）。

## upload の判定

HTTP が成功でも ZIP の処理が終わったとは限らない。`uploadState` が `SUCCEEDED`（互換で `SUCCESS`）で `itemError` が無いときだけ成功とする。`FAILED` / `NOT_FOUND` / `itemError` あり・4xx は失敗（1）。5xx は 6。処理中（`IN_PROGRESS` など）・`uploadState` が無い・知らない値・解釈できない応答は完了を確認できないので 6 とし、publish に進まず、再アップロードもさせない。status の `lastAsyncUploadState` は「24 時間以内で最新の非同期アップロード」でしかなく特定の ZIP を指せないので、要約するときにその注意を添える。

## upload-and-publish の手順

1. ZIP を検査する（実在・0 バイト超 2 GiB 以下・先頭が `PK\x03\x04`）。誤りは 2（実行直前の読み直しで失敗すれば 1）。
2. preflight（`--no-preflight` で省略）: `fetchStatus` を 1 回。アイテムが無い（404・`could not find handler`）と分かったらここで止める（1。何も送っていない）。ほかの HTTP の失敗は記録して続ける。
3. upload。成功と確認できたときだけ次へ進む。失敗は 1、処理中・完了不明、送った後の通信失敗は 6。
4. publish。ここから先の失敗は「ZIP は下書きにある」状態なので、失敗は 6 にし、再アップロードさせず `api publish` 単独の再実行を案内する（結果が不明なら先に `api status`）。
5. 最後の `fetchStatus` を 1 回だけ（待たない）。失敗しても publish は成功しているので終了コードは 0 のまま警告する。

## 書き込みの確認

書き込み系は `--yes`（MCP は `confirm: true`）が必須で、読み取り系は `--yes` を受け付けない。`rollback` だけ `--validate-only`（検証のみ）なら要らない。`rollback` は審査を通さずに約 1 分で全ユーザーへ公開され、審査待ち・段階的公開を捨てるので、先に検証から行う。

## 審査の取り消しの例外

掲載情報の書き込み（`push` / `write_gate.rs`）は審査待ちのアイテムへ書かず、審査の取り消しもしない（[重要な不変条件](invariants.md)）。唯一の例外が `api cancel-submission --yes`（MCP は `edictora_api_cancel_submission` の `confirm: true`）で、利用者が明示したときだけ API で審査待ちの申請を取り消す。

## 未確認

読み取りの action は実際の CWS API で確認済み。書き込みの action は未確認（偽サーバーのテストのみ）。[実画面での確認状況](verification-status.md)。
