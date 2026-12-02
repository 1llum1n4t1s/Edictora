//! カテゴリ（`[role=listbox]` の一覧とコンボボックス）の選び方・読み方（2026-11-19 の実画面の形）

use edictora::dashboard::selectors::{
    ElementInfo, category_list_visible, category_options, category_reading_is_stable,
    pick_category_combobox, pick_category_option, pick_language_combobox, selected_category,
};
use edictora::dashboard::text::{CategoryText, JA};
use edictora::listing::category::CATEGORIES;

use crate::support::{dashboard, el};

fn category_text() -> &'static CategoryText {
    JA.category.as_ref().expect("日本語はカテゴリの文言を持つ")
}

/// 一覧の選択肢 1 つ（`label` は所属する一覧のラベル、`width`/`height` は一覧の枠）
fn list_option(
    index: i32,
    group: i32,
    list_label: &str,
    data_value: &str,
    selected: Option<bool>,
    open: bool,
) -> ElementInfo {
    ElementInfo {
        index,
        tag: "li".to_string(),
        label: list_label.to_string(),
        data_value: data_value.to_string(),
        selected,
        group,
        width: if open { 240 } else { 0 },
        height: if open { 400 } else { 0 },
        ..ElementInfo::default()
    }
}

/// 実画面の構成: 言語の一覧（group 0）と、カテゴリの一覧（group 1。`selected` が選択中）
fn category_page(selected: &str, open: bool) -> Vec<ElementInfo> {
    let mut options = vec![
        list_option(0, 0, "言語", "ja", Some(true), false),
        list_option(1, 0, "言語", "en", Some(false), false),
    ];
    let values = std::iter::once("Select a category").chain(CATEGORIES.iter().map(|(_, v)| *v));
    for (index, value) in (2..).zip(values) {
        options.push(list_option(
            index,
            1,
            "カテゴリ",
            value,
            Some(value == selected),
            open,
        ));
    }
    options
}

/// カテゴリの一覧（group 1）の選択肢だけ
fn category_group(options: &[ElementInfo]) -> Vec<&ElementInfo> {
    options.iter().filter(|o| o.group == 1).collect()
}

mod category_options {
    use super::*;

    #[test]
    fn 言語の一覧の選択肢は混ざらない() {
        let options = category_page("CATEGORY_TOOLS", false);
        assert_eq!(
            category_options(category_text(), &options),
            Ok(category_group(&options))
        );
    }

    #[test]
    fn 一覧が無ければ止める() {
        let only_language: Vec<ElementInfo> = category_page("CATEGORY_TOOLS", false)
            .into_iter()
            .filter(|o| o.group == 0)
            .collect();
        assert_eq!(
            category_options(category_text(), &only_language),
            Err(dashboard("「カテゴリ」の一覧の選択肢が見つかりません"))
        );
    }

    #[test]
    fn 同名の一覧が2つあれば選択肢を混ぜずに止める() {
        let mut options = category_page("CATEGORY_TOOLS", false);
        options.push(list_option(
            99,
            2,
            "カテゴリ",
            "CATEGORY_TOOLS",
            Some(true),
            false,
        ));
        assert_eq!(
            category_options(category_text(), &options),
            Err(dashboard(
                "「カテゴリ」の一覧が 2 個あり、どれを使うか特定できません"
            ))
        );
    }

    #[test]
    fn ラベルが部分一致するだけの一覧は選ばない() {
        let options = [list_option(
            0,
            5,
            "カテゴリの選択",
            "CATEGORY_TOOLS",
            Some(true),
            false,
        )];
        assert_eq!(
            category_options(category_text(), &options),
            Err(dashboard("「カテゴリ」の一覧の選択肢が見つかりません"))
        );
    }

    #[test]
    fn ラベルの1行が完全一致すれば選ぶ() {
        let options = [list_option(
            0,
            5,
            "すべての言語用\nカテゴリ",
            "CATEGORY_TOOLS",
            Some(true),
            false,
        )];
        assert_eq!(
            category_options(category_text(), &options),
            Ok(vec![&options[0]])
        );
    }

    #[test]
    fn 一覧に属さない選択肢は選ばない() {
        let options = [list_option(
            0,
            -1,
            "カテゴリ",
            "CATEGORY_TOOLS",
            Some(true),
            false,
        )];
        assert_eq!(
            category_options(category_text(), &options),
            Err(dashboard("「カテゴリ」の一覧の選択肢が見つかりません"))
        );
    }
}

mod selected_category {
    use super::*;

    #[test]
    fn 閉じたまま選択中の_data_value_で読む() {
        let options = category_page("CATEGORY_FUNCTIONALITY_AND_UI", false);
        assert_eq!(
            selected_category(category_text(), &options),
            Ok("CATEGORY_FUNCTIONALITY_AND_UI".to_string())
        );
    }

    #[test]
    fn 未選択はプレースホルダーの値のまま返す() {
        let options = category_page("Select a category", false);
        assert_eq!(
            selected_category(category_text(), &options),
            Ok("Select a category".to_string())
        );
    }

    #[test]
    fn 選択中が0個なら止める() {
        let mut options = category_page("CATEGORY_TOOLS", false);
        for o in options.iter_mut().filter(|o| o.group == 1) {
            o.selected = Some(false);
        }
        assert_eq!(
            selected_category(category_text(), &options),
            Err(dashboard(
                "「カテゴリ」の一覧で選択中の選択肢がちょうど 1 つではなく 0 個です"
            ))
        );
    }

    #[test]
    fn 選択中が2個なら止める() {
        let mut options = category_page("CATEGORY_TOOLS", false);
        for o in options
            .iter_mut()
            .filter(|o| o.data_value == "CATEGORY_GAMES")
        {
            o.selected = Some(true);
        }
        assert_eq!(
            selected_category(category_text(), &options),
            Err(dashboard(
                "「カテゴリ」の一覧で選択中の選択肢がちょうど 1 つではなく 2 個です"
            ))
        );
    }

    #[test]
    fn aria_selected_が読めない選択肢だけなら選択中は0個() {
        let mut options = category_page("CATEGORY_TOOLS", false);
        for o in options.iter_mut() {
            o.selected = None;
        }
        assert_eq!(
            selected_category(category_text(), &options),
            Err(dashboard(
                "「カテゴリ」の一覧で選択中の選択肢がちょうど 1 つではなく 0 個です"
            ))
        );
    }

    #[test]
    fn 同名の一覧が2つあれば止める() {
        let mut options = category_page("CATEGORY_TOOLS", false);
        options.push(list_option(
            99,
            2,
            "カテゴリ",
            "CATEGORY_TOOLS",
            Some(true),
            false,
        ));
        assert_eq!(
            selected_category(category_text(), &options),
            Err(dashboard(
                "「カテゴリ」の一覧が 2 個あり、どれを使うか特定できません"
            ))
        );
    }
}

mod category_list_visible {
    use super::*;

    #[test]
    fn 枠の大きさが0なら閉じている() {
        assert!(!category_list_visible(
            category_text(),
            &category_page("CATEGORY_TOOLS", false)
        ));
    }

    #[test]
    fn 枠に大きさがあれば開いている() {
        assert!(category_list_visible(
            category_text(),
            &category_page("CATEGORY_TOOLS", true)
        ));
    }

    #[test]
    fn 一覧が見つからなければ開いていない扱い() {
        assert!(!category_list_visible(category_text(), &[]));
    }
}

mod pick_category_option {
    use super::*;

    #[test]
    fn data_value_が一致する1つを選ぶ() {
        let options = category_page("CATEGORY_FUNCTIONALITY_AND_UI", true);
        let expected = options
            .iter()
            .find(|o| o.data_value == "CATEGORY_PRODUCTIVITY")
            .unwrap();
        assert_eq!(
            pick_category_option(category_text(), &options, "CATEGORY_PRODUCTIVITY"),
            Ok(expected)
        );
    }

    #[test]
    fn 言語の一覧の値は別の一覧なので対象外() {
        let options = category_page("CATEGORY_FUNCTIONALITY_AND_UI", true);
        assert_eq!(
            pick_category_option(category_text(), &options, "ja"),
            Err(dashboard("「カテゴリ」の選択肢 ja が見つかりません"))
        );
    }

    #[test]
    fn 表に無い値() {
        let options = category_page("CATEGORY_FUNCTIONALITY_AND_UI", true);
        assert_eq!(
            pick_category_option(category_text(), &options, "CATEGORY_NOPE"),
            Err(dashboard(
                "「カテゴリ」の選択肢 CATEGORY_NOPE が見つかりません"
            ))
        );
    }

    #[test]
    fn プレースホルダーは選ばない() {
        let options = category_page("CATEGORY_TOOLS", true);
        assert_eq!(
            pick_category_option(category_text(), &options, "Select a category"),
            Err(dashboard(
                "「カテゴリ」の選択肢 Select a category が見つかりません"
            ))
        );
    }

    #[test]
    fn 空の値は選ばない() {
        let options = category_page("CATEGORY_TOOLS", true);
        assert_eq!(
            pick_category_option(category_text(), &options, ""),
            Err(dashboard("「カテゴリ」の選択肢  が見つかりません"))
        );
    }

    #[test]
    fn 選択肢が重複していれば止める() {
        let mut options = category_page("CATEGORY_TOOLS", true);
        let dup = ElementInfo {
            index: 100,
            ..options
                .iter()
                .find(|o| o.data_value == "CATEGORY_GAMES")
                .unwrap()
                .clone()
        };
        options.push(dup);
        assert_eq!(
            pick_category_option(category_text(), &options, "CATEGORY_GAMES"),
            Err(dashboard(
                "「カテゴリ」の選択肢 CATEGORY_GAMES が 2 個あり、どれを使うか特定できません"
            ))
        );
    }

    #[test]
    fn 一覧が無ければ一覧の選択肢が見つからないと報せる() {
        assert_eq!(
            pick_category_option(category_text(), &[], "CATEGORY_GAMES"),
            Err(dashboard("「カテゴリ」の一覧の選択肢が見つかりません"))
        );
    }
}

mod pick_category_combobox {
    use super::*;

    /// 実画面: カテゴリ欄の innerText は「カテゴリ\nカテゴリ\nカテゴリ\n機能と UI」、祖先に「すべての言語用」
    fn category() -> ElementInfo {
        ElementInfo {
            label: "カテゴリ\nカテゴリ\nすべての言語用".to_string(),
            text: "カテゴリ\nカテゴリ\nカテゴリ\n機能と UI".to_string(),
            expanded: Some("false".to_string()),
            ..el(3)
        }
    }

    fn language() -> ElementInfo {
        ElementInfo {
            label: "言語".to_string(),
            text: "言語\n日本語 – ja".to_string(),
            ..el(1)
        }
    }

    fn publisher() -> ElementInfo {
        ElementInfo {
            text: "パブリッシャー".to_string(),
            ..el(0)
        }
    }

    #[test]
    fn ラベルの1行の完全一致で選ぶ() {
        let all = [publisher(), language(), category()];
        assert_eq!(pick_category_combobox(category_text(), &all), Ok(&all[2]));
    }

    #[test]
    fn 言語欄はカテゴリ欄の説明文の_すべての言語用_に当たらない() {
        let all = [publisher(), language(), category()];
        assert_eq!(pick_language_combobox(&JA, &all), Ok(&all[1]));
    }

    #[test]
    fn 該当が0件() {
        assert_eq!(
            pick_category_combobox(category_text(), &[publisher(), language()]),
            Err(dashboard(
                "「カテゴリ」のコンボボックスが見つかりません（ダッシュボードが日本語か英語で表示されているか確認してください）"
            ))
        );
    }

    #[test]
    fn 該当が複数件() {
        let twin = ElementInfo {
            index: 9,
            ..category()
        };
        assert_eq!(
            pick_category_combobox(category_text(), &[category(), twin]),
            Err(dashboard(
                "「カテゴリ」のコンボボックスが 2 個あり、特定できません"
            ))
        );
    }
}

mod category_reading_is_stable {
    use super::*;

    fn category_combobox(shown: &str) -> ElementInfo {
        ElementInfo {
            label: "カテゴリ".to_string(),
            text: format!("カテゴリ\nカテゴリ\nカテゴリ\n{shown}"),
            ..el(3)
        }
    }

    /// 選択中の option の表示文言を設定したカテゴリの一覧
    fn category_page_with_text(selected: &str, shown: &str) -> Vec<ElementInfo> {
        let mut options = category_page(selected, false);
        for o in options
            .iter_mut()
            .filter(|o| o.selected == Some(true) && o.group == 1)
        {
            o.text = shown.to_string();
        }
        options
    }

    #[test]
    fn 表示値と選択中の文言が一致すれば落ち着いている() {
        let options = category_page_with_text("CATEGORY_TOOLS", "ツール");
        assert!(category_reading_is_stable(
            category_text(),
            Some(&category_combobox("ツール")),
            &options
        ));
    }

    #[test]
    fn 表示値の前後の空白は無視する() {
        let options = category_page_with_text("CATEGORY_TOOLS", "ツール");
        assert!(category_reading_is_stable(
            category_text(),
            Some(&category_combobox(" ツール ")),
            &options
        ));
    }

    #[test]
    fn コンボボックスが見つからないときは表示値の照合を省く() {
        let options = category_page_with_text("CATEGORY_TOOLS", "ツール");
        assert!(category_reading_is_stable(category_text(), None, &options));
    }

    #[test]
    fn プレースホルダーが選択中なら落ち着いていない() {
        let options = category_page_with_text("Select a category", "カテゴリを選択してください");
        assert!(!category_reading_is_stable(
            category_text(),
            Some(&category_combobox("カテゴリを選択してください")),
            &options
        ));
    }

    #[test]
    fn プレースホルダーが選択中ならコンボボックスが無くても落ち着いていない() {
        let options = category_page_with_text("Select a category", "カテゴリを選択してください");
        assert!(!category_reading_is_stable(category_text(), None, &options));
    }

    #[test]
    fn 表示値と選択中の文言が食い違えば落ち着いていない() {
        let options = category_page_with_text("CATEGORY_TOOLS", "ツール");
        assert!(!category_reading_is_stable(
            category_text(),
            Some(&category_combobox("機能と UI")),
            &options
        ));
    }

    #[test]
    fn 選択中が0個なら落ち着いていない() {
        let mut options = category_page_with_text("CATEGORY_TOOLS", "ツール");
        for o in options.iter_mut() {
            o.selected = Some(false);
        }
        assert!(!category_reading_is_stable(category_text(), None, &options));
    }

    #[test]
    fn 一覧が見つからなければ落ち着いていない() {
        assert!(!category_reading_is_stable(category_text(), None, &[]));
    }

    #[test]
    fn 選択中の値が空なら落ち着いていない() {
        let mut options = category_page_with_text("CATEGORY_TOOLS", "ツール");
        for o in options
            .iter_mut()
            .filter(|o| o.selected == Some(true) && o.group == 1)
        {
            o.data_value = String::new();
        }
        assert!(!category_reading_is_stable(category_text(), None, &options));
    }
}
