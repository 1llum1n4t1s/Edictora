//! PNG の画素ダイジェスト（`images::png`）。ファイルのバイト列が違っても、画素が同じなら同じダイジェストになることを確かめる。
//!
//! 背景（2026-11-15 の実画面）: ダッシュボードにアップロードした PNG は、サーバーが再エンコードして保存する。
//! `=s0` の原本はサイズもバイト列も変わるが、画素は同じ。そのため、ファイルのバイト列でなく画素で比べる。
//! フィクスチャ（tests/fixtures/images/）は同じ 40x24 の画素を、フィルター・圧縮レベル・IDAT の分割を変えて書いたもの。
//! 壊れた入力の経路（チャンク・zlib・DEFLATE の各エラー）は、数バイトの PNG を手で組み立てて確かめる。
//! アルファ込みのダイジェスト（`pixel_digest_rgba`）は images_icon.rs。

mod images_support;

use std::path::PathBuf;

use edictora::images::png::{Decoded, decode, pixel_digest};
use images_support::{
    SIGNATURE, chunk, ihdr, png_from_raw, png_with_idat, zlib_around, zlib_stored,
};

/// 40x24 の基準の画素のダイジェスト（Python で `sha256(幅 BE4 + 高さ BE4 + RGB)` を計算した値）
const BASE: &str = "0E58349775C274AE4CCE624CB8809D5CF4BDCD3D7679408661B3EFCBC854DF28";
const TWEAKED: &str = "911D88A647859DD707ECAB0C3CAD0D2E604979D63588CE9A6C09B92C27A388E8";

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

fn err(message: &str) -> Result<String, String> {
    Err(message.to_string())
}

/// 2x1 の RGB 画素 (10,20,30) (40,50,60)（フィルターなし）
const RAW_2X1: [u8; 7] = [0, 10, 20, 30, 40, 50, 60];

// ───────── 画素のダイジェスト（正しい入力） ─────────

#[test]
fn フィルターなしで圧縮レベル9() {
    assert_eq!(
        pixel_digest(&fixture("rgb-none-l9.png")).as_deref(),
        Ok(BASE)
    );
}

#[test]
fn 行ごとにフィルターが違い圧縮レベル1() {
    assert_eq!(
        pixel_digest(&fixture("rgb-mixed-filters-l1.png")).as_deref(),
        Ok(BASE)
    );
}

#[test]
fn subフィルターでidatが複数に分かれている() {
    assert_eq!(
        pixel_digest(&fixture("rgb-sub-split.png")).as_deref(),
        Ok(BASE)
    );
}

#[test]
fn 非圧縮のdeflateブロック() {
    assert_eq!(
        pixel_digest(&fixture("rgb-stored.png")).as_deref(),
        Ok(BASE)
    );
}

#[test]
fn paethフィルターで圧縮レベル9() {
    assert_eq!(
        pixel_digest(&fixture("rgb-paeth-l9.png")).as_deref(),
        Ok(BASE)
    );
}

#[test]
fn averageフィルター() {
    assert_eq!(pixel_digest(&fixture("rgb-avg.png")).as_deref(), Ok(BASE));
}

#[test]
fn 画素が1つ違う() {
    assert_eq!(
        pixel_digest(&fixture("rgb-tweaked.png")).as_deref(),
        Ok(TWEAKED)
    );
}

#[test]
fn すべて不透明なrgba() {
    assert_eq!(
        pixel_digest(&fixture("rgba-opaque.png")).as_deref(),
        Ok(BASE)
    );
}

#[test]
fn 画素の並びが同じで幅と高さだけが違う() {
    let wide = pixel_digest(&png_from_raw(2, 1, 2, &RAW_2X1));
    let tall = pixel_digest(&png_from_raw(1, 2, 2, &[0, 10, 20, 30, 0, 40, 50, 60]));
    assert_ne!(wide, tall);
}

// ───────── 画素のダイジェスト（比較できない入力） ─────────

#[test]
fn 透過のあるrgba() {
    assert_eq!(
        pixel_digest(&fixture("rgba-transparent.png")),
        err("PNG has transparent pixels")
    );
}

#[test]
fn グレーの色種別() {
    assert_eq!(
        pixel_digest(&fixture("gray.png")),
        err("unsupported PNG color type 0")
    );
}

#[test]
fn パレットの色種別() {
    let png = png_with_idat(1, 1, 8, 3, 0, &zlib_stored(&[0, 0]));
    assert_eq!(pixel_digest(&png), err("unsupported PNG color type 3"));
}

#[test]
fn インターレースあり() {
    assert_eq!(
        pixel_digest(&fixture("rgb-interlaced.png")),
        err("unsupported PNG (bit depth 8, interlace 1); only 8-bit non-interlaced is supported")
    );
}

#[test]
fn 深さが16ビット() {
    let png = png_with_idat(1, 1, 16, 2, 0, &zlib_stored(&[0, 0, 0, 0]));
    assert_eq!(
        pixel_digest(&png),
        err("unsupported PNG (bit depth 16, interlace 0); only 8-bit non-interlaced is supported")
    );
}

#[test]
fn 幅が0() {
    let png = png_with_idat(0, 1, 8, 2, 0, &zlib_stored(&[0]));
    assert_eq!(pixel_digest(&png), err("unsupported image size 0x1"));
}

#[test]
fn 画素数が上限の1600万を1つ超える() {
    // 4001x4000 = 16,004,000 画素。ヘッダーの時点で止まり、展開には進まない
    let png = png_with_idat(4001, 4000, 8, 2, 0, &[]);
    assert_eq!(pixel_digest(&png), err("unsupported image size 4001x4000"));
}

#[test]
fn 画素数がちょうど上限の1600万() {
    // 4000x4000 は寸法の検査を通り、空の圧縮データの段階で止まる
    let png = png_with_idat(4000, 4000, 8, 2, 0, &[]);
    assert_eq!(pixel_digest(&png), err("zlib stream is too short"));
}

// ───────── チャンクの構造 ─────────

#[test]
fn 空の入力() {
    assert_eq!(pixel_digest(b""), err("not a PNG file"));
}

#[test]
fn pngでない入力() {
    assert_eq!(pixel_digest(b"not a png"), err("not a PNG file"));
}

#[test]
fn シグネチャだけ() {
    assert_eq!(pixel_digest(&SIGNATURE), err("PNG has no IEND"));
}

#[test]
fn チャンクの途中で切れている() {
    // IHDR の長さ（13）に対して本体が足りない
    let mut png = SIGNATURE.to_vec();
    png.extend(13u32.to_be_bytes());
    png.extend(b"IHDR");
    png.extend([0u8; 5]);
    assert_eq!(pixel_digest(&png), err("truncated PNG"));
}

#[test]
fn iendが無い() {
    let mut png = SIGNATURE.to_vec();
    png.extend(chunk(b"IHDR", &ihdr(1, 1, 8, 2, 0)));
    png.extend(chunk(b"IDAT", &zlib_stored(&[0, 0, 0, 0])));
    assert_eq!(pixel_digest(&png), err("PNG has no IEND"));
}

#[test]
fn ihdrが無い() {
    let mut png = SIGNATURE.to_vec();
    png.extend(chunk(b"IEND", &[]));
    assert_eq!(pixel_digest(&png), err("PNG has no IHDR"));
}

#[test]
fn ihdrの長さが13でない() {
    let mut png = SIGNATURE.to_vec();
    png.extend(chunk(b"IHDR", &[0u8; 12]));
    png.extend(chunk(b"IEND", &[]));
    assert_eq!(pixel_digest(&png), err("broken IHDR"));
}

#[test]
fn 未知のチャンクは読み飛ばす() {
    let mut png = SIGNATURE.to_vec();
    png.extend(chunk(b"IHDR", &ihdr(2, 1, 8, 2, 0)));
    png.extend(chunk(b"tEXt", b"Comment\0hello"));
    png.extend(chunk(b"IDAT", &zlib_stored(&RAW_2X1)));
    png.extend(chunk(b"IEND", &[]));
    assert_eq!(
        pixel_digest(&png),
        pixel_digest(&png_from_raw(2, 1, 2, &RAW_2X1))
    );
}

// ───────── 画素データの復元（フィルター・長さ） ─────────

#[test]
fn 未知のフィルター種別() {
    let png = png_from_raw(1, 1, 2, &[5, 1, 2, 3]);
    assert_eq!(pixel_digest(&png), err("unknown PNG filter type 5"));
}

#[test]
fn 画素データが期待より短い() {
    let png = png_from_raw(1, 1, 2, &[0, 1, 2]);
    assert_eq!(
        pixel_digest(&png),
        err("PNG pixel data has an unexpected length")
    );
}

#[test]
fn 画素データが期待より長い() {
    let png = png_from_raw(1, 1, 2, &[0, 1, 2, 3, 4]);
    assert_eq!(pixel_digest(&png), err("stored block is too long"));
}

// ───────── zlib ─────────

#[test]
fn zlibのヘッダーが2バイトに満たない() {
    let png = png_with_idat(1, 1, 8, 2, 0, &[0x78]);
    assert_eq!(pixel_digest(&png), err("zlib stream is too short"));
}

#[test]
fn zlibの圧縮方式がdeflateでない() {
    let png = png_with_idat(1, 1, 8, 2, 0, &[0x00, 0x00]);
    assert_eq!(pixel_digest(&png), err("unsupported zlib header"));
}

#[test]
fn zlibのヘッダーの検査値が合わない() {
    let png = png_with_idat(1, 1, 8, 2, 0, &[0x78, 0x02]);
    assert_eq!(pixel_digest(&png), err("unsupported zlib header"));
}

#[test]
fn zlibが辞書つき() {
    let png = png_with_idat(1, 1, 8, 2, 0, &[0x78, 0x20]);
    assert_eq!(pixel_digest(&png), err("unsupported zlib header"));
}

// ───────── DEFLATE の非圧縮ブロック・ブロック種別 ─────────

/// zlib のヘッダー（78 01）に `deflate` を続けた IDAT の PNG（1x1 の RGB。画素は 4 バイト）
fn png_of_deflate(deflate: &[u8]) -> Vec<u8> {
    let mut idat = vec![0x78, 0x01];
    idat.extend_from_slice(deflate);
    png_with_idat(1, 1, 8, 2, 0, &idat)
}

#[test]
fn deflateのデータが無い() {
    assert_eq!(
        pixel_digest(&png_of_deflate(&[])),
        err("unexpected end of the compressed data")
    );
}

#[test]
fn deflateのブロック種別が3() {
    // 最終ブロック・種別 3（予約）
    assert_eq!(
        pixel_digest(&png_of_deflate(&[0b0000_0111])),
        err("invalid DEFLATE block type")
    );
}

#[test]
fn 非圧縮ブロックの長さの部分が足りない() {
    assert_eq!(
        pixel_digest(&png_of_deflate(&[0x01, 0x00, 0x00])),
        err("truncated stored block")
    );
}

#[test]
fn 非圧縮ブロックの長さと補数が合わない() {
    assert_eq!(
        pixel_digest(&png_of_deflate(&[0x01, 0x01, 0x00, 0x00, 0x00, 0xAA])),
        err("broken stored block length")
    );
}

#[test]
fn 非圧縮ブロックの本体が足りない() {
    // 長さ 4 と宣言して、本体は 1 バイトだけ
    assert_eq!(
        pixel_digest(&png_of_deflate(&[0x01, 0x04, 0x00, 0xFB, 0xFF, 0xAA])),
        err("stored block is too long")
    );
}

// ───────── DEFLATE の固定ハフマン符号 ─────────

/// DEFLATE のビット列の書き手（下位ビットから詰める。ハフマン符号は上位ビットから書く）
struct BitWriter {
    bytes: Vec<u8>,
    used: u32,
}

impl BitWriter {
    fn new() -> BitWriter {
        BitWriter {
            bytes: Vec::new(),
            used: 0,
        }
    }

    fn bit(&mut self, b: u32) {
        if self.used == 0 {
            self.bytes.push(0);
        }
        *self.bytes.last_mut().unwrap() |= ((b & 1) as u8) << self.used;
        self.used = (self.used + 1) % 8;
    }

    /// 値を下位ビットから `count` ビット（ブロックの見出し・追加ビット）
    fn bits(&mut self, value: u32, count: u32) {
        for i in 0..count {
            self.bit(value >> i);
        }
    }

    /// ハフマン符号を上位ビットから `len` ビット
    fn code(&mut self, code: u32, len: u32) {
        for i in (0..len).rev() {
            self.bit(code >> i);
        }
    }

    /// 固定ハフマン符号の literal/length 記号
    fn fixed_symbol(&mut self, symbol: u32) {
        match symbol {
            0..=143 => self.code(0x30 + symbol, 8),
            144..=255 => self.code(0x190 + symbol - 144, 9),
            256..=279 => self.code(symbol - 256, 7),
            _ => self.code(0xC0 + symbol - 280, 8),
        }
    }

    fn literals(&mut self, data: &[u8]) {
        for &b in data {
            self.fixed_symbol(u32::from(b));
        }
    }

    /// 最終ブロックの見出し（固定ハフマン）
    fn fixed_block(&mut self) {
        self.bits(1, 1);
        self.bits(1, 2);
    }

    /// 最終ブロックの見出し（動的ハフマン）と、HLIT・HDIST・HCLEN、符号長の符号の長さ（3 ビットずつ）
    fn dynamic_block(&mut self, hlit: u32, hdist: u32, code_length_lengths: &[u32]) {
        self.bits(1, 1);
        self.bits(2, 2);
        self.bits(hlit, 5);
        self.bits(hdist, 5);
        self.bits(code_length_lengths.len() as u32 - 4, 4);
        for &l in code_length_lengths {
            self.bits(l, 3);
        }
    }
}

/// 固定ハフマンのブロック（`write` の内容と終端記号）だけの IDAT を持つ PNG。`raw` は元の画素データ（Adler-32 用）
fn fixed_png(width: u32, height: u32, raw: &[u8], write: impl FnOnce(&mut BitWriter)) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.fixed_block();
    write(&mut w);
    w.fixed_symbol(256);
    png_with_idat(width, height, 8, 2, 0, &zlib_around(&w.bytes, raw))
}

#[test]
fn 固定ハフマンのリテラルだけ() {
    let png = fixed_png(2, 1, &RAW_2X1, |w| w.literals(&RAW_2X1));
    assert_eq!(
        pixel_digest(&png),
        pixel_digest(&png_from_raw(2, 1, 2, &RAW_2X1))
    );
}

#[test]
fn 固定ハフマンの後方参照() {
    // リテラル 4 バイトの後に「3 バイト戻って 3 バイト複写」（長さ記号 257、距離記号 2 = 3）
    let png = fixed_png(2, 1, &[0, 10, 20, 30, 10, 20, 30], |w| {
        w.literals(&[0, 10, 20, 30]);
        w.fixed_symbol(257);
        w.code(2, 5);
    });
    assert_eq!(
        pixel_digest(&png),
        pixel_digest(&png_from_raw(2, 1, 2, &[0, 10, 20, 30, 10, 20, 30]))
    );
}

#[test]
fn 固定ハフマンの後方参照が出力より前を指す() {
    // 出力は 1 バイトなのに距離 2（距離記号 1）
    let png = fixed_png(1, 1, &[0, 0, 0, 0], |w| {
        w.literals(&[0]);
        w.fixed_symbol(257);
        w.code(1, 5);
    });
    assert_eq!(pixel_digest(&png), err("invalid back reference"));
}

#[test]
fn 固定ハフマンの後方参照が期待の長さを超える() {
    // 期待は 4 バイト。4 バイト出力した後に 3 バイトの複写
    let png = fixed_png(1, 1, &[0, 1, 2, 3], |w| {
        w.literals(&[0, 1, 2, 3]);
        w.fixed_symbol(257);
        w.code(0, 5);
    });
    assert_eq!(pixel_digest(&png), err("invalid back reference"));
}

#[test]
fn 固定ハフマンのリテラルが期待の長さを超える() {
    let png = fixed_png(1, 1, &[0, 1, 2, 3, 4], |w| w.literals(&[0, 1, 2, 3, 4]));
    assert_eq!(pixel_digest(&png), err("decompressed data is too long"));
}

#[test]
fn 固定ハフマンの長さ記号が範囲外() {
    // 記号 286 は固定表にあるが使えない
    let png = fixed_png(1, 1, &[0, 0, 0, 0], |w| w.fixed_symbol(286));
    assert_eq!(pixel_digest(&png), err("invalid literal/length code"));
}

#[test]
fn 固定ハフマンの距離記号が表にない() {
    // 距離の符号は 30 個だけ。記号 30（11110）は復号できない
    let png = fixed_png(1, 1, &[0, 0, 0, 0], |w| {
        w.literals(&[0]);
        w.fixed_symbol(257);
        w.code(30, 5);
    });
    assert_eq!(pixel_digest(&png), err("invalid Huffman code"));
}

// ───────── DEFLATE の動的ハフマン符号の表 ─────────
// 正しい動的ハフマン（zlib が書いたもの）はフィクスチャ（圧縮レベル 1・9）が通る。ここは表の誤りを確かめる。

fn png_of_bits(w: BitWriter) -> Vec<u8> {
    png_of_deflate(&w.bytes)
}

#[test]
fn 動的ハフマンの符号の数が多すぎる() {
    // HLIT = 30（287 個。上限 286）
    let mut w = BitWriter::new();
    w.dynamic_block(30, 0, &[0, 0, 0, 0]);
    assert_eq!(pixel_digest(&png_of_bits(w)), err("too many Huffman codes"));
}

#[test]
fn 動的ハフマンの符号長の符号が過剰に割り当てられている() {
    // 長さ 1 の符号が 3 つ（2 つまで）
    let mut w = BitWriter::new();
    w.dynamic_block(0, 0, &[1, 1, 1, 0]);
    assert_eq!(
        pixel_digest(&png_of_bits(w)),
        err("invalid Huffman code lengths")
    );
}

#[test]
fn 動的ハフマンの先頭で直前の長さの繰り返し() {
    // 符号長の符号: 記号 16 → 0、記号 17 → 1。最初の記号が 16（直前が無い）
    let mut w = BitWriter::new();
    w.dynamic_block(0, 0, &[1, 1, 0, 0]);
    w.code(0, 1);
    assert_eq!(
        pixel_digest(&png_of_bits(w)),
        err("repeat code with no previous length")
    );
}

#[test]
fn 動的ハフマンの符号長が個数を超える() {
    // 記号 18（0 を 11〜138 回）だけの符号。257 + 1 = 258 個に対して 138 + 138
    let mut w = BitWriter::new();
    w.dynamic_block(0, 0, &[0, 0, 1, 0]);
    for _ in 0..2 {
        w.code(0, 1);
        w.bits(127, 7);
    }
    assert_eq!(pixel_digest(&png_of_bits(w)), err("too many code lengths"));
}

#[test]
fn 動的ハフマンに終端記号が無い() {
    // 258 個すべて長さ 0（138 + 120）。256 番（終端）の長さが 0
    let mut w = BitWriter::new();
    w.dynamic_block(0, 0, &[0, 0, 1, 0]);
    w.code(0, 1);
    w.bits(127, 7);
    w.code(0, 1);
    w.bits(109, 7);
    assert_eq!(pixel_digest(&png_of_bits(w)), err("no end-of-block code"));
}

// ───────── decode（RGB 8 ビットの画素列） ─────────

#[test]
fn decodeはrgbの画素列を返す() {
    assert_eq!(
        decode(&png_from_raw(2, 1, 2, &RAW_2X1)),
        Ok(Decoded {
            width: 2,
            height: 1,
            pixels: vec![10, 20, 30, 40, 50, 60],
        })
    );
}

#[test]
fn decodeは不透明なrgbaのアルファを外す() {
    let png = png_from_raw(2, 1, 6, &[0, 10, 20, 30, 255, 40, 50, 60, 255]);
    assert_eq!(
        decode(&png),
        Ok(Decoded {
            width: 2,
            height: 1,
            pixels: vec![10, 20, 30, 40, 50, 60],
        })
    );
}

#[test]
fn decodeはアルファが254の画素を比較不能にする() {
    let png = png_from_raw(2, 1, 6, &[0, 10, 20, 30, 255, 40, 50, 60, 254]);
    assert_eq!(decode(&png), Err("PNG has transparent pixels".to_string()));
}
