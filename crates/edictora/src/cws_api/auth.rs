//! Chrome Web Store API の認証情報（環境変数）と、OAuth のアクセストークンの取得。
//!
//! - 環境変数を読むのは `main` だけ（[`CwsEnv::from_env`]）。ライブラリの中（`CliApp`・MCP のツール）は
//!   値で渡された [`CwsEnv`] だけを見る。テストは値を作って注入し、実環境の変数に依存しない。
//! - 認証は OAuth の refresh token（`CWS_CLIENT_ID`・`CWS_CLIENT_SECRET`・`CWS_REFRESH_TOKEN`）。
//!   service account の鍵（`CWS_SERVICE_ACCOUNT_KEY`）は非対応で、設定されていても無視する。
//! - publisherId は `CWS_PUBLISHER_ID` が必須（`me` には頼らない）。CLI のオプションや MCP の引数にはしない。
//!   形式は `[A-Za-z0-9._-]{8,128}`、"me" は不可。不正・不足のときは、**変数の名前だけ**を出し、値は出さない。
//! - トークンはアクション 1 回につき 1 回だけ取得し、プロセスをまたぐキャッシュは持たない。
//! - 秘密を持つ型は Debug を導出せず、手書きで値を伏せる。

use std::fmt;
use std::time::Duration;

use serde_json::Value;

use crate::cancel::CancelToken;
use crate::error::{Error, Result};
use crate::net::winhttp::{self, HttpError, HttpMethod, HttpRequest, ResponseSink};
use crate::util::escape_data_string;
use crate::{tr, trs};

use super::endpoints::CwsEndpoints;

/// OAuth クライアント ID の環境変数
pub const ENV_CLIENT_ID: &str = "CWS_CLIENT_ID";
/// OAuth クライアント シークレットの環境変数
pub const ENV_CLIENT_SECRET: &str = "CWS_CLIENT_SECRET";
/// OAuth refresh token の環境変数
pub const ENV_REFRESH_TOKEN: &str = "CWS_REFRESH_TOKEN";
/// 発行者 ID の環境変数
pub const ENV_PUBLISHER_ID: &str = "CWS_PUBLISHER_ID";

/// トークン取得の操作ごとのタイムアウトと全体の期限
const TOKEN_TIMEOUT: Duration = Duration::from_secs(30);
/// トークンの応答の上限（本物は 1 KB 未満）
const MAX_TOKEN_RESPONSE_BYTES: usize = 1024 * 1024;
/// エラーの説明に出す最大文字数
const MAX_DETAIL_CHARS: usize = 200;

/// 環境変数から読んだ値（未検証）。足りないものは None
#[derive(Clone, Default)]
pub struct CwsEnv {
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub refresh_token: Option<String>,
    pub publisher_id: Option<String>,
}

impl fmt::Debug for CwsEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 値は出さない（どれが設定されているかだけ）
        f.debug_struct("CwsEnv")
            .field("client_id", &self.client_id.is_some())
            .field("client_secret", &self.client_secret.is_some())
            .field("refresh_token", &self.refresh_token.is_some())
            .field("publisher_id", &self.publisher_id.is_some())
            .finish()
    }
}

impl CwsEnv {
    /// プロセスの環境変数から読む（`main` だけが呼ぶ）。`CWS_SERVICE_ACCOUNT_KEY`・`CWS_ITEM_ID` は読まない
    pub fn from_env() -> CwsEnv {
        let read = |name: &str| std::env::var(name).ok();
        CwsEnv {
            client_id: read(ENV_CLIENT_ID),
            client_secret: read(ENV_CLIENT_SECRET),
            refresh_token: read(ENV_REFRESH_TOKEN),
            publisher_id: read(ENV_PUBLISHER_ID),
        }
    }

    /// 検査して認証情報にする。前後の空白は取り、空は「不足」とみなす。
    /// 不足は変数の名前だけ、不正は理由だけを出し、値は出さない（`Error::Usage` = 終了コード 2。通信しない）
    pub fn credentials(&self) -> Result<CwsCredentials> {
        let get = |value: &Option<String>| {
            value
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        let client_id = get(&self.client_id);
        let client_secret = get(&self.client_secret);
        let refresh_token = get(&self.refresh_token);
        let publisher_id = get(&self.publisher_id);

        let missing: Vec<&str> = [
            (ENV_CLIENT_ID, client_id.is_none()),
            (ENV_CLIENT_SECRET, client_secret.is_none()),
            (ENV_REFRESH_TOKEN, refresh_token.is_none()),
            (ENV_PUBLISHER_ID, publisher_id.is_none()),
        ]
        .into_iter()
        .filter_map(|(name, absent)| absent.then_some(name))
        .collect();
        if !missing.is_empty() {
            return Err(Error::Usage(tr!(
                "api.environment_variables_missing",
                names = missing.join(", ")
            )));
        }
        let (Some(client_id), Some(client_secret), Some(refresh_token), Some(publisher_id)) =
            (client_id, client_secret, refresh_token, publisher_id)
        else {
            unreachable!("不足は上で検査済み")
        };
        if !is_valid_publisher_id(&publisher_id) {
            return Err(Error::Usage(tr!(
                "api.publisher_id_is_invalid",
                name = ENV_PUBLISHER_ID
            )));
        }
        Ok(CwsCredentials {
            client_id,
            client_secret,
            refresh_token,
            publisher_id,
        })
    }
}

/// publisherId の最小の長さ
pub const MIN_PUBLISHER_ID_LEN: usize = 8;

/// publisherId の形式（`[A-Za-z0-9._-]{1,128}`）
pub fn is_valid_publisher_id(value: &str) -> bool {
    // "me" のような別名や極端に短い値は、伏せ字で出力の一部（"name" など）を壊し、実在の ID でもないので受け付けない
    (MIN_PUBLISHER_ID_LEN..=128).contains(&value.len())
        && !value.eq_ignore_ascii_case("me")
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// 検査済みの認証情報
#[derive(Clone)]
pub struct CwsCredentials {
    pub client_id: String,
    pub client_secret: String,
    pub refresh_token: String,
    pub publisher_id: String,
}

impl fmt::Debug for CwsCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CwsCredentials(<redacted>)")
    }
}

/// アクセストークン（値は Debug に出さない）
#[derive(Clone)]
pub struct AccessToken(String);

impl fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccessToken(<redacted>)")
    }
}

impl AccessToken {
    /// トークンの値（`Authorization` ヘッダーと伏せ字器にだけ渡す）
    pub fn expose(&self) -> &str {
        &self.0
    }
}

/// トークン応答の本文を検査して、アクセストークンを取り出す（純粋関数。テスト用に公開）。
/// access_token が空でない文字列で、expires_in が数値であることを確かめる。
/// 形が想定外なら本文を出さずに「想定外の応答」で失敗する
pub fn parse_token_response(body: &str) -> Result<AccessToken> {
    let unexpected = || Error::Api(trs!("api.token_response_unexpected").to_string());
    let value: Value = serde_json::from_str(body).map_err(|_| unexpected())?;
    let token = value
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .ok_or_else(unexpected)?;
    match value.get("expires_in") {
        Some(Value::Number(_)) => {}
        _ => return Err(unexpected()),
    }
    Ok(AccessToken(token.to_string()))
}

/// 2xx 以外のトークン応答から、`error` / `error_description` の文字列だけを取り出して短い説明にする
/// （生の本文は出さない。制御文字は空白にし、長さを切る）
fn token_error_detail(body: &str) -> String {
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return String::new();
    };
    let parts: Vec<String> = ["error", "error_description"]
        .iter()
        .filter_map(|key| value.get(*key).and_then(Value::as_str))
        .map(|s| {
            s.chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .take(MAX_DETAIL_CHARS)
                .collect::<String>()
        })
        .collect();
    parts.join(": ")
}

/// refresh token からアクセストークンを 1 回取得する。
/// refresh token と client secret は、token 用の接続先にだけ送る。失敗は終了コード 1（中断は 130）
pub fn fetch_access_token(
    endpoints: &CwsEndpoints,
    credentials: &CwsCredentials,
    cancel: &CancelToken,
) -> Result<AccessToken> {
    let body = format!(
        "client_id={}&client_secret={}&refresh_token={}&grant_type=refresh_token",
        escape_data_string(&credentials.client_id),
        escape_data_string(&credentials.client_secret),
        escape_data_string(&credentials.refresh_token)
    );
    let service = trs!("api.service_google_oauth");
    let response = winhttp::send(
        HttpRequest {
            method: HttpMethod::Post,
            target: endpoints.token_target(),
            body: body.into_bytes(),
            headers: vec![
                "Content-Type: application/x-www-form-urlencoded".to_string(),
                "Accept: application/json".to_string(),
            ],
            timeout: TOKEN_TIMEOUT,
            total_timeout: TOKEN_TIMEOUT,
            service,
        },
        ResponseSink::Memory {
            max_bytes: MAX_TOKEN_RESPONSE_BYTES,
        },
        cancel,
    )
    .map_err(|e| match e {
        HttpError::Cancelled => Error::Cancelled,
        HttpError::TimedOut => Error::Api(tr!(
            "update.no_response_from_within_seconds_timed_out",
            service = service,
            seconds = TOKEN_TIMEOUT.as_secs()
        )),
        HttpError::Failed(m) => Error::Api(m),
    })?;
    let text = String::from_utf8_lossy(&response.body);
    if !(200..300).contains(&response.status) {
        let detail = token_error_detail(&text);
        return Err(Error::Api(tr!(
            "api.token_request_failed",
            status = response.status,
            detail = if detail.is_empty() {
                String::new()
            } else {
                format!(" ({detail})")
            }
        )));
    }
    parse_token_response(&text)
}
