//! AMO API の認証情報（環境変数）の入れ物・検査と、JWT の作成。
//!
//! - 環境変数を読むのは `main` だけ（[`AmoEnv::from_env`]）。ライブラリの中は値で渡された [`AmoEnv`] だけを見る。
//!   テストは偽の値を作って注入し、実環境の変数に依存しない。
//! - 認証は `AMO_JWT_ISSUER`（JWT の発行者。AMO の「API キー」）と `AMO_JWT_SECRET`（その秘密）。
//!   不足・不正のときは**変数の名前だけ**を出し、値は出さない（`Error::Usage` = 終了コード 2。通信しない）。
//! - 短すぎる値は伏せ字（`SecretRedactor`）が出力の一部を壊すので、最小の長さで拒否する
//!   （[`MIN_ISSUER_LEN`]・[`MIN_SECRET_LEN`]）。空白・制御文字を含む値も拒否する。
//! - 秘密を持つ型は Debug を導出せず、手書きで値を伏せる。

use std::fmt;

use crate::cws_api::redact::SecretRedactor;
use crate::error::{Error, Result};
use crate::tr;

use super::endpoints::AmoEndpoints;
use super::jwt;

/// JWT の発行者の環境変数
pub const ENV_JWT_ISSUER: &str = "AMO_JWT_ISSUER";
/// JWT の秘密の環境変数
pub const ENV_JWT_SECRET: &str = "AMO_JWT_SECRET";

/// 発行者の最小の長さ。実際の値は `user:<数字>:<数字>` の形で 10 文字以上ある。
/// これより短い値は、伏せ字が出力の一部（"user" など）を壊すので受け付けない
pub const MIN_ISSUER_LEN: usize = 8;
/// 秘密の最小の長さ。実際の値は 64 文字の 16 進
pub const MIN_SECRET_LEN: usize = 32;
/// 値の最大の長さ（極端に長い値は誤りとして止める）
const MAX_VALUE_LEN: usize = 256;

/// 環境変数から読んだ値（未検証）。足りないものは None
#[derive(Clone, Default)]
pub struct AmoEnv {
    pub jwt_issuer: Option<String>,
    pub jwt_secret: Option<String>,
}

impl fmt::Debug for AmoEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 値は出さない（どれが設定されているかだけ）
        f.debug_struct("AmoEnv")
            .field("jwt_issuer", &self.jwt_issuer.is_some())
            .field("jwt_secret", &self.jwt_secret.is_some())
            .finish()
    }
}

impl AmoEnv {
    /// プロセスの環境変数から読む（`main` だけが呼ぶ）
    pub fn from_env() -> AmoEnv {
        let read = |name: &str| std::env::var(name).ok();
        AmoEnv {
            jwt_issuer: read(ENV_JWT_ISSUER),
            jwt_secret: read(ENV_JWT_SECRET),
        }
    }

    /// 検査して認証情報にする。前後の空白は取り、空は「不足」とみなす。
    /// 不足は変数の名前だけ、不正は変数の名前と理由だけを出し、値は出さない
    pub fn credentials(&self) -> Result<AmoCredentials> {
        let get = |value: &Option<String>| {
            value
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        let (issuer, secret) = (get(&self.jwt_issuer), get(&self.jwt_secret));
        let missing: Vec<&str> = [
            (ENV_JWT_ISSUER, issuer.is_none()),
            (ENV_JWT_SECRET, secret.is_none()),
        ]
        .into_iter()
        .filter_map(|(name, absent)| absent.then_some(name))
        .collect();
        if !missing.is_empty() {
            return Err(Error::Usage(tr!(
                "amo.environment_variables_missing",
                names = missing.join(", ")
            )));
        }
        let (Some(issuer), Some(secret)) = (issuer, secret) else {
            unreachable!("不足は上で検査済み")
        };
        for (name, value, min) in [
            (ENV_JWT_ISSUER, &issuer, MIN_ISSUER_LEN),
            (ENV_JWT_SECRET, &secret, MIN_SECRET_LEN),
        ] {
            if !is_valid_value(value, min) {
                return Err(Error::Usage(tr!(
                    "amo.environment_variable_is_invalid",
                    name = name,
                    min = min,
                    max = MAX_VALUE_LEN
                )));
            }
        }
        Ok(AmoCredentials { issuer, secret })
    }
}

/// 値が使えるか（最小〜最大の長さ。空白・制御文字・非 ASCII を含まない）
fn is_valid_value(value: &str, min: usize) -> bool {
    (min..=MAX_VALUE_LEN).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_graphic())
}

/// 検査済みの認証情報
#[derive(Clone)]
pub struct AmoCredentials {
    issuer: String,
    secret: String,
}

impl fmt::Debug for AmoCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AmoCredentials(<redacted>)")
    }
}

impl AmoCredentials {
    /// 発行者と秘密を伏せ字器へ登録する（出力・ログは必ず伏せ字器を通す）
    pub fn register_secrets(&self, redactor: &mut SecretRedactor) {
        redactor.add_secret(&self.issuer);
        redactor.add_secret(&self.secret);
    }

    /// 本番の時刻と乱数で JWT を作る（要求 1 回につき 1 つ。`jti` は毎回違う）
    pub fn new_jwt(&self) -> Result<AmoJwt> {
        self.new_jwt_with(&jwt::system_unix_time, &jwt::system_random)
    }

    /// 有効期間を指定する [`AmoCredentials::new_jwt`]（ファイルのアップロード用）
    pub(crate) fn new_jwt_lasting(&self, lifetime_seconds: u64) -> Result<AmoJwt> {
        jwt_result(jwt::create_jwt_lasting(
            &self.issuer,
            &self.secret,
            lifetime_seconds,
            &jwt::system_unix_time,
            &jwt::system_random,
        ))
    }

    /// 時刻と乱数を注入して JWT を作る（テスト用に公開）
    pub fn new_jwt_with(
        &self,
        now: &dyn Fn() -> u64,
        random: &dyn Fn(&mut [u8]) -> std::io::Result<()>,
    ) -> Result<AmoJwt> {
        jwt_result(jwt::create_jwt_with(
            &self.issuer,
            &self.secret,
            now,
            random,
        ))
    }
}

/// 作成の結果を [`AmoJwt`] にする（失敗の文言に秘密は入れない）
fn jwt_result(token: std::io::Result<String>) -> Result<AmoJwt> {
    token
        .map(AmoJwt)
        .map_err(|e| Error::Api(tr!("amo.could_not_create_the_jwt", error = e)))
}

/// 作った JWT（要求のヘッダーに載せる。値は Debug に出さない）
pub struct AmoJwt(String);

impl fmt::Debug for AmoJwt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AmoJwt(<redacted>)")
    }
}

impl AmoJwt {
    /// 値（`Authorization` ヘッダーと伏せ字器への登録にだけ使う）
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// `Authorization` ヘッダーの 1 行
    pub fn authorization_header(&self) -> String {
        format!("Authorization: JWT {}", self.0)
    }
}

/// `edictora` の AMO API 実行に必要な、接続先と環境変数の値。`main` が作って CLI・MCP へ渡す
/// （環境変数を読むのは `main` だけ。テストは loopback の接続先と偽の値を注入する）
#[derive(Debug, Clone)]
pub struct AmoApiSetup {
    pub endpoints: AmoEndpoints,
    pub env: AmoEnv,
}

impl AmoApiSetup {
    /// 本番の接続先と、プロセスの環境変数（`main` だけが呼ぶ）
    pub fn from_process_environment() -> AmoApiSetup {
        AmoApiSetup {
            endpoints: AmoEndpoints::production(),
            env: AmoEnv::from_env(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ISSUER: &str = "user:12345:67";
    const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn env(issuer: Option<&str>, secret: Option<&str>) -> AmoEnv {
        AmoEnv {
            jwt_issuer: issuer.map(str::to_string),
            jwt_secret: secret.map(str::to_string),
        }
    }

    fn usage_message(result: Result<AmoCredentials>) -> String {
        match result {
            Err(Error::Usage(m)) => m,
            other => panic!("Usage エラーのはず: {other:?}"),
        }
    }

    #[test]
    fn 正しい値は認証情報になり前後の空白を取る() {
        let c = env(Some(&format!(" {ISSUER}\n")), Some(&format!("{SECRET} ")))
            .credentials()
            .unwrap();
        assert_eq!(c.issuer, ISSUER);
        assert_eq!(c.secret, SECRET);
    }

    #[test]
    fn 不足は変数の名前だけを出す() {
        let m = usage_message(env(None, Some("   ")).credentials());
        assert!(
            m.contains(ENV_JWT_ISSUER) && m.contains(ENV_JWT_SECRET),
            "{m}"
        );
        let m = usage_message(env(Some(ISSUER), None).credentials());
        assert!(
            m.contains(ENV_JWT_SECRET) && !m.contains(ENV_JWT_ISSUER),
            "{m}"
        );
        assert!(!m.contains(ISSUER));
    }

    #[test]
    fn 短すぎる値は拒否し値を出さない() {
        let short_secret = "s".repeat(MIN_SECRET_LEN - 1);
        let m = usage_message(env(Some(ISSUER), Some(&short_secret)).credentials());
        assert!(m.contains(ENV_JWT_SECRET), "{m}");
        assert!(!m.contains(&short_secret));
        let short_issuer = "i".repeat(MIN_ISSUER_LEN - 1);
        let m = usage_message(env(Some(&short_issuer), Some(SECRET)).credentials());
        assert!(m.contains(ENV_JWT_ISSUER), "{m}");
        assert!(!m.contains(&short_issuer));
    }

    #[test]
    fn 最小の長さちょうどは受け付ける() {
        let issuer = "i".repeat(MIN_ISSUER_LEN);
        let secret = "s".repeat(MIN_SECRET_LEN);
        assert!(env(Some(&issuer), Some(&secret)).credentials().is_ok());
    }

    #[test]
    fn 空白や制御文字や非asciiや長すぎる値は拒否する() {
        for bad in [
            "user:1234 5:67".to_string(),
            "user:12345:\u{0}67".to_string(),
            "ユーザー:12345:67".to_string(),
            "u".repeat(MAX_VALUE_LEN + 1),
        ] {
            assert!(
                env(Some(&bad), Some(SECRET)).credentials().is_err(),
                "{bad:?}"
            );
            assert!(
                env(Some(ISSUER), Some(&bad)).credentials().is_err(),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn debugに値を出さない() {
        let e = env(Some(ISSUER), Some(SECRET));
        let c = e.credentials().unwrap();
        let jwt = c
            .new_jwt_with(&|| 1, &|b: &mut [u8]| {
                b.fill(1);
                Ok(())
            })
            .unwrap();
        let text = format!("{e:?} {c:?} {jwt:?}");
        for secret in [ISSUER, SECRET, jwt.expose()] {
            assert!(!text.contains(secret), "{text}");
        }
    }

    #[test]
    fn 伏せ字器は発行者と秘密とjwtを伏せる() {
        let c = env(Some(ISSUER), Some(SECRET)).credentials().unwrap();
        let jwt = c
            .new_jwt_with(&|| 1, &|b: &mut [u8]| {
                b.fill(1);
                Ok(())
            })
            .unwrap();
        let mut r = SecretRedactor::new();
        c.register_secrets(&mut r);
        r.add_secret(jwt.expose());
        let shown = r.apply(&format!(
            "iss={ISSUER} key={SECRET} {}",
            jwt.authorization_header()
        ));
        assert!(
            !shown.contains(ISSUER) && !shown.contains(SECRET) && !shown.contains(jwt.expose())
        );
        assert!(shown.contains("<secret>"));
    }

    #[test]
    fn jwtは毎回違うjtiで要求ごとに作られる() {
        let c = env(Some(ISSUER), Some(SECRET)).credentials().unwrap();
        let a = c.new_jwt().unwrap();
        let b = c.new_jwt().unwrap();
        assert_ne!(a.expose(), b.expose());
        assert!(
            a.authorization_header()
                .starts_with("Authorization: JWT eyJ")
        );
    }

    #[test]
    fn 乱数の失敗はapiエラーで値を出さない() {
        let c = env(Some(ISSUER), Some(SECRET)).credentials().unwrap();
        let e = c
            .new_jwt_with(&|| 1, &|_: &mut [u8]| Err(std::io::Error::other("rng")))
            .unwrap_err();
        assert!(matches!(&e, Error::Api(m) if !m.contains(SECRET)), "{e:?}");
    }

    #[test]
    fn setupのdebugに値を出さない() {
        let s = AmoApiSetup {
            endpoints: AmoEndpoints::loopback(1),
            env: env(Some(ISSUER), Some(SECRET)),
        };
        let text = format!("{s:?}");
        assert!(!text.contains(ISSUER) && !text.contains(SECRET));
    }
}
