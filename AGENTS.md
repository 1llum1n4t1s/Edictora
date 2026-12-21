# AGENTS.md — Edictora 開発ガイド

Chrome Web Store（CWS）と Firefox アドオン（AMO = addons.mozilla.org）の掲載情報を、各拡張機能リポジトリの正本ファイルから一括で読み出し・比較・更新する Windows 向け CLI（`edictora.exe`）。CWS 側（説明・URL・画像・「プライバシー」タブ）は、API に掲載情報の読み書きが無いため、専用プロファイルの Chrome を CDP で操作してダッシュボードを書き換える。AMO 側は API v5 を直接呼ぶ（Chrome は使わない）。名前（Edictora）と Velopack の packId は変えない。実装は Rust と、ページ内 JS 用の Bun + TypeScript。GUI は無い。全体設計は [DESIGN.md](DESIGN.md) が正本。

## 守る前提（要約。詳細は各ファイル）

- 手順は `services.rs`、画面操作は trait 越し、要素の選択は Rust の純粋関数: [architecture](docs/agents/architecture.md)・構成は [source-layout](docs/agents/source-layout.md)
- Chrome は最小の起動引数・前面に出さない・プロファイルは削除しない・要素はラベルで探す。AI は `--show-browser` を使わない: [browser-automation](docs/agents/browser-automation.md)
- 書き込みは許可リスト以外を止める。審査送信は 1 件ずつ明示。誤りは Chrome 前に終了コード 2（`api` は環境変数の不足・不正も 2、結果不明は 6）: [write-safety](docs/agents/write-safety.md)
- `edictora create` はパッケージから CWS の下書きアイテムを作る。`--package` と `--yes` が必須で、下書きは削除できないため、同名・上限は 4、ファイルを渡した後に確定できないときは 6（再実行させない）。審査送信も掲載情報の編集もしない（MCP ツールは無い）: [write-safety](docs/agents/write-safety.md)・[dashboard-screens](docs/design/dashboard-screens.md)
- 掲載画像は画素ダイジェストで比較: [listing-images](docs/agents/listing-images.md)・画面操作は [image-slot-operations](docs/agents/image-slot-operations.md)
- 「プライバシー」タブは設定に書いた欄だけ扱う: [privacy-tab](docs/agents/privacy-tab.md)
- `items[].language`（`_locales` の無いアイテムの言語欄）と `items[].visibility`（「配布」タブの公開設定）も設定に書いたときだけ扱う。言語切替の combobox は操作しない: [category](docs/design/category.md)・[dashboard-screens](docs/design/dashboard-screens.md)
- `edictora api <action>` は Chrome・設定・プロファイルのロックを使わず CWS API v2 を直接呼ぶ。書き込みは `--yes` 必須、結果不明は終了コード 6、認証の `CWS_*` を読むのは `main` だけ、接続先の差し替え手段は作らない。審査の取り消しは `api cancel-submission --yes` の明示時だけの例外: [cws-api](docs/design/cws-api.md)・[write-safety](docs/agents/write-safety.md)
- `edictora amo pull|diff|push|create` は Chrome・プロファイルを使わず AMO API v5 で Firefox アドオンの掲載情報を扱う。`push`・`create` は `--item` 1 件と `--yes` が必須、許可リスト以外は終了コード 4、結果不明は 6、認証の `AMO_JWT_*` を読むのは `main` だけ、接続先の差し替え手段は作らない。書き込みは審査なしで即公開されうる。`create` は新しいアドオンを作って最初のバージョンを listed で送る（MCP ツールは無い）: [amo-api](docs/design/amo-api.md)・[write-safety](docs/agents/write-safety.md)
- `amo push`・`amo create` の安全策・終了コードを変える前に [amo-write-safety](docs/agents/amo-write-safety.md) を、`amo create` は [amo-create](docs/agents/amo-create.md) も読む。実 API で未確認の事項: [amo-api-unverified](docs/agents/amo-api-unverified.md)
- AMO の説明・プライバシーポリシーの平文変換（`amo/plain_body.rs`）を変える前に [amo-plain-body](docs/agents/amo-plain-body.md) を読む
- MCP は CLI の薄い皮。ツールは 18 個だけ（掲載情報 5・`edictora_amo_*` 3・`edictora_api_*` 10）: [mcp-server](docs/agents/mcp-server.md)
- 自動更新（Velopack）と実行中ロック: [auto-update](docs/agents/auto-update.md)・自動更新を変える前に確認状況 [auto-update-verification](docs/agents/auto-update-verification.md) を読む
- コメント・コミットは日本語、人向け文言は 9 言語、依存は最小限: [coding-conventions](docs/agents/coding-conventions.md)
- 設定・プロファイル・ログの保存先と MSIX リダイレクト: [storage-paths](docs/agents/storage-paths.md)
- fmt・clippy・test。テストで Chrome を起動しない: [build-and-test](docs/agents/build-and-test.md)
- 「プライバシー」タブ・カテゴリ・URL 欄の操作を変える前に実画面の確認結果を読む: [listing-fields-verification](docs/agents/listing-fields-verification.md)
- 未確認の画面状態と既知のリスク: [known-issues](docs/agents/known-issues.md)
- リリースは `/vava` とタグ push の CI: [release-process](docs/agents/release-process.md)（[docs/release.md](docs/release.md)）
