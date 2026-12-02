//! 設定の `privacy`（「プライバシー」タブの正本）の読込・正本の組み立て・`--only privacy` による対象の絞り込み。
//! Chrome を開く前の検証なので、誤りは `Config` エラー（終了コード 2）になる。
//!
//! 正本ファイルは 1 つの共有フォルダーに 1 回だけ作り、各テストは読むだけにする（テストごとに書き直さない）。

mod common;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use common::{ITEM_A, ITEM_B, config_err, test_paths, work_dir};
use edictora::cli::args::parse;
use edictora::cli::select_targets;
use edictora::config::{self, EdictoraConfig, TextSource};
use edictora::listing::ExpectedItem;
use edictora::privacy::{self, DataKind, ExpectedDataUsage, ExpectedPrivacy, ExpectedRemoteCode};

/// 正本ファイル（ReviewForMD の store-listing.txt と同じ形: 権限の正当性は字下げされている）
const LISTING: &str = "■ 単一の目的の説明\n閲覧中のページを Markdown にする\n\n■ データの使用に関する開示\n（略）\n\n■ 権限の正当性\n\n  activeTab:\n  タブを確認するために使用します。\n  二行目です。\n\n  storage:\n  表示言語を保存するために使用します。\n\n  ホスト権限:\n  PR ページを読み取ります。\n\n■ プライバシーポリシー URL\nhttps://example.com/privacy\n";

/// 共有の作業フォルダー（`repo/webstore` に正本ファイルがある）
fn dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = work_dir("config_privacy_shared");
        let webstore = dir.join("repo").join("webstore");
        std::fs::create_dir_all(&webstore).unwrap();
        // CRLF の正本でも同じ結果になることも確かめる
        std::fs::write(
            webstore.join("store-listing.txt"),
            LISTING.replace('\n', "\r\n"),
        )
        .unwrap();
        std::fs::write(webstore.join("empty.txt"), "■ 見出し\n\n■ 次\n").unwrap();
        std::fs::write(
            webstore.join("long.txt"),
            format!("■ 長い\n{}\n■ 次\n", "あ".repeat(1001)),
        )
        .unwrap();
        std::fs::write(
            webstore.join("ok1000.txt"),
            format!("■ 長い\n{}\n■ 次\n", "あ".repeat(1000)),
        )
        .unwrap();
        // 1,002 文字（UTF-16 の単位）になる 501 文字
        std::fs::write(
            webstore.join("emoji.txt"),
            format!("■ 長い\n{}\n■ 次\n", "😀".repeat(501)),
        )
        .unwrap();
        // 説明（テキスト）も持つ別アイテム用
        std::fs::write(webstore.join("desc.txt"), "■ 説明\n本文です\n■ カテゴリ\n").unwrap();
        dir
    })
    .as_path()
}

fn webstore_file(name: &str) -> PathBuf {
    dir().join("repo").join("webstore").join(name)
}

fn parse_config(json: &str) -> edictora::Result<EdictoraConfig> {
    config::parse(
        json,
        &dir().join("config.json"),
        None,
        None,
        &test_paths(dir()),
    )
}

fn item_json(privacy: &str) -> String {
    format!(
        r#"{{ "items": [ {{ "itemId": "{ITEM_A}", "name": "テスト", "baseDir": "repo", "privacy": {privacy} }} ] }}"#
    )
}

const FILE: &str = r#""file": "webstore/store-listing.txt""#;

fn full_privacy() -> String {
    format!(
        r#"{{
        "singlePurpose": {{ {FILE}, "sectionStart": "^■ 単一の目的の説明$", "sectionEnd": "^■ データの使用に関する開示$" }},
        "permissions": {{
          "activeTab": {{ {FILE}, "sectionStart": "^  activeTab:$", "sectionEnd": "^  storage:$" }},
          "storage": {{ {FILE}, "sectionStart": "^  storage:$", "sectionEnd": "^  ホスト権限:$" }},
          "host": {{ {FILE}, "sectionStart": "^  ホスト権限:$", "sectionEnd": "^■ プライバシーポリシー URL$" }}
        }},
        "remoteCode": {{ "uses": false }},
        "dataUsage": {{ "collected": ["personallyIdentifiable", "authentication"], "certify": true }}
      }}"#
    )
}

/// 設定の `privacy` だけを持つアイテムの設定（`privacy` の検証は `parse_privacy` が行う）
fn privacy_config(privacy: &str) -> config::PrivacyConfig {
    parse_config(&item_json(privacy)).unwrap().items[0]
        .privacy
        .clone()
        .expect("privacy")
}

/// 設定の誤りの場所（アイテムの `privacy`）
fn place() -> String {
    format!("items[1] ({ITEM_A}).privacy")
}

fn source(file: &str, start: &str, end: &str) -> TextSource {
    TextSource {
        file_path: webstore_file(file),
        section_start: Some(start.to_string()),
        section_end: Some(end.to_string()),
    }
}

// ───────── 設定の読込（`parse_privacy`・各キーの検査） ─────────

mod parse_privacy {
    use super::*;

    #[test]
    fn 全部入りの設定を読む() {
        let parsed = parse_config(&item_json(&full_privacy())).unwrap();

        assert_eq!(
            parsed.items[0].privacy,
            Some(config::PrivacyConfig {
                single_purpose: Some(source(
                    "store-listing.txt",
                    "^■ 単一の目的の説明$",
                    "^■ データの使用に関する開示$"
                )),
                permissions: Some(vec![
                    (
                        "activeTab".to_string(),
                        source("store-listing.txt", "^  activeTab:$", "^  storage:$")
                    ),
                    (
                        "storage".to_string(),
                        source("store-listing.txt", "^  storage:$", "^  ホスト権限:$")
                    ),
                    (
                        "host".to_string(),
                        source(
                            "store-listing.txt",
                            "^  ホスト権限:$",
                            "^■ プライバシーポリシー URL$"
                        )
                    ),
                ]),
                remote_code: Some(config::privacy::RemoteCodeConfig {
                    uses: false,
                    justification: None
                }),
                data_usage: Some(config::privacy::DataUsageConfig {
                    collected: vec![DataKind::PersonallyIdentifiable, DataKind::Authentication],
                    certify: true
                }),
                policy_url: None,
            })
        );
    }

    #[test]
    fn privacyだけを管理するアイテムはロケールを持たなくてよい() {
        let parsed = parse_config(&item_json(&full_privacy())).unwrap();

        assert!(parsed.items[0].locales.is_empty());
    }

    #[test]
    fn 一部の欄だけを書ける() {
        let p = privacy_config(r#"{ "dataUsage": { "collected": [], "certify": true } }"#);

        assert_eq!(
            p,
            config::PrivacyConfig {
                data_usage: Some(config::privacy::DataUsageConfig {
                    collected: vec![],
                    certify: true
                }),
                ..config::PrivacyConfig::default()
            }
        );
    }

    #[test]
    fn リモートコードを使うなら正当性の区間を読む() {
        let p = privacy_config(&format!(
            r#"{{ "remoteCode": {{ "uses": true, "justification": {{ {FILE}, "sectionStart": "^■ 単一の目的の説明$", "sectionEnd": "^■ データの使用に関する開示$" }} }} }}"#
        ));

        assert_eq!(
            p.remote_code,
            Some(config::privacy::RemoteCodeConfig {
                uses: true,
                justification: Some(source(
                    "store-listing.txt",
                    "^■ 単一の目的の説明$",
                    "^■ データの使用に関する開示$"
                )),
            })
        );
    }

    #[test]
    fn 区間を指定しなければファイル全体() {
        let p = privacy_config(&format!(r#"{{ "singlePurpose": {{ {FILE} }} }}"#));

        assert_eq!(
            p.single_purpose,
            Some(TextSource {
                file_path: webstore_file("store-listing.txt"),
                section_start: None,
                section_end: None,
            })
        );
    }

    #[test]
    fn ポリシーurlは前後の空白を除いて読む() {
        let p = privacy_config(r#"{ "policyUrl": "  https://example.com/privacy  " }"#);

        assert_eq!(p.policy_url.as_deref(), Some("https://example.com/privacy"));
    }

    #[test]
    fn 空文字のポリシーurlは空欄が正本() {
        let p = privacy_config(r#"{ "policyUrl": "" }"#);

        assert_eq!(p.policy_url.as_deref(), Some(""));
    }

    #[test]
    fn ちょうど上限のポリシーurl() {
        let url = format!("https://example.com/{}", "a".repeat(2048 - 20));
        let p = privacy_config(&format!(r#"{{ "policyUrl": "{url}" }}"#));

        assert_eq!(p.policy_url, Some(url));
    }

    #[test]
    fn 空のprivacyは誤り() {
        assert_eq!(
            config_err(parse_config(&item_json("{}"))),
            format!(
                "{}: singlePurpose・permissions・remoteCode・dataUsage・policyUrl のどれか 1 つ以上を書いてください",
                place()
            )
        );
    }

    #[test]
    fn 未知のキーは誤り() {
        let m = config_err(parse_config(&item_json(
            r#"{ "dataUsage": { "collected": [], "certify": true }, "extra": 1 }"#,
        )));

        assert!(m.contains("unknown field `extra`"), "{m}");
    }

    #[test]
    fn 検査は書いた欄の順で最初の誤りで止まる() {
        // singlePurpose の誤り（file が無い）が、後ろの permissions の誤り（空）より先に出る
        let m = config_err(parse_config(&item_json(
            r#"{ "singlePurpose": {}, "permissions": {} }"#,
        )));

        assert_eq!(
            m,
            format!("{}.singlePurpose: file を指定してください", place())
        );
    }
}

mod parse_permissions {
    use super::*;

    #[test]
    fn 権限は書いた順を保つ() {
        let p = privacy_config(&full_privacy());

        let keys: Vec<String> = p.permissions.unwrap().into_iter().map(|(k, _)| k).collect();
        assert_eq!(keys, ["activeTab", "storage", "host"]);
    }

    #[test]
    fn 権限が空() {
        assert_eq!(
            config_err(parse_config(&item_json(r#"{ "permissions": {} }"#))),
            format!("{}.permissions: 権限を 1 つ以上書いてください", place())
        );
    }

    #[test]
    fn 権限名の前に空白() {
        let json = item_json(&format!(
            r#"{{ "permissions": {{ " activeTab": {{ {FILE} }} }} }}"#
        ));

        assert_eq!(
            config_err(parse_config(&json)),
            format!(
                "{}.permissions: 権限名「 activeTab」が正しくありません（manifest の権限名か、ホスト権限なら host。前後に空白は付けられません）",
                place()
            )
        );
    }

    #[test]
    fn 権限名が空文字() {
        let json = item_json(&format!(r#"{{ "permissions": {{ "": {{ {FILE} }} }} }}"#));

        assert_eq!(
            config_err(parse_config(&json)),
            format!(
                "{}.permissions: 権限名「」が正しくありません（manifest の権限名か、ホスト権限なら host。前後に空白は付けられません）",
                place()
            )
        );
    }

    #[test]
    fn 権限名の重複() {
        let json = item_json(&format!(
            r#"{{ "permissions": {{ "tabs": {{ {FILE} }}, "tabs": {{ {FILE} }} }} }}"#
        ));

        assert_eq!(
            config_err(parse_config(&json)),
            format!(
                "{}.permissions: 権限「tabs」が複数回書かれています",
                place()
            )
        );
    }

    #[test]
    fn 権限の値がnull() {
        assert_eq!(
            config_err(parse_config(&item_json(
                r#"{ "permissions": { "tabs": null } }"#
            ))),
            format!(
                "{}.permissions.tabs: file（と sectionStart / sectionEnd）を指定してください",
                place()
            )
        );
    }

    #[test]
    fn 権限の本文の誤りは権限名つきの場所で出る() {
        assert_eq!(
            config_err(parse_config(&item_json(
                r#"{ "permissions": { "tabs": { "sectionStart": "^a$", "sectionEnd": "^b$" } } }"#
            ))),
            format!("{}.permissions.tabs: file を指定してください", place())
        );
    }
}

mod parse_remote_code {
    use super::*;

    #[test]
    fn usesが無い() {
        assert_eq!(
            config_err(parse_config(&item_json(r#"{ "remoteCode": {} }"#))),
            format!(
                "{}.remoteCode: uses（true か false）を指定してください",
                place()
            )
        );
    }

    #[test]
    fn usesがtrueなのに正当性が無い() {
        assert_eq!(
            config_err(parse_config(&item_json(
                r#"{ "remoteCode": { "uses": true } }"#
            ))),
            format!(
                "{}.remoteCode: uses が true のときは justification（正当性の区間）が必要です",
                place()
            )
        );
    }

    #[test]
    fn usesがfalseなのに正当性がある() {
        let json = item_json(&format!(
            r#"{{ "remoteCode": {{ "uses": false, "justification": {{ {FILE} }} }} }}"#
        ));

        assert_eq!(
            config_err(parse_config(&json)),
            format!(
                "{}.remoteCode: uses が false のときは justification は書けません",
                place()
            )
        );
    }

    #[test]
    fn 正当性の本文の誤りは場所つきで出る() {
        let json = item_json(
            r#"{ "remoteCode": { "uses": true, "justification": { "sectionStart": "^a$", "sectionEnd": "^b$" } } }"#,
        );

        assert_eq!(
            config_err(parse_config(&json)),
            format!(
                "{}.remoteCode.justification: file を指定してください",
                place()
            )
        );
    }
}

mod parse_data_usage {
    use super::*;

    #[test]
    fn 宣誓がfalse() {
        assert_eq!(
            config_err(parse_config(&item_json(
                r#"{ "dataUsage": { "collected": [], "certify": false } }"#
            ))),
            format!(
                "{}.dataUsage: certify は true だけを指定できます（3 つの宣誓チェックを入れる意味です。false や省略はできません）",
                place()
            )
        );
    }

    #[test]
    fn 宣誓が無い() {
        assert_eq!(
            config_err(parse_config(&item_json(
                r#"{ "dataUsage": { "collected": [] } }"#
            ))),
            format!(
                "{}.dataUsage: certify は true だけを指定できます（3 つの宣誓チェックを入れる意味です。false や省略はできません）",
                place()
            )
        );
    }

    #[test]
    fn collectedが無い() {
        assert_eq!(
            config_err(parse_config(&item_json(
                r#"{ "dataUsage": { "certify": true } }"#
            ))),
            format!(
                "{}.dataUsage: collected（データの種類の配列。何も収集しないなら []）を指定してください",
                place()
            )
        );
    }

    #[test]
    fn 未知のデータの種類() {
        assert_eq!(
            config_err(parse_config(&item_json(
                r#"{ "dataUsage": { "collected": ["pii"], "certify": true } }"#
            ))),
            format!(
                "{}.dataUsage: collected の「pii」は不明なデータの種類です（使えるもの: personallyIdentifiable, health, financial, authentication, personalCommunications, location, webHistory, userActivity, websiteContent）",
                place()
            )
        );
    }

    #[test]
    fn データの種類の重複() {
        assert_eq!(
            config_err(parse_config(&item_json(
                r#"{ "dataUsage": { "collected": ["health", "health"], "certify": true } }"#
            ))),
            format!(
                "{}.dataUsage: collected に「health」が複数回書かれています",
                place()
            )
        );
    }

    #[test]
    fn collectedの誤りは宣誓の誤りより先に出る() {
        let m = config_err(parse_config(&item_json(
            r#"{ "dataUsage": { "collected": ["pii"], "certify": false } }"#,
        )));

        assert!(m.contains("不明なデータの種類"), "{m}");
    }
}

mod parse_policy_url {
    use super::*;

    #[test]
    fn httpでないurl() {
        assert_eq!(
            config_err(parse_config(&item_json(
                r#"{ "policyUrl": "ftp://example.com/privacy" }"#
            ))),
            format!(
                "{}.policyUrl: http(s) の絶対 URL を指定してください: ftp://example.com/privacy",
                place()
            )
        );
    }

    #[test]
    fn 相対url() {
        assert_eq!(
            config_err(parse_config(&item_json(
                r#"{ "policyUrl": "privacy.html" }"#
            ))),
            format!(
                "{}.policyUrl: http(s) の絶対 URL を指定してください: privacy.html",
                place()
            )
        );
    }

    #[test]
    fn 上限を1文字超えるurl() {
        let url = format!("https://example.com/{}", "a".repeat(2049 - 20));

        assert_eq!(
            config_err(parse_config(&item_json(&format!(
                r#"{{ "policyUrl": "{url}" }}"#
            )))),
            format!(
                "{}.policyUrl: URL が 2,049 文字で、ダッシュボードの上限 2,048 文字を超えています",
                place()
            )
        );
    }
}

mod parse_source {
    use super::*;

    #[test]
    fn fileが無い() {
        assert_eq!(
            config_err(parse_config(&item_json(
                r#"{ "singlePurpose": { "sectionStart": "^a$", "sectionEnd": "^b$" } }"#
            ))),
            format!("{}.singlePurpose: file を指定してください", place())
        );
    }

    #[test]
    fn fileが空白だけ() {
        assert_eq!(
            config_err(parse_config(&item_json(
                r#"{ "singlePurpose": { "file": "  " } }"#
            ))),
            format!("{}.singlePurpose: file を指定してください", place())
        );
    }

    #[test]
    fn sectionstartだけ() {
        let json = item_json(&format!(
            r#"{{ "singlePurpose": {{ {FILE}, "sectionStart": "^a$" }} }}"#
        ));

        assert_eq!(
            config_err(parse_config(&json)),
            format!(
                "{}.singlePurpose: sectionStart と sectionEnd は両方指定してください（または両方とも省略）",
                place()
            )
        );
    }

    #[test]
    fn sectionendだけ() {
        let json = item_json(&format!(
            r#"{{ "singlePurpose": {{ {FILE}, "sectionEnd": "^a$" }} }}"#
        ));

        assert_eq!(
            config_err(parse_config(&json)),
            format!(
                "{}.singlePurpose: sectionStart と sectionEnd は両方指定してください（または両方とも省略）",
                place()
            )
        );
    }

    #[test]
    fn sectionstartの正規表現が不正() {
        let json = item_json(&format!(
            r#"{{ "singlePurpose": {{ {FILE}, "sectionStart": "(", "sectionEnd": "^b$" }} }}"#
        ));

        let m = config_err(parse_config(&json));

        assert!(
            m.starts_with(&format!(
                "{}.singlePurpose.sectionStart の正規表現が",
                place()
            )),
            "{m}"
        );
    }

    #[test]
    fn sectionendの正規表現が不正() {
        let json = item_json(&format!(
            r#"{{ "singlePurpose": {{ {FILE}, "sectionStart": "^a$", "sectionEnd": "(" }} }}"#
        ));

        let m = config_err(parse_config(&json));

        assert!(
            m.starts_with(&format!(
                "{}.singlePurpose.sectionEnd の正規表現が",
                place()
            )),
            "{m}"
        );
    }

    #[test]
    fn 先読みは使えない() {
        let json = item_json(&format!(
            r#"{{ "singlePurpose": {{ {FILE}, "sectionStart": "^(?=a)", "sectionEnd": "^b$" }} }}"#
        ));

        let m = config_err(parse_config(&json));

        assert!(m.contains("先読み・後読み・後方参照は使えません"), "{m}");
    }

    #[test]
    fn ファイルが無い() {
        let m = config_err(parse_config(&item_json(
            r#"{ "singlePurpose": { "file": "webstore/none.txt" } }"#,
        )));

        assert!(
            m.starts_with("正本ファイルが存在しません: ")
                && m.ends_with(&format!("none.txt（{}.singlePurpose）", place())),
            "{m}"
        );
    }
}

// ───────── 正本の組み立て（`privacy::build_expected`。Chrome を開く前の検証） ─────────

mod build_expected {
    use super::*;

    fn built(privacy: &str) -> edictora::Result<Option<ExpectedPrivacy>> {
        let parsed = parse_config(&item_json(privacy)).unwrap();
        privacy::build_expected(&parsed.items[0])
    }

    /// 誤りの場所（`build_expected` が使う「表示名 (アイテム ID) privacy.キー」の形）
    fn at(key: &str) -> String {
        format!("テスト ({ITEM_A}) privacy.{key}")
    }

    #[test]
    fn 全部入りの正本を組み立てる() {
        assert_eq!(
            built(&full_privacy()).unwrap(),
            Some(ExpectedPrivacy {
                single_purpose: Some("閲覧中のページを Markdown にする".to_string()),
                permissions: Some(vec![
                    (
                        "activeTab".to_string(),
                        "タブを確認するために使用します。\n二行目です。".to_string()
                    ),
                    (
                        "storage".to_string(),
                        "表示言語を保存するために使用します。".to_string()
                    ),
                    ("host".to_string(), "PR ページを読み取ります。".to_string()),
                ]),
                remote_code: Some(ExpectedRemoteCode {
                    uses: false,
                    justification: None
                }),
                data_usage: Some(ExpectedDataUsage {
                    collected: [DataKind::PersonallyIdentifiable, DataKind::Authentication]
                        .into_iter()
                        .collect(),
                    certify: true
                }),
                policy_url: None,
            })
        );
    }

    #[test]
    fn privacyを書いていないアイテムは対象外() {
        let json = format!(
            r#"{{ "items": [ {{ "itemId": "{ITEM_A}", "name": "テスト", "baseDir": "repo", "locales": {{ "ja": {{ "description": {{ "file": "webstore/desc.txt" }} }} }} }} ] }}"#
        );
        let parsed = parse_config(&json).unwrap();

        assert_eq!(privacy::build_expected(&parsed.items[0]).unwrap(), None);
    }

    #[test]
    fn リモートコードの正当性は本文を取り出す() {
        let privacy = format!(
            r#"{{ "remoteCode": {{ "uses": true, "justification": {{ {FILE}, "sectionStart": "^■ 単一の目的の説明$", "sectionEnd": "^■ データの使用に関する開示$" }} }} }}"#
        );

        assert_eq!(
            built(&privacy).unwrap().unwrap().remote_code,
            Some(ExpectedRemoteCode {
                uses: true,
                justification: Some("閲覧中のページを Markdown にする".to_string()),
            })
        );
    }

    #[test]
    fn ポリシーurlはそのまま正本になる() {
        assert_eq!(
            built(r#"{ "policyUrl": "https://example.com/privacy" }"#)
                .unwrap()
                .unwrap()
                .policy_url,
            Some("https://example.com/privacy".to_string())
        );
    }

    #[test]
    fn 空の本文は誤り() {
        let privacy = r#"{ "singlePurpose": { "file": "webstore/empty.txt", "sectionStart": "^■ 見出し$", "sectionEnd": "^■ 次$" } }"#;

        assert_eq!(
            config_err(built(privacy)),
            format!("正本の本文が空です（{}）", at("singlePurpose"))
        );
    }

    #[test]
    fn ちょうど上限の本文() {
        let privacy = r#"{ "singlePurpose": { "file": "webstore/ok1000.txt", "sectionStart": "^■ 長い$", "sectionEnd": "^■ 次$" } }"#;

        assert_eq!(
            built(privacy).unwrap().unwrap().single_purpose,
            Some("あ".repeat(1000))
        );
    }

    #[test]
    fn 上限を1文字超える本文() {
        let privacy = r#"{ "singlePurpose": { "file": "webstore/long.txt", "sectionStart": "^■ 長い$", "sectionEnd": "^■ 次$" } }"#;

        assert_eq!(
            config_err(built(privacy)),
            format!(
                "正本の本文が 1,001 文字で、上限の 1,000 文字を超えています（{}）",
                at("singlePurpose")
            )
        );
    }

    #[test]
    fn 文字数はutf16の単位で数える() {
        let privacy = r#"{ "singlePurpose": { "file": "webstore/emoji.txt", "sectionStart": "^■ 長い$", "sectionEnd": "^■ 次$" } }"#;

        assert_eq!(
            config_err(built(privacy)),
            format!(
                "正本の本文が 1,002 文字で、上限の 1,000 文字を超えています（{}）",
                at("singlePurpose")
            )
        );
    }

    #[test]
    fn 権限の本文の誤りは権限名つきの場所で出る() {
        let privacy = r#"{ "permissions": { "tabs": { "file": "webstore/empty.txt", "sectionStart": "^■ 見出し$", "sectionEnd": "^■ 次$" } } }"#;

        assert_eq!(
            config_err(built(privacy)),
            format!("正本の本文が空です（{}）", at("permissions.tabs"))
        );
    }

    #[test]
    fn リモートコードの正当性の誤りは場所つきで出る() {
        let privacy = r#"{ "remoteCode": { "uses": true, "justification": { "file": "webstore/empty.txt", "sectionStart": "^■ 見出し$", "sectionEnd": "^■ 次$" } } }"#;

        assert_eq!(
            config_err(built(privacy)),
            format!("正本の本文が空です（{}）", at("remoteCode.justification"))
        );
    }

    #[test]
    fn 区間の見出しが無い() {
        let privacy = format!(
            r#"{{ "singlePurpose": {{ {FILE}, "sectionStart": "^■ 無い見出し$", "sectionEnd": "^■ 次$" }} }}"#
        );

        let m = config_err(built(&privacy));

        assert!(m.contains("^■ 無い見出し$"), "{m}");
    }

    #[test]
    fn 本文の誤りは書いた欄の順で最初の誤りが出る() {
        let privacy = r#"{
            "singlePurpose": { "file": "webstore/long.txt", "sectionStart": "^■ 長い$", "sectionEnd": "^■ 次$" },
            "permissions": { "tabs": { "file": "webstore/empty.txt", "sectionStart": "^■ 見出し$", "sectionEnd": "^■ 次$" } }
        }"#;

        assert_eq!(
            config_err(built(privacy)),
            format!(
                "正本の本文が 1,001 文字で、上限の 1,000 文字を超えています（{}）",
                at("singlePurpose")
            )
        );
    }
}

// ───────── 対象の絞り込み（`select_targets`） ─────────

fn targets(json: &str, args: &[&str]) -> edictora::Result<Vec<ExpectedItem>> {
    let config = parse_config(json).unwrap();
    select_targets(&config, &parse(args).unwrap())
}

/// ITEM_A: テキスト（ja）と privacy の両方、ITEM_B: テキストだけ
fn two_items() -> String {
    format!(
        r#"{{ "items": [
          {{ "itemId": "{ITEM_A}", "name": "A", "baseDir": "repo",
             "locales": {{ "ja": {{ "description": {{ "file": "webstore/desc.txt" }} }} }},
             "privacy": {{ "singlePurpose": {{ "file": "webstore/desc.txt" }} }} }},
          {{ "itemId": "{ITEM_B}", "name": "B", "baseDir": "repo",
             "locales": {{ "ja": {{ "description": {{ "file": "webstore/desc.txt" }} }} }} }}
        ] }}"#
    )
}

mod select_targets {
    use super::*;

    #[test]
    fn 既定はテキストと画像とプライバシーのすべて() {
        let items = targets(&two_items(), &["diff"]).unwrap();

        let summary: Vec<(&str, usize, bool)> = items
            .iter()
            .map(|i| (i.item_id.as_str(), i.locales.len(), i.has_privacy()))
            .collect();
        assert_eq!(summary, vec![(ITEM_A, 1, true), (ITEM_B, 1, false)]);
    }

    #[test]
    fn only_privacyはプライバシーだけで書いていないアイテムは黙って除く() {
        let items = targets(&two_items(), &["diff", "--only", "privacy"]).unwrap();

        let summary: Vec<(&str, usize, bool)> = items
            .iter()
            .map(|i| (i.item_id.as_str(), i.locales.len(), i.has_privacy()))
            .collect();
        assert_eq!(summary, vec![(ITEM_A, 0, true)]);
    }

    #[test]
    fn only_privacyでは画像を対象にしない() {
        let items = targets(&two_items(), &["diff", "--only", "privacy"]).unwrap();

        assert!(items[0].images.is_none());
    }

    #[test]
    fn only_privacyでアイテムを明示して対象が無ければ誤り() {
        let m = config_err(targets(
            &two_items(),
            &["diff", "--only", "privacy", "--item", ITEM_B],
        ));

        assert!(m.contains(ITEM_B), "{m}");
    }

    #[test]
    fn only_textではプライバシーを対象にしない() {
        let items = targets(&two_items(), &["push", "--only", "text"]).unwrap();

        assert_eq!(
            items.iter().map(|i| i.has_privacy()).collect::<Vec<_>>(),
            vec![false, false]
        );
    }

    #[test]
    fn locale指定ではプライバシーを絞らない() {
        let items = targets(&two_items(), &["diff", "--locale", "ja"]).unwrap();

        assert!(
            items[0].has_privacy(),
            "全言語共通なので --locale では絞らない"
        );
    }

    #[test]
    fn locale指定はテキストのロケールだけを絞る() {
        let items = targets(&two_items(), &["diff", "--locale", "ja"]).unwrap();

        assert_eq!(items[0].locales.len(), 1);
    }
}
