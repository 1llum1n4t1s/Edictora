//! Firefox アドオン（AMO、addons.mozilla.org の API v5）を呼ぶための認証・接続先・クライアント。
//! ブラウザ（Chrome・CDP）は使わない。手順は [`crate::amo::services`]、CLI は `cli/amo.rs`。
//!
//! - [`endpoints`] — 接続先（本番の固定値とテスト用 loopback だけ。外から差し替える手段は無い）
//! - [`auth`] — 環境変数（`AMO_JWT_ISSUER`・`AMO_JWT_SECRET`）の検査と JWT の作成
//! - [`jwt`] — HS256 の JWT（CNG の HMAC・自前の base64url・BCryptGenRandom）
//! - [`client`] — JWT 付きの GET・書き込み・画像の原本の取得（GET・書き込みの通信失敗の分類は `cws_api::send_api` を共有）

pub mod auth;
pub mod client;
pub mod endpoints;
pub mod jwt;

pub use auth::{AmoApiSetup, AmoCredentials, AmoEnv, AmoJwt};
pub use client::AmoClient;
pub use endpoints::AmoEndpoints;
