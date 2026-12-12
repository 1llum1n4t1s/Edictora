//! 設定の `amoAddons`（Firefox アドオン = AMO の正本）の読込と、期待値の組み立て（正本ファイルの読み込み）。
//! Chrome を開く前の検証なので、誤りは `Config` エラー（終了コード 2）になる。AMO には接続しない。

mod common;

use std::path::PathBuf;

use common::{Scratch, config_err, png_bytes, test_paths};
use edictora::amo::expected::build_expected;
use edictora::config::amo::AmoCaption;
use edictora::config::{self, EdictoraConfig};

/// 作業フォルダー（`repo/` に正本ファイルを置く）
struct Ctx {
    dir: Scratch,
}

impl Ctx {
    fn new(name: &str) -> Ctx {
        let dir = Scratch::new(name);
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join("img")).unwrap();
        std::fs::write(
            repo.join("store.md"),
            "# en\nEnglish body\n# ja\n日本語の本文\n# end\n",
        )
        .unwrap();
        std::fs::write(repo.join("PRIVACY.md"), "We collect nothing.\n").unwrap();
        std::fs::write(repo.join("img").join("1.png"), png_bytes(8, 6, 2, 8, 1)).unwrap();
        std::fs::write(repo.join("img").join("icon.png"), png_bytes(4, 4, 2, 8, 2)).unwrap();
        std::fs::write(repo.join("img").join("bad.png"), b"not a png").unwrap();
        Ctx { dir }
    }

    fn parse(&self, json: &str) -> edictora::Result<EdictoraConfig> {
        let paths = test_paths(&self.dir);
        config::parse(json, &self.dir.join("config.json"), None, None, &paths)
    }

    fn repo(&self) -> PathBuf {
        self.dir.join("repo")
    }
}

/// `amoAddons` の 1 件（`body` は addon の続きのキー）
fn addon_json(body: &str) -> String {
    format!(r#"{{ "amoAddons": [ {{ "addon": "my-addon", "baseDir": "repo", {body} }} ] }}"#)
}

const LOCALES: &str = r#""locales": {
    "en-US": {
        "name": "My Addon",
        "summary": "Does a thing.",
        "description": { "file": "store.md", "sectionStart": "^# en$", "sectionEnd": "^# ja$" },
        "homepage": "https://example.com/",
        "supportUrl": "https://example.com/support",
        "supportEmail": "support@example.com",
        "privacyPolicy": { "file": "PRIVACY.md" }
    },
    "ja": { "name": "私のアドオン" }
}"#;

#[test]
fn 全部の欄を読み込める() {
    let ctx = Ctx::new("config_amo_full");
    let json = addon_json(&format!(
        r#"{LOCALES}, "categories": ["bookmarks", "tabs"], "tags": ["notes"],
           "screenshots": [ {{ "file": "img/1.png", "caption": {{ "en-US": "Main" }} }}, {{ "file": "img/1.png", "caption": "Plain" }}, {{ "file": "img/1.png" }} ],
           "icon": "img/icon.png""#
    ));
    let config = ctx.parse(&json).unwrap();
    assert!(config.items.is_empty());
    let addon = &config.amo_addons[0];
    assert_eq!(addon.addon, "my-addon");
    // ロケールは書いた順
    let codes: Vec<_> = addon.locales.iter().map(|l| l.code.as_str()).collect();
    assert_eq!(codes, ["en-US", "ja"]);
    let en = &addon.locales[0];
    assert_eq!(en.name.as_deref(), Some("My Addon"));
    assert_eq!(en.support_email.as_deref(), Some("support@example.com"));
    assert!(
        en.description
            .as_ref()
            .unwrap()
            .file_path
            .ends_with("store.md")
    );
    assert!(en.privacy_policy.as_ref().unwrap().section_start.is_none());
    // 書いていない欄は None
    assert!(addon.locales[1].summary.is_none() && addon.locales[1].description.is_none());
    assert_eq!(addon.categories.as_deref().unwrap(), ["bookmarks", "tabs"]);
    let shots = addon.screenshots.as_ref().unwrap();
    assert_eq!(shots.len(), 3);
    assert_eq!(
        shots[0].caption,
        Some(AmoCaption::Localized(vec![("en-US".into(), "Main".into())]))
    );
    assert_eq!(shots[1].caption, Some(AmoCaption::Default("Plain".into())));
    assert!(shots[2].caption.is_none());
    assert!(addon.icon.as_ref().unwrap().ends_with("icon.png"));
}

#[test]
fn amoaddonsが無ければ空で既存の設定の挙動は変わらない() {
    let ctx = Ctx::new("config_amo_none");
    let config = ctx.parse("{}").unwrap();
    assert!(config.amo_addons.is_empty() && config.items.is_empty());
    let config = ctx.parse(r#"{ "amoAddons": [] }"#).unwrap();
    assert!(config.amo_addons.is_empty());
}

#[test]
fn itemsとamoaddonsは独立して読む() {
    let ctx = Ctx::new("config_amo_both");
    let json = r#"{ "items": [ { "itemId": "abcdefghijklmnopabcdefghijklmnop", "baseDir": "repo", "category": "productivity" } ],
             "amoAddons": [ { "addon": "x-addon", "baseDir": "repo", "tags": ["a"] } ] }"#;
    let config = ctx.parse(json).unwrap();
    assert_eq!((config.items.len(), config.amo_addons.len()), (1, 1));
}

#[test]
fn 未知のキーは誤り() {
    let ctx = Ctx::new("config_amo_unknown");
    config_err(ctx.parse(&addon_json(r#""tags": ["a"], "defaultLocale": "ja""#)));
    config_err(ctx.parse(&addon_json(
        r#""locales": { "ja": { "name": "x", "title": "y" } }"#,
    )));
    config_err(ctx.parse(r#"{ "amoAddon": [] }"#));
}

#[test]
fn addonの指定は形を検査し_重複を拒否する() {
    let ctx = Ctx::new("config_amo_addon");
    for bad in ["", "  ", "a b", "a/b", "a?b", "a%20b", "日本語"] {
        let json = format!(r#"{{ "amoAddons": [ {{ "addon": "{bad}", "tags": ["a"] }} ] }}"#);
        config_err(ctx.parse(&json));
    }
    config_err(ctx.parse(r#"{ "amoAddons": [ { "tags": ["a"] } ] }"#));
    for good in [
        "my-addon",
        "{12345678-1234-1234-1234-123456789abc}",
        "me@example.org",
        "123456",
    ] {
        let json = format!(r#"{{ "amoAddons": [ {{ "addon": "{good}", "tags": ["a"] }} ] }}"#);
        ctx.parse(&json).unwrap();
    }
    let dup = r#"{ "amoAddons": [ { "addon": "A-One", "tags": ["a"] }, { "addon": "a-one", "tags": ["b"] } ] }"#;
    config_err(ctx.parse(dup));
}

#[test]
fn 何も指定しないアドオンやロケールは誤り() {
    let ctx = Ctx::new("config_amo_nothing");
    config_err(ctx.parse(r#"{ "amoAddons": [ { "addon": "a-one" } ] }"#));
    config_err(ctx.parse(&addon_json(r#""locales": {}"#)));
    config_err(ctx.parse(&addon_json(r#""locales": { "ja": {} }"#)));
    config_err(ctx.parse(&addon_json(r#""locales": { "ja": null }"#)));
}

#[test]
fn 空文字の値は誤りでnullも送らない設定にする() {
    let ctx = Ctx::new("config_amo_blank");
    for field in ["name", "summary", "homepage", "supportUrl", "supportEmail"] {
        for blank in ["\"\"", "\"   \""] {
            let json = addon_json(&format!(
                r#""locales": {{ "en-US": {{ "{field}": {blank} }} }}"#
            ));
            let message = config_err(ctx.parse(&json));
            assert!(message.contains(field), "{field}: {message}");
        }
    }
    // 既定ロケール相当の en-US の name を空にする設定も同じ
    config_err(ctx.parse(&addon_json(
        r#""locales": { "en-US": { "name": "", "summary": "ok" } }"#,
    )));
    config_err(ctx.parse(&addon_json(r#""categories": [""]"#)));
    config_err(ctx.parse(&addon_json(r#""categories": []"#)));
    config_err(ctx.parse(&addon_json(r#""tags": ["a", " "]"#)));
    config_err(ctx.parse(&addon_json(r#""icon": """#)));
    config_err(ctx.parse(&addon_json(
        r#""screenshots": [ { "file": "img/1.png", "caption": "" } ]"#,
    )));
    config_err(ctx.parse(&addon_json(
        r#""screenshots": [ { "file": "img/1.png", "caption": { "en-US": "" } } ]"#,
    )));
    config_err(ctx.parse(&addon_json(r#""screenshots": []"#)));
}

#[test]
fn 値の形と長さを検査する() {
    let ctx = Ctx::new("config_amo_values");
    let name = |n: usize| {
        addon_json(&format!(
            r#""locales": {{ "en-US": {{ "name": "{}" }} }}"#,
            "あ".repeat(n)
        ))
    };
    ctx.parse(&name(50)).unwrap();
    config_err(ctx.parse(&name(51)));
    let summary = |n: usize| {
        addon_json(&format!(
            r#""locales": {{ "en-US": {{ "summary": "{}" }} }}"#,
            "a".repeat(n)
        ))
    };
    ctx.parse(&summary(250)).unwrap();
    config_err(ctx.parse(&summary(251)));
    for url in ["ftp://example.com/", "example.com", "/relative"] {
        config_err(ctx.parse(&addon_json(&format!(
            r#""locales": {{ "ja": {{ "homepage": "{url}" }} }}"#
        ))));
        config_err(ctx.parse(&addon_json(&format!(
            r#""locales": {{ "ja": {{ "supportUrl": "{url}" }} }}"#
        ))));
    }
    config_err(ctx.parse(&addon_json(
        r#""locales": { "ja": { "supportEmail": "not an email" } }"#,
    )));
}

#[test]
fn ロケール名は形と重複を検査する() {
    let ctx = Ctx::new("config_amo_locales");
    config_err(ctx.parse(&addon_json(r#""locales": { "日本語": { "name": "x" } }"#)));
    config_err(ctx.parse(&addon_json(
        r#""locales": { "pt-BR": { "name": "x" }, "pt_br": { "name": "y" } }"#,
    )));
    // `_` は `-` に正規化。大文字小文字は書いたまま
    let config = ctx
        .parse(&addon_json(
            r#""locales": { "pt_BR": { "name": "x" }, "zh-CN": { "name": "y" } }"#,
        ))
        .unwrap();
    let codes: Vec<_> = config.amo_addons[0]
        .locales
        .iter()
        .map(|l| l.code.clone())
        .collect();
    assert_eq!(codes, ["pt-BR", "zh-CN"]);
}

#[test]
fn 正本ファイルとbasedirの実在を検査する() {
    let ctx = Ctx::new("config_amo_files");
    config_err(ctx.parse(&addon_json(
        r#""locales": { "ja": { "description": { "file": "missing.md" } } }"#,
    )));
    config_err(ctx.parse(&addon_json(r#""locales": { "ja": { "description": {} } }"#)));
    config_err(ctx.parse(&addon_json(
        r#""locales": { "ja": { "description": { "file": "store.md", "sectionStart": "^# ja$" } } }"#,
    )));
    config_err(ctx.parse(&addon_json(
        r#""locales": { "ja": { "description": { "file": "store.md", "sectionStart": "(?=a)", "sectionEnd": "b" } } }"#,
    )));
    config_err(ctx.parse(&addon_json(r#""icon": "img/missing.png""#)));
    config_err(ctx.parse(&addon_json(r#""screenshots": [ { "caption": "x" } ]"#)));
    config_err(ctx.parse(&addon_json(
        r#""screenshots": [ { "file": "img/missing.png" } ]"#,
    )));
    config_err(ctx.parse(
        r#"{ "amoAddons": [ { "addon": "a-one", "baseDir": "nowhere", "tags": ["a"] } ] }"#,
    ));
}

#[test]
fn カテゴリとタグの重複は誤り() {
    let ctx = Ctx::new("config_amo_dups");
    config_err(ctx.parse(&addon_json(r#""categories": ["tabs", "Tabs"]"#)));
    config_err(ctx.parse(&addon_json(r#""tags": ["a", "a"]"#)));
}

#[test]
fn 期待値は正本ファイルの区間と画像のダイジェストを持つ() {
    let ctx = Ctx::new("config_amo_expected");
    let json = addon_json(&format!(
        r#"{LOCALES}, "categories": ["bookmarks"],
           "screenshots": [ {{ "file": "img/1.png" }} ], "icon": "img/icon.png""#
    ));
    let config = ctx.parse(&json).unwrap();
    let expected = build_expected(&config.amo_addons[0]).unwrap();
    let en = &expected.locales[0];
    assert_eq!(en.description.as_deref(), Some("English body"));
    assert_eq!(en.privacy_policy.as_deref(), Some("We collect nothing."));
    assert_eq!(en.name.as_deref(), Some("My Addon"));
    let shot = &expected.screenshots.as_ref().unwrap()[0].image;
    assert_eq!((shot.width, shot.height), (8, 6));
    let icon = expected.icon.as_ref().unwrap();
    assert_eq!((icon.width, icon.height), (4, 4));
    assert_ne!(shot.digest, icon.digest);
    assert_eq!(expected.categories.as_deref().unwrap(), ["bookmarks"]);
    assert!(ctx.repo().is_dir());
}

#[test]
fn 区間が空になる正本とpngでない画像は期待値の段階で誤り() {
    let ctx = Ctx::new("config_amo_expected_errors");
    // 区間が空（見出しの間に本文が無い）なら、欄を空にする設定と同じ誤り
    std::fs::write(ctx.repo().join("empty.md"), "# a\n# b\n").unwrap();
    let config = ctx
        .parse(&addon_json(
            r#""locales": { "ja": { "description": { "file": "empty.md", "sectionStart": "^# a$", "sectionEnd": "^# b$" } } }"#,
        ))
        .unwrap();
    config_err(build_expected(&config.amo_addons[0]));
    // 見出しが無ければエラー
    let config = ctx
        .parse(&addon_json(
            r#""locales": { "ja": { "description": { "file": "store.md", "sectionStart": "^# nothing$", "sectionEnd": "^# end$" } } }"#,
        ))
        .unwrap();
    assert!(build_expected(&config.amo_addons[0]).is_err());
    // PNG でない画像
    let config = ctx
        .parse(&addon_json(
            r#""screenshots": [ { "file": "img/bad.png" } ]"#,
        ))
        .unwrap();
    config_err(build_expected(&config.amo_addons[0]));
    let config = ctx.parse(&addon_json(r#""icon": "img/bad.png""#)).unwrap();
    config_err(build_expected(&config.amo_addons[0]));
}
