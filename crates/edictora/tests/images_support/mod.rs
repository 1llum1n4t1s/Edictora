//! 画像のテスト（images_*.rs）専用の PNG 組み立て。`common` は全テスト共有で変えられないため、ここに足りない補助を置く。
//!
//! `common::png_bytes` は CRC32 を 1 ビットずつ・画素を 1 バイトずつ計算するので、デバッグビルドでは
//! 1400x560 で約 170 ms かかる（時間の大半は画像の準備で、検証本体は約 25 ms）。
//! ここの `flat_png` は表引きの CRC・行単位の組み立てで、同じ寸法を 1 桁以上短い時間で作る。
//! 画素は 1 色の単色（`seed` ごとに色が違う）で、検証の対象（寸法・色種別・重複・ダイジェストの差）には十分。
//! 検証が見るのはヘッダー（寸法・深さ・色種別）と、デコードできることだけなので、画素の模様は問わない。

#![allow(dead_code)]

/// CRC32 の表（コンパイル時に計算する）
const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
};

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc = CRC_TABLE[((crc ^ u32::from(b)) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    // 5552 バイトまでは 32 ビットで溢れないので、剰余は塊ごとに 1 回で足りる
    let (mut a, mut b) = (1u32, 0u32);
    for block in data.chunks(5552) {
        for &x in block {
            a += u32::from(x);
            b += a;
        }
        a %= 65_521;
        b %= 65_521;
    }
    (b << 16) | a
}

/// PNG のシグネチャ
pub const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// チャンク 1 つ（長さ・種別・本体・CRC）
pub fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut body = kind.to_vec();
    body.extend_from_slice(data);
    let mut out = Vec::with_capacity(data.len() + 12);
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32(&body).to_be_bytes());
    out
}

/// IHDR の本体 13 バイト（圧縮・フィルターの方式は 0 固定）
pub fn ihdr(width: u32, height: u32, bit_depth: u8, color_type: u8, interlace: u8) -> Vec<u8> {
    let mut data = Vec::with_capacity(13);
    data.extend_from_slice(&width.to_be_bytes());
    data.extend_from_slice(&height.to_be_bytes());
    data.extend_from_slice(&[bit_depth, color_type, 0, 0, interlace]);
    data
}

/// シグネチャと IHDR だけの PNG（画素データなし）。ヘッダーの検査（寸法・深さ・色種別）だけを通したいときに使う。
/// デコードには進めないので、検査を通ればデコードの失敗として現れる
pub fn header_only(width: u32, height: u32, bit_depth: u8, color_type: u8) -> Vec<u8> {
    let mut png = SIGNATURE.to_vec();
    png.extend(chunk(
        b"IHDR",
        &ihdr(width, height, bit_depth, color_type, 0),
    ));
    png
}

/// 非圧縮（stored）の DEFLATE ブロックだけの zlib ストリーム。`last` は最終ブロックの印
pub fn zlib_stored(raw: &[u8]) -> Vec<u8> {
    let mut zlib = vec![0x78, 0x01];
    let mut blocks = raw.chunks(65_535).peekable();
    if blocks.peek().is_none() {
        zlib.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
    }
    while let Some(block) = blocks.next() {
        zlib.push(u8::from(blocks.peek().is_none()));
        zlib.extend_from_slice(&(block.len() as u16).to_le_bytes());
        zlib.extend_from_slice(&(!(block.len() as u16)).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    zlib.extend_from_slice(&adler32(raw).to_be_bytes());
    zlib
}

/// 圧縮済みの DEFLATE 本体 `deflate` を zlib のヘッダーと、元の画素データ `raw` の Adler-32 で包む
pub fn zlib_around(deflate: &[u8], raw: &[u8]) -> Vec<u8> {
    let mut zlib = vec![0x78, 0x01];
    zlib.extend_from_slice(deflate);
    zlib.extend_from_slice(&adler32(raw).to_be_bytes());
    zlib
}

/// IHDR・IDAT（`idat` をそのまま入れる）・IEND の PNG。壊れた圧縮データなどを作るのに使う
pub fn png_with_idat(
    width: u32,
    height: u32,
    bit_depth: u8,
    color_type: u8,
    interlace: u8,
    idat: &[u8],
) -> Vec<u8> {
    let mut png = SIGNATURE.to_vec();
    png.extend(chunk(
        b"IHDR",
        &ihdr(width, height, bit_depth, color_type, interlace),
    ));
    png.extend(chunk(b"IDAT", idat));
    png.extend(chunk(b"IEND", &[]));
    png
}

/// フィルターバイト付きの画素データ `raw`（8 ビット・インターレースなし）から作る PNG（stored ブロック）
pub fn png_from_raw(width: u32, height: u32, color_type: u8, raw: &[u8]) -> Vec<u8> {
    png_with_idat(width, height, 8, color_type, 0, &zlib_stored(raw))
}

/// 指定した RGBA 画素（行を詰めた `width * height * 4` バイト）の PNG（色種別 6・8 ビット・フィルターなし）。
/// 透過画素・半透明画素を持つ画像（ストア アイコン）を作る
pub fn rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    assert_eq!(rgba.len(), width as usize * height as usize * 4);
    let mut raw = Vec::with_capacity(rgba.len() + height as usize);
    for row in rgba.chunks(width as usize * 4) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    png_from_raw(width, height, 6, &raw)
}

/// 全画素が同じ色の PNG（フィルターなし。stored ブロック）。`seed` が違えば色（＝画素のダイジェスト）も違う。
/// `color_type` は 2（RGB）か 6（RGBA。アルファは 255）。`bit_depth` は宣言だけを変えられる（画素のバイト数は変えない）
pub fn flat_png(width: u32, height: u32, color_type: u8, bit_depth: u8, seed: u8) -> Vec<u8> {
    let channels = if color_type == 6 { 4 } else { 3 };
    let color = [
        seed,
        seed.wrapping_mul(3).wrapping_add(1),
        seed.wrapping_mul(7).wrapping_add(2),
        255,
    ];
    let mut row = vec![0u8]; // フィルターなし
    for _ in 0..width {
        row.extend_from_slice(&color[..channels]);
    }
    let mut raw = Vec::with_capacity(row.len() * height as usize);
    for _ in 0..height {
        raw.extend_from_slice(&row);
    }
    png_with_idat(width, height, bit_depth, color_type, 0, &zlib_stored(&raw))
}

/// `flat_png`（RGB・8 ビット）を `dir/name` へ書き、パスを返す
pub fn write_flat_png(
    dir: &std::path::Path,
    name: &str,
    width: u32,
    height: u32,
    seed: u8,
) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, flat_png(width, height, 2, 8, seed)).unwrap();
    path
}
