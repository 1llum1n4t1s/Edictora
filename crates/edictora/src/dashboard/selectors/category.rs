//! カテゴリ（`[role=listbox]` の一覧とコンボボックス）の要素の選び方・読み方

use super::{ElementInfo, exactly_one, has_label_line};
use crate::dashboard::text::CategoryText;
use crate::error::{Error, Result};
use crate::tr;

/// カテゴリ欄のコンボボックスを選ぶ。ラベルの 1 行が完全一致するものだけ（言語欄などの親要素の説明文に
/// 「カテゴリ」が含まれても当たらない）。ちょうど 1 つに絞れなければ止める
pub fn pick_category_combobox<'a>(
    c: &CategoryText,
    comboboxes: &'a [ElementInfo],
) -> Result<&'a ElementInfo> {
    let label = c.label;
    exactly_one(
        comboboxes.iter().filter(|b| {
            has_label_line(Some(&b.label), label) || has_label_line(Some(&b.text), label)
        }),
        || tr!("dashboard.the_combo_box_was_not_found_check", label = label),
        |n| {
            tr!(
                "dashboard.found_combo_boxes_cannot_identify_which_one",
                count = n,
                label = label
            )
        },
    )
}

/// カテゴリの一覧（ラベルの 1 行が完全一致する `[role=listbox]`）に属する選択肢だけを返す（閉じて見えないものも含む）。
/// 一覧がちょうど 1 つ（`group` が 1 種類）でなければ止める。同名の一覧が 2 つあるのに混ぜてしまわないため
pub fn category_options<'a>(
    c: &CategoryText,
    options: &'a [ElementInfo],
) -> Result<Vec<&'a ElementInfo>> {
    let found: Vec<&ElementInfo> = options
        .iter()
        .filter(|o| o.group >= 0 && has_label_line(Some(&o.label), c.label))
        .collect();
    let mut groups: Vec<i32> = found.iter().map(|o| o.group).collect();
    groups.sort_unstable();
    groups.dedup();
    match groups.len() {
        0 => Err(Error::Dashboard(tr!(
            "dashboard.category_options_not_found",
            label = c.label
        ))),
        1 => Ok(found),
        n => Err(Error::Dashboard(tr!(
            "dashboard.category_found_several_lists",
            count = n,
            label = c.label
        ))),
    }
}

/// いま選ばれているカテゴリの `data-value` を読む（一覧を閉じたまま読める）。
/// `aria-selected="true"` の選択肢がちょうど 1 つでなければ止める。未選択（プレースホルダー）はその値のまま返す
pub fn selected_category(c: &CategoryText, options: &[ElementInfo]) -> Result<String> {
    let all = category_options(c, options)?;
    let selected: Vec<&&ElementInfo> = all.iter().filter(|o| o.selected == Some(true)).collect();
    match selected.as_slice() {
        [one] if !one.data_value.is_empty() => Ok(one.data_value.clone()),
        [_] => Err(Error::Dashboard(tr!(
            "dashboard.category_selected_option_has_no_value",
            label = c.label
        ))),
        many => Err(Error::Dashboard(tr!(
            "dashboard.category_selected_count",
            count = many.len(),
            label = c.label
        ))),
    }
}

/// カテゴリの読み取りが落ち着いているか（純粋関数）。再読込の直後は、選択中の option が一時的にプレースホルダー
/// だったり、コンボボックスの表示値と選択中の option の表示文言が食い違ったりすることがある。
/// 選択中がプレースホルダーでなく、コンボボックスの表示値（最後の空でない行）が選択中の option の文言と一致するとき true。
/// コンボボックスが無い（None）ときは、表示値の照合を省く。選択中がちょうど 1 つに読めなければ false
pub fn category_reading_is_stable(
    c: &CategoryText,
    combobox: Option<&ElementInfo>,
    options: &[ElementInfo],
) -> bool {
    let Ok(all) = category_options(c, options) else {
        return false;
    };
    let selected: Vec<&&ElementInfo> = all.iter().filter(|o| o.selected == Some(true)).collect();
    let [one] = selected.as_slice() else {
        return false;
    };
    if one.data_value.is_empty() || one.data_value == crate::listing::category::PLACEHOLDER_VALUE {
        return false;
    }
    let Some(combobox) = combobox else {
        return true;
    };
    let shown = combobox
        .text
        .split('\n')
        .map(str::trim)
        .rfind(|line| !line.is_empty());
    shown == Some(one.text.trim())
}

/// カテゴリの一覧が開いて見えているか（一覧の枠に大きさがあるか。閉じている間は 0×0）
pub fn category_list_visible(c: &CategoryText, options: &[ElementInfo]) -> bool {
    category_options(c, options)
        .map(|all| all.iter().any(|o| o.width > 0 && o.height > 0))
        .unwrap_or(false)
}

/// `data-value` が一致するカテゴリの選択肢を 1 つ選ぶ。未選択のプレースホルダーは選ばない
pub fn pick_category_option<'a>(
    c: &CategoryText,
    options: &'a [ElementInfo],
    data_value: &str,
) -> Result<&'a ElementInfo> {
    let not_found = || {
        tr!(
            "dashboard.category_option_not_found",
            label = c.label,
            value = data_value
        )
    };
    if data_value.is_empty() || data_value == crate::listing::category::PLACEHOLDER_VALUE {
        return Err(Error::Dashboard(not_found()));
    }
    let all = category_options(c, options)?;
    exactly_one(
        all.into_iter().filter(|o| o.data_value == data_value),
        not_found,
        |n| {
            tr!(
                "dashboard.category_found_several_options",
                count = n,
                label = c.label,
                value = data_value
            )
        },
    )
}
