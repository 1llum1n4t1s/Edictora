//! アイテムの一覧と「新しいアイテムを追加」のダイアログの要素の選び方と、新規作成の可否・結果の判定。
//!
//! 下書きは削除できないので、作成は取り消せない。一覧や上限表示を読み切れないときは「作らない」側に倒し、
//! ファイルを設定した後に確かめられないときは「結果不明」側に倒す。

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;

use super::{ElementInfo, contains_ignoring_space, exactly_one, has_label_line};
use crate::config::is_valid_item_id;
use crate::dashboard::text::CreateText;
use crate::error::{Error, Result};
use crate::tr;

/// 一覧の 1 行
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListRow {
    pub item_id: String,
    pub name: String,
}

/// 一覧の行（`data_value` が行の先頭のリンクの href、`text` が名前）を取り出す。
/// ID か名前を読めない行が 1 つでもあれば止める（同名の確認が抜けるため）
pub fn list_rows(rows: &[ElementInfo]) -> Result<Vec<ListRow>> {
    rows.iter()
        .map(|row| {
            let item_id = row_item_id(&row.data_value);
            let name = row.text.trim();
            match item_id {
                Some(item_id) if !name.is_empty() => Ok(ListRow {
                    item_id,
                    name: name.to_string(),
                }),
                _ => Err(Error::Dashboard(tr!(
                    "dashboard.create_could_not_read_a_list_row"
                ))),
            }
        })
        .collect()
}

/// 行のリンク（`…/<アイテム ID>/edit`）のアイテム ID
fn row_item_id(href: &str) -> Option<String> {
    let path = href.split(['?', '#']).next()?.trim_end_matches('/');
    let id = path.strip_suffix("/edit")?.rsplit('/').next()?;
    is_valid_item_id(id).then(|| id.to_string())
}

/// 上限表示（「17/20 個の拡張機能の上限」）の (今の数, 上限)。読めない・複数あるときは None
pub fn parse_item_limit(c: &CreateText, buttons: &[ElementInfo]) -> Option<(u32, u32)> {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(\d+)\s*/\s*(\d+)\s*$").expect("固定の正規表現"));
    let found: Vec<(u32, u32)> = buttons
        .iter()
        .filter_map(|b| {
            let (numbers, _) = b.text.split_once(c.item_limit_suffix)?;
            let captures = RE.captures(numbers.trim_end())?;
            Some((captures[1].parse().ok()?, captures[2].parse().ok()?))
        })
        .collect();
    match found.as_slice() {
        [one] => Some(*one),
        _ => None,
    }
}

/// ラベルか文言の 1 行が完全一致するボタンを 1 つ選ぶ
fn pick_named_button<'a>(buttons: &'a [ElementInfo], name: &str) -> Result<&'a ElementInfo> {
    exactly_one(
        buttons.iter().filter(|b| {
            has_label_line(Some(&b.text), name) || has_label_line(Some(&b.label), name)
        }),
        || tr!("dashboard.create_button_not_found", name = name),
        |n| {
            tr!(
                "dashboard.create_found_several_buttons",
                count = n,
                name = name
            )
        },
    )
}

/// 一覧の「新しいアイテムを追加」ボタン
pub fn pick_add_item_button<'a>(
    c: &CreateText,
    buttons: &'a [ElementInfo],
) -> Result<&'a ElementInfo> {
    pick_named_button(buttons, c.add_button)
}

/// 一覧の「次のページ」ボタン（全件が 1 ページに収まるときは disabled）
pub fn pick_next_page_button<'a>(
    c: &CreateText,
    buttons: &'a [ElementInfo],
) -> Result<&'a ElementInfo> {
    pick_named_button(buttons, c.next_page_button)
}

/// 開いているダイアログが、追加のダイアログちょうど 1 つか
pub fn is_add_item_dialog(c: &CreateText, dialogs: &[String]) -> bool {
    matches!(dialogs, [only] if contains_ignoring_space(Some(only), c.dialog_title))
}

/// ダイアログにアップロードの拒否が出ていれば、その文言（理由を含むダイアログ全体）
pub fn upload_rejection<'a>(c: &CreateText, dialogs: &'a [String]) -> Option<&'a str> {
    dialogs
        .iter()
        .find(|d| contains_ignoring_space(Some(d), c.upload_error))
        .map(String::as_str)
}

/// 追加ダイアログの中の、ZIP を受け付ける file input を 1 つに絞る
pub fn pick_upload_input(inputs: &[ElementInfo]) -> Result<&ElementInfo> {
    exactly_one(
        inputs
            .iter()
            .filter(|i| i.accept.split(',').any(|a| a.trim() == ".zip")),
        || tr!("dashboard.create_upload_input_not_found"),
        |n| tr!("dashboard.create_found_several_upload_inputs", count = n),
    )
}

/// パッケージの名前（生の値と解決した値）のどれかと、前後の空白を除いて大文字小文字を無視した完全一致の行
pub fn duplicate_row<'a>(rows: &'a [ListRow], names: &[String]) -> Option<&'a ListRow> {
    let normalize = |s: &str| s.trim().to_lowercase();
    rows.iter()
        .find(|row| names.iter().any(|n| normalize(n) == normalize(&row.name)))
}

/// 作ってよいか確かめる。同名の行がある・アイテム数が上限なら `WriteBlocked`
pub fn ensure_can_create(rows: &[ListRow], limit: (u32, u32), names: &[String]) -> Result<()> {
    if let Some(row) = duplicate_row(rows, names) {
        return Err(Error::WriteBlocked(tr!(
            "create.an_item_with_the_same_name_exists",
            name = row.name,
            item_id = row.item_id
        )));
    }
    let (used, max) = limit;
    if used >= max {
        return Err(Error::WriteBlocked(tr!(
            "create.the_item_limit_is_reached",
            used = used,
            max = max
        )));
    }
    Ok(())
}

/// アップロードの後に一覧へ増えた ID で判定した結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewItem {
    /// 1 件増えた（作成できた）
    One(String),
    /// 増えていない
    NotCreated,
    /// 2 件以上増えて、どれか決められない
    Ambiguous(usize),
}

/// 事前の ID の集合に無い ID で判定する
pub fn judge_new_items(known: &BTreeSet<String>, rows: &[ListRow]) -> NewItem {
    let new: BTreeSet<&String> = rows
        .iter()
        .map(|r| &r.item_id)
        .filter(|id| !known.contains(*id))
        .collect();
    match new.iter().next() {
        None => NewItem::NotCreated,
        Some(id) if new.len() == 1 => NewItem::One((*id).clone()),
        Some(_) => NewItem::Ambiguous(new.len()),
    }
}
