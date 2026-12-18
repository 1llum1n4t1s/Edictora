//! Chrome Web Store API（v2）クライアント（`edictora api <action>`）。ブラウザ（Chrome・CDP）は使わない。
//!
//! 移植元は、運用を終える KG.cws-mcp（TypeScript の MCP サーバー）。status・upload・publish・
//! upload-and-publish・cancel-submission・deploy-percentage・rollback・reviews・rating-summary・metrics を移した
//! （掲載情報の読み書き `get` / `update-metadata`・resource・prompts は移さない。掲載情報は `pull` / `push` が受け持つ）。
//!
//! 構成:
//! - [`endpoints`] — 接続先（本番の固定値とテスト用 loopback だけ。外から差し替える手段は無い）
//! - [`auth`] — 環境変数（`CWS_*`）の検査とアクセストークンの取得
//! - [`query`] — クエリ・本文の組み立て
//! - [`outcome`] — upload の成否判定・status の要約・エラーの助言
//! - [`redact`] — 秘密値の伏せ字（出力・ログは必ずここを通す）
//! - [`actions`] — action ごとの手順
//! - このファイル — [`CwsClient`]（トークン付きの GET / POST）と、通信の失敗を分類して送る [`send_api`]
//!   （CWS・トークン取得・AMO が共有する）
//!
//! 通信の失敗の扱い（終了コードに直結する。分類は [`send_api`] の 1 か所）:
//! - **読み取り（GET）** の失敗は確定した失敗（`Error::Api`、終了コード 1）。
//! - **書き込み（POST）** は、要求を送った後に応答が無いまま通信が切れた・時間切れ・中断のとき、サーバーが処理した後かも
//!   しれない。再実行すると二重に反映されうるので `Error::OutcomeUnknown`（終了コード 6）にする。
//!   送る前の中断だけは `Error::Cancelled`（130）。
//! - 自動リトライと、upload 後のポーリングはしない。

pub mod actions;
pub mod auth;
pub mod endpoints;
pub mod outcome;
pub mod query;
pub mod redact;

use std::time::Duration;

use crate::cancel::CancelToken;
use crate::error::{Error, Result};
use crate::net::winhttp::{self, HttpError, HttpMethod, HttpRequest, ResponseSink};
use crate::{tr, trs};

pub use auth::{CwsCredentials, CwsEnv};
pub use endpoints::CwsEndpoints;

/// API の応答の本文の上限（AMO も使う）
pub(crate) const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
/// API 呼び出しの操作ごとのタイムアウトと全体の期限
const API_TIMEOUT: Duration = Duration::from_secs(60);
/// ZIP のアップロードの操作ごとのタイムアウト
const UPLOAD_OP_TIMEOUT: Duration = Duration::from_secs(60);
/// ZIP のアップロードの全体の期限
const UPLOAD_TOTAL_TIMEOUT: Duration = Duration::from_secs(600);

/// `edictora api` の実行に必要な、接続先と環境変数の値。`main` が作って CLI・MCP へ渡す
/// （環境変数を読むのは `main` だけ。テストは loopback の接続先と偽の値を注入する）
#[derive(Debug, Clone)]
pub struct CwsApiSetup {
    pub endpoints: CwsEndpoints,
    pub env: CwsEnv,
}

impl CwsApiSetup {
    /// 本番の接続先と、プロセスの環境変数（`main` だけが呼ぶ）
    pub fn from_process_environment() -> CwsApiSetup {
        CwsApiSetup {
            endpoints: CwsEndpoints::production(),
            env: CwsEnv::from_env(),
        }
    }
}

/// API の応答（ステータスと本文）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiResponse {
    pub status: u16,
    pub body: String,
}

impl ApiResponse {
    /// 2xx か
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// アクセストークン付きの API クライアント（アクション 1 回につき 1 つ。トークンは作るときに 1 回だけ取得する）
pub struct CwsClient<'a> {
    endpoints: &'a CwsEndpoints,
    publisher_id: String,
    token: auth::AccessToken,
    cancel: &'a CancelToken,
}

impl<'a> CwsClient<'a> {
    /// トークンを取得してクライアントを作る
    pub fn connect(
        endpoints: &'a CwsEndpoints,
        credentials: &CwsCredentials,
        cancel: &'a CancelToken,
    ) -> Result<CwsClient<'a>> {
        let token = auth::fetch_access_token(endpoints, credentials, cancel)?;
        Ok(CwsClient {
            endpoints,
            publisher_id: credentials.publisher_id.clone(),
            token,
            cancel,
        })
    }

    /// アクセストークンの値（伏せ字器に登録するためだけに使う）
    pub fn token_value(&self) -> &str {
        self.token.expose()
    }

    fn headers(&self, content_type: Option<&str>) -> Vec<String> {
        // Authorization は API 用の接続先にだけ付ける（トークン用の接続先へは送らない）
        let mut headers = vec![
            format!("Authorization: Bearer {}", self.token.expose()),
            "Accept: application/json".to_string(),
        ];
        if let Some(content_type) = content_type {
            headers.push(format!("Content-Type: {content_type}"));
        }
        headers
    }

    /// 読み取り（GET）。失敗は確定した失敗（`Error::Api`）
    pub fn get(&self, item_id: &str, tail: &str, query: &str) -> Result<ApiResponse> {
        let request = HttpRequest {
            method: HttpMethod::Get,
            target: self
                .endpoints
                .api_target(&self.publisher_id, item_id, tail, query),
            body: Vec::new(),
            headers: self.headers(None),
            timeout: API_TIMEOUT,
            total_timeout: API_TIMEOUT,
            service: trs!("api.service_chrome_web_store_api"),
        };
        send_api(request, MAX_RESPONSE_BYTES, Delivery::Read, self.cancel)
    }

    /// 書き込み（POST）。`body` が None なら本文も Content-Type も付けない（CWS の既定に任せる）。
    /// 送る前の中断は `Error::Cancelled`、送った後の失敗・時間切れ・中断は `Error::OutcomeUnknown`
    pub fn post_json(&self, item_id: &str, tail: &str, body: Option<&str>) -> Result<ApiResponse> {
        let request = HttpRequest {
            method: HttpMethod::Post,
            target: self
                .endpoints
                .api_target(&self.publisher_id, item_id, tail, ""),
            body: body.map(|b| b.as_bytes().to_vec()).unwrap_or_default(),
            headers: self.headers(body.map(|_| "application/json")),
            timeout: API_TIMEOUT,
            total_timeout: API_TIMEOUT,
            service: trs!("api.service_chrome_web_store_api"),
        };
        send_api(request, MAX_RESPONSE_BYTES, Delivery::Write, self.cancel)
    }

    /// ZIP のアップロード（`application/zip`）。失敗の扱いは [`CwsClient::post_json`] と同じ
    pub fn post_zip(&self, item_id: &str, zip: Vec<u8>) -> Result<ApiResponse> {
        let request = HttpRequest {
            method: HttpMethod::Post,
            target: self
                .endpoints
                .upload_target(&self.publisher_id, item_id, ":upload"),
            body: zip,
            headers: self.headers(Some("application/zip")),
            timeout: UPLOAD_OP_TIMEOUT,
            total_timeout: UPLOAD_TOTAL_TIMEOUT,
            service: trs!("api.service_chrome_web_store_api"),
        };
        send_api(request, MAX_RESPONSE_BYTES, Delivery::Write, self.cancel)
    }
}

/// 要求が何かを変えるか（通信の失敗の分類が変わる）
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivery {
    /// 何も変えない要求（GET・トークン取得）。失敗は確定した失敗（`Error::Api`）
    Read,
    /// 何かを変えうる要求（POST・PATCH・DELETE・upload）。送った後の失敗・時間切れ・中断は
    /// サーバーが処理した後かもしれないので `Error::OutcomeUnknown`
    Write,
}

/// API の要求を 1 回送り、本文をメモリへ受ける（CWS・AMO・トークン取得が共有する、通信失敗の分類の唯一の場所）。
/// 送る前の中断だけは何も起きていないので、どちらの種別でも `Error::Cancelled`（130）。
/// 時間切れの文に出す秒数は `request.total_timeout`。HTTP の応答（4xx・5xx を含む）は判定せずそのまま返す
pub(crate) fn send_api(
    request: HttpRequest,
    max_bytes: usize,
    delivery: Delivery,
    cancel: &CancelToken,
) -> Result<ApiResponse> {
    let service = request.service;
    let total = request.total_timeout;
    cancel.check()?;
    let timed_out = || {
        tr!(
            "update.no_response_from_within_seconds_timed_out",
            service = service,
            seconds = total.as_secs()
        )
    };
    match winhttp::send(request, ResponseSink::Memory { max_bytes }, cancel) {
        Ok(r) => Ok(ApiResponse {
            status: r.status,
            body: String::from_utf8_lossy(&r.body).into_owned(),
        }),
        Err(HttpError::Cancelled) => Err(match delivery {
            Delivery::Read => Error::Cancelled,
            Delivery::Write => Error::OutcomeUnknown(trs!("error.cancelled").to_string()),
        }),
        Err(HttpError::TimedOut) => Err(match delivery {
            Delivery::Read => Error::Api(timed_out()),
            Delivery::Write => Error::OutcomeUnknown(timed_out()),
        }),
        Err(HttpError::Failed(m)) => Err(match delivery {
            Delivery::Read => Error::Api(m),
            Delivery::Write => Error::OutcomeUnknown(m),
        }),
    }
}
