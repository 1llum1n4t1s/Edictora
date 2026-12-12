//! JWT 付きの AMO API クライアント（GET・書き込み・画像の原本の取得）。ブラウザは使わない。
//!
//! 通信の失敗の扱い（終了コードに直結する。`cws_api` と同じ考え方）:
//! - **読み取り（GET・画像の取得）** の失敗は確定した失敗（`Error::Api`、終了コード 1）。
//! - **書き込み（PATCH・POST・DELETE）** は、要求を送った後に応答が無いまま通信が切れた・時間切れ・中断のとき、
//!   サーバーが処理した後かもしれない。再実行すると二重に反映されうる（スクリーンショットの作成は二重に作られる）ので
//!   `Error::OutcomeUnknown`（終了コード 6）にする。送る前の中断だけは `Error::Cancelled`（130）。
//! - 書き込みの HTTP の失敗の分類（4xx は確定・5xx は結果不明、2 回目以降の失敗は一部反映）は手順側
//!   （`amo::services::Writer`）が決める。ここは通信の失敗の種類と HTTP の応答をそのまま返す。
//! - 自動リトライはしない。
//! - JWT は**要求 1 回につき 1 つ**（`jti` は毎回違う）。画像の原本の取得には付けない（CDN へ資格情報を送らない）。

use crate::cancel::CancelToken;
use crate::cws_api::ApiResponse;
use crate::error::{Error, Result};
use crate::net::winhttp::{self, HttpError, HttpMethod, HttpRequest, HttpTarget, ResponseSink};
use crate::{tr, trs};

use super::auth::AmoCredentials;
use super::endpoints::AmoEndpoints;

/// API の応答の本文の上限
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
/// 画像 1 枚の最大サイズ（原本）
pub const MAX_IMAGE_BYTES: usize = crate::images::fetch::MAX_IMAGE_BYTES;

/// AMO API のクライアント（認証情報と接続先を借りる。実行 1 回につき 1 つ）
pub struct AmoClient<'a> {
    endpoints: &'a AmoEndpoints,
    credentials: &'a AmoCredentials,
    cancel: &'a CancelToken,
}

impl<'a> AmoClient<'a> {
    /// 作る（通信はしない）
    pub fn new(
        endpoints: &'a AmoEndpoints,
        credentials: &'a AmoCredentials,
        cancel: &'a CancelToken,
    ) -> AmoClient<'a> {
        AmoClient {
            endpoints,
            credentials,
            cancel,
        }
    }

    /// 接続先（パスの組み立てに使う）
    pub fn endpoints(&self) -> &AmoEndpoints {
        self.endpoints
    }

    /// 中断の合図（手順が書き込みの前に確かめる）
    pub fn cancel_token(&self) -> &CancelToken {
        self.cancel
    }

    /// 要求ごとのヘッダー（JWT は毎回作り直す）。本文があれば `Content-Type` を付ける
    fn headers(&self, content_type: Option<&str>) -> Result<Vec<String>> {
        let jwt = self.credentials.new_jwt()?;
        let mut headers = vec![
            jwt.authorization_header(),
            "Accept: application/json".into(),
        ];
        if let Some(content_type) = content_type {
            headers.push(format!("Content-Type: {content_type}"));
        }
        Ok(headers)
    }

    /// 読み取り（GET）。`addon` は slug・GUID・数値 id、`tail` は `/`・`/eula_policy/` など。
    /// 失敗は確定した失敗（`Error::Api`）
    pub fn get(&self, addon: &str, tail: &str) -> Result<ApiResponse> {
        let service = trs!("api.service_amo_api");
        let timeout = self.endpoints.timeout();
        let request = HttpRequest {
            method: HttpMethod::Get,
            target: self.endpoints.addon_target(addon, tail, ""),
            body: Vec::new(),
            headers: self.headers(None)?,
            timeout,
            total_timeout: timeout,
            service,
        };
        self.cancel.check()?;
        match winhttp::send(
            request,
            ResponseSink::Memory {
                max_bytes: MAX_RESPONSE_BYTES,
            },
            self.cancel,
        ) {
            Ok(r) => Ok(into_response(r)),
            Err(HttpError::Cancelled) => Err(Error::Cancelled),
            Err(HttpError::TimedOut) => Err(Error::Api(timed_out(service, timeout.as_secs()))),
            Err(HttpError::Failed(m)) => Err(Error::Api(m)),
        }
    }

    /// 書き込み（PATCH・POST・DELETE）。`body` は GET・DELETE では空。`content_type` は本文があるときだけ。
    /// 送る前の中断は `Error::Cancelled`、送った後の失敗・時間切れ・中断は `Error::OutcomeUnknown`。
    /// HTTP の応答（4xx・5xx を含む）はそのまま返す
    pub fn send_write(
        &self,
        method: HttpMethod,
        target: HttpTarget,
        body: Vec<u8>,
        content_type: Option<&str>,
    ) -> Result<ApiResponse> {
        let service = trs!("api.service_amo_api");
        let timeout = self.endpoints.timeout();
        let request = HttpRequest {
            method,
            target,
            body,
            headers: self.headers(content_type)?,
            timeout,
            total_timeout: timeout,
            service,
        };
        // 送る前の中断だけは何も起きていない。ここを過ぎたら中断も結果不明として扱う
        self.cancel.check()?;
        match winhttp::send(
            request,
            ResponseSink::Memory {
                max_bytes: MAX_RESPONSE_BYTES,
            },
            self.cancel,
        ) {
            Ok(r) => Ok(into_response(r)),
            Err(HttpError::Cancelled) => {
                Err(Error::OutcomeUnknown(trs!("error.cancelled").to_string()))
            }
            Err(HttpError::TimedOut) => {
                Err(Error::OutcomeUnknown(timed_out(service, timeout.as_secs())))
            }
            Err(HttpError::Failed(m)) => Err(Error::OutcomeUnknown(m)),
        }
    }

    /// 画像の原本を取得する（JWT・Cookie は送らない。接続先は [`AmoEndpoints::image_target`] が許すものだけ。
    /// リダイレクトは追わない）。失敗は確定した失敗（`Error::Api`）。上限 16 MB
    pub fn get_image(&self, url: &str) -> Result<Vec<u8>> {
        let target = self.endpoints.image_target(url).map_err(|reason| {
            Error::Api(tr!("amo.refusing_to_fetch_the_image", reason = reason))
        })?;
        let service = trs!("images.image_server");
        let timeout = self.endpoints.timeout();
        let request = HttpRequest {
            method: HttpMethod::Get,
            target,
            body: Vec::new(),
            headers: Vec::new(),
            timeout,
            total_timeout: timeout.saturating_mul(2),
            service,
        };
        self.cancel.check()?;
        let response = winhttp::send(
            request,
            ResponseSink::Memory {
                max_bytes: MAX_IMAGE_BYTES,
            },
            self.cancel,
        )
        .map_err(|e| match e {
            HttpError::Cancelled => Error::Cancelled,
            HttpError::TimedOut => Error::Api(trs!("images.fetch_timed_out").to_string()),
            HttpError::Failed(m) => Error::Api(tr!("images.fetch_failed", detail = m)),
        })?;
        if response.status != 200 {
            return Err(Error::Api(tr!(
                "images.fetch_status",
                status = response.status
            )));
        }
        Ok(response.body)
    }
}

fn into_response(r: winhttp::HttpResponse) -> ApiResponse {
    ApiResponse {
        status: r.status,
        body: String::from_utf8_lossy(&r.body).into_owned(),
    }
}

fn timed_out(service: &str, seconds: u64) -> String {
    tr!(
        "update.no_response_from_within_seconds_timed_out",
        service = service,
        seconds = seconds
    )
}
