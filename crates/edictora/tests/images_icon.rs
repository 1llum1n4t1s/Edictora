//! ストア アイコン（`images.icon`、128x128）の対応: アルファ込みの画素ダイジェスト・正本の検証・設定の読込と対象の絞り込み。
//!
//! アイコンは全言語共通の 1 枚で、他の画像と違って透過（RGBA）の PNG を許す。
//! そのため画素のダイジェストは RGB だけでなくアルファ込みで求める（`png::pixel_digest_rgba`）。
//! Chrome は開かない（ダッシュボード側の選び方は element_selectors.rs、書き込みの手順は image_service.rs）。
//! 他のスロットと共通の検証（寸法・枚数・重複・ファイルの読み込み）は images_validation.rs。

mod common;
mod images_support;

use std::path::{Path, PathBuf};

use common::{ITEM_A, Scratch, config_err, test_paths};
use edictora::cli::args::parse;
use edictora::cli::select_targets;
use edictora::config::{self, EdictoraConfig};
use edictora::images::png::pixel_digest_rgba;
use edictora::images::{ImageSlot, build_expected_slot, validate_png_bytes};
use images_support::{
    flat_png, header_only, png_from_raw, png_with_idat, rgba_png, write_flat_png,
};

fn fixture(name: &str) -> Vec<u8> {
    let path: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "tests",
        "fixtures",
        "images",
        name,
    ]
    .iter()
    .collect();
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// 角丸のアイコンを真似た画素: 四隅が完全に透明、縁が半透明、中は不透明
fn icon_pixels(size: u32) -> Vec<u8> {
    let mut px = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let corner = (x < 3 || x >= size - 3) && (y < 3 || y >= size - 3);
            let edge = x == 0 || y == 0 || x == size - 1 || y == size - 1;
            let a = if corner {
                0
            } else if edge {
                253
            } else {
                255
            };
            px.extend_from_slice(&[(x * 2) as u8, (y * 2) as u8, 90, a]);
        }
    }
    px
}

// ───────── アルファ込みの画素ダイジェスト ─────────

/// 8x8 のアイコン風の画素のダイジェスト（`edit` で画素を変えたもの）
fn digest_of_edited(edit: impl FnOnce(&mut [u8], &dyn Fn(usize, usize) -> usize)) -> String {
    let mut px = icon_pixels(8);
    edit(&mut px, &|x, y| (y * 8 + x) * 4);
    pixel_digest_rgba(&rgba_png(8, 8, &px)).unwrap()
}

fn digest_of_original() -> String {
    digest_of_edited(|_, _| {})
}

#[test]
fn rgbaのダイジェストは幅と高さと画素のsha256() {
    // 2x1: 不透明な 1 画素と、完全に透明な 1 画素（RGBA が 0 にそろう）。Python で `sha256(幅 BE4 + 高さ BE4 + RGBA)` を計算した値
    let png = rgba_png(2, 1, &[10, 20, 30, 255, 200, 100, 50, 0]);
    assert_eq!(
        pixel_digest_rgba(&png).as_deref(),
        Ok("A1C239948F3F56F08AFC3967B63B1CAB1EB2612E367F7CF69C59D4FA40D7FDCA")
    );
}

#[test]
fn rgbはアルファ255として数える() {
    let png = png_from_raw(2, 1, 2, &[0, 10, 20, 30, 40, 50, 60]);
    assert_eq!(
        pixel_digest_rgba(&png).as_deref(),
        Ok("810F1471AAA0B7A2E904AC1A916E091F74DC007C52D3EFEACB3D76BAE5177E6D")
    );
}

#[test]
fn 完全に透明な画素の色は再エンコードで変わりうるので比べない() {
    let hidden =
        digest_of_edited(|px, at| px[at(0, 0)..at(0, 0) + 3].copy_from_slice(&[200, 100, 50]));
    assert_eq!(hidden, digest_of_original());
}

#[test]
fn 半透明の画素のアルファが違う() {
    let changed = digest_of_edited(|px, at| px[at(4, 0) + 3] = 252);
    assert_ne!(changed, digest_of_original());
}

#[test]
fn 半透明の画素の色が違う() {
    let changed = digest_of_edited(|px, at| px[at(4, 0)] ^= 1);
    assert_ne!(changed, digest_of_original());
}

#[test]
fn 不透明の画素の色が違う() {
    let changed = digest_of_edited(|px, at| px[at(4, 4) + 1] ^= 1);
    assert_ne!(changed, digest_of_original());
}

#[test]
fn 透明だった画素が見えるようになる() {
    let changed = digest_of_edited(|px, at| px[at(0, 0) + 3] = 255);
    assert_ne!(changed, digest_of_original());
}

#[test]
fn 不透明なrgbとrgbaは同じダイジェスト() {
    assert_eq!(
        pixel_digest_rgba(&fixture("rgb-avg.png")),
        pixel_digest_rgba(&fixture("rgba-opaque.png"))
    );
}

#[test]
fn 透過のあるrgbaも比較できる() {
    assert!(pixel_digest_rgba(&fixture("rgba-transparent.png")).is_ok());
}

#[test]
fn グレーは比較不能() {
    assert_eq!(
        pixel_digest_rgba(&fixture("gray.png")),
        Err("unsupported PNG color type 0".to_string())
    );
}

#[test]
fn インターレースは比較不能() {
    assert_eq!(
        pixel_digest_rgba(&fixture("rgb-interlaced.png")),
        Err(
            "unsupported PNG (bit depth 8, interlace 1); only 8-bit non-interlaced is supported"
                .to_string()
        )
    );
}

#[test]
fn pngでない入力は比較不能() {
    assert_eq!(
        pixel_digest_rgba(b"not a png"),
        Err("not a PNG file".to_string())
    );
}

// ───────── スロットのモデルと正本の検証 ─────────

fn validate_icon(bytes: &[u8]) -> edictora::Result<edictora::images::ExpectedImageFile> {
    validate_png_bytes(ImageSlot::Icon, bytes, Path::new("img.png"), "place")
}

#[test]
fn アイコンは128x128のrgbを通す() {
    let bytes = flat_png(128, 128, 2, 8, 1);
    assert_eq!(
        validate_icon(&bytes).unwrap().pixel_sha256,
        pixel_digest_rgba(&bytes).unwrap()
    );
}

#[test]
fn アイコンは128x128の透過のあるrgbaを通す() {
    let bytes = rgba_png(128, 128, &icon_pixels(128));
    assert_eq!(
        validate_icon(&bytes).unwrap().pixel_sha256,
        pixel_digest_rgba(&bytes).unwrap()
    );
}

#[test]
fn アイコンは寸法が違えば通らない() {
    assert_eq!(
        config_err(validate_icon(&header_only(440, 280, 8, 2))),
        "画像の寸法 440x280 は使えません（使える寸法: 128x128）: img.png（place）"
    );
}

#[test]
fn アイコンは1画素違っても通らない() {
    assert_eq!(
        config_err(validate_icon(&header_only(129, 128, 8, 2))),
        "画像の寸法 129x128 は使えません（使える寸法: 128x128）: img.png（place）"
    );
}

#[test]
fn アイコンは16ビットを通さない() {
    assert_eq!(
        config_err(validate_icon(&header_only(128, 128, 16, 2))),
        "アイコンの PNG は 8 ビットの RGB か RGBA（透過可）にしてください（ビット深度 16・色タイプ 2）: img.png（place）"
    );
}

#[test]
fn アイコンはグレーを通さない() {
    assert_eq!(
        config_err(validate_icon(&header_only(128, 128, 8, 0))),
        "アイコンの PNG は 8 ビットの RGB か RGBA（透過可）にしてください（ビット深度 8・色タイプ 0）: img.png（place）"
    );
}

#[test]
fn アイコンはインターレースを通さない() {
    assert_eq!(
        config_err(validate_icon(&png_with_idat(128, 128, 8, 2, 1, &[]))),
        "画像をデコードできません（8 ビット・インターレースなしの PNG だけ使えます）: img.png（place）: unsupported PNG (bit depth 8, interlace 1); only 8-bit non-interlaced is supported"
    );
}

#[test]
fn アイコンは1枚だけ通る() {
    let dir = Scratch::new("icon-count-one");
    let a = write_flat_png(&dir, "a.png", 128, 128, 1);
    let slot =
        build_expected_slot(ImageSlot::Icon, None, std::slice::from_ref(&a), "place").unwrap();
    assert_eq!(
        (
            slot.slot,
            slot.locale.clone(),
            slot.files.len(),
            slot.label()
        ),
        (ImageSlot::Icon, None, 1, "ショップ アイコン".to_string())
    );
}

#[test]
fn アイコンは2枚を通さない() {
    let dir = Scratch::new("icon-count-two");
    let paths = vec![
        write_flat_png(&dir, "a.png", 128, 128, 1),
        write_flat_png(&dir, "b.png", 128, 128, 2),
    ];
    assert_eq!(
        config_err(build_expected_slot(ImageSlot::Icon, None, &paths, "place")),
        "画像の枚数が 2 枚です（1〜1 枚まで）（place）"
    );
}

// ───────── 設定（images.icon）と対象の絞り込み ─────────

struct Ctx {
    dir: Scratch,
}

impl Ctx {
    /// repo/icons/icon-128.png（透過あり RGBA）と、小タイル・スクリーンショット
    fn new(name: &str) -> Ctx {
        let dir = Scratch::new(name);
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join("icons")).unwrap();
        std::fs::write(
            repo.join("icons").join("icon-128.png"),
            rgba_png(128, 128, &icon_pixels(128)),
        )
        .unwrap();
        std::fs::write(
            repo.join("icons").join("icon-48.png"),
            rgba_png(48, 48, &icon_pixels(48)),
        )
        .unwrap();
        std::fs::write(repo.join("listing.txt"), "■ 説明\n本文です\n■ カテゴリ\n").unwrap();
        let images = repo.join("images");
        write_flat_png(&images, "tile-small.png", 440, 280, 1);
        write_flat_png(&images.join("en"), "screenshot-01.png", 640, 400, 2);
        write_flat_png(&images.join("ja"), "screenshot-01.png", 640, 400, 3);
        Ctx { dir }
    }

    fn parse(&self, images: &str) -> edictora::Result<EdictoraConfig> {
        let json = format!(
            r#"{{ "items": [ {{ "itemId": "{ITEM_A}", "name": "テスト", "baseDir": "repo",
                  "locales": {{ "ja": {{ "description": {{ "file": "listing.txt" }} }} }},
                  "images": {images} }} ] }}"#
        );
        config::parse(
            &json,
            &self.dir.join("config.json"),
            None,
            None,
            &test_paths(&self.dir),
        )
    }
}

const WITH_ICON: &str = r#"{
    "icon": "icons/icon-128.png",
    "smallTile": "images/tile-small.png",
    "globalScreenshots": { "dir": "images/en" },
    "localizedScreenshots": { "ja": { "dir": "images/ja" } }
}"#;

fn slots_of(ctx: &Ctx, args: &[&str]) -> Vec<(ImageSlot, Option<String>)> {
    let config = ctx.parse(WITH_ICON).unwrap();
    let items = select_targets(&config, &parse(args).unwrap()).unwrap();
    items[0]
        .images
        .as_ref()
        .map(|i| i.slots.iter().map(|s| (s.slot, s.locale.clone())).collect())
        .unwrap_or_default()
}

#[test]
fn iconのパスは絶対パスになる() {
    let ctx = Ctx::new("icon-config-path");
    let config = ctx.parse(WITH_ICON).unwrap();
    let icon = config.items[0]
        .images
        .as_ref()
        .unwrap()
        .icon
        .clone()
        .unwrap();
    assert_eq!(
        icon,
        ctx.dir.join("repo").join("icons").join("icon-128.png")
    );
}

#[test]
fn iconだけでもimagesとして成立する() {
    let ctx = Ctx::new("icon-config-only");
    let config = ctx.parse(r#"{ "icon": "icons/icon-128.png" }"#).unwrap();
    let images = config.items[0].images.as_ref().unwrap();
    assert_eq!(
        (images.icon.is_some(), images.small_tile.is_some()),
        (true, false)
    );
}

#[test]
fn iconを書いていなければ対象外() {
    // アイコンを勝手に足さない
    let ctx = Ctx::new("icon-config-absent");
    let config = ctx
        .parse(r#"{ "smallTile": "images/tile-small.png" }"#)
        .unwrap();
    assert_eq!(config.items[0].images.as_ref().unwrap().icon, None);
}

#[test]
fn iconのファイルが無い() {
    let ctx = Ctx::new("icon-config-missing");
    assert!(config_err(ctx.parse(r#"{ "icon": "icons/none.png" }"#)).contains("none.png"));
}

#[test]
fn iconが空文字列() {
    let ctx = Ctx::new("icon-config-empty");
    assert!(config_err(ctx.parse(r#"{ "icon": "" }"#)).contains("icon"));
}

#[test]
fn iconが配列() {
    let ctx = Ctx::new("icon-config-array");
    assert!(config_err(ctx.parse(r#"{ "icon": ["icons/icon-128.png"] }"#)).contains("icon"));
}

#[test]
fn 空のimagesはiconも含めて1つ以上を求める() {
    let ctx = Ctx::new("icon-config-no-images");
    assert!(config_err(ctx.parse("{}")).contains("icon"));
}

#[test]
fn iconの寸法の検証は対象にしたときに行い_設定上の場所を示す() {
    // 置いたあとの検証（寸法）は対象にしたときに行う。エラー文に設定上の場所（images.icon）が出る
    let ctx = Ctx::new("icon-config-size");
    let config = ctx.parse(r#"{ "icon": "icons/icon-48.png" }"#).unwrap();
    let msg = config_err(select_targets(
        &config,
        &parse(&["diff", "--only", "images"]).unwrap(),
    ));
    assert!(
        msg.contains("images.icon") && msg.contains("48x48") && msg.contains("128x128"),
        "{msg}"
    );
}

#[test]
fn 既定ではアイコンが処理順の先頭() {
    // 既定（all）: アイコン → 小タイル → 全言語向け → ローカライズ版
    let ctx = Ctx::new("icon-scope-all");
    assert_eq!(
        slots_of(&ctx, &["diff", "--only", "images"]),
        vec![
            (ImageSlot::Icon, None),
            (ImageSlot::SmallTile, None),
            (ImageSlot::GlobalScreenshots, None),
            (ImageSlot::LocalizedScreenshots, Some("ja".to_string())),
        ]
    );
}

#[test]
fn image_scopeがglobalならアイコンを含む() {
    let ctx = Ctx::new("icon-scope-global");
    assert_eq!(
        slots_of(
            &ctx,
            &["diff", "--only", "images", "--image-scope", "global"]
        ),
        vec![
            (ImageSlot::Icon, None),
            (ImageSlot::SmallTile, None),
            (ImageSlot::GlobalScreenshots, None),
        ]
    );
}

#[test]
fn image_scopeがlocalizedならアイコンを含まない() {
    let ctx = Ctx::new("icon-scope-localized");
    assert_eq!(
        slots_of(
            &ctx,
            &["diff", "--only", "images", "--image-scope", "localized"]
        ),
        vec![(ImageSlot::LocalizedScreenshots, Some("ja".to_string()))]
    );
}

#[test]
fn localeはローカライズ版だけを絞りアイコンは言語に関係なく対象のまま() {
    let ctx = Ctx::new("icon-scope-locale");
    assert_eq!(
        slots_of(&ctx, &["diff", "--only", "images", "--locale", "ja"]),
        vec![
            (ImageSlot::Icon, None),
            (ImageSlot::SmallTile, None),
            (ImageSlot::GlobalScreenshots, None),
            (ImageSlot::LocalizedScreenshots, Some("ja".to_string())),
        ]
    );
}
