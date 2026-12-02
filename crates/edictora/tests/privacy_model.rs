//! 「プライバシー」タブのモデル・正本の整形・比較・説明文（`privacy`）。ブラウザなしの純粋な部分を確かめる。
//! 関数ごとにモジュールを切る（正本の組み立て `build_expected` は設定ファイルが要るので `config_privacy.rs`）。

use std::collections::{BTreeMap, BTreeSet};

use edictora::listing::ComparisonStatus;
use edictora::privacy::{
    DataKind, ExpectedDataUsage, ExpectedPrivacy, ExpectedRemoteCode, PrivacyComparison,
    PrivacyField, PrivacyReading, PrivacyRow, compare, dedent, describe, format_kinds,
};

fn kinds(list: &[DataKind]) -> BTreeSet<DataKind> {
    list.iter().copied().collect()
}

fn permission(key: &str) -> PrivacyField {
    PrivacyField::Permission(key.to_string())
}

fn expected() -> ExpectedPrivacy {
    ExpectedPrivacy {
        single_purpose: Some("目的".to_string()),
        permissions: Some(vec![
            ("activeTab".to_string(), "タブを確認".to_string()),
            ("host".to_string(), "ホストの理由".to_string()),
        ]),
        remote_code: None,
        policy_url: None,
        data_usage: Some(ExpectedDataUsage {
            collected: kinds(&[DataKind::PersonallyIdentifiable, DataKind::Authentication]),
            certify: true,
        }),
    }
}

/// 正本と同じ内容の読み出し
fn matching_reading() -> PrivacyReading {
    PrivacyReading {
        single_purpose: Some("目的".to_string()),
        screen_permissions: vec!["activeTab".to_string(), "host".to_string()],
        permissions: BTreeMap::from([
            ("activeTab".to_string(), "タブを確認".to_string()),
            ("host".to_string(), "ホストの理由".to_string()),
        ]),
        collected: Some(kinds(&[
            DataKind::PersonallyIdentifiable,
            DataKind::Authentication,
        ])),
        certified: Some(true),
        policy_url: None,
    }
}

fn row(
    field: PrivacyField,
    expected: &str,
    current: Option<&str>,
    status: ComparisonStatus,
    note: Option<&str>,
) -> PrivacyRow {
    PrivacyRow {
        field,
        expected: expected.to_string(),
        current: current.map(str::to_string),
        status,
        note: note.map(str::to_string),
    }
}

/// `expected()` を `reading` と比べた行
fn rows_of(expected: &ExpectedPrivacy, reading: Option<&PrivacyReading>) -> Vec<PrivacyRow> {
    compare("id", "名前", expected, reading).rows
}

mod dedent {
    use super::*;

    #[test]
    fn 字下げを取り除き前後の空行を除く() {
        assert_eq!(dedent("  あ\n  い"), "あ\nい");
        // 共通の字下げだけを取り除く（内側の字下げは残す）
        assert_eq!(dedent("  あ\n    い\n  う"), "あ\n  い\nう");
        // 前後の空行を除く
        assert_eq!(dedent("\n\n  あ\n\n"), "あ");
        // 空白だけの行は空行に寄せる（字下げの長さに依らず完全一致で比べられる）
        assert_eq!(dedent("  あ\n   \n  い"), "あ\n\nい");
        // 字下げが無ければそのまま
        assert_eq!(dedent("あ\nい"), "あ\nい");
        // タブの字下げも取り除く
        assert_eq!(dedent("\tあ\n\tい"), "あ\nい");
        assert_eq!(dedent(""), "");
    }
}

mod data_kind {
    use super::*;

    #[test]
    fn 画面の並びで設定キーと対応する() {
        let keys: Vec<&str> = DataKind::ALL.iter().map(|k| k.config_key()).collect();
        assert_eq!(
            keys,
            [
                "personallyIdentifiable",
                "health",
                "financial",
                "authentication",
                "personalCommunications",
                "location",
                "webHistory",
                "userActivity",
                "websiteContent"
            ]
        );
    }

    #[test]
    fn 設定キーから種類を引ける() {
        let parsed: Vec<Option<DataKind>> = DataKind::ALL
            .iter()
            .map(|k| DataKind::parse(k.config_key()))
            .collect();
        assert_eq!(parsed, DataKind::ALL.map(Some));
    }

    #[test]
    fn 大文字小文字は区別する() {
        assert_eq!(DataKind::parse("Health"), None);
    }

    #[test]
    fn 未知の名前は無い() {
        assert_eq!(DataKind::parse("unknown"), None);
    }

    #[test]
    fn 集合は画面の並びで文字列にする() {
        let set = kinds(&[DataKind::Authentication, DataKind::PersonallyIdentifiable]);
        assert_eq!(format_kinds(&set), "personallyIdentifiable, authentication");
    }
}

mod fields {
    use super::*;

    fn only() -> ExpectedPrivacy {
        ExpectedPrivacy::default()
    }

    #[test]
    fn 何も書いていない() {
        assert_eq!(only().fields(), vec![]);
    }

    #[test]
    fn 単一用途だけ() {
        let e = ExpectedPrivacy {
            single_purpose: Some("目的".to_string()),
            ..only()
        };
        assert_eq!(e.fields(), vec![PrivacyField::SinglePurpose]);
    }

    #[test]
    fn 権限は書いた順() {
        let e = ExpectedPrivacy {
            permissions: Some(vec![
                ("host".to_string(), "h".to_string()),
                ("activeTab".to_string(), "a".to_string()),
            ]),
            ..only()
        };
        assert_eq!(
            e.fields(),
            vec![permission("host"), permission("activeTab")]
        );
    }

    #[test]
    fn リモートコードを使わないなら使用の欄だけ() {
        let e = ExpectedPrivacy {
            remote_code: Some(ExpectedRemoteCode {
                uses: false,
                justification: None,
            }),
            ..only()
        };
        assert_eq!(e.fields(), vec![PrivacyField::RemoteCodeUses]);
    }

    #[test]
    fn リモートコードを使うなら正当性の欄も() {
        let e = ExpectedPrivacy {
            remote_code: Some(ExpectedRemoteCode {
                uses: true,
                justification: Some("理由".to_string()),
            }),
            ..only()
        };
        assert_eq!(
            e.fields(),
            vec![
                PrivacyField::RemoteCodeUses,
                PrivacyField::RemoteCodeJustification
            ]
        );
    }

    #[test]
    fn データ使用はデータの種類と宣誓の2欄() {
        let e = ExpectedPrivacy {
            data_usage: Some(ExpectedDataUsage {
                collected: BTreeSet::new(),
                certify: true,
            }),
            ..only()
        };
        assert_eq!(
            e.fields(),
            vec![PrivacyField::DataCollected, PrivacyField::Certify]
        );
    }

    #[test]
    fn 空文字のポリシーurlも対象の欄() {
        let e = ExpectedPrivacy {
            policy_url: Some(String::new()),
            ..only()
        };
        assert_eq!(e.fields(), vec![PrivacyField::PolicyUrl]);
    }

    #[test]
    fn すべて書いたときの表示順() {
        let e = ExpectedPrivacy {
            single_purpose: Some("目的".to_string()),
            permissions: Some(vec![("host".to_string(), "h".to_string())]),
            remote_code: Some(ExpectedRemoteCode {
                uses: true,
                justification: Some("理由".to_string()),
            }),
            data_usage: Some(ExpectedDataUsage {
                collected: BTreeSet::new(),
                certify: true,
            }),
            policy_url: Some("https://example.com/privacy".to_string()),
        };
        assert_eq!(
            e.fields(),
            vec![
                PrivacyField::SinglePurpose,
                permission("host"),
                PrivacyField::RemoteCodeUses,
                PrivacyField::RemoteCodeJustification,
                PrivacyField::DataCollected,
                PrivacyField::Certify,
                PrivacyField::PolicyUrl,
            ]
        );
    }
}

mod value_of {
    use super::*;

    #[test]
    fn 単一用途の本文() {
        assert_eq!(
            expected().value_of(&PrivacyField::SinglePurpose),
            Some("目的".to_string())
        );
    }

    #[test]
    fn 権限の本文() {
        assert_eq!(
            expected().value_of(&permission("host")),
            Some("ホストの理由".to_string())
        );
    }

    #[test]
    fn 設定にない権限は対象外() {
        assert_eq!(expected().value_of(&permission("tabs")), None);
    }

    #[test]
    fn データの種類は画面の並びの文字列() {
        assert_eq!(
            expected().value_of(&PrivacyField::DataCollected),
            Some("personallyIdentifiable, authentication".to_string())
        );
    }

    #[test]
    fn 宣誓は真偽の文字列() {
        assert_eq!(
            expected().value_of(&PrivacyField::Certify),
            Some("true".to_string())
        );
    }

    #[test]
    fn リモートコードの使用は真偽の文字列() {
        let e = ExpectedPrivacy {
            remote_code: Some(ExpectedRemoteCode {
                uses: false,
                justification: None,
            }),
            ..ExpectedPrivacy::default()
        };
        assert_eq!(
            e.value_of(&PrivacyField::RemoteCodeUses),
            Some("false".to_string())
        );
    }

    #[test]
    fn 書いていない欄は対象外() {
        assert_eq!(expected().value_of(&PrivacyField::PolicyUrl), None);
    }
}

mod is_empty {
    use super::*;

    #[test]
    fn 何も書いていない() {
        assert!(ExpectedPrivacy::default().is_empty());
    }

    #[test]
    fn 空文字のポリシーurlだけでも対象がある() {
        let e = ExpectedPrivacy {
            policy_url: Some(String::new()),
            ..ExpectedPrivacy::default()
        };
        assert!(!e.is_empty());
    }
}

mod compare {
    use super::*;
    use ComparisonStatus::{Different, Error, Match, NotFetched};

    #[test]
    fn 読み出していなければ全欄が未取得() {
        assert_eq!(
            rows_of(&expected(), None),
            vec![
                row(PrivacyField::SinglePurpose, "目的", None, NotFetched, None),
                row(
                    permission("activeTab"),
                    "タブを確認",
                    None,
                    NotFetched,
                    None
                ),
                row(permission("host"), "ホストの理由", None, NotFetched, None),
                row(
                    PrivacyField::DataCollected,
                    "personallyIdentifiable, authentication",
                    None,
                    NotFetched,
                    None
                ),
                row(PrivacyField::Certify, "true", None, NotFetched, None),
            ]
        );
    }

    #[test]
    fn すべて一致() {
        assert_eq!(
            rows_of(&expected(), Some(&matching_reading())),
            vec![
                row(
                    PrivacyField::SinglePurpose,
                    "目的",
                    Some("目的"),
                    Match,
                    None
                ),
                row(
                    permission("activeTab"),
                    "タブを確認",
                    Some("タブを確認"),
                    Match,
                    None
                ),
                row(
                    permission("host"),
                    "ホストの理由",
                    Some("ホストの理由"),
                    Match,
                    None
                ),
                row(
                    PrivacyField::DataCollected,
                    "personallyIdentifiable, authentication",
                    Some("personallyIdentifiable, authentication"),
                    Match,
                    None
                ),
                row(PrivacyField::Certify, "true", Some("true"), Match, None),
            ]
        );
    }

    #[test]
    fn 本文の末尾の空白も差分() {
        let mut reading = matching_reading();
        reading.single_purpose = Some("目的 ".to_string());

        assert_eq!(
            rows_of(&expected(), Some(&reading))[0],
            row(
                PrivacyField::SinglePurpose,
                "目的",
                Some("目的 "),
                Different,
                None
            )
        );
    }

    #[test]
    fn 権限の本文の違いは差分() {
        let mut reading = matching_reading();
        reading
            .permissions
            .insert("host".to_string(), "別の理由".to_string());

        assert_eq!(
            rows_of(&expected(), Some(&reading))[2],
            row(
                permission("host"),
                "ホストの理由",
                Some("別の理由"),
                Different,
                None
            )
        );
    }

    #[test]
    fn データの種類の違いは差分() {
        let mut reading = matching_reading();
        reading.collected = Some(kinds(&[DataKind::PersonallyIdentifiable, DataKind::Health]));

        assert_eq!(
            rows_of(&expected(), Some(&reading))[3],
            row(
                PrivacyField::DataCollected,
                "personallyIdentifiable, authentication",
                Some("personallyIdentifiable, health"),
                Different,
                None
            )
        );
    }

    #[test]
    fn 宣誓が入っていなければ差分() {
        let mut reading = matching_reading();
        reading.certified = Some(false);

        assert_eq!(
            rows_of(&expected(), Some(&reading))[4],
            row(
                PrivacyField::Certify,
                "true",
                Some("false"),
                Different,
                None
            )
        );
    }

    #[test]
    fn ポリシーurlの違いは差分() {
        let e = ExpectedPrivacy {
            policy_url: Some("https://example.com/privacy".to_string()),
            ..ExpectedPrivacy::default()
        };
        let reading = PrivacyReading {
            policy_url: Some("https://old.example.com/privacy".to_string()),
            ..PrivacyReading::default()
        };

        assert_eq!(
            rows_of(&e, Some(&reading)),
            vec![row(
                PrivacyField::PolicyUrl,
                "https://example.com/privacy",
                Some("https://old.example.com/privacy"),
                Different,
                None
            )]
        );
    }

    #[test]
    fn 空文字のポリシーurlが正本なら空欄と一致() {
        let e = ExpectedPrivacy {
            policy_url: Some(String::new()),
            ..ExpectedPrivacy::default()
        };
        let reading = PrivacyReading {
            policy_url: Some(String::new()),
            ..PrivacyReading::default()
        };

        assert_eq!(
            rows_of(&e, Some(&reading)),
            vec![row(PrivacyField::PolicyUrl, "", Some(""), Match, None)]
        );
    }

    #[test]
    fn 単一用途の欄が画面に無ければ不整合() {
        let mut reading = matching_reading();
        reading.single_purpose = None;

        assert_eq!(
            rows_of(&expected(), Some(&reading))[0],
            row(
                PrivacyField::SinglePurpose,
                "目的",
                None,
                Error,
                Some("ダッシュボードの「プライバシー」タブに「単一用途の説明」の欄がありません")
            )
        );
    }

    #[test]
    fn 設定にある権限の欄が画面に無ければ不整合() {
        let mut reading = matching_reading();
        reading.screen_permissions = vec!["host".to_string()];
        reading.permissions.remove("activeTab");

        assert_eq!(
            rows_of(&expected(), Some(&reading))[1],
            row(
                permission("activeTab"),
                "タブを確認",
                None,
                Error,
                Some(
                    "ダッシュボードの「プライバシー」タブに「権限の正当性（activeTab）」の欄がありません"
                )
            )
        );
    }

    #[test]
    fn 画面に欄はあるが本文を読めていない権限は不整合() {
        let mut reading = matching_reading();
        reading.permissions.remove("host");

        assert_eq!(rows_of(&expected(), Some(&reading))[2].status, Error);
    }

    #[test]
    fn データの種類の欄が画面に無ければ不整合() {
        let mut reading = matching_reading();
        reading.collected = None;

        assert_eq!(
            rows_of(&expected(), Some(&reading))[3],
            row(
                PrivacyField::DataCollected,
                "personallyIdentifiable, authentication",
                None,
                Error,
                Some(
                    "ダッシュボードの「プライバシー」タブに「収集するデータの種類」の欄がありません"
                )
            )
        );
    }

    #[test]
    fn 宣誓の欄が画面に無ければ不整合() {
        let mut reading = matching_reading();
        reading.certified = None;

        assert_eq!(
            rows_of(&expected(), Some(&reading))[4],
            row(
                PrivacyField::Certify,
                "true",
                None,
                Error,
                Some(
                    "ダッシュボードの「プライバシー」タブに「データ使用の宣誓（3 項目）」の欄がありません"
                )
            )
        );
    }

    #[test]
    fn ポリシーurlの欄が画面に無ければ不整合() {
        let e = ExpectedPrivacy {
            policy_url: Some("https://example.com/privacy".to_string()),
            ..ExpectedPrivacy::default()
        };

        assert_eq!(
            rows_of(&e, Some(&PrivacyReading::default())),
            vec![row(
                PrivacyField::PolicyUrl,
                "https://example.com/privacy",
                None,
                Error,
                Some(
                    "ダッシュボードの「プライバシー」タブに「プライバシー ポリシーの URL」の欄がありません"
                )
            )]
        );
    }

    #[test]
    fn 画面にあって設定に無い権限は末尾に不整合の行として足す() {
        let mut reading = matching_reading();
        reading.screen_permissions.push("storage".to_string());

        assert_eq!(
            rows_of(&expected(), Some(&reading))[5],
            row(
                permission("storage"),
                "",
                None,
                Error,
                Some(
                    "ダッシュボードに権限「storage」の欄がありますが、設定の privacy.permissions にありません"
                )
            )
        );
    }

    #[test]
    fn 設定の欄は画面に余分な権限があっても一致のまま() {
        let mut reading = matching_reading();
        reading.screen_permissions.push("storage".to_string());

        let statuses: Vec<ComparisonStatus> = rows_of(&expected(), Some(&reading))
            .iter()
            .map(|r| r.status)
            .collect();

        assert_eq!(statuses, vec![Match, Match, Match, Match, Match, Error]);
    }

    #[test]
    fn permissionsを書かなければ画面の権限は気にしない() {
        let mut e = expected();
        e.permissions = None;
        let mut reading = matching_reading();
        reading.screen_permissions.push("storage".to_string());

        assert_eq!(rows_of(&e, Some(&reading)).len(), 3);
    }

    #[test]
    fn リモートコードの使用は画面側が未対応で不整合() {
        let e = ExpectedPrivacy {
            remote_code: Some(ExpectedRemoteCode {
                uses: false,
                justification: None,
            }),
            ..ExpectedPrivacy::default()
        };

        assert_eq!(
            rows_of(&e, Some(&matching_reading())),
            vec![row(
                PrivacyField::RemoteCodeUses,
                "false",
                None,
                Error,
                Some(
                    "リモートコードの欄はまだ扱えません（ダッシュボード上の構造を実画面で確認できていないため）"
                )
            )]
        );
    }

    #[test]
    fn リモートコードの正当性も画面側が未対応で不整合() {
        let e = ExpectedPrivacy {
            remote_code: Some(ExpectedRemoteCode {
                uses: true,
                justification: Some("理由".to_string()),
            }),
            ..ExpectedPrivacy::default()
        };

        assert_eq!(
            rows_of(&e, Some(&matching_reading()))[1],
            row(
                PrivacyField::RemoteCodeJustification,
                "理由",
                None,
                Error,
                Some(
                    "リモートコードの欄はまだ扱えません（ダッシュボード上の構造を実画面で確認できていないため）"
                )
            )
        );
    }

    #[test]
    fn 比較結果にアイテムの情報を入れる() {
        let c = compare("id", "名前", &expected(), None);

        assert_eq!(
            (c.item_id.as_str(), c.item_name.as_str(), c.error),
            ("id", "名前", None)
        );
    }
}

mod privacy_comparison {
    use super::*;

    fn comparison(reading: &PrivacyReading) -> PrivacyComparison {
        compare("id", "名前", &expected(), Some(reading))
    }

    #[test]
    fn 全欄が一致なら一致() {
        assert_eq!(
            comparison(&matching_reading()).status(),
            ComparisonStatus::Match
        );
    }

    #[test]
    fn 読み出していなければ未取得() {
        assert_eq!(
            compare("id", "名前", &expected(), None).status(),
            ComparisonStatus::NotFetched
        );
    }

    #[test]
    fn アイテム全体の読み出し失敗は行が一致でもエラー() {
        let mut c = comparison(&matching_reading());
        c.error = Some("開けませんでした".to_string());

        assert_eq!(c.status(), ComparisonStatus::Error);
    }

    #[test]
    fn 差分のある欄は書き換えで直せるので止める理由にならない() {
        let mut reading = matching_reading();
        reading.single_purpose = Some("目的 ".to_string());
        let c = comparison(&reading);

        assert_eq!(
            (c.different_fields(), c.blockers()),
            (vec![&PrivacyField::SinglePurpose], Vec::<String>::new())
        );
    }

    #[test]
    fn 書き換えで直せない不整合は欄名つきの説明() {
        let mut reading = matching_reading();
        reading.screen_permissions = vec!["host".to_string()];
        reading.permissions.remove("activeTab");

        assert_eq!(
            comparison(&reading).blockers(),
            vec![
                "権限の正当性（activeTab）: ダッシュボードの「プライバシー」タブに「権限の正当性（activeTab）」の欄がありません"
                    .to_string()
            ]
        );
    }
}

mod describe {
    use super::*;
    use ComparisonStatus::{Different, Error, Match, NotFetched};

    #[test]
    fn 一致は1行() {
        let r = row(
            PrivacyField::SinglePurpose,
            "目的",
            Some("目的"),
            Match,
            None,
        );

        assert_eq!(describe(&r), "[プライバシー] 単一用途の説明: 一致\n");
    }

    #[test]
    fn 未取得は1行() {
        let r = row(PrivacyField::SinglePurpose, "目的", None, NotFetched, None);

        assert_eq!(describe(&r), "[プライバシー] 単一用途の説明: 未取得\n");
    }

    #[test]
    fn エラーは理由つき() {
        let r = row(
            permission("activeTab"),
            "",
            None,
            Error,
            Some("欄がありません"),
        );

        assert_eq!(
            describe(&r),
            "[プライバシー] 権限の正当性（activeTab）: エラー: 欄がありません\n"
        );
    }

    #[test]
    fn 理由の無いエラーは理由を空にする() {
        let r = row(PrivacyField::Certify, "true", None, Error, None);

        assert_eq!(
            describe(&r),
            "[プライバシー] データ使用の宣誓（3 項目）: エラー: \n"
        );
    }

    #[test]
    fn 長い本文の差分は行単位の差分() {
        let r = row(
            PrivacyField::SinglePurpose,
            "目的",
            Some("古い目的"),
            Different,
            None,
        );

        assert_eq!(
            describe(&r),
            "[プライバシー] 単一用途の説明: 差分あり\n- 古い目的\n+ 目的\n"
        );
    }

    #[test]
    fn 権限の本文も行単位の差分() {
        let r = row(permission("host"), "a\nb", Some("a\nB"), Different, None);

        assert_eq!(
            describe(&r),
            "[プライバシー] 権限の正当性（host）: 差分あり\n  a\n- B\n+ b\n"
        );
    }

    #[test]
    fn リモートコードの正当性も行単位の差分() {
        let r = row(
            PrivacyField::RemoteCodeJustification,
            "新",
            Some("旧"),
            Different,
            None,
        );

        assert_eq!(
            describe(&r),
            "[プライバシー] リモートコードの正当性: 差分あり\n- 旧\n+ 新\n"
        );
    }

    #[test]
    fn 短い欄は現在値と正本を並べる() {
        let r = row(
            PrivacyField::DataCollected,
            "personallyIdentifiable, authentication",
            Some(""),
            Different,
            None,
        );

        assert_eq!(
            describe(&r),
            "[プライバシー] 収集するデータの種類: 差分あり\n- \n+ personallyIdentifiable, authentication\n"
        );
    }

    #[test]
    fn ポリシーurlは1行の差分() {
        let r = row(
            PrivacyField::PolicyUrl,
            "https://example.com/privacy",
            Some("https://old.example.com/privacy"),
            Different,
            None,
        );

        assert_eq!(
            describe(&r),
            "[プライバシー] プライバシー ポリシーの URL: 差分あり\n- https://old.example.com/privacy\n+ https://example.com/privacy\n"
        );
    }

    #[test]
    fn 行単位で同じなら見えない違いの位置を示す() {
        // 改行が CRLF か LF かだけの違い（行差分は改行を揃えて比べる）。相違は 2 文字目
        let r = row(
            PrivacyField::SinglePurpose,
            "a\nb",
            Some("a\r\nb"),
            Different,
            None,
        );

        assert_eq!(
            describe(&r),
            "[プライバシー] 単一用途の説明: 差分あり\n  （行単位では同じです。2 文字目に見えない違いがあります）\n"
        );
    }

    #[test]
    fn 文字列が完全に同じなのに差分なら位置を示さない() {
        let r = row(PrivacyField::SinglePurpose, "a", Some("a"), Different, None);

        assert_eq!(
            describe(&r),
            "[プライバシー] 単一用途の説明: 差分あり\n  （行単位では同じです。見えない違いがあります）\n"
        );
    }
}
