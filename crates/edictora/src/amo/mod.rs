//! Firefox アドオン（AMO）の掲載情報の読み出し・比較・書き換え。
//! [`services`] と [`create`] 以外は純粋関数（通信はしない。ファイルを読むのは [`expected::build_expected`] と
//! 画像・テキストの正本だけ）。
//!
//! - [`snapshot`] — API の応答（`GET addons/addon/<id>/`・`eula_policy/`）の正規化。形が想定外なら比較不能で止める
//! - [`expected`] — 設定（`config::amo`）から期待値（正本ファイルの中身と画像のダイジェスト）を作る
//! - [`compare`] — 期待値と読み出しのロケール・欄ごとの差分（画像は寸法と画素ダイジェスト）
//! - [`plain_body`] — `description`・`privacy_policy` の平文と AMO の表現（Markdown・自動リンク）の変換
//! - [`patch`] — PATCH 本文（許可リストの欄だけ。null は送らない）
//! - [`screenshots`] — スクリーンショットの書き込み計画（再利用・作成・削除）
//! - [`gate`] — 書き込みを許す状態の許可リスト（種類・無効・審査の状態）
//! - [`services`] — pull・diff・push の手順と中止判断（通信は [`crate::amo_api`]）
//! - [`create`] — 新規作成（`amo create`）の送る前の検査と手順

pub mod compare;
pub mod create;
pub mod expected;
pub mod gate;
pub mod patch;
pub mod plain_body;
pub mod screenshots;
pub mod services;
pub mod snapshot;
