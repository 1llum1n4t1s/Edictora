//! ログと診断スナップショットの伏せ字（`logging::redact` / `redact_account` / `redact_diagnostics`）。
//! publisherId・氏名・メールアドレスは、ここで伏せたものだけが外へ出る。値はすべて架空。

mod common;

use common::ITEM_A as ITEM;
use edictora::logging::{redact, redact_account, redact_diagnostics};

// テスト用の架空の publisherId（実在の値は使わない）
const PUBLISHER: &str = "00000000-1111-2222-3333-444444444444";

mod redact {
    use super::*;

    #[test]
    fn a_dashboard_url() {
        let text = format!(
            "移動先: https://chrome.google.com/webstore/devconsole/{PUBLISHER}/{ITEM}/edit"
        );
        assert_eq!(
            redact(&text),
            format!(
                "移動先: https://chrome.google.com/webstore/devconsole/<publisher>/{ITEM}/edit"
            )
        );
    }

    #[test]
    fn an_api_url_and_a_capitalized_path() {
        // Chrome Web Store API の URL（`/v2/publishers/{publisherId}/items/...`）。ダッシュボードの devconsole/ とは別の形
        let text = format!(
            "GET https://chromewebstore.googleapis.com/v2/publishers/{PUBLISHER}/items/{ITEM}:fetchStatus?x=1 / Publishers/{PUBLISHER}"
        );
        assert_eq!(
            redact(&text),
            format!(
                "GET https://chromewebstore.googleapis.com/v2/publishers/<publisher>/items/{ITEM}:fetchStatus?x=1 / Publishers/<publisher>"
            )
        );
    }

    #[test]
    fn a_dashboard_path_in_capitals() {
        assert_eq!(
            redact(&format!("DEVCONSOLE/{PUBLISHER}/x")),
            "DEVCONSOLE/<publisher>/x"
        );
    }

    #[test]
    fn two_urls_in_one_text() {
        let text = format!("devconsole/{PUBLISHER}/a devconsole/{PUBLISHER}/b");
        assert_eq!(
            redact(&text),
            "devconsole/<publisher>/a devconsole/<publisher>/b"
        );
    }

    #[test]
    fn an_id_that_ends_at_a_query() {
        assert_eq!(
            redact(&format!("devconsole/{PUBLISHER}?authuser=1")),
            "devconsole/<publisher>?authuser=1"
        );
    }

    #[test]
    fn an_id_that_ends_at_a_fragment() {
        assert_eq!(
            redact(&format!("devconsole/{PUBLISHER}#top")),
            "devconsole/<publisher>#top"
        );
    }

    #[test]
    fn an_id_that_ends_at_a_double_quote() {
        assert_eq!(
            redact(&format!("href=\"devconsole/{PUBLISHER}\" next")),
            "href=\"devconsole/<publisher>\" next"
        );
    }

    #[test]
    fn an_id_that_ends_at_a_space() {
        assert_eq!(
            redact(&format!("devconsole/{PUBLISHER} next")),
            "devconsole/<publisher> next"
        );
    }

    #[test]
    fn a_path_with_no_id_after_the_slash() {
        assert_eq!(redact("devconsole//x"), "devconsole//x");
    }

    #[test]
    fn a_text_without_an_id() {
        assert_eq!(
            redact("プロファイルを開きました"),
            "プロファイルを開きました"
        );
    }

    #[test]
    fn an_empty_text() {
        assert_eq!(redact(""), "");
    }

    #[test]
    fn a_text_that_is_already_redacted() {
        assert_eq!(
            redact("devconsole/<publisher>/x publishers/<publisher>/items"),
            "devconsole/<publisher>/x publishers/<publisher>/items"
        );
    }
}

mod redact_account {
    use super::*;

    #[test]
    fn a_japanese_account_button() {
        let text = r#"button "Google アカウント: Taro Example (taro.example@example.com), Google メンバーシップ" {expanded=false}"#;
        assert_eq!(
            redact_account(text),
            r#"button "Google アカウント: <name> (<email>), Google メンバーシップ" {expanded=false}"#
        );
    }

    #[test]
    fn an_english_account_button_with_a_japanese_name() {
        let text = r#"button "Google Account: 山田 花子 (hanako+cws@mail.example.co.jp)" @1,2,3,4"#;
        assert_eq!(
            redact_account(text),
            r#"button "Google Account: <name> (<email>)" @1,2,3,4"#
        );
    }

    #[test]
    fn an_account_button_in_lowercase_with_full_width_marks() {
        assert_eq!(
            redact_account("google アカウント：山田（a@b.co）"),
            "google アカウント：<name>（<email>）"
        );
    }

    #[test]
    fn a_name_that_spans_two_lines() {
        // 氏名の欄は改行をまたがない。メールアドレスだけを伏せる
        assert_eq!(
            redact_account("Google Account: A\nB (a@b.co)"),
            "Google Account: A\nB (<email>)"
        );
    }

    #[test]
    fn an_address_in_the_body() {
        let text = r#"textbox "説明" value="お問い合わせ: support@example.com まで。Google アカウントの設定は不要です""#;
        assert_eq!(
            redact_account(text),
            r#"textbox "説明" value="お問い合わせ: <email> まで。Google アカウントの設定は不要です""#
        );
    }

    #[test]
    fn two_addresses_in_one_text() {
        assert_eq!(
            redact_account("a@example.com と b.c@example.co.jp"),
            "<email> と <email>"
        );
    }

    #[test]
    fn an_at_sign_that_is_not_an_address() {
        let text = r#"text "@x,y,w,h の矩形" link "user@localhost""#;
        assert_eq!(redact_account(text), text);
    }

    #[test]
    fn a_text_that_is_already_redacted() {
        let text = r#"button "Google Account: <name> (<email>)""#;
        assert_eq!(redact_account(text), text);
    }

    #[test]
    fn an_empty_text() {
        assert_eq!(redact_account(""), "");
    }
}

mod redact_diagnostics {
    use super::*;

    fn snapshot() -> String {
        format!(
            "url: https://chrome.google.com/webstore/devconsole/{PUBLISHER}/{ITEM}/edit\n\
             option \"投稿者\" {{selected=true data-value=\"{PUBLISHER}\"}}\n\
             button \"Google アカウント: Taro Example (taro@example.com)\""
        )
    }

    #[test]
    fn a_snapshot_with_the_publisher_id_and_the_account() {
        assert_eq!(
            redact_diagnostics(&snapshot(), PUBLISHER),
            format!(
                "url: https://chrome.google.com/webstore/devconsole/<publisher>/{ITEM}/edit\n\
                 option \"投稿者\" {{selected=true data-value=\"<publisher>\"}}\n\
                 button \"Google アカウント: <name> (<email>)\""
            )
        );
    }

    #[test]
    fn an_empty_publisher_id() {
        // 空の publisherId は置き換えない（全文字の間に挿入されてしまうため）。URL とアカウントの伏せ字は行う
        assert_eq!(
            redact_diagnostics(&snapshot(), ""),
            format!(
                "url: https://chrome.google.com/webstore/devconsole/<publisher>/{ITEM}/edit\n\
                 option \"投稿者\" {{selected=true data-value=\"{PUBLISHER}\"}}\n\
                 button \"Google アカウント: <name> (<email>)\""
            )
        );
    }
}
