//! 掲載情報の純粋な部分（`listing` の比較・状態の集約・正本の組み立て、行単位の差分 `text_diff`）。
//! 画面もサービスも使わない。入力と期待値はテストの中に書く。関数ごとにモジュールを切る。

mod common;

use common::{ITEM_A as ITEM, config_err, test_paths, work_dir};
use edictora::config;
use edictora::listing::text_diff::{
    DiffKind, DiffLine, compute, first_difference_position, format,
};
use edictora::listing::*;

fn values(pairs: &[(ListingField, &str)]) -> FieldValues {
    pairs.iter().map(|(f, v)| (*f, v.to_string())).collect()
}

fn expected() -> ExpectedItem {
    ExpectedItem {
        item_id: ITEM.to_string(),
        display_name: "テスト".to_string(),
        locales: vec![
            ExpectedLocale::new(
                "ja",
                values(&[
                    (ListingField::Description, "説明1\n説明2"),
                    (ListingField::SupportUrl, "https://example.com/support"),
                ]),
            ),
            ExpectedLocale::new("en", values(&[(ListingField::Description, "Desc")])),
        ],
        images: None,
        category: None,
        language: None,
        visibility: None,
        privacy: None,
    }
}

fn snapshot(available: &[&str], locales: Vec<LocaleSnapshot>, error: Option<&str>) -> ItemSnapshot {
    ItemSnapshot {
        item_id: ITEM.to_string(),
        status_text: Some("公開済み".to_string()),
        available_locales: available.iter().map(|s| s.to_string()).collect(),
        locales,
        category: None,
        language: None,
        error: error.map(str::to_string),
    }
}

/// 比較結果の欄 1 つ
fn field(
    field: ListingField,
    expected: &str,
    current: Option<&str>,
    status: ComparisonStatus,
) -> FieldComparison {
    FieldComparison {
        field,
        expected: expected.to_string(),
        current: current.map(str::to_string),
        status,
    }
}

/// 比較結果の行（`expected()` のアイテム）
fn row(locale: &str, fields: Vec<FieldComparison>, error: Option<&str>) -> LocaleComparison {
    LocaleComparison {
        item_id: ITEM.to_string(),
        item_name: "テスト".to_string(),
        locale: locale.to_string(),
        fields,
        error: error.map(str::to_string),
    }
}

/// `expected()` の ja・en がどちらも読めていないときの行
fn unread_rows(ja_error: Option<&str>, en_error: Option<&str>) -> Vec<LocaleComparison> {
    use ComparisonStatus::NotFetched;
    vec![
        row(
            "ja",
            vec![
                field(ListingField::Description, "説明1\n説明2", None, NotFetched),
                field(
                    ListingField::SupportUrl,
                    "https://example.com/support",
                    None,
                    NotFetched,
                ),
            ],
            ja_error,
        ),
        row(
            "en",
            vec![field(ListingField::Description, "Desc", None, NotFetched)],
            en_error,
        ),
    ]
}

mod compare {
    use super::*;
    use ComparisonStatus::{Different, Match, NotFetched};

    fn ja_snapshot(support_url: &str) -> LocaleSnapshot {
        LocaleSnapshot::ok(
            "ja",
            values(&[
                (ListingField::Description, "説明1\n説明2"),
                (ListingField::SupportUrl, support_url),
            ]),
        )
    }

    fn en_snapshot() -> LocaleSnapshot {
        LocaleSnapshot::ok("en", values(&[(ListingField::Description, "Desc")]))
    }

    #[test]
    fn スナップショットなしは全行未取得() {
        assert_eq!(compare(&expected(), None), unread_rows(None, None));
    }

    #[test]
    fn アイテム全体の読み出し失敗は全行がエラー付きの未取得() {
        let snap = snapshot(&[], vec![], Some("編集画面を開けませんでした"));

        assert_eq!(
            compare(&expected(), Some(&snap)),
            unread_rows(
                Some("編集画面を開けませんでした"),
                Some("編集画面を開けませんでした")
            )
        );
    }

    #[test]
    fn すべての欄が一致() {
        let snap = snapshot(
            &["en", "ja"],
            vec![ja_snapshot("https://example.com/support"), en_snapshot()],
            None,
        );

        assert_eq!(
            compare(&expected(), Some(&snap)),
            vec![
                row(
                    "ja",
                    vec![
                        field(
                            ListingField::Description,
                            "説明1\n説明2",
                            Some("説明1\n説明2"),
                            Match
                        ),
                        field(
                            ListingField::SupportUrl,
                            "https://example.com/support",
                            Some("https://example.com/support"),
                            Match
                        ),
                    ],
                    None
                ),
                row(
                    "en",
                    vec![field(
                        ListingField::Description,
                        "Desc",
                        Some("Desc"),
                        Match
                    )],
                    None
                ),
            ]
        );
    }

    #[test]
    fn 一つの欄だけ差分() {
        let snap = snapshot(
            &["en", "ja"],
            vec![ja_snapshot("https://example.com/support/"), en_snapshot()],
            None,
        );

        let rows = compare(&expected(), Some(&snap));

        assert_eq!(
            rows[0].fields,
            vec![
                field(
                    ListingField::Description,
                    "説明1\n説明2",
                    Some("説明1\n説明2"),
                    Match
                ),
                field(
                    ListingField::SupportUrl,
                    "https://example.com/support",
                    Some("https://example.com/support/"),
                    Different
                ),
            ]
        );
    }

    #[test]
    fn 画面が返さなかった欄は未取得() {
        let snap = snapshot(
            &["en", "ja"],
            vec![
                LocaleSnapshot::ok("ja", values(&[(ListingField::Description, "説明1\n説明2")])),
                en_snapshot(),
            ],
            None,
        );

        let rows = compare(&expected(), Some(&snap));

        assert_eq!(
            rows[0].fields[1],
            field(
                ListingField::SupportUrl,
                "https://example.com/support",
                None,
                NotFetched
            )
        );
    }

    #[test]
    fn ロケールコードの大文字小文字は区別しない() {
        let snap = snapshot(
            &["EN", "JA"],
            vec![
                LocaleSnapshot::ok(
                    "JA",
                    values(&[
                        (ListingField::Description, "説明1\n説明2"),
                        (ListingField::SupportUrl, "https://example.com/support"),
                    ]),
                ),
                LocaleSnapshot::ok("EN", values(&[(ListingField::Description, "Desc")])),
            ],
            None,
        );

        let rows = compare(&expected(), Some(&snap));

        assert_eq!(
            rows.iter().map(|r| r.status()).collect::<Vec<_>>(),
            vec![Match, Match]
        );
    }

    #[test]
    fn ロケールの読み出し失敗はそのロケールだけエラー付きの未取得() {
        let snap = snapshot(
            &["en", "ja"],
            vec![
                LocaleSnapshot::failed("ja", "言語を切り替えられません"),
                en_snapshot(),
            ],
            None,
        );

        let rows = compare(&expected(), Some(&snap));

        assert_eq!(
            rows[0],
            unread_rows(Some("言語を切り替えられません"), None)[0]
        );
    }

    #[test]
    fn ダッシュボードに無いロケールは一覧つきのエラー() {
        let snap = snapshot(&["en"], vec![en_snapshot()], None);

        let rows = compare(&expected(), Some(&snap));

        assert_eq!(
            rows[0],
            unread_rows(
                Some("ダッシュボードにロケール ja がありません（ある言語: en）"),
                None
            )[0]
        );
    }

    #[test]
    fn ダッシュボードにあるが読んでいないロケールはエラーなしの未取得() {
        let snap = snapshot(&["en", "ja"], vec![en_snapshot()], None);

        let rows = compare(&expected(), Some(&snap));

        assert_eq!(rows[0], unread_rows(None, None)[0]);
    }

    #[test]
    fn 言語の一覧が空なら読んでいないロケールもエラーにしない() {
        let snap = snapshot(&[], vec![en_snapshot()], None);

        let rows = compare(&expected(), Some(&snap));

        assert_eq!(rows[0], unread_rows(None, None)[0]);
    }

    #[test]
    fn ロケールの無いアイテムは行も無い() {
        let item = ExpectedItem {
            locales: Vec::new(),
            ..expected()
        };
        let snap = snapshot(&["en", "ja"], vec![en_snapshot()], None);

        assert_eq!(compare(&item, Some(&snap)), Vec::<LocaleComparison>::new());
    }
}

mod compare_value {
    use super::*;

    #[test]
    fn 同じ文字列() {
        assert_eq!(compare_value("abc", Some("abc")), ComparisonStatus::Match);
    }

    #[test]
    fn 末尾の改行の違い() {
        assert_eq!(
            compare_value("abc", Some("abc\n")),
            ComparisonStatus::Different
        );
    }

    #[test]
    fn 末尾の空白の違い() {
        assert_eq!(
            compare_value("abc", Some("abc ")),
            ComparisonStatus::Different
        );
    }

    #[test]
    fn 読んでいない値() {
        assert_eq!(compare_value("abc", None), ComparisonStatus::NotFetched);
    }
}

mod overall {
    use super::*;
    use ComparisonStatus::{Different, Error, Match, NotFetched};

    #[test]
    fn 行が無い() {
        assert_eq!(ComparisonStatus::overall(false, []), NotFetched);
    }

    #[test]
    fn すべて一致() {
        assert_eq!(ComparisonStatus::overall(false, [Match, Match]), Match);
    }

    #[test]
    fn 差分がある() {
        assert_eq!(
            ComparisonStatus::overall(false, [Match, Different]),
            Different
        );
    }

    #[test]
    fn 未取得は差分より強い() {
        assert_eq!(
            ComparisonStatus::overall(false, [Different, NotFetched]),
            NotFetched
        );
    }

    #[test]
    fn エラーは未取得より強い() {
        assert_eq!(ComparisonStatus::overall(false, [NotFetched, Error]), Error);
    }

    #[test]
    fn 行の外のエラーは一致の行より強い() {
        assert_eq!(ComparisonStatus::overall(true, [Match]), Error);
    }

    #[test]
    fn 行の外のエラーは行が無くてもエラー() {
        assert_eq!(ComparisonStatus::overall(true, []), Error);
    }
}

mod locale_comparison {
    use super::*;

    #[test]
    fn 差分のある欄は表示順() {
        let r = row(
            "ja",
            vec![
                field(
                    ListingField::Description,
                    "a",
                    Some("b"),
                    ComparisonStatus::Different,
                ),
                field(
                    ListingField::OfficialUrl,
                    "a",
                    Some("a"),
                    ComparisonStatus::Match,
                ),
                field(
                    ListingField::SupportUrl,
                    "a",
                    Some("b"),
                    ComparisonStatus::Different,
                ),
            ],
            None,
        );

        assert_eq!(
            r.different_fields(),
            vec![ListingField::Description, ListingField::SupportUrl]
        );
    }

    #[test]
    fn 行のエラーは一致の欄より強い() {
        let r = row(
            "ja",
            vec![field(
                ListingField::Description,
                "a",
                Some("a"),
                ComparisonStatus::Match,
            )],
            Some("失敗"),
        );

        assert_eq!(r.status(), ComparisonStatus::Error);
    }
}

// ───────── 正本の組み立て（`build_expected`。説明の上限） ─────────

mod build_expected {
    use super::*;

    /// 説明の本文を 1 つのファイルに書いた設定から、アイテムを作る
    fn item_with(name: &str, description: &str, locale_extra: &str) -> config::ItemConfig {
        let dir = work_dir(name);
        std::fs::write(dir.join("desc.txt"), description).unwrap();
        let json = format!(
            r#"{{ "items": [ {{ "itemId": "{ITEM}", "name": "テスト", "locales": {{ "ja": {{ "description": {{ "file": "desc.txt" }}{locale_extra} }} }} }} ] }}"#
        );
        let parsed = config::parse(
            &json,
            &dir.join("config.json"),
            None,
            None,
            &test_paths(&dir),
        )
        .unwrap();
        parsed.items[0].clone()
    }

    #[test]
    fn 説明とurl() {
        let item = item_with(
            "listing_build_expected_plain",
            "説明です\n",
            r#", "supportUrl": "https://example.com/support""#,
        );

        let built = build_expected(&item).unwrap();

        assert_eq!(
            built,
            ExpectedItem {
                item_id: ITEM.to_string(),
                display_name: "テスト".to_string(),
                locales: vec![ExpectedLocale::new(
                    "ja",
                    values(&[
                        (ListingField::Description, "説明です"),
                        (ListingField::SupportUrl, "https://example.com/support"),
                    ])
                )],
                category: None,
                language: None,
                visibility: None,
                images: None,
                privacy: None,
            }
        );
    }

    #[test]
    fn ちょうど上限の説明() {
        let item = item_with(
            "listing_build_expected_limit",
            &"あ".repeat(DESCRIPTION_MAX_LENGTH),
            "",
        );

        assert!(build_expected(&item).is_ok());
    }

    #[test]
    fn 上限を1文字超える説明() {
        let item = item_with(
            "listing_build_expected_over",
            &"あ".repeat(DESCRIPTION_MAX_LENGTH + 1),
            "",
        );

        assert_eq!(
            config_err(build_expected(&item)),
            format!(
                "テスト ({ITEM}) [ja] の説明が 16,001 文字あり、上限 16,000 文字を超えています"
            )
        );
    }

    #[test]
    fn 数えるのはutf16単位() {
        // 8,001 文字（UTF-16 では 16,002）。char 数や UTF-8 のバイト数では数えない
        let item = item_with(
            "listing_build_expected_surrogates",
            &"😀".repeat(DESCRIPTION_MAX_LENGTH / 2 + 1),
            "",
        );

        assert_eq!(
            config_err(build_expected(&item)),
            format!(
                "テスト ({ITEM}) [ja] の説明が 16,002 文字あり、上限 16,000 文字を超えています"
            )
        );
    }
}

// ───────── 行単位の差分 ─────────

fn same(text: &str) -> DiffLine {
    DiffLine {
        kind: DiffKind::Same,
        text: text.to_string(),
    }
}

fn removed(text: &str) -> DiffLine {
    DiffLine {
        kind: DiffKind::Removed,
        text: text.to_string(),
    }
}

fn added(text: &str) -> DiffLine {
    DiffLine {
        kind: DiffKind::Added,
        text: text.to_string(),
    }
}

mod text_diff_compute {
    use super::*;

    #[test]
    fn 同じ文章() {
        assert_eq!(compute("a\nb", "a\nb"), vec![same("a"), same("b")]);
    }

    #[test]
    fn 変わった行は削除のあとに追加() {
        assert_eq!(
            compute("あ\nい\nう", "あ\nえ\nう"),
            vec![same("あ"), removed("い"), added("え"), same("う")]
        );
    }

    #[test]
    fn 途中で増えた行() {
        assert_eq!(
            compute("a\nc", "a\nb\nc"),
            vec![same("a"), added("b"), same("c")]
        );
    }

    #[test]
    fn 途中で消えた行() {
        assert_eq!(
            compute("a\nb\nc", "a\nc"),
            vec![same("a"), removed("b"), same("c")]
        );
    }

    #[test]
    fn 末尾で消えた行() {
        assert_eq!(compute("a\nb", "a"), vec![same("a"), removed("b")]);
    }

    #[test]
    fn 末尾で増えた行() {
        assert_eq!(compute("a", "a\nb"), vec![same("a"), added("b")]);
    }

    #[test]
    fn 現在値が空() {
        assert_eq!(compute("", "a"), vec![removed(""), added("a")]);
    }

    #[test]
    fn 改行はlfに揃えて比べる() {
        assert_eq!(compute("a\r\nb", "a\nb"), vec![same("a"), same("b")]);
    }

    #[test]
    fn 表が上限を1セル超えたら全削除のあとに全追加() {
        // 2,001 行 × 2,001 行 = 4,004,001 セル（上限は 4,000,000）
        let before = (0..2001).map(|i| format!("a{i}")).collect::<Vec<_>>();
        let after = (0..2001).map(|i| format!("b{i}")).collect::<Vec<_>>();

        let lines = compute(&before.join("\n"), &after.join("\n"));

        let expected: Vec<DiffLine> = before
            .iter()
            .map(|l| removed(l))
            .chain(after.iter().map(|l| added(l)))
            .collect();
        assert_eq!(lines, expected);
    }

    #[test]
    fn 表がちょうど上限なら行ごとに比べる() {
        // 2,000 行 × 2,000 行 = 4,000,000 セル。同じ内容なら全行が共通になる
        let text = (0..2000)
            .map(|i| format!("a{i}"))
            .collect::<Vec<_>>()
            .join("\n");

        let lines = compute(&text, &text);

        assert!(lines.len() == 2000 && lines.iter().all(|l| l.kind == DiffKind::Same));
    }
}

mod text_diff_format {
    use super::*;

    #[test]
    fn 行が無い() {
        assert_eq!(format(&[], 2), "");
    }

    #[test]
    fn 変更行の前後に文脈を付ける() {
        let lines = compute("a\nb\nc\nd\ne\nf\ng", "a\nb\nc\nD\ne\nf\ng");

        assert_eq!(format(&lines, 1), "  …\n  c\n- d\n+ D\n  e\n  …\n");
    }

    #[test]
    fn 先頭の変更は先頭に省略記号を付けない() {
        let lines = compute("a\nb\nc\nd", "A\nb\nc\nd");

        assert_eq!(format(&lines, 1), "- a\n+ A\n  b\n  …\n");
    }

    #[test]
    fn 末尾の変更は末尾に省略記号を付けない() {
        let lines = compute("a\nb\nc\nd", "a\nb\nc\nD");

        assert_eq!(format(&lines, 1), "  …\n  c\n- d\n+ D\n");
    }

    #[test]
    fn 文脈なし() {
        let lines = compute("a\nb\nc\nd\ne", "a\nB\nc\nD\ne");

        assert_eq!(format(&lines, 0), "  …\n- b\n+ B\n  …\n- d\n+ D\n  …\n");
    }

    #[test]
    fn 文脈が重なる2つの変更は間に省略記号を挟まない() {
        let lines = compute("a\nb\nc\nd\ne", "a\nB\nc\nD\ne");

        assert_eq!(format(&lines, 1), "  a\n- b\n+ B\n  c\n- d\n+ D\n  e\n");
    }

    #[test]
    fn 文脈が文章より広ければ全部を出す() {
        let lines = compute("a\nb", "a\nB");

        assert_eq!(format(&lines, 10), "  a\n- b\n+ B\n");
    }

    #[test]
    fn 変更が無ければ省略記号だけ() {
        let lines = compute("a\nb", "a\nb");

        assert_eq!(format(&lines, 1), "  …\n");
    }
}

mod first_difference_position {
    use super::*;

    #[test]
    fn 先頭の相違は1文字目() {
        assert_eq!(first_difference_position("abc", "Xbc"), Some(1));
    }

    #[test]
    fn 最後の文字の相違() {
        assert_eq!(first_difference_position("abc", "abX"), Some(3));
    }

    #[test]
    fn 片方がもう片方の先頭部分() {
        assert_eq!(first_difference_position("abc", "abc "), Some(4));
    }

    #[test]
    fn 同じ文字列() {
        assert_eq!(first_difference_position("abc", "abc"), None);
    }

    #[test]
    fn utf16で2単位の文字のあとの相違() {
        assert_eq!(first_difference_position("😀a", "😀b"), Some(3));
    }
}

#[test]
fn diff_formatter_行単位で同じなら見えない違いの位置を1始まりで示す() {
    // 先頭の改行が CRLF か LF かだけの違い。行差分は改行を揃えて比べるので同じに見える。
    // 相違は先頭（0 始まりで 0）なので、表示は「1 文字目」になる。
    let row = LocaleComparison {
        item_id: ITEM.to_string(),
        item_name: String::new(),
        locale: "ja".to_string(),
        fields: vec![FieldComparison {
            field: ListingField::Description,
            expected: "\n説明".to_string(),
            current: Some("\r\n説明".to_string()),
            status: ComparisonStatus::Different,
        }],
        error: None,
    };

    let text = edictora::cli::diff_formatter::format(&row);

    assert!(
        text.contains("（行単位では同じです。1 文字目に見えない違いがあります）"),
        "{text}"
    );
}
