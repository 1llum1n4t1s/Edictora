# Firefox アドオンの掲載情報（`edictora amo`、AMO API v5）

Firefox アドオン（addons.mozilla.org = AMO）の掲載情報を、各リポジトリの正本ファイルから一括で読み出し・比較・更新する。Chrome Web Store 側（画面操作の `pull` / `diff` / `push`）とは別の経路で、Chrome も専用プロファイルもログインも使わない。AMO API v5 を WinHTTP（[構成](architecture.md)）で直接呼ぶ点は [CWS API](cws-api.md) と同じ。設定は `config.json` の `amoAddons[]`（既存の `items[]` とは独立）。

## 出典（AMO API v5）

- アドオン本体: <https://mozilla.github.io/addons-server/topics/api/addons.html>（`GET/PATCH addons/addon/<id>/`・プレビュー（スクリーンショット）の作成・更新・削除）
- 認証: <https://mozilla.github.io/addons-server/topics/api/auth.html>（JWT。`Authorization: JWT <token>`）
- 利用者のプライバシーポリシーと使用許諾: 同じ文書の `eula_policy/`

## 入口

- CLI: `edictora amo pull|diff|push [--item <addon>]... [--locale <code>]... [--config <file>]`。`push` は `--item` をちょうど 1 件と `--yes` が必須。`--item` は設定の `addon` と大文字小文字を区別せず照合する（省略すると設定の全アドオン。`push` では不可）。`--locale` が絞るのは `locales[]` だけ（カテゴリ・タグ・画像は対象のまま）。
- MCP: `edictora_amo_pull` / `edictora_amo_diff` / `edictora_amo_push`（`push` は `item` と `confirm: true` が必須）。CLI の引数を作って `CliApp::run` を呼ぶだけの薄い皮（[MCP サーバー](mcp-server.md)）。
- `config::load` の直後（プロファイルのロックの前）で分岐し、実行中ロックは共有だけを取る（`api` と同じ経路）。

## モジュール

| ファイル | 責務 |
|---|---|
| `amo_api/endpoints.rs` | 接続先（本番の固定値と 127.0.0.1 の 2 通りだけ）・画像の原本の接続先（`image_target`。固定ホストの https だけ） |
| `amo_api/auth.rs` / `jwt.rs` | 環境変数の検査と JWT の作成（要求ごとに新しい `jti`、有効期限は短く） |
| `amo_api/client.rs` | `AmoClient`（JWT 付きの GET / 書き込み、JWT なしの画像取得） |
| `amo/snapshot.rs` | `GET addons/addon/<id>/` と `eula_policy/` の応答の解釈 |
| `amo/expected.rs` | 設定から期待値（正本ファイルの読み出しを含む）を作る |
| `amo/compare.rs` | 欄・ロケールごとの比較と差分（画像は画素ダイジェスト） |
| `amo/gate.rs` | 書き込み可否の許可リスト（種類 `extension`・状態 `public`・`is_disabled` でない） |
| `amo/patch.rs` | PATCH 本文の組み立て（許可リスト以外のキーは作れない） |
| `amo/screenshots.rs` | スクリーンショットの作成・並べ替え・削除の計画（純粋関数） |
| `amo/services.rs` | pull / diff / push の手順 |

引数の解釈は `cli/amo_args.rs`（形式の誤りは通信の前に終了コード 2）、実行と出力の整形は `cli/amo.rs`。

## 認証と接続先

- 環境変数 `AMO_JWT_ISSUER`（API キー）と `AMO_JWT_SECRET`。**読むのは `main` だけ**（`AmoApiSetup::from_process_environment`）。不足・不正は通信の前に終了コード 2 で、エラー文に出すのは変数の名前だけ。
- **接続先を差し替える手段は意図的に無い**（JWT を任意のホストへ送らされうるため）。テストはライブラリ API で loopback を注入する。
- JWT は要求 1 回につき 1 つ作る。画像の原本の取得（`image_url`・`icons`）には付けない（秘密を別のホストへ送らない）。画像の取得先は https の `addons.mozilla.org` と `*.cdn.mozilla.net` だけで（検査した小文字のホストへそのまま繋ぐ。別のホストへ付け替えない）、リダイレクトは無効。
- 標準出力・標準エラー・ログに出す文字列は、秘密の伏せ字（`SecretRedactor`）に加えて、JWT の形（`eyJ….….…`）も `<secret>` にする。

## できること・できないこと

できる: `name`・`summary`・`description`・`homepage`・`support_url`・`support_email`（ロケールごと）、`categories`・`tags`、`eula_policy/` の `privacy_policy`、スクリーンショット（画像・順序・キャプション）、アイコン。

できない（設計上どこからも書かない）: `is_disabled`・`slug`・`default_locale`・`requires_payment`・`is_experimental`・`contributions_url`・`developer_comments`、バージョンのアップロード・審査への送信・公開状態の変更。書き込みの欄は `amo/patch.rs` の許可リストだけで、最終の関門が許可リスト以外のキーを拒否する。値が空・null の欄は決して送らない（欄の削除になるため）。

## 書き込みの安全策

- **AMO の掲載情報の書き込みは、審査を通さずに即座に公開されうる。** 画面の下書き保存に当たるものは無い。
- `push` は `--item` がちょうど 1 件と `--yes` が必須（0 件・2 件以上・`--yes` なしは通信の前に終了コード 2）。必ず先に読んで比較し、差分のあるものだけを書く。
- 書き込みを許すのは、種類が `extension`・状態が `public`・`is_disabled` でないときだけ（`amo/gate.rs`）。それ以外は何も書かずに終了コード 4。比較できない欄（下記のアイコン以外）がある場合も 4。
- 値が空（空白だけを含む）の欄は設定の読込で終了コード 2（通信の前）。既定ロケール（`default_locale`）は API を読まないと分からないので、読んだ後の書き込みの前に確かめ、その `name`・`summary` が空になるなら何も書かずに終了コード 4。
- 設定ファイルは `items[]`（Chrome Web Store）と `amoAddons[]` を 1 回の読込でまとめて検証する。**どちらかの節に誤りがあると、もう一方のコマンド（`pull` / `diff` / `push` と `amo ...`）も終了コード 2 で止まる**（挙動の仕様。節ごとに読み分けない）。`amo` は `items[]` が空でも使える。
- 送るロケールのキーは、AMO の応答にあるキーのうち大文字小文字を無視して一致するものに合わせる（応答に無いロケールは設定の書き方のまま。キャプションも同じ）。
- 手順の順序: (1) PATCH 本文（`name` ほか。1 回） (2) `eula_policy/`（プライバシーポリシー） (3) スクリーンショット（作成 → 位置・キャプションの PATCH → 不要なものの DELETE。作成に失敗したら既存を消さない。一致する既存のプレビューは再利用して作り直さない） (4) アイコン（`PATCH addons/addon/<id>/` の multipart の `icon`）。差分の無い段は飛ばす。書き込みが 20 回を超えそうなときは標準エラーへ警告する。
- 書き込みの後、読み直して一致を確かめる。一致しない・読み直しに失敗したら終了コード 6。
- 自動リトライはしない。スクリーンショットの作成（POST multipart）は特に再送しない。

## 終了コード

| コード | 意味 |
|---|---|
| 0 | 成功（`diff` は差分なし） |
| 1 | 確定した失敗（4xx・429・読み取りの失敗・`diff` で比較できない欄がある） |
| 2 | 引数・設定・環境変数の誤り（通信の前） |
| 3 | `diff` で差分あり |
| 4 | 書き込みの拒否（許可リスト・比較不能・既定ロケールの空欄） |
| 6 | 結果不明・一部だけ反映された可能性（書き込みを送った後の切断・時間切れ・5xx、2 回目以降の書き込みの失敗、読み直しの失敗・不一致） |
| 130 | 中断 |

最初の書き込みへの 4xx・429 は確定した失敗（1）。2 回目以降の書き込みは、前の書き込みが反映済みなので 4xx でも 6。6 のあとは書き込みを続けず、`edictora amo diff` で現在の状態を確かめてもらう。429 は再試行しない（書き込みは 1 分あたり 20 回程度という制限があるが、公式の文書にはない）。

## pull

CWS の `pull` と同じく**表示だけ**で、ファイルへは書き出さない。現在値（ロケールごとの欄・カテゴリ・タグ・スクリーンショットの寸法・アイコンの有無）を標準出力へ出す。

## アイコン

AMO は `icon_url` と `icons`（幅ごとの URL）を返す。正本の幅と等しい幅の URL を取りに行き、画素ダイジェストで比較する。配信されている寸法が正本と違うとき（縮小された画像が返ったとき）は比較できないので、`diff` は「比較できない」と出し、`push` はアイコンだけを書かない（ほかの段は続ける）。アイコンの更新後は AMO 側で非同期に縮小されることがあり、読み直しがすぐには一致しない場合は 6 になる。

## 未確認（実際の AMO API では確かめていない）

テストは 127.0.0.1 の偽サーバーのみ。[既知の制約](../agents/known-issues.md)にも記録している。

- プレビューの `DELETE` が実 API で通るか
- 画像の取得先のホスト規則（`addons.mozilla.org` と `*.cdn.mozilla.net`）と、URL の `?modified=` クエリの扱い
- プレビュー作成の位置の欄名（公式の文書は `postion` と誤記している）
- AMO がプレビュー・アイコンを再エンコードするか（再エンコードされると画素ダイジェストが一致せず、書いた直後の読み直しが 6 になる）
- `icons["128"]` が正本と画素まで一致するか
- 書き込みの上限（1 分あたり 20 回／利用者）の正確な値
- 掲載情報の変更が審査を通さず公開される範囲（拡張機能・状態 `public` 以外は書かないので、実害は公開済みの拡張機能の掲載情報に限る）

初めての実行は利用者の確認のうえで、1 件ずつ `amo diff` で確かめてから行う。
