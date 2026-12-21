# Firefox アドオンの掲載情報（`edictora amo`、AMO API v5）

Firefox アドオン（addons.mozilla.org = AMO）の掲載情報を、各リポジトリの正本ファイルから一括で読み出し・比較・更新する。Chrome Web Store 側（画面操作の `pull` / `diff` / `push`）とは別の経路で、Chrome も専用プロファイルもログインも使わない。AMO API v5 を WinHTTP（[構成](architecture.md)）で直接呼ぶ点は [CWS API](cws-api.md) と同じ。設定は `config.json` の `amoAddons[]`（既存の `items[]` とは独立）。

## 出典（AMO API v5）

- アドオン本体: <https://mozilla.github.io/addons-server/topics/api/addons.html>（`GET/PATCH addons/addon/<id>/`・プレビュー（スクリーンショット）の作成・更新・削除）
- 認証: <https://mozilla.github.io/addons-server/topics/api/auth.html>（JWT。`Authorization: JWT <token>`）
- 利用者のプライバシーポリシーと使用許諾: 同じ文書の `eula_policy/`

## 入口

- CLI: `edictora amo pull|diff|push [--item <addon>]... [--locale <code>]... [--config <file>]`。`push` は `--item` をちょうど 1 件と `--yes` が必須。`--item` は設定の `addon` と大文字小文字を区別せず照合する（省略すると設定の全アドオン。`push` では不可）。`--locale` が絞るのは `locales[]` だけ（カテゴリ・タグ・画像は対象のまま）。
- CLI（新規作成）: `edictora amo create --item <guid> --package <file> --license <slug> [--source <archive>] --yes [--config <file>]`。`--locale` は使えない（[新規作成](#新規作成amo-create)）。
- MCP: `edictora_amo_pull` / `edictora_amo_diff` / `edictora_amo_push`（`push` は `item` と `confirm: true` が必須）。CLI の引数を作って `CliApp::run` を呼ぶだけの薄い皮（[MCP サーバー](mcp-server.md)）。`create` の MCP ツールは無い。
- `config::load` の直後（プロファイルのロックの前）で分岐し、実行中ロックは共有だけを取る（`api` と同じ経路）。

## モジュール

| ファイル | 責務 |
|---|---|
| `amo_api/endpoints.rs` | 接続先（本番の固定値と 127.0.0.1 の 2 通りだけ）・画像の原本の接続先（`image_target`。固定ホストの https だけ） |
| `amo_api/auth.rs` / `jwt.rs` | 環境変数の検査と JWT の作成（要求ごとに新しい `jti`、有効期限は短く） |
| `amo_api/client.rs` | `AmoClient`（JWT 付きの GET / 書き込み、JWT なしの画像取得）。GET・書き込みの通信失敗の分類は `cws_api::send_api` を使う |
| `amo/snapshot.rs` | `GET addons/addon/<id>/` と `eula_policy/` の応答の解釈 |
| `amo/expected.rs` | 設定から期待値（正本ファイルの読み出しを含む）を作る |
| `amo/compare.rs` | 欄・ロケールごとの比較と差分（画像は画素ダイジェスト） |
| `amo/plain_body.rs` | `description`・`privacy_policy` の平文と AMO の表現の変換 |
| `amo/gate.rs` | 書き込み可否の許可リスト（種類 `extension`・状態 `public`・`nominated`・`incomplete`・`is_disabled` でない） |
| `amo/patch.rs` | PATCH・作成の本文の組み立て（許可リスト以外のキーは作れない） |
| `amo/screenshots.rs` | スクリーンショットの作成・並べ替え・削除の計画（純粋関数） |
| `amo/services.rs` | pull / diff / push の手順 |
| `amo/create.rs` | `create` の通信前の検査と、アップロードから作成・ソース添付までの手順 |
| `package/zip.rs` / `manifest.rs` | パッケージから manifest.json・`_locales` を読む |

引数の解釈は `cli/amo_args.rs`（形式の誤りは通信の前に終了コード 2）、実行と出力の整形は `cli/amo.rs`。

## 認証と接続先

- 環境変数 `AMO_JWT_ISSUER`（API キー）と `AMO_JWT_SECRET`。**読むのは `main` だけ**（`AmoApiSetup::from_process_environment`）。不足・不正は通信の前に終了コード 2 で、エラー文に出すのは変数の名前だけ。
- **接続先を差し替える手段は意図的に無い**（JWT を任意のホストへ送らされうるため）。テストはライブラリ API で loopback を注入する。
- JWT は要求 1 回につき 1 つ作る。画像の原本の取得（`image_url`・`icons`）には付けない（秘密を別のホストへ送らない）。画像の取得先は https の `addons.mozilla.org` と `*.cdn.mozilla.net` だけで（検査した小文字のホストへそのまま繋ぐ。別のホストへ付け替えない）、リダイレクトは無効。
- 標準出力・標準エラー・ログに出す文字列は、秘密の伏せ字（`SecretRedactor`）に加えて、JWT の形（`eyJ….….…`）も `<secret>` にする。

## できること・できないこと

できる: `name`・`summary`・`description`・`homepage`・`support_url`・`support_email`（ロケールごと）、`categories`・`tags`、`eula_policy/` の `privacy_policy`、スクリーンショット（画像・順序・キャプション）、アイコン。

できない（設計上どこからも書かない）: `is_disabled`・`slug`・`default_locale`・`requires_payment`・`is_experimental`・`contributions_url`・`developer_comments`。`amo create` の新規作成のときだけ最初のバージョンを listed で送る（作成＝審査待ち）。既存アドオンへのバージョン追加と公開状態の変更はしない。書き込みの欄は `amo/patch.rs` の許可リストだけで、最終の関門が許可リスト以外のキーを拒否する。値が空・null の欄は決して送らない（欄の削除になるため）。

## 新規作成（`amo create`）

公式の文書（[addons.html](https://mozilla.github.io/addons-server/topics/api/addons.html) の Create・Upload・Version の節）と addons-server の実装に合わせる。

1. `GET addons/addon/<guid>/` で GUID が未使用（404）であることを確かめる。
2. `POST addons/upload/`（multipart の `upload` と `channel=listed`）。ファイル名は固定（`addon.xpi` / `addon.zip`）。
3. `GET addons/upload/<uuid>/` を 3 秒おきに、300 秒まで繰り返し、`processed` かつ `valid` で先へ進む。
4. `POST addons/addon/` に `{"name": {...}, "summary": {...}, "categories": [...], "version": {"upload": <uuid>, "license": <slug>}}`。`categories` は読み出し・更新と同じ v5 の平らな配列（addons-server の `addons/fields.py` の `CategoriesSerializerField.to_internal_value` は配列と `{"firefox": [...]}` の両方を受ける。2026-12-21 に原文で確認）。`name`・`summary` は設定の全ロケール。`default_locale` と `compatibility` は送らない。
5. 応答の `guid` が `--item` と一致することを確かめ、`guid`・`id`・`slug`・`status`・`version` を表示する。
6. `--source` があれば `PATCH addons/addon/<guid>/versions/v<version>/` に multipart の `source`（`source` は作成時の `version` には指定できない）。
7. `push` と同じ手順で `description`・URL・`support_email`・`tags`・プライバシーポリシー・スクリーンショット・アイコンを書き、読み直して照合する。

アップロードの送信は全体の期限を 600 秒にする（ほかの書き込みは 60 秒）。終了コードは [AMO の書き込みの安全策](../agents/amo-write-safety.md)。

## 正本の指定

`description`・`privacyPolicy` は `{ "file", "sectionStart", "sectionEnd" }`（`items[]` の説明と同じ取り出し方）。`name`・`summary` は文字列か同じ形で書ける。ファイルから取り出した値にも、空の拒否と文字数の上限（`name` 50・`summary` 250）が同じように効き、通信の前に終了コード 2 になる（検査は中身を読む `amo/expected.rs`）。

## `description`・`privacy_policy` の Markdown

AMO はこの 2 欄を Markdown として解釈し、読み出しで URL を中継リンクにするため、送信時はエスケープし、比較時は平文へ戻す（戻せないものは差分）。`pull` の表示は返ったまま。詳細と移植元は [平文変換](../agents/amo-plain-body.md)。

## 書き込みの安全策と終了コード

書き込みは審査なしで即公開されうるため、`--item` 1 件と `--yes` を必須とし、許可リスト外は終了コード 4、書いた後に読み直して不一致・結果不明なら 6。手順の順序と終了コードの一覧は [AMO の書き込みの安全策](../agents/amo-write-safety.md)。

## pull

CWS の `pull` と同じく**表示だけ**で、ファイルへは書き出さない。現在値（ロケールごとの欄・カテゴリ・タグ・スクリーンショットの寸法・アイコンの有無）を標準出力へ出す。

## アイコン

AMO は `icon_url` と `icons`（幅ごとの URL）を返す。正本の幅と等しい幅の URL を取りに行き、画素ダイジェストで比較する。配信されている寸法が正本と違うとき（縮小された画像が返ったとき）は比較できないので、`diff` は「比較できない」と出し、`push` はアイコンだけを書かない（ほかの段は続ける）。アイコンの更新後は AMO 側で非同期に縮小されることがあり、読み直しがすぐには一致しない場合は 6 になる。

## 未確認（実際の AMO API では確かめていない）

テストは 127.0.0.1 の偽サーバーのみ。[既知の制約](../agents/known-issues.md)にも記録している。

- `description`・`privacy_policy` をエスケープして書いた後の読み直しが、実 API でも一致するか（読み出しの形は `diff` の実データで確かめたが、このツールからの書き込みは未実施）
- プレビューの `DELETE` が実 API で通るか
- 画像の取得先のホスト規則（`addons.mozilla.org` と `*.cdn.mozilla.net`）と、URL の `?modified=` クエリの扱い
- プレビュー作成の位置の欄名（公式の文書は `postion` と誤記している）
- AMO がプレビュー・アイコンを再エンコードするか（再エンコードされると画素ダイジェストが一致せず、書いた直後の読み直しが 6 になる）
- `icons["128"]` が正本と画素まで一致するか
- 書き込みの上限（1 分あたり 20 回／利用者）の正確な値
- 掲載情報の変更が審査を通さず公開される範囲（書くのは有効な拡張機能で状態が `public`・`nominated`・`incomplete` のものだけなので、公開中への実害は公開済みの拡張機能の掲載情報に限る）
- `create` は実 API で一度も実行していない。特に次の点:
  - 作成直後の `status`（`nominated` を想定。`push` の許可状態に入っていないと手順 7 が 6 になる）
  - `compatibility` を省略したときの扱い
  - `categories` の平らな配列が実 API で通るか（サーバーのソースでは受ける）
  - 4xx の応答本文の形
  - 検証にかかる時間（上限 300 秒で足りるか）
  - `source` の大きさの上限（200 MB としている）
  - 削除済みの GUID を作り直せるか
  - JWT の有効期限（60 秒）より長くかかるアップロードが通るか
  - 作成されるアドオンの既定ロケール。設定にそのロケールの `name`・`summary` が無いと、手順 7 が 6 になる

初めての実行は利用者の確認のうえで、1 件ずつ `amo diff` で確かめてから行う。
