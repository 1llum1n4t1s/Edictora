//! パッケージのハッシュ（SHA-1・SHA-256）を Windows の CNG（`cng.rs`）で計算する。
//!
//! Velopack の SDK は sha1 / sha2 crate で両方を一度に計算し、大文字の 16 進で返す
//! （vendored の misc.rs の `calculate_sha1_sha256`）。依存を増やさないため、ここは Windows API を
//! 使う（`sha2` はテストの突き合わせ専用の dev-dependency のまま）。

use std::io::Read;
use std::path::Path;

use crate::cng::{Algorithm, Hasher};

/// SHA-1 と SHA-256（大文字の 16 進）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Digests {
    pub sha1: String,
    pub sha256: String,
}

/// 読み取り元から両方のハッシュを計算する
pub fn digests_of_reader(reader: &mut dyn Read) -> std::io::Result<Digests> {
    let mut sha1 = Hasher::new(Algorithm::Sha1, None)?;
    let mut sha256 = Hasher::new(Algorithm::Sha256, None)?;
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        sha1.update(&buffer[..n])?;
        sha256.update(&buffer[..n])?;
    }
    Ok(Digests {
        sha1: to_hex(&sha1.finish()?),
        sha256: to_hex(&sha256.finish()?),
    })
}

/// ファイルの両方のハッシュを計算する
pub fn file_digests(path: &Path) -> std::io::Result<Digests> {
    let mut file = std::fs::File::open(path)?;
    digests_of_reader(&mut file)
}

/// バイト列の両方のハッシュを計算する（テスト・偽サーバー用）
pub fn bytes_digests(bytes: &[u8]) -> std::io::Result<Digests> {
    digests_of_reader(&mut &bytes[..])
}

/// `parts` を順に流して SHA-256（大文字の 16 進）だけを計算する（連結した複製を作らない。
/// `images/png.rs` の画素ダイジェスト用）
pub(crate) fn sha256_of_parts(parts: &[&[u8]]) -> std::io::Result<String> {
    let mut sha256 = Hasher::new(Algorithm::Sha256, None)?;
    for part in parts {
        sha256.update(part)?;
    }
    Ok(to_hex(&sha256.finish()?))
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}
