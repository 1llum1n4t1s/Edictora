//! 設定の `category`（カテゴリ）と `privacy.policyUrl`（プライバシー ポリシー URL）の読込・正本の組み立て・対象の絞り込み。
//! Chrome を開く前の検証なので、誤りは `Config` エラー（終了コード 2）になる。

mod common;

use std::path::PathBuf;

use common::{ITEM_A, ITEM_B, config_err, test_paths, work_dir};
use edictora::cli::args::parse;
use edictora::cli::select_targets;
use edictora::config::{self, EdictoraConfig};
use edictora::listing::category::{CATEGORIES, config_keys};
use edictora::listing::{ExpectedItem, build_expected};
use edictora::privacy::{self, PrivacyField};

struct Ctx {
    dir: PathBuf,
}

impl Ctx {
    fn new(name: &str) -> Ctx {
        let dir = work_dir(name);
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join("webstore")).unwrap();
        std::fs::write(repo.join("webstore").join("desc.txt"), "■ 説明\n本文です\n").unwrap();
        Ctx { dir }
    }

    fn parse(&self, json: &str) -> edictora::Result<EdictoraConfig> {
        config::parse(
            json,
            &self.dir.join("config.json"),
            None,
            None,
            &test_paths(&self.dir),
        )
    }
}

fn item_with(extra: &str) -> String {
    format!(
        r#"{{ "items": [ {{ "itemId": "{ITEM_A}", "name": "テスト", "baseDir": "repo", {extra} }} ] }}"#
    )
}

fn privacy_with(policy: &str) -> String {
    item_with(&format!(r#""privacy": {{ {policy} }}"#))
}

/// `items[1] (ITEM_A)`（エラー文に入る場所の表記）
fn item_place() -> String {
    format!("items[1] ({ITEM_A})")
}

const JA_DESCRIPTION: &str =
    r#""locales": { "ja": { "description": { "file": "webstore/desc.txt" } } }"#;

// ───────── category ─────────

mod category {
    use super::*;

    #[test]
    fn キーで書ける() {
        let ctx = Ctx::new("config_category_ok");
        let config = ctx
            .parse(&item_with(r#""category": "developer_tools""#))
            .unwrap();
        assert_eq!(config.items[0].category.as_deref(), Some("developer_tools"));
    }

    #[test]
    fn カテゴリだけのアイテムはロケールが空() {
        let ctx = Ctx::new("config_category_only");
        let config = ctx
            .parse(&item_with(r#""category": "developer_tools""#))
            .unwrap();
        assert_eq!(config.items[0].locales, vec![]);
    }

    #[test]
    fn カテゴリだけのアイテムはテキストの正本に載る() {
        let ctx = Ctx::new("config_category_expected");
        let config = ctx
            .parse(&item_with(r#""category": "developer_tools""#))
            .unwrap();
        let expected = build_expected(&config.items[0]).unwrap();
        assert_eq!(
            (expected.category.as_deref(), expected.has_text()),
            (Some("developer_tools"), true)
        );
    }

    #[test]
    fn 空のlocalesとカテゴリの組も許す() {
        let ctx = Ctx::new("config_category_empty_locales");
        let config = ctx
            .parse(&item_with(r#""category": "tools", "locales": {}"#))
            .unwrap();
        assert_eq!(config.items[0].category.as_deref(), Some("tools"));
    }

    #[test]
    fn 前後の空白は除いて持つ() {
        let ctx = Ctx::new("config_category_trim");
        let config = ctx
            .parse(&item_with(r#""category": "  productivity ""#))
            .unwrap();
        assert_eq!(config.items[0].category.as_deref(), Some("productivity"));
    }

    #[test]
    fn 書いていなければ対象外() {
        let ctx = Ctx::new("config_category_absent");
        let config = ctx.parse(&item_with(JA_DESCRIPTION)).unwrap();
        assert_eq!(config.items[0].category, None);
    }

    #[test]
    fn 書いていなければ正本にも載らない() {
        let ctx = Ctx::new("config_category_absent_expected");
        let config = ctx.parse(&item_with(JA_DESCRIPTION)).unwrap();
        assert_eq!(build_expected(&config.items[0]).unwrap().category, None);
    }

    #[test]
    fn 全21キーを受け付ける() {
        let ctx = Ctx::new("config_category_all");
        let read: Vec<Option<String>> = CATEGORIES
            .iter()
            .map(|(key, _)| {
                ctx.parse(&item_with(&format!(r#""category": "{key}""#)))
                    .unwrap()
                    .items[0]
                    .category
                    .clone()
            })
            .collect();
        let expected: Vec<Option<String>> = CATEGORIES
            .iter()
            .map(|(k, _)| Some(k.to_string()))
            .collect();
        assert_eq!(read, expected);
    }

    /// 未知のカテゴリのエラー文（有効なキーの案内つき）
    fn unknown_message(value: &str) -> String {
        format!(
            "{}.category: 未知のカテゴリ「{value}」です。次のいずれかを指定してください: {}",
            item_place(),
            config_keys()
        )
    }

    macro_rules! unknown_category {
        ($($name:ident: $bad:expr,)*) => {$(
            #[test]
            fn $name() {
                let ctx = Ctx::new(concat!("config_category_unknown_", stringify!($name)));
                assert_eq!(
                    config_err(ctx.parse(&item_with(&format!(r#""category": "{}""#, $bad)))),
                    unknown_message($bad)
                );
            }
        )*};
    }

    unknown_category! {
        未知のキーは綴り間違いとして止める: "productivty",
        先頭だけ大文字: "Productivity",
        data_valueの表記: "CATEGORY_PRODUCTIVITY",
        未選択のプレースホルダー: "Select a category",
        空文字: "",
    }

    #[test]
    fn 未知のカテゴリは他の欄が正しくても止める() {
        let ctx = Ctx::new("config_category_unknown_with_locales");
        assert_eq!(
            config_err(ctx.parse(&item_with(&format!(
                r#""category": "nope", {JA_DESCRIPTION}"#
            )))),
            unknown_message("nope")
        );
    }
}

// ───────── 対象の絞り込み ─────────

fn targets(ctx: &Ctx, json: &str, args: &[&str]) -> edictora::Result<Vec<ExpectedItem>> {
    let config = ctx.parse(json).unwrap();
    select_targets(&config, &parse(args).unwrap())
}

/// ITEM_A: カテゴリとテキスト（ja）、ITEM_B: カテゴリだけ
fn two_items() -> String {
    format!(
        r#"{{ "items": [
          {{ "itemId": "{ITEM_A}", "name": "A", "baseDir": "repo", "category": "tools",
             "locales": {{ "ja": {{ "description": {{ "file": "webstore/desc.txt" }} }} }} }},
          {{ "itemId": "{ITEM_B}", "name": "B", "baseDir": "repo", "category": "games" }}
        ] }}"#
    )
}

mod 対象の絞り込み {
    use super::*;

    #[test]
    fn only_textはカテゴリだけのアイテムも対象にする() {
        let ctx = Ctx::new("config_category_targets_only_text");
        let items = targets(&ctx, &two_items(), &["push", "--only", "text"]).unwrap();
        assert_eq!(items.len(), 2);
    }

    #[test]
    fn only_imagesにはカテゴリを含めない() {
        let ctx = Ctx::new("config_category_targets_only_images");
        let msg = config_err(targets(&ctx, &two_items(), &["diff", "--only", "images"]));
        assert_eq!(
            msg,
            "指定したオプションで処理する対象を持つアイテムが設定ファイルにありません"
        );
    }

    #[test]
    fn only_privacyにはカテゴリを含めない() {
        let ctx = Ctx::new("config_category_targets_only_privacy");
        let msg = config_err(targets(&ctx, &two_items(), &["diff", "--only", "privacy"]));
        assert_eq!(
            msg,
            "指定したオプションで処理する対象を持つアイテムが設定ファイルにありません"
        );
    }

    #[test]
    fn locale指定ではロケールを持たないカテゴリだけのアイテムは残らない() {
        let ctx = Ctx::new("config_category_targets_locale");
        // ja を持つのは A だけ。B（カテゴリだけ）は ja を持たないので、全アイテム対象の指定では A だけが残る
        let items = targets(&ctx, &two_items(), &["diff", "--locale", "ja"]).unwrap();
        assert_eq!(
            items
                .iter()
                .map(|i| (i.item_id.as_str(), i.category.as_deref()))
                .collect::<Vec<_>>(),
            vec![(ITEM_A, Some("tools"))]
        );
    }
}

// ───────── privacy.policyUrl ─────────

mod policy_url {
    use super::*;

    fn privacy_place() -> String {
        format!("{}.privacy", item_place())
    }

    #[test]
    fn 前後の空白を除いて設定に持つ() {
        let ctx = Ctx::new("config_policy_ok");
        let config = ctx
            .parse(&privacy_with(
                r#""policyUrl": " https://example.com/privacy ""#,
            ))
            .unwrap();
        let privacy = config.items[0].privacy.as_ref().unwrap();
        assert_eq!(
            privacy.policy_url.as_deref(),
            Some("https://example.com/privacy")
        );
    }

    #[test]
    fn 正本に載せる() {
        let ctx = Ctx::new("config_policy_expected");
        let config = ctx
            .parse(&privacy_with(
                r#""policyUrl": "https://example.com/privacy""#,
            ))
            .unwrap();
        let expected = privacy::build_expected(&config.items[0]).unwrap().unwrap();
        assert_eq!(
            (expected.policy_url.as_deref(), expected.fields()),
            (
                Some("https://example.com/privacy"),
                vec![PrivacyField::PolicyUrl]
            )
        );
    }

    #[test]
    fn 空文字は空欄が正本() {
        let ctx = Ctx::new("config_policy_empty");
        let config = ctx.parse(&privacy_with(r#""policyUrl": """#)).unwrap();
        let expected = privacy::build_expected(&config.items[0]).unwrap().unwrap();
        assert_eq!(
            expected.value_of(&PrivacyField::PolicyUrl).as_deref(),
            Some("")
        );
    }

    #[test]
    fn キーが無ければ対象外でprivacyは何かしら要る() {
        let ctx = Ctx::new("config_policy_absent");
        assert_eq!(
            config_err(ctx.parse(&privacy_with(""))),
            format!(
                "{}: singlePurpose・permissions・remoteCode・dataUsage・policyUrl のどれか 1 つ以上を書いてください",
                privacy_place()
            )
        );
    }

    macro_rules! invalid_url {
        ($($name:ident: $bad:expr,)*) => {$(
            #[test]
            fn $name() {
                let ctx = Ctx::new(concat!("config_policy_invalid_", stringify!($name)));
                assert_eq!(
                    config_err(ctx.parse(&privacy_with(&format!(r#""policyUrl": "{}""#, $bad)))),
                    format!(
                        "{}.policyUrl: http(s) の絶対 URL を指定してください: {}",
                        privacy_place(),
                        $bad
                    )
                );
            }
        )*};
    }

    invalid_url! {
        スキームが無い: "example.com/privacy",
        ftpは許さない: "ftp://example.com/p",
        相対パス: "/privacy",
        javascriptは許さない: "javascript:alert(1)",
    }

    #[test]
    fn httpも許す() {
        let ctx = Ctx::new("config_policy_http");
        let config = ctx
            .parse(&privacy_with(
                r#""policyUrl": "http://example.com/privacy""#,
            ))
            .unwrap();
        assert_eq!(
            config.items[0]
                .privacy
                .as_ref()
                .unwrap()
                .policy_url
                .as_deref(),
            Some("http://example.com/privacy")
        );
    }

    fn url_of_length(length: usize) -> String {
        let base = "https://example.com/";
        format!("{base}{}", "a".repeat(length - base.len()))
    }

    #[test]
    fn 上限の2048文字ちょうどは通る() {
        let ctx = Ctx::new("config_policy_length_ok");
        let url = url_of_length(2048);
        let config = ctx
            .parse(&privacy_with(&format!(r#""policyUrl": "{url}""#)))
            .unwrap();
        assert_eq!(
            config.items[0]
                .privacy
                .as_ref()
                .unwrap()
                .policy_url
                .as_deref(),
            Some(url.as_str())
        );
    }

    #[test]
    fn 上限を1文字超える2049文字は誤り() {
        let ctx = Ctx::new("config_policy_length_over");
        let url = url_of_length(2049);
        assert_eq!(
            config_err(ctx.parse(&privacy_with(&format!(r#""policyUrl": "{url}""#)))),
            format!(
                "{}.policyUrl: URL が 2,049 文字で、ダッシュボードの上限 2,048 文字を超えています",
                privacy_place()
            )
        );
    }

    #[test]
    fn policyurlだけのアイテムはonly_privacyの対象になる() {
        let ctx = Ctx::new("config_policy_targets");
        let json = item_with(r#""privacy": { "policyUrl": "https://example.com/privacy" }"#);
        let items = targets(&ctx, &json, &["diff", "--only", "privacy"]).unwrap();
        assert_eq!(
            items.iter().map(|i| i.has_privacy()).collect::<Vec<_>>(),
            vec![true]
        );
    }

    #[test]
    fn policyurlだけのアイテムはonly_textの対象にならない() {
        let ctx = Ctx::new("config_policy_targets_text");
        let json = item_with(r#""privacy": { "policyUrl": "https://example.com/privacy" }"#);
        let msg = config_err(targets(&ctx, &json, &["diff", "--only", "text"]));
        assert_eq!(
            msg,
            "指定したオプションで処理する対象を持つアイテムが設定ファイルにありません"
        );
    }
}
