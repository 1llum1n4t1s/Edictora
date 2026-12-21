//! C# の ConfigLoader.test.cs の移植（設定ファイル全体の読込・検証）。
//! 誤りはすべて `Config` エラー（終了コード 2）になり、Chrome を開く前に止まる。

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use common::{ITEM_A, ITEM_B, config_err, test_paths, work_dir};
use edictora::Error;
use edictora::app_paths::AppPaths;
use edictora::config::{self, EdictoraConfig, ItemConfig, LocaleConfig, TextSource};
use edictora::listing::{DESCRIPTION_MAX_LENGTH, ListingField, build_expected};
use regex::Regex;

/// テストごとの作業フォルダー（repo/webstore/listing.txt と whole.txt を置く）
struct Ctx {
    dir: PathBuf,
    paths: AppPaths,
}

impl Ctx {
    fn new(name: &str) -> Ctx {
        let dir = work_dir(name);
        let webstore = dir.join("repo").join("webstore");
        std::fs::create_dir_all(&webstore).unwrap();
        std::fs::write(
            webstore.join("listing.txt"),
            "■ 説明\n本文です\n■ カテゴリ\n",
        )
        .unwrap();
        std::fs::write(webstore.join("whole.txt"), "全体の説明\n").unwrap();
        let paths = test_paths(&dir);
        Ctx { dir, paths }
    }

    fn config_path(&self) -> PathBuf {
        self.dir.join("config.json")
    }

    fn parse(&self, json: &str) -> edictora::Result<EdictoraConfig> {
        config::parse(json, &self.config_path(), None, None, &self.paths)
    }

    fn parse_with_overrides(
        &self,
        json: &str,
        profile: Option<&str>,
        chrome: Option<&str>,
    ) -> edictora::Result<EdictoraConfig> {
        config::parse(json, &self.config_path(), profile, chrome, &self.paths)
    }

    fn webstore(&self, name: &str) -> PathBuf {
        self.dir.join("repo").join("webstore").join(name)
    }
}

/// アイテム 1 件の設定ファイル（`extra` はアイテムの中身の続き）
fn item_json(extra: &str) -> String {
    format!(r#"{{ "items": [ {{ "itemId": "{ITEM_A}", {extra} }} ] }}"#)
}

const HOMEPAGE_JA: &str = r#""locales": { "ja": { "homepageUrl": "https://example.com/" } }"#;

/// `items[1] (ITEM_A)`（エラー文に入る場所の表記）
fn item_place() -> String {
    format!("items[1] ({ITEM_A})")
}

/// ロケール 1 つだけのアイテムの設定ファイル
fn locale_json(locale: &str) -> String {
    item_json(&format!(
        r#""baseDir": "repo", "locales": {{ "ja": {locale} }}"#
    ))
}

/// `item_json` が通るアイテムの `ItemConfig` を取り出す
fn only_item(ctx: &Ctx, json: &str) -> ItemConfig {
    ctx.parse(json).unwrap().items.into_iter().next().unwrap()
}

// ───────── parse: 設定ファイル全体 ─────────

mod parse {
    use super::*;

    #[test]
    fn google_accountは前後の空白を除いて持ち_書かなければnone() {
        let ctx = Ctx::new("config-google-account");
        let with = ctx
            .parse(r#"{ "googleAccount": "  Taro@Example.com " }"#)
            .unwrap();
        assert_eq!(with.google_account.as_deref(), Some("Taro@Example.com"));
        assert_eq!(ctx.parse("{}").unwrap().google_account, None);
    }

    #[test]
    fn google_accountの形式が不正ならエラー() {
        let ctx = Ctx::new("config-google-account-bad");
        for bad in [
            "",
            "   ",
            "taro",
            "taro@example",
            "a b@example.com",
            "@example.com",
        ] {
            let json = format!(r#"{{ "googleAccount": "{bad}" }}"#);
            assert!(
                matches!(ctx.parse(&json), Err(edictora::Error::Config(_))),
                "「{bad}」はエラーになるはず"
            );
        }
    }

    #[test]
    fn 全部の欄を書いた設定() {
        let ctx = Ctx::new("config-relative");
        let json = r#"
        {
          // コメントと末尾カンマを許す
          "profileDir": "profile",
          "chromePath": "chrome\\chrome.exe",
          "items": [
            {
              "itemId": "ITEM_A",
              "name": "Replace Translator",
              "baseDir": "repo",
              "locales": {
                "ja": {
                  "description": { "file": "webstore/listing.txt", "sectionStart": "^■ 説明", "sectionEnd": "^■ カテゴリ" },
                  "homepageUrl": "https://example.com/",
                  "supportUrl": "",
                },
                "en": { "description": { "file": "webstore/whole.txt" } }
              }
            }
          ]
        }
        "#
        .replace("ITEM_A", ITEM_A);

        assert_eq!(
            ctx.parse(&json).unwrap(),
            EdictoraConfig {
                source_path: ctx.config_path(),
                profile_directory: ctx.dir.join("profile"),
                chrome_path: Some(PathBuf::from(r"chrome\chrome.exe")),
                google_account: None,
                items: vec![ItemConfig {
                    item_id: ITEM_A.to_string(),
                    display_name: "Replace Translator".to_string(),
                    base_directory: ctx.dir.join("repo"),
                    locales: vec![
                        LocaleConfig {
                            code: "ja".to_string(),
                            description: Some(TextSource {
                                file_path: ctx.webstore("listing.txt"),
                                section_start: Some("^■ 説明".to_string()),
                                section_end: Some("^■ カテゴリ".to_string()),
                            }),
                            // 空文字は「空欄が正本」として対象に含め、書いていない欄は対象外
                            urls: BTreeMap::from([
                                (
                                    ListingField::HomepageUrl,
                                    "https://example.com/".to_string()
                                ),
                                (ListingField::SupportUrl, String::new()),
                            ]),
                        },
                        LocaleConfig {
                            code: "en".to_string(),
                            description: Some(TextSource {
                                file_path: ctx.webstore("whole.txt"),
                                section_start: None,
                                section_end: None,
                            }),
                            urls: BTreeMap::new(),
                        },
                    ],
                    category: None,
                    language: None,
                    visibility: None,
                    images: None,
                    privacy: None,
                }],
                amo_addons: vec![],
            }
        );
    }

    #[test]
    fn locale_fieldsは対象にする欄を表示順に返す() {
        let ctx = Ctx::new("config-fields");
        let item = only_item(
            &ctx,
            &locale_json(
                r#"{ "supportUrl": "", "description": { "file": "webstore/whole.txt" }, "homepageUrl": "https://example.com/" }"#,
            ),
        );
        assert_eq!(
            item.locales[0].fields(),
            vec![
                ListingField::Description,
                ListingField::HomepageUrl,
                ListingField::SupportUrl
            ]
        );
    }

    #[test]
    fn itemsを書かない設定はアイテムが空() {
        let ctx = Ctx::new("config-no-items");
        assert_eq!(ctx.parse("{}").unwrap().items, vec![]);
    }

    #[test]
    fn itemsがnullでもアイテムが空() {
        let ctx = Ctx::new("config-null-items");
        assert_eq!(ctx.parse(r#"{ "items": null }"#).unwrap().items, vec![]);
    }

    #[test]
    fn json全体がnullなら空の設定として誤り() {
        let ctx = Ctx::new("config-null-file");
        assert_eq!(
            config_err(ctx.parse("null")),
            format!("設定ファイルが空です: {}", ctx.config_path().display())
        );
    }

    #[test]
    fn jsonの形式が壊れていれば誤り() {
        let ctx = Ctx::new("config-broken-json");
        assert_eq!(
            config_err(ctx.parse(r#"{ "items": "#)),
            format!(
                "設定ファイルの形式が正しくありません: {}（EOF while parsing a value at line 1 column 11）",
                ctx.config_path().display()
            )
        );
    }

    #[test]
    fn 最上位の未知のキーは綴り間違いとして誤り() {
        let ctx = Ctx::new("config-unknown-top-key");
        assert_eq!(
            config_err(ctx.parse(r#"{ "item": [] }"#)),
            format!(
                "設定ファイルの形式が正しくありません: {}（unknown field `item`, expected one of `profileDir`, `chromePath`, `googleAccount`, `items`, `amoAddons`, `mcpRegistration` at line 1 column 8）",
                ctx.config_path().display()
            )
        );
    }

    #[test]
    fn キーの大文字小文字は区別する() {
        let ctx = Ctx::new("config-key-case");
        assert!(matches!(
            ctx.parse(r#"{ "Items": [] }"#),
            Err(Error::Config(_))
        ));
    }
}

mod profile_とchrome {
    use super::*;

    #[test]
    fn profile_dir省略時は既定のプロファイル() {
        let ctx = Ctx::new("config-default-profile");
        let config = ctx.parse(&item_json(HOMEPAGE_JA)).unwrap();
        // 既定は注入した保存先（テストでは作業フォルダーの下）の chrome-profile
        assert_eq!(
            config.profile_directory,
            ctx.paths.default_profile_directory()
        );
    }

    #[test]
    fn profile_dirの相対パスは設定ファイルの場所が基準() {
        let ctx = Ctx::new("config-profile-relative");
        let config = ctx.parse(r#"{ "profileDir": "../sub/profile" }"#).unwrap();
        assert_eq!(
            config.profile_directory,
            ctx.dir.parent().unwrap().join("sub").join("profile")
        );
    }

    #[test]
    fn profile指定は設定ファイルより優先する() {
        let ctx = Ctx::new("config-profile-override");
        let other = ctx.dir.join("other-profile");
        let config = ctx
            .parse_with_overrides(r#"{ "profileDir": "profile" }"#, other.to_str(), None)
            .unwrap();
        assert_eq!(config.profile_directory, other);
    }

    #[test]
    fn profile指定の相対パスはカレントディレクトリが基準() {
        let ctx = Ctx::new("config-profile-override-relative");
        let config = ctx
            .parse_with_overrides("{}", Some("override-profile"), None)
            .unwrap();
        assert_eq!(
            config.profile_directory,
            std::env::current_dir().unwrap().join("override-profile")
        );
    }

    #[test]
    fn 空白だけのprofile指定は無いものとして扱う() {
        let ctx = Ctx::new("config-profile-blank-override");
        let config = ctx
            .parse_with_overrides(r#"{ "profileDir": "profile" }"#, Some("  "), None)
            .unwrap();
        assert_eq!(config.profile_directory, ctx.dir.join("profile"));
    }

    #[test]
    fn chrome_pathは書かなければ自動検出_none() {
        let ctx = Ctx::new("config-chrome-none");
        assert_eq!(ctx.parse("{}").unwrap().chrome_path, None);
    }

    #[test]
    fn chrome指定は設定ファイルより優先する() {
        let ctx = Ctx::new("config-chrome-override");
        let config = ctx
            .parse_with_overrides(
                r#"{ "chromePath": "from-config.exe" }"#,
                None,
                Some("from-cli.exe"),
            )
            .unwrap();
        assert_eq!(config.chrome_path, Some(PathBuf::from("from-cli.exe")));
    }

    #[test]
    fn 空白だけのchrome_pathは自動検出() {
        let ctx = Ctx::new("config-chrome-blank");
        assert_eq!(
            ctx.parse(r#"{ "chromePath": "   " }"#).unwrap().chrome_path,
            None
        );
    }
}

mod mcp_registration {
    use super::*;

    #[test]
    fn 受け付ける3値() {
        let ctx = Ctx::new("cfg_mcp_registration");
        for value in ["auto", "direct", "off"] {
            let json = format!(r#"{{ "mcpRegistration": "{value}", "items": [] }}"#);
            assert!(ctx.parse(&json).is_ok(), "{value}");
        }
    }

    #[test]
    fn 省略とnullも許す() {
        let ctx = Ctx::new("cfg_mcp_registration_null");
        assert!(ctx.parse(r#"{ "mcpRegistration": null }"#).is_ok());
        assert!(ctx.parse(r#"{ "items": [] }"#).is_ok());
    }

    #[test]
    fn 受け付ける値以外は読み込みエラー() {
        let ctx = Ctx::new("cfg_mcp_registration_other");
        assert!(matches!(
            ctx.parse(r#"{ "mcpRegistration": "always" }"#),
            Err(Error::Config(_))
        ));
    }

    #[test]
    fn 型違いは読み込みエラー() {
        let ctx = Ctx::new("cfg_mcp_registration_type");
        assert!(matches!(
            ctx.parse(r#"{ "mcpRegistration": true }"#),
            Err(Error::Config(_))
        ));
    }
}

// ───────── parse: アイテム ─────────

mod parse_item {
    use super::*;

    #[test]
    fn アイテムidを書かない() {
        let ctx = Ctx::new("config-no-id");
        assert_eq!(
            config_err(ctx.parse(&format!(r#"{{ "items": [ {{ {HOMEPAGE_JA} }} ] }}"#))),
            "items[1]: itemId は 32 文字の CWS アイテム ID（a〜p）で指定してください: (未指定)"
        );
    }

    #[test]
    fn アイテムidの形式が違う() {
        let ctx = Ctx::new("config-bad-id");
        let json = r#"{ "items": [ { "itemId": "short", "locales": { "ja": { "homepageUrl": "https://example.com/" } } } ] }"#;
        assert_eq!(
            config_err(ctx.parse(json)),
            "items[1]: itemId は 32 文字の CWS アイテム ID（a〜p）で指定してください: short"
        );
    }

    #[test]
    fn アイテムidは前後の空白を除き小文字に揃える() {
        let ctx = Ctx::new("config-id-normalize");
        let json = format!(
            r#"{{ "items": [ {{ "itemId": "  {}  ", {HOMEPAGE_JA} }} ] }}"#,
            ITEM_A.to_uppercase()
        );
        assert_eq!(only_item(&ctx, &json).item_id, ITEM_A);
    }

    #[test]
    fn 大文字小文字だけが違うアイテムidは重複() {
        let ctx = Ctx::new("config-dup-id");
        let upper = ITEM_A.to_uppercase();
        let json = format!(
            r#"{{ "items": [
              {{ "itemId": "{ITEM_A}", {HOMEPAGE_JA} }},
              {{ "itemId": "{upper}", {HOMEPAGE_JA} }}
            ] }}"#
        );
        assert_eq!(
            config_err(ctx.parse(&json)),
            format!("items[2]: アイテム ID が重複しています: {ITEM_A}")
        );
    }

    #[test]
    fn 後ろのアイテムの誤りは2番目として報告する() {
        let ctx = Ctx::new("config-second-item-error");
        let json = format!(
            r#"{{ "items": [
              {{ "itemId": "{ITEM_A}", {HOMEPAGE_JA} }},
              {{ "itemId": "{ITEM_B}" }}
            ] }}"#
        );
        assert_eq!(
            config_err(ctx.parse(&json)),
            format!("items[2] ({ITEM_B}): locales を 1 つ以上指定してください")
        );
    }

    #[test]
    fn 書いた順を保って2件読む() {
        let ctx = Ctx::new("config-two-items");
        let json = format!(
            r#"{{ "items": [
              {{ "itemId": "{ITEM_B}", {HOMEPAGE_JA} }},
              {{ "itemId": "{ITEM_A}", {HOMEPAGE_JA} }}
            ] }}"#
        );
        let ids: Vec<String> = ctx
            .parse(&json)
            .unwrap()
            .items
            .into_iter()
            .map(|item| item.item_id)
            .collect();
        assert_eq!(ids, vec![ITEM_B, ITEM_A]);
    }

    #[test]
    fn base_dir省略時は設定ファイルのあるフォルダー() {
        let ctx = Ctx::new("config-basedir-default");
        assert_eq!(
            only_item(&ctx, &item_json(HOMEPAGE_JA)).base_directory,
            ctx.dir
        );
    }

    #[test]
    fn 空白だけのbase_dirは設定ファイルのあるフォルダー() {
        let ctx = Ctx::new("config-basedir-blank");
        let json = item_json(&format!(r#""baseDir": "  ", {HOMEPAGE_JA}"#));
        assert_eq!(only_item(&ctx, &json).base_directory, ctx.dir);
    }

    #[test]
    fn base_dirの相対パスは設定ファイルの場所が基準() {
        let ctx = Ctx::new("config-basedir-relative");
        let json = item_json(&format!(r#""baseDir": "repo/webstore", {HOMEPAGE_JA}"#));
        assert_eq!(
            only_item(&ctx, &json).base_directory,
            ctx.dir.join("repo").join("webstore")
        );
    }

    #[test]
    fn base_dirが存在しない() {
        let ctx = Ctx::new("config-basedir-missing");
        let json = item_json(&format!(r#""baseDir": "none", {HOMEPAGE_JA}"#));
        assert_eq!(
            config_err(ctx.parse(&json)),
            format!(
                "{}: baseDir がありません: {}",
                item_place(),
                ctx.dir.join("none").display()
            )
        );
    }

    #[test]
    fn 表示名は前後の空白を除く() {
        let ctx = Ctx::new("config-name-trim");
        let json = item_json(&format!(r#""name": "  Replace  ", {HOMEPAGE_JA}"#));
        assert_eq!(only_item(&ctx, &json).display_name, "Replace");
    }

    #[test]
    fn 表示名が空白だけならアイテムid() {
        let ctx = Ctx::new("config-name-blank");
        let json = item_json(&format!(r#""name": "   ", {HOMEPAGE_JA}"#));
        assert_eq!(only_item(&ctx, &json).display_name, ITEM_A);
    }

    #[test]
    fn 表示名を書かなければアイテムid() {
        let ctx = Ctx::new("config-name-absent");
        assert_eq!(
            only_item(&ctx, &item_json(HOMEPAGE_JA)).display_name,
            ITEM_A
        );
    }

    #[test]
    fn 何も管理しないアイテムは誤り() {
        let ctx = Ctx::new("config-nothing");
        let json = format!(r#"{{ "items": [ {{ "itemId": "{ITEM_A}", "baseDir": "repo" }} ] }}"#);
        assert_eq!(
            config_err(ctx.parse(&json)),
            format!("{}: locales を 1 つ以上指定してください", item_place())
        );
    }

    #[test]
    fn 空のlocalesだけでも誤り() {
        let ctx = Ctx::new("config-empty-locales");
        assert_eq!(
            config_err(ctx.parse(&item_json(r#""locales": {}"#))),
            format!("{}: locales を 1 つ以上指定してください", item_place())
        );
    }

    #[test]
    fn 前のロケールのファイルエラーが後ろのロケールのコードエラーより先に出る() {
        let ctx = Ctx::new("config-error-order");
        let json = item_json(
            r#""baseDir": "repo", "locales": {
              "ja": { "description": { "file": "missing.txt" } },
              "日本語": { "homepageUrl": "https://example.com/" }
            }"#,
        );
        assert_eq!(
            config_err(ctx.parse(&json)),
            format!(
                "{}.ja.description: 正本ファイルがありません: {}",
                item_place(),
                ctx.dir.join("repo").join("missing.txt").display()
            )
        );
    }
}

// ───────── parse: ロケール ─────────

mod parse_locale {
    use super::*;

    fn description_json(description: &str) -> String {
        locale_json(&format!(r#"{{ "description": {description} }}"#))
    }

    fn locale_place() -> String {
        format!("{}.ja", item_place())
    }

    #[test]
    fn 説明の正本ファイルは_base_dirからの絶対パスにする() {
        let ctx = Ctx::new("config-description-path");
        let item = only_item(
            &ctx,
            &description_json(r#"{ "file": "webstore/../webstore/whole.txt" }"#),
        );
        assert_eq!(
            item.locales[0].description,
            Some(TextSource {
                file_path: ctx.webstore("whole.txt"),
                section_start: None,
                section_end: None,
            })
        );
    }

    #[test]
    fn 説明のfileを書かない() {
        let ctx = Ctx::new("config-description-no-file");
        assert_eq!(
            config_err(ctx.parse(&description_json("{}"))),
            format!("{}.description: file を指定してください", locale_place())
        );
    }

    #[test]
    fn 説明のfileが空白だけ() {
        let ctx = Ctx::new("config-description-blank-file");
        assert_eq!(
            config_err(ctx.parse(&description_json(r#"{ "file": "  " }"#))),
            format!("{}.description: file を指定してください", locale_place())
        );
    }

    #[test]
    fn 説明の正本ファイルが無い() {
        let ctx = Ctx::new("config-missing-source");
        assert_eq!(
            config_err(ctx.parse(&description_json(r#"{ "file": "missing.txt" }"#))),
            format!(
                "{}.description: 正本ファイルがありません: {}",
                locale_place(),
                ctx.dir.join("repo").join("missing.txt").display()
            )
        );
    }

    #[test]
    fn 区間はsection_startだけの指定が誤り() {
        let ctx = Ctx::new("config-half-section-start");
        assert_eq!(
            config_err(ctx.parse(&description_json(
                r#"{ "file": "webstore/listing.txt", "sectionStart": "^■ 説明" }"#
            ))),
            format!(
                "{}.description: sectionStart と sectionEnd は両方指定してください",
                locale_place()
            )
        );
    }

    #[test]
    fn 区間はsection_endだけの指定が誤り() {
        let ctx = Ctx::new("config-half-section-end");
        assert_eq!(
            config_err(ctx.parse(&description_json(
                r#"{ "file": "webstore/listing.txt", "sectionEnd": "^■ カテゴリ" }"#
            ))),
            format!(
                "{}.description: sectionStart と sectionEnd は両方指定してください",
                locale_place()
            )
        );
    }

    /// 正規表現として壊れたパターンの、読込時のエラー文
    fn invalid_pattern_message(name: &str, pattern: &str) -> String {
        let error = Regex::new(pattern).unwrap_err();
        format!(
            "{name} の正規表現が正しくありません: {pattern}（{error}）。先読み・後読み・後方参照は使えません"
        )
    }

    #[test]
    fn section_startの正規表現が壊れている() {
        let ctx = Ctx::new("config-bad-section-start");
        assert_eq!(
            config_err(ctx.parse(&description_json(
                r#"{ "file": "webstore/listing.txt", "sectionStart": "([", "sectionEnd": "^■ カテゴリ" }"#
            ))),
            invalid_pattern_message(&format!("{}.description.sectionStart", locale_place()), "([")
        );
    }

    #[test]
    fn section_endの正規表現が壊れている() {
        let ctx = Ctx::new("config-bad-section-end");
        assert_eq!(
            config_err(ctx.parse(&description_json(
                r#"{ "file": "webstore/listing.txt", "sectionStart": "^■ 説明", "sectionEnd": "(?=x)" }"#
            ))),
            invalid_pattern_message(&format!("{}.description.sectionEnd", locale_place()), "(?=x)")
        );
    }

    #[test]
    fn 欄が1つも無いロケール() {
        let ctx = Ctx::new("config-empty-locale");
        assert_eq!(
            config_err(ctx.parse(&locale_json("{}"))),
            format!(
                "{}: description・homepageUrl・supportUrl・officialUrl のいずれかを指定してください",
                locale_place()
            )
        );
    }

    #[test]
    fn 中身がnullのロケール() {
        let ctx = Ctx::new("config-null-locale");
        assert_eq!(
            config_err(ctx.parse(&locale_json("null"))),
            format!("{}.ja: 内容が空です", item_place())
        );
    }

    #[test]
    fn urlはキーを書いた欄だけが対象() {
        let ctx = Ctx::new("config-urls");
        let item = only_item(
            &ctx,
            &locale_json(
                r#"{ "officialUrl": "https://a.example/", "homepageUrl": "https://b.example/", "supportUrl": "https://c.example/" }"#,
            ),
        );
        assert_eq!(
            item.locales[0].urls,
            BTreeMap::from([
                (ListingField::OfficialUrl, "https://a.example/".to_string()),
                (ListingField::HomepageUrl, "https://b.example/".to_string()),
                (ListingField::SupportUrl, "https://c.example/".to_string()),
            ])
        );
    }

    #[test]
    fn urlは前後の空白を除いて持つ() {
        let ctx = Ctx::new("config-url-trim");
        let item = only_item(
            &ctx,
            &locale_json(r#"{ "homepageUrl": "  https://example.com/  " }"#),
        );
        assert_eq!(
            item.locales[0].urls,
            BTreeMap::from([(
                ListingField::HomepageUrl,
                "https://example.com/".to_string()
            )])
        );
    }

    #[test]
    fn 空白だけのurlは空欄が正本() {
        let ctx = Ctx::new("config-url-blank");
        let item = only_item(&ctx, &locale_json(r#"{ "homepageUrl": "   " }"#));
        assert_eq!(
            item.locales[0].urls,
            BTreeMap::from([(ListingField::HomepageUrl, String::new())])
        );
    }

    #[test]
    fn urlがhttpでなければ誤り() {
        let ctx = Ctx::new("config-mailto");
        assert_eq!(
            config_err(ctx.parse(&locale_json(r#"{ "supportUrl": "mailto:a@example.com" }"#))),
            format!(
                "{}.supportUrl: http(s) の絶対 URL を指定してください: mailto:a@example.com",
                locale_place()
            )
        );
    }

    #[test]
    fn ロケールコードの区切りはハイフンに正規化する() {
        let ctx = Ctx::new("config-locale-normalize");
        let item = only_item(
            &ctx,
            &item_json(r#""locales": { "pt_BR": { "homepageUrl": "https://example.com/" } }"#),
        );
        assert_eq!(item.locales[0].code, "pt-BR");
    }

    #[test]
    fn ロケールのキーは前後の空白を除く() {
        let ctx = Ctx::new("config-locale-trim");
        let item = only_item(
            &ctx,
            &item_json(r#""locales": { " ja ": { "homepageUrl": "https://example.com/" } }"#),
        );
        assert_eq!(item.locales[0].code, "ja");
    }

    #[test]
    fn ロケールコードの形式が違う() {
        let ctx = Ctx::new("config-locale-invalid");
        assert_eq!(
            config_err(ctx.parse(&item_json(
                r#""locales": { "j": { "homepageUrl": "https://example.com/" } }"#
            ))),
            format!("{}: ロケールコードが正しくありません: j", item_place())
        );
    }

    #[test]
    fn 区切りだけが違うロケールコードは重複() {
        let ctx = Ctx::new("config-locale-duplicate");
        assert_eq!(
            config_err(ctx.parse(&item_json(
                r#""locales": { "pt_BR": { "homepageUrl": "https://a.example/" }, "pt-BR": { "homepageUrl": "https://b.example/" } }"#
            ))),
            format!("{}: ロケールコードが重複しています: pt-BR", item_place())
        );
    }

    #[test]
    fn 大文字小文字だけが違うロケールコードも重複() {
        let ctx = Ctx::new("config-locale-duplicate-case");
        assert_eq!(
            config_err(ctx.parse(&item_json(
                r#""locales": { "pt-BR": { "homepageUrl": "https://a.example/" }, "PT-br": { "homepageUrl": "https://b.example/" } }"#
            ))),
            format!("{}: ロケールコードが重複しています: PT-br", item_place())
        );
    }

    #[test]
    fn ロケールの未知のキーは綴り間違いとして誤り() {
        let ctx = Ctx::new("config-unknown-key");
        let m = config_err(ctx.parse(&locale_json(r#"{ "homepageURL": "https://example.com/" }"#)));
        assert_eq!(
            m,
            format!(
                "設定ファイルの形式が正しくありません: {}（unknown field `homepageURL`, expected one of `description`, `homepageUrl`, `supportUrl`, `officialUrl` at line 1 column 114）",
                ctx.config_path().display()
            )
        );
    }
}

// ───────── is_valid_language ─────────

mod is_valid_language {
    use edictora::listing::language::is_valid_language;

    macro_rules! cases {
        ($expected:literal; $($name:ident: $value:expr,)*) => {$(
            #[test]
            fn $name() {
                assert_eq!(is_valid_language($value), $expected);
            }
        )*};
    }

    cases! { true;
        言語だけの2文字: "ja",
        言語だけの3文字: "fil",
        地域つき: "en_US",
        数字の地域: "es_419",
    }

    cases! { false;
        空文字: "",
        ハイフン区切り: "en-US",
        大文字の言語: "JA",
        小文字の地域: "en_us",
        末尾の空白: "ja ",
        未選択の選択肢: "Select a language",
    }
}

// ───────── is_valid_locale_code ─────────

mod is_valid_locale_code {
    use edictora::config::is_valid_locale_code;

    macro_rules! valid {
        ($($name:ident: $code:expr,)*) => {$(
            #[test]
            fn $name() {
                assert!(is_valid_locale_code($code));
            }
        )*};
    }
    macro_rules! invalid {
        ($($name:ident: $code:expr,)*) => {$(
            #[test]
            fn $name() {
                assert!(!is_valid_locale_code($code));
            }
        )*};
    }

    valid! {
        言語だけの2文字: "ja",
        言語だけの3文字: "fil",
        地域つき: "pt-BR",
        数字の地域: "es-419",
        文字種つき: "zh-Hant-TW",
        副タグが8文字: "en-abcdefg1",
    }

    invalid! {
        空文字: "",
        言語が1文字: "j",
        言語が4文字: "abcd",
        言語に数字: "e1",
        副タグが1文字: "en-a",
        副タグが9文字: "en-abcdefghi",
        末尾がハイフン: "en-",
        アンダースコア区切り: "pt_BR",
        ascii外の文字: "日本語",
        前後に空白: " ja",
    }
}

// ───────── load ─────────

mod load {
    use super::*;

    fn path_str(path: &Path) -> &str {
        path.to_str().unwrap()
    }

    #[test]
    fn 設定ファイルが無ければrequire_fileで誤り() {
        let ctx = Ctx::new("config-load-missing");
        let missing = ctx.dir.join("none.json");
        assert_eq!(
            config_err(config::load(
                Some(path_str(&missing)),
                None,
                None,
                true,
                &ctx.paths
            )),
            format!(
                "設定ファイルがありません: {}（README の設定例を参考に作成してください）",
                missing.display()
            )
        );
    }

    #[test]
    fn 設定ファイルが無くてもrequire_fileでなければ空の設定() {
        let ctx = Ctx::new("config-load-missing-ok");
        let missing = ctx.dir.join("none.json");
        assert_eq!(
            config::load(Some(path_str(&missing)), None, None, false, &ctx.paths).unwrap(),
            EdictoraConfig {
                source_path: missing,
                profile_directory: ctx.paths.default_profile_directory(),
                chrome_path: None,
                google_account: None,
                items: vec![],
                amo_addons: vec![],
            }
        );
    }

    #[test]
    fn 設定ファイルが無いときも_profileとchromeの指定は反映する() {
        let ctx = Ctx::new("config-load-missing-overrides");
        let missing = ctx.dir.join("none.json");
        let profile = ctx.dir.join("cli-profile");
        let config = config::load(
            Some(path_str(&missing)),
            Some(path_str(&profile)),
            Some("cli-chrome.exe"),
            false,
            &ctx.paths,
        )
        .unwrap();
        assert_eq!(
            (config.profile_directory, config.chrome_path),
            (profile, Some(PathBuf::from("cli-chrome.exe")))
        );
    }

    #[test]
    fn 設定ファイルがあれば読んで検証する() {
        let ctx = Ctx::new("config-load-existing");
        let file = ctx.dir.join("explicit.json");
        std::fs::write(&file, format!("{{ \"profileDir\": \"profile\", \"items\": [ {{ \"itemId\": \"{ITEM_A}\", {HOMEPAGE_JA} }} ] }}")).unwrap();

        let config = config::load(Some(path_str(&file)), None, None, true, &ctx.paths).unwrap();
        assert_eq!(
            (
                config.source_path,
                config.profile_directory,
                config.items.len()
            ),
            (file, ctx.dir.join("profile"), 1)
        );
    }

    #[test]
    fn 設定ファイルの誤りは読込でも同じ文言() {
        let ctx = Ctx::new("config-load-broken");
        let file = ctx.dir.join("broken.json");
        std::fs::write(&file, r#"{ "items": "#).unwrap();
        assert_eq!(
            config_err(config::load(
                Some(path_str(&file)),
                None,
                None,
                true,
                &ctx.paths
            )),
            format!(
                "設定ファイルの形式が正しくありません: {}（EOF while parsing a value at line 1 column 11）",
                file.display()
            )
        );
    }

    /// 他のプロセスが排他で開いている（共有なし）ファイルは読めない。OS のエラー文は環境で変わるので、前半だけ確かめる
    #[cfg(windows)]
    #[test]
    fn 読めない設定ファイルは読めない旨と場所を示す() {
        use std::os::windows::fs::OpenOptionsExt;

        let ctx = Ctx::new("config-load-locked");
        let file = ctx.dir.join("locked.json");
        std::fs::write(&file, r#"{ "items": [] }"#).unwrap();
        let _held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&file)
            .unwrap();
        let message = config_err(config::load(
            Some(path_str(&file)),
            None,
            None,
            true,
            &ctx.paths,
        ));
        let prefix = format!("設定ファイルを読めません: {}（", file.display());
        assert!(message.starts_with(&prefix), "{message}");
        assert!(message.ends_with('）'), "{message}");
    }

    #[test]
    fn 指定が無ければ既定の場所の設定ファイルを読む() {
        let ctx = Ctx::new("config-load-default-path");
        let default = ctx.paths.default_config_path();
        std::fs::create_dir_all(default.parent().unwrap()).unwrap();
        std::fs::write(&default, r#"{ "items": [] }"#).unwrap();
        let config = config::load(None, None, None, true, &ctx.paths).unwrap();
        assert_eq!(config.source_path, default);
    }

    #[test]
    fn フォルダーを設定ファイルとして指しても無いものとして誤り() {
        let ctx = Ctx::new("config-load-directory");
        assert_eq!(
            config_err(config::load(
                Some(path_str(&ctx.dir)),
                None,
                None,
                true,
                &ctx.paths
            )),
            format!(
                "設定ファイルがありません: {}（README の設定例を参考に作成してください）",
                ctx.dir.display()
            )
        );
    }
}

// ───────── 設定から正本を組み立てる（listing::build_expected） ─────────

mod build_expected {
    use super::*;

    /// `name` は呼ぶテストごとに別にする（同じフォルダーの本文ファイルを並列のテストが書き直さないため）
    fn expected_item(name: &str) -> edictora::listing::ExpectedItem {
        let ctx = Ctx::new(name);
        let config = ctx
            .parse(&format!(
                r#"{{ "items": [ {{ "itemId": "{ITEM_B}", "baseDir": "repo", "locales": {{
              "ja": {{ "description": {{ "file": "webstore/listing.txt", "sectionStart": "^■ 説明", "sectionEnd": "^■ カテゴリ" }} }},
              "en": {{ "description": {{ "file": "webstore/whole.txt" }}, "officialUrl": "https://example.com/en" }}
            }} }} ] }}"#
            ))
            .unwrap();
        build_expected(&config.items[0]).unwrap()
    }

    fn description(expected: &edictora::listing::ExpectedItem, code: &str) -> String {
        expected
            .locales
            .iter()
            .find(|l| l.code == code)
            .unwrap()
            .values[&ListingField::Description]
            .clone()
    }

    #[test]
    fn 区間を指定した日本語の説明() {
        assert_eq!(
            description(&expected_item("config-build-ja"), "ja"),
            "本文です"
        );
    }

    #[test]
    fn 区間を指定しない英語の説明はファイル全体() {
        assert_eq!(
            description(&expected_item("config-build-en"), "en"),
            "全体の説明"
        );
    }

    #[test]
    fn ロケールで絞り込める() {
        let only_en = expected_item("config-build-filter")
            .filter_locales(&["en".to_string()])
            .unwrap();
        let codes: Vec<&str> = only_en.locales.iter().map(|l| l.code.as_str()).collect();
        assert_eq!(codes, vec!["en"]);
    }

    #[test]
    fn 設定に無いロケールでの絞り込みは誤り() {
        assert!(matches!(
            expected_item("config-build-filter-unknown").filter_locales(&["fr".to_string()]),
            Err(Error::Config(_))
        ));
    }

    #[test]
    fn 説明が上限を超えたら誤り() {
        let ctx = Ctx::new("config-too-long");
        std::fs::write(
            ctx.dir.join("long.txt"),
            "あ".repeat(DESCRIPTION_MAX_LENGTH + 1),
        )
        .unwrap();
        let item = only_item(
            &ctx,
            &item_json(r#""locales": { "ja": { "description": { "file": "long.txt" } } }"#),
        );
        assert!(matches!(build_expected(&item), Err(Error::Config(_))));
    }
}
