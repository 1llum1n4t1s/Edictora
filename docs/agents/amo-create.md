# Firefox アドオンの新規作成（`edictora amo create`）

設計の全体は [AMO API](../design/amo-api.md)、共通の安全策と終了コードの一覧は [AMO の書き込みの安全策](amo-write-safety.md)。手順は公式の文書（[addons.html](https://mozilla.github.io/addons-server/topics/api/addons.html) の Create・Upload・Version の節）と addons-server の実装に合わせる。

## 引数と通信前の検査

- `--item` は GUID（波括弧付きの UUID か `name@domain`）がちょうど 1 件、`--package`・`--license`・`--yes` が必須。`--locale` は使えない。設定は `addon` がその GUID と一致するエントリを使い、設定ファイルは書き換えない。
- 通信の前に（終了コード 2）確かめる: GUID の形／`categories` が 1 つ以上、`name` を持つロケールと `summary` を持つロケールがある／パッケージが ZIP で 200,000,000 バイト以下／manifest の gecko id が `--item` と完全一致／AMO の既定ロケールになる見込みの言語に `name` と `summary` の両方がある（下記）／`--license` は `[A-Za-z0-9.+-]` の 1〜64 字／`--source` は `.zip`・`.tar.gz`・`.tgz`・`.tar.bz2` で 200 MB 以下。

### 既定ロケールの予想

作成は取り消せず、既定ロケールの `name`・`summary` が空だと手順 7 が止まる（6）ので、作成前に `amo/create.rs` で予想して確かめる。

- addons-server は manifest の `default_locale` を `find_language` で解決し（本番の言語表にあればそのまま、無ければ `en`→`en-US`・`es`→`es-ES`・`pt`→`pt-PT`・`sv`→`sv-SE`・`zh`→`zh-CN`・`ga`→`ga-IE` の読み替え、次に `_`→`-`）、本番の言語でない・manifest に無いときは `en-US` にする（このツールは `lang` を送らない）。`ga-IE` は本番の言語表に無いので `en-US` になる。
- 言語表は addons-server の `src/olympia/core/languages.py` の `PROD_LANGUAGES` の写し（2026-12-21、コミット `1761cf0e42e0`）。表がずれても誤って拒否しないように、予想した言語か、表記をそろえた manifest の言語のどちらかがそろっていれば通す。
- 作成の本文に `default_locale` は足さない。

## 手順

1. `GET addons/addon/<guid>/` で GUID が未使用であることを確かめる（404 なら続行、200 なら何も送らず 4、それ以外は 1）。
2. `POST addons/upload/`（multipart の `upload` と `channel=listed`）。ファイル名は固定（`addon.xpi` / `addon.zip`）。送信の期限は全体で 600 秒（ほかの書き込みは 60 秒）。
   - JWT の有効期間は、ファイルを送る要求（この手順と手順 6）だけ 300 秒で、ほかは 60 秒。AMO は本文を受け取り終えてから認証し（addons-server の `api/jwt_auth.py`）、`exp - iat` は 300 秒までなので、305 秒を超える送信は AMO の制約で失敗しうる（実 API では未確認）。
3. `GET addons/upload/<uuid>/` を 3 秒おきに、300 秒まで繰り返し、`processed` かつ `valid` で先へ進む（`valid` でなければ 1）。
4. `POST addons/addon/` に `{"name": {...}, "summary": {...}, "categories": [...], "version": {"upload": <uuid>, "license": <slug>}}`（`amo/patch.rs` の許可リストで最後に検査）。最初のバージョンを listed で送るので、作成＝審査待ち。
   - `name`・`summary` は設定の全ロケール。`default_locale` と `compatibility` は送らない。
   - `categories` は読み出し・更新と同じ v5 の平らな配列（addons-server の `addons/fields.py` の `CategoriesSerializerField.to_internal_value` は配列と `{"firefox": [...]}` の両方を受ける。2026-12-21 に原文で確認）。
5. 応答の `guid` が `--item` と一致することを確かめ、`guid`・`id`・`slug`・`status`・`version` を表示する。
6. `--source` があれば `PATCH addons/addon/<guid>/versions/v<version>/` に multipart の `source`（作成時の `version` には指定できない）。
7. `push` と同じ手順で `description`・URL・`support_email`・`tags`・プライバシーポリシー・スクリーンショット・アイコンを書き、読み直して照合する。

`PUT` は使わない（既存の GUID だと新しいバージョンが公開されうる）。既存のアドオンへのバージョン追加はしない。

## 失敗と終了コード

- 手順 1〜4 の失敗は 1（4xx を含む）。**例外として、手順 2 のアップロードは、送った後の切断・時間切れ・5xx でも 1**（使われないアップロードはアドオンにならず、実行し直しても安全）。
- 手順 4 の 5xx・切断・時間切れ・送信後の中断と、手順 5 以降のすべての失敗は 6（`push` の 1・4 も「一部だけ反映」として 6）。手順 4 を送る前の中断は 130。
- 6 のときは、まず `amo pull --item <guid>` で確かめる。アドオンがあれば `amo push --item <guid> --yes`（ソースは Developer Hub で添付）、無ければ `amo create` の再実行は安全。
