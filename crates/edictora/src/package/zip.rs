//! 拡張機能のパッケージ（ZIP・XPI）から、エントリを 1 つずつ取り出す最小限の読み取り。
//!
//! 目的は `manifest.json` と `_locales/*/messages.json` を読むことだけなので、次の制約を置く（crate を足さない）。
//!
//! - 末尾の EOCD → 中央ディレクトリ → ローカルヘッダの順にたどる（大きさは中央ディレクトリの値を使う。
//!   ローカルヘッダはデータ記述子のとき 0 になるため）。
//! - 圧縮方式は 0（無圧縮）と 8（DEFLATE）だけ。暗号化・ZIP64・分割は拒否する。
//! - 展開は 1 エントリ [`MAX_ENTRY_BYTES`] まで（展開爆弾を防ぐ）。
//!
//! エラーは技術的な英語の短い文（`images::png` と同じ。人向けの文は呼び出し側が辞書の文に埋めて作る）。

use std::collections::HashMap;

use crate::images::png::inflate;

/// 1 エントリの展開後の大きさの上限
pub const MAX_ENTRY_BYTES: usize = 1024 * 1024;

const EOCD_SIGNATURE: u32 = 0x0605_4b50;
const CENTRAL_SIGNATURE: u32 = 0x0201_4b50;
const LOCAL_SIGNATURE: u32 = 0x0403_4b50;
/// EOCD の固定部の長さ
const EOCD_LEN: usize = 22;
/// 中央ディレクトリの 1 件の固定部の長さ
const CENTRAL_LEN: usize = 46;
/// ローカルヘッダの固定部の長さ
const LOCAL_LEN: usize = 30;

/// 中央ディレクトリの 1 件
#[derive(Debug, Clone, Copy)]
struct Entry {
    flags: u16,
    method: u16,
    compressed: u32,
    size: u32,
    local_offset: u32,
}

/// 開いた ZIP（中身は借りる）
#[derive(Debug)]
pub struct Zip<'a> {
    data: &'a [u8],
    /// エントリ名（中央ディレクトリの順）
    names: Vec<String>,
    entries: HashMap<String, Entry>,
}

fn u16_at(data: &[u8], offset: usize) -> Result<u16, String> {
    data.get(offset..offset + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| "the ZIP file is truncated".to_string())
}

fn u32_at(data: &[u8], offset: usize) -> Result<u32, String> {
    data.get(offset..offset + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| "the ZIP file is truncated".to_string())
}

/// EOCD の位置。末尾のコメント（最大 65535 バイト）を考えて後ろから探し、コメント長がファイルに収まるものを採る
fn find_eocd(data: &[u8]) -> Result<usize, String> {
    let last = data
        .len()
        .checked_sub(EOCD_LEN)
        .ok_or_else(|| "not a ZIP file".to_string())?;
    let first = last.saturating_sub(usize::from(u16::MAX));
    (first..=last)
        .rev()
        .find(|&at| {
            u32_at(data, at) == Ok(EOCD_SIGNATURE)
                && u16_at(data, at + 20)
                    .is_ok_and(|comment| at + EOCD_LEN + usize::from(comment) <= data.len())
        })
        .ok_or_else(|| "not a ZIP file".to_string())
}

impl<'a> Zip<'a> {
    /// 中央ディレクトリを読んで開く
    pub fn open(data: &'a [u8]) -> Result<Zip<'a>, String> {
        let eocd = find_eocd(data)?;
        let disk = u16_at(data, eocd + 4)?;
        let directory_disk = u16_at(data, eocd + 6)?;
        let count = u16_at(data, eocd + 10)?;
        let directory_size = u32_at(data, eocd + 12)?;
        let directory_offset = u32_at(data, eocd + 16)?;
        if count == u16::MAX || directory_size == u32::MAX || directory_offset == u32::MAX {
            return Err("ZIP64 is not supported".to_string());
        }
        if disk != 0 || directory_disk != 0 {
            return Err("multi-disk ZIP files are not supported".to_string());
        }
        let mut names = Vec::new();
        let mut entries = HashMap::new();
        let mut at = directory_offset as usize;
        for _ in 0..count {
            if u32_at(data, at)? != CENTRAL_SIGNATURE {
                return Err("the ZIP central directory is broken".to_string());
            }
            let entry = Entry {
                flags: u16_at(data, at + 8)?,
                method: u16_at(data, at + 10)?,
                compressed: u32_at(data, at + 20)?,
                size: u32_at(data, at + 24)?,
                local_offset: u32_at(data, at + 42)?,
            };
            let name_len = usize::from(u16_at(data, at + 28)?);
            let extra_len = usize::from(u16_at(data, at + 30)?);
            let comment_len = usize::from(u16_at(data, at + 32)?);
            let name = data
                .get(at + CENTRAL_LEN..at + CENTRAL_LEN + name_len)
                .ok_or_else(|| "the ZIP file is truncated".to_string())?;
            let name = String::from_utf8_lossy(name).into_owned();
            // 同名のエントリがあると、読む側と配布先で中身が食い違いうる
            if entries.insert(name.clone(), entry).is_some() {
                return Err(format!("duplicate entry in the ZIP file: {name}"));
            }
            names.push(name);
            at += CENTRAL_LEN + name_len + extra_len + comment_len;
        }
        Ok(Zip {
            data,
            names,
            entries,
        })
    }

    /// エントリ名（中央ディレクトリの順）
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.names.iter().map(String::as_str)
    }

    /// 名前が完全に一致するエントリの中身（無ければ None）
    pub fn read(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let Some(entry) = self.entries.get(name) else {
            return Ok(None);
        };
        if entry.flags & 1 != 0 {
            return Err(format!("encrypted entries are not supported: {name}"));
        }
        if entry.compressed == u32::MAX || entry.size == u32::MAX || entry.local_offset == u32::MAX
        {
            return Err("ZIP64 is not supported".to_string());
        }
        let size = entry.size as usize;
        if size > MAX_ENTRY_BYTES {
            return Err(format!("the entry is too large: {name}"));
        }
        let local = entry.local_offset as usize;
        if u32_at(self.data, local)? != LOCAL_SIGNATURE {
            return Err("the ZIP local header is broken".to_string());
        }
        let start = local
            + LOCAL_LEN
            + usize::from(u16_at(self.data, local + 26)?)
            + usize::from(u16_at(self.data, local + 28)?);
        let compressed = self
            .data
            .get(start..start + entry.compressed as usize)
            .ok_or_else(|| "the ZIP file is truncated".to_string())?;
        let content = match entry.method {
            0 => compressed.to_vec(),
            8 => inflate(compressed, size)?,
            other => return Err(format!("unsupported compression method {other}: {name}")),
        };
        if content.len() != size {
            return Err(format!("the entry size does not match: {name}"));
        }
        Ok(Some(content))
    }
}

/// テスト用の ZIP の組み立て（このモジュールと `manifest` のテストで共有する）
#[cfg(test)]
pub(crate) mod fixtures {
    /// （名前, 方式, 入れるバイト列, 展開後の大きさ, フラグ）
    pub(crate) type Raw<'a> = (&'a str, u16, &'a [u8], u32, u16);

    pub(crate) fn zip_of(entries: &[Raw<'_>]) -> Vec<u8> {
        let mut data = Vec::new();
        let mut central = Vec::new();
        for (name, method, content, size, flags) in entries {
            let offset = data.len() as u32;
            let mut common = Vec::new();
            common.extend_from_slice(&flags.to_le_bytes());
            common.extend_from_slice(&method.to_le_bytes());
            common.extend_from_slice(&[0; 8]); // 時刻・日付・CRC
            common.extend_from_slice(&(content.len() as u32).to_le_bytes());
            common.extend_from_slice(&size.to_le_bytes());
            common.extend_from_slice(&(name.len() as u16).to_le_bytes());

            data.extend_from_slice(&super::LOCAL_SIGNATURE.to_le_bytes());
            data.extend_from_slice(&[20, 0]);
            data.extend_from_slice(&common);
            // ローカルヘッダだけに extra がある ZIP は普通にある
            data.extend_from_slice(&4u16.to_le_bytes());
            data.extend_from_slice(name.as_bytes());
            data.extend_from_slice(&[0; 4]);
            data.extend_from_slice(content);

            central.extend_from_slice(&super::CENTRAL_SIGNATURE.to_le_bytes());
            central.extend_from_slice(&[20, 0, 20, 0]);
            central.extend_from_slice(&common);
            central.extend_from_slice(&[0; 12]); // extra・comment・disk・属性
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let offset = data.len() as u32;
        data.extend_from_slice(&central);
        data.extend_from_slice(&super::EOCD_SIGNATURE.to_le_bytes());
        data.extend_from_slice(&[0; 4]);
        data.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        data.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        data.extend_from_slice(&(central.len() as u32).to_le_bytes());
        data.extend_from_slice(&offset.to_le_bytes());
        data.extend_from_slice(&[0; 2]);
        data
    }

    /// 無圧縮のエントリだけの ZIP
    pub(crate) fn stored(files: &[(&str, &str)]) -> Vec<u8> {
        let entries: Vec<Raw<'_>> = files
            .iter()
            .map(|(name, text)| (*name, 0, text.as_bytes(), text.len() as u32, 0))
            .collect();
        zip_of(&entries)
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::{stored, zip_of};
    use super::*;

    /// "hello" の DEFLATE（固定ハフマン）
    const HELLO_DEFLATE: [u8; 7] = [0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00];

    #[test]
    fn 無圧縮とdeflateのエントリを取り出す() {
        let data = zip_of(&[
            ("a.txt", 0, b"plain", 5, 0),
            ("dir/b.txt", 8, &HELLO_DEFLATE, 5, 0),
        ]);
        let zip = Zip::open(&data).unwrap();
        assert_eq!(zip.names().collect::<Vec<_>>(), ["a.txt", "dir/b.txt"]);
        assert_eq!(zip.read("a.txt").unwrap().unwrap(), b"plain");
        assert_eq!(zip.read("dir/b.txt").unwrap().unwrap(), b"hello");
        assert_eq!(zip.read("A.txt").unwrap(), None);
    }

    #[test]
    fn コメント付きの末尾でも開ける() {
        let mut data = stored(&[("a", "x")]);
        let at = data.len() - 2;
        data[at..].copy_from_slice(&7u16.to_le_bytes());
        data.extend_from_slice(b"comment");
        assert!(Zip::open(&data).unwrap().read("a").unwrap().is_some());
    }

    #[test]
    fn 扱わない形式は拒否する() {
        let read = |entry| {
            let data = zip_of(&[entry]);
            Zip::open(&data).unwrap().read("a")
        };
        // 暗号化・未対応の方式・大きすぎる・大きさの食い違い・ZIP64
        assert!(read(("a", 0, b"x", 1, 1)).is_err());
        assert!(read(("a", 12, b"x", 1, 0)).is_err());
        assert!(read(("a", 0, b"x", MAX_ENTRY_BYTES as u32 + 1, 0)).is_err());
        assert!(read(("a", 0, b"x", 2, 0)).is_err());
        assert!(read(("a", 8, &HELLO_DEFLATE, 4, 0)).is_err());
        assert!(read(("a", 0, b"x", u32::MAX, 0)).is_err());
    }

    #[test]
    fn zipでないものや壊れたものは開かない() {
        assert!(Zip::open(b"").is_err());
        assert!(Zip::open(b"PK\x03\x04 not really a zip file").is_err());
        let mut data = stored(&[("a", "x")]);
        // 中央ディレクトリの位置を壊す
        let at = data.len() - 6;
        data[at..at + 4].copy_from_slice(&1u32.to_le_bytes());
        assert!(Zip::open(&data).is_err());
        // ZIP64 の印
        let mut data = stored(&[("a", "x")]);
        let at = data.len() - 6;
        data[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Zip::open(&data).is_err());
        // 同名のエントリ
        assert!(Zip::open(&stored(&[("a", "x"), ("a", "y")])).is_err());
    }
}
