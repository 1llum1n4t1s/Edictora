//! 掲載情報の欄・正本と現在値のモデル・比較（C# の `Edictora.Core.Listing`）。

pub mod category;
pub mod language;
pub mod text_diff;
pub mod visibility;

use std::collections::BTreeMap;

use crate::config::section::extract_source;
use crate::config::{ItemConfig, normalize_locale_code};
use crate::error::{Error, Result};
use crate::images::{ExpectedImages, ExpectedSlot, ImageScope, ImageSlot, build_expected_slot};
use crate::privacy::ExpectedPrivacy;
use crate::util::{eq_ic, format_n0, utf16_len};
use crate::{tr, trs};
use visibility::Visibility;

/// Edictora が読み書きする掲載情報の欄。
///
/// ダッシュボードの「ストアの掲載情報」で編集できる欄のうち、テキストで正本を持てるものだけを扱う。
/// プロモーション動画は対象外（アイコンを含む掲載画像は `images` モジュールが別に扱う）。カテゴリは全言語共通の
/// アイテム単位の欄なので、この列挙には入れず `ExpectedItem::category` で別に持つ（`category` モジュール）。設定ファイルに書かれていない欄は、
/// 読み出し・比較・書き換えのどれにも使わない。並び順（Ord）は処理・表示の順番と同じ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ListingField {
    /// 説明（textarea、最大 16,000 文字）
    Description,
    /// 公式 URL
    OfficialUrl,
    /// ホームページ URL
    HomepageUrl,
    /// サポート URL
    SupportUrl,
}

impl ListingField {
    /// 処理・表示の順番（説明 → 公式 → ホームページ → サポート）
    pub const ALL: [ListingField; 4] = [
        ListingField::Description,
        ListingField::OfficialUrl,
        ListingField::HomepageUrl,
        ListingField::SupportUrl,
    ];

    /// 画面・CLI に出す欄の名前（表示言語に合わせる。文中に埋め込めるよう名詞句にする）。
    /// ダッシュボードの要素を探す文言ではない（そちらは `dashboard::text`）
    pub fn display_name(self) -> &'static str {
        match self {
            ListingField::Description => trs!("listing.description"),
            ListingField::OfficialUrl => trs!("listing.official_url"),
            ListingField::HomepageUrl => trs!("listing.homepage_url"),
            ListingField::SupportUrl => trs!("listing.support_url"),
        }
    }

    /// 設定ファイル上のキー名
    pub fn config_key(self) -> &'static str {
        match self {
            ListingField::Description => "description",
            ListingField::OfficialUrl => "officialUrl",
            ListingField::HomepageUrl => "homepageUrl",
            ListingField::SupportUrl => "supportUrl",
        }
    }

    /// C# の enum 名（ログ・テストの表記用。MCP の `edictora_list_items` の本文にある欄名にも使う）
    pub fn name(self) -> &'static str {
        match self {
            ListingField::Description => "Description",
            ListingField::OfficialUrl => "OfficialUrl",
            ListingField::HomepageUrl => "HomepageUrl",
            ListingField::SupportUrl => "SupportUrl",
        }
    }
}

/// 欄 → 値（並びは欄の表示順）
pub type FieldValues = BTreeMap<ListingField, String>;

/// ダッシュボードの説明欄の上限（文字数カウンタ「n/16,000」。UTF-16 単位）
pub const DESCRIPTION_MAX_LENGTH: usize = 16_000;

/// ロケール 1 件の正本の値（ファイルから取り出し済み）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedLocale {
    /// ロケールコード
    pub code: String,
    /// 対象欄 → 正本の値（設定に書いた欄だけを持つ）
    pub values: FieldValues,
}

impl ExpectedLocale {
    /// 作る
    pub fn new(code: &str, values: FieldValues) -> ExpectedLocale {
        ExpectedLocale {
            code: code.to_string(),
            values,
        }
    }

    /// 対象欄（表示順）
    pub fn fields(&self) -> Vec<ListingField> {
        ListingField::ALL
            .into_iter()
            .filter(|f| self.values.contains_key(f))
            .collect()
    }
}

/// アイテム 1 件の正本
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedItem {
    /// アイテム ID
    pub item_id: String,
    /// 表示名
    pub display_name: String,
    /// ロケールごとの正本（テキスト）。`--only images` や画像だけのアイテムでは空
    pub locales: Vec<ExpectedLocale>,
    /// カテゴリの正本（`category::CATEGORIES` のキー。全言語共通なのでロケールの外。対象外なら None）
    pub category: Option<String>,
    /// 「言語」欄の正本（`language` モジュール。アイテム単位の欄で、`_locales` の無いアイテム用。対象外なら None）
    pub language: Option<String>,
    /// 「配布」タブの公開設定の正本（対象外なら None。`build_expected` では None で、`select_targets` が足す）
    pub visibility: Option<Visibility>,
    /// 掲載画像の正本（対象にするスロットだけ。`build_expected` では None で、`select_targets` が足す）
    pub images: Option<ExpectedImages>,
    /// 「プライバシー」タブの正本（対象にする欄だけ。`build_expected` では None で、`select_targets` が足す）
    pub privacy: Option<ExpectedPrivacy>,
}

impl ExpectedItem {
    /// 設定のホームページ URL が未設定または空か。CWS はホームページ URL が空だと審査に送信できないので、
    /// push / diff で警告するための判定（エラーにはしない）。テキストのロケールが無い（画像だけなど）ときは判断できないので false。
    /// ロケールが複数あるときは、どのロケールにも空でない値が無い場合だけ true
    pub fn lacks_homepage_url(&self) -> bool {
        !self.locales.is_empty()
            && !self.locales.iter().any(|l| {
                l.values
                    .get(&ListingField::HomepageUrl)
                    .is_some_and(|v| !v.trim().is_empty())
            })
    }

    /// 「ストアの掲載情報」タブに対象があるか（テキストのロケール、カテゴリ、または言語）
    pub fn has_text(&self) -> bool {
        !self.locales.is_empty() || self.category.is_some() || self.language.is_some()
    }

    /// 「配布」タブに対象があるか
    pub fn has_distribution(&self) -> bool {
        self.visibility.is_some()
    }

    /// 掲載画像の対象スロットが 1 つ以上あるか
    pub fn has_images(&self) -> bool {
        self.images.as_ref().is_some_and(|i| !i.is_empty())
    }

    /// 「プライバシー」タブの対象欄が 1 つ以上あるか
    pub fn has_privacy(&self) -> bool {
        self.privacy.as_ref().is_some_and(|p| !p.is_empty())
    }

    /// ロケールで絞り込む（空なら全ロケール）。未設定のロケールを指定したら `Config` エラー
    pub fn filter_locales(&self, codes: &[String]) -> Result<ExpectedItem> {
        if codes.is_empty() {
            return Ok(self.clone());
        }
        let mut selected: Vec<ExpectedLocale> = Vec::new();
        for code in codes {
            let normalized = normalize_locale_code(code);
            let found = self
                .locales
                .iter()
                .find(|l| eq_ic(&l.code, &normalized))
                .ok_or_else(|| {
                    Error::Config(tr!(
                        "listing.has_no_locale_in_the_config_file",
                        display_name = self.display_name,
                        item_id = self.item_id,
                        code = code
                    ))
                })?;
            if !selected.contains(found) {
                selected.push(found.clone());
            }
        }
        Ok(ExpectedItem {
            locales: selected,
            ..self.clone()
        })
    }
}

/// 設定のアイテムから正本を作る。説明文はここでファイルから取り出す（失敗は `Config` エラー）
pub fn build_expected(item: &ItemConfig) -> Result<ExpectedItem> {
    let mut locales = Vec::new();
    for locale in &item.locales {
        let mut values = FieldValues::new();
        if let Some(description) = &locale.description {
            let text = extract_source(description)?;
            let len = utf16_len(&text);
            if len > DESCRIPTION_MAX_LENGTH {
                return Err(Error::Config(tr!(
                    "listing.description_is_characters_over_the_limit_of",
                    display_name = item.display_name,
                    item_id = item.item_id,
                    locale = locale.code,
                    length = format_n0(len),
                    max = format_n0(DESCRIPTION_MAX_LENGTH)
                )));
            }
            values.insert(ListingField::Description, text);
        }
        for (field, url) in &locale.urls {
            values.insert(*field, url.clone());
        }
        locales.push(ExpectedLocale::new(&locale.code, values));
    }
    Ok(ExpectedItem {
        item_id: item.item_id.clone(),
        display_name: item.display_name.clone(),
        locales,
        category: item.category.clone(),
        language: item.language.clone(),
        visibility: None,
        images: None,
        privacy: None,
    })
}

/// 設定のアイテムから画像の正本を作る（`scope` とロケールで絞ったスロットだけを検証する。誤りは `Config` エラー）。
///
/// 処理順は アイコン → 小タイル → マーキー → 全言語向けスクリーンショット → ローカライズ版（設定に書いたロケール順）。
/// `images` を書いていないアイテムは None。`locales` が空でなければ、ローカライズ版はそのロケールだけにする
pub fn build_expected_images(
    item: &ItemConfig,
    scope: ImageScope,
    locales: &[String],
) -> Result<Option<ExpectedImages>> {
    let Some(images) = &item.images else {
        return Ok(None);
    };
    let place = format!("{} ({})", item.display_name, item.item_id);
    let mut slots: Vec<ExpectedSlot> = Vec::new();
    // 全言語向けのスロット。配列の順がそのまま処理順（アイコン → 小タイル → マーキー → スクリーンショット）。
    // place の末尾は設定のキー名（`ImageSlot::config_key`）
    let global = [
        (
            ImageSlot::Icon,
            images.icon.as_ref().map(std::slice::from_ref),
        ),
        (
            ImageSlot::SmallTile,
            images.small_tile.as_ref().map(std::slice::from_ref),
        ),
        (
            ImageSlot::Marquee,
            images.marquee.as_ref().map(std::slice::from_ref),
        ),
        (
            ImageSlot::GlobalScreenshots,
            images.global_screenshots.as_deref(),
        ),
    ];
    for (slot, paths) in global {
        if scope.includes(slot)
            && let Some(paths) = paths
        {
            slots.push(build_expected_slot(
                slot,
                None,
                paths,
                &format!("{place} images.{}", slot.config_key()),
            )?);
        }
    }
    if scope.includes(ImageSlot::LocalizedScreenshots) {
        for (code, paths) in &images.localized_screenshots {
            if !locales.is_empty() && !locales.iter().any(|l| eq_ic(l, code)) {
                continue;
            }
            slots.push(build_expected_slot(
                ImageSlot::LocalizedScreenshots,
                Some(code),
                paths,
                &format!("{place} images.localizedScreenshots.{code}"),
            )?);
        }
    }
    Ok(Some(ExpectedImages { slots }))
}

/// ダッシュボードから読み出したロケール 1 件の現在値
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocaleSnapshot {
    /// ロケールコード
    pub code: String,
    /// 欄 → 現在値
    pub values: FieldValues,
    /// 読み出しに失敗した場合の理由（成功なら None）
    pub error: Option<String>,
}

impl LocaleSnapshot {
    /// 成功した読み出し
    pub fn ok(code: &str, values: FieldValues) -> LocaleSnapshot {
        LocaleSnapshot {
            code: code.to_string(),
            values,
            error: None,
        }
    }

    /// 失敗した読み出し
    pub fn failed(code: &str, error: impl Into<String>) -> LocaleSnapshot {
        LocaleSnapshot {
            code: code.to_string(),
            values: FieldValues::new(),
            error: Some(error.into()),
        }
    }
}

/// ダッシュボードから読み出したアイテム 1 件の現在値
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemSnapshot {
    /// アイテム ID
    pub item_id: String,
    /// ステータス表示（「公開済み」など。読めなければ None）
    pub status_text: Option<String>,
    /// アイテムが持つロケール（言語の選択肢から取得）
    pub available_locales: Vec<String>,
    /// 読み出したロケール
    pub locales: Vec<LocaleSnapshot>,
    /// カテゴリの現在値。None は読んでいない（正本にカテゴリが無い）。Ok は選ばれている選択肢の `data-value`、
    /// Err は読み出し失敗の理由（ロケールの読み出しとは独立に、この欄だけの失敗として扱う）
    pub category: Option<std::result::Result<String, String>>,
    /// 「言語」欄の現在値（扱いは `category` と同じ。Ok は `data-value` で、未選択は `language::PLACEHOLDER_VALUE`）
    pub language: Option<std::result::Result<String, String>>,
    /// アイテム全体の読み出し失敗の理由（成功なら None）
    pub error: Option<String>,
}

impl ItemSnapshot {
    /// ロケールの現在値を探す
    pub fn find(&self, code: &str) -> Option<&LocaleSnapshot> {
        self.locales.iter().find(|l| eq_ic(&l.code, code))
    }
}

/// 比較結果の状態
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComparisonStatus {
    /// まだダッシュボードから読み出していない
    NotFetched,
    /// 正本と一致
    Match,
    /// 正本と異なる
    Different,
    /// 読み出しに失敗した
    Error,
}

impl ComparisonStatus {
    /// 複数の状態をまとめた全体の状態。エラー > 未取得（空も含む）> 差分あり > 一致 の順に強い方を採る。
    /// 列挙子の宣言順は強さの順と一致しないので、`Ord` の最大値には頼らず明示的に判定する。
    /// `has_error` は行の外にあるエラー（読み出し失敗の理由など）で、あれば行によらずエラー
    pub fn overall(
        has_error: bool,
        statuses: impl IntoIterator<Item = ComparisonStatus>,
    ) -> ComparisonStatus {
        let (mut error, mut not_fetched, mut different) = (has_error, false, false);
        let mut empty = true;
        for status in statuses {
            empty = false;
            match status {
                ComparisonStatus::Error => error = true,
                ComparisonStatus::NotFetched => not_fetched = true,
                ComparisonStatus::Different => different = true,
                ComparisonStatus::Match => {}
            }
        }
        if error {
            ComparisonStatus::Error
        } else if empty || not_fetched {
            ComparisonStatus::NotFetched
        } else if different {
            ComparisonStatus::Different
        } else {
            ComparisonStatus::Match
        }
    }

    /// 画面・CLI に出す状態の名前（表示言語に合わせる）
    pub fn display_name(self) -> &'static str {
        match self {
            ComparisonStatus::NotFetched => trs!("listing.not_fetched"),
            ComparisonStatus::Match => trs!("listing.match"),
            ComparisonStatus::Different => trs!("listing.different"),
            ComparisonStatus::Error => trs!("listing.error"),
        }
    }
}

/// 欄 1 つの比較結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldComparison {
    pub field: ListingField,
    pub expected: String,
    pub current: Option<String>,
    pub status: ComparisonStatus,
}

/// アイテム × ロケール 1 件の比較結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocaleComparison {
    pub item_id: String,
    pub item_name: String,
    pub locale: String,
    pub fields: Vec<FieldComparison>,
    pub error: Option<String>,
}

impl LocaleComparison {
    /// 行全体の状態。エラー > 未取得 > 差分あり > 一致 の順に強い方を採る
    pub fn status(&self) -> ComparisonStatus {
        ComparisonStatus::overall(self.error.is_some(), self.fields.iter().map(|f| f.status))
    }

    /// 差分のある欄
    pub fn different_fields(&self) -> Vec<ListingField> {
        self.fields
            .iter()
            .filter(|f| f.status == ComparisonStatus::Different)
            .map(|f| f.field)
            .collect()
    }
}

/// 値 1 つを比べる（完全一致。前後の空白や改行の違いも差分として扱う）
///
/// 正本側は改行を \n に正規化済み、ダッシュボードの textarea の value も \n なので、
/// 正規化の差で誤検出することはない。曖昧に「ほぼ同じ」とみなすと書き換え漏れに気づけなくなるため厳密に比べる。
pub fn compare_value(expected: &str, current: Option<&str>) -> ComparisonStatus {
    match current {
        None => ComparisonStatus::NotFetched,
        Some(c) if c == expected => ComparisonStatus::Match,
        Some(_) => ComparisonStatus::Different,
    }
}

/// アイテム 1 件を比べる。`snapshot` が None なら全行「未取得」
pub fn compare(expected: &ExpectedItem, snapshot: Option<&ItemSnapshot>) -> Vec<LocaleComparison> {
    let mut result = Vec::new();
    for locale in &expected.locales {
        let Some(snapshot) = snapshot else {
            result.push(not_fetched(expected, locale, None));
            continue;
        };
        if let Some(err) = &snapshot.error {
            result.push(not_fetched(expected, locale, Some(err.clone())));
            continue;
        }
        let Some(current) = snapshot.find(&locale.code) else {
            let error = (!snapshot.available_locales.is_empty()
                && !snapshot
                    .available_locales
                    .iter()
                    .any(|c| eq_ic(c, &locale.code)))
            .then(|| {
                tr!(
                    "listing.locale_is_not_on_the_dashboard_available",
                    locale = locale.code,
                    available_locales = snapshot.available_locales.join(", ")
                )
            });
            result.push(not_fetched(expected, locale, error));
            continue;
        };
        if let Some(err) = &current.error {
            result.push(not_fetched(expected, locale, Some(err.clone())));
            continue;
        }
        let fields = locale
            .fields()
            .into_iter()
            .map(|f| {
                let expected_value = locale.values[&f].clone();
                let value = current.values.get(&f).cloned();
                let status = compare_value(&expected_value, value.as_deref());
                FieldComparison {
                    field: f,
                    expected: expected_value,
                    current: value,
                    status,
                }
            })
            .collect();
        result.push(LocaleComparison {
            item_id: expected.item_id.clone(),
            item_name: expected.display_name.clone(),
            locale: locale.code.clone(),
            fields,
            error: None,
        });
    }
    result
}

fn not_fetched(
    item: &ExpectedItem,
    locale: &ExpectedLocale,
    error: Option<String>,
) -> LocaleComparison {
    LocaleComparison {
        item_id: item.item_id.clone(),
        item_name: item.display_name.clone(),
        locale: locale.code.clone(),
        fields: locale
            .fields()
            .into_iter()
            .map(|f| FieldComparison {
                field: f,
                expected: locale.values[&f].clone(),
                current: None,
                status: ComparisonStatus::NotFetched,
            })
            .collect(),
        error,
    }
}
