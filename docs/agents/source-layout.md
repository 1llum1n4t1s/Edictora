# ソースの配置

[アーキテクチャ](architecture.md)の補足。リポジトリとモジュールの構成。

```
Cargo.toml / rust-toolchain.toml … ワークスペース（edition 2024・Rust は `rust-toolchain.toml` の channel・resolver 3）。版は [workspace.package] の version
crates/edictora/
├─ build.rs           … icon/app.ico を exe に埋め込む（`.res` を組み立ててリンクする。追加の crate なし）
├─ src/
│  ├─ main.rs / lib.rs
│  ├─ cdp/            … client.rs（CDP JSON-RPC・flatten sessionId・入出力スレッド）/ page.rs（評価・マウス・キー・遷移）
│  ├─ chrome/         … locator.rs（chrome.exe 検出）/ launcher.rs（専用プロファイルで起動 or 既存へ接続、Browser.close で終了）
│  ├─ config/         … mod.rs（config.json の読込・検証）/ section.rs（正本の区間切り出し）/ images.rs / privacy.rs（各設定の読込）/ amo.rs（`amoAddons[]` の読込）
│  ├─ images/         … mod.rs（モデル・正本の検証・画素ダイジェストの比較）/ png.rs（PNG デコード。zlib 展開は自前）/ fetch.rs（原本の取得。trait `ImageFetcher`）
│  ├─ privacy/        … 「プライバシー」タブのモデル・本文の検証・比較（権限の一覧の照合を含む）。画面操作は持たない
│  ├─ listing/        … 欄・正本と現在値のモデル・完全一致の比較 / text_diff.rs（行差分）/ category.rs（カテゴリのキーと data-value の対応表・比較）/ language.rs（言語欄の値）/ visibility.rs（公開設定の値）
│  ├─ dashboard/      … urls.rs / text.rs（画面の文言）/ page_scripts.rs（埋め込み JS の呼び出し）/ selectors/（要素の選択。mod.rs・images.rs・category.rs・privacy.rs・language.rs・distribution.rs・create.rs）
│  │                    write_gate.rs（書き込み可否）/ item_page.rs（1 操作ずつの実装）/ browser.rs（接続とログイン確認）/ create_page.rs（一覧と新規作成。`CreatePage` の実装）
│  │                    mod.rs の trait `EditorPage`（共通）/ `ListingPage`（テキストと審査送信）/ `ImagePage`（画像。審査送信なし）/ `PrivacyPage`（プライバシー。審査送信なし）/ `DistributionPage`（配布。審査送信なし）/ `CreatePage`（新規作成。審査送信も掲載情報の編集もなし）が手順と画面操作の境目
│  ├─ net/winhttp.rs  … WinHTTP の FFI（GET・DELETE と、メモリ上の本文を 1 回で送る POST・PATCH、multipart/form-data の組み立て。応答はメモリかファイルへ受ける）。自動更新・画像の原本の取得・CWS API・AMO API が使う
│  ├─ cws_api/        … Chrome Web Store API v2（`edictora api`。Chrome は使わない）: endpoints.rs（接続先）/ auth.rs（環境変数とトークン）/ query.rs / outcome.rs（upload の判定・status の要約）/ redact.rs（伏せ字）/ actions.rs（action ごとの手順）/ mod.rs（`CwsClient`・`CwsApiSetup`）
│  ├─ amo_api/        … AMO API v5（`edictora amo`。Chrome は使わない）: endpoints.rs（接続先・画像の取得先）/ auth.rs（環境変数）/ jwt.rs / client.rs（`AmoClient`）/ mod.rs（再エクスポート。`AmoApiSetup` の定義は auth.rs）
│  ├─ amo/            … Firefox アドオンの掲載情報の手順: snapshot.rs（API 応答の解釈）/ expected.rs（設定から期待値）/ compare.rs / plain_body.rs（Markdown の欄の平文との変換）/ gate.rs（書き込み可否）/ patch.rs（PATCH・作成の本文）/ screenshots.rs（作成・削除の計画）/ services.rs（pull・diff・push）/ create.rs（新規作成 `amo create`）
│  ├─ package/        … パッケージ（ZIP・XPI）の読み取り: zip.rs（1 エントリの取り出し。無圧縮と DEFLATE だけ）/ manifest.rs（manifest.json・gecko id・`__MSG_` の名前の解決）
│  ├─ update/         … 自動更新: locate.rs / manifest.rs（sq.version）/ feed.rs / version.rs（SemVer）/ source.rs（配信元）
│  │                    download.rs（ダウンロードと検証）/ hash.rs（SHA-1・SHA-256）/ lock.rs / apply.rs（Update.exe の起動）
│  ├─ install/        … Velopack のフック（hooks.rs）と HKCU の Run・PATH（registry.rs）/ Claude Code・Codex への MCP 自動登録・解除（connect.rs・toolport.rs）
│  ├─ updater_main.rs … 更新用 exe（edictora-updater.exe、windows_subsystem = "windows"）の入口
│  ├─ services.rs     … pull・diff・push・submit・create の手順と中止判断
│  ├─ cli/            … args.rs（引数解析）/ mod.rs（実行と終了コード）/ diff_formatter.rs / relogin.rs / create.rs（`create` の事前検査・実行と出力）/ api_args.rs（`api` の引数解析）/ api.rs（`api` の実行と出力）/ amo_args.rs・amo.rs（`amo` の引数解析・実行と出力）
│  ├─ mcp/mod.rs      … MCP サーバー（`edictora mcp`、18 ツール）。ツールの中身は CliApp::run を呼ぶだけ
│  ├─ i18n.rs         … 利用者向け出力の表示言語（9 言語）と辞書の引き方（`tr!` / `trs!`、辞書は `locales/<タグ>.json`）
│  ├─ logging.rs      … %LOCALAPPDATA%\Edictora.Data\logs。publisherId を伏せる
│  ├─ redirect.rs     … MSIX 内からの起動時の保存先リダイレクトの検出・警告・専用領域の候補探し
│  ├─ cng.rs          … Windows の CNG（bcrypt.dll）の FFI（ハッシュ・HMAC・乱数。クレート内だけ。update/hash.rs と amo_api/jwt.rs が使う）
│  ├─ app_paths.rs / error.rs / cancel.rs（Ctrl+C）/ util.rs
└─ tests/             … 結合テスト（ブラウザ不要。CDP は 127.0.0.1 の偽サーバー）とフィクスチャ
page-scripts/         … ページ内で評価する TypeScript（src/edictora.ts）→ Bun で dist/edictora.js を生成してコミット
scripts/              … リリース用 PowerShell（release-local.ps1 / Sigilune.Common.ps1 / ReleasePolicy.Common.ps1（旧版清掃の対象選定と版の新旧の判定。副作用なし） / R2 配信）
tests/R2Transfer/     … R2 転送スクリプトの検証（CI の ci.yml が Run.ps1 を実行）
tests/ReleasePolicy/  … リリース判定の検証（同上。ネットワーク不要）
.github/workflows/    … ci.yml（検査・テスト）/ codeql.yml / dependabot-auto-merge.yml（Dependabot PR の自動マージ）/ release.yml（署名付きリリース）
```
