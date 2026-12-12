//! 設定の `images`（掲載画像の正本）の読込と、`--only` / `--image-scope` / `--locale` による対象の絞り込み。
//! Chrome を開く前の検証なので、誤りは `Config` エラー（終了コード 2）になる。
//!
//! 画像（PNG）の生成は、デバッグビルドでは 1 枚あたり数十〜数百 ms かかる。テストごとに作ると
//! このファイルの時間の大半を占めたため、読むだけのテストは「ひな形」を実行ごとに 1 回だけ作って共有し、
//! 中身を書き換えるテストだけがひな形を作業フォルダーへ写して使う。

mod common;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use common::{ITEM_A, ITEM_B, config_err, test_paths, write_png};
use edictora::cli::args::parse;
use edictora::cli::select_targets;
use edictora::config::images::ImagesConfig;
use edictora::config::{self, EdictoraConfig};
use edictora::images::ImageSlot;
use edictora::listing::ExpectedItem;

/// `items[1] (ITEM_A).images`（エラー文に入る場所の表記）
fn images_place() -> String {
    format!("items[1] ({ITEM_A}).images")
}

// ───────── ひな形（読むだけのテストが共有する） ─────────

/// ひな形の作り方（変えると、フォルダー名の鍵が自動で変わり、作り直される）。
/// repo/webstore/images/{en,ja,zh_CN}/screenshot-01..03.png（640x400）と tile / marquee、
/// 向きの違うフォルダー（empty・mixed）を置く
fn build_template(dir: &Path) {
    let repo = dir.join("repo");
    let images = repo.join("webstore").join("images");
    std::fs::create_dir_all(&images).unwrap();
    std::fs::write(
        repo.join("webstore").join("listing.txt"),
        "■ 説明\n本文です\n■ カテゴリ\n",
    )
    .unwrap();
    write_png(&images, "tile-small.png", 440, 280, 2, 8, 1);
    write_png(&images, "tile-marquee.png", 1400, 560, 2, 8, 2);
    for (i, locale) in ["en", "ja", "zh_CN"].iter().enumerate() {
        // 順序を確かめるため、ファイル名の昇順と作成順を変える（03 → 01 → 02 の順に作る）
        for (n, number) in [3u8, 1, 2].into_iter().enumerate() {
            let name = format!("screenshot-{number:02}.png");
            write_png(
                &images.join(locale),
                &name,
                640,
                400,
                2,
                8,
                (i as u8) * 10 + n as u8 + 1,
            );
        }
    }
    // dir の対象外（拾わない）
    std::fs::write(images.join("en").join("notes.txt"), "x").unwrap();
    std::fs::write(images.join("en").join("hero.png"), "x").unwrap();
    // 0 枚のフォルダー
    std::fs::create_dir_all(images.join("empty")).unwrap();
    // 大文字小文字の違う名前と、名前だけ screenshot-*.png に見えるフォルダー（読むだけなので中身は問わない）
    let mixed = images.join("mixed");
    std::fs::create_dir_all(mixed.join("screenshot-03.png")).unwrap();
    std::fs::write(mixed.join("Screenshot-02.PNG"), "x").unwrap();
    std::fs::write(mixed.join("screenshot-01.png"), "x").unwrap();
}

/// ひな形の作り方の鍵（ひな形を作るコードのソース全文の FNV-1a ハッシュ）。
/// ひな形の中身は、このファイルの `build_template` と、PNG を作る `common::write_png` で決まる
fn recipe_key() -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for source in [
        include_str!("config_images.rs"),
        include_str!("common/mod.rs"),
    ] {
        for byte in source.bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

/// 読むだけのテストが共有する固定のフォルダー `name` を用意する。作るのは、まだ無いときの 1 回だけ。
/// 別プロセス（nextest）のテストと競っても、先に完成した 1 つを全員が使う（完成したものを rename で置く）。
/// フォルダー名には、ひな形を作るコード（このファイルと `common/mod.rs` のソース）から導いた鍵を付ける。
/// 作り方を変えれば鍵が変わり、古いひな形を使い続けない（版の上げ忘れが起きない）
fn shared_fixture(name: &str, build: impl FnOnce(&Path)) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("edictora-tests")
        .join("config-images-fixtures");
    let ready = root.join(format!("{name}-{:016x}", recipe_key()));
    if !ready.is_dir() {
        let building = root.join(format!("building-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let _ = std::fs::remove_dir_all(&building);
        build(&building);
        if std::fs::rename(&building, &ready).is_err() {
            // 別のテストが先に完成させた
            let _ = std::fs::remove_dir_all(&building);
        }
    }
    assert!(
        ready.is_dir(),
        "共有フォルダーを作れません: {}",
        ready.display()
    );
    ready
}

/// ひな形（`repo` の下に画像一式）
fn template() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| shared_fixture("template", build_template))
}

/// ひな形の ja のスクリーンショットに規格外（1281x800）を 1 枚混ぜたもの
fn template_with_bad_ja_screenshot() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        shared_fixture("bad-ja", |dir| {
            copy_dir(template(), dir);
            let ja = dir.join("repo").join("webstore").join("images").join("ja");
            write_png(&ja, "screenshot-02.png", 1281, 800, 2, 8, 9);
        })
    })
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// ひな形（の `repo`）の下のパス
fn repo_path(parts: &[&str]) -> PathBuf {
    parts
        .iter()
        .fold(template().join("repo"), |path, part| path.join(part))
}

fn image_path(folder: &str, name: &str) -> PathBuf {
    repo_path(&["webstore", "images", folder, name])
}

fn screenshots(folder: &str, numbers: &[u8]) -> Vec<PathBuf> {
    numbers
        .iter()
        .map(|n| image_path(folder, &format!("screenshot-{n:02}.png")))
        .collect()
}

// ───────── 設定の組み立て ─────────

fn parse_config(dir: &Path, json: &str) -> edictora::Result<EdictoraConfig> {
    config::parse(json, &dir.join("config.json"), None, None, &test_paths(dir))
}

fn config_json(images: &str) -> String {
    format!(
        r#"{{ "items": [ {{ "itemId": "{ITEM_A}", "name": "テスト", "baseDir": "repo",
              "locales": {{ "ja": {{ "description": {{ "file": "webstore/listing.txt" }} }} }},
              "images": {images} }} ] }}"#
    )
}

/// ひな形に対して `images` を読む（読むだけ）
fn read_images(images: &str) -> edictora::Result<ImagesConfig> {
    let config = parse_config(template(), &config_json(images))?;
    Ok(config.items.into_iter().next().unwrap().images.unwrap())
}

fn images_err(images: &str) -> String {
    config_err(read_images(images))
}

const FULL: &str = r#"{
    "smallTile": "webstore/images/tile-small.png",
    "marquee": "webstore/images/tile-marquee.png",
    "globalScreenshots": { "dir": "webstore/images/en" },
    "localizedScreenshots": {
      "ja": { "dir": "webstore/images/ja" },
      "zh_CN": { "dir": "webstore/images/zh_CN" }
    }
  }"#;

// ───────── 読込: 正しい設定 ─────────

mod images_を読む {
    use super::*;

    #[test]
    fn 全部のスロットを書いた設定() {
        assert_eq!(
            read_images(FULL).unwrap(),
            ImagesConfig {
                icon: None,
                small_tile: Some(image_path("", "tile-small.png")),
                marquee: Some(image_path("", "tile-marquee.png")),
                // notes.txt・hero.png は拾わず、昇順（作成順ではない）
                global_screenshots: Some(screenshots("en", &[1, 2, 3])),
                // ロケールのキーは「-」区切りに正規化し、書いた順を保つ
                localized_screenshots: vec![
                    ("ja".to_string(), screenshots("ja", &[1, 2, 3])),
                    ("zh-CN".to_string(), screenshots("zh_CN", &[1, 2, 3])),
                ],
            }
        );
    }

    #[test]
    fn iconだけ() {
        assert_eq!(
            read_images(r#"{ "icon": "webstore/images/tile-small.png" }"#).unwrap(),
            ImagesConfig {
                icon: Some(image_path("", "tile-small.png")),
                ..ImagesConfig::default()
            }
        );
    }

    #[test]
    fn 相対パスのドットドットは畳んでbase_dir基準の絶対パスにする() {
        let images =
            read_images(r#"{ "marquee": "webstore/../webstore/images/tile-marquee.png" }"#)
                .unwrap();
        assert_eq!(images.marquee, Some(image_path("", "tile-marquee.png")));
    }

    #[test]
    fn filesは書いた順で読む() {
        assert_eq!(
            read_images(
                r#"{ "globalScreenshots": { "files": ["webstore/images/en/screenshot-03.png", "webstore/images/en/screenshot-01.png"] } }"#
            )
            .unwrap(),
            ImagesConfig {
                global_screenshots: Some(screenshots("en", &[3, 1])),
                ..ImagesConfig::default()
            }
        );
    }

    #[test]
    fn ローカライズ版もfilesで書ける() {
        assert_eq!(
            read_images(
                r#"{ "localizedScreenshots": { "zh_CN": { "files": ["webstore/images/zh_CN/screenshot-02.png"] } } }"#
            )
            .unwrap(),
            ImagesConfig {
                localized_screenshots: vec![("zh-CN".to_string(), screenshots("zh_CN", &[2]))],
                ..ImagesConfig::default()
            }
        );
    }

    #[test]
    fn dirは大文字小文字を区別せず並べ_フォルダーは拾わない() {
        assert_eq!(
            read_images(r#"{ "globalScreenshots": { "dir": "webstore/images/mixed" } }"#)
                .unwrap()
                .global_screenshots,
            Some(vec![
                image_path("mixed", "screenshot-01.png"),
                image_path("mixed", "Screenshot-02.PNG"),
            ])
        );
    }

    #[test]
    fn 同じファイルでも5枚までは通る() {
        let five = [r#""webstore/images/en/screenshot-01.png""#; 5].join(",");
        assert_eq!(
            read_images(&format!(
                r#"{{ "globalScreenshots": {{ "files": [{five}] }} }}"#
            ))
            .unwrap()
            .global_screenshots
            .map(|files| files.len()),
            Some(5)
        );
    }
}

// ───────── 読込: 誤り ─────────

mod images_の誤り {
    use super::*;

    #[test]
    fn 空のimages() {
        assert_eq!(
            images_err("{}"),
            format!(
                "images には icon・smallTile・marquee・globalScreenshots・localizedScreenshots のうち 1 つ以上を指定してください（{}）",
                images_place()
            )
        );
    }

    #[test]
    fn 未知のキーは綴り間違いとして止める() {
        assert_eq!(
            images_err(r#"{ "small": "x.png" }"#),
            format!(
                "設定ファイルの形式が正しくありません: {}（unknown field `small`, expected one of `icon`, `smallTile`, `marquee`, `globalScreenshots`, `localizedScreenshots` at line 3 column 33）",
                template().join("config.json").display()
            )
        );
    }

    #[test]
    fn 空のicon() {
        assert_eq!(
            images_err(r#"{ "icon": "  " }"#),
            format!("画像のパスが空です（{}.icon）", images_place())
        );
    }

    #[test]
    fn 存在しないファイル() {
        assert_eq!(
            images_err(r#"{ "marquee": "webstore/images/none.png" }"#),
            format!(
                "画像ファイルが存在しません: {}（{}.marquee）",
                image_path("", "none.png").display(),
                images_place()
            )
        );
    }

    #[test]
    fn 存在しないアイコンはiconの場所を示す() {
        assert_eq!(
            images_err(r#"{ "icon": "webstore/images/none.png" }"#),
            format!(
                "画像ファイルが存在しません: {}（{}.icon）",
                image_path("", "none.png").display(),
                images_place()
            )
        );
    }

    #[test]
    fn 空のsmall_tileはsmall_tileの場所を示す() {
        assert_eq!(
            images_err(r#"{ "smallTile": "" }"#),
            format!("画像のパスが空です（{}.smallTile）", images_place())
        );
    }

    #[test]
    fn 存在しないフォルダー() {
        assert_eq!(
            images_err(r#"{ "globalScreenshots": { "dir": "webstore/images/none" } }"#),
            format!(
                "画像のフォルダーが存在しません: {}（{}.globalScreenshots）",
                image_path("none", "")
                    .display()
                    .to_string()
                    .trim_end_matches('\\'),
                images_place()
            )
        );
    }

    #[test]
    fn 空のdir() {
        assert_eq!(
            images_err(r#"{ "globalScreenshots": { "dir": "" } }"#),
            format!("画像のパスが空です（{}.globalScreenshots）", images_place())
        );
    }

    #[test]
    fn dirとfilesの両方() {
        assert_eq!(
            images_err(
                r#"{ "globalScreenshots": { "dir": "webstore/images/en", "files": ["a.png"] } }"#
            ),
            format!(
                "スクリーンショットには dir か files のどちらか 1 つだけを指定してください（{}.globalScreenshots）",
                images_place()
            )
        );
    }

    #[test]
    fn dirもfilesも無い() {
        assert_eq!(
            images_err(r#"{ "globalScreenshots": {} }"#),
            format!(
                "スクリーンショットには dir か files のどちらか 1 つだけを指定してください（{}.globalScreenshots）",
                images_place()
            )
        );
    }

    #[test]
    fn filesの中に存在しないファイルがある() {
        assert_eq!(
            images_err(
                r#"{ "globalScreenshots": { "files": ["webstore/images/en/screenshot-01.png", "webstore/images/en/none.png"] } }"#
            ),
            format!(
                "画像ファイルが存在しません: {}（{}.globalScreenshots）",
                image_path("en", "none.png").display(),
                images_place()
            )
        );
    }

    #[test]
    fn 画像が0枚のフォルダー() {
        assert_eq!(
            images_err(r#"{ "globalScreenshots": { "dir": "webstore/images/empty" } }"#),
            format!(
                "スクリーンショットは 1〜5 枚で指定してください（0 枚）（{}.globalScreenshots）",
                images_place()
            )
        );
    }

    #[test]
    fn filesが空の配列() {
        assert_eq!(
            images_err(r#"{ "globalScreenshots": { "files": [] } }"#),
            format!(
                "スクリーンショットは 1〜5 枚で指定してください（0 枚）（{}.globalScreenshots）",
                images_place()
            )
        );
    }

    #[test]
    fn 画像が6枚() {
        let six = [r#""webstore/images/en/screenshot-01.png""#; 6].join(",");
        assert_eq!(
            images_err(&format!(
                r#"{{ "globalScreenshots": {{ "files": [{six}] }} }}"#
            )),
            format!(
                "スクリーンショットは 1〜5 枚で指定してください（6 枚）（{}.globalScreenshots）",
                images_place()
            )
        );
    }

    #[test]
    fn ローカライズ版のロケールコードの形式が違う() {
        assert_eq!(
            images_err(
                r#"{ "localizedScreenshots": { "日本語": { "dir": "webstore/images/ja" } } }"#
            ),
            format!(
                "{}: ロケールコードが正しくありません: 日本語",
                images_place()
            )
        );
    }

    #[test]
    fn ローカライズ版のロケールコードが区切りの違いだけで重複() {
        assert_eq!(
            images_err(
                r#"{ "localizedScreenshots": { "zh_CN": { "dir": "webstore/images/zh_CN" }, "zh-CN": { "dir": "webstore/images/zh_CN" } } }"#
            ),
            format!("{}: ロケールコードが重複しています: zh-CN", images_place())
        );
    }

    #[test]
    fn ローカライズ版の中身がnull() {
        assert_eq!(
            images_err(r#"{ "localizedScreenshots": { "ja": null } }"#),
            format!("{}.ja: 内容が空です", images_place())
        );
    }

    #[test]
    fn ローカライズ版の誤りは場所にロケールを含む() {
        assert_eq!(
            images_err(
                r#"{ "localizedScreenshots": { "ja": { "dir": "webstore/images/empty" } } }"#
            ),
            format!(
                "スクリーンショットは 1〜5 枚で指定してください（0 枚）（{}.localizedScreenshots.ja）",
                images_place()
            )
        );
    }
}

// ───────── アイテムの形（画像だけのアイテム） ─────────

#[test]
fn 画像だけのアイテムも読める() {
    let json = format!(
        r#"{{ "items": [ {{ "itemId": "{ITEM_A}", "baseDir": "repo", "images": {{ "marquee": "webstore/images/tile-marquee.png" }} }} ] }}"#
    );
    let config = parse_config(template(), &json).unwrap();
    assert_eq!(config.items[0].locales, vec![]);
}

// ───────── 対象の絞り込み（cli::select_targets） ─────────

fn targets(images: &str, args: &[&str]) -> edictora::Result<Vec<ExpectedItem>> {
    let config = parse_config(template(), &config_json(images))?;
    select_targets(&config, &parse(args).unwrap())
}

fn slots(item: &ExpectedItem) -> Vec<(ImageSlot, Option<String>)> {
    item.images
        .as_ref()
        .map(|i| i.slots.iter().map(|s| (s.slot, s.locale.clone())).collect())
        .unwrap_or_default()
}

mod 対象の絞り込み {
    use super::*;

    #[test]
    fn 既定の処理順は小タイル_マーキー_全言語向け_ローカライズ版() {
        let result = targets(FULL, &["diff"]).unwrap();
        assert_eq!(
            slots(&result[0]),
            vec![
                (ImageSlot::SmallTile, None),
                (ImageSlot::Marquee, None),
                (ImageSlot::GlobalScreenshots, None),
                (ImageSlot::LocalizedScreenshots, Some("ja".to_string())),
                (ImageSlot::LocalizedScreenshots, Some("zh-CN".to_string())),
            ]
        );
    }

    #[test]
    fn 既定はテキストも対象に含む() {
        let result = targets(FULL, &["diff"]).unwrap();
        assert_eq!(result[0].locales.len(), 1);
    }

    #[test]
    fn 全言語向けのファイルは名前の昇順で画素のダイジェストを持つ() {
        // 画素のダイジェストは Chrome を開く前に計算済み（形は 64 桁の 16 進）
        let result = targets(FULL, &["diff"]).unwrap();
        let files = &result[0].images.as_ref().unwrap().slots[2].files;
        let digest_shape: Vec<(String, bool)> = files
            .iter()
            .map(|f| {
                (
                    f.path.file_name().unwrap().to_string_lossy().to_string(),
                    f.pixel_sha256.len() == 64
                        && f.pixel_sha256
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b)),
                )
            })
            .collect();
        assert_eq!(
            digest_shape,
            vec![
                ("screenshot-01.png".to_string(), true),
                ("screenshot-02.png".to_string(), true),
                ("screenshot-03.png".to_string(), true),
            ]
        );
    }

    #[test]
    fn only_imagesはテキストを外す() {
        let result = targets(FULL, &["diff", "--only", "images"]).unwrap();
        assert_eq!(result[0].locales.len(), 0);
    }

    #[test]
    fn only_imagesは画像を全部残す() {
        let result = targets(FULL, &["diff", "--only", "images"]).unwrap();
        assert_eq!(slots(&result[0]).len(), 5);
    }

    #[test]
    fn only_textはテキストを残す() {
        let result = targets(FULL, &["diff", "--only", "text"]).unwrap();
        assert_eq!(result[0].locales.len(), 1);
    }

    #[test]
    fn only_textは画像を外す() {
        let result = targets(FULL, &["diff", "--only", "text"]).unwrap();
        assert_eq!(result[0].images, None);
    }

    #[test]
    fn image_scope_globalは全言語向けだけ() {
        let result = targets(
            FULL,
            &["diff", "--only", "images", "--image-scope", "global"],
        )
        .unwrap();
        assert_eq!(
            slots(&result[0]),
            vec![
                (ImageSlot::SmallTile, None),
                (ImageSlot::Marquee, None),
                (ImageSlot::GlobalScreenshots, None),
            ]
        );
    }

    #[test]
    fn image_scope_localizedはローカライズ版だけ() {
        let result = targets(
            FULL,
            &["diff", "--only", "images", "--image-scope", "localized"],
        )
        .unwrap();
        assert_eq!(
            slots(&result[0]),
            vec![
                (ImageSlot::LocalizedScreenshots, Some("ja".to_string())),
                (ImageSlot::LocalizedScreenshots, Some("zh-CN".to_string())),
            ]
        );
    }

    #[test]
    fn localeはローカライズ版の言語を絞り_全言語向けは絞らない() {
        // zh_CN と zh-CN は同じ
        let result = targets(
            FULL,
            &[
                "diff", "--only", "images", "--item", ITEM_A, "--locale", "zh_CN",
            ],
        )
        .unwrap();
        assert_eq!(
            slots(&result[0]),
            vec![
                (ImageSlot::SmallTile, None),
                (ImageSlot::Marquee, None),
                (ImageSlot::GlobalScreenshots, None),
                (ImageSlot::LocalizedScreenshots, Some("zh-CN".to_string())),
            ]
        );
    }

    #[test]
    fn ローカライズ版だけに当たる言語を指定するとテキストは対象外() {
        let result = targets(FULL, &["diff", "--item", ITEM_A, "--locale", "zh-CN"]).unwrap();
        assert_eq!(result[0].locales.len(), 0);
    }

    #[test]
    fn テキストにもローカライズ版にも無い言語を明示したら誤り() {
        let msg = config_err(targets(FULL, &["diff", "--item", ITEM_A, "--locale", "fr"]));
        assert!(msg.contains("fr"), "{msg}");
    }
}

mod 対象が無いアイテム {
    use super::*;

    fn two_items() -> EdictoraConfig {
        let json = format!(
            r#"{{ "items": [ {{ "itemId": "{ITEM_A}", "baseDir": "repo", "locales": {{ "ja": {{ "description": {{ "file": "webstore/listing.txt" }} }} }} }},
                         {{ "itemId": "{ITEM_B}", "baseDir": "repo", "images": {{ "marquee": "webstore/images/tile-marquee.png" }} }} ] }}"#
        );
        parse_config(template(), &json).unwrap()
    }

    #[test]
    fn 全件指定ならテキストだけのアイテムは飛ばす() {
        let all =
            select_targets(&two_items(), &parse(&["diff", "--only", "images"]).unwrap()).unwrap();
        assert_eq!(
            all.iter().map(|i| i.item_id.as_str()).collect::<Vec<_>>(),
            vec![ITEM_B]
        );
    }

    #[test]
    fn 明示したアイテムに対象が無ければ誤り() {
        let msg = config_err(select_targets(
            &two_items(),
            &parse(&["diff", "--only", "images", "--item", ITEM_A]).unwrap(),
        ));
        assert!(msg.contains(ITEM_A), "{msg}");
    }

    #[test]
    fn どのアイテムにも対象が無ければ誤り() {
        let msg = config_err(select_targets(
            &two_items(),
            &parse(&["diff", "--only", "images", "--image-scope", "localized"]).unwrap(),
        ));
        assert!(msg.contains("対象"), "{msg}");
    }
}

// ───────── 画像の中身の検証は対象にしたときだけ ─────────

mod 画像の検証エラー {
    use super::*;

    /// ja のスクリーンショットに規格外（1281x800）を混ぜたひな形の設定
    fn config_with_bad_ja_screenshot() -> EdictoraConfig {
        parse_config(template_with_bad_ja_screenshot(), &config_json(FULL)).unwrap()
    }

    #[test]
    fn 設定の読込は通る_中身までは開かない() {
        assert_eq!(config_with_bad_ja_screenshot().items.len(), 1);
    }

    #[test]
    fn 全言語向けだけを対象にするなら通る() {
        let result = select_targets(
            &config_with_bad_ja_screenshot(),
            &parse(&["diff", "--only", "images", "--image-scope", "global"]).unwrap(),
        );
        assert_eq!(result.map(|items| items.len()).ok(), Some(1));
    }

    #[test]
    fn ローカライズ版を対象にすると_chromeを開く前に止まる() {
        let config = config_with_bad_ja_screenshot();
        let msg = config_err(select_targets(
            &config,
            &parse(&["diff", "--only", "images", "--image-scope", "localized"]).unwrap(),
        ));
        assert!(msg.contains("1281x800"), "{msg}");
    }
}
