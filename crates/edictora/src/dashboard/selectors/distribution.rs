//! 「配布」タブの公開設定のラジオの選び方・読み方。
//!
//! 同じタブに決済方法のラジオの組があり、`name` 属性は生成値、radiogroup に名前も無いので、
//! ラジオの名前（aria-labelledby の参照先の 1 行目）の完全一致で選ぶ。

use super::{ElementInfo, item_page_state};
use crate::dashboard::text::{DashboardText, DistributionText};
use crate::dashboard::write_gate::ItemPageState;
use crate::error::{Error, Result};
use crate::listing::visibility::Visibility;
use crate::tr;

/// 名前の 1 行目が `name` に完全一致するラジオ。無ければ None、複数あれば止める
fn radio_named<'a>(radios: &'a [ElementInfo], name: &str) -> Result<Option<&'a ElementInfo>> {
    let found: Vec<&ElementInfo> = radios
        .iter()
        .filter(|r| r.label.split('\n').next().map(str::trim) == Some(name))
        .collect();
    match found.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(one)),
        many => Err(Error::Dashboard(tr!(
            "dashboard.distribution_found_several_radios",
            count = many.len(),
            name = name
        ))),
    }
}

/// 公開設定の値に対応するラジオを 1 つ選ぶ。無ければ止める
pub fn pick_visibility_radio<'a>(
    d: &DistributionText,
    radios: &'a [ElementInfo],
    value: Visibility,
) -> Result<&'a ElementInfo> {
    let name = match value {
        Visibility::Public => d.public_name,
        Visibility::Unlisted => d.unlisted_name,
        Visibility::Private => d.private_name,
    };
    radio_named(radios, name)?
        .ok_or_else(|| Error::Dashboard(tr!("dashboard.distribution_radio_not_found", name = name)))
}

/// 今の公開設定を読む。公開・限定公開のラジオは必須（非公開は無いこともある）で、
/// チェックされているものがちょうど 1 つでなければ止める
pub fn selected_visibility(d: &DistributionText, radios: &[ElementInfo]) -> Result<Visibility> {
    let mut candidates = vec![
        (
            Visibility::Public,
            pick_visibility_radio(d, radios, Visibility::Public)?,
        ),
        (
            Visibility::Unlisted,
            pick_visibility_radio(d, radios, Visibility::Unlisted)?,
        ),
    ];
    if let Some(private) = radio_named(radios, d.private_name)? {
        candidates.push((Visibility::Private, private));
    }
    let checked: Vec<Visibility> = candidates
        .iter()
        .filter(|(_, radio)| radio.checked == Some(true))
        .map(|(value, _)| *value)
        .collect();
    match checked.as_slice() {
        [one] => Ok(*one),
        many => Err(Error::Dashboard(tr!(
            "dashboard.distribution_checked_count",
            count = many.len()
        ))),
    }
}

/// 「配布」タブで書き込み可否の判断材料（[`ItemPageState`]）を組み立てる。
///
/// このタブに textarea は無いので、「主の入力欄」は公開・限定公開のラジオ（両方が 1 つずつ見つかること。
/// どちらかが押せれば編集できる）。保存ボタンは編集画面と同じ文言
pub fn distribution_page_state(
    t: &DashboardText,
    d: &DistributionText,
    status: Option<String>,
    radios: &[ElementInfo],
    buttons: &[ElementInfo],
) -> ItemPageState {
    let found = [Visibility::Public, Visibility::Unlisted]
        .map(|value| pick_visibility_radio(d, radios, value).ok());
    let mut state = item_page_state(t, status, &[], buttons);
    if let [Some(public), Some(unlisted)] = found {
        state.description_found = true;
        state.description_editable = !public.disabled || !unlisted.disabled;
    }
    state
}
