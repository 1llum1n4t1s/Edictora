//! 言語の選択肢（「日本語 – ja」「English – en (Default)」）の読み方と選び方

use edictora::dashboard::selectors::{
    LocaleOption, current_locale_code, locale_codes, parse_locale_option, pick_locale_option,
    single_locale_code,
};
use edictora::dashboard::text::{EN, JA};

use crate::support::{With, dashboard, el};

fn option(name: &str, code: &str, is_default: bool) -> Option<LocaleOption> {
    Some(LocaleOption {
        name: name.to_string(),
        code: code.to_string(),
        is_default,
    })
}

mod parse_locale_option {
    use super::*;

    #[test]
    fn デフォルト表記付きの言語() {
        assert_eq!(
            parse_locale_option(&JA, Some("英語 – en （デフォルト）")),
            option("英語", "en", true)
        );
    }

    #[test]
    fn デフォルト表記のない言語() {
        assert_eq!(
            parse_locale_option(&JA, Some("日本語 – ja")),
            option("日本語", "ja", false)
        );
    }

    #[test]
    fn 地域付きのコードと括弧入りの言語名() {
        assert_eq!(
            parse_locale_option(&JA, Some("ポルトガル語（ブラジル） – pt-BR")),
            option("ポルトガル語（ブラジル）", "pt-BR", false)
        );
    }

    #[test]
    fn アンダースコア区切りのコードはハイフンに直す() {
        assert_eq!(
            parse_locale_option(&JA, Some("ポルトガル語 – pt_BR")),
            option("ポルトガル語", "pt-BR", false)
        );
    }

    #[test]
    fn コードが3文字() {
        assert_eq!(
            parse_locale_option(&JA, Some("フィリピノ語 – fil")),
            option("フィリピノ語", "fil", false)
        );
    }

    #[test]
    fn 区切りがemダッシュ() {
        assert_eq!(
            parse_locale_option(&JA, Some("日本語 — ja")),
            option("日本語", "ja", false)
        );
    }

    #[test]
    fn 区切りがハイフン() {
        assert_eq!(
            parse_locale_option(&JA, Some("日本語 - ja")),
            option("日本語", "ja", false)
        );
    }

    #[test]
    fn 半角の括弧のデフォルト表記() {
        assert_eq!(
            parse_locale_option(&JA, Some("英語 – en (デフォルト)")),
            option("英語", "en", true)
        );
    }

    #[test]
    fn コードの後ろにデフォルト以外の語が続く() {
        assert_eq!(
            parse_locale_option(&JA, Some("日本語 – ja 追加")),
            option("日本語", "ja", false)
        );
    }

    #[test]
    fn 複数行なら解釈できた最後の行を使う() {
        assert_eq!(
            parse_locale_option(&JA, Some("英語 – en\n日本語 – ja")),
            option("日本語", "ja", false)
        );
    }

    #[test]
    fn アイコン等の行が混ざっても解釈できる行を使う() {
        assert_eq!(
            parse_locale_option(&JA, Some("check\n日本語 – ja\n")),
            option("日本語", "ja", false)
        );
    }

    #[test]
    fn コードのない行() {
        assert_eq!(parse_locale_option(&JA, Some("言語")), None);
    }

    #[test]
    fn 空文字列() {
        assert_eq!(parse_locale_option(&JA, Some("")), None);
    }

    #[test]
    fn 空白だけ() {
        assert_eq!(parse_locale_option(&JA, Some("  \t")), None);
    }

    #[test]
    fn テキストなし() {
        assert_eq!(parse_locale_option(&JA, None), None);
    }

    #[test]
    fn 英語のデフォルト表記() {
        assert_eq!(
            parse_locale_option(&EN, Some("English – en (Default)")),
            option("English", "en", true)
        );
    }

    #[test]
    fn 英語で全角の括弧と小文字のデフォルト表記() {
        assert_eq!(
            parse_locale_option(&EN, Some("English – en （default）")),
            option("English", "en", true)
        );
    }

    #[test]
    fn 英語のデフォルト表記のない言語() {
        assert_eq!(
            parse_locale_option(&EN, Some("Japanese – ja")),
            option("Japanese", "ja", false)
        );
    }

    #[test]
    fn 英語の地域付きのコードと括弧入りの言語名() {
        assert_eq!(
            parse_locale_option(&EN, Some("Portuguese (Brazil) – pt-BR")),
            option("Portuguese (Brazil)", "pt-BR", false)
        );
    }

    #[test]
    fn 英語のコードのない行() {
        assert_eq!(parse_locale_option(&EN, Some("Language")), None);
    }

    // 言語名の中にハイフンがあると、最初のハイフンを区切りと読む（現状の挙動を固定する）。
    // 本来は区切りの「 – 」より後ろの末尾がコード。下の ignore のテストが正しい挙動。
    #[test]
    fn 現状は名前の中のハイフンで名前とコードを誤って分ける() {
        assert_eq!(
            parse_locale_option(&EN, Some("Foo-Bar – en")),
            option("Foo", "Bar", false)
        );
    }

    #[test]
    #[ignore = "言語名にハイフンを含むと名前とコードを取り違える（selectors/mod.rs の正規表現が最初の区切りで止まる）。直したら外す"]
    fn 名前の中のハイフンがあっても末尾をコードにする() {
        assert_eq!(
            parse_locale_option(&EN, Some("Foo-Bar – en")),
            option("Foo-Bar", "en", false)
        );
    }
}

mod current_locale_code {
    use super::*;

    #[test]
    fn 表示の最後の言語行を読む() {
        assert_eq!(
            current_locale_code(&JA, &el(0).text("言語\n英語 – en （デフォルト）")),
            Some("en".to_string())
        );
    }

    #[test]
    fn コード付きの行がなければ読めない() {
        assert_eq!(current_locale_code(&JA, &el(0).text("言語")), None);
    }

    #[test]
    fn 英語の表示を読む() {
        assert_eq!(
            current_locale_code(&EN, &el(0).text("Language\nEnglish – en (Default)")),
            Some("en".to_string())
        );
    }
}

mod single_locale_code {
    use super::*;

    // 2026-11-14 の実画面: 言語が 1 つだけのアイテムの選択欄はコードなしの言語名だけ
    #[test]
    fn 日本語の言語名から日本語のコード() {
        assert_eq!(
            single_locale_code(&JA, &el(0).text("言語\n言語\n言語\n日本語")),
            Some("ja".to_string())
        );
    }

    #[test]
    fn 末尾に空白のある言語名() {
        assert_eq!(
            single_locale_code(&JA, &el(0).text("言語\n英語 ")),
            Some("en".to_string())
        );
    }

    #[test]
    fn コード付きは複数言語のアイテムなので対象外() {
        assert_eq!(
            single_locale_code(&JA, &el(0).text("言語\n日本語 – ja")),
            None
        );
    }

    #[test]
    fn 対応表に無い言語名は推測しない() {
        assert_eq!(
            single_locale_code(&JA, &el(0).text("言語\nフランス語")),
            None
        );
    }

    #[test]
    fn ラベルだけで値が無い() {
        // 最後の行「言語」はラベルであって言語名ではない
        assert_eq!(single_locale_code(&JA, &el(0).text("言語")), None);
    }

    #[test]
    fn 英語の言語名から英語のコード() {
        assert_eq!(
            single_locale_code(&EN, &el(0).text("Language\nLanguage\nEnglish")),
            Some("en".to_string())
        );
    }

    #[test]
    fn 英語で末尾に空白のある日本語の言語名() {
        assert_eq!(
            single_locale_code(&EN, &el(0).text("Language\nJapanese ")),
            Some("ja".to_string())
        );
    }

    #[test]
    fn 英語の対応表に無い言語名() {
        assert_eq!(
            single_locale_code(&EN, &el(0).text("Language\nFrench")),
            None
        );
    }

    #[test]
    fn 日本語の言語名は英語の文言セットでは解釈しない() {
        assert_eq!(
            single_locale_code(&EN, &el(0).text("Language\n日本語")),
            None
        );
    }
}

mod locale_codes {
    use super::*;

    #[test]
    fn 日本語表記の選択肢のコードを並び順に返す() {
        let options = [
            el(0).text("英語（イギリス） – en-GB"),
            el(1).text("英語 – en （デフォルト）"),
            el(2).text("日本語 – ja"),
        ];
        assert_eq!(locale_codes(&JA, &options), ["en-GB", "en", "ja"]);
    }

    #[test]
    fn 英語表記の選択肢のコードを並び順に返す() {
        let options = [
            el(0).text("English (United Kingdom) – en-GB"),
            el(1).text("English – en (Default)"),
            el(2).text("Japanese – ja"),
        ];
        assert_eq!(locale_codes(&EN, &options), ["en-GB", "en", "ja"]);
    }
}

mod pick_locale_option {
    use super::*;

    fn japanese_options() -> [edictora::dashboard::selectors::ElementInfo; 3] {
        [
            el(0).text("英語（イギリス） – en-GB"),
            el(1).text("英語 – en （デフォルト）"),
            el(2).text("日本語 – ja"),
        ]
    }

    #[test]
    fn コードが完全一致するものを選ぶ() {
        let options = japanese_options();
        assert_eq!(pick_locale_option(&JA, &options, "en"), Ok(&options[1]));
    }

    #[test]
    fn 地域付きのコードは地域まで一致するものを選ぶ() {
        let options = japanese_options();
        assert_eq!(pick_locale_option(&JA, &options, "en-GB"), Ok(&options[0]));
    }

    #[test]
    fn ある言語の一覧を添えて0件を報せる() {
        assert_eq!(
            pick_locale_option(&JA, &japanese_options(), "fr"),
            Err(dashboard(
                "言語の選択肢にロケール fr がありません（ある言語: en-GB, en, ja）"
            ))
        );
    }

    #[test]
    fn 大文字小文字違いで同じコードが複数あれば止める() {
        let options = [el(0).text("英語 – en"), el(1).text("English – EN")];
        assert_eq!(
            pick_locale_option(&JA, &options, "en"),
            Err(dashboard(
                "言語の選択肢にロケール en が 2 個あり、特定できません"
            ))
        );
    }

    #[test]
    fn 英語表記の選択肢から選ぶ() {
        let options = [
            el(0).text("English (United Kingdom) – en-GB"),
            el(1).text("English – en (Default)"),
            el(2).text("Japanese – ja"),
        ];
        assert_eq!(pick_locale_option(&EN, &options, "en"), Ok(&options[1]));
    }
}
