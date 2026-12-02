//! 画面の表示言語（`<html lang>`）と、言語切替のコンボボックスの選び方

use edictora::Result;
use edictora::dashboard::selectors::{
    dashboard_lang, dashboard_text_for_lang, pick_language_combobox,
};
use edictora::dashboard::text::{DashboardLang, EN, JA};

use crate::support::{With, dashboard, el};

/// 日本語・英語以外の言語で止めたときの文言（`raw` は前後の空白を除いた lang）
fn unsupported(raw: &str) -> Result<DashboardLang> {
    Err(dashboard(&format!(
        "ダッシュボードの表示言語「{raw}」には対応していません。日本語か英語で表示してください（Google アカウントの言語設定で変えられます）"
    )))
}

mod dashboard_lang {
    use super::*;

    #[test]
    fn 日本語の主サブタグ() {
        assert_eq!(dashboard_lang(Some("ja")), Ok(DashboardLang::Ja));
    }

    #[test]
    fn 前後に空白のある地域付きの日本語() {
        assert_eq!(dashboard_lang(Some(" ja-JP ")), Ok(DashboardLang::Ja));
    }

    #[test]
    fn 英語の主サブタグ() {
        assert_eq!(dashboard_lang(Some("en")), Ok(DashboardLang::En));
    }

    #[test]
    fn 地域付きの英語() {
        assert_eq!(dashboard_lang(Some("en-US")), Ok(DashboardLang::En));
    }

    #[test]
    fn 大文字でアンダースコア区切りの英語() {
        assert_eq!(dashboard_lang(Some("EN_gb")), Ok(DashboardLang::En));
    }

    #[test]
    fn 日本語と英語以外の言語は推測せずに止める() {
        assert_eq!(dashboard_lang(Some("fr-FR")), unsupported("fr-FR"));
    }

    #[test]
    fn 主サブタグが3文字で日本語に似た言語は止める() {
        assert_eq!(dashboard_lang(Some("jav")), unsupported("jav"));
    }

    #[test]
    fn 主サブタグが長い綴りの英語名は止める() {
        assert_eq!(dashboard_lang(Some("english")), unsupported("english"));
    }

    #[test]
    fn 空白だけは従来どおり日本語にする() {
        // 日本語表示の実画面で lang 属性を確かめるまで、確認済みの日本語の経路を止めない
        assert_eq!(dashboard_lang(Some("  ")), Ok(DashboardLang::Ja));
    }

    #[test]
    fn 読めない場合は従来どおり日本語にする() {
        assert_eq!(dashboard_lang(None), Ok(DashboardLang::Ja));
    }
}

mod dashboard_text_for_lang {
    use super::*;

    #[test]
    fn 日本語の文言セット() {
        assert_eq!(dashboard_text_for_lang(Some("ja")), Ok(&JA));
    }

    #[test]
    fn 地域付きの英語の文言セット() {
        assert_eq!(dashboard_text_for_lang(Some("en-US")), Ok(&EN));
    }
}

/// 英語の文言セットが持たないものは、画面操作の側が「書き込まない」と判断する
mod 英語の文言セット {
    use super::*;

    #[test]
    fn カテゴリの文言を持たない() {
        assert_eq!(EN.category, None);
    }

    #[test]
    fn プライバシーの文言を持たない() {
        assert_eq!(EN.privacy, None);
    }

    #[test]
    fn 日本語はカテゴリの文言を持つ() {
        assert!(JA.category.is_some());
    }
}

mod pick_language_combobox {
    use super::*;

    const NOT_FOUND: &str = "「言語」のコンボボックスが見つかりません（ダッシュボードが日本語か英語で表示されているか確認してください）";

    #[test]
    fn 最初のパブリッシャー選択ではなく言語ラベルのものを選ぶ() {
        let combos = [
            el(0).text("Kagayoi"),
            el(1).text("言語\n英語 – en （デフォルト）"),
            el(2).text("仕事効率化").label("カテゴリ"),
        ];
        assert_eq!(pick_language_combobox(&JA, &combos), Ok(&combos[1]));
    }

    #[test]
    fn 親要素の説明文に言語を含むカテゴリ欄には当たらない() {
        // 2026-11-13 の実ダッシュボードの構成を再現する。カテゴリ欄の親要素には「すべての言語用」という説明があり、
        // 部分一致の判定だとカテゴリ欄も「言語」に当たって 2 件になり、特定できずに止まった。
        let combos = [
            el(0)
                .text("言語\n言語\n言語\n英語 – en （デフォルト）")
                .label("言語\n言語\n言語\n言語\n英語 – en （デフォルト）"),
            el(1)
                .text("カテゴリ\nカテゴリ\nカテゴリ\nユーザー補助機能")
                .label("カテゴリ\nカテゴリ\nカテゴリ\nカテゴリ\nユーザー補助機能\nすべての言語用"),
        ];
        assert_eq!(pick_language_combobox(&JA, &combos), Ok(&combos[0]));
    }

    #[test]
    fn 該当が0件() {
        assert_eq!(
            pick_language_combobox(&JA, &[el(0).text("Kagayoi")]),
            Err(dashboard(NOT_FOUND))
        );
    }

    #[test]
    fn 該当が複数件ならラベルと表示の両方を数える() {
        let combos = [el(0).label("言語"), el(1).label("言語"), el(2).text("言語")];
        assert_eq!(
            pick_language_combobox(&JA, &combos),
            Err(dashboard(
                "「言語」のコンボボックスが 3 個あり、特定できません"
            ))
        );
    }

    #[test]
    fn 英語はラベルの行の完全一致で選ぶ() {
        let combos = [
            el(0).text("Kagayoi"),
            el(1)
                .text("Language\nEnglish – en (Default)")
                .label("Language\nLanguage\nEnglish – en (Default)"),
            // 親要素の説明文に "languages" を含むカテゴリ欄には当たらない
            el(2)
                .text("Category\nProductivity")
                .label("Category\nProductivity\nFor all languages"),
        ];
        assert_eq!(pick_language_combobox(&EN, &combos), Ok(&combos[1]));
    }

    #[test]
    fn 英語の文言セットでは日本語のラベルに当たらない() {
        assert_eq!(
            pick_language_combobox(&EN, &[el(0).label("言語")]),
            Err(dashboard(
                "「Language」のコンボボックスが見つかりません（ダッシュボードが日本語か英語で表示されているか確認してください）"
            ))
        );
    }

    #[test]
    fn 日本語の文言セットでは英語のラベルに当たらない() {
        assert_eq!(
            pick_language_combobox(&JA, &[el(0).label("Language")]),
            Err(dashboard(NOT_FOUND))
        );
    }
}
