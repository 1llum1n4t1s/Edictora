//! C# の SectionExtractor.test.cs の移植（実フィクスチャで ja=1492 文字・en=3172 文字、CRLF でも同じ結果）

mod common;

use common::{config_err, fixture};
use edictora::Error;
use edictora::config::TextSource;
use edictora::config::section::{extract, extract_source, is_js_whitespace, validate_pattern};
use edictora::util::utf16_len;
use regex::Regex;
use sha2::{Digest, Sha256};

// 期待値は 2026-11-13 の検証スクリプト（push.mjs と同じ切り出し関数）を Bun で実行して得たもの。
const JA_SHA256: &str = "034207b5b6dce2d8fde506c2ef269998b88b267ceca0d69dff5151f3d2608839";
const EN_SHA256: &str = "5e9f8dfa9191fa32d6d7beff9d65a50fa97873b72b69bb19a4af9d2cc1905145";

fn sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn source(name: &str, start: &str, end: &str) -> TextSource {
    TextSource {
        file_path: fixture(name),
        section_start: Some(start.to_string()),
        section_end: Some(end.to_string()),
    }
}

fn ja_listing() -> String {
    extract_source(&source("store-listing.txt", "^■ 説明", "^■ カテゴリ")).unwrap()
}

fn en_listing() -> String {
    extract_source(&source(
        "store-listing.en.txt",
        "^■ Description",
        "^■ Category",
    ))
    .unwrap()
}

/// 正規表現として壊れたパターンの、読込時のエラー文
fn invalid_pattern_message(name: &str, pattern: &str) -> String {
    let error = Regex::new(pattern).unwrap_err();
    format!(
        "{name} の正規表現が正しくありません: {pattern}（{error}）。先読み・後読み・後方参照は使えません"
    )
}

// ───────── extract_source（実フィクスチャ） ─────────

mod extract_source {
    use super::*;

    #[test]
    fn 日本語説明の文字数が検証済みの切り出しと一致する() {
        assert_eq!(utf16_len(&ja_listing()), 1492);
    }

    #[test]
    fn 日本語説明のダイジェストが検証済みの切り出しと一致する() {
        assert_eq!(sha256(&ja_listing()), JA_SHA256);
    }

    #[test]
    fn 日本語説明は見出しの次の行から始まる() {
        assert!(
            ja_listing().starts_with(
                "お好みのクラウド LLM を使って、表示中の Web ページをその場で置換翻訳す"
            )
        );
    }

    #[test]
    fn 英語説明の文字数が検証済みの切り出しと一致する() {
        assert_eq!(utf16_len(&en_listing()), 3172);
    }

    #[test]
    fn 英語説明のダイジェストが検証済みの切り出しと一致する() {
        assert_eq!(sha256(&en_listing()), EN_SHA256);
    }

    #[test]
    fn 英語説明は見出しの次の行から始まる() {
        assert!(en_listing().starts_with("Translate the web page you are viewing i"));
    }
}

// ───────── extract ─────────

mod extract {
    use super::*;

    #[test]
    fn crlfのファイルでも同じ結果になる() {
        let lf = std::fs::read_to_string(fixture("store-listing.txt"))
            .unwrap()
            .replace("\r\n", "\n");
        let crlf = lf.replace('\n', "\r\n");

        let text = extract(&crlf, Some("^■ 説明"), Some("^■ カテゴリ"), "正本").unwrap();

        assert_eq!(sha256(&text), JA_SHA256);
    }

    #[test]
    fn crlfのファイルから改行のcrは残らない() {
        let lf = std::fs::read_to_string(fixture("store-listing.txt"))
            .unwrap()
            .replace("\r\n", "\n");
        let crlf = lf.replace('\n', "\r\n");

        let text = extract(&crlf, Some("^■ 説明"), Some("^■ カテゴリ"), "正本").unwrap();

        assert!(!text.contains('\r'));
    }

    #[test]
    fn 見出しの次から終端見出しの手前までを前後の空行を除いて返す() {
        let src = "■ 概要\n短い\n■ 説明\n\n\n  一行目\n二行目  \n\n■ カテゴリ\n仕事効率化\n";

        let text = extract(src, Some("^■ 説明"), Some("^■ カテゴリ"), "正本").unwrap();

        // 先頭は空行だけを落とし行頭の空白は残す。末尾の空白・空行は落とす。
        assert_eq!(text, "  一行目\n二行目");
    }

    #[test]
    fn 末尾の全角空白もjsの空白として落とす() {
        // 全角空白（U+3000）と NBSP（U+00A0）は JS の \s に含まれる
        let src = "■ A\n本文\u{3000}\u{00A0}\n■ B";
        let text = extract(src, Some("^■ A"), Some("^■ B"), "正本").unwrap();
        assert_eq!(text, "本文");
    }

    #[test]
    fn 終端見出しは開始見出しより後ろだけを探す() {
        let text = extract(
            "■ B\n前\n■ A\n本文\n■ B\n後",
            Some("^■ A"),
            Some("^■ B"),
            "正本",
        )
        .unwrap();
        assert_eq!(text, "本文");
    }

    #[test]
    fn 開始見出しが無ければ誤り() {
        assert_eq!(
            config_err(extract(
                "本文",
                Some("^■ 説明"),
                Some("^■ カテゴリ"),
                "正本"
            )),
            "開始見出し（^■ 説明）が見つかりません: 正本"
        );
    }

    #[test]
    fn 終端見出しが無ければ誤り() {
        assert_eq!(
            config_err(extract(
                "■ 説明\n本文",
                Some("^■ 説明"),
                Some("^■ カテゴリ"),
                "正本"
            )),
            "終端見出し（^■ カテゴリ）が開始見出しより後に見つかりません: 正本"
        );
    }

    #[test]
    fn 区間指定なしはファイル全体を同じ規則で整える() {
        let text = extract("\r\n\r\n本文1\r\n本文2\r\n\r\n", None, None, "正本").unwrap();
        assert_eq!(text, "本文1\n本文2");
    }

    #[test]
    fn 区間指定が開始だけなら誤り() {
        assert_eq!(
            config_err(extract("本文", Some("^■ 説明"), None, "正本")),
            "sectionStart と sectionEnd は両方指定してください: 正本"
        );
    }

    #[test]
    fn 区間指定が終端だけなら誤り() {
        assert_eq!(
            config_err(extract("本文", None, Some("^■ カテゴリ"), "正本")),
            "sectionStart と sectionEnd は両方指定してください: 正本"
        );
    }

    #[test]
    fn 開始の正規表現が壊れていればsection_startとして報告する() {
        assert_eq!(
            config_err(extract("本文", Some("(["), Some("^■"), "正本")),
            invalid_pattern_message("sectionStart", "([")
        );
    }

    #[test]
    fn 終端の正規表現が壊れていればsection_endとして報告する() {
        assert_eq!(
            config_err(extract("■ 説明\n本文", Some("^■"), Some("(["), "正本")),
            invalid_pattern_message("sectionEnd", "([")
        );
    }

    #[test]
    fn 両方壊れていれば開始を先に報告する() {
        assert_eq!(
            config_err(extract("本文", Some("(["), Some("(["), "正本")),
            invalid_pattern_message("sectionStart", "([")
        );
    }
}

// ───────── validate_pattern ─────────

mod validate_pattern {
    use super::*;

    #[test]
    fn 行頭の見出しパターンは通る() {
        assert!(validate_pattern("^■ 説明", "sectionStart").is_ok());
    }

    #[test]
    fn 空のパターンは通る() {
        assert!(validate_pattern("", "sectionStart").is_ok());
    }

    #[test]
    fn 壊れた正規表現は誤り() {
        assert_eq!(
            config_err(validate_pattern("([", "sectionStart")),
            invalid_pattern_message("sectionStart", "([")
        );
    }

    // README / DESIGN.md に書いた制約を確かめる（.NET では使えた構文）
    macro_rules! unsupported {
        ($($name:ident: $pattern:expr,)*) => {$(
            #[test]
            fn $name() {
                assert_eq!(
                    config_err(validate_pattern($pattern, "sectionStart")),
                    invalid_pattern_message("sectionStart", $pattern)
                );
            }
        )*};
    }

    unsupported! {
        先読みは使えない: "^■ 説明(?=$)",
        否定の先読みは使えない: "^■ (?!説明)",
        後読みは使えない: "(?<=■ )説明",
        後方参照は使えない: r"^(■)\1",
    }

    #[test]
    fn エラーの種類はconfigだけ() {
        assert!(matches!(
            validate_pattern("([", "sectionStart"),
            Err(Error::Config(_))
        ));
    }
}

// ───────── is_js_whitespace ─────────

mod is_js_whitespace {
    use super::*;

    #[test]
    fn 全角空白は空白() {
        assert!(is_js_whitespace('\u{3000}'));
    }

    #[test]
    fn bomは空白() {
        assert!(is_js_whitespace('\u{FEFF}'));
    }

    #[test]
    fn 範囲の中のen_spaceは空白() {
        assert!(is_js_whitespace('\u{2005}'));
    }

    #[test]
    fn next_lineはnetやrustでは空白だがjsでは空白でない() {
        assert!(!is_js_whitespace('\u{0085}'));
    }

    #[test]
    fn 通常の文字は空白でない() {
        assert!(!is_js_whitespace('a'));
    }
}
