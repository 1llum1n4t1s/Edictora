//! Chrome Web Store API の接続先とパスの組み立て。
//!
//! 接続先は本番の固定値（[`CwsEndpoints::production`]）と、テスト用の 127.0.0.1（[`CwsEndpoints::loopback`]）の
//! 2 通りだけ。**環境変数・CLI・設定で差し替える手段は作らない**（`EDICTORA_UPDATE_URL` のような差し替え口があると、
//! refresh token・client secret・アクセストークンを任意のホストへ送らされうるため）。テストはライブラリ API で
//! loopback を注入する。
//!
//! 秘密の行き先を分ける: refresh token と client secret は token 用の接続先（[`CwsEndpoints::token_target`]）にだけ、
//! `Authorization`（アクセストークン）は API 用の接続先（[`CwsEndpoints::api_target`]・[`CwsEndpoints::upload_target`]）
//! にだけ付ける。この分離は呼び出し側（`cws_api::mod`・`auth`）が守る。

use crate::net::winhttp::HttpTarget;
use crate::util::escape_data_string;

/// 接続先 1 つ（ホストとポートと、ベースのパス）
#[derive(Debug, Clone, PartialEq, Eq)]
struct Endpoint {
    secure: bool,
    host: String,
    port: u16,
    /// ベースのパス（`/` から始まり、末尾は `/` でない）
    path: String,
}

/// API の接続先一式（OAuth のトークン・API 本体・ZIP のアップロード）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CwsEndpoints {
    token: Endpoint,
    api: Endpoint,
    upload: Endpoint,
}

/// 本番の OAuth トークンのホスト
const PRODUCTION_TOKEN_HOST: &str = "oauth2.googleapis.com";
/// 本番の API のホスト
const PRODUCTION_API_HOST: &str = "chromewebstore.googleapis.com";

impl CwsEndpoints {
    /// 本番の接続先（固定値）
    pub fn production() -> CwsEndpoints {
        let https = |host: &str, path: &str| Endpoint {
            secure: true,
            host: host.to_string(),
            port: 443,
            path: path.to_string(),
        };
        CwsEndpoints {
            token: https(PRODUCTION_TOKEN_HOST, "/token"),
            api: https(PRODUCTION_API_HOST, "/v2"),
            upload: https(PRODUCTION_API_HOST, "/upload/v2"),
        }
    }

    /// テスト用の接続先（`http://127.0.0.1:<port>` の `/token`・`/v2`・`/upload/v2`）。実ネットワークには出ない
    pub fn loopback(port: u16) -> CwsEndpoints {
        let local = |path: &str| Endpoint {
            secure: false,
            host: "127.0.0.1".to_string(),
            port,
            path: path.to_string(),
        };
        CwsEndpoints {
            token: local("/token"),
            api: local("/v2"),
            upload: local("/upload/v2"),
        }
    }

    /// OAuth のトークン取得先（refresh token・client secret はここにだけ送る）
    pub fn token_target(&self) -> HttpTarget {
        target_of(&self.token, "")
    }

    /// API 本体の接続先。`tail` は `:fetchStatus` や `/ratingSummary`（アイテムの後ろの部分）、
    /// `query` は `?` を含まないクエリ文字列（空なら付けない）
    pub fn api_target(
        &self,
        publisher_id: &str,
        item_id: &str,
        tail: &str,
        query: &str,
    ) -> HttpTarget {
        target_of(&self.api, &item_path(publisher_id, item_id, tail, query))
    }

    /// ZIP のアップロード先（`tail` は `:upload`）
    pub fn upload_target(&self, publisher_id: &str, item_id: &str, tail: &str) -> HttpTarget {
        target_of(&self.upload, &item_path(publisher_id, item_id, tail, ""))
    }
}

/// `/publishers/{publisherId}/items/{itemId}{tail}?{query}`。ID は呼び出し側で形式を検査済みだが、
/// URL のパスに入れる値なので念のため百分率符号化する（検査済みの文字は変化しない）
fn item_path(publisher_id: &str, item_id: &str, tail: &str, query: &str) -> String {
    let mut path = format!(
        "/publishers/{}/items/{}{tail}",
        escape_data_string(publisher_id),
        escape_data_string(item_id)
    );
    if !query.is_empty() {
        path.push('?');
        path.push_str(query);
    }
    path
}

fn target_of(endpoint: &Endpoint, suffix: &str) -> HttpTarget {
    HttpTarget {
        secure: endpoint.secure,
        host: endpoint.host.clone(),
        port: endpoint.port,
        path: format!("{}{suffix}", endpoint.path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 本番の接続先は固定でhttpsの443() {
        let e = CwsEndpoints::production();
        let token = e.token_target();
        assert!(token.secure && token.port == 443);
        assert_eq!(token.host, "oauth2.googleapis.com");
        assert_eq!(token.path, "/token");
        let api = e.api_target("pub", "item", ":fetchStatus", "");
        assert_eq!(api.host, "chromewebstore.googleapis.com");
        assert_eq!(api.path, "/v2/publishers/pub/items/item:fetchStatus");
        let upload = e.upload_target("pub", "item", ":upload");
        assert_eq!(upload.path, "/upload/v2/publishers/pub/items/item:upload");
    }

    #[test]
    fn ループバックは平文の127_0_0_1() {
        let e = CwsEndpoints::loopback(1234);
        let api = e.api_target("p", "i", "/ratingSummary", "a=1");
        assert!(!api.secure);
        assert_eq!((api.host.as_str(), api.port), ("127.0.0.1", 1234));
        assert_eq!(api.path, "/v2/publishers/p/items/i/ratingSummary?a=1");
        assert_eq!(e.token_target().path, "/token");
    }
}
