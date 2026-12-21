//! JWT 付きの AMO API クライアント（GET・書き込み・画像の原本の取得）。ブラウザは使わない。
//!
//! 通信の失敗の扱い（終了コードに直結する。分類は `cws_api::send_api` の 1 か所で、CWS と共有する）:
//! - **読み取り（GET・画像の取得）** の失敗は確定した失敗（`Error::Api`、終了コード 1）。
//!   画像の取得だけは、エラーの文言が別なので `send_api` を通さず自前で分類する。
//! - **書き込み（PATCH・POST・DELETE）** は、要求を送った後に応答が無いまま通信が切れた・時間切れ・中断のとき、
//!   サーバーが処理した後かもしれない。再実行すると二重に反映されうる（スクリーンショットの作成は二重に作られる）ので
//!   `Error::OutcomeUnknown`（終了コード 6）にする。送る前の中断だけは `Error::Cancelled`（130）。
//! - 書き込みの HTTP の失敗の分類（4xx は確定・5xx は結果不明、2 回目以降の失敗は一部反映）は手順側
//!   （`amo::services::Writer`）が決める。ここは通信の失敗の種類と HTTP の応答をそのまま返す。
//! - 自動リトライはしない。
//! - JWT は**要求 1 回につき 1 つ**（`jti` は毎回違う）。画像の原本の取得には付けない（CDN へ資格情報を送らない）。

use std::time::Duration;

use crate::cancel::CancelToken;
use crate::cws_api::{ApiResponse, Delivery, MAX_RESPONSE_BYTES, send_api};
use crate::error::{Error, Result};
use crate::net::winhttp::{self, HttpError, HttpMethod, HttpRequest, HttpTarget, ResponseSink};
use crate::{tr, trs};

use super::auth::{AmoCredentials, AmoJwt};
use super::endpoints::AmoEndpoints;
use super::jwt::JWT_UPLOAD_LIFETIME_SECONDS;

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

    /// 要求ごとのヘッダー（JWT は毎回作り直す）。本文があれば `Content-Type` を付ける
    fn headers(&self, jwt: AmoJwt, content_type: Option<&str>) -> Vec<String> {
        let mut headers = vec![
            jwt.authorization_header(),
            "Accept: application/json".into(),
        ];
        if let Some(content_type) = content_type {
            headers.push(format!("Content-Type: {content_type}"));
        }
        headers
    }

    /// 中断の合図（送った後の中断を見分ける・待つ間に抜ける）
    pub fn cancel(&self) -> &CancelToken {
        self.cancel
    }

    /// 読み取り（GET）。`addon` は slug・GUID・数値 id、`tail` は `/`・`/eula_policy/` など。
    /// 失敗は確定した失敗（`Error::Api`）
    pub fn get(&self, addon: &str, tail: &str) -> Result<ApiResponse> {
        self.get_target(self.endpoints.addon_target(addon, tail, ""))
    }

    /// 読み取り（GET）を、組み立て済みの接続先へ送る
    pub fn get_target(&self, target: HttpTarget) -> Result<ApiResponse> {
        let timeout = self.endpoints.timeout();
        let request = HttpRequest {
            method: HttpMethod::Get,
            target,
            body: Vec::new(),
            headers: self.headers(self.credentials.new_jwt()?, None),
            timeout,
            total_timeout: timeout,
            service: trs!("api.service_amo_api"),
        };
        send_api(request, MAX_RESPONSE_BYTES, Delivery::Read, self.cancel)
    }

    /// 書き込み（PATCH・POST・DELETE）。`body` は DELETE では空。`content_type` は本文があるときだけ。
    /// 送る前の中断は `Error::Cancelled`、送った後の失敗・時間切れ・中断は `Error::OutcomeUnknown`。
    /// HTTP の応答（4xx・5xx を含む）はそのまま返す
    pub fn send_write(
        &self,
        method: HttpMethod,
        target: HttpTarget,
        body: Vec<u8>,
        content_type: Option<&str>,
    ) -> Result<ApiResponse> {
        let total = self.endpoints.timeout();
        let jwt = self.credentials.new_jwt()?;
        self.write_within(method, target, body, content_type, total, jwt)
    }

    /// パッケージ・ソースのアップロード。全体の期限と JWT の有効期間が長いほかは
    /// [`AmoClient::send_write`] と同じ
    pub fn send_upload(
        &self,
        method: HttpMethod,
        target: HttpTarget,
        body: Vec<u8>,
        content_type: &str,
    ) -> Result<ApiResponse> {
        let total = self.endpoints.upload_timeout();
        let jwt = self
            .credentials
            .new_jwt_lasting(JWT_UPLOAD_LIFETIME_SECONDS)?;
        self.write_within(method, target, body, Some(content_type), total, jwt)
    }

    fn write_within(
        &self,
        method: HttpMethod,
        target: HttpTarget,
        body: Vec<u8>,
        content_type: Option<&str>,
        total_timeout: Duration,
        jwt: AmoJwt,
    ) -> Result<ApiResponse> {
        let request = HttpRequest {
            method,
            target,
            body,
            headers: self.headers(jwt, content_type),
            timeout: self.endpoints.timeout(),
            total_timeout,
            service: trs!("api.service_amo_api"),
        };
        send_api(request, MAX_RESPONSE_BYTES, Delivery::Write, self.cancel)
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
