//! 「言語」欄（`_locales` の無いパッケージのアイテムで、掲載文の言語を指定する欄）の見分け方・読み方。
//!
//! `_locales` のあるアイテムでは同じ「言語」という名前の欄が掲載文の言語の切替になる。指定の欄だけが
//! 未選択のプレースホルダー（`data-value` が「Select a language」）の選択肢を持ち、切替の選択肢は
//! 「英語 – en」の形なので、その両方で見分ける。見分けられなければ指定の欄とは扱わない（何も書かない）。
//! 選択後もプレースホルダーが一覧に残ることは実画面で未確認（docs/agents/known-issues.md）。

use super::{ElementInfo, exactly_one, has_label_line, parse_locale_option};
use crate::dashboard::text::DashboardText;
use crate::error::{Error, Result};
use crate::listing::language::PLACEHOLDER_VALUE;
use crate::tr;

/// 掲載文の言語の指定欄
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageField {
    /// 一覧（`[role=listbox]`）の通し番号
    pub group: i32,
    /// 選ばれている選択肢の `data-value`（未選択はプレースホルダーの値）
    pub selected: String,
}

/// 一覧の選択肢から、言語の指定欄を探す。無ければ None（`_locales` のあるアイテムなど）。
/// 2 つ以上ある、または選ばれている選択肢がちょうど 1 つに読めないときは止める
pub fn language_field(t: &DashboardText, options: &[ElementInfo]) -> Result<Option<LanguageField>> {
    let labelled: Vec<&ElementInfo> = options
        .iter()
        .filter(|o| o.group >= 0 && has_label_line(Some(&o.label), t.language_label))
        .collect();
    let groups: Vec<i32> = labelled
        .iter()
        .filter(|o| o.data_value == PLACEHOLDER_VALUE)
        .map(|o| o.group)
        .filter(|group| {
            !labelled
                .iter()
                .any(|o| o.group == *group && parse_locale_option(t, Some(&o.text)).is_some())
        })
        .collect();
    let group = match groups.as_slice() {
        [] => return Ok(None),
        [one] => *one,
        many => {
            return Err(Error::Dashboard(tr!(
                "dashboard.language_found_several_lists",
                count = many.len()
            )));
        }
    };
    let selected: Vec<&&ElementInfo> = labelled
        .iter()
        .filter(|o| o.group == group && o.selected == Some(true))
        .collect();
    match selected.as_slice() {
        [one] if !one.data_value.is_empty() => Ok(Some(LanguageField {
            group,
            selected: one.data_value.clone(),
        })),
        many => Err(Error::Dashboard(tr!(
            "dashboard.language_selected_count",
            count = many.len()
        ))),
    }
}

/// 指定欄の一覧が開いて見えているか（閉じている間は枠が 0×0）
pub fn language_list_visible(options: &[ElementInfo], group: i32) -> bool {
    options
        .iter()
        .any(|o| o.group == group && o.width > 0 && o.height > 0)
}

/// 指定欄の一覧から、`data-value` が一致する選択肢を 1 つ選ぶ。未選択のプレースホルダーは選ばない
pub fn pick_language_option<'a>(
    options: &'a [ElementInfo],
    group: i32,
    value: &str,
) -> Result<&'a ElementInfo> {
    let not_found = || tr!("dashboard.language_option_not_found", value = value);
    if value == PLACEHOLDER_VALUE {
        return Err(Error::Dashboard(not_found()));
    }
    exactly_one(
        options
            .iter()
            .filter(|o| o.group == group && o.data_value == value),
        not_found,
        |n| {
            tr!(
                "dashboard.language_found_several_options",
                count = n,
                value = value
            )
        },
    )
}
