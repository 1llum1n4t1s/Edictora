//! C# の DashboardUrls.test.cs の移植

mod common;

use common::ITEM_A as ITEM;
use edictora::dashboard::urls::{
    ROOT, edit_url, is_edit_page_of, is_privacy_page_of, privacy_url, try_parse_publisher_id,
};
use edictora::logging::{redact, redact_account, redact_diagnostics};

// テスト用の架空の publisherId（実在の値は使わない）
const PUBLISHER: &str = "00000000-1111-2222-3333-444444444444";

/// 架空の publisherId を持つダッシュボードの URL（後ろに足す部分つき）
fn dashboard(rest: &str) -> String {
    format!("https://chrome.google.com/webstore/devconsole/{PUBLISHER}{rest}")
}

mod try_parse_publisher_id {
    use super::*;

    /// 取り出せた publisherId（取り出せなければ None）
    fn parse(url: &str) -> Option<String> {
        try_parse_publisher_id(Some(url))
    }

    /// 長さを指定した、英数字だけの識別子を持つ URL
    fn with_id(id: &str) -> String {
        format!("https://chrome.google.com/webstore/devconsole/{id}")
    }

    #[test]
    fn ダッシュボードのurlから取り出す() {
        assert_eq!(parse(&dashboard("")), Some(PUBLISHER.to_string()));
    }

    #[test]
    fn アイテムの編集画面のurlからも取り出す() {
        assert_eq!(
            parse(&dashboard(&format!("/{ITEM}/edit?hl=ja"))),
            Some(PUBLISHER.to_string())
        );
    }

    #[test]
    fn 識別子の後ろのクエリとフラグメントは含めない() {
        assert_eq!(parse(&dashboard("?hl=ja#top")), Some(PUBLISHER.to_string()));
    }

    #[test]
    fn ホストと固定のパスは大文字小文字を区別しない() {
        assert_eq!(
            parse(&format!(
                "https://CHROME.Google.com/WebStore/DevConsole/{PUBLISHER}"
            )),
            Some(PUBLISHER.to_string())
        );
    }

    #[test]
    fn 識別子の大文字小文字はそのまま返す() {
        assert_eq!(
            parse(&with_id("AbCdEfGh-12")),
            Some("AbCdEfGh-12".to_string())
        );
    }

    #[test]
    fn 二重のスラッシュ_空の区切り_は読み飛ばす() {
        assert_eq!(
            parse(&format!(
                "https://chrome.google.com/webstore//devconsole//{PUBLISHER}"
            )),
            Some(PUBLISHER.to_string())
        );
    }

    #[test]
    fn ポート番号があってもホストで判定する() {
        assert_eq!(
            parse(&format!(
                "https://chrome.google.com:443/webstore/devconsole/{PUBLISHER}"
            )),
            Some(PUBLISHER.to_string())
        );
    }

    #[test]
    fn urlが無ければ対象外() {
        assert_eq!(try_parse_publisher_id(None), None);
    }

    #[test]
    fn urlの形でない文字列は対象外() {
        assert_eq!(parse("not a url"), None);
    }

    #[test]
    fn 入口のurlは対象外() {
        assert_eq!(parse(ROOT), None);
    }

    #[test]
    fn パスが短すぎるurlは対象外() {
        assert_eq!(parse("https://chrome.google.com/webstore/devconsole"), None);
    }

    #[test]
    fn ログイン画面は対象外() {
        assert_eq!(parse("https://accounts.google.com/signin"), None);
    }

    #[test]
    fn ほかのサイトの同じパスは対象外() {
        assert_eq!(
            parse(&format!(
                "https://evil.example/webstore/devconsole/{PUBLISHER}"
            )),
            None
        );
    }

    #[test]
    fn ホストが前方一致するだけのサイトは対象外() {
        assert_eq!(
            parse(&format!(
                "https://chrome.google.com.evil.example/webstore/devconsole/{PUBLISHER}"
            )),
            None
        );
    }

    #[test]
    fn httpは対象外() {
        assert_eq!(
            parse(&format!(
                "http://chrome.google.com/webstore/devconsole/{PUBLISHER}"
            )),
            None
        );
    }

    #[test]
    fn 先頭のパスがwebstoreでなければ対象外() {
        assert_eq!(
            parse(&format!(
                "https://chrome.google.com/store/devconsole/{PUBLISHER}"
            )),
            None
        );
    }

    #[test]
    fn 二番目のパスがdevconsoleでなければ対象外() {
        assert_eq!(
            parse(&format!(
                "https://chrome.google.com/webstore/detail/{PUBLISHER}"
            )),
            None
        );
    }

    #[test]
    fn 識別子が7文字なら対象外() {
        assert_eq!(parse(&with_id("abcdefg")), None);
    }

    #[test]
    fn 識別子が8文字ちょうどなら取り出す() {
        assert_eq!(parse(&with_id("abcdefgh")), Some("abcdefgh".to_string()));
    }

    #[test]
    fn 識別子が64文字ちょうどなら取り出す() {
        let id = "a".repeat(64);

        assert_eq!(parse(&with_id(&id)), Some(id));
    }

    #[test]
    fn 識別子が65文字なら対象外() {
        assert_eq!(parse(&with_id(&"a".repeat(65))), None);
    }

    #[test]
    fn 識別子のハイフンは受け付ける() {
        assert_eq!(parse(&with_id("a-b-c-d-e")), Some("a-b-c-d-e".to_string()));
    }

    #[test]
    fn 識別子のアンダースコアは受け付けない() {
        assert_eq!(parse(&with_id("abcdefg_h")), None);
    }

    #[test]
    fn 識別子のドットは受け付けない() {
        assert_eq!(parse(&with_id("abcdefg.h")), None);
    }

    #[test]
    fn 識別子のasciiでない英字は受け付けない() {
        // é は alphanumeric だが ASCII ではない（8 文字として数えても弾く）
        assert_eq!(parse(&with_id("abcdefgé")), None);
    }

    #[test]
    fn 識別子の日本語は受け付けない() {
        assert_eq!(parse(&with_id("あいうえおかきく")), None);
    }
}

mod edit_url {
    use super::*;

    #[test]
    fn 編集画面のurlを作る() {
        assert_eq!(
            edit_url(PUBLISHER, ITEM),
            dashboard(&format!("/{ITEM}/edit"))
        );
    }

    #[test]
    fn 作ったurlはそのアイテムの編集画面と判定される() {
        assert!(is_edit_page_of(Some(&edit_url(PUBLISHER, ITEM)), ITEM));
    }

    #[test]
    fn ダッシュボードの入口は編集画面ではない() {
        assert!(!is_edit_page_of(Some(&dashboard("")), ITEM));
    }
}

mod privacy_url {
    use super::*;

    #[test]
    fn プライバシー_タブのurlを作る() {
        assert_eq!(
            privacy_url(PUBLISHER, ITEM),
            dashboard(&format!("/{ITEM}/edit/privacy"))
        );
    }

    #[test]
    fn 作ったurlはそのアイテムのプライバシー_タブと判定される() {
        assert!(is_privacy_page_of(
            Some(&privacy_url(PUBLISHER, ITEM)),
            ITEM
        ));
    }

    #[test]
    fn 末尾のスラッシュと大文字小文字の違いは同じ画面() {
        let url = format!("{}/", privacy_url(PUBLISHER, ITEM));

        assert!(is_privacy_page_of(Some(&url), &ITEM.to_uppercase()));
    }

    #[test]
    fn 掲載情報の編集画面は対象外() {
        assert!(!is_privacy_page_of(Some(&edit_url(PUBLISHER, ITEM)), ITEM));
    }

    #[test]
    fn 別のアイテムは対象外() {
        assert!(!is_privacy_page_of(
            Some(&privacy_url(PUBLISHER, ITEM)),
            "ponmlkjihgfedcbaponmlkjihgfedcba"
        ));
    }

    #[test]
    fn 別のタブは対象外() {
        assert!(!is_privacy_page_of(
            Some(&dashboard(&format!("/{ITEM}/edit/listing"))),
            ITEM
        ));
    }

    #[test]
    fn ダッシュボードでないurlは対象外() {
        assert!(!is_privacy_page_of(
            Some("https://accounts.google.com/signin"),
            ITEM
        ));
    }

    #[test]
    fn urlが無ければ対象外() {
        assert!(!is_privacy_page_of(None, ITEM));
    }

    #[test]
    fn プライバシー_タブは編集画面のurlではない() {
        // open_item の確認に取り違えない
        assert!(!is_edit_page_of(Some(&privacy_url(PUBLISHER, ITEM)), ITEM));
    }
}

// 以下は logging.rs の redact 系のテスト。対象の実装は別の単位の担当範囲なので、形は変えず、
// そちらのテストへ移す提案を報告する
#[test]
fn redact_ログに出す文字列からpublisher_idを伏せる() {
    let text =
        format!("移動先: https://chrome.google.com/webstore/devconsole/{PUBLISHER}/{ITEM}/edit");

    let redacted = redact(&text);

    assert!(!redacted.contains(PUBLISHER));
    assert!(redacted.contains(&format!("devconsole/<publisher>/{ITEM}/edit")));
    // 2 回通しても変わらない
    assert_eq!(redacted, redact(&redacted));
}

// 実画面のアカウント ボタンの名前と同じ形（氏名・アドレスは架空の値）
#[test]
fn redact_account_アカウントボタンの氏名とメールアドレスを伏せる() {
    let ja = r#"button "Google アカウント: Taro Example (taro.example@example.com), Google メンバーシップ" {expanded=false}"#;
    let en = r#"button "Google Account: 山田 花子 (hanako+cws@mail.example.co.jp)" @1,2,3,4"#;

    let ja_r = redact_account(ja);
    let en_r = redact_account(en);

    assert_eq!(
        ja_r,
        r#"button "Google アカウント: <name> (<email>), Google メンバーシップ" {expanded=false}"#
    );
    assert_eq!(
        en_r,
        r#"button "Google Account: <name> (<email>)" @1,2,3,4"#
    );
    // 2 回通しても変わらない
    assert_eq!(ja_r, redact_account(&ja_r));
}

#[test]
fn redact_account_本文中のメールアドレスも伏せ_ほかの文字列は変えない() {
    let text = r#"textbox "説明" value="お問い合わせ: support@example.com まで。Google アカウントの設定は不要です""#;

    assert_eq!(
        redact_account(text),
        r#"textbox "説明" value="お問い合わせ: <email> まで。Google アカウントの設定は不要です""#
    );
    // @ を含んでもアドレスの形でなければ変えない
    let plain = r#"text "@x,y,w,h の矩形" link "user@localhost""#;
    assert_eq!(redact_account(plain), plain);
}

#[test]
fn redact_diagnostics_publisher_idと氏名とメールアドレスをまとめて伏せる() {
    let text = format!(
        "url: https://chrome.google.com/webstore/devconsole/{PUBLISHER}/{ITEM}/edit\n\
         option \"投稿者\" {{selected=true data-value=\"{PUBLISHER}\"}}\n\
         button \"Google アカウント: Taro Example (taro@example.com)\""
    );

    let redacted = redact_diagnostics(&text, PUBLISHER);

    assert!(!redacted.contains(PUBLISHER));
    assert!(!redacted.contains("Taro Example"));
    assert!(!redacted.contains("taro@example.com"));
    assert!(redacted.contains(&format!("devconsole/<publisher>/{ITEM}/edit")));
    assert!(redacted.contains("data-value=\"<publisher>\""));
    assert!(redacted.contains("Google アカウント: <name> (<email>)"));
    // publisherId が空でも、アカウントの伏せ字は行う
    assert!(!redact_diagnostics(&text, "").contains("taro@example.com"));
}
