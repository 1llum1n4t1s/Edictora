//! 覆われていて押せなかったときのエラー文（`point` の結果から組み立てる）

use edictora::dashboard::selectors::{OFFSCREEN_COVER, covered_error_message};
use serde_json::json;

mod covered_error_message {
    use super::*;

    #[test]
    fn 覆っていた要素と枠と画面の大きさを含める() {
        let point = json!({
            "x": 640.4, "y": 812.6, "hit": false,
            "cover": "div[role=option]「英語 – en」",
            "rect": { "left": 600, "top": 790, "width": 81, "height": 45 },
            "viewport": { "width": 1280, "height": 900 }
        });
        assert_eq!(
            covered_error_message("言語の選択肢（ja）", &point),
            "言語の選択肢（ja）が他の要素に覆われていて押せません（中心にあった要素: div[role=option]「英語 – en」、中心: (640, 813)、要素の枠: 左 600・上 790・幅 81・高さ 45、画面: 1280×900）"
        );
    }

    #[test]
    fn 項目が無ければ従来の文だけにする() {
        let point = json!({ "hit": false });
        assert_eq!(
            covered_error_message("保存ボタン", &point),
            "保存ボタンが他の要素に覆われていて押せません"
        );
    }

    #[test]
    fn 画面の外の印は文に直す() {
        let point = json!({ "hit": false, "cover": OFFSCREEN_COVER });
        assert_eq!(
            covered_error_message("保存ボタン", &point),
            "保存ボタンが他の要素に覆われていて押せません（中心にあった要素: （要素なし: 中心が画面の外））"
        );
    }

    #[test]
    fn 覆っていた要素だけ() {
        let point = json!({ "cover": "div" });
        assert_eq!(
            covered_error_message("保存ボタン", &point),
            "保存ボタンが他の要素に覆われていて押せません（中心にあった要素: div）"
        );
    }

    #[test]
    fn 覆っていた要素が文字列でなければ出さない() {
        let point = json!({ "cover": 1 });
        assert_eq!(
            covered_error_message("保存ボタン", &point),
            "保存ボタンが他の要素に覆われていて押せません"
        );
    }

    #[test]
    fn 中心の座標だけ() {
        let point = json!({ "x": 10, "y": 20 });
        assert_eq!(
            covered_error_message("保存ボタン", &point),
            "保存ボタンが他の要素に覆われていて押せません（中心: (10, 20)）"
        );
    }

    #[test]
    fn 中心の座標は四捨五入して負数は絶対値が大きい側へ丸める() {
        let point = json!({ "x": -0.5, "y": 0.5 });
        assert_eq!(
            covered_error_message("保存ボタン", &point),
            "保存ボタンが他の要素に覆われていて押せません（中心: (-1, 1)）"
        );
    }

    #[test]
    fn 中心の座標の片方が欠けていれば出さない() {
        let point = json!({ "x": 10 });
        assert_eq!(
            covered_error_message("保存ボタン", &point),
            "保存ボタンが他の要素に覆われていて押せません"
        );
    }

    #[test]
    fn 要素の枠だけ() {
        let point = json!({ "rect": { "left": 1, "top": 2, "width": 3, "height": 4 } });
        assert_eq!(
            covered_error_message("保存ボタン", &point),
            "保存ボタンが他の要素に覆われていて押せません（要素の枠: 左 1・上 2・幅 3・高さ 4）"
        );
    }

    #[test]
    fn 要素の枠の1項目が欠けていれば出さない() {
        let point = json!({ "rect": { "left": 1, "top": 2, "width": 3 } });
        assert_eq!(
            covered_error_message("保存ボタン", &point),
            "保存ボタンが他の要素に覆われていて押せません"
        );
    }

    #[test]
    fn 画面の大きさだけ() {
        let point = json!({ "viewport": { "width": 1280, "height": 900 } });
        assert_eq!(
            covered_error_message("保存ボタン", &point),
            "保存ボタンが他の要素に覆われていて押せません（画面: 1280×900）"
        );
    }

    #[test]
    fn 画面の大きさの片方が欠けていれば出さない() {
        let point = json!({ "viewport": { "width": 1280 } });
        assert_eq!(
            covered_error_message("保存ボタン", &point),
            "保存ボタンが他の要素に覆われていて押せません"
        );
    }
}
