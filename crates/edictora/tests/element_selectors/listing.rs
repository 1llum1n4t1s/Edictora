//! 掲載情報の編集画面（説明・URL 欄・ボタン・ステータス・結果メッセージ）の要素の選び方

use edictora::dashboard::selectors::{
    ElementInfo, blank_url_fields, ensure_writable, has_message, item_page_state, parse_status,
    pick_button, pick_description, pick_field_by_label,
};
use edictora::dashboard::text::{EN, JA};
use edictora::dashboard::write_gate::ItemPageState;
use edictora::listing::ListingField;

use crate::support::{With, dashboard, el, write_blocked};

mod pick_button {
    use super::*;

    fn buttons() -> [ElementInfo; 3] {
        [
            el(0).text("公開"),
            el(1).text(" 下書きとして保存する "),
            el(2).text("審査のため送信"),
        ]
    }

    #[test]
    fn 前後の空白を除いて文言が完全一致するボタン() {
        let buttons = buttons();
        assert_eq!(pick_button(&buttons, JA.save_draft_button), Ok(&buttons[1]));
    }

    #[test]
    fn 該当が0件() {
        assert_eq!(
            pick_button(&buttons(), "削除"),
            Err(dashboard("「削除」ボタンが見つかりません"))
        );
    }

    #[test]
    fn 該当が複数件() {
        let buttons = [el(0).text("審査のため送信"), el(1).text("審査のため送信")];
        assert_eq!(
            pick_button(&buttons, JA.submit_button),
            Err(dashboard(
                "「審査のため送信」ボタンが 2 個あり、特定できません"
            ))
        );
    }
}

mod pick_field_by_label {
    use super::*;

    /// 公式 URL の欄の祖先の説明文に「ホームページ URL」が入っている実画面の形
    fn inputs_with_mention() -> [ElementInfo; 2] {
        [
            el(0)
                .label("公式 URL\n所有しているウェブサイトの 1 つがアイテムと関連している場合はホームページ URL の代わりに表示されます")
                .tag("input"),
            el(1).label("ホームページ URL\nアイテムのウェブサイトへのリンク").tag("input"),
        ]
    }

    fn japanese_inputs() -> [ElementInfo; 3] {
        [
            el(0)
                .label("公式URL\n確認済みのサイト")
                .tag("input")
                .ty("text"),
            el(1).label("ホームページ URL").tag("input").ty("text"),
            el(2).label("サポート URL").tag("input").ty("text"),
        ]
    }

    #[test]
    fn 説明文に別の欄名を含む欄にはホームページ欄が当たらない() {
        let inputs = inputs_with_mention();
        assert_eq!(
            pick_field_by_label(&JA, &inputs, ListingField::HomepageUrl),
            Ok(&inputs[1])
        );
    }

    #[test]
    fn 説明文に別の欄名を含む欄でも公式欄は選べる() {
        let inputs = inputs_with_mention();
        assert_eq!(
            pick_field_by_label(&JA, &inputs, ListingField::OfficialUrl),
            Ok(&inputs[0])
        );
    }

    #[test]
    fn ラベルの空白が無い公式_url() {
        let inputs = japanese_inputs();
        assert_eq!(
            pick_field_by_label(&JA, &inputs, ListingField::OfficialUrl),
            Ok(&inputs[0])
        );
    }

    #[test]
    fn 該当が0件() {
        assert_eq!(
            pick_field_by_label(&JA, &[el(0).label("公式 URL")], ListingField::SupportUrl),
            Err(dashboard("「サポート URL」の入力欄が見つかりません"))
        );
    }

    #[test]
    fn 空白の有無だけ違う同じラベルが複数() {
        let inputs = [el(0).label("サポート URL"), el(1).label("サポートURL")];
        assert_eq!(
            pick_field_by_label(&JA, &inputs, ListingField::SupportUrl),
            Err(dashboard(
                "「サポート URL」の入力欄が 2 個あり、特定できません"
            ))
        );
    }

    #[test]
    fn 説明欄はラベルではなく_textarea_で特定する() {
        assert_eq!(
            pick_field_by_label(&JA, &[], ListingField::Description),
            Err(dashboard("説明欄はラベルではなく textarea で特定します"))
        );
    }
}

mod pick_description {
    use super::*;

    #[test]
    fn textarea_が1つ() {
        let textareas = [el(3).tag("textarea")];
        assert_eq!(pick_description(&textareas), Ok(&textareas[0]));
    }

    #[test]
    fn textarea_が0個() {
        assert_eq!(
            pick_description(&[]),
            Err(dashboard("説明欄（textarea）が見つかりません"))
        );
    }

    #[test]
    fn textarea_が複数() {
        assert_eq!(
            pick_description(&[el(0), el(1)]),
            Err(dashboard("textarea が 2 個あり、説明欄を特定できません"))
        );
    }
}

mod ensure_writable {
    use super::*;

    #[test]
    fn 説明欄は_textarea_なら書ける() {
        assert_eq!(
            ensure_writable(&el(0).tag("textarea"), ListingField::Description),
            Ok(())
        );
    }

    #[test]
    fn url_欄は_type_url_の_input_なら書ける() {
        assert_eq!(
            ensure_writable(&el(0).tag("input").ty("url"), ListingField::SupportUrl),
            Ok(())
        );
    }

    #[test]
    fn url_欄は_type_text_の_input_なら書ける() {
        assert_eq!(
            ensure_writable(&el(0).tag("input").ty("text"), ListingField::OfficialUrl),
            Ok(())
        );
    }

    #[test]
    fn url_欄がチェックボックスなら止める() {
        assert_eq!(
            ensure_writable(&el(0).tag("input").ty("checkbox"), ListingField::SupportUrl),
            Err(dashboard(
                "サポート URLの欄がテキスト入力欄ではありません（input checkbox）。画面構成が想定と違うため止めます"
            ))
        );
    }

    #[test]
    fn url_欄が_textarea_なら止める() {
        assert_eq!(
            ensure_writable(&el(0).tag("textarea"), ListingField::OfficialUrl),
            Err(dashboard(
                "公式 URLの欄がテキスト入力欄ではありません（textarea ）。画面構成が想定と違うため止めます"
            ))
        );
    }

    #[test]
    fn 説明欄が_input_なら止める() {
        assert_eq!(
            ensure_writable(&el(0).tag("input").ty("text"), ListingField::Description),
            Err(dashboard(
                "説明の欄がテキスト入力欄ではありません（input text）。画面構成が想定と違うため止めます"
            ))
        );
    }

    #[test]
    fn 読み取り専用の説明欄は書き込みを止める() {
        assert_eq!(
            ensure_writable(
                &el(0).tag("textarea").read_only(),
                ListingField::Description
            ),
            Err(write_blocked("説明の欄が編集できない状態です"))
        );
    }

    #[test]
    fn 無効な_url_欄は書き込みを止める() {
        assert_eq!(
            ensure_writable(&el(0).tag("input").disabled(), ListingField::HomepageUrl),
            Err(write_blocked("ホームページ URLの欄が編集できない状態です"))
        );
    }
}

mod blank_url_fields {
    use super::*;

    fn read(pairs: &[(ListingField, &str)]) -> Vec<(ListingField, String)> {
        pairs.iter().map(|(f, v)| (*f, v.to_string())).collect()
    }

    #[test]
    fn 空と空白だけの欄を並びのまま返す() {
        let values = read(&[
            (ListingField::OfficialUrl, ""),
            (ListingField::HomepageUrl, "https://example.com"),
            (ListingField::SupportUrl, "  "),
        ]);
        assert_eq!(
            blank_url_fields(&values),
            [ListingField::OfficialUrl, ListingField::SupportUrl]
        );
    }

    #[test]
    fn すべて埋まっていれば空() {
        let values = read(&[(ListingField::HomepageUrl, "https://example.com")]);
        assert!(blank_url_fields(&values).is_empty());
    }

    #[test]
    fn 読めた欄が無ければ空() {
        assert!(blank_url_fields(&[]).is_empty());
    }
}

mod has_message {
    use super::*;

    #[test]
    fn 常設の案内通知に含まれる語は成功と見なさない() {
        let messages = [
            "ガイドやヒントが必要な場合は、ヘルプをご覧ください。保存されました",
            "",
        ];
        assert!(!has_message(&JA, &messages, JA.saved_message));
    }

    #[test]
    fn 案内通知とは別のメッセージが成功の語を含む() {
        let messages = [
            "ガイドやヒントが必要な場合は、ヘルプをご覧ください。保存されました",
            "",
            "アイテムが保存されました。",
        ];
        assert!(has_message(&JA, &messages, JA.saved_message));
    }

    #[test]
    fn 日本語は部分一致で判定する() {
        assert!(has_message(
            &JA,
            &["アイテムが保存されました。"],
            JA.saved_message
        ));
    }

    #[test]
    fn 英語は大文字小文字を区別しない() {
        assert!(has_message(
            &EN,
            &["Your changes have been SAVED"],
            EN.saved_message
        ));
    }

    #[test]
    fn 英語の_could_not_は成功と見なさない() {
        assert!(!has_message(
            &EN,
            &["Item could not be saved."],
            EN.saved_message
        ));
    }

    #[test]
    fn 英語の短縮形の否定は成功と見なさない() {
        assert!(!has_message(
            &EN,
            &["Changes weren't saved"],
            EN.saved_message
        ));
    }

    #[test]
    fn 英語の_failed_を含む文は成功と見なさない() {
        assert!(!has_message(
            &EN,
            &["Failed: item saved partially"],
            EN.saved_message
        ));
    }

    #[test]
    fn 英語は単語の一部には当たらない() {
        assert!(!has_message(
            &EN,
            &["You have unsaved changes"],
            EN.saved_message
        ));
    }

    #[test]
    fn 英語の審査送信の否定の文() {
        assert!(!has_message(
            &EN,
            &["The item was not submitted"],
            EN.submitted_message
        ));
    }
}

mod item_page_state {
    use super::*;

    #[test]
    fn 説明欄と保存ボタンが1つずつなら見つかり操作できる() {
        let state = item_page_state(
            &JA,
            Some("下書き".to_string()),
            &[el(0).tag("textarea")],
            &[el(0).text("公開"), el(1).text(" 下書きとして保存する ")],
        );
        assert_eq!(
            state,
            ItemPageState {
                status_text: Some("下書き".to_string()),
                description_found: true,
                description_editable: true,
                save_button_found: true,
                save_button_enabled: true,
            }
        );
    }

    #[test]
    fn 読み取り専用の説明欄と押せない保存ボタン() {
        let state = item_page_state(
            &JA,
            None,
            &[el(0).tag("textarea").read_only()],
            &[el(0).text(JA.save_draft_button).disabled()],
        );
        assert_eq!(
            state,
            ItemPageState {
                status_text: None,
                description_found: true,
                description_editable: false,
                save_button_found: true,
                save_button_enabled: false,
            }
        );
    }

    #[test]
    fn 無効な説明欄は編集できない() {
        let state = item_page_state(&JA, None, &[el(0).tag("textarea").disabled()], &[]);
        assert_eq!(
            state,
            ItemPageState {
                status_text: None,
                description_found: true,
                description_editable: false,
                save_button_found: false,
                save_button_enabled: false,
            }
        );
    }

    #[test]
    fn 説明欄もボタンも0個なら見つからない() {
        let state = item_page_state(&JA, None, &[], &[el(0).text("公開")]);
        assert_eq!(
            state,
            ItemPageState {
                status_text: None,
                description_found: false,
                description_editable: false,
                save_button_found: false,
                save_button_enabled: false,
            }
        );
    }

    #[test]
    fn 説明欄もボタンも複数なら見つからない扱い() {
        let state = item_page_state(
            &JA,
            None,
            &[el(0).tag("textarea"), el(1).tag("textarea")],
            &[
                el(0).text(JA.save_draft_button),
                el(1).text(JA.save_draft_button),
            ],
        );
        assert_eq!(
            state,
            ItemPageState {
                status_text: None,
                description_found: false,
                description_editable: false,
                save_button_found: false,
                save_button_enabled: false,
            }
        );
    }

    #[test]
    fn 日本語の文言セットでは英語のボタンは見つからない() {
        let state = item_page_state(
            &JA,
            None,
            &[],
            &[el(1).text(" Save draft "), el(2).text("Submit for review")],
        );
        assert_eq!(
            state,
            ItemPageState {
                status_text: None,
                description_found: false,
                description_editable: false,
                save_button_found: false,
                save_button_enabled: false,
            }
        );
    }
}

mod parse_status {
    use super::*;

    #[test]
    fn ステータス行の値を読む() {
        assert_eq!(
            parse_status(&JA, Some("アイテム\nステータス: 審査待ち\nパッケージ")),
            Some("審査待ち".to_string())
        );
    }

    #[test]
    fn 全角のコロン() {
        assert_eq!(
            parse_status(&JA, Some("ステータス：公開済み")),
            Some("公開済み".to_string())
        );
    }

    #[test]
    fn 日本語は行頭でなくてもラベルを読む() {
        assert_eq!(
            parse_status(&JA, Some("アイテムのステータス: 公開済み")),
            Some("公開済み".to_string())
        );
    }

    #[test]
    fn ステータス行が無い() {
        assert_eq!(parse_status(&JA, Some("なし")), None);
    }

    #[test]
    fn 英語は行頭のラベルを読む() {
        assert_eq!(
            parse_status(&EN, Some("Item\nStatus: Published\nPackage")),
            Some("Published".to_string())
        );
    }

    #[test]
    fn 英語は行頭の空白と全角のコロンを受ける() {
        assert_eq!(
            parse_status(&EN, Some("  Status：Pending review")),
            Some("Pending review".to_string())
        );
    }

    #[test]
    fn 英語は文中の別の文の_status_には当たらない() {
        assert_eq!(
            parse_status(&EN, Some("Check the review status: see help")),
            None
        );
    }

    #[test]
    fn 英語は行の途中のラベルには当たらない() {
        assert_eq!(parse_status(&EN, Some("Item status: Draft")), None);
    }

    #[test]
    fn 日本語の文言セットでは英語のラベルを読まない() {
        assert_eq!(parse_status(&JA, Some("Status: Published")), None);
    }

    #[test]
    fn 値が空なら次の行は読まず見つからない扱いにする() {
        assert_eq!(parse_status(&JA, Some("ステータス:\nパッケージ")), None);
        assert_eq!(parse_status(&EN, Some("Status:\nPackage")), None);
    }
}
