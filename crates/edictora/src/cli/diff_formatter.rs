//! 比較結果を CLI 向けの文字列にする（C# の `DiffFormatter`）。
//!
//! 見出し・状態の文言は表示言語に合わせる（`tr!`）。差分の本文（現在値・正本の行）はそのまま出す。

use crate::listing::text_diff::{self, DiffKind};
use crate::listing::{ComparisonStatus, ListingField, LocaleComparison};
use crate::util::{format_n0, utf16_len};
use crate::{tr, trs};

/// アイテム × ロケール 1 行分を整形する
pub fn format(row: &LocaleComparison) -> String {
    let mut out = String::new();
    if let Some(err) = &row.error {
        out.push_str(&tr!("cli.error", locale = row.locale, error = err));
        return out;
    }

    for field in &row.fields {
        let name = field.field.display_name();
        match field.status {
            ComparisonStatus::Match => {
                out.push_str(&tr!("cli.match", locale = row.locale, name = name))
            }
            ComparisonStatus::NotFetched => {
                out.push_str(&tr!("cli.not_fetched", locale = row.locale, name = name))
            }
            ComparisonStatus::Different => {
                let current = field.current.as_deref().unwrap_or("");
                if field.field == ListingField::Description {
                    out.push_str(&tr!(
                        "cli.different_current_characters_source_characters",
                        locale = row.locale,
                        current = format_n0(utf16_len(current)),
                        expected = format_n0(utf16_len(&field.expected)),
                        name = name
                    ));
                    let lines = text_diff::compute(current, &field.expected);
                    if lines.iter().all(|l| l.kind == DiffKind::Same) {
                        // 行単位では同じ（不可視文字・行末空白などの違い）。
                        // 差分ありの行なので位置は必ずあるが、念のため無ければ位置を出さない。
                        match text_diff::first_difference_position(current, &field.expected) {
                            Some(at) => out.push_str(&tr!(
                                "cli.lines_are_identical_there_is_an_invisible",
                                position = at
                            )),
                            None => out
                                .push_str(trs!("cli.lines_are_identical_there_is_an_invisible_2")),
                        }
                    } else {
                        out.push_str(&text_diff::format(&lines, 2));
                    }
                } else {
                    out.push_str(&tr!("cli.different", locale = row.locale, name = name));
                    out.push_str(&format!("- {current}\n+ {}\n", field.expected));
                }
            }
            ComparisonStatus::Error => out.push_str(&format!(
                "[{}] {name}: {}\n",
                row.locale,
                field.status.display_name()
            )),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listing::FieldComparison;

    fn field(
        field: ListingField,
        current: Option<&str>,
        expected: &str,
        status: ComparisonStatus,
    ) -> FieldComparison {
        FieldComparison {
            field,
            expected: expected.to_string(),
            current: current.map(str::to_string),
            status,
        }
    }

    fn row(fields: Vec<FieldComparison>, error: Option<&str>) -> LocaleComparison {
        LocaleComparison {
            item_id: "abcdefghijklmnopabcdefghijklmnop".to_string(),
            item_name: String::new(),
            locale: "ja".to_string(),
            fields,
            error: error.map(str::to_string),
        }
    }

    /// 欄 1 つだけの行を整形する
    fn format_one(
        target: ListingField,
        current: Option<&str>,
        expected: &str,
        status: ComparisonStatus,
    ) -> String {
        format(&row(vec![field(target, current, expected, status)], None))
    }

    mod format {
        use super::*;

        #[test]
        fn 欄が無い行は空文字列() {
            assert_eq!(super::super::format(&row(vec![], None)), "");
        }

        #[test]
        fn 読み出しエラーの行はエラー文だけで欄を出さない() {
            let comparison = row(
                vec![field(
                    ListingField::OfficialUrl,
                    Some("a"),
                    "b",
                    ComparisonStatus::Different,
                )],
                Some("読めません"),
            );

            assert_eq!(
                super::super::format(&comparison),
                "[ja] エラー: 読めません\n"
            );
        }

        #[test]
        fn 一致した欄() {
            let text = format_one(
                ListingField::OfficialUrl,
                Some("a"),
                "a",
                ComparisonStatus::Match,
            );

            assert_eq!(text, "[ja] 公式 URL: 一致\n");
        }

        #[test]
        fn 未取得の欄() {
            let text = format_one(
                ListingField::HomepageUrl,
                None,
                "a",
                ComparisonStatus::NotFetched,
            );

            assert_eq!(text, "[ja] ホームページ URL: 未取得\n");
        }

        #[test]
        fn 状態がエラーの欄() {
            let text = format_one(ListingField::SupportUrl, None, "a", ComparisonStatus::Error);

            assert_eq!(text, "[ja] サポート URL: エラー\n");
        }

        #[test]
        fn 説明以外の差分は現在値と正本を1行ずつ出す() {
            let text = format_one(
                ListingField::OfficialUrl,
                Some("https://old.example/"),
                "https://new.example/",
                ComparisonStatus::Different,
            );

            assert_eq!(
                text,
                "[ja] 公式 URL: 差分あり\n- https://old.example/\n+ https://new.example/\n"
            );
        }

        #[test]
        fn 説明以外の差分で現在値が無ければ空の行を出す() {
            let text = format_one(
                ListingField::SupportUrl,
                None,
                "https://new.example/",
                ComparisonStatus::Different,
            );

            assert_eq!(
                text,
                "[ja] サポート URL: 差分あり\n- \n+ https://new.example/\n"
            );
        }

        #[test]
        fn 説明の差分は文字数と行の差分を出す() {
            let text = format_one(
                ListingField::Description,
                Some("a\nb"),
                "a\nc",
                ComparisonStatus::Different,
            );

            assert_eq!(
                text,
                "[ja] 説明: 差分あり（現在 3 文字 / 正本 3 文字）\n  a\n- b\n+ c\n"
            );
        }

        #[test]
        fn 説明の文字数は3桁区切りでutf16の単位で数える() {
            // 絵文字は UTF-16 で 2 単位。現在値は 1,000 単位、正本は 999 単位
            let current = "😀".repeat(500);
            let expected = "x".repeat(999);

            let text = format_one(
                ListingField::Description,
                Some(&current),
                &expected,
                ComparisonStatus::Different,
            );

            assert!(
                text.starts_with("[ja] 説明: 差分あり（現在 1,000 文字 / 正本 999 文字）\n"),
                "{text}"
            );
        }

        #[test]
        fn 説明の現在値が無ければ0文字として数える() {
            let text = format_one(
                ListingField::Description,
                None,
                "新",
                ComparisonStatus::Different,
            );

            assert_eq!(
                text,
                "[ja] 説明: 差分あり（現在 0 文字 / 正本 1 文字）\n- \n+ 新\n"
            );
        }

        #[test]
        fn 説明が行単位で同じなら見えない違いの位置を1始まりで示す() {
            let text = format_one(
                ListingField::Description,
                Some("a\r\nb"),
                "a\nb",
                ComparisonStatus::Different,
            );

            assert_eq!(
                text,
                "[ja] 説明: 差分あり（現在 4 文字 / 正本 3 文字）\n  （行単位では同じです。2 文字目に見えない違いがあります）\n"
            );
        }

        #[test]
        fn 説明が完全に同じなのに差分ありなら位置を出さない() {
            let text = format_one(
                ListingField::Description,
                Some("a"),
                "a",
                ComparisonStatus::Different,
            );

            assert_eq!(
                text,
                "[ja] 説明: 差分あり（現在 1 文字 / 正本 1 文字）\n  （行単位では同じです。見えない違いがあります）\n"
            );
        }

        #[test]
        fn 複数の欄は並びのまま連結する() {
            let comparison = row(
                vec![
                    field(
                        ListingField::Description,
                        Some("a"),
                        "a",
                        ComparisonStatus::Match,
                    ),
                    field(
                        ListingField::OfficialUrl,
                        None,
                        "u",
                        ComparisonStatus::NotFetched,
                    ),
                ],
                None,
            );

            assert_eq!(
                super::super::format(&comparison),
                "[ja] 説明: 一致\n[ja] 公式 URL: 未取得\n"
            );
        }
    }
}
