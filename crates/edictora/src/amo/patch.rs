//! `PATCH addons/addon/<id>/`（と `eula_policy/`）の本文の組み立て。
//!
//! **許可リストの欄だけから作る**（書き込みの安全策）。本文に入りうるのは [`PATCH_ALLOWED_KEYS`] だけで、
//! `is_disabled`・`slug`・`default_locale`・`requires_payment`・`is_experimental`・`contributions_url`・`developer_comments` など
//! は設計上どこからも入らない（[`validate_patch_body`] が最終の関門として、許可リスト以外のキーを拒否する）。
//!
//! - 送るのは、比較で差分になった欄だけ（`Comparison` の差分から作る）。ロケールは送る値のあるものだけをキーにし、
//!   送らないロケールには触れない（削除しない）。
//! - 値は設定の期待値（空でない文字列）だけ。**null は決して送らない**（欄の削除になるため）。空の値は [`PatchError::BlankValue`]。
//!   `description`・`privacy_policy` は AMO に Markdown として整形させないようエスケープして送る（[`super::plain_body`]）。
//! - 書式: `name`・`summary`・`description`・`homepage`・`support_url`・`support_email` は `{ロケール: 文字列}`、
//!   `categories`・`tags` は文字列の配列。`privacy_policy` は別のエンドポイントの本文（[`build_privacy_policy_body`]）。
//! - スクリーンショット・アイコンは PATCH では送らない（別のエンドポイントで扱う）。

use serde_json::{Map, Value};

use super::compare::{AmoField, Comparison, Target, expected_field};
use super::expected::ExpectedAddon;
use super::plain_body::{encode_plain_body, normalize_body};

/// PATCH 本文のキーの許可リスト（`privacy_policy` は別のエンドポイントなので含めない）
pub const PATCH_ALLOWED_KEYS: [&str; 8] = [
    "name",
    "summary",
    "description",
    "homepage",
    "support_url",
    "support_email",
    "categories",
    "tags",
];

/// `eula_policy/` の PATCH 本文のキーの許可リスト
pub const POLICY_ALLOWED_KEYS: [&str; 1] = ["privacy_policy"];

/// 新規作成（`POST addons/addon/`）の本文のキーの許可リスト
pub const CREATE_ALLOWED_KEYS: [&str; 4] = ["name", "summary", "categories", "version"];

/// 本文を作れない理由（技術的な内容。呼び出し側が人向けの文にする）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchError {
    /// 許可リスト以外のキーが入っていた
    ForbiddenKey(String),
    /// 値が空・null・文字列でない（欄の削除になりうるので送らない）
    BlankValue(String),
    /// 本文がオブジェクトでない
    NotAnObject,
}

/// 組み立てた本文（空なら送るものが無い）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchBody {
    pub json: Value,
}

impl PatchBody {
    /// 送る欄が無い
    pub fn is_empty(&self) -> bool {
        self.json.as_object().is_none_or(Map::is_empty)
    }

    /// 本文の JSON 文字列
    pub fn to_json_string(&self) -> String {
        self.json.to_string()
    }
}

/// アドオン本体の PATCH 本文を作る。差分になった欄・カテゴリ・タグだけを、期待値から入れる
pub fn build_patch_body(
    expected: &ExpectedAddon,
    comparison: &Comparison,
) -> Result<PatchBody, PatchError> {
    let mut body = Map::new();
    for field in AmoField::ALL {
        if field == AmoField::PrivacyPolicy {
            continue;
        }
        let locales = changed_locales(expected, comparison, field);
        if !locales.is_empty() {
            body.insert(field.api_key().to_string(), Value::Object(locales));
        }
    }
    for (target, key, list) in [
        (Target::Categories, "categories", &expected.categories),
        (Target::Tags, "tags", &expected.tags),
    ] {
        if comparison.differences.iter().any(|d| d.target == target)
            && let Some(list) = list
        {
            body.insert(
                key.to_string(),
                Value::Array(list.iter().cloned().map(Value::String).collect()),
            );
        }
    }
    let body = PatchBody {
        json: Value::Object(body),
    };
    validate_patch_body(&body.json, &PATCH_ALLOWED_KEYS)?;
    Ok(body)
}

/// `eula_policy/` の PATCH 本文（`{"privacy_policy": {ロケール: 文字列}}`）を作る
pub fn build_privacy_policy_body(
    expected: &ExpectedAddon,
    comparison: &Comparison,
) -> Result<PatchBody, PatchError> {
    let mut body = Map::new();
    let locales = changed_locales(expected, comparison, AmoField::PrivacyPolicy);
    if !locales.is_empty() {
        body.insert("privacy_policy".to_string(), Value::Object(locales));
    }
    let body = PatchBody {
        json: Value::Object(body),
    };
    validate_patch_body(&body.json, &POLICY_ALLOWED_KEYS)?;
    Ok(body)
}

/// 差分になったロケールの、送る文字列（`{ロケール: 値}`。設定に書いた順）。Markdown の欄は、比較と同じ
/// 正規化をした期待値をエスケープし、それ以外は期待値のまま
fn changed_locales(
    expected: &ExpectedAddon,
    comparison: &Comparison,
    field: AmoField,
) -> Map<String, Value> {
    let mut out = Map::new();
    for locale in &expected.locales {
        let changed = comparison.differences.iter().any(|d| {
            matches!(&d.target, Target::Field { locale: l, field: f } if *f == field && *l == locale.code)
        });
        if changed && let Some(value) = expected_field(locale, field) {
            let sent = if field.is_markdown() {
                encode_plain_body(&normalize_body(value))
            } else {
                value.to_string()
            };
            out.insert(locale.code.clone(), Value::String(sent));
        }
    }
    out
}

/// 送るロケールのキーを、AMO の応答にあるキーのうち大文字小文字を無視して一致するものへ寄せる
/// （応答に無いロケールは設定の書き方のまま。`en-us` と `en-US` が別のキーとして二重にならないため）
pub fn canonical_locale(code: &str, remote_keys: &[&str]) -> String {
    remote_keys
        .iter()
        .find(|k| k.eq_ignore_ascii_case(code))
        .map_or_else(|| code.to_string(), |k| (*k).to_string())
}

/// 本文の `{ロケール: 値}` 形の欄（name など）のキーを [`canonical_locale`] で寄せる（配列の欄は触れない）
pub fn align_locale_keys(body: &mut PatchBody, remote_keys: &[&str]) {
    let Value::Object(map) = &mut body.json else {
        return;
    };
    for value in map.values_mut() {
        if let Value::Object(locales) = value {
            let aligned: Map<String, Value> = std::mem::take(locales)
                .into_iter()
                .map(|(code, v)| (canonical_locale(&code, remote_keys), v))
                .collect();
            *locales = aligned;
        }
    }
}

/// 本文の最終検査。許可リスト以外のキーを拒否し、空・null の値を拒否する。
/// 呼び出し側（手順）が別の経路で作った本文を送る前にも使える
pub fn validate_patch_body(body: &Value, allowed: &[&str]) -> Result<(), PatchError> {
    let Value::Object(map) = body else {
        return Err(PatchError::NotAnObject);
    };
    for (key, value) in map {
        if !allowed.contains(&key.as_str()) {
            return Err(PatchError::ForbiddenKey(key.clone()));
        }
        let blank = |v: &Value| v.as_str().is_none_or(|s| s.trim().is_empty());
        let ok = match value {
            Value::Object(locales) => !locales.is_empty() && locales.values().all(|v| !blank(v)),
            Value::Array(list) => !list.is_empty() && list.iter().all(|v| !blank(v)),
            _ => false,
        };
        if !ok {
            return Err(PatchError::BlankValue(key.clone()));
        }
    }
    Ok(())
}

/// 新規作成の本文を組み立てる。`categories` は読み出し・更新と同じ v5 の平らな配列にする
/// （addons-server の `CategoriesSerializerField` は配列と `{"firefox": [...]}` の両方を受ける）。
/// `compatibility` と `default_locale` は送らない（manifest と AMO の既定に任せる）
pub fn build_create_body(
    names: &[(String, String)],
    summaries: &[(String, String)],
    categories: &[String],
    upload: &str,
    license: &str,
) -> Result<Value, PatchError> {
    let locales = |list: &[(String, String)]| {
        Value::Object(
            list.iter()
                .map(|(code, text)| (code.clone(), Value::String(text.clone())))
                .collect(),
        )
    };
    let body = serde_json::json!({
        "name": locales(names),
        "summary": locales(summaries),
        "categories": categories,
        "version": { "upload": upload, "license": license },
    });
    validate_create_body(&body)?;
    Ok(body)
}

/// 新規作成の本文の最終検査。キーは [`CREATE_ALLOWED_KEYS`] の 4 つがそろい、ほかは無く、空の値が無いこと
pub fn validate_create_body(body: &Value) -> Result<(), PatchError> {
    let Value::Object(map) = body else {
        return Err(PatchError::NotAnObject);
    };
    if let Some(key) = map
        .keys()
        .find(|k| !CREATE_ALLOWED_KEYS.contains(&k.as_str()))
    {
        return Err(PatchError::ForbiddenKey(key.clone()));
    }
    let filled = |v: &Value| v.as_str().is_some_and(|s| !s.trim().is_empty());
    for key in CREATE_ALLOWED_KEYS {
        let value = map.get(key);
        let object = value.and_then(Value::as_object);
        let ok = match key {
            "categories" => value
                .and_then(Value::as_array)
                .is_some_and(|list| !list.is_empty() && list.iter().all(filled)),
            "version" => object.is_some_and(|o| {
                o.len() == 2
                    && o.get("upload").is_some_and(filled)
                    && o.get("license").is_some_and(filled)
            }),
            _ => object.is_some_and(|o| !o.is_empty() && o.values().all(filled)),
        };
        if !ok {
            return Err(PatchError::BlankValue(key.to_string()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::amo::compare::test_support::{addon, locale};
    use crate::amo::compare::{Difference, RemoteDigests, compare};
    use crate::amo::snapshot::fixtures::addon_json;
    use crate::amo::snapshot::normalize_addon;
    use serde_json::json;

    fn diff(locale: &str, field: AmoField) -> Difference {
        Difference {
            target: Target::Field {
                locale: locale.to_string(),
                field,
            },
            expected: String::new(),
            actual: String::new(),
        }
    }

    fn comparison(differences: Vec<Difference>) -> Comparison {
        Comparison {
            differences,
            incomparable: vec![],
        }
    }

    fn full_locale(code: &str, tag: &str) -> crate::amo::expected::ExpectedLocale {
        let mut l = locale(code);
        l.name = Some(format!("name-{tag}"));
        l.summary = Some(format!("summary-{tag}"));
        l.description = Some(format!("description-{tag}"));
        l.homepage = Some(format!("https://example.com/{tag}"));
        l.support_url = Some(format!("https://example.com/{tag}/support"));
        l.support_email = Some(format!("{tag}@example.com"));
        l.privacy_policy = Some(format!("policy-{tag}"));
        l
    }

    #[test]
    fn 差分になった欄とロケールだけを入れる() {
        let a = addon(vec![full_locale("en-US", "en"), full_locale("ja", "ja")]);
        let c = comparison(vec![
            diff("ja", AmoField::Summary),
            diff("en-US", AmoField::SupportEmail),
            diff("ja", AmoField::Homepage),
        ]);
        let body = build_patch_body(&a, &c).unwrap();
        assert_eq!(
            body.json,
            json!({
                "summary": { "ja": "summary-ja" },
                "homepage": { "ja": "https://example.com/ja" },
                "support_email": { "en-US": "en@example.com" }
            })
        );
    }

    #[test]
    fn markdownの欄だけをエスケープして送る() {
        let mut en = locale("en-US");
        en.name = Some("a_b (c)".into());
        en.description = Some("\u{feff}a_b (c)\r\nd\n".into());
        en.privacy_policy = Some("1. e".into());
        let a = addon(vec![en]);
        let c = comparison(vec![
            diff("en-US", AmoField::Name),
            diff("en-US", AmoField::Description),
            diff("en-US", AmoField::PrivacyPolicy),
        ]);
        assert_eq!(
            build_patch_body(&a, &c).unwrap().json,
            json!({
                "name": { "en-US": "a_b (c)" },
                "description": { "en-US": "a\\_b \\(c\\)\nd" }
            })
        );
        assert_eq!(
            build_privacy_policy_body(&a, &c).unwrap().json,
            json!({ "privacy_policy": { "en-US": "1\\. e" } })
        );
    }

    #[test]
    fn 送るロケールのキーは応答の大文字小文字に寄せる() {
        let a = addon(vec![full_locale("en-us", "en"), full_locale("fr", "fr")]);
        let c = comparison(vec![
            diff("en-us", AmoField::Name),
            diff("fr", AmoField::Name),
        ]);
        let mut body = build_patch_body(&a, &c).unwrap();
        // 応答にあるのは en-US だけ。fr は応答に無いので設定のまま
        align_locale_keys(&mut body, &["en-US", "ja"]);
        assert_eq!(
            body.json,
            json!({ "name": { "en-US": "name-en", "fr": "name-fr" } })
        );
        assert_eq!(canonical_locale("JA", &["en-US", "ja"]), "ja");
        assert_eq!(canonical_locale("de", &["en-US"]), "de");
    }

    #[test]
    fn 全欄が差分でも本文は許可リストのキーだけ() {
        let mut a = addon(vec![full_locale("en-US", "en")]);
        a.categories = Some(vec!["bookmarks".into()]);
        a.tags = Some(vec!["notes".into(), "sync".into()]);
        let mut diffs: Vec<Difference> = AmoField::ALL.iter().map(|f| diff("en-US", *f)).collect();
        diffs.push(Difference {
            target: Target::Categories,
            expected: String::new(),
            actual: String::new(),
        });
        diffs.push(Difference {
            target: Target::Tags,
            expected: String::new(),
            actual: String::new(),
        });
        let body = build_patch_body(&a, &comparison(diffs)).unwrap();
        let keys: Vec<&str> = body
            .json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        for key in &keys {
            assert!(PATCH_ALLOWED_KEYS.contains(key), "{key}");
        }
        // privacy_policy は別のエンドポイント
        assert!(!keys.contains(&"privacy_policy"));
        assert_eq!(keys.len(), PATCH_ALLOWED_KEYS.len());
        assert_eq!(body.json["categories"], json!(["bookmarks"]));
        assert_eq!(body.json["tags"], json!(["notes", "sync"]));
    }

    #[test]
    fn 禁止の欄は本文のどこにも現れない() {
        let mut a = addon(vec![full_locale("en-US", "en")]);
        a.categories = Some(vec!["bookmarks".into()]);
        a.tags = Some(vec!["notes".into()]);
        let mut diffs: Vec<Difference> = AmoField::ALL.iter().map(|f| diff("en-US", *f)).collect();
        diffs.push(Difference {
            target: Target::Categories,
            expected: String::new(),
            actual: String::new(),
        });
        diffs.push(Difference {
            target: Target::Tags,
            expected: String::new(),
            actual: String::new(),
        });
        diffs.push(Difference {
            target: Target::Icon,
            expected: String::new(),
            actual: String::new(),
        });
        diffs.push(Difference {
            target: Target::ScreenshotCount,
            expected: String::new(),
            actual: String::new(),
        });
        let text = build_patch_body(&a, &comparison(diffs))
            .unwrap()
            .to_json_string();
        for forbidden in [
            "is_disabled",
            "slug",
            "default_locale",
            "requires_payment",
            "is_experimental",
            "contributions_url",
            "developer_comments",
            "release_notes",
            "privacy_policy",
        ] {
            assert!(!text.contains(forbidden), "{forbidden}: {text}");
        }
    }

    #[test]
    fn 画像の差分は本文に入らない() {
        let a = addon(vec![]);
        let c = comparison(vec![
            Difference {
                target: Target::Icon,
                expected: String::new(),
                actual: String::new(),
            },
            Difference {
                target: Target::ScreenshotCount,
                expected: String::new(),
                actual: String::new(),
            },
        ]);
        assert!(build_patch_body(&a, &c).unwrap().is_empty());
    }

    #[test]
    fn 差分が無ければ空の本文() {
        let a = addon(vec![full_locale("en-US", "en")]);
        let body = build_patch_body(&a, &Comparison::default()).unwrap();
        assert!(body.is_empty());
        assert_eq!(body.to_json_string(), "{}");
    }

    #[test]
    fn 比較の結果からそのまま本文を作れる() {
        let snapshot = normalize_addon(&addon_json()).unwrap();
        let mut en = locale("en-US");
        en.name = Some("Renamed".into());
        en.summary = Some("Does a thing.".into()); // 一致
        let mut a = addon(vec![en]);
        a.categories = Some(vec!["bookmarks".into(), "tabs".into()]); // 一致
        let c = compare(&a, &snapshot, None, &RemoteDigests::new());
        let body = build_patch_body(&a, &c).unwrap();
        assert_eq!(body.json, json!({ "name": { "en-US": "Renamed" } }));
    }

    #[test]
    fn 空の値はnullにせず本文を作らない() {
        let mut en = locale("en-US");
        en.name = Some("  ".into());
        let a = addon(vec![en]);
        let e = build_patch_body(&a, &comparison(vec![diff("en-US", AmoField::Name)])).unwrap_err();
        assert_eq!(e, PatchError::BlankValue("name".into()));
        let mut b = addon(vec![]);
        b.tags = Some(vec!["".into()]);
        let e = build_patch_body(
            &b,
            &comparison(vec![Difference {
                target: Target::Tags,
                expected: String::new(),
                actual: String::new(),
            }]),
        )
        .unwrap_err();
        assert_eq!(e, PatchError::BlankValue("tags".into()));
    }

    #[test]
    fn 最終検査は許可リスト外のキーとnullを拒否する() {
        for key in [
            "is_disabled",
            "slug",
            "default_locale",
            "requires_payment",
            "is_experimental",
            "contributions_url",
            "developer_comments",
        ] {
            let body = json!({ key: { "en-US": "x" } });
            assert_eq!(
                validate_patch_body(&body, &PATCH_ALLOWED_KEYS),
                Err(PatchError::ForbiddenKey(key.to_string()))
            );
        }
        assert!(validate_patch_body(&json!({ "name": null }), &PATCH_ALLOWED_KEYS).is_err());
        assert!(
            validate_patch_body(&json!({ "name": { "en-US": null } }), &PATCH_ALLOWED_KEYS)
                .is_err()
        );
        assert!(validate_patch_body(&json!({ "categories": [] }), &PATCH_ALLOWED_KEYS).is_err());
        assert!(validate_patch_body(&json!([]), &PATCH_ALLOWED_KEYS).is_err());
        // privacy_policy はアドオン本体の本文には入れられない
        assert_eq!(
            validate_patch_body(
                &json!({ "privacy_policy": { "en-US": "x" } }),
                &PATCH_ALLOWED_KEYS
            ),
            Err(PatchError::ForbiddenKey("privacy_policy".into()))
        );
    }

    #[test]
    fn プライバシーポリシーは別の本文() {
        let a = addon(vec![full_locale("en-US", "en"), full_locale("ja", "ja")]);
        let c = comparison(vec![
            diff("ja", AmoField::PrivacyPolicy),
            diff("en-US", AmoField::Name),
        ]);
        let body = build_privacy_policy_body(&a, &c).unwrap();
        assert_eq!(
            body.json,
            json!({ "privacy_policy": { "ja": "policy\\-ja" } })
        );
        assert!(
            build_privacy_policy_body(&a, &Comparison::default())
                .unwrap()
                .is_empty()
        );
    }

    fn list_diff(target: Target) -> Difference {
        Difference {
            target,
            expected: String::new(),
            actual: String::new(),
        }
    }

    // ───────── build_patch_body の残りの分岐 ─────────

    #[test]
    fn カテゴリが差分でも正本に書いていなければ入れない() {
        let a = addon(vec![]);
        let body = build_patch_body(&a, &comparison(vec![list_diff(Target::Categories)])).unwrap();
        assert_eq!(body.json, json!({}));
    }

    #[test]
    fn カテゴリとタグは差分になった方だけ入れる() {
        let mut a = addon(vec![]);
        a.categories = Some(vec!["bookmarks".into()]);
        a.tags = Some(vec!["notes".into()]);
        let body = build_patch_body(&a, &comparison(vec![list_diff(Target::Tags)])).unwrap();
        assert_eq!(body.json, json!({ "tags": ["notes"] }));
    }

    #[test]
    fn 差分の欄でも正本にその欄の値が無いロケールは入れない() {
        let mut en = locale("en-US");
        en.summary = Some("summary".into());
        let a = addon(vec![en]);
        // name は正本に無い（差分の対象にならないはずの組が来ても本文に入れない）
        let body = build_patch_body(&a, &comparison(vec![diff("en-US", AmoField::Name)])).unwrap();
        assert_eq!(body.json, json!({}));
    }

    #[test]
    fn 正本に無いロケールの差分は入れない() {
        let a = addon(vec![full_locale("en-US", "en")]);
        let body = build_patch_body(&a, &comparison(vec![diff("ja", AmoField::Name)])).unwrap();
        assert_eq!(body.json, json!({}));
    }

    #[test]
    fn 空のカテゴリの配列は本文を作らない() {
        let mut a = addon(vec![]);
        a.categories = Some(vec![]);
        let e = build_patch_body(&a, &comparison(vec![list_diff(Target::Categories)])).unwrap_err();
        assert_eq!(e, PatchError::BlankValue("categories".into()));
    }

    // ───────── validate_patch_body ─────────

    #[test]
    fn 最終検査は空のオブジェクトの欄を拒否する() {
        assert_eq!(
            validate_patch_body(&json!({ "name": {} }), &PATCH_ALLOWED_KEYS),
            Err(PatchError::BlankValue("name".into()))
        );
    }

    #[test]
    fn 最終検査は空白だけの文字列の値を拒否する() {
        assert_eq!(
            validate_patch_body(&json!({ "name": { "en-US": "  " } }), &PATCH_ALLOWED_KEYS),
            Err(PatchError::BlankValue("name".into()))
        );
        assert_eq!(
            validate_patch_body(&json!({ "tags": ["ok", " "] }), &PATCH_ALLOWED_KEYS),
            Err(PatchError::BlankValue("tags".into()))
        );
    }

    #[test]
    fn 最終検査は文字列でない値を拒否する() {
        assert_eq!(
            validate_patch_body(&json!({ "name": { "en-US": 5 } }), &PATCH_ALLOWED_KEYS),
            Err(PatchError::BlankValue("name".into()))
        );
        assert_eq!(
            validate_patch_body(&json!({ "tags": [1] }), &PATCH_ALLOWED_KEYS),
            Err(PatchError::BlankValue("tags".into()))
        );
    }

    #[test]
    fn 最終検査はロケール別でも配列でもない値を拒否する() {
        assert_eq!(
            validate_patch_body(&json!({ "name": "plain" }), &PATCH_ALLOWED_KEYS),
            Err(PatchError::BlankValue("name".into()))
        );
        assert_eq!(
            validate_patch_body(&json!({ "tags": 3 }), &PATCH_ALLOWED_KEYS),
            Err(PatchError::BlankValue("tags".into()))
        );
    }

    #[test]
    fn 最終検査は許可リストの欄の正しい本文を通す() {
        let body = json!({
            "name": { "en-US": "Name" },
            "categories": ["bookmarks"],
            "tags": ["a", "b"]
        });
        assert_eq!(validate_patch_body(&body, &PATCH_ALLOWED_KEYS), Ok(()));
        assert_eq!(validate_patch_body(&json!({}), &PATCH_ALLOWED_KEYS), Ok(()));
    }

    #[test]
    fn 規約の許可リストはprivacy_policyだけを通す() {
        let body = json!({ "privacy_policy": { "en-US": "x" } });
        assert_eq!(validate_patch_body(&body, &POLICY_ALLOWED_KEYS), Ok(()));
        assert_eq!(
            validate_patch_body(&json!({ "name": { "en-US": "x" } }), &POLICY_ALLOWED_KEYS),
            Err(PatchError::ForbiddenKey("name".into()))
        );
    }

    #[test]
    fn 許可リスト外のキーは値が空でも禁止のキーとして報告する() {
        assert_eq!(
            validate_patch_body(&json!({ "slug": null }), &PATCH_ALLOWED_KEYS),
            Err(PatchError::ForbiddenKey("slug".into()))
        );
    }

    #[test]
    fn 本文がオブジェクトでなければ拒否する() {
        assert_eq!(
            validate_patch_body(&json!("x"), &PATCH_ALLOWED_KEYS),
            Err(PatchError::NotAnObject)
        );
        assert_eq!(
            validate_patch_body(&Value::Null, &PATCH_ALLOWED_KEYS),
            Err(PatchError::NotAnObject)
        );
    }
}
