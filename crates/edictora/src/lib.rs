//! Edictora: Chrome Web Store と Firefox アドオン（AMO）の掲載情報を、各拡張機能リポジトリにある正本ファイルから
//! 一括で読み出し・比較・更新する Windows 向けツール（Rust 版のライブラリ部）。
//!
//! C# 版（2026-11-13 に廃止。ソースは Git 履歴のコミット `b1adbc4` で参照できる）からの移植。構成:
//! - [`config`] — 設定ファイルの読込と検証・正本の区間切り出し
//! - [`listing`] — 欄の定義・正本と現在値の比較・行差分
//! - [`images`] — 掲載画像（ストア アイコン・スクリーンショット・小タイル・マーキー）の正本の検証・ハッシュ比較
//! - [`cdp`] — Chrome DevTools Protocol クライアント（localhost の WebSocket のみ）
//! - [`chrome`] — Chrome の検出と起動（プロファイルは削除しない）
//! - [`dashboard`] — ダッシュボード操作（要素の特定・書き込み可否・1 操作ずつの実装）
//! - [`redirect`] — MSIX パッケージ内から起動されたときの保存先リダイレクト（アプリ専用領域）の検出と案内
//! - [`net`] — WinHTTP を FFI で直接使う HTTP クライアント（自動更新と、掲載画像の原本の取得が使う）
//! - `cng` — Windows の CNG（ハッシュ・HMAC・乱数）の FFI（クレート内だけ。`update::hash` と `amo_api::jwt` が共有する）
//! - [`update`] — Velopack でインストールされたときの更新の確認・ダウンロード・適用の起動（`edictora update` と `edictora-updater.exe`）
//! - [`install`] — Velopack のフック（`--veloapp-*`）、ログオン時の自動更新・PATH の登録と、MCP サーバーの Claude Code・Codex への登録・解除（Toolport 経由の提供の判定を含む）
//! - [`package`] — 拡張機能のパッケージ（ZIP・XPI）の manifest と名前の読み取り（新規作成の前の検査。CWS と AMO で共有）
//! - [`privacy`] —ダッシュボードの「プライバシー」タブ（単一用途・権限の正当性・データ使用）のモデル・正本の組み立て・比較
//! - [`amo_api`] — Firefox アドオン（AMO API v5）の認証（JWT）・接続先・通信（`AmoClient`）。ブラウザは使わない
//! - [`amo`] — Firefox アドオンの掲載情報の正規化・比較・書き込み本文の組み立て・書き込み可否・スクリーンショットの計画と、pull / diff / push の手順（`edictora amo`）
//! - [`cws_api`] — Chrome Web Store API（v2。`edictora api`）の認証・要求・結果の判定・伏せ字。ブラウザは使わない
//! - [`services`] — pull / diff / push / submit の手順と中止判断
//! - [`cli`] — 引数・出力・終了コード
//! - [`mcp`] — MCP サーバー（`edictora mcp`）。AI エージェント向けに CLI と同じ処理を標準入出力で公開する
//!
//! ページ内で評価する JavaScript は page-scripts/（Bun + TypeScript）で生成し、生成物を埋め込む。

pub mod amo;
pub mod amo_api;
pub mod app_paths;
pub mod cancel;
pub mod cdp;
pub mod chrome;
pub mod cli;
pub(crate) mod cng;
pub mod config;
pub mod cws_api;
pub mod dashboard;
pub mod error;
pub mod i18n;
pub mod images;
pub mod install;
pub mod listing;
pub mod logging;
pub mod mcp;
pub mod net;
pub mod package;
pub mod privacy;
pub mod redirect;
pub mod services;
pub mod update;
pub mod util;

pub use error::{Error, Result};
