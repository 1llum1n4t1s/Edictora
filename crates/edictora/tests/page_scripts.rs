//! 埋め込んだページ内スクリプト（page-scripts/dist/edictora.js）の組み立てと、Rust 側との取り決めを確かめる。Rust 版で足したテスト。
//!
//! ページ内スクリプトそのものの振る舞い（何を集め、何を返すか）は、page-scripts の `bun test`（偽 DOM）が確かめる。
//! ここは Rust だけが両側を見られるもの（定数・キー名の一致、式の組み立て、ページ側が持ってはいけないもの）に絞る。

use edictora::dashboard::page_scripts::{
    BUNDLE, GUIDE_PLACEHOLDER, collect, collect_slot, element, kinds, prelude, value,
};
use edictora::dashboard::selectors::{
    ELEMENT_GONE_MARKER, OFFSCREEN_COVER, parse_elements, parse_strings,
};
use edictora::dashboard::text::{EN, JA};
use serde_json::json;

/// `window.__edictora.<call>` を評価する式（導入部つき）の期待値
fn expression(prelude: &str, call: &str) -> String {
    format!("(() => {{\n{prelude}\nreturn window.__edictora.{call};\n}})()")
}

mod prelude_導入部 {
    use super::*;

    #[test]
    fn 案内通知の語がある言語ではその文言を差し込む() {
        let guide = "\"ガイドやヒント\"";

        assert_eq!(prelude(&JA), BUNDLE.replace(GUIDE_PLACEHOLDER, guide));
    }

    #[test]
    fn 案内通知の語が無い言語ではnullを差し込む() {
        // 空文字だと includes("") が常に真になり、すべてのダイアログが除外されるので null にする
        assert_eq!(prelude(&EN), BUNDLE.replace(GUIDE_PLACEHOLDER, "null"));
    }

    #[test]
    fn 差し込み位置の印は残らない() {
        assert!(!prelude(&EN).contains(GUIDE_PLACEHOLDER));
    }

    #[test]
    fn 言語ごとに別の導入部() {
        assert_ne!(prelude(&JA), prelude(&EN));
    }
}

mod 式の組み立て {
    use super::*;

    #[test]
    fn collect_種類名だけを埋め込む() {
        assert_eq!(
            collect(&JA, kinds::TEXT_INPUT),
            expression(prelude(&JA), "collect(\"textInput\")")
        );
    }

    #[test]
    fn collect_画像の入力の種類名も同じ形() {
        assert_eq!(
            collect(&JA, kinds::FILE_INPUT),
            expression(prelude(&JA), "collect(\"fileInput\")")
        );
    }

    #[test]
    fn collect_slot_種類名とスロットの位置を埋め込む() {
        assert_eq!(
            collect_slot(&JA, kinds::IMAGE_BUTTON, 2),
            expression(prelude(&JA), "collectSlot(\"imageButton\", 2)")
        );
    }

    #[test]
    fn element_種類名と位置を埋め込み_ファイルのパスは入らない() {
        assert_eq!(
            element(&JA, kinds::FILE_INPUT, 4),
            expression(prelude(&JA), "element(\"fileInput\", 4)")
        );
    }

    #[test]
    fn value_種類名と位置を埋め込む() {
        assert_eq!(
            value(&JA, kinds::TEXTAREA, 3),
            expression(prelude(&JA), "value(\"textarea\", 3)")
        );
    }

    #[test]
    fn 式の導入部は画面の言語のもの() {
        assert_eq!(
            collect(&EN, kinds::BUTTON),
            expression(prelude(&EN), "collect(\"button\")")
        );
    }
}

mod ページ側との取り決め {
    use super::*;

    #[test]
    fn 要素が消えた印はページ側が返す形と一致する() {
        // 利用者向けの文は Rust 側で作るので、ページ側は固定の印と種類名だけを投げる
        assert!(BUNDLE.contains(&format!("\"{ELEMENT_GONE_MARKER}\" + kind")));
    }

    #[test]
    fn 画面の外の印はページ側が返す形と一致する() {
        assert!(BUNDLE.contains(&format!("\"{OFFSCREEN_COVER}\"")));
    }

    #[test]
    fn 要素の種類名はページ側の収集の種類と一致する() {
        let names = [
            kinds::COMBOBOX,
            kinds::OPTION,
            kinds::BUTTON,
            kinds::TEXTAREA,
            kinds::TEXT_INPUT,
            kinds::DIALOG_BUTTON,
            kinds::DIALOG_CHECKBOX,
            kinds::CHECKBOX,
            kinds::FILE_INPUT,
            kinds::SLOT_IMAGE,
            kinds::IMAGE_BUTTON,
            kinds::LISTBOX_OPTION,
        ];

        let missing: Vec<&str> = names
            .into_iter()
            .filter(|k| !BUNDLE.contains(&format!("{k}: ")))
            .collect();

        assert_eq!(missing, Vec::<&str>::new());
    }

    #[test]
    fn 選択肢の値を返すキー名はselectors側の読み取りと一致する() {
        assert!(BUNDLE.contains("dataValue: "));
    }

    #[test]
    fn ページ側は日本語の利用者向けの文を持たない() {
        assert!(!BUNDLE.contains("要素が画面から消えました"));
    }

    #[test]
    fn ページ側は選択肢を選ぶ判断を持たない_カテゴリの文言() {
        assert!(!BUNDLE.contains("カテゴリ"));
    }

    #[test]
    fn ページ側は選択肢を選ぶ判断を持たない_カテゴリのキー() {
        assert!(!BUNDLE.contains("CATEGORY_"));
    }

    #[test]
    fn ページ側は要素をクリックしない() {
        // 押すのは CDP の実際のマウス入力（ページ内スクリプトから .click() しない）
        assert!(!BUNDLE.contains(".click()"));
    }

    #[test]
    fn ページ側は画像をアップロードや並べ替えで直接操作しない() {
        assert!(!BUNDLE.contains("DataTransfer"));
    }
}

// selectors/mod.rs の parse_elements / parse_strings のテスト（element_selectors から移した assertion を含む）。
// 対象の実装は selectors/mod.rs（別の単位の担当範囲）なので、形は変えず、そちらのテストへ移す提案を報告する
#[test]
fn 収集結果の変換() {
    let elements = parse_elements(&json!([
        { "index": 2, "tag": "input", "text": "", "label": "公式 URL", "disabled": false, "readOnly": true,
          "type": "url", "expanded": null, "checked": null },
        { "index": 5, "tag": "div", "text": "言語", "label": "", "disabled": true, "readOnly": false,
          "type": "", "expanded": "false", "checked": true },
        // 画像の欄（element_selectors から移した assertion）
        { "index": 2, "tag": "input", "type": "file", "text": "全言語向けアセット",
          "accept": ".png,.jpg,.jpeg",
          "images": [{ "alt": "スクリーンショット 1", "src": "https://lh3.googleusercontent.com/x=w160" }],
          "width": 0, "height": 48 },
        // カテゴリの選択肢（同上）
        { "index": 4, "tag": "li", "text": "機能と UI", "label": "カテゴリ",
          "disabled": false, "readOnly": false, "type": "", "expanded": null, "checked": null,
          "dataValue": "CATEGORY_FUNCTIONALITY_AND_UI", "selected": "true", "group": 1,
          "width": 0, "height": 0 },
        { "index": 5, "tag": "li", "text": "x", "label": "カテゴリ",
          "disabled": false, "readOnly": false, "type": "", "expanded": null, "checked": null,
          "dataValue": "CATEGORY_TOOLS", "selected": "false", "group": 1,
          "width": 10, "height": 20 },
        { "index": 6, "tag": "li", "text": "y", "label": "",
          "disabled": false, "readOnly": false, "type": "", "expanded": null, "checked": null }
    ]));
    assert_eq!(elements.len(), 6);
    assert_eq!(elements[2].accept, ".png,.jpg,.jpeg");
    assert_eq!(elements[2].images.len(), 1);
    assert_eq!(elements[2].images[0].alt, "スクリーンショット 1");
    assert_eq!((elements[2].width, elements[2].height), (0, 48));
    assert_eq!(elements[3].data_value, "CATEGORY_FUNCTIONALITY_AND_UI");
    assert_eq!(elements[3].selected, Some(true));
    assert_eq!(elements[3].group, 1);
    assert_eq!(elements[4].selected, Some(false));
    assert_eq!((elements[4].width, elements[4].height), (10, 20));
    // 属性が無い要素（他の種類）は group が -1、selected が None
    assert_eq!(elements[5].selected, None);
    assert_eq!(elements[5].group, -1);
    assert_eq!(elements[5].data_value, "");
    assert_eq!(elements[0].index, 2);
    assert!(elements[0].read_only);
    assert_eq!(elements[0].r#type, "url");
    assert_eq!(elements[0].expanded, None);
    assert_eq!(elements[1].expanded.as_deref(), Some("false"));
    assert_eq!(elements[1].checked, Some(true));
    assert!(parse_elements(&json!(null)).is_empty());
    assert_eq!(parse_strings(&json!(["a", 1, "b"])), vec!["a", "", "b"]);
}
