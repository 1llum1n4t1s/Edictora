//! 掲載画像（`input[type=file]` の置き場・画像の alt・削除ボタン）の選び方

use edictora::dashboard::PageImage;
use edictora::dashboard::selectors::{
    ElementInfo, delete_image_label, ensure_image_alts, ensure_image_click_allowed,
    expected_image_alt, image_error_messages, pick_delete_button, pick_image_slot,
};
use edictora::dashboard::text::JA;
use edictora::images::ImageSlot;

use crate::support::{dashboard, el};

/// 実画面（2026-11-15、Vuora・SearchClock）の `input[type=file]` 1 つ分。text はその入力を含む枠の文字列
fn file_input(index: i32, text: &str, images: &[(&str, &str)]) -> ElementInfo {
    ElementInfo {
        index,
        tag: "input".to_string(),
        r#type: "file".to_string(),
        accept: ".png,.jpg,.jpeg".to_string(),
        text: text.to_string(),
        images: images
            .iter()
            .map(|(alt, src)| PageImage {
                alt: alt.to_string(),
                src: src.to_string(),
            })
            .collect(),
        ..ElementInfo::default()
    }
}

const ICON: &str = "ショップ アイコン\n128x128 ピクセル\nアイコンが画像に関するガイドラインに沿っているか確認してください";
const LOCALIZED: &str = "ローカライズ版アセット\nローカライズ版プロモーション動画\nYouTube 動画の URL を入力してください。\nローカライズ版スクリーンショット\n指定できるのは 5 枚までです\n1280x800 または 640x400\nJPEG または 24 ビット PNG（アルファなし）\n少なくとも 1 枚指定してください";
const GLOBAL: &str = "全言語向けアセット\n全言語向けプロモーション動画\nYouTube 動画の URL を入力してください。\n全言語向けスクリーンショット\n指定できるのは 5 枚までです\n1280x800 または 640x400\nJPEG または 24 ビット PNG（アルファなし）\n少なくとも 1 枚指定してください";
const TILE: &str =
    "プロモーション タイル（小）\n440×280 キャンバス\nJPEG または 24 ビット PNG（アルファなし）";
const MARQUEE: &str = "マーキー プロモーション タイル\n1400×560 キャンバス\nJPEG または 24 ビット PNG（アルファなし）";

/// 複数言語のアイテムの 5 つの入力（アイコン・ローカライズ版・全言語向け・小タイル・マーキー）
fn multi_language_inputs() -> Vec<ElementInfo> {
    vec![
        file_input(0, ICON, &[]),
        file_input(1, LOCALIZED, &[]),
        file_input(2, GLOBAL, &[]),
        file_input(3, TILE, &[]),
        file_input(4, MARQUEE, &[]),
    ]
}

/// 言語が 1 つのアイテム（SearchClock）の 4 つの入力。ローカライズ版の置き場が無い
fn single_language_inputs() -> Vec<ElementInfo> {
    vec![
        file_input(0, ICON, &[]),
        file_input(1, GLOBAL, &[]),
        file_input(2, TILE, &[]),
        file_input(3, MARQUEE, &[]),
    ]
}

const NOT_FOUND_ICON: &str = "画像の置き場「ショップ アイコン」が見つかりません";

mod pick_image_slot {
    use super::*;

    #[test]
    fn ストア_アイコンは寸法だけで選ぶ() {
        // 実画面の見出しは「ショップ アイコン」。全言語向け・ローカライズ版の見出しは持たない
        let inputs = multi_language_inputs();
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::Icon),
            Ok(&inputs[0])
        );
    }

    #[test]
    fn 小タイルは寸法だけで選ぶ() {
        let inputs = multi_language_inputs();
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::SmallTile),
            Ok(&inputs[3])
        );
    }

    #[test]
    fn マーキーは寸法だけで選ぶ() {
        let inputs = multi_language_inputs();
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::Marquee),
            Ok(&inputs[4])
        );
    }

    #[test]
    fn 同じ寸法のスクリーンショットは全言語向けの見出しで分ける() {
        let inputs = multi_language_inputs();
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::GlobalScreenshots),
            Ok(&inputs[2])
        );
    }

    #[test]
    fn 同じ寸法のスクリーンショットはローカライズ版の見出しで分ける() {
        let inputs = multi_language_inputs();
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::LocalizedScreenshots),
            Ok(&inputs[1])
        );
    }

    #[test]
    fn 言語が1つのアイテムにはローカライズ版の置き場が無いので止まる() {
        assert_eq!(
            pick_image_slot(
                &JA,
                &single_language_inputs(),
                ImageSlot::LocalizedScreenshots
            ),
            Err(dashboard(
                "画像の置き場「ローカライズ版スクリーンショット」が見つかりません"
            ))
        );
    }

    #[test]
    fn 言語が1つのアイテムでも全言語向けは選べる() {
        let inputs = single_language_inputs();
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::GlobalScreenshots),
            Ok(&inputs[1])
        );
    }

    #[test]
    fn 同じ置き場が2つあれば止める() {
        let mut inputs = multi_language_inputs();
        inputs.push(file_input(5, TILE, &[]));
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::SmallTile),
            Err(dashboard(
                "画像の置き場「プロモーション タイル（小）」の候補が 2 個あり、どれか特定できません"
            ))
        );
    }

    #[test]
    fn 見出しが無い枠は全言語向けの候補にしない() {
        let inputs = [file_input(
            0,
            "スクリーンショット\n1280x800 または 640x400",
            &[],
        )];
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::GlobalScreenshots),
            Err(dashboard(
                "画像の置き場「全言語向けスクリーンショット」が見つかりません"
            ))
        );
    }

    #[test]
    fn 見出しが無い枠はローカライズ版の候補にしない() {
        let inputs = [file_input(
            0,
            "スクリーンショット\n1280x800 または 640x400",
            &[],
        )];
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::LocalizedScreenshots),
            Err(dashboard(
                "画像の置き場「ローカライズ版スクリーンショット」が見つかりません"
            ))
        );
    }

    #[test]
    fn 両方の見出しを持つ枠はスクリーンショットの候補にしない() {
        let text = format!("{GLOBAL}\n{LOCALIZED}");
        let inputs = [file_input(0, &text, &[])];
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::GlobalScreenshots),
            Err(dashboard(
                "画像の置き場「全言語向けスクリーンショット」が見つかりません"
            ))
        );
    }

    #[test]
    fn ローカライズ版の見出しを持つ枠はアイコンの候補にしない() {
        let text = format!("{LOCALIZED}\n128x128");
        let inputs = [file_input(0, &text, &[])];
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::Icon),
            Err(dashboard(NOT_FOUND_ICON))
        );
    }

    #[test]
    fn png_を受け付けない入力は候補にしない() {
        let mut inputs = multi_language_inputs();
        inputs[3].accept = ".jpg".to_string();
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::SmallTile),
            Err(dashboard(
                "画像の置き場「プロモーション タイル（小）」が見つかりません"
            ))
        );
    }

    #[test]
    fn 無効な入力は候補にしない() {
        let mut inputs = multi_language_inputs();
        inputs[4].disabled = true;
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::Marquee),
            Err(dashboard(
                "画像の置き場「マーキー プロモーション タイル」が見つかりません"
            ))
        );
    }

    #[test]
    fn ファイル入力でない要素は候補にしない() {
        let mut inputs = multi_language_inputs();
        inputs[0].r#type = "text".to_string();
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::Icon),
            Err(dashboard(NOT_FOUND_ICON))
        );
    }

    #[test]
    fn input_でない要素は候補にしない() {
        let mut inputs = multi_language_inputs();
        inputs[0].tag = "div".to_string();
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::Icon),
            Err(dashboard(NOT_FOUND_ICON))
        );
    }

    #[test]
    fn 寸法の区切りが半角の_x() {
        let inputs = [file_input(
            0,
            "プロモーション タイル（小）\n440x280 キャンバス",
            &[],
        )];
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::SmallTile),
            Ok(&inputs[0])
        );
    }

    #[test]
    fn 寸法の区切りが大文字の_x() {
        let inputs = [file_input(0, "ショップ アイコン\n128X128 ピクセル", &[])];
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::Icon),
            Ok(&inputs[0])
        );
    }

    #[test]
    fn 寸法の区切りの前後に空白がある() {
        let inputs = [file_input(0, "ショップ アイコン\n128 × 128 ピクセル", &[])];
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::Icon),
            Ok(&inputs[0])
        );
    }

    #[test]
    fn 別の寸法の枠は選ばない() {
        let inputs = [file_input(0, "ショップ アイコン\n256x256 ピクセル", &[])];
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::Icon),
            Err(dashboard(NOT_FOUND_ICON))
        );
    }

    #[test]
    fn 寸法の前に桁が続く数字は選ばない() {
        let inputs = [file_input(0, "ショップ アイコン\n1128x128 ピクセル", &[])];
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::Icon),
            Err(dashboard(NOT_FOUND_ICON))
        );
    }

    #[test]
    fn 寸法の後ろに桁が続く数字は選ばない() {
        let inputs = [file_input(0, "ショップ アイコン\n128x1280 ピクセル", &[])];
        assert_eq!(
            pick_image_slot(&JA, &inputs, ImageSlot::Icon),
            Err(dashboard(NOT_FOUND_ICON))
        );
    }
}

mod expected_image_alt {
    use super::*;

    #[test]
    fn スクリーンショットは1始まりの番号を付ける() {
        assert_eq!(
            expected_image_alt(&JA, ImageSlot::GlobalScreenshots, 2),
            "スクリーンショット 3"
        );
    }

    #[test]
    fn アイコン() {
        assert_eq!(
            expected_image_alt(&JA, ImageSlot::Icon, 0),
            "ショップ アイコン"
        );
    }

    #[test]
    fn 小タイル() {
        assert_eq!(
            expected_image_alt(&JA, ImageSlot::SmallTile, 0),
            "プロモーション タイル（小）"
        );
    }

    #[test]
    fn マーキー() {
        assert_eq!(
            expected_image_alt(&JA, ImageSlot::Marquee, 0),
            "マーキー プロモーション タイル"
        );
    }
}

mod ensure_image_alts {
    use super::*;

    fn image(alt: &str) -> PageImage {
        PageImage {
            alt: alt.to_string(),
            src: String::new(),
        }
    }

    #[test]
    fn 画面が付ける並びどおり() {
        let images = [image("スクリーンショット 1"), image("スクリーンショット 2")];
        assert_eq!(
            ensure_image_alts(&JA, ImageSlot::LocalizedScreenshots, &images),
            Ok(())
        );
    }

    #[test]
    fn 画像が無い() {
        assert_eq!(ensure_image_alts(&JA, ImageSlot::SmallTile, &[]), Ok(()));
    }

    #[test]
    fn 並びが入れ替わっていれば最初の違いで止める() {
        let images = [image("スクリーンショット 2"), image("スクリーンショット 1")];
        assert_eq!(
            ensure_image_alts(&JA, ImageSlot::GlobalScreenshots, &images),
            Err(dashboard(
                "「全言語向けスクリーンショット」の 1 枚目の画像の alt は「スクリーンショット 2」で、想定の「スクリーンショット 1」と違います"
            ))
        );
    }

    #[test]
    fn 別のスロットの画像が混ざっている() {
        assert_eq!(
            ensure_image_alts(&JA, ImageSlot::Marquee, &[image("スクリーンショット 1")]),
            Err(dashboard(
                "「マーキー プロモーション タイル」の 1 枚目の画像の alt は「スクリーンショット 1」で、想定の「マーキー プロモーション タイル」と違います"
            ))
        );
    }

    #[test]
    fn 画面の_alt_の前後の空白は無視する() {
        assert_eq!(
            ensure_image_alts(&JA, ImageSlot::Icon, &[image(" ショップ アイコン ")]),
            Ok(())
        );
    }
}

fn button(index: i32, label: &str) -> ElementInfo {
    ElementInfo {
        label: label.to_string(),
        ..el(index)
    }
}

mod delete_image_label {
    use super::*;

    #[test]
    fn 前後の空白を除いた_alt_に接頭辞を付ける() {
        assert_eq!(
            delete_image_label(&JA, " スクリーンショット 1 "),
            "画像を削除 スクリーンショット 1"
        );
    }
}

mod pick_delete_button {
    use super::*;

    fn buttons() -> Vec<ElementInfo> {
        vec![
            button(0, "画像を削除 スクリーンショット 1"),
            button(1, "画像を左に移動して並べ替え: スクリーンショット 1"),
            button(2, "画像を右に移動して並べ替え: スクリーンショット 1"),
            button(3, "画像を削除 スクリーンショット 2"),
            button(4, "画像アップロードのステータスを閉じる"),
        ]
    }

    #[test]
    fn aria_label_が完全一致する削除ボタンを選ぶ() {
        let buttons = buttons();
        assert_eq!(
            pick_delete_button(&JA, &buttons, "スクリーンショット 2"),
            Ok(&buttons[3])
        );
    }

    #[test]
    fn 並べ替えのボタンが同じ_alt_を含んでいても削除ボタンだけを選ぶ() {
        let buttons = buttons();
        assert_eq!(
            pick_delete_button(&JA, &buttons, "スクリーンショット 1"),
            Ok(&buttons[0])
        );
    }

    #[test]
    fn 無い_alt_は止める() {
        assert_eq!(
            pick_delete_button(&JA, &buttons(), "スクリーンショット 9"),
            Err(dashboard(
                "「画像を削除 スクリーンショット 9」ボタンが見つかりません"
            ))
        );
    }

    #[test]
    fn 同じラベルが2つなら止める() {
        let mut buttons = buttons();
        buttons.push(button(5, "画像を削除 スクリーンショット 2"));
        assert_eq!(
            pick_delete_button(&JA, &buttons, "スクリーンショット 2"),
            Err(dashboard(
                "「画像を削除 スクリーンショット 2」ボタンが 2 個あり、特定できません"
            ))
        );
    }

    // 実画面（2026-11-16 Clean Reload）: アイコン欄のボタンは「画像を削除 ショップ アイコン」とステータスを閉じるだけ
    #[test]
    fn アイコンの削除ボタンは画面の_alt_の完全一致で選ぶ() {
        let buttons = [
            button(0, "画像を削除 ショップ アイコン"),
            button(1, "画像アップロードのステータスを閉じる"),
        ];
        let alt = expected_image_alt(&JA, ImageSlot::Icon, 0);
        assert_eq!(pick_delete_button(&JA, &buttons, &alt), Ok(&buttons[0]));
    }
}

mod ensure_image_click_allowed {
    use super::*;

    const REFUSED: &str = "「画像を削除」以外の画像のボタンは押しません: ";

    #[test]
    fn 削除ボタンは押してよい() {
        assert_eq!(
            ensure_image_click_allowed(&JA, "画像を削除 スクリーンショット 1"),
            Ok(())
        );
    }

    #[test]
    fn 前後に空白のある削除ボタンも押してよい() {
        assert_eq!(
            ensure_image_click_allowed(&JA, " 画像を削除 ショップ アイコン "),
            Ok(())
        );
    }

    #[test]
    fn 左へ移動する並べ替えは押さない() {
        let label = "画像を左に移動して並べ替え: スクリーンショット 1";
        assert_eq!(
            ensure_image_click_allowed(&JA, label),
            Err(dashboard(&format!("{REFUSED}{label}")))
        );
    }

    #[test]
    fn 右へ移動する並べ替えは押さない() {
        let label = "画像を右に移動して並べ替え: スクリーンショット 1";
        assert_eq!(
            ensure_image_click_allowed(&JA, label),
            Err(dashboard(&format!("{REFUSED}{label}")))
        );
    }

    #[test]
    fn アップロード状況を閉じるボタンは押さない() {
        let label = "画像アップロードのステータスを閉じる";
        assert_eq!(
            ensure_image_click_allowed(&JA, label),
            Err(dashboard(&format!("{REFUSED}{label}")))
        );
    }

    #[test]
    fn 語順の違う削除の文言は押さない() {
        let label = "ショップ アイコンを削除";
        assert_eq!(
            ensure_image_click_allowed(&JA, label),
            Err(dashboard(&format!("{REFUSED}{label}")))
        );
    }

    #[test]
    fn 空のラベルは押さない() {
        assert_eq!(ensure_image_click_allowed(&JA, ""), Err(dashboard(REFUSED)));
    }
}

mod image_error_messages {
    use super::*;

    #[test]
    fn 失敗を表す語を含むメッセージだけを返す() {
        let messages = [
            "画像をアップロードしました",
            "画像のアップロードに失敗しました",
        ];
        assert_eq!(
            image_error_messages(&JA, &messages),
            ["画像のアップロードに失敗しました"]
        );
    }

    #[test]
    fn 常設の案内通知はエラーの語を含んでいても除く() {
        let messages = ["ガイドやヒントが必要な場合は…（常設の案内。除外される）エラー"];
        assert_eq!(image_error_messages(&JA, &messages), Vec::<String>::new());
    }

    #[test]
    fn 成功のメッセージだけならエラーは無い() {
        assert_eq!(
            image_error_messages(&JA, &["画像をアップロードしました"]),
            Vec::<String>::new()
        );
    }
}
