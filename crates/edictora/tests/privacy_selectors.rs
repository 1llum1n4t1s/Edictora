//! 「プライバシー」タブの要素の選び方（`dashboard::selectors` の純粋関数）。
//! ラベルの形は 2026-11-18 の実画面（ReviewForMD ほか 15 アイテム）で確かめたもの:
//! textarea のラベルは aria-labelledby の見出し（同じ行が重なる）と、カウンタを含む祖先の文字列、
//! チェックボックスは aria-label と、例の説明を含むラベル。

use std::collections::BTreeSet;

use edictora::Error;
use edictora::dashboard::selectors::{
    ElementInfo, PrivacyTextAreas, certified, classify_privacy_textareas, collected_kinds,
    ensure_privacy_text_writable, ensure_privacy_url_writable, find_policy_url_input,
    pick_certify_checkbox, pick_data_kind_checkbox, privacy_page_state,
};
use edictora::dashboard::text::{JA, PrivacyText};
use edictora::dashboard::write_gate::ItemPageState;
use edictora::privacy::DataKind;

fn p() -> PrivacyText {
    JA.privacy.expect("日本語の画面は文言を持つ")
}

fn dashboard(message: &str) -> Error {
    Error::Dashboard(message.to_string())
}

fn write_blocked(message: &str) -> Error {
    Error::WriteBlocked(message.to_string())
}

/// 実画面の textarea のラベル（見出しの行が 3 回重なり、カウンタの行が続く）
fn textarea(index: i32, heading: &str) -> ElementInfo {
    ElementInfo {
        index,
        tag: "textarea".to_string(),
        label: format!(
            "{heading}\n{heading}\n{heading}\n{heading}\n126/1,000\n1000文字中126文字入力しました"
        ),
        ..ElementInfo::default()
    }
}

fn checkbox(index: i32, aria: &str, checked: bool) -> ElementInfo {
    ElementInfo {
        index,
        tag: "input".to_string(),
        r#type: "checkbox".to_string(),
        label: format!("{aria}\n{aria}\n例: 名前、住所"),
        checked: Some(checked),
        ..ElementInfo::default()
    }
}

/// 9 つのデータの種類（`checked` に含まれるものだけチェック済み）と 3 つの宣誓
fn checkboxes(checked: &[DataKind], certify: [bool; 3]) -> Vec<ElementInfo> {
    let p = p();
    let mut v = Vec::new();
    for (i, kind) in DataKind::ALL.iter().enumerate() {
        v.push(checkbox(
            i as i32,
            p.data_kind_labels[i],
            checked.contains(kind),
        ));
    }
    for (i, label) in p.certify_labels.iter().enumerate() {
        v.push(checkbox(9 + i as i32, label, certify[i]));
    }
    v
}

/// 権限の欄の期待値（キーと要素の組）
fn permission<'a>(key: &str, element: &'a ElementInfo) -> (String, &'a ElementInfo) {
    (key.to_string(), element)
}

mod classify_privacy_textareas {
    use super::*;

    #[test]
    fn 単一用途と権限の欄に分ける() {
        let t = [
            textarea(0, "単一用途の説明"),
            textarea(1, "activeTab が必要な理由"),
            textarea(2, "storage が必要な理由"),
        ];
        assert_eq!(
            classify_privacy_textareas(&p(), &t),
            Ok(PrivacyTextAreas {
                single_purpose: Some(&t[0]),
                permissions: vec![permission("activeTab", &t[1]), permission("storage", &t[2])],
            })
        );
    }

    #[test]
    fn ホスト権限は特別なキー_host_に直す() {
        let t = [textarea(3, "ホスト権限 が必要な理由")];
        assert_eq!(
            classify_privacy_textareas(&p(), &t),
            Ok(PrivacyTextAreas {
                single_purpose: None,
                permissions: vec![permission("host", &t[0])],
            })
        );
    }

    #[test]
    fn 権限名と接尾辞の間の空白の有無は区別しない() {
        let t = [
            textarea(1, "scripting が必要な理由"),
            textarea(2, "ホスト権限が必要な理由"),
        ];
        assert_eq!(
            classify_privacy_textareas(&p(), &t),
            Ok(PrivacyTextAreas {
                single_purpose: None,
                permissions: vec![permission("scripting", &t[0]), permission("host", &t[1])],
            })
        );
    }

    #[test]
    fn 説明文の行は権限の欄に当たらない() {
        // ホスト権限の欄の祖先には「ホスト権限は、…マッチパターンです」の説明の行が入る
        let mut host = textarea(3, "ホスト権限 が必要な理由");
        host.label.push_str(
            "\nホスト権限は、拡張機能のマニフェストの「permissions」フィールドと「content_scripts」フィールドで指定されたマッチパターンです",
        );
        let t = [host];
        assert_eq!(
            classify_privacy_textareas(&p(), &t),
            Ok(PrivacyTextAreas {
                single_purpose: None,
                permissions: vec![permission("host", &t[0])],
            })
        );
    }

    #[test]
    fn どちらでもない入力欄は無視する() {
        let t = [
            textarea(0, "単一用途の説明"),
            textarea(1, "リモートコードを使用する理由"),
        ];
        assert_eq!(
            classify_privacy_textareas(&p(), &t),
            Ok(PrivacyTextAreas {
                single_purpose: Some(&t[0]),
                permissions: vec![],
            })
        );
    }

    #[test]
    fn 接尾辞だけの行は権限名が空なので無視する() {
        let t = [textarea(0, "が必要な理由")];
        assert_eq!(
            classify_privacy_textareas(&p(), &t),
            Ok(PrivacyTextAreas {
                single_purpose: None,
                permissions: vec![],
            })
        );
    }

    #[test]
    fn 入力欄が無い() {
        assert_eq!(
            classify_privacy_textareas(&p(), &[]),
            Ok(PrivacyTextAreas {
                single_purpose: None,
                permissions: vec![],
            })
        );
    }

    #[test]
    fn 単一用途の欄が2つなら止める() {
        let t = [textarea(0, "単一用途の説明"), textarea(1, "単一用途の説明")];
        assert_eq!(
            classify_privacy_textareas(&p(), &t),
            Err(dashboard(
                "「プライバシー」タブに「単一用途の説明」の入力欄が複数あり、どれを使うか特定できません"
            ))
        );
    }

    #[test]
    fn 同じ権限の欄が2つなら止める() {
        let t = [
            textarea(0, "storage が必要な理由"),
            textarea(1, "storage が必要な理由"),
        ];
        assert_eq!(
            classify_privacy_textareas(&p(), &t),
            Err(dashboard(
                "「プライバシー」タブに「storage」の入力欄が複数あり、どれを使うか特定できません"
            ))
        );
    }

    #[test]
    fn ホスト権限の欄が2つなら_host_として止める() {
        let t = [
            textarea(0, "ホスト権限 が必要な理由"),
            textarea(1, "ホスト権限が必要な理由"),
        ];
        assert_eq!(
            classify_privacy_textareas(&p(), &t),
            Err(dashboard(
                "「プライバシー」タブに「host」の入力欄が複数あり、どれを使うか特定できません"
            ))
        );
    }

    #[test]
    fn 一つの欄が複数の権限名に当たるなら止める() {
        let mut two_names = textarea(0, "storage が必要な理由");
        two_names.label.push_str("\ntabs が必要な理由");
        assert_eq!(
            classify_privacy_textareas(&p(), &[two_names]),
            Err(dashboard(
                "「プライバシー」タブの入力欄を特定できません: 1 つの入力欄が複数のラベルに当たりました（storage / tabs）"
            ))
        );
    }

    #[test]
    fn 単一用途と権限の両方に当たるなら止める() {
        let mut both = textarea(0, "単一用途の説明");
        both.label.push_str("\nstorage が必要な理由");
        assert_eq!(
            classify_privacy_textareas(&p(), &[both]),
            Err(dashboard(
                "「プライバシー」タブの入力欄を特定できません: 1 つの入力欄が複数のラベルに当たりました（単一用途の説明）"
            ))
        );
    }
}

mod collected_kinds {
    use super::*;

    #[test]
    fn チェックされた種類だけを返す() {
        let checks = checkboxes(
            &[DataKind::PersonallyIdentifiable, DataKind::Authentication],
            [true, true, true],
        );
        assert_eq!(
            collected_kinds(&p(), &checks),
            Ok(Some(BTreeSet::from([
                DataKind::PersonallyIdentifiable,
                DataKind::Authentication
            ])))
        );
    }

    #[test]
    fn 全種類がチェックされている() {
        let checks = checkboxes(&DataKind::ALL, [false, false, false]);
        assert_eq!(
            collected_kinds(&p(), &checks),
            Ok(Some(BTreeSet::from(DataKind::ALL)))
        );
    }

    #[test]
    fn どれもチェックされていない() {
        let checks = checkboxes(&[], [true, true, true]);
        assert_eq!(collected_kinds(&p(), &checks), Ok(Some(BTreeSet::new())));
    }

    #[test]
    fn 種類が一つでも見つからなければ欄が無い扱い() {
        let mut checks = checkboxes(&[], [true, true, true]);
        checks.remove(4); // 個人的コミュニケーション
        assert_eq!(collected_kinds(&p(), &checks), Ok(None));
    }

    #[test]
    fn チェックボックスが無い() {
        assert_eq!(collected_kinds(&p(), &[]), Ok(None));
    }

    #[test]
    fn 状態の分からないチェックボックスは数えない() {
        let mut checks = checkboxes(&[], [true, true, true]);
        checks[0].checked = None;
        assert_eq!(collected_kinds(&p(), &checks), Ok(None));
    }

    #[test]
    fn 同じラベルのチェックボックスが複数あれば止める() {
        let mut checks = checkboxes(&[], [true, true, true]);
        checks.push(checkbox(20, p().data_kind_labels[0], false));
        assert_eq!(
            collected_kinds(&p(), &checks),
            Err(dashboard(
                "「個人を特定できる情報」のチェックボックスが 2 個あり、どれを使うか特定できません"
            ))
        );
    }

    #[test]
    fn ラベルの一部だけが一致するものは選ばない() {
        // 「個人を特定できる情報」を含むだけの別のラベルは当たらない（1 行の完全一致）
        let mut checks = checkboxes(&[], [true, true, true]);
        checks[0].label = "個人を特定できる情報以外\n例: x".to_string();
        assert_eq!(collected_kinds(&p(), &checks), Ok(None));
    }
}

mod certified {
    use super::*;

    #[test]
    fn 宣誓がすべて入っている() {
        let checks = checkboxes(&[], [true, true, true]);
        assert_eq!(certified(&p(), &checks), Ok(Some(true)));
    }

    #[test]
    fn 宣誓が1つでも入っていなければ偽() {
        let checks = checkboxes(&[], [true, false, true]);
        assert_eq!(certified(&p(), &checks), Ok(Some(false)));
    }

    #[test]
    fn 宣誓が1つでも見つからなければ欄が無い扱い() {
        let mut checks = checkboxes(&[], [true, true, true]);
        checks.pop(); // 3 つ目の宣誓
        assert_eq!(certified(&p(), &checks), Ok(None));
    }
}

mod pick_data_kind_checkbox {
    use super::*;

    #[test]
    fn 種類のラベルに一致する1つを選ぶ() {
        let checks = checkboxes(&[DataKind::Health], [true, true, true]);
        assert_eq!(
            pick_data_kind_checkbox(&p(), &checks, DataKind::Health),
            Ok(&checks[1])
        );
    }

    #[test]
    fn 見つからなければ止める() {
        assert_eq!(
            pick_data_kind_checkbox(&p(), &[], DataKind::Health),
            Err(dashboard(
                "チェックボックス「健康に関する情報」が見つかりません"
            ))
        );
    }
}

mod pick_certify_checkbox {
    use super::*;

    #[test]
    fn 三番目の宣誓を選ぶ() {
        let checks = checkboxes(&[], [true, true, true]);
        assert_eq!(pick_certify_checkbox(&p(), &checks, 2), Ok(&checks[11]));
    }

    #[test]
    fn 見つからなければ止める() {
        assert_eq!(
            pick_certify_checkbox(&p(), &[], 0),
            Err(dashboard(
                "チェックボックス「私は、承認されている以外の用途で第三者にユーザーデータを販売、転送しません」が見つかりません"
            ))
        );
    }
}

mod privacy_page_state {
    use super::*;

    fn textareas() -> [ElementInfo; 2] {
        [
            textarea(0, "単一用途の説明"),
            textarea(1, "storage が必要な理由"),
        ]
    }

    fn save_button() -> ElementInfo {
        ElementInfo {
            tag: "button".to_string(),
            text: "下書きとして保存する".to_string(),
            ..ElementInfo::default()
        }
    }

    #[test]
    fn 単一用途の欄と保存ボタンが1つずつなら見つかり操作できる() {
        let state = privacy_page_state(
            &JA,
            &p(),
            Some("公開済み - 一般公開".to_string()),
            &textareas(),
            &[save_button()],
        );
        assert_eq!(
            state,
            ItemPageState {
                status_text: Some("公開済み - 一般公開".to_string()),
                description_found: true,
                description_editable: true,
                save_button_found: true,
                save_button_enabled: true,
            }
        );
    }

    #[test]
    fn 単一用途の欄が編集できない() {
        let mut t = textareas();
        t[0].read_only = true;
        let state = privacy_page_state(&JA, &p(), None, &t, &[save_button()]);
        assert_eq!(
            state,
            ItemPageState {
                status_text: None,
                description_found: true,
                description_editable: false,
                save_button_found: true,
                save_button_enabled: true,
            }
        );
    }

    #[test]
    fn 単一用途の欄が無ければ見つからない扱い() {
        let t = textareas();
        let state = privacy_page_state(&JA, &p(), None, &t[1..], &[save_button()]);
        assert_eq!(
            state,
            ItemPageState {
                status_text: None,
                description_found: false,
                description_editable: false,
                save_button_found: true,
                save_button_enabled: true,
            }
        );
    }

    #[test]
    fn 分類できないときは見つからない扱い() {
        let two = [textarea(0, "単一用途の説明"), textarea(1, "単一用途の説明")];
        let state = privacy_page_state(&JA, &p(), None, &two, &[save_button()]);
        assert_eq!(
            state,
            ItemPageState {
                status_text: None,
                description_found: false,
                description_editable: false,
                save_button_found: true,
                save_button_enabled: true,
            }
        );
    }
}

mod ensure_privacy_text_writable {
    use super::*;

    #[test]
    fn 編集できる_textarea_は書ける() {
        assert_eq!(
            ensure_privacy_text_writable(&textarea(0, "単一用途の説明"), "単一用途の説明"),
            Ok(())
        );
    }

    #[test]
    fn textarea_でない要素は止める() {
        let mut input = textarea(0, "単一用途の説明");
        input.tag = "input".to_string();
        assert_eq!(
            ensure_privacy_text_writable(&input, "x"),
            Err(dashboard(
                "xの欄がテキスト入力欄ではありません（input ）。画面構成が想定と違うため止めます"
            ))
        );
    }

    #[test]
    fn 無効な欄は書き込みを止める() {
        let mut disabled = textarea(0, "単一用途の説明");
        disabled.disabled = true;
        assert_eq!(
            ensure_privacy_text_writable(&disabled, "x"),
            Err(write_blocked("xの欄が編集できない状態です"))
        );
    }

    #[test]
    fn 読み取り専用の欄は書き込みを止める() {
        let mut read_only = textarea(0, "単一用途の説明");
        read_only.read_only = true;
        assert_eq!(
            ensure_privacy_text_writable(&read_only, "x"),
            Err(write_blocked("xの欄が編集できない状態です"))
        );
    }

    #[test]
    fn テキストの_input_は_textarea_用の検査では通さない() {
        assert_eq!(
            ensure_privacy_text_writable(&url_input(1, "x"), "x"),
            Err(dashboard(
                "xの欄がテキスト入力欄ではありません（input text）。画面構成が想定と違うため止めます"
            ))
        );
    }
}

fn url_input(index: i32, label: &str) -> ElementInfo {
    ElementInfo {
        index,
        tag: "input".to_string(),
        r#type: "text".to_string(),
        label: label.to_string(),
        ..ElementInfo::default()
    }
}

mod find_policy_url_input {
    use super::*;

    /// 実画面: aria-labelledby の参照先が「プライバシー ポリシーの URL」、祖先に「39/2,048」のカウンタ
    fn target() -> ElementInfo {
        url_input(
            2,
            "プライバシー ポリシーの URL\nプライバシー ポリシーの URL\n39/2,048",
        )
    }

    #[test]
    fn ラベルの1行の完全一致で選ぶ() {
        let inputs = [url_input(1, "公式 URL"), target()];
        assert_eq!(find_policy_url_input(&p(), &inputs), Ok(Some(&inputs[1])));
    }

    #[test]
    fn ラベルの空白の有無は区別しない() {
        let inputs = [url_input(3, "プライバシーポリシーのURL")];
        assert_eq!(find_policy_url_input(&p(), &inputs), Ok(Some(&inputs[0])));
    }

    #[test]
    fn 画面に無ければ欄が無い扱い() {
        assert_eq!(
            find_policy_url_input(&p(), &[url_input(1, "公式 URL")]),
            Ok(None)
        );
    }

    #[test]
    fn 説明文に含まれるだけの_input_は選ばない() {
        let inputs = [url_input(
            4,
            "プライバシー ポリシーの URL を入力してください",
        )];
        assert_eq!(find_policy_url_input(&p(), &inputs), Ok(None));
    }

    #[test]
    fn 複数あれば止める() {
        let inputs = [target(), url_input(5, "プライバシー ポリシーの URL")];
        assert_eq!(
            find_policy_url_input(&p(), &inputs),
            Err(dashboard(
                "「プライバシー」タブに「プライバシー ポリシーの URL」の入力欄が複数あり、どれを使うか特定できません"
            ))
        );
    }
}

mod ensure_privacy_url_writable {
    use super::*;

    #[test]
    fn 編集できる_input_は書ける() {
        assert_eq!(
            ensure_privacy_url_writable(&url_input(1, "x"), "プライバシー ポリシー URL"),
            Ok(())
        );
    }

    #[test]
    fn textarea_は通さない() {
        let textarea = ElementInfo {
            tag: "textarea".to_string(),
            ..ElementInfo::default()
        };
        assert_eq!(
            ensure_privacy_url_writable(&textarea, "x"),
            Err(dashboard(
                "xの欄がテキスト入力欄ではありません（textarea ）。画面構成が想定と違うため止めます"
            ))
        );
    }

    #[test]
    fn 読み取り専用の欄は書き込みを止める() {
        let locked = ElementInfo {
            read_only: true,
            ..url_input(1, "x")
        };
        assert_eq!(
            ensure_privacy_url_writable(&locked, "x"),
            Err(write_blocked("xの欄が編集できない状態です"))
        );
    }

    #[test]
    fn 無効な欄は書き込みを止める() {
        let disabled = ElementInfo {
            disabled: true,
            ..url_input(1, "x")
        };
        assert_eq!(
            ensure_privacy_url_writable(&disabled, "x"),
            Err(write_blocked("xの欄が編集できない状態です"))
        );
    }
}
