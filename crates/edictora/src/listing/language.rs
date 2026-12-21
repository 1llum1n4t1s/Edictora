//! 「ストアの掲載情報」タブの「言語」欄（パッケージに `_locales` が無いアイテムの、掲載文の言語を指定する欄）の
//! 値と比較。`_locales` のあるアイテムでは同じ名前の欄が掲載文の言語の切替になり、この欄は無い。
//!
//! 設定の `language` は一覧の選択肢の `data-value`（`ja`・`en`・`en_US` など）で書く。表示名は画面の言語で
//! 変わるため、正本には使わない。

use std::sync::LazyLock;

use regex::Regex;

use crate::listing::{ComparisonStatus, ExpectedItem, ItemSnapshot};
use crate::{tr, trs};

/// 未選択を表すプレースホルダーの選択肢の `data-value`。正本にはできない（選ぶ操作もしない）
pub const PLACEHOLDER_VALUE: &str = "Select a language";

/// 設定の `language` の形式か（`ja`・`fil`・`en_US`・`es_419` の形。区切りは「_」）。
/// 一覧に実際にある値かは画面で確かめる
pub fn is_valid_language(value: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[a-z]{2,3}(_([A-Z]{2}|[0-9]{3}))?$").expect("固定の正規表現")
    });
    RE.is_match(value)
}

/// `data-value` を掲載文のロケールコード（「-」区切り）にする
pub fn locale_code(value: &str) -> String {
    value.replace('_', "-")
}

/// 現在の選択（`data-value`）の表示。未選択だけ言い換える
pub fn describe_value(data_value: &str) -> String {
    if data_value == PLACEHOLDER_VALUE {
        trs!("listing.language_unselected").to_string()
    } else {
        data_value.to_string()
    }
}

/// 言語欄の比較結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageComparison {
    /// 正本の値
    pub expected: String,
    /// 現在の選択の表示（読めなければ None）
    pub current: Option<String>,
    pub status: ComparisonStatus,
    /// 読み出しに失敗した理由
    pub error: Option<String>,
}

/// 正本の言語と現在値を比べる。正本に言語が無ければ None。
/// `snapshot` が None または読み出しが無ければ「未取得」、読み出し失敗は「エラー」
pub fn compare(
    expected: &ExpectedItem,
    snapshot: Option<&ItemSnapshot>,
) -> Option<LanguageComparison> {
    let want = expected.language.as_deref()?;
    let row = |current: Option<String>, status, error: Option<String>| LanguageComparison {
        expected: want.to_string(),
        current,
        status,
        error,
    };
    let Some(snapshot) = snapshot else {
        return Some(row(None, ComparisonStatus::NotFetched, None));
    };
    if let Some(err) = &snapshot.error {
        return Some(row(None, ComparisonStatus::NotFetched, Some(err.clone())));
    }
    Some(match &snapshot.language {
        None => row(None, ComparisonStatus::NotFetched, None),
        Some(Err(message)) => row(None, ComparisonStatus::Error, Some(message.clone())),
        Some(Ok(value)) => {
            let status = if want == value {
                ComparisonStatus::Match
            } else {
                ComparisonStatus::Different
            };
            row(Some(describe_value(value)), status, None)
        }
    })
}

/// 比較結果 1 行の説明（表示言語に合わせる。末尾に改行）
pub fn describe(row: &LanguageComparison) -> String {
    match row.status {
        ComparisonStatus::Match => format!(
            "{}\n",
            tr!("listing.language_row_match", value = row.expected)
        ),
        ComparisonStatus::NotFetched => format!(
            "{}\n",
            match &row.error {
                Some(e) => tr!("listing.language_row_error", error = e),
                None => trs!("listing.language_row_not_fetched").to_string(),
            }
        ),
        ComparisonStatus::Error => format!(
            "{}\n",
            tr!(
                "listing.language_row_error",
                error = row.error.as_deref().unwrap_or("")
            )
        ),
        ComparisonStatus::Different => format!(
            "{}\n- {}\n+ {}\n",
            trs!("listing.language_row_different"),
            row.current.as_deref().unwrap_or(""),
            row.expected
        ),
    }
}
