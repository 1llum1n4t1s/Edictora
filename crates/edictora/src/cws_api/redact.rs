//! 秘密値の伏せ字。
//!
//! `edictora api` の標準出力・標準エラー・ログ（失敗の詳細を含む）は、書く直前に必ずここを通す。
//! 通信先の応答やエラー文に、publisherId・OAuth の client id / client secret / refresh token・アクセストークンが
//! 混ざっても、利用者の画面・AI の会話・ログに残さないための最後の砦。
//!
//! - 値そのもの（空は除く）を、長いものから先に、1 回の走査で `<publisher>` / `<secret>` へ置き換える
//!   （置き換えた `<secret>` の中を、短い別の秘密が拾い直さない）。続けて [`logging::redact`]（URL の
//!   `publishers/<id>`・`devconsole/<id>`）を通す。
//! - 秘密を持つ型なので Debug は導出せず、手書きで値を出さない。

use std::fmt;

use crate::logging;

/// 置き換える秘密の種類
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Publisher,
    Secret,
}

impl Kind {
    fn placeholder(self) -> &'static str {
        match self {
            Kind::Publisher => "<publisher>",
            Kind::Secret => "<secret>",
        }
    }
}

/// 秘密値の伏せ字器。値は作った後に足せる（アクセストークンは取得後に分かる）
#[derive(Default, Clone)]
pub struct SecretRedactor {
    /// 長い順に並べた（値, 種類）
    values: Vec<(String, Kind)>,
}

impl fmt::Debug for SecretRedactor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 値は出さない
        write!(f, "SecretRedactor({} values)", self.values.len())
    }
}

impl SecretRedactor {
    /// 空の伏せ字器
    pub fn new() -> SecretRedactor {
        SecretRedactor::default()
    }

    /// publisherId を足す（`<publisher>` に置き換える。空は無視）
    pub fn add_publisher(&mut self, value: &str) {
        self.add(value, Kind::Publisher);
    }

    /// 秘密（client id・client secret・refresh token・アクセストークン）を足す（`<secret>` に置き換える。空は無視）
    pub fn add_secret(&mut self, value: &str) {
        self.add(value, Kind::Secret);
    }

    fn add(&mut self, value: &str, kind: Kind) {
        if value.is_empty() || self.values.iter().any(|(v, _)| v == value) {
            return;
        }
        self.values.push((value.to_string(), kind));
        // 長い順（同じ長さは追加順のまま）。長い値の一部を短い値が先に置き換えないため
        self.values.sort_by_key(|(v, _)| std::cmp::Reverse(v.len()));
    }

    /// 秘密値と URL の publisherId を伏せた文字列を返す
    pub fn apply(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        'scan: while !rest.is_empty() {
            for (value, kind) in &self.values {
                if rest.starts_with(value.as_str()) {
                    out.push_str(kind.placeholder());
                    rest = &rest[value.len()..];
                    continue 'scan;
                }
            }
            let ch = rest.chars().next().expect("空でない");
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
        logging::redact(&out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn redactor() -> SecretRedactor {
        let mut r = SecretRedactor::new();
        r.add_publisher("pub-123");
        r.add_secret("sec");
        r.add_secret("secret-long-value");
        r.add_secret("");
        r
    }

    #[test]
    fn 秘密値と発行者を伏せる() {
        let text = "id=pub-123 token=secret-long-value x=sec";
        assert_eq!(
            redactor().apply(text),
            "id=<publisher> token=<secret> x=<secret>"
        );
    }

    #[test]
    fn 長い値を短い値より先に置き換える() {
        assert_eq!(redactor().apply("secret-long-value"), "<secret>");
    }

    #[test]
    fn 置き換えた文字列の中は拾い直さない() {
        let mut r = SecretRedactor::new();
        r.add_secret("secret");
        r.add_publisher("ecr");
        assert_eq!(r.apply("secret"), "<secret>");
    }

    #[test]
    fn urlのpublisherも伏せる() {
        assert_eq!(
            SecretRedactor::new().apply("GET /v2/publishers/abc/items/x:fetchStatus"),
            "GET /v2/publishers/<publisher>/items/x:fetchStatus"
        );
    }

    #[test]
    fn 複数バイトの文字を壊さず秘密だけを置き換える() {
        let mut r = SecretRedactor::new();
        r.add_secret("秘密🔑");
        assert_eq!(r.apply("前→秘密🔑←後 秘 密"), "前→<secret>←後 秘 密");
    }

    #[test]
    fn 秘密が続けて現れても1つずつ置き換える() {
        let mut r = SecretRedactor::new();
        r.add_secret("ab");
        assert_eq!(r.apply("abab-ab"), "<secret><secret>-<secret>");
    }

    #[test]
    fn 空の文字列はそのまま返す() {
        assert_eq!(redactor().apply(""), "");
    }

    #[test]
    fn 同じ値を種類違いで足しても先に足した種類のまま() {
        let mut r = SecretRedactor::new();
        r.add_publisher("same-value");
        r.add_secret("same-value");
        assert_eq!(r.apply("x same-value"), "x <publisher>");
    }

    #[test]
    fn debugに値を出さない() {
        let text = format!("{:?}", redactor());
        assert!(!text.contains("pub-123") && !text.contains("secret-long-value"));
    }
}
