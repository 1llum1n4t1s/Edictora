//! 画像の正本の検証（`images::validate_png_bytes` / `validate_image_file` / `build_expected_slot`）と比較（`compare_slot`）。
//! Chrome を開く前に、設定の誤りを終了コード 2 になるエラーで止めるための検査を固める。
//!
//! 中身の検査（ヘッダー・寸法・色種別・デコード）はバイト列で行い、ファイルの読み込みは `validate_image_file` の数件だけで確かめる。
//! 寸法の検査は、ヘッダーだけの PNG が「寸法の誤り」でなく「デコードできない」で止まることで通過を確かめる
//! （大きな画像を実際に作らない）。ストア アイコン（透過を許す）の検査は images_icon.rs。

mod common;
mod images_support;

use std::path::{Path, PathBuf};

use common::{Scratch, config_err};
use edictora::images::png::pixel_digest;
use edictora::images::{
    CurrentImage, ExpectedImageFile, ExpectedSlot, ImageComparison, ImageSlot, build_expected_slot,
    compare_slot, describe, validate_image_file, validate_png_bytes,
};
use edictora::listing::ComparisonStatus;
use images_support::{flat_png, header_only, png_with_idat, write_flat_png};

// ───────── validate_png_bytes ─────────

fn validate(slot: ImageSlot, bytes: &[u8]) -> edictora::Result<ExpectedImageFile> {
    validate_png_bytes(slot, bytes, Path::new("img.png"), "place")
}

/// ヘッダーだけの PNG（画素データなし）が、ヘッダーの検査をすべて通ったときの失敗
const REACHED_DECODE: &str = "画像をデコードできません（8 ビット・インターレースなしの PNG だけ使えます）: img.png（place）: PNG has no IEND";

fn size_error(width: u32, height: u32, allowed: &str) -> String {
    format!("画像の寸法 {width}x{height} は使えません（使える寸法: {allowed}）: img.png（place）")
}

fn not_24_bit(bit_depth: u8, color_type: u8) -> String {
    format!(
        "PNG は 24 ビット（アルファなし、8 ビット RGB）にしてください（ビット深度 {bit_depth}・色タイプ {color_type}）: img.png（place）"
    )
}

#[test]
fn 規格どおりの画像は画素のダイジェストつきで通る() {
    let bytes = flat_png(440, 280, 2, 8, 3);
    assert_eq!(
        validate(ImageSlot::SmallTile, &bytes).unwrap(),
        ExpectedImageFile {
            path: PathBuf::from("img.png"),
            pixel_sha256: pixel_digest(&bytes).unwrap(),
        }
    );
}

#[test]
fn 小タイルの寸法は通る() {
    let bytes = header_only(440, 280, 8, 2);
    assert_eq!(
        config_err(validate(ImageSlot::SmallTile, &bytes)),
        REACHED_DECODE
    );
}

#[test]
fn マーキーの寸法は通る() {
    let bytes = header_only(1400, 560, 8, 2);
    assert_eq!(
        config_err(validate(ImageSlot::Marquee, &bytes)),
        REACHED_DECODE
    );
}

#[test]
fn 全言語向けスクリーンショットの1280x800は通る() {
    let bytes = header_only(1280, 800, 8, 2);
    assert_eq!(
        config_err(validate(ImageSlot::GlobalScreenshots, &bytes)),
        REACHED_DECODE
    );
}

#[test]
fn 全言語向けスクリーンショットの640x400は通る() {
    let bytes = header_only(640, 400, 8, 2);
    assert_eq!(
        config_err(validate(ImageSlot::GlobalScreenshots, &bytes)),
        REACHED_DECODE
    );
}

#[test]
fn ローカライズ版スクリーンショットの1280x800は通る() {
    let bytes = header_only(1280, 800, 8, 2);
    assert_eq!(
        config_err(validate(ImageSlot::LocalizedScreenshots, &bytes)),
        REACHED_DECODE
    );
}

#[test]
fn 別のスロットの寸法は通らない() {
    let bytes = header_only(440, 280, 8, 2);
    assert_eq!(
        config_err(validate(ImageSlot::Marquee, &bytes)),
        size_error(440, 280, "1400x560")
    );
}

#[test]
fn スクリーンショットの寸法が1画素違う() {
    let bytes = header_only(1281, 800, 8, 2);
    assert_eq!(
        config_err(validate(ImageSlot::GlobalScreenshots, &bytes)),
        size_error(1281, 800, "1280x800 / 640x400")
    );
}

#[test]
fn pngでない() {
    let jpeg = [
        0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'J', b'F', b'I', b'F', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    assert_eq!(
        config_err(validate(ImageSlot::SmallTile, &jpeg)),
        "PNG の画像ではありません: img.png（place）"
    );
}

#[test]
fn ヘッダーにも満たない短さ() {
    assert_eq!(
        config_err(validate(
            ImageSlot::SmallTile,
            &header_only(440, 280, 8, 2)[..28]
        )),
        "PNG の画像ではありません: img.png（place）"
    );
}

#[test]
fn 小タイルのアルファあり() {
    assert_eq!(
        config_err(validate(ImageSlot::SmallTile, &header_only(440, 280, 8, 6))),
        not_24_bit(8, 6)
    );
}

#[test]
fn 小タイルの16ビット() {
    assert_eq!(
        config_err(validate(
            ImageSlot::SmallTile,
            &header_only(440, 280, 16, 2)
        )),
        not_24_bit(16, 2)
    );
}

#[test]
fn 小タイルのグレー() {
    assert_eq!(
        config_err(validate(ImageSlot::SmallTile, &header_only(440, 280, 8, 0))),
        not_24_bit(8, 0)
    );
}

#[test]
fn インターレースありはデコードできない() {
    // 色種別・深さ・寸法は規格どおりで、インターレースだけが違う
    let bytes = png_with_idat(440, 280, 8, 2, 1, &[]);
    assert_eq!(
        config_err(validate(ImageSlot::SmallTile, &bytes)),
        "画像をデコードできません（8 ビット・インターレースなしの PNG だけ使えます）: img.png（place）: unsupported PNG (bit depth 8, interlace 1); only 8-bit non-interlaced is supported"
    );
}

// ───────── validate_image_file（ファイルの読み込み） ─────────

#[test]
fn ファイルを読んで検証する() {
    let dir = Scratch::new("images-file-valid");
    let path = write_flat_png(&dir, "tile.png", 440, 280, 3);
    assert_eq!(
        validate_image_file(ImageSlot::SmallTile, &path, "place").unwrap(),
        ExpectedImageFile {
            path: path.clone(),
            pixel_sha256: pixel_digest(&flat_png(440, 280, 2, 8, 3)).unwrap(),
        }
    );
}

#[test]
fn ファイルが無い() {
    let dir = Scratch::new("images-file-missing");
    let path = dir.join("none.png");
    let msg = config_err(validate_image_file(ImageSlot::SmallTile, &path, "place"));
    // 末尾の OS のエラー文（表示言語・OS で変わる）は比べない
    assert!(
        msg.starts_with(&format!(
            "画像ファイルを読めません: {}（place）: ",
            path.display()
        )),
        "{msg}"
    );
}

/// 長さだけ `len` バイトのファイル（中身は 0。PNG ではない）
fn zero_file(dir: &Path, len: u64) -> PathBuf {
    let path = dir.join("big.png");
    std::fs::File::create(&path).unwrap().set_len(len).unwrap();
    path
}

#[test]
fn ファイルが16mbちょうどなら大きさの検査を通る() {
    let dir = Scratch::new("images-file-limit");
    let path = zero_file(&dir, 16 * 1024 * 1024);
    assert_eq!(
        config_err(validate_image_file(ImageSlot::SmallTile, &path, "place")),
        format!("PNG の画像ではありません: {}（place）", path.display())
    );
}

#[test]
fn ファイルが16mbを1バイト超える() {
    let dir = Scratch::new("images-file-over-limit");
    let path = zero_file(&dir, 16 * 1024 * 1024 + 1);
    assert_eq!(
        config_err(validate_image_file(ImageSlot::SmallTile, &path, "place")),
        format!(
            "画像ファイルが 16 MB を超えています: {}（place）",
            path.display()
        )
    );
}

// ───────── build_expected_slot ─────────

/// 640x400 の別々の画像 `count` 枚（s1.png から）
fn screenshots(dir: &Path, count: u8) -> Vec<PathBuf> {
    (1..=count)
        .map(|i| write_flat_png(dir, &format!("s{i}.png"), 640, 400, i))
        .collect()
}

#[test]
fn スクリーンショットは5枚まで通る() {
    let dir = Scratch::new("images-set-five");
    let paths = screenshots(&dir, 5);
    let slot = build_expected_slot(ImageSlot::GlobalScreenshots, None, &paths, "place").unwrap();
    assert_eq!(
        slot.files
            .iter()
            .map(|f| f.path.clone())
            .collect::<Vec<_>>(),
        paths
    );
}

#[test]
fn スクリーンショットは1枚でも通る() {
    let dir = Scratch::new("images-set-one");
    let paths = screenshots(&dir, 1);
    let slot = build_expected_slot(ImageSlot::GlobalScreenshots, None, &paths, "place").unwrap();
    assert_eq!(slot.files.len(), 1);
}

#[test]
fn 置き場とロケールは結果に引き継ぐ() {
    let dir = Scratch::new("images-set-locale");
    let paths = screenshots(&dir, 1);
    let slot =
        build_expected_slot(ImageSlot::LocalizedScreenshots, Some("ja"), &paths, "place").unwrap();
    assert_eq!(
        (slot.slot, slot.locale),
        (ImageSlot::LocalizedScreenshots, Some("ja".to_string()))
    );
}

#[test]
fn スクリーンショットが6枚() {
    let dir = Scratch::new("images-set-six");
    let paths = screenshots(&dir, 6);
    assert_eq!(
        config_err(build_expected_slot(
            ImageSlot::GlobalScreenshots,
            None,
            &paths,
            "place"
        )),
        "画像の枚数が 6 枚です（1〜5 枚まで）（place）"
    );
}

#[test]
fn スクリーンショットが0枚() {
    assert_eq!(
        config_err(build_expected_slot(
            ImageSlot::GlobalScreenshots,
            None,
            &[],
            "place"
        )),
        "画像の枚数が 0 枚です（1〜5 枚まで）（place）"
    );
}

#[test]
fn 小タイルは2枚目から通らない() {
    let dir = Scratch::new("images-set-tiles");
    let paths = vec![
        write_flat_png(&dir, "ta.png", 440, 280, 1),
        write_flat_png(&dir, "tb.png", 440, 280, 2),
    ];
    assert_eq!(
        config_err(build_expected_slot(
            ImageSlot::SmallTile,
            None,
            &paths,
            "place"
        )),
        "画像の枚数が 2 枚です（1〜1 枚まで）（place）"
    );
}

#[test]
fn ファイル名が違っても同じ内容の画像は通らない() {
    let dir = Scratch::new("images-set-duplicate");
    let first = write_flat_png(&dir, "s1.png", 640, 400, 1);
    let second = write_flat_png(&dir, "dup.png", 640, 400, 1);
    let paths = vec![first.clone(), second.clone()];
    assert_eq!(
        config_err(build_expected_slot(
            ImageSlot::LocalizedScreenshots,
            Some("ja"),
            &paths,
            "place"
        )),
        format!(
            "同じ内容の画像が 1 セットに 2 回入っています: {} と {}（place）",
            first.display(),
            second.display()
        )
    );
}

#[test]
fn 途中のファイルが規格外ならそこで止まる() {
    let dir = Scratch::new("images-set-invalid");
    let good = write_flat_png(&dir, "s1.png", 640, 400, 1);
    let odd = write_flat_png(&dir, "odd.png", 641, 400, 2);
    assert_eq!(
        config_err(build_expected_slot(
            ImageSlot::GlobalScreenshots,
            None,
            &[good, odd.clone()],
            "place"
        )),
        format!(
            "画像の寸法 641x400 は使えません（使える寸法: 1280x800 / 640x400）: {}（place）",
            odd.display()
        )
    );
}

// ───────── compare_slot ─────────

fn slot_of(digests: &[&str]) -> ExpectedSlot {
    ExpectedSlot {
        slot: ImageSlot::GlobalScreenshots,
        locale: None,
        files: digests
            .iter()
            .enumerate()
            .map(|(i, d)| ExpectedImageFile {
                path: format!("s{i}.png").into(),
                pixel_sha256: d.to_string(),
            })
            .collect(),
    }
}

fn current(digests: &[&str]) -> Vec<CurrentImage> {
    digests
        .iter()
        .enumerate()
        .map(|(i, d)| CurrentImage {
            alt: format!("スクリーンショット {}", i + 1),
            pixel_sha256: Ok(d.to_string()),
        })
        .collect()
}

/// 正本 A B C に対する現在値の比較
fn compare(cur: &[&str]) -> ImageComparison {
    compare_slot("i", "n", &slot_of(&["A", "B", "C"]), &current(cur))
}

#[test]
fn 比較で同じ順序で全部一致() {
    assert_eq!(
        compare(&["A", "B", "C"]),
        ImageComparison {
            item_id: "i".to_string(),
            item_name: "n".to_string(),
            slot: ImageSlot::GlobalScreenshots,
            locale: None,
            status: ComparisonStatus::Match,
            expected_count: 3,
            current_count: 3,
            differing_positions: vec![],
            error: None,
        }
    );
}

#[test]
fn 比較でローカライズ版のロケールを引き継ぐ() {
    let mut expected = slot_of(&["A"]);
    expected.slot = ImageSlot::LocalizedScreenshots;
    expected.locale = Some("ja".to_string());
    let row = compare_slot("i", "n", &expected, &current(&["A"]));
    assert_eq!(
        (row.slot, row.locale),
        (ImageSlot::LocalizedScreenshots, Some("ja".to_string()))
    );
}

#[test]
fn 比較で順序が違う() {
    let row = compare(&["B", "A", "C"]);
    assert_eq!(
        (row.status, row.differing_positions),
        (ComparisonStatus::Different, vec![1, 2])
    );
}

#[test]
fn 比較で1枚だけ違う() {
    let row = compare(&["A", "X", "C"]);
    assert_eq!(
        (row.status, row.differing_positions),
        (ComparisonStatus::Different, vec![2])
    );
}

#[test]
fn 比較で現在値が少ない() {
    // 共通部分は同じなので、異なる位置は無く、枚数の違いだけで差分になる
    let row = compare(&["A", "B"]);
    assert_eq!(
        (row.status, row.differing_positions, row.current_count),
        (ComparisonStatus::Different, vec![], 2)
    );
}

#[test]
fn 比較で現在値が多い() {
    let row = compare(&["A", "B", "C", "D"]);
    assert_eq!(
        (row.status, row.differing_positions, row.current_count),
        (ComparisonStatus::Different, vec![], 4)
    );
}

#[test]
fn 比較で現在値が空() {
    assert_eq!(compare(&[]).status, ComparisonStatus::Different);
}

#[test]
fn 比較で正本も現在値も空() {
    let row = compare_slot("i", "n", &slot_of(&[]), &[]);
    assert_eq!(row.status, ComparisonStatus::Match);
}

#[test]
fn 取得できない画像があれば比較不能でエラー() {
    let mut cur = current(&["A", "B"]);
    cur[1].pixel_sha256 = Err("HTTP 403".to_string());
    let row = compare_slot("i", "n", &slot_of(&["A", "B"]), &cur);
    assert_eq!(
        (row.status, row.error),
        (ComparisonStatus::Error, Some("HTTP 403".to_string()))
    );
}

#[test]
fn 取得できない画像が複数あれば最初の理由() {
    let mut cur = current(&["A", "B", "C"]);
    cur[1].pixel_sha256 = Err("HTTP 403".to_string());
    cur[2].pixel_sha256 = Err("timeout".to_string());
    let row = compare_slot("i", "n", &slot_of(&["A", "B", "C"]), &cur);
    assert_eq!(row.error, Some("HTTP 403".to_string()));
}

#[test]
fn 取得できない画像があれば内容や枚数の違いより先に比較不能() {
    let mut cur = current(&["X"]);
    cur[0].pixel_sha256 = Err("HTTP 403".to_string());
    let row = compare_slot("i", "n", &slot_of(&["A", "B"]), &cur);
    assert_eq!(row.status, ComparisonStatus::Error);
}

#[test]
fn 差分の説明は異なる位置を並べる() {
    let row = compare(&["A", "X", "X"]);
    assert_eq!(
        describe(&row),
        "全言語向けスクリーンショット: 差分あり（現在 3 枚 / 正本 3 枚、異なる位置: 2,3）"
    );
}

#[test]
fn 比較不能の説明は理由を含む() {
    let mut cur = current(&["A", "B"]);
    cur[1].pixel_sha256 = Err("HTTP 403".to_string());
    let row = compare_slot("i", "n", &slot_of(&["A", "B"]), &cur);
    assert_eq!(
        describe(&row),
        "全言語向けスクリーンショット: 比較できません: HTTP 403"
    );
}
