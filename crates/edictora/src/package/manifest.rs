//! パッケージの `manifest.json`（と `_locales/*/messages.json`）の読み取り。CWS と AMO の新規作成で共有する。
//!
//! - ストアが受け付ける書き方に合わせて、BOM と `//`・`/* */` のコメントを許す。
//! - `name` が `__MSG_<キー>__` を含むときは、`_locales` の各ロケールで解決した名前も返す（キーは大文字小文字を
//!   無視する。そのロケールに無いキーは `default_locale` の値を使い、それも無ければそのロケールは返さない）。
//!
//! エラーは技術的な英語の短い文（人向けの文は呼び出し側が辞書の文に埋めて作る）。

use std::collections::BTreeMap;

use serde_json::Value;

use super::zip::Zip;

const MANIFEST: &str = "manifest.json";
const LOCALES_PREFIX: &str = "_locales/";
const MESSAGES_SUFFIX: &str = "/messages.json";
const PLACEHOLDER_START: &str = "__MSG_";

/// `_locales` の 1 ロケールで解決した名前
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalizedName {
    /// `_locales` の下のディレクトリ名（`en`・`pt_BR` など。書いたまま）
    pub locale: String,
    pub name: String,
}

/// manifest から読んだ値
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest {
    pub manifest_version: Option<u64>,
    pub version: Option<String>,
    /// `default_locale`（無ければ None）
    pub default_locale: Option<String>,
    /// `browser_specific_settings.gecko.id`（旧形式は `applications.gecko.id`）
    pub gecko_id: Option<String>,
    /// manifest に書かれたままの `name`（`__MSG_x__` のこともある）
    pub name: Option<String>,
    /// `name` が `__MSG_x__` を含むときの、`_locales` ごとの解決後の名前（ロケール名の順）。含まなければ空
    pub localized_names: Vec<LocalizedName>,
}

/// ZIP・XPI の中身から manifest を読む
pub fn read_manifest(package: &[u8]) -> Result<Manifest, String> {
    let zip = Zip::open(package)?;
    let bytes = zip
        .read(MANIFEST)?
        .ok_or_else(|| "manifest.json is not at the root of the package".to_string())?;
    let root = parse_json(MANIFEST, &bytes)?;
    if !root.is_object() {
        return Err("manifest.json is not a JSON object".to_string());
    }
    let text = |pointer: &str| {
        root.pointer(pointer)
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let mut manifest = Manifest {
        manifest_version: root.get("manifest_version").and_then(Value::as_u64),
        version: text("/version"),
        default_locale: text("/default_locale"),
        gecko_id: text("/browser_specific_settings/gecko/id")
            .or_else(|| text("/applications/gecko/id")),
        name: text("/name"),
        localized_names: Vec::new(),
    };
    if let Some(name) = &manifest.name
        && name.contains(PLACEHOLDER_START)
    {
        manifest.localized_names = localized_names(&zip, name, manifest.default_locale.as_deref())?;
    }
    Ok(manifest)
}

/// `_locales/<ロケール>/messages.json` を全部読んで、`name` を解決する
fn localized_names(
    zip: &Zip<'_>,
    name: &str,
    default_locale: Option<&str>,
) -> Result<Vec<LocalizedName>, String> {
    let mut messages = BTreeMap::new();
    for entry in zip.names() {
        let Some(locale) = entry
            .strip_prefix(LOCALES_PREFIX)
            .and_then(|rest| rest.strip_suffix(MESSAGES_SUFFIX))
            .filter(|locale| !locale.is_empty() && !locale.contains('/'))
        else {
            continue;
        };
        let bytes = zip.read(entry)?.unwrap_or_default();
        messages.insert(locale.to_string(), parse_json(entry, &bytes)?);
    }
    let fallback = default_locale.and_then(|code| messages.get(code));
    Ok(messages
        .iter()
        .filter_map(|(locale, own)| {
            resolve(name, own, fallback).map(|name| LocalizedName {
                locale: locale.clone(),
                name,
            })
        })
        .collect())
}

/// `__MSG_<キー>__` をすべて置き換える。解決できないキーがあれば None
fn resolve(text: &str, messages: &Value, fallback: Option<&Value>) -> Option<String> {
    let message = |source: &Value, key: &str| -> Option<String> {
        source
            .as_object()?
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))?
            .1
            .get("message")?
            .as_str()
            .map(str::to_string)
    };
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(PLACEHOLDER_START) {
        let after = &rest[start + PLACEHOLDER_START.len()..];
        let Some(end) = after.find("__") else { break };
        let key = &after[..end];
        out.push_str(&rest[..start]);
        out.push_str(&message(messages, key).or_else(|| message(fallback?, key))?);
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    Some(out)
}

fn parse_json(entry: &str, bytes: &[u8]) -> Result<Value, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| format!("{entry} is not UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    serde_json::from_str(&strip_comments(text)).map_err(|e| format!("{entry}: {e}"))
}

/// 文字列の外の `//` 行コメントと `/* */` を空白にする
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('/', Some('/')) => {
                for next in chars.by_ref() {
                    if next == '\n' {
                        break;
                    }
                }
                out.push('\n');
            }
            ('/', Some('*')) => {
                chars.next();
                let mut previous = ' ';
                for next in chars.by_ref() {
                    if previous == '*' && next == '/' {
                        break;
                    }
                    previous = next;
                }
                out.push(' ');
            }
            _ => {
                in_string = c == '"';
                out.push(c);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::zip::fixtures::stored;

    fn names(manifest: &Manifest) -> Vec<(&str, &str)> {
        manifest
            .localized_names
            .iter()
            .map(|n| (n.locale.as_str(), n.name.as_str()))
            .collect()
    }

    #[test]
    fn コメントとbomのあるmanifestを読む() {
        let package = stored(&[(
            "manifest.json",
            "\u{feff}{ // コメント\n \"manifest_version\": 3, /* b */ \"version\": \"1.2.0\",\n \
             \"name\": \"A // not a comment \\\" /* x */\",\n \
             \"browser_specific_settings\": { \"gecko\": { \"id\": \"a@b.example\" } } }",
        )]);
        let manifest = read_manifest(&package).unwrap();
        assert_eq!(manifest.manifest_version, Some(3));
        assert_eq!(manifest.version.as_deref(), Some("1.2.0"));
        assert_eq!(manifest.gecko_id.as_deref(), Some("a@b.example"));
        assert_eq!(
            manifest.name.as_deref(),
            Some("A // not a comment \" /* x */")
        );
        assert_eq!(manifest.default_locale, None);
        assert!(manifest.localized_names.is_empty());
    }

    #[test]
    fn 旧形式のgecko_idを読み_新形式を優先する() {
        let read = |json: &str| {
            read_manifest(&stored(&[("manifest.json", json)]))
                .unwrap()
                .gecko_id
        };
        assert_eq!(
            read(r#"{"applications":{"gecko":{"id":"old@x"}}}"#).as_deref(),
            Some("old@x")
        );
        assert_eq!(
            read(
                r#"{"applications":{"gecko":{"id":"old@x"}},"browser_specific_settings":{"gecko":{"id":"new@x"}}}"#
            )
            .as_deref(),
            Some("new@x")
        );
        assert_eq!(read(r#"{"name":"x"}"#), None);
    }

    #[test]
    fn メッセージの名前を全ロケールで解決する() {
        let package = stored(&[
            (
                "manifest.json",
                r#"{"name":"__MSG_extName__ - __MSG_suffix__","default_locale":"en"}"#,
            ),
            (
                "_locales/en/messages.json",
                r#"{"extname":{"message":"Name"},"suffix":{"message":"Lite"}}"#,
            ),
            // キーの大文字小文字は無視し、無いキーは default_locale を使う
            (
                "_locales/ja/messages.json",
                r#"{"EXTNAME":{"message":"名前"}}"#,
            ),
            ("_locales/ja/other.json", "ignored"),
        ]);
        let manifest = read_manifest(&package).unwrap();
        assert_eq!(manifest.default_locale.as_deref(), Some("en"));
        assert_eq!(
            names(&manifest),
            [("en", "Name - Lite"), ("ja", "名前 - Lite")]
        );
    }

    #[test]
    fn 解決できないロケールは返さない() {
        let package = stored(&[
            ("manifest.json", r#"{"name":"__MSG_n__"}"#),
            ("_locales/en/messages.json", r#"{"n":{"message":"N"}}"#),
            ("_locales/fr/messages.json", "{}"),
        ]);
        assert_eq!(names(&read_manifest(&package).unwrap()), [("en", "N")]);
    }

    #[test]
    fn manifestが無いか壊れていれば失敗() {
        assert!(read_manifest(&stored(&[("sub/manifest.json", "{}")])).is_err());
        assert!(read_manifest(&stored(&[("manifest.json", "[1]")])).is_err());
        assert!(read_manifest(&stored(&[("manifest.json", "{")])).is_err());
        assert!(read_manifest(b"not a zip").is_err());
    }
}
