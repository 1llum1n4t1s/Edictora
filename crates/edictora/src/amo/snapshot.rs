//! AMO API v5 の読み出し応答を、比較できる形へ正規化する（純粋関数。通信はしない）。
//!
//! 実 API で確認した形:
//! - `name`・`summary`・`description` は `{ロケール: 文字列}`。
//! - `homepage`・`support_url` は `{ "url": {ロケール: 文字列}, "outgoing": {ロケール: 文字列} }` で返る。
//!   使うのは `url` 側（`outgoing` は AMO の中継 URL）。値が無いときは null のことがある。
//! - `support_email` は `{ロケール: 文字列}` か null。`developer_comments`・`release_notes` も null になりうる
//!   （比較の対象外なので読まない）。
//! - `categories`・`tags` は文字列の配列。
//! - `previews[]` は `id`・`caption`（`{ロケール: 文字列}` か null）・`image_size`（`[幅, 高さ]`）・`image_url`・`position`。
//! - `GET addons/addon/<id>/eula_policy/` は `{ "eula": null か {ロケール: …}, "privacy_policy": {ロケール: …} }`。
//!   `privacy_policy` は HTML を含みうる。
//!
//! **形が想定外なら [`Incomparable`] で止める**（一致扱いにも、空扱いにもしない）。ロケール内の null は「そのロケールの値が無い」
//! として落とす。比較に使わない欄の形は見ない。

use std::collections::BTreeMap;

use serde_json::Value;

/// ロケール名 → 文字列（値が無いロケールは含めない）
pub type LocalizedText = BTreeMap<String, String>;

/// 正規化したアドオンの読み出し結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddonSnapshot {
    pub slug: String,
    /// `extension`・`statictheme` など
    pub addon_type: String,
    /// `public`・`nominated` など
    pub status: String,
    pub is_disabled: bool,
    /// アドオンの既定ロケール（`en-US` など）
    pub default_locale: String,
    pub name: LocalizedText,
    pub summary: LocalizedText,
    pub description: LocalizedText,
    /// `homepage.url` 側
    pub homepage: LocalizedText,
    /// `support_url.url` 側
    pub support_url: LocalizedText,
    /// null なら空
    pub support_email: LocalizedText,
    pub categories: Vec<String>,
    pub tags: Vec<String>,
    /// `position` の昇順（同じなら `id` の昇順）
    pub previews: Vec<PreviewSnapshot>,
    /// アイコン画像の URL（応答に無ければ None。通常は 64px の縮小版を指すので、比較には [`AddonSnapshot::icon_url_for_width`] を使う）
    pub icon_url: Option<String>,
    /// `icons`（`{"32": URL, "64": URL, "128": URL}`）。幅 → URL。応答に無い・形が違う項目は読み飛ばす
    pub icons: BTreeMap<u32, String>,
}

impl AddonSnapshot {
    /// 幅が `width` のアイコンの URL。`icons` に無ければ `icon_url`（どの寸法かは取得して確かめる）
    pub fn icon_url_for_width(&self, width: u32) -> Option<&str> {
        self.icons
            .get(&width)
            .or(self.icon_url.as_ref())
            .map(String::as_str)
    }
}

/// スクリーンショット（プレビュー）1 枚
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewSnapshot {
    pub id: u64,
    /// null なら空
    pub caption: LocalizedText,
    pub width: u32,
    pub height: u32,
    pub image_url: String,
    pub position: i64,
}

/// `eula_policy/` の応答
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicySnapshot {
    /// null なら空
    pub eula: LocalizedText,
    pub privacy_policy: LocalizedText,
}

/// 比較できない（応答の形が想定と違う）。`path` は応答の中の場所（例 `homepage.url`）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incomparable {
    pub path: String,
    pub problem: Problem,
}

/// 想定外の内容
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// 必要なキーが無い
    Missing,
    /// 型が違う（期待する型の名前）
    WrongType(&'static str),
}

impl std::fmt::Display for Incomparable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.problem {
            Problem::Missing => write!(f, "{}: missing", self.path),
            Problem::WrongType(expected) => write!(f, "{}: expected {expected}", self.path),
        }
    }
}

type Result<T> = std::result::Result<T, Incomparable>;

fn bad(path: &str, problem: Problem) -> Incomparable {
    Incomparable {
        path: path.to_string(),
        problem,
    }
}

fn object<'a>(value: &'a Value, path: &str) -> Result<&'a serde_json::Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| bad(path, Problem::WrongType("object")))
}

fn required<'a>(
    map: &'a serde_json::Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<&'a Value> {
    map.get(key)
        .ok_or_else(|| bad(&join(path, key), Problem::Missing))
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

fn string(map: &serde_json::Map<String, Value>, key: &str, path: &str) -> Result<String> {
    let here = join(path, key);
    required(map, key, path)?
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| bad(&here, Problem::WrongType("string")))
}

/// `{ロケール: 文字列 or null}`。null 全体は空にする
fn localized(value: &Value, path: &str) -> Result<LocalizedText> {
    if value.is_null() {
        return Ok(LocalizedText::new());
    }
    let map = object(value, path)?;
    let mut out = LocalizedText::new();
    for (locale, v) in map {
        match v {
            Value::Null => {}
            Value::String(s) => {
                out.insert(locale.clone(), s.clone());
            }
            _ => return Err(bad(&join(path, locale), Problem::WrongType("string"))),
        }
    }
    Ok(out)
}

/// 必須のキー（無ければ比較不能）の `{ロケール: …}`
fn required_localized(
    map: &serde_json::Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<LocalizedText> {
    localized(required(map, key, path)?, &join(path, key))
}

/// 省略・null がありうる `{url: {…}, outgoing: {…}}` の `url` 側
fn url_side(map: &serde_json::Map<String, Value>, key: &str) -> Result<LocalizedText> {
    let Some(value) = map.get(key) else {
        return Ok(LocalizedText::new());
    };
    if value.is_null() {
        return Ok(LocalizedText::new());
    }
    let inner = object(value, key)?;
    localized(required(inner, "url", key)?, &join(key, "url"))
}

fn string_array(map: &serde_json::Map<String, Value>, key: &str) -> Result<Vec<String>> {
    let array = required(map, key, "")?
        .as_array()
        .ok_or_else(|| bad(key, Problem::WrongType("array of strings")))?;
    array
        .iter()
        .enumerate()
        .map(|(i, v)| {
            v.as_str()
                .map(str::to_string)
                .ok_or_else(|| bad(&format!("{key}[{i}]"), Problem::WrongType("string")))
        })
        .collect()
}

/// アドオン本体（`GET addons/addon/<id>/`）の応答を正規化する
pub fn normalize_addon(json: &Value) -> Result<AddonSnapshot> {
    let root = object(json, "")?;
    let is_disabled = required(root, "is_disabled", "")?
        .as_bool()
        .ok_or_else(|| bad("is_disabled", Problem::WrongType("boolean")))?;

    let previews_value = required(root, "previews", "")?
        .as_array()
        .ok_or_else(|| bad("previews", Problem::WrongType("array")))?;
    let mut previews = previews_value
        .iter()
        .enumerate()
        .map(|(i, v)| normalize_preview(v, &format!("previews[{i}]")))
        .collect::<Result<Vec<_>>>()?;
    previews.sort_by_key(|p| (p.position, p.id));

    let icon_url = match root.get("icon_url") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => return Err(bad("icon_url", Problem::WrongType("string"))),
    };

    // `icons` は比較の補助。形が想定外でも読み飛ばす（`icon_url` に頼る）
    let icons = root
        .get("icons")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .filter_map(|(k, v)| Some((k.parse::<u32>().ok()?, v.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();

    Ok(AddonSnapshot {
        slug: string(root, "slug", "")?,
        addon_type: string(root, "type", "")?,
        status: string(root, "status", "")?,
        is_disabled,
        default_locale: string(root, "default_locale", "")?,
        name: required_localized(root, "name", "")?,
        summary: required_localized(root, "summary", "")?,
        description: required_localized(root, "description", "")?,
        homepage: url_side(root, "homepage")?,
        support_url: url_side(root, "support_url")?,
        support_email: match root.get("support_email") {
            None => LocalizedText::new(),
            Some(v) => localized(v, "support_email")?,
        },
        categories: string_array(root, "categories")?,
        tags: string_array(root, "tags")?,
        previews,
        icon_url,
        icons,
    })
}

fn normalize_preview(value: &Value, path: &str) -> Result<PreviewSnapshot> {
    let map = object(value, path)?;
    let id = required(map, "id", path)?
        .as_u64()
        .ok_or_else(|| bad(&join(path, "id"), Problem::WrongType("unsigned integer")))?;
    let position = required(map, "position", path)?
        .as_i64()
        .ok_or_else(|| bad(&join(path, "position"), Problem::WrongType("integer")))?;
    let size_path = join(path, "image_size");
    let size = required(map, "image_size", path)?
        .as_array()
        .filter(|a| a.len() == 2)
        .ok_or_else(|| bad(&size_path, Problem::WrongType("[width, height]")))?;
    let dimension = |v: &Value| {
        v.as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or_else(|| bad(&size_path, Problem::WrongType("[width, height]")))
    };
    let caption = match map.get("caption") {
        None => LocalizedText::new(),
        Some(v) => localized(v, &join(path, "caption"))?,
    };
    Ok(PreviewSnapshot {
        id,
        caption,
        width: dimension(&size[0])?,
        height: dimension(&size[1])?,
        image_url: string(map, "image_url", path)?,
        position,
    })
}

/// `eula_policy/` の応答を正規化する
pub fn normalize_policy(json: &Value) -> Result<PolicySnapshot> {
    let root = object(json, "")?;
    Ok(PolicySnapshot {
        eula: match root.get("eula") {
            None => LocalizedText::new(),
            Some(v) => localized(v, "eula")?,
        },
        privacy_policy: required_localized(root, "privacy_policy", "")?,
    })
}

#[cfg(test)]
pub(crate) mod fixtures {
    //! 実 API の応答の形に合わせたテスト用の JSON（架空の値だけ。実在の秘密・個人情報は入れない）
    use serde_json::{Value, json};

    pub fn addon_json() -> Value {
        json!({
            "id": 123456,
            "slug": "sample-addon",
            "guid": "{00000000-0000-4000-8000-000000000000}",
            "type": "extension",
            "status": "public",
            "is_disabled": false,
            "default_locale": "en-US",
            "name": { "en-US": "Sample Addon", "ja": "サンプル" },
            "summary": { "en-US": "Does a thing.", "ja": "何かをします。" },
            "description": { "en-US": "Long text.\nSecond line.", "ja": null },
            "homepage": {
                "url": { "en-US": "https://example.com/" },
                "outgoing": { "en-US": "https://outgoing.prod.mozaws.net/v1/abc/https%3A//example.com/" }
            },
            "support_url": null,
            "support_email": null,
            "developer_comments": null,
            "release_notes": null,
            "categories": ["bookmarks", "tabs"],
            "tags": ["notes", "sync"],
            "icon_url": "https://addons.example.test/user-media/addon_icons/123/123456-64.png",
            "icons": {
                "32": "https://addons.example.test/user-media/addon_icons/123/123456-32.png",
                "64": "https://addons.example.test/user-media/addon_icons/123/123456-64.png",
                "128": "https://addons.example.test/user-media/addon_icons/123/123456-128.png"
            },
            "previews": [
                {
                    "id": 22,
                    "caption": { "en-US": "Second" },
                    "image_size": [1280, 800],
                    "image_url": "https://addons.example.test/user-media/previews/full/22.png",
                    "position": 1
                },
                {
                    "id": 11,
                    "caption": null,
                    "image_size": [1280, 800],
                    "image_url": "https://addons.example.test/user-media/previews/full/11.png",
                    "position": 0
                }
            ]
        })
    }

    pub fn policy_json() -> Value {
        json!({
            "eula": null,
            "privacy_policy": { "en-US": "<p>We collect nothing.</p>", "ja": "何も集めません。" }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::*;
    use super::*;
    use serde_json::json;

    #[test]
    fn 実応答の形を正規化する() {
        let s = normalize_addon(&addon_json()).unwrap();
        assert_eq!(s.slug, "sample-addon");
        assert_eq!(
            (s.addon_type.as_str(), s.status.as_str()),
            ("extension", "public")
        );
        assert!(!s.is_disabled);
        assert_eq!(s.default_locale, "en-US");
        assert_eq!(s.name["ja"], "サンプル");
        // ロケール内の null は値なし
        assert_eq!(s.description.len(), 1);
        assert_eq!(s.homepage["en-US"], "https://example.com/");
        assert!(s.support_url.is_empty() && s.support_email.is_empty());
        assert_eq!(s.categories, ["bookmarks", "tabs"]);
        assert_eq!(s.tags, ["notes", "sync"]);
        assert!(s.icon_url.as_deref().unwrap().ends_with("123456-64.png"));
        // 寸法に合うアイコンを選べる。無い寸法は icon_url に頼る
        assert!(
            s.icon_url_for_width(128)
                .unwrap()
                .ends_with("123456-128.png")
        );
        assert!(
            s.icon_url_for_width(256)
                .unwrap()
                .ends_with("123456-64.png")
        );
    }

    #[test]
    fn プレビューはpositionの昇順で幅と高さを持つ() {
        let s = normalize_addon(&addon_json()).unwrap();
        assert_eq!(
            s.previews.iter().map(|p| p.id).collect::<Vec<_>>(),
            [11, 22]
        );
        assert_eq!((s.previews[0].width, s.previews[0].height), (1280, 800));
        assert!(s.previews[0].caption.is_empty());
        assert_eq!(s.previews[1].caption["en-US"], "Second");
    }

    #[test]
    fn homepageのurlがnullなら空() {
        let mut j = addon_json();
        j["homepage"] = json!({ "url": null, "outgoing": null });
        assert!(normalize_addon(&j).unwrap().homepage.is_empty());
        j["homepage"] = Value::Null;
        assert!(normalize_addon(&j).unwrap().homepage.is_empty());
    }

    #[test]
    fn 想定外の形は比較不能で止める() {
        let cases: [(&str, Value, &str); 9] = [
            ("name", json!("plain"), "name"),
            ("name", json!({ "en-US": 5 }), "name.en-US"),
            ("homepage", json!({ "outgoing": {} }), "homepage.url"),
            ("homepage", json!("https://example.com/"), "homepage"),
            (
                "categories",
                json!({ "firefox": ["bookmarks"] }),
                "categories",
            ),
            ("tags", json!(["ok", 1]), "tags[1]"),
            ("is_disabled", json!("no"), "is_disabled"),
            (
                "previews",
                json!([{ "id": 1, "position": 0, "image_size": [0, 5], "image_url": "u" }]),
                "previews[0].image_size",
            ),
            ("support_email", json!(["a@b.c"]), "support_email"),
        ];
        for (key, value, path) in cases {
            let mut j = addon_json();
            j[key] = value;
            let e = normalize_addon(&j).unwrap_err();
            assert_eq!(e.path, path, "{key}");
        }
    }

    #[test]
    fn 必須のキーが無ければ比較不能() {
        for key in [
            "slug",
            "type",
            "status",
            "is_disabled",
            "default_locale",
            "name",
            "summary",
            "description",
            "categories",
            "tags",
            "previews",
        ] {
            let mut j = addon_json();
            j.as_object_mut().unwrap().remove(key);
            let e = normalize_addon(&j).unwrap_err();
            assert_eq!((e.path.as_str(), e.problem), (key, Problem::Missing));
        }
    }

    #[test]
    fn プレビューの画像urlが無ければ比較不能() {
        let mut j = addon_json();
        j["previews"][0]
            .as_object_mut()
            .unwrap()
            .remove("image_url");
        let e = normalize_addon(&j).unwrap_err();
        assert_eq!(e.path, "previews[0].image_url");
    }

    #[test]
    fn 応答がオブジェクトでなければ比較不能() {
        assert!(normalize_addon(&json!([])).is_err());
        assert!(normalize_policy(&json!(null)).is_err());
    }

    #[test]
    fn 規約の応答を正規化する_eulaはnullで空() {
        let p = normalize_policy(&policy_json()).unwrap();
        assert!(p.eula.is_empty());
        assert_eq!(p.privacy_policy["en-US"], "<p>We collect nothing.</p>");
        assert_eq!(p.privacy_policy["ja"], "何も集めません。");
    }

    #[test]
    fn 規約にprivacy_policyが無ければ比較不能() {
        let e = normalize_policy(&json!({ "eula": null })).unwrap_err();
        assert_eq!(e.path, "privacy_policy");
        let e = normalize_policy(&json!({ "eula": null, "privacy_policy": ["x"] })).unwrap_err();
        assert_eq!(e.path, "privacy_policy");
    }

    #[test]
    fn 規約のeulaがロケールの値を持つ() {
        let p = normalize_policy(&json!({ "eula": { "en-US": "terms" }, "privacy_policy": null }))
            .unwrap();
        assert_eq!(p.eula["en-US"], "terms");
        assert!(p.privacy_policy.is_empty());
    }
}
