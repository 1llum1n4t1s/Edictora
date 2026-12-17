//! 検証済みの設定（`AmoAddonConfig`）から、比較・書き込みに使う「期待値」を作る。
//!
//! 設定が指す正本ファイルをここで読む（説明・プライバシー ポリシーの区間切り出しは Chrome 側と同じ `config::section`、
//! 画像は PNG として開いて画素ダイジェストを求める）。読めない・空になる・比較できない画像は設定の誤りとして
//! `Error::Config`（終了コード 2）にし、通信の前に止める。

use std::path::{Path, PathBuf};

use crate::config::amo::{
    AmoAddonConfig, AmoCaption, AmoLocaleConfig, AmoText, MAX_NAME_CHARS, MAX_SUMMARY_CHARS,
    check_text,
};
use crate::config::section;
use crate::error::{Error, Result};
use crate::images::{fetch::MAX_IMAGE_BYTES, parse_png_header, png};
use crate::{tr, trs};

use super::plain_body::normalize_body;

/// ロケール 1 件の期待値（書いた欄だけ Some。値は空でない）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedLocale {
    /// AMO のロケール名（設定に書いたまま。API へ送るキーにもなる）
    pub code: String,
    pub name: Option<String>,
    pub summary: Option<String>,
    pub description: Option<String>,
    pub homepage: Option<String>,
    pub support_url: Option<String>,
    pub support_email: Option<String>,
    /// `eula_policy/` の `privacy_policy`（別のエンドポイント）
    pub privacy_policy: Option<String>,
}

/// 画像 1 枚（正本のファイル）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedImage {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    /// 画素ダイジェスト（[`image_digest`]）
    pub digest: String,
}

/// スクリーンショット 1 枚
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedScreenshot {
    pub image: ExpectedImage,
    pub caption: Option<AmoCaption>,
}

/// アドオン 1 件の期待値
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedAddon {
    /// slug・GUID・数値 id
    pub addon: String,
    pub locales: Vec<ExpectedLocale>,
    pub categories: Option<Vec<String>>,
    pub tags: Option<Vec<String>>,
    pub screenshots: Option<Vec<ExpectedScreenshot>>,
    pub icon: Option<ExpectedImage>,
}

/// 画像の画素ダイジェスト（正本のファイルと AMO から取った原本の両方で、この同じ関数を使う）。
/// アルファ込み（完全に透明な画素は正規化）で、RGB と不透明な RGBA は同じ値になる。
/// 8 ビットでインターレースなしの RGB / RGBA の PNG 以外は、理由つきで Err（比較不能）
pub fn image_digest(bytes: &[u8]) -> std::result::Result<String, String> {
    png::pixel_digest_rgba(bytes)
}

/// 設定から期待値を作る（正本ファイルを読む）
pub fn build_expected(config: &AmoAddonConfig) -> Result<ExpectedAddon> {
    let place = format!("amoAddons ({})", config.addon);
    let locales = config
        .locales
        .iter()
        .map(|l| expected_locale(l, &place))
        .collect::<Result<Vec<_>>>()?;
    let screenshots = match &config.screenshots {
        Some(list) => Some(
            list.iter()
                .enumerate()
                .map(|(i, s)| {
                    Ok(ExpectedScreenshot {
                        image: expected_image(&s.file, &format!("{place}.screenshots[{}]", i + 1))?,
                        caption: s.caption.clone(),
                    })
                })
                .collect::<Result<Vec<_>>>()?,
        ),
        None => None,
    };
    let icon = match &config.icon {
        Some(path) => Some(expected_image(path, &format!("{place}.icon"))?),
        None => None,
    };
    Ok(ExpectedAddon {
        addon: config.addon.clone(),
        locales,
        categories: config.categories.clone(),
        tags: config.tags.clone(),
        screenshots,
        icon,
    })
}

fn expected_locale(config: &AmoLocaleConfig, place: &str) -> Result<ExpectedLocale> {
    let here = format!("{place}.{}", config.code);
    let text = |source: &Option<crate::config::TextSource>, key: &str| -> Result<Option<String>> {
        let Some(source) = source else {
            return Ok(None);
        };
        let text = section::extract_source(source)?;
        // 取り出した結果が空なら、欄を空にする設定と同じ誤り（API へ null を送らない）。
        // 空かどうかは、送るときと同じ正規化（JS の trim 相当）で見る
        if normalize_body(&text).is_empty() {
            return Err(Error::Config(tr!(
                "amo.config_value_must_not_be_empty",
                place = here,
                key = key
            )));
        }
        Ok(Some(text))
    };
    // `name`・`summary` は、ファイル由来でも文字列の指定と同じ検査（空・文字数）を通す
    let short = |value: &Option<AmoText>, key: &str, max: usize| -> Result<Option<String>> {
        match value {
            None => Ok(None),
            Some(AmoText::Literal(text)) => Ok(Some(text.clone())),
            Some(AmoText::Source(source)) => {
                check_text(&section::extract_source(source)?, key, &here, Some(max)).map(Some)
            }
        }
    };
    Ok(ExpectedLocale {
        code: config.code.clone(),
        name: short(&config.name, "name", MAX_NAME_CHARS)?,
        summary: short(&config.summary, "summary", MAX_SUMMARY_CHARS)?,
        description: text(&config.description, "description")?,
        homepage: config.homepage.clone(),
        support_url: config.support_url.clone(),
        support_email: config.support_email.clone(),
        privacy_policy: text(&config.privacy_policy, "privacyPolicy")?,
    })
}

/// 画像ファイルを読んで期待値にする
fn expected_image(path: &Path, place: &str) -> Result<ExpectedImage> {
    let shown = path.display();
    let size = std::fs::metadata(path)
        .map_err(|e| read_error(place, path, &e))?
        .len();
    if size > MAX_IMAGE_BYTES as u64 {
        return Err(Error::Config(tr!(
            "images.the_image_file_is_too_large",
            place = place,
            path = shown,
            max_mb = MAX_IMAGE_BYTES / (1024 * 1024)
        )));
    }
    let bytes = std::fs::read(path).map_err(|e| read_error(place, path, &e))?;
    expected_image_from_bytes(path, &bytes, place)
}

/// 画像のバイト列を期待値にする（`path` はエラー文と戻り値に出すだけで読まない）
pub fn expected_image_from_bytes(path: &Path, bytes: &[u8], place: &str) -> Result<ExpectedImage> {
    let not_comparable = |reason: &str| {
        Error::Config(tr!(
            "amo.config_image_is_not_comparable",
            place = place,
            path = path.display(),
            reason = reason
        ))
    };
    let info =
        parse_png_header(bytes).ok_or_else(|| not_comparable(trs!("amo.the_file_is_not_a_png")))?;
    let digest = image_digest(bytes).map_err(|e| not_comparable(&e))?;
    Ok(ExpectedImage {
        path: path.to_path_buf(),
        width: info.width,
        height: info.height,
        digest,
    })
}

fn read_error(place: &str, path: &Path, e: &dyn std::fmt::Display) -> Error {
    Error::Config(tr!(
        "images.cannot_read_the_image_file",
        place = place,
        path = path.display(),
        error = e
    ))
}

#[cfg(test)]
pub(crate) mod test_support {
    //! テスト用の最小の PNG（8 ビット RGB、1 色）を作る

    /// 幅 x 高さの単色 PNG（zlib は無圧縮のブロック）
    pub fn solid_png(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
        let mut raw = Vec::new();
        for _ in 0..height {
            raw.extend_from_slice(&[0]); // フィルター: なし
            for _ in 0..width {
                raw.extend_from_slice(&rgb);
            }
        }
        let mut z = vec![0x78, 0x01];
        let mut chunks = raw.chunks(65535).peekable();
        while let Some(chunk) = chunks.next() {
            z.push(u8::from(chunks.peek().is_none()));
            z.extend_from_slice(&(chunk.len() as u16).to_le_bytes());
            z.extend_from_slice(&(!(chunk.len() as u16)).to_le_bytes());
            z.extend_from_slice(chunk);
        }
        z.extend_from_slice(&adler32(&raw).to_be_bytes());
        let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
        chunk(&mut out, b"IHDR", &ihdr);
        chunk(&mut out, b"IDAT", &z);
        chunk(&mut out, b"IEND", &[]);
        out
    }

    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
    }

    fn adler32(data: &[u8]) -> u32 {
        let (mut a, mut b) = (1u32, 0u32);
        for byte in data {
            a = (a + u32::from(*byte)) % 65521;
            b = (b + a) % 65521;
        }
        (b << 16) | a
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for byte in data {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::solid_png;
    use super::*;

    #[test]
    fn 画像の期待値は寸法とダイジェストを持つ() {
        let bytes = solid_png(4, 3, [10, 20, 30]);
        let image = expected_image_from_bytes(Path::new("a.png"), &bytes, "p").unwrap();
        assert_eq!((image.width, image.height), (4, 3));
        assert_eq!(image.digest.len(), 64);
        // 同じ画素なら同じダイジェスト、違えば違う
        let same = expected_image_from_bytes(Path::new("b.png"), &bytes, "p").unwrap();
        assert_eq!(image.digest, same.digest);
        let other = solid_png(4, 3, [10, 20, 31]);
        assert_ne!(
            image.digest,
            expected_image_from_bytes(Path::new("c.png"), &other, "p")
                .unwrap()
                .digest
        );
    }

    #[test]
    fn pngでないファイルは設定の誤り() {
        let e = expected_image_from_bytes(Path::new("a.jpg"), b"\xFF\xD8\xFF not png", "p")
            .unwrap_err();
        assert!(matches!(e, Error::Config(_)), "{e:?}");
    }

    #[test]
    fn 壊れたpngは設定の誤り() {
        let mut bytes = solid_png(4, 3, [1, 2, 3]);
        bytes.truncate(40);
        let e = expected_image_from_bytes(Path::new("a.png"), &bytes, "p").unwrap_err();
        assert!(matches!(e, Error::Config(_)), "{e:?}");
    }
}
