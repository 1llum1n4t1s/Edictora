# アーキテクチャ

実装は **Rust**（本体・CDP・Chrome 起動・設定・比較・CLI）と、ページ内で評価する JavaScript だけを書く **Bun + TypeScript** の 2 本立て。画面（GUI）は持たない（C# + Avalonia 版は廃止。履歴の `b1adbc4` から参照できる）。全体設計は [DESIGN.md](../../DESIGN.md) が正本。

リポジトリとモジュールの構成は [source-layout.md](source-layout.md) を参照。

**Chrome を使わない経路が 1 つある**: `edictora api`（CWS API v2 の直接呼び出し。`cws_api/`）。`config.json`・プロファイルのロックを使わず、環境変数 `CWS_*` を `main` だけが読んで値で渡す。設計は [Chrome Web Store API](../design/cws-api.md)。

**もう 1 つ Chrome を使わない経路が `edictora amo pull|diff|push|create`**（Firefox アドオン = AMO API v5 の掲載情報。`amo_api/`・`amo/`）。`config::load` の後でプロファイルのロックの前に分岐し、実行中ロックは共有だけを取る。環境変数 `AMO_JWT_ISSUER` / `AMO_JWT_SECRET` を `main` だけが読んで値で渡す。手順は `amo/services.rs`（新規作成は `amo/create.rs`）、通信は `amo_api/client.rs` 越しで、比較・本文の組み立て・スクリーンショットの計画は純粋関数。設計は [Firefox アドオン API](../design/amo-api.md)。

## 手順と画面操作の分離

- **手順は `services.rs` に置き、CLI は呼ぶだけにする。** 画面操作は trait（`ListingPage`・`ImagePage`・`PrivacyPage`・`DistributionPage`・`CreatePage`）越しに行い、手順はテスト用の偽ページでブラウザなしに検証する。
- **ページ内の JS は候補要素の情報を集めて返すだけ。** どれを選ぶかは Rust の純粋関数（`dashboard/selectors/`）で判断し、テストで固める。dist は直接編集せず `bun run build` で作り、`bun run check` で最新か確かめる。exe と `cargo build` に Bun を要らせない（`include_str!` で埋め込む）。
