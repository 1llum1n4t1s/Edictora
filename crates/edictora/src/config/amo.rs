//! 設定の `amoAddons`（Firefox アドオン = AMO の掲載情報の正本）の読込。
//!
//! 設定ファイルの一番上に `amoAddons[]` を足す独立型で、既存の `items[]`（Chrome Web Store）とは別。
//! 書いたキーだけが対象（書いていないロケール・欄は読み出し・比較・書き換えのどれにも使わない。ロケールを削除もしない）。
//! ここでは形・長さ・パスの実在までを見る（Chrome の `items` と同じく、ファイルの中身の読み出しは対象にしたときの手順で行う）。
//!
//! ```json
//! "amoAddons": [
//!   {
//!     "addon": "my-addon",                // slug・GUID・数値 id
//!     "baseDir": ".",                     // 任意。相対パスの基準（既定は設定ファイルの場所）
//!     "locales": {                        // キーは AMO のロケール名（en-US・ja・pt-BR …）
//!       "en-US": {
//!         "name": "My Addon",             // 50 文字まで（下の取り出し元の形でも書ける）
//!         "summary": { "file": "store/en.md", "sectionStart": "^# Summary", "sectionEnd": "^# " }, // 250 文字まで
//!         "description": { "file": "store/en.md", "sectionStart": "^# Description", "sectionEnd": "^# " },
//!         "homepage": "https://example.com/",
//!         "supportUrl": "https://example.com/support",
//!         "supportEmail": "support@example.com",
//!         "privacyPolicy": { "file": "PRIVACY.md" }
//!       }
//!     },
//!     "categories": ["bookmarks"],        // 平らな文字列配列
//!     "tags": ["notes"],
//!     "screenshots": [ { "file": "shots/1.png", "caption": { "en-US": "Main view" } } ],
//!     "icon": "icons/icon-128.png"
//!   }
//! ]
//! ```
//!
//! - **値が `""`（空白だけも）の欄は誤り**（終了コード 2）。Chrome の `items` の URL 欄のように「空欄が正本」にはしない
//!   （API へ null を送る＝欄の削除を、この設定からは起こさない）。管理しない欄はキーごと書かない。
//!   既定ロケール（`default_locale`）の `name`・`summary` を空にする設定も、これで必ず止まる（既定ロケールは API を
//!   読むまで分からないが、どのロケールでも空は誤りなので設定の読込で十分。書き込み前の組み立て（`amo::patch`）でも
//!   空の値を拒否する）。
//! - `description`・`privacyPolicy` は Chrome の `items` の説明と同じ `file` / `sectionStart` / `sectionEnd`（`TextSource`）。
//!   `name`・`summary` は文字列か同じ `TextSource`。ファイルから取り出した値の空・文字数の検査は、中身を読む
//!   `amo::expected` で行う（通信の前）。
//! - `caption` は文字列（既定ロケールの説明）か、ロケール名をキーにしたオブジェクト。

use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::de::value::MapAccessDeserializer;
use serde::de::{MapAccess, Visitor};

use super::{
    TextSource, TextSourceDto, check_http_url, check_locale_entry, expand, resolve_under, section,
};
use crate::dashboard::urls;
use crate::error::{Error, Result};
use crate::util::is_blank;
use crate::{tr, trs};

/// `name` の最大文字数（AMO の制限）
pub const MAX_NAME_CHARS: usize = 50;
/// `summary` の最大文字数（AMO の制限）
pub const MAX_SUMMARY_CHARS: usize = 250;
/// アドオンの指定（slug・GUID・数値 id）の最大文字数
const MAX_ADDON_CHARS: usize = 255;

// ───────── 検証済みの設定 ─────────

/// アドオン 1 件の設定（検証済み）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmoAddonConfig {
    /// slug・GUID・数値 id（trim 済み）
    pub addon: String,
    /// 相対パスの基準（絶対パス）
    pub base_directory: PathBuf,
    /// ロケールごとの正本（書いた順）。書いていなければ空
    pub locales: Vec<AmoLocaleConfig>,
    /// カテゴリ（平らな文字列。書いていなければ None）
    pub categories: Option<Vec<String>>,
    /// タグ（書いていなければ None）
    pub tags: Option<Vec<String>>,
    /// スクリーンショット（書いた順。書いていなければ None）
    pub screenshots: Option<Vec<AmoScreenshotConfig>>,
    /// アイコンの画像ファイル（絶対パス。書いていなければ None）
    pub icon: Option<PathBuf>,
}

/// ロケール 1 件の正本（検証済み。書いた欄だけ Some）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmoLocaleConfig {
    /// AMO のロケール名（`en-US`・`ja` など。区切りは「-」に正規化済み。大文字小文字は書いたまま）
    pub code: String,
    pub name: Option<AmoText>,
    pub summary: Option<AmoText>,
    pub description: Option<TextSource>,
    pub homepage: Option<String>,
    pub support_url: Option<String>,
    pub support_email: Option<String>,
    pub privacy_policy: Option<TextSource>,
}

/// `name`・`summary` の正本
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AmoText {
    /// 設定に書いた文字列（trim・文字数は検査済み）
    Literal(String),
    /// ファイルからの取り出し元（中身の検査は期待値を作るとき）
    Source(TextSource),
}

/// スクリーンショット 1 枚（検証済み）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmoScreenshotConfig {
    /// 画像ファイル（絶対パス）
    pub file: PathBuf,
    /// キャプション（書いていなければ None）
    pub caption: Option<AmoCaption>,
}

/// キャプションの書き方
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AmoCaption {
    /// 文字列 1 つ（アドオンの既定ロケールのキャプション）
    Default(String),
    /// ロケール名 → キャプション（書いた順）
    Localized(Vec<(String, String)>),
}

// ───────── 設定ファイルをそのまま写した入力用の型 ─────────

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct AmoAddonDto {
    addon: Option<String>,
    base_dir: Option<String>,
    locales: Option<OrderedAmoLocales>,
    categories: Option<Vec<String>>,
    tags: Option<Vec<String>>,
    screenshots: Option<Vec<AmoScreenshotDto>>,
    icon: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct AmoLocaleDto {
    name: Option<AmoTextDto>,
    summary: Option<AmoTextDto>,
    description: Option<TextSourceDto>,
    homepage: Option<String>,
    support_url: Option<String>,
    support_email: Option<String>,
    privacy_policy: Option<TextSourceDto>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct AmoScreenshotDto {
    file: Option<String>,
    caption: Option<AmoCaptionDto>,
}

/// 文字列か `{ file, sectionStart, sectionEnd }`
#[derive(Debug)]
enum AmoTextDto {
    Text(String),
    Source(TextSourceDto),
}

// `untagged` の derive だと、キーの書き間違いが「どの形にも当てはまらない」になるので自前で読む
impl<'de> Deserialize<'de> for AmoTextDto {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = AmoTextDto;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str(r#""…" | { "file", "sectionStart", "sectionEnd" }"#)
            }
            fn visit_str<E: serde::de::Error>(
                self,
                value: &str,
            ) -> std::result::Result<Self::Value, E> {
                Ok(AmoTextDto::Text(value.to_string()))
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                TextSourceDto::deserialize(MapAccessDeserializer::new(map)).map(AmoTextDto::Source)
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum AmoCaptionDto {
    Text(String),
    Localized(OrderedCaptions),
}

/// 書いた順を保つ `locales`（serde_json の Map は既定でキー順に並べ替えるため、自前で読む）
#[derive(Debug)]
struct OrderedAmoLocales(Vec<(String, Option<AmoLocaleDto>)>);

impl<'de> Deserialize<'de> for OrderedAmoLocales {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = OrderedAmoLocales;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str(trs!("config.an_object_keyed_by_locale_code"))
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut entries = Vec::new();
                while let Some((k, v)) = map.next_entry::<String, Option<AmoLocaleDto>>()? {
                    entries.push((k, v));
                }
                Ok(OrderedAmoLocales(entries))
            }
        }
        deserializer.deserialize_map(V)
    }
}

/// 書いた順を保つ `caption`（ロケール名 → 文字列）
#[derive(Debug)]
struct OrderedCaptions(Vec<(String, Option<String>)>);

impl<'de> Deserialize<'de> for OrderedCaptions {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = OrderedCaptions;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str(trs!("config.an_object_keyed_by_locale_code"))
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut entries = Vec::new();
                while let Some((k, v)) = map.next_entry::<String, Option<String>>()? {
                    entries.push((k, v));
                }
                Ok(OrderedCaptions(entries))
            }
        }
        deserializer.deserialize_map(V)
    }
}

// ───────── 読込 ─────────

/// `amoAddons` 全体を検証して作る（同じアドオンの重複は大文字小文字を無視して誤り）
pub(super) fn parse_amo_addons(
    dtos: Vec<AmoAddonDto>,
    config_dir: &Path,
) -> Result<Vec<AmoAddonConfig>> {
    let mut addons = Vec::new();
    let mut seen = HashSet::new();
    for (i, dto) in dtos.into_iter().enumerate() {
        let index = i + 1;
        let addon = parse_addon(dto, index, config_dir)?;
        if !seen.insert(addon.addon.to_lowercase()) {
            return Err(Error::Config(tr!(
                "amo.config_duplicate_addon",
                place = format!("amoAddons[{index}]"),
                value = addon.addon
            )));
        }
        addons.push(addon);
    }
    Ok(addons)
}

/// アドオンの指定（slug・GUID・数値 id）の形式か。空白・制御文字・URL の区切りを含めない
pub fn is_valid_addon_ref(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_ADDON_CHARS
        && value.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'@' | b'{' | b'}')
        })
}

fn parse_addon(dto: AmoAddonDto, index: usize, config_dir: &Path) -> Result<AmoAddonConfig> {
    let mut place = format!("amoAddons[{index}]");
    let addon = dto.addon.as_deref().map(str::trim).unwrap_or_default();
    if !is_valid_addon_ref(addon) {
        return Err(Error::Config(tr!(
            "amo.config_addon_is_invalid",
            place = place,
            value = dto.addon.as_deref().unwrap_or(trs!("config.not_set"))
        )));
    }
    let addon = addon.to_string();
    place = format!("{place} ({addon})");

    let base_dir = if is_blank(dto.base_dir.as_deref()) {
        config_dir.to_path_buf()
    } else {
        resolve_under(config_dir, dto.base_dir.as_deref())
    };
    if !base_dir.is_dir() {
        return Err(Error::Config(tr!(
            "config.basedir_does_not_exist",
            base_dir = base_dir.display(),
            place = place
        )));
    }

    let mut locales = Vec::new();
    if let Some(OrderedAmoLocales(entries)) = dto.locales {
        let mut seen_codes: HashSet<String> = HashSet::new();
        for (raw_code, locale_dto) in entries {
            let (code, locale_dto) =
                check_locale_entry(&raw_code, locale_dto, &mut seen_codes, &place)?;
            let here = format!("{place}.{code}");
            locales.push(parse_locale(locale_dto, &code, &here, &base_dir)?);
        }
    }

    let categories = match dto.categories {
        Some(list) => Some(parse_string_list(list, "categories", &place)?),
        None => None,
    };
    let tags = match dto.tags {
        Some(list) => Some(parse_string_list(list, "tags", &place)?),
        None => None,
    };
    let screenshots = match dto.screenshots {
        Some(list) => Some(parse_screenshots(list, &place, &base_dir)?),
        None => None,
    };
    let icon = match dto.icon.as_deref() {
        Some(value) => Some(existing_file(value, "icon", &place, &base_dir)?),
        None => None,
    };

    if locales.is_empty()
        && categories.is_none()
        && tags.is_none()
        && screenshots.is_none()
        && icon.is_none()
    {
        return Err(Error::Config(tr!(
            "amo.config_nothing_to_manage",
            place = place
        )));
    }
    Ok(AmoAddonConfig {
        addon,
        base_directory: base_dir,
        locales,
        categories,
        tags,
        screenshots,
        icon,
    })
}

fn parse_locale(
    dto: AmoLocaleDto,
    code: &str,
    place: &str,
    base_dir: &Path,
) -> Result<AmoLocaleConfig> {
    let name = amo_text(dto.name, "name", place, MAX_NAME_CHARS, base_dir)?;
    let summary = amo_text(dto.summary, "summary", place, MAX_SUMMARY_CHARS, base_dir)?;
    let description = text_source(dto.description, "description", place, base_dir)?;
    let privacy_policy = text_source(dto.privacy_policy, "privacyPolicy", place, base_dir)?;
    let homepage = url_value(dto.homepage, "homepage", place)?;
    let support_url = url_value(dto.support_url, "supportUrl", place)?;
    let support_email = match text_value(dto.support_email, "supportEmail", place, None)? {
        Some(email) if !urls::is_valid_account_email(&email) => {
            return Err(Error::Config(tr!(
                "amo.config_invalid_email",
                place = place,
                value = email
            )));
        }
        other => other,
    };
    if name.is_none()
        && summary.is_none()
        && description.is_none()
        && homepage.is_none()
        && support_url.is_none()
        && support_email.is_none()
        && privacy_policy.is_none()
    {
        return Err(Error::Config(tr!(
            "amo.config_locale_needs_a_field",
            place = place
        )));
    }
    Ok(AmoLocaleConfig {
        code: code.to_string(),
        name,
        summary,
        description,
        homepage,
        support_url,
        support_email,
        privacy_policy,
    })
}

/// 文字列の欄。`""`（空白だけ）は誤り。trim 後の値を返す。`max_chars` を超えたら誤り
fn text_value(
    value: Option<String>,
    key: &str,
    place: &str,
    max_chars: Option<usize>,
) -> Result<Option<String>> {
    value
        .map(|value| check_text(&value, key, place, max_chars))
        .transpose()
}

/// 文字列の欄の値の検査（空は誤り。`max_chars` を超えたら誤り）。戻り値は trim 後の値。
/// ファイルから取り出した `name`・`summary` にも同じ検査を使う
pub(crate) fn check_text(
    value: &str,
    key: &str,
    place: &str,
    max_chars: Option<usize>,
) -> Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(empty_error(place, key));
    }
    if let Some(max) = max_chars
        && trimmed.chars().count() > max
    {
        return Err(Error::Config(tr!(
            "amo.config_value_is_too_long",
            place = place,
            key = key,
            max = max
        )));
    }
    Ok(trimmed.to_string())
}

/// `name`・`summary`（文字列か取り出し元）
fn amo_text(
    dto: Option<AmoTextDto>,
    key: &str,
    place: &str,
    max_chars: usize,
    base_dir: &Path,
) -> Result<Option<AmoText>> {
    Ok(match dto {
        None => None,
        Some(AmoTextDto::Text(value)) => Some(AmoText::Literal(check_text(
            &value,
            key,
            place,
            Some(max_chars),
        )?)),
        Some(AmoTextDto::Source(source)) => {
            text_source(Some(source), key, place, base_dir)?.map(AmoText::Source)
        }
    })
}

fn url_value(value: Option<String>, key: &str, place: &str) -> Result<Option<String>> {
    match text_value(value, key, place, None)? {
        // check_http_url は空を許す共通検査だが、ここでは空を上で弾いてある
        Some(v) => Ok(Some(check_http_url(&v, key, place)?)),
        None => Ok(None),
    }
}

fn empty_error(place: &str, key: &str) -> Error {
    Error::Config(tr!(
        "amo.config_value_must_not_be_empty",
        place = place,
        key = key
    ))
}

/// 説明文の取り出し元（`file` は必須、`sectionStart`・`sectionEnd` は組）。ファイルの実在まで確かめる
fn text_source(
    dto: Option<TextSourceDto>,
    key: &str,
    place: &str,
    base_dir: &Path,
) -> Result<Option<TextSource>> {
    let Some(d) = dto else { return Ok(None) };
    if is_blank(d.file.as_deref()) {
        return Err(Error::Config(tr!(
            "amo.config_text_source_needs_file",
            place = place,
            key = key
        )));
    }
    if d.section_start.is_none() != d.section_end.is_none() {
        return Err(Error::Config(tr!(
            "amo.config_text_source_needs_both_sections",
            place = place,
            key = key
        )));
    }
    if let Some(p) = &d.section_start {
        section::validate_pattern(p, &format!("{place}.{key}.sectionStart"))?;
    }
    if let Some(p) = &d.section_end {
        section::validate_pattern(p, &format!("{place}.{key}.sectionEnd"))?;
    }
    let file = resolve_under(base_dir, d.file.as_deref());
    if !file.is_file() {
        return Err(Error::Config(tr!(
            "amo.config_file_not_found",
            place = place,
            key = key,
            path = file.display()
        )));
    }
    Ok(Some(TextSource {
        file_path: file,
        section_start: d.section_start,
        section_end: d.section_end,
    }))
}

/// 文字列の配列（categories・tags）。空の配列・空の要素・重複は誤り
fn parse_string_list(list: Vec<String>, key: &str, place: &str) -> Result<Vec<String>> {
    if list.is_empty() {
        return Err(Error::Config(tr!(
            "amo.config_list_is_empty",
            place = place,
            key = key
        )));
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for value in list {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(empty_error(place, key));
        }
        if !seen.insert(trimmed.to_lowercase()) {
            return Err(Error::Config(tr!(
                "amo.config_duplicate_entry",
                place = place,
                key = key,
                value = trimmed
            )));
        }
        out.push(trimmed.to_string());
    }
    Ok(out)
}

fn parse_screenshots(
    list: Vec<AmoScreenshotDto>,
    place: &str,
    base_dir: &Path,
) -> Result<Vec<AmoScreenshotConfig>> {
    if list.is_empty() {
        return Err(Error::Config(tr!(
            "amo.config_list_is_empty",
            place = place,
            key = "screenshots"
        )));
    }
    let mut out = Vec::new();
    for (i, dto) in list.into_iter().enumerate() {
        let here = format!("{place}.screenshots[{}]", i + 1);
        let Some(file) = dto.file.as_deref() else {
            return Err(Error::Config(tr!(
                "amo.config_text_source_needs_file",
                place = here,
                key = "file"
            )));
        };
        let file = existing_file(file, "file", &here, base_dir)?;
        let caption = match dto.caption {
            None => None,
            Some(AmoCaptionDto::Text(text)) => Some(AmoCaption::Default(
                text_value(Some(text), "caption", &here, None)?.expect("Some を渡した"),
            )),
            Some(AmoCaptionDto::Localized(OrderedCaptions(entries))) => {
                if entries.is_empty() {
                    return Err(Error::Config(tr!(
                        "amo.config_list_is_empty",
                        place = here,
                        key = "caption"
                    )));
                }
                let mut seen: HashSet<String> = HashSet::new();
                let mut captions = Vec::new();
                for (raw_code, text) in entries {
                    let (code, text) =
                        check_locale_entry(&raw_code, text, &mut seen, &format!("{here}.caption"))?;
                    let text = text_value(Some(text), &format!("caption.{code}"), &here, None)?
                        .expect("Some を渡した");
                    captions.push((code, text));
                }
                Some(AmoCaption::Localized(captions))
            }
        };
        out.push(AmoScreenshotConfig { file, caption });
    }
    Ok(out)
}

/// パスの指定（空は誤り）を、基準からの絶対パスにして実在を確かめる
fn existing_file(value: &str, key: &str, place: &str, base_dir: &Path) -> Result<PathBuf> {
    if expand(Some(value)).is_none() {
        return Err(empty_error(place, key));
    }
    let file = resolve_under(base_dir, Some(value));
    if !file.is_file() {
        return Err(Error::Config(tr!(
            "amo.config_file_not_found",
            place = place,
            key = key,
            path = file.display()
        )));
    }
    Ok(file)
}
