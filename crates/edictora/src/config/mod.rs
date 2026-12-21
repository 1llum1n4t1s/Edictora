//! 設定ファイル（config.json）の読込と検証（C# の `ConfigLoader` / `EdictoraConfig` / `ConfigFileModels`）。
//!
//! ブラウザを開く前に、設定の誤りをすべてここで検出して止める（途中まで書き換えてから設定ミスに気づく事態を避ける）。
//! 未知のキーはエラーにする。綴り間違いの欄が黙って「対象外」になり、更新漏れに気づけなくなるのを防ぐため。
//!
//! JSON の読み方は C# 版（System.Text.Json）に合わせる:
//! - キー名は camelCase・大文字小文字を区別する
//! - コメント（`//`・`/* */`）と末尾カンマを許す（人が手で書く設定なので）
//! - `locales` は書いた順を保つ（push の処理順と出力の順番が変わらないように）
//! - 「キーがない（null）」と「空文字」を区別する。URL 欄はキーなし＝対象外、`""`＝空欄が正本

pub mod amo;
pub mod images;
pub mod privacy;
pub mod section;

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;
use serde::de::{MapAccess, Visitor};

use crate::app_paths::AppPaths;
use crate::dashboard::urls;
use crate::error::{Error, Result};
use crate::listing::ListingField;
use crate::listing::visibility::Visibility;
use crate::redirect;
use crate::util::{
    expand_env, is_blank, parse_absolute_url, read_text_file,
    strip_json_comments_and_trailing_commas,
};
use crate::{tr, trs};
pub use amo::AmoAddonConfig;
pub use images::ImagesConfig;
pub use privacy::PrivacyConfig;

// ───────── 検証済みの設定 ─────────

/// 検証済みの設定
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdictoraConfig {
    /// 読み込んだ設定ファイルの絶対パス（存在しない場合は想定パス）
    pub source_path: PathBuf,
    /// Chrome プロファイルの絶対パス
    pub profile_directory: PathBuf,
    /// chrome.exe の指定（None なら自動検出）
    pub chrome_path: Option<PathBuf>,
    /// CWS で使う Google アカウントのメールアドレス（任意。trim 済み・形式検証済み）。
    /// 指定すると入口の URL に `authuser` を付け、画面のアカウントと照合する
    pub google_account: Option<String>,
    /// 対象アイテム
    pub items: Vec<ItemConfig>,
    /// Firefox アドオン（AMO）の正本。`items`（Chrome Web Store）とは独立で、書いていなければ空
    pub amo_addons: Vec<AmoAddonConfig>,
}

impl EdictoraConfig {
    /// アイテム ID で検索する（大文字小文字は区別しない）
    pub fn find_item(&self, item_id: &str) -> Option<&ItemConfig> {
        self.items
            .iter()
            .find(|i| i.item_id.eq_ignore_ascii_case(item_id))
    }
}

/// アイテム 1 件の設定（検証済み）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemConfig {
    /// 32 文字のアイテム ID（小文字）
    pub item_id: String,
    /// 表示名（未指定ならアイテム ID）
    pub display_name: String,
    /// 相対パスの基準（絶対パス）
    pub base_directory: PathBuf,
    /// ロケールごとの正本（設定ファイルに書いた順）。`images` だけを使うアイテムでは空になりうる
    pub locales: Vec<LocaleConfig>,
    /// カテゴリの正本（`listing::category::CATEGORIES` のキー。全言語共通。書いていなければ対象外）
    pub category: Option<String>,
    /// 「言語」欄の正本（一覧の `data-value`。`_locales` の無いアイテム用。書いていなければ対象外）
    pub language: Option<String>,
    /// 「配布」タブの公開設定の正本（公開・限定公開。書いていなければ対象外）
    pub visibility: Option<Visibility>,
    /// 掲載画像の正本（`images` を書いたアイテムだけ。書いていなければ画像は対象外）
    pub images: Option<ImagesConfig>,
    /// 「プライバシー」タブの正本（`privacy` を書いたアイテムだけ。書いていなければ対象外）
    pub privacy: Option<PrivacyConfig>,
}

/// ロケール 1 件の正本（検証済み）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocaleConfig {
    /// ロケールコード（例: ja, en, pt-BR）。区切りは「-」に正規化済み
    pub code: String,
    /// 説明欄の取り出し元（None なら説明欄は対象外）
    pub description: Option<TextSource>,
    /// URL 欄の正本（キーがない欄は対象外。空文字は「空欄が正本」）
    pub urls: BTreeMap<ListingField, String>,
}

impl LocaleConfig {
    /// このロケールで対象にする欄（表示順）
    pub fn fields(&self) -> Vec<ListingField> {
        ListingField::ALL
            .into_iter()
            .filter(|f| {
                if *f == ListingField::Description {
                    self.description.is_some()
                } else {
                    self.urls.contains_key(f)
                }
            })
            .collect()
    }
}

/// 説明文の取り出し元（検証済み）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextSource {
    /// ファイルの絶対パス
    pub file_path: PathBuf,
    /// 開始見出し行の正規表現（None ならファイル全体）
    pub section_start: Option<String>,
    /// 終端見出し行の正規表現（None ならファイル全体）
    pub section_end: Option<String>,
}

// ───────── 設定ファイルをそのまま写した入力用の型 ─────────

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ConfigFileDto {
    /// Chrome プロファイルの場所（任意。相対パスは設定ファイルの場所が基準）
    profile_dir: Option<String>,
    /// chrome.exe の場所（任意。省略時は自動検出）
    chrome_path: Option<String>,
    /// CWS で使う Google アカウントのメールアドレス（任意。複数アカウントでログインしているプロファイル向け）
    google_account: Option<String>,
    /// 対象アイテムの一覧
    items: Option<Vec<ItemConfigDto>>,
    /// Firefox アドオン（AMO）の正本の一覧（任意。`items` とは独立）
    amo_addons: Option<Vec<amo::AmoAddonDto>>,
    /// インストーラーの MCP 直接登録の方針（任意。`auto` / `direct` / `off`、既定 `auto`）。
    /// 値を使うのはインストーラー側（寛容な読み取り）。通常の読み込みでは検証だけを行う
    #[serde(rename = "mcpRegistration")]
    #[allow(dead_code)]
    mcp_registration: Option<McpRegistrationDto>,
}

/// `mcpRegistration` の値（検証用。これ以外の値は設定ファイルの読み込みエラー）
#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum McpRegistrationDto {
    Auto,
    Direct,
    Off,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ItemConfigDto {
    /// CWS のアイテム ID（32 文字）
    item_id: Option<String>,
    /// 表示名（任意）
    name: Option<String>,
    /// 相対パスの基準（任意。相対なら設定ファイルの場所が基準）
    base_dir: Option<String>,
    /// ロケールコード → そのロケールの正本（書いた順を保つ）
    locales: Option<OrderedLocales>,
    /// カテゴリ（任意。全言語共通の小文字のキー。例 `productivity`）
    category: Option<String>,
    /// 「言語」欄（任意。`_locales` の無いアイテム用。例 `ja`・`en_US`）
    language: Option<String>,
    /// 公開設定（任意。`public` か `unlisted`）
    visibility: Option<String>,
    /// 掲載画像の正本（任意。書いたスロットだけが対象）
    images: Option<images::ImagesDto>,
    /// 「プライバシー」タブの正本（任意。書いた欄だけが対象）
    privacy: Option<privacy::PrivacyDto>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct LocaleConfigDto {
    description: Option<TextSourceDto>,
    homepage_url: Option<String>,
    support_url: Option<String>,
    official_url: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct TextSourceDto {
    /// ファイルのパス（相対なら baseDir が基準）
    file: Option<String>,
    /// 区間の開始見出し行の正規表現（任意。sectionEnd と組で指定）
    section_start: Option<String>,
    /// 区間の終端見出し行の正規表現（任意。sectionStart と組で指定）
    section_end: Option<String>,
}

/// 書いた順を保つ `locales`（serde_json の Map は既定でキー順に並べ替えるため、自前で読む）
#[derive(Debug)]
struct OrderedLocales(Vec<(String, Option<LocaleConfigDto>)>);

impl<'de> Deserialize<'de> for OrderedLocales {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        // 期待する形の文は serde のエラー文に入り、利用者に見えるので表示言語に合わせる
        deserialize_ordered(deserializer, || {
            trs!("config.an_object_keyed_by_locale_code")
        })
        .map(OrderedLocales)
    }
}

/// 「キー → 値（null 可）」のオブジェクトを、書いた順のまま読む（`Ordered*` の共通の読み方）。
///
/// serde_json の Map は既定でキー順に並べ替えるため、自前の Visitor で順に集める。
/// `expecting` は型が合わないときのエラー文に入る「期待する形」の説明。表示言語に合わせて呼び出し側が作る
/// （翻訳キーの文字列は、翻訳の検査がソースから拾えるよう、呼び出し側のリテラルに残す）
pub(super) fn deserialize_ordered<'de, D, T>(
    deserializer: D,
    expecting: fn() -> &'static str,
) -> std::result::Result<Vec<(String, Option<T>)>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct V<T> {
        expecting: fn() -> &'static str,
        entry: std::marker::PhantomData<T>,
    }
    impl<'de, T: Deserialize<'de>> Visitor<'de> for V<T> {
        type Value = Vec<(String, Option<T>)>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str((self.expecting)())
        }
        fn visit_map<A: MapAccess<'de>>(
            self,
            mut map: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut entries = Vec::new();
            while let Some((k, v)) = map.next_entry::<String, Option<T>>()? {
                entries.push((k, v));
            }
            Ok(entries)
        }
    }
    deserializer.deserialize_map(V {
        expecting,
        entry: std::marker::PhantomData,
    })
}

// ───────── 読込 ─────────

/// 設定を読み込む。
///
/// - `config_path`: 設定ファイルのパス（None なら既定の `%APPDATA%\Edictora\config.json`）
/// - `profile_override`: CLI の `--profile` 指定（設定ファイルより優先。相対パスはカレントディレクトリ基準）
/// - `chrome_override`: CLI の `--chrome` 指定（設定ファイルより優先）
/// - `require_file`: true なら設定ファイルが無いときにエラー。false なら空の設定で続行（login 用）
pub fn load(
    config_path: Option<&str>,
    profile_override: Option<&str>,
    chrome_override: Option<&str>,
    require_file: bool,
    paths: &AppPaths,
) -> Result<EdictoraConfig> {
    let explicit = expand(config_path).map(PathBuf::from);
    let is_default = explicit.is_none();
    let raw = explicit.unwrap_or_else(|| paths.default_config_path());
    let path = full_path(&raw);
    if !path.is_file() {
        if require_file {
            let mut message = tr!(
                "config.config_file_not_found_create_one_using",
                path = path.display()
            );
            // 既定の場所に無いときだけ、アプリ専用領域（MSIX パッケージ内のアプリが作った側）に取り残された
            // 設定が無いかを読み取りだけで探し、あれば候補を添える（自動では読み込まない・移さない）
            if is_default
                && let Some(root) = &paths.packages_root
                && let Some(hint) = redirect::package_config_hint(
                    &redirect::find_package_configs(root, &path),
                    &path,
                )
            {
                message.push('\n');
                message.push_str(&hint);
            }
            return Err(Error::Config(message));
        }
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        return Ok(EdictoraConfig {
            profile_directory: resolve_profile(profile_override, None, &dir, paths),
            chrome_path: expand(chrome_override).map(PathBuf::from),
            google_account: None,
            source_path: path,
            items: Vec::new(),
            amo_addons: Vec::new(),
        });
    }

    let json = read_text_file(&path).map_err(|e| {
        Error::Config(tr!(
            "config.cannot_read_the_config_file",
            path = path.display(),
            error = e
        ))
    })?;
    parse(&json, &path, profile_override, chrome_override, paths)
}

/// JSON 文字列から設定を作る（テスト用に公開）
pub fn parse(
    json: &str,
    config_path: &Path,
    profile_override: Option<&str>,
    chrome_override: Option<&str>,
    paths: &AppPaths,
) -> Result<EdictoraConfig> {
    let cleaned = strip_json_comments_and_trailing_commas(json);
    let dto: Option<ConfigFileDto> = serde_json::from_str(&cleaned).map_err(|e| {
        Error::Config(tr!(
            "config.the_config_file_is_not_valid",
            config_path = config_path.display(),
            error = e
        ))
    })?;
    let Some(dto) = dto else {
        return Err(Error::Config(tr!(
            "config.the_config_file_is_empty",
            config_path = config_path.display()
        )));
    };

    let full = full_path(config_path);
    let config_dir = full.parent().map(Path::to_path_buf).unwrap_or_default();
    let profile = resolve_profile(
        profile_override,
        dto.profile_dir.as_deref(),
        &config_dir,
        paths,
    );
    let chrome = expand(chrome_override)
        .or_else(|| expand(dto.chrome_path.as_deref()))
        .map(PathBuf::from);

    // 形式の誤りは Chrome を開く前に止める（空・空白だけも誤り。省略したいときはキーを書かない）
    let google_account = match dto.google_account.as_deref() {
        None => None,
        Some(value) => {
            let email = value.trim();
            if !urls::is_valid_account_email(email) {
                return Err(Error::Config(tr!(
                    "config.googleaccount_must_be_an_email_address"
                )));
            }
            Some(email.to_string())
        }
    };

    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for (i, item_dto) in dto.items.unwrap_or_default().into_iter().enumerate() {
        let index = i + 1;
        let item = parse_item(item_dto, index, &config_dir)?;
        if !seen.insert(item.item_id.clone()) {
            return Err(Error::Config(tr!(
                "config.items_duplicate_item_id",
                item_id = item.item_id,
                index = index
            )));
        }
        items.push(item);
    }
    let amo_addons = amo::parse_amo_addons(dto.amo_addons.unwrap_or_default(), &config_dir)?;

    Ok(EdictoraConfig {
        source_path: full,
        profile_directory: profile,
        chrome_path: chrome,
        google_account,
        items,
        amo_addons,
    })
}

/// アイテム ID の形式か（CWS の ID は a〜p の 32 文字）
pub fn is_valid_item_id(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

/// ロケールコードを比較用に正規化する（「_」を「-」に寄せる。大文字小文字はそのまま）
pub fn normalize_locale_code(code: &str) -> String {
    code.trim().replace('_', "-")
}

/// ロケールコードの形式か（例: ja, en, pt-BR, es-419, zh-CN）
pub fn is_valid_locale_code(value: &str) -> bool {
    // 固定の正規表現は初回参照時に 1 度だけコンパイルする
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[A-Za-z]{2,3}(-[A-Za-z0-9]{2,8})*$").expect("固定の正規表現")
    });
    RE.is_match(value)
}

fn parse_item(dto: ItemConfigDto, index: usize, config_dir: &Path) -> Result<ItemConfig> {
    let mut place = format!("items[{index}]");
    let item_id = dto.item_id.as_deref().map(|s| s.trim().to_lowercase());
    let item_id = match item_id {
        Some(id) if is_valid_item_id(&id) => id,
        _ => {
            return Err(Error::Config(tr!(
                "config.itemid_must_be_a_32_character_cws",
                value = dto.item_id.as_deref().unwrap_or(trs!("config.not_set")),
                place = place
            )));
        }
    };
    place = format!("{place} ({item_id})");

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

    // カテゴリは、未知のキーを Chrome を開く前に止める（プレースホルダー＝未選択は正本にできない）
    let category = match dto.category.as_deref() {
        None => None,
        Some(value) => {
            let key = value.trim();
            if crate::listing::category::data_value_of(key).is_none() {
                return Err(Error::Config(tr!(
                    "config.unknown_category",
                    place = place,
                    value = value,
                    allowed = crate::listing::category::config_keys()
                )));
            }
            Some(key.to_string())
        }
    };

    // 「言語」と公開設定も、形式・値の誤りは Chrome を開く前に止める
    let language = match dto.language.as_deref().map(str::trim) {
        None => None,
        Some(value) if crate::listing::language::is_valid_language(value) => {
            Some(value.to_string())
        }
        Some(value) => {
            return Err(Error::Config(tr!(
                "config.invalid_language",
                place = place,
                value = value
            )));
        }
    };
    let visibility = match dto.visibility.as_deref().map(str::trim) {
        None => None,
        Some(value) => match Visibility::parse_config(value) {
            Some(v) => Some(v),
            None => {
                return Err(Error::Config(tr!(
                    "config.invalid_visibility",
                    place = place,
                    value = value
                )));
            }
        },
    };

    // locales・category・language・visibility・images・privacy のどれか 1 つは要る
    // （カテゴリだけ・画像だけ・プライバシー タブだけ・公開設定だけを管理するアイテムも許す）
    let entries = match dto.locales {
        Some(OrderedLocales(entries)) if !entries.is_empty() => entries,
        _ if category.is_some()
            || language.is_some()
            || visibility.is_some()
            || dto.images.is_some()
            || dto.privacy.is_some() =>
        {
            Vec::new()
        }
        _ => {
            return Err(Error::Config(tr!(
                "config.specify_at_least_one_entry_in_locales",
                place = place
            )));
        }
    };
    let images = match dto.images {
        Some(images_dto) => Some(images::parse_images(images_dto, &place, &base_dir)?),
        None => None,
    };

    let privacy = match dto.privacy {
        Some(privacy_dto) => Some(privacy::parse_privacy(privacy_dto, &place, &base_dir)?),
        None => None,
    };

    let mut locales = Vec::new();
    let mut seen_codes: HashSet<String> = HashSet::new();
    for (raw_code, locale_dto) in entries {
        let (code, locale_dto) =
            check_locale_entry(&raw_code, locale_dto, &mut seen_codes, &place)?;
        locales.push(parse_locale(
            locale_dto,
            &code,
            &format!("{place}.{code}"),
            &base_dir,
        )?);
    }

    let display_name = match dto.name.as_deref() {
        Some(n) if !n.trim().is_empty() => n.trim().to_string(),
        _ => item_id.clone(),
    };
    Ok(ItemConfig {
        item_id,
        display_name,
        base_directory: base_dir,
        locales,
        category,
        language,
        visibility,
        images,
        privacy,
    })
}

fn parse_locale(
    dto: LocaleConfigDto,
    code: &str,
    place: &str,
    base_dir: &Path,
) -> Result<LocaleConfig> {
    let mut description = None;
    if let Some(d) = dto.description {
        if is_blank(d.file.as_deref()) {
            return Err(Error::Config(tr!(
                "config.description_specify_file",
                place = place
            )));
        }
        if d.section_start.is_none() != d.section_end.is_none() {
            return Err(Error::Config(tr!(
                "config.description_specify_both_sectionstart_and_sectionend",
                place = place
            )));
        }
        if let Some(p) = &d.section_start {
            section::validate_pattern(p, &format!("{place}.description.sectionStart"))?;
        }
        if let Some(p) = &d.section_end {
            section::validate_pattern(p, &format!("{place}.description.sectionEnd"))?;
        }
        let file = resolve_under(base_dir, d.file.as_deref());
        if !file.is_file() {
            return Err(Error::Config(tr!(
                "config.description_source_file_not_found",
                file = file.display(),
                place = place
            )));
        }
        description = Some(TextSource {
            file_path: file,
            section_start: d.section_start,
            section_end: d.section_end,
        });
    }

    let mut urls = BTreeMap::new();
    add_url(
        &mut urls,
        ListingField::OfficialUrl,
        dto.official_url.as_deref(),
        place,
    )?;
    add_url(
        &mut urls,
        ListingField::HomepageUrl,
        dto.homepage_url.as_deref(),
        place,
    )?;
    add_url(
        &mut urls,
        ListingField::SupportUrl,
        dto.support_url.as_deref(),
        place,
    )?;

    if description.is_none() && urls.is_empty() {
        return Err(Error::Config(tr!(
            "config.specify_at_least_one_of_description_homepageurl",
            place = place
        )));
    }

    Ok(LocaleConfig {
        code: code.to_string(),
        description,
        urls,
    })
}

fn add_url(
    urls: &mut BTreeMap<ListingField, String>,
    field: ListingField,
    value: Option<&str>,
    place: &str,
) -> Result<()> {
    // キーなし（null）は対象外。空文字は「空欄が正本」として扱う。
    let Some(value) = value else { return Ok(()) };
    let trimmed = check_http_url(value, field.config_key(), place)?;
    urls.insert(field, trimmed);
    Ok(())
}

/// URL 欄の共通検査（公式 URL などと privacy.policyUrl が同じ契約を共有する）。
/// 空（空白だけを含む）は「空欄が正本」として許し、それ以外は http(s) の絶対 URL だけを通す。
/// 戻り値は trim 後の値。エラー文の `value` は trim 前のまま。
pub(crate) fn check_http_url(value: &str, config_key: &str, place: &str) -> Result<String> {
    let trimmed = value.trim();
    if !trimmed.is_empty() {
        let ok = parse_absolute_url(trimmed)
            .is_some_and(|u| (u.scheme == "https" || u.scheme == "http") && !u.host.is_empty());
        if !ok {
            return Err(Error::Config(tr!(
                "config.specify_an_absolute_http_s_url",
                config_key = config_key,
                place = place,
                value = value
            )));
        }
    }
    Ok(trimmed.to_string())
}

/// ロケールのキー 1 件の共通検査（形式 → 大文字小文字を無視した重複 → 空のエントリ、の順）。
/// 前の項目のファイルエラーより後ろの項目のコードエラーが先に出ないよう、ループ内で 1 件ずつ呼ぶ。
/// 戻り値は正規化したコードと中身。
pub(crate) fn check_locale_entry<T>(
    raw_code: &str,
    entry: Option<T>,
    seen: &mut HashSet<String>,
    place: &str,
) -> Result<(String, T)> {
    let code = normalize_locale_code(raw_code);
    if !is_valid_locale_code(&code) {
        return Err(Error::Config(tr!(
            "config.invalid_locale_code",
            place = place,
            raw_code = raw_code
        )));
    }
    if !seen.insert(code.to_uppercase()) {
        return Err(Error::Config(tr!(
            "config.duplicate_locale_code",
            place = place,
            raw_code = raw_code
        )));
    }
    let Some(entry) = entry else {
        return Err(Error::Config(tr!(
            "config.the_entry_is_empty",
            place = place,
            code = code
        )));
    };
    Ok((code, entry))
}

/// 設定のパス値を、環境変数を展開して `base` からの絶対パスにする（空・None は `base` そのもの）
pub(crate) fn resolve_under(base: &Path, value: Option<&str>) -> PathBuf {
    full_path(&base.join(expand(value).unwrap_or_default()))
}

fn resolve_profile(
    profile_override: Option<&str>,
    configured: Option<&str>,
    config_dir: &Path,
    paths: &AppPaths,
) -> PathBuf {
    // 優先順位: --profile（カレント基準） > 設定ファイル（設定ファイルの場所基準） > 既定
    if let Some(p) = expand(profile_override) {
        return full_path(Path::new(&p));
    }
    if let Some(c) = expand(configured) {
        return full_path(&config_dir.join(c));
    }
    paths.default_profile_directory()
}

/// %LOCALAPPDATA% などの環境変数を展開する（空白だけなら None）
pub(crate) fn expand(value: Option<&str>) -> Option<String> {
    match value {
        Some(v) if !v.trim().is_empty() => Some(expand_env(v.trim())),
        _ => None,
    }
}

/// 絶対パスにする（C# の `Path.GetFullPath`。`..` と `.` も畳む）
pub fn full_path(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}
