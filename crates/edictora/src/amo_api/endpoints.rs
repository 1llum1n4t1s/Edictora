//! AMO（addons.mozilla.org）API v5 の接続先とパスの組み立て。
//!
//! 接続先は本番の固定値（[`AmoEndpoints::production`]）と、テスト用の 127.0.0.1（[`AmoEndpoints::loopback`]）の
//! 2 通りだけ。**環境変数・CLI・設定で差し替える手段は作らない**（差し替え口があると、JWT（API の署名済みトークン）を
//! 任意のホストへ送らされうるため。`cws_api::endpoints` と同じ方針）。テストはライブラリ API で loopback を注入する。

use std::time::Duration;

use crate::net::winhttp::HttpTarget;
use crate::trs;
use crate::util::escape_data_string;

/// 本番のホスト
const PRODUCTION_HOST: &str = "addons.mozilla.org";
/// 画像の原本を配信するホスト（`addons.mozilla.org` 自身と、`*.cdn.mozilla.net`。これ以外からは取得しない）
const IMAGE_CDN_SUFFIX: &str = ".cdn.mozilla.net";
/// API のベースのパス（末尾に `/` を付けない）
const API_BASE_PATH: &str = "/api/v5";
/// 本番の API 呼び出しの操作ごとのタイムアウトと全体の期限
const PRODUCTION_TIMEOUT: Duration = Duration::from_secs(60);
/// パッケージ・ソースのアップロードは大きいので、全体の期限だけを長くする
const PRODUCTION_UPLOAD_TIMEOUT: Duration = Duration::from_secs(600);
/// アップロードの検証が終わったかを確かめる間隔と、待つ上限
const PRODUCTION_POLL_INTERVAL: Duration = Duration::from_secs(3);
const PRODUCTION_POLL_LIMIT: Duration = Duration::from_secs(300);
/// loopback（テスト）の間隔と上限
const LOOPBACK_POLL_INTERVAL: Duration = Duration::from_millis(10);
const LOOPBACK_POLL_LIMIT: Duration = Duration::from_secs(2);

/// API の接続先（ホストとポートと、ベースのパス）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmoEndpoints {
    secure: bool,
    host: String,
    port: u16,
    /// 1 回の通信の期限（本番は固定。loopback のテストだけ短くできる）
    timeout: Duration,
    /// アップロード（パッケージ・ソース）の全体の期限
    upload_timeout: Duration,
    /// アップロードの検証待ちの間隔と上限
    poll_interval: Duration,
    poll_limit: Duration,
}

impl AmoEndpoints {
    /// 本番の接続先（`https://addons.mozilla.org/api/v5/`。固定値）
    pub fn production() -> AmoEndpoints {
        AmoEndpoints {
            secure: true,
            host: PRODUCTION_HOST.to_string(),
            port: 443,
            timeout: PRODUCTION_TIMEOUT,
            upload_timeout: PRODUCTION_UPLOAD_TIMEOUT,
            poll_interval: PRODUCTION_POLL_INTERVAL,
            poll_limit: PRODUCTION_POLL_LIMIT,
        }
    }

    /// テスト用の接続先（`http://127.0.0.1:<port>/api/v5/`）。実ネットワークには出ない
    pub fn loopback(port: u16) -> AmoEndpoints {
        AmoEndpoints::loopback_with_timeout(port, PRODUCTION_TIMEOUT)
    }

    /// テスト用の接続先で、通信の期限だけ短くしたもの（時間切れのテストを待たずに済ませる）
    pub fn loopback_with_timeout(port: u16, timeout: Duration) -> AmoEndpoints {
        AmoEndpoints {
            secure: false,
            host: "127.0.0.1".to_string(),
            port,
            timeout,
            upload_timeout: timeout,
            poll_interval: LOOPBACK_POLL_INTERVAL,
            poll_limit: LOOPBACK_POLL_LIMIT,
        }
    }

    /// 1 回の通信の期限（操作ごとのタイムアウトと全体の期限に同じ値を使う）
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// アップロードの全体の期限（操作ごとのタイムアウトは [`AmoEndpoints::timeout`]）
    pub fn upload_timeout(&self) -> Duration {
        self.upload_timeout
    }

    /// アップロードの検証待ちの（間隔, 上限）
    pub fn poll(&self) -> (Duration, Duration) {
        (self.poll_interval, self.poll_limit)
    }

    /// API の応答にある画像の URL（`image_url`・`icons`）から、原本を取りに行く接続先を作る。
    ///
    /// 本番は https の固定ホスト（`addons.mozilla.org`・`*.cdn.mozilla.net`）だけ。ポート・利用者情報・フラグメントを
    /// 持つ URL、パスに `..` を含む URL、クエリに英数字と `=&_.-` 以外を含む URL は取りに行かない
    /// （応答の内容で別のホストへ誘導されないため）。loopback は `http://127.0.0.1:<自分のポート>/` だけ。
    /// Err は理由（URL は長いので先頭だけを添える）
    pub fn image_target(&self, url: &str) -> Result<HttpTarget, String> {
        let text = url.trim();
        let shown: String = text.chars().take(60).collect();
        // 理由は辞書の文言（`amo.refusing_to_fetch_the_image` に埋めて、diff・pull・push の出力に出る）
        let refuse = |reason: &str| format!("{reason}: {shown}");
        let unusable = || refuse(trs!("amo.image_refusal_unusable_url"));
        let host_not_allowed = || refuse(trs!("amo.image_refusal_host_not_allowed"));
        if text.is_empty() || text.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(unusable());
        }
        if text.contains(['#', '\\']) {
            return Err(unusable());
        }
        let prefix = if self.secure { "https://" } else { "http://" };
        let rest = text
            .strip_prefix(prefix)
            .ok_or_else(|| refuse(trs!("amo.image_refusal_unexpected_scheme")))?;
        let (authority, tail) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => return Err(unusable()),
        };
        if self.secure {
            let host = authority.to_ascii_lowercase();
            // CDN は「接尾辞の前に、空でないラベルだけが並ぶ」ホストに限る（`.cdn.mozilla.net` や `a..cdn.mozilla.net` は不可）
            let cdn_ok = host.strip_suffix(IMAGE_CDN_SUFFIX).is_some_and(|labels| {
                !labels.is_empty() && labels.split('.').all(|label| !label.is_empty())
            });
            let host_ok = host == PRODUCTION_HOST || cdn_ok;
            let plain = host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
            if !host_ok || !plain {
                return Err(host_not_allowed());
            }
        } else if authority != format!("{}:{}", self.host, self.port) {
            return Err(host_not_allowed());
        }
        let (path, query) = match tail.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (tail, None),
        };
        if path.split('/').any(|segment| segment == "..") {
            return Err(unusable());
        }
        if let Some(q) = query
            && !q
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'=' | b'&' | b'_' | b'.' | b'-'))
        {
            return Err(unusable());
        }
        // 本番は検査済みの（小文字にした）ホストへそのまま繋ぐ（CDN のホストを addons.mozilla.org へ付け替えない）。
        // loopback は自分のホスト・ポート（上で authority が一致済み）
        let host = if self.secure {
            authority.to_ascii_lowercase()
        } else {
            self.host.clone()
        };
        Ok(HttpTarget {
            secure: self.secure,
            host,
            port: self.port,
            path: match query {
                Some(q) => format!("{path}?{q}"),
                None => path.to_string(),
            },
        })
    }

    /// `addons/addon/<addon><tail>` の接続先。`addon` は slug・guid・数値 id（百分率符号化する）、
    /// `tail` は `/`（末尾）・`/eula_policy/`・`/previews/` など `/` から始まる残り、
    /// `query` は `?` を含まないクエリ文字列（空なら付けない）
    pub fn addon_target(&self, addon: &str, tail: &str, query: &str) -> HttpTarget {
        self.target(
            &format!("addons/addon/{}{tail}", escape_data_string(addon)),
            query,
        )
    }

    /// ベースの後ろのパス（`/` から始まらない。例 `addons/addon/foo/`）の接続先
    pub fn target(&self, path: &str, query: &str) -> HttpTarget {
        let mut full = format!("{API_BASE_PATH}/{path}");
        if !query.is_empty() {
            full.push('?');
            full.push_str(query);
        }
        HttpTarget {
            secure: self.secure,
            host: self.host.clone(),
            port: self.port,
            path: full,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 本番の接続先は固定でhttpsの443() {
        let t = AmoEndpoints::production().addon_target("my-addon", "/eula_policy/", "");
        assert!(t.secure && t.port == 443);
        assert_eq!(t.host, "addons.mozilla.org");
        assert_eq!(t.path, "/api/v5/addons/addon/my-addon/eula_policy/");
    }

    #[test]
    fn ループバックは平文の127_0_0_1() {
        let t = AmoEndpoints::loopback(1234).addon_target("a", "/", "lang=ja");
        assert!(!t.secure);
        assert_eq!((t.host.as_str(), t.port), ("127.0.0.1", 1234));
        assert_eq!(t.path, "/api/v5/addons/addon/a/?lang=ja");
    }

    #[test]
    fn guidのような記号は百分率符号化する() {
        let t = AmoEndpoints::production().addon_target("{1234-abcd}", "/", "");
        assert_eq!(t.path, "/api/v5/addons/addon/%7B1234-abcd%7D/");
        let t = AmoEndpoints::production().addon_target("a@b.example", "/", "");
        assert_eq!(t.path, "/api/v5/addons/addon/a%40b.example/");
    }

    #[test]
    fn 画像は固定ホストのhttpsだけを取りに行く() {
        let e = AmoEndpoints::production();
        let t = e
            .image_target(
                "https://addons.mozilla.org/user-media/previews/full/1/2.png?modified=1680000000",
            )
            .unwrap();
        assert_eq!(t.host, "addons.mozilla.org");
        assert!(t.secure && t.port == 443);
        assert_eq!(
            t.path,
            "/user-media/previews/full/1/2.png?modified=1680000000"
        );
        let cdn = e
            .image_target("https://addons.cdn.mozilla.net/user-media/x.png")
            .unwrap();
        assert_eq!(cdn.host, "addons.cdn.mozilla.net");
        assert!(cdn.secure && cdn.port == 443);
        let upper = e.image_target("https://ADDONS.MOZILLA.ORG/a.png").unwrap();
        assert_eq!(upper.host, "addons.mozilla.org");
    }

    #[test]
    fn ループバックの画像は自分のポートだけ() {
        let e = AmoEndpoints::loopback(4000);
        assert_eq!(
            e.image_target("http://127.0.0.1:4000/img/1.png")
                .unwrap()
                .path,
            "/img/1.png"
        );
        assert!(e.image_target("http://127.0.0.1:4001/img/1.png").is_err());
        assert!(e.image_target("https://127.0.0.1:4000/img/1.png").is_err());
        assert!(e.image_target("http://localhost:4000/img/1.png").is_err());
    }

    /// 拒む理由は辞書経由（テストは日本語で走るので、英文の直書きに戻ると失敗する）
    fn not_usable() -> &'static str {
        trs!("amo.image_refusal_unusable_url")
    }

    #[test]
    fn 画像の接続先は検査したホストとパスとクエリをそのまま持つ() {
        let t = AmoEndpoints::production()
            .image_target("https://Addons.CDN.mozilla.net/a/b.png?x=1&y_2=a.b-c")
            .unwrap();
        assert_eq!(
            t,
            HttpTarget {
                secure: true,
                host: "addons.cdn.mozilla.net".to_string(),
                port: 443,
                path: "/a/b.png?x=1&y_2=a.b-c".to_string(),
            }
        );
    }

    #[test]
    fn 画像のurlは前後の空白を取ってから検査する() {
        let t = AmoEndpoints::production()
            .image_target("  https://addons.mozilla.org/a.png \n")
            .unwrap();
        assert_eq!(t.path, "/a.png");
    }

    #[test]
    fn ループバックの画像の接続先は自分のホストとポートを持つ() {
        let t = AmoEndpoints::loopback(4000)
            .image_target("http://127.0.0.1:4000/img/1.png?v=2")
            .unwrap();
        assert_eq!(
            t,
            HttpTarget {
                secure: false,
                host: "127.0.0.1".to_string(),
                port: 4000,
                path: "/img/1.png?v=2".to_string(),
            }
        );
    }

    #[test]
    fn 画像のurlが使えない形なら理由にurlの先頭を添える() {
        let e = AmoEndpoints::production();
        for bad in [
            "",
            "https://addons.mozilla.org/a b.png",
            "https://addons.mozilla.org/a\u{7}.png",
            "https://addons.mozilla.org/a.png#x",
            "https://addons.mozilla.org\\a.png",
            "https://addons.mozilla.org",
            "https://addons.mozilla.org/a/../b.png",
            "https://addons.mozilla.org/a.png?x=%0d",
            "https://addons.mozilla.org/a.png?x=1;y=2",
        ] {
            assert_eq!(
                e.image_target(bad),
                Err(format!("{}: {}", not_usable(), bad.trim())),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn 画像のurlの先頭が違えば_スキームの理由() {
        let e = AmoEndpoints::production();
        let scheme = trs!("amo.image_refusal_unexpected_scheme");
        assert_eq!(
            e.image_target("http://addons.mozilla.org/a.png"),
            Err(format!("{scheme}: http://addons.mozilla.org/a.png"))
        );
        assert_eq!(
            AmoEndpoints::loopback(4000).image_target("https://127.0.0.1:4000/a.png"),
            Err(format!("{scheme}: https://127.0.0.1:4000/a.png"))
        );
    }

    #[test]
    fn 画像のホストが許可されなければ_ホストの理由() {
        let e = AmoEndpoints::production();
        let host_refusal = trs!("amo.image_refusal_host_not_allowed");
        for bad in [
            "https://evil.example/a.png",
            "https://addons.mozilla.org.evil.example/a.png",
            "https://evilcdn.mozilla.net/a.png",
            "https://user@addons.mozilla.org/a.png",
            "https://addons.mozilla.org:8443/a.png",
            // 許可の接尾辞は満たすが、ホストに使えない文字を含む
            "https://a_b.cdn.mozilla.net/x.png",
            // 接尾辞の前に空のラベルがある
            "https://.cdn.mozilla.net/x.png",
            "https://a..cdn.mozilla.net/x.png",
            "https://.a.cdn.mozilla.net/x.png",
        ] {
            assert_eq!(
                e.image_target(bad),
                Err(format!("{host_refusal}: {bad}")),
                "{bad}"
            );
        }
        assert_eq!(
            AmoEndpoints::loopback(4000).image_target("http://127.0.0.1:4001/a.png"),
            Err(format!("{host_refusal}: http://127.0.0.1:4001/a.png"))
        );
    }

    #[test]
    fn 画像のurlは理由に先頭の60文字だけを添える() {
        let long = format!("https://addons.mozilla.org/{}.png#x", "あ".repeat(80));
        let shown: String = long.chars().take(60).collect();
        assert_eq!(shown.chars().count(), 60);
        assert_eq!(
            AmoEndpoints::production().image_target(&long),
            Err(format!("{}: {shown}", not_usable()))
        );
    }

    #[test]
    fn パスの区切りを含む値は区切りにならない() {
        let t = AmoEndpoints::production().addon_target("a/../b?x", "/", "");
        assert_eq!(t.path, "/api/v5/addons/addon/a%2F..%2Fb%3Fx/");
    }
}
