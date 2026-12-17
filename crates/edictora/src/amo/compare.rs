//! 設定（期待値）と AMO の読み出し（正規化済み）の比較（純粋関数。通信・ファイルの読み込みはしない）。
//!
//! - 設定に書いた欄だけを、ロケールごと・欄ごとに比べる（書いていないロケール・欄は対象外）。
//! - テキストは改行を `\n` に寄せ、前後の空白を落として完全一致で比べる。AMO のロケールのキーは大文字小文字を
//!   区別せずに探す（設定の `en-us` と API の `en-US`）。API に無いロケール・値は、空の値として差分にする。
//! - `description`・`privacyPolicy` は AMO が Markdown として扱うので、読み出し値を平文に戻してから比べる
//!   （[`super::plain_body`]。戻せないものは差分）。それ以外の欄は読み出し値のまま比べる。
//! - カテゴリ・タグは順序を無視した集合で比べる。
//! - スクリーンショットは `position` の順に、枚数 → 画像の寸法（`image_size`）→ 画素ダイジェスト → キャプションの順。
//!   寸法が違えば原本を取らずに差分にする（取るべき URL は [`needed_image_urls`]）。取れない・デコードできない原本は
//!   [`Comparison::incomparable`] に入れ、一致扱いにも差分扱いにもしない（呼び出し側は止める）。
//! - アイコンは API の `icon_url` の原本の画素ダイジェストだけで比べる（寸法はダイジェストに含まれる）。

use std::collections::BTreeMap;

use crate::config::amo::AmoCaption;

use super::expected::{ExpectedAddon, ExpectedImage, ExpectedLocale};
use super::plain_body::{normalize_body, read_amo_plain_body};
use super::snapshot::{AddonSnapshot, LocalizedText, PolicySnapshot, PreviewSnapshot};

/// ロケール単位のテキスト欄
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AmoField {
    Name,
    Summary,
    Description,
    Homepage,
    SupportUrl,
    SupportEmail,
    /// `eula_policy/` の `privacy_policy`（PATCH 本文には入らない別のエンドポイント）
    PrivacyPolicy,
}

impl AmoField {
    /// 設定ファイルのキー
    pub fn config_key(self) -> &'static str {
        match self {
            AmoField::Name => "name",
            AmoField::Summary => "summary",
            AmoField::Description => "description",
            AmoField::Homepage => "homepage",
            AmoField::SupportUrl => "supportUrl",
            AmoField::SupportEmail => "supportEmail",
            AmoField::PrivacyPolicy => "privacyPolicy",
        }
    }

    /// API の欄名（PATCH 本文のキー）
    pub fn api_key(self) -> &'static str {
        match self {
            AmoField::Name => "name",
            AmoField::Summary => "summary",
            AmoField::Description => "description",
            AmoField::Homepage => "homepage",
            AmoField::SupportUrl => "support_url",
            AmoField::SupportEmail => "support_email",
            AmoField::PrivacyPolicy => "privacy_policy",
        }
    }

    /// AMO が Markdown として扱う欄か（送るときと比べるときに [`super::plain_body`] を通す）
    pub fn is_markdown(self) -> bool {
        matches!(self, AmoField::Description | AmoField::PrivacyPolicy)
    }

    /// 並び順（表示・本文の組み立ての順）
    pub const ALL: [AmoField; 7] = [
        AmoField::Name,
        AmoField::Summary,
        AmoField::Description,
        AmoField::Homepage,
        AmoField::SupportUrl,
        AmoField::SupportEmail,
        AmoField::PrivacyPolicy,
    ];
}

/// スクリーンショットの差の種類
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenshotPart {
    /// 画像の寸法
    Size,
    /// 画素ダイジェスト
    Pixels,
    /// 指定ロケールのキャプション
    Caption(String),
}

/// 差のある（または比較できない）場所
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Field {
        locale: String,
        field: AmoField,
    },
    Categories,
    Tags,
    /// スクリーンショットの枚数
    ScreenshotCount,
    /// `index` は 0 始まり（表示は +1）
    Screenshot {
        index: usize,
        part: ScreenshotPart,
    },
    /// アイコンの画素
    Icon,
}

impl Target {
    /// 出力に出す場所の名前（設定キーと同じ英語の識別子なので訳さない。スクリーンショットの番号は 1 始まり）
    pub fn label(&self) -> String {
        match self {
            Target::Field { locale, field } => format!("[{locale}] {}", field.config_key()),
            Target::Categories => "categories".to_string(),
            Target::Tags => "tags".to_string(),
            Target::ScreenshotCount => "screenshots".to_string(),
            Target::Screenshot { index, part } => {
                let n = index + 1;
                match part {
                    ScreenshotPart::Size => format!("screenshots[{n}].size"),
                    ScreenshotPart::Pixels => format!("screenshots[{n}].pixels"),
                    ScreenshotPart::Caption(code) => format!("screenshots[{n}].caption[{code}]"),
                }
            }
            Target::Icon => "icon".to_string(),
        }
    }
}

/// 差分 1 件。`expected` / `actual` は人に見せる文字列（テキスト・URL・寸法 `WxH`・ダイジェスト・`, ` 区切りの一覧）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    pub target: Target,
    pub expected: String,
    pub actual: String,
}

/// 比較できなかった場所と理由（技術的な理由の原文）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotComparable {
    pub target: Target,
    pub reason: String,
}

/// 比較の結果
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Comparison {
    pub differences: Vec<Difference>,
    pub incomparable: Vec<NotComparable>,
}

impl Comparison {
    /// 差分が無く、比較不能も無い（一致と言えるのはこのときだけ）
    pub fn is_match(&self) -> bool {
        self.differences.is_empty() && self.incomparable.is_empty()
    }
}

/// 原本の URL → 画素ダイジェスト（取得・デコードに失敗したら理由）。呼び出し側が [`needed_image_urls`] の分だけ取って埋める
pub type RemoteDigests = BTreeMap<String, Result<String, String>>;

/// テキストの比較用の正規化（改行を `\n` に寄せ、前後の空白を落とす）
pub fn normalize_text(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .to_string()
}

/// ロケール名で値を探す（完全一致を先に、なければ大文字小文字を無視）
pub fn lookup<'a>(map: &'a LocalizedText, locale: &str) -> Option<&'a str> {
    map.get(locale).map(String::as_str).or_else(|| {
        map.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(locale))
            .map(|(_, v)| v.as_str())
    })
}

/// 期待値のロケールの、指定の欄の値
pub fn expected_field(locale: &ExpectedLocale, field: AmoField) -> Option<&str> {
    match field {
        AmoField::Name => locale.name.as_deref(),
        AmoField::Summary => locale.summary.as_deref(),
        AmoField::Description => locale.description.as_deref(),
        AmoField::Homepage => locale.homepage.as_deref(),
        AmoField::SupportUrl => locale.support_url.as_deref(),
        AmoField::SupportEmail => locale.support_email.as_deref(),
        AmoField::PrivacyPolicy => locale.privacy_policy.as_deref(),
    }
}

/// 期待値のキャプションを、ロケール名 → 文字列にする（文字列 1 つは既定ロケールのもの）
pub fn caption_texts(caption: &AmoCaption, default_locale: &str) -> Vec<(String, String)> {
    match caption {
        AmoCaption::Default(text) => vec![(default_locale.to_string(), text.clone())],
        AmoCaption::Localized(list) => list.clone(),
    }
}

/// 画素ダイジェストの比較に原本が要る URL（寸法が一致した画像と、アイコン）。呼び出し側はこれだけ取得する
pub fn needed_image_urls(expected: &ExpectedAddon, snapshot: &AddonSnapshot) -> Vec<String> {
    let mut urls = Vec::new();
    if let Some(screenshots) = &expected.screenshots {
        for (shot, preview) in screenshots.iter().zip(&snapshot.previews) {
            if same_size(&shot.image, preview) {
                urls.push(preview.image_url.clone());
            }
        }
    }
    if expected.icon.is_some()
        && let Some(url) = &snapshot.icon_url
    {
        urls.push(url.clone());
    }
    urls
}

fn same_size(image: &ExpectedImage, preview: &PreviewSnapshot) -> bool {
    (image.width, image.height) == (preview.width, preview.height)
}

/// 期待値と読み出しを比べる。`policy` は `eula_policy/` の応答（`privacyPolicy` を書いたときだけ要る）
pub fn compare(
    expected: &ExpectedAddon,
    snapshot: &AddonSnapshot,
    policy: Option<&PolicySnapshot>,
    remote: &RemoteDigests,
) -> Comparison {
    let mut result = Comparison::default();
    compare_texts(expected, snapshot, policy, &mut result);
    compare_set(
        expected.categories.as_deref(),
        &snapshot.categories,
        Target::Categories,
        &mut result,
    );
    compare_set(
        expected.tags.as_deref(),
        &snapshot.tags,
        Target::Tags,
        &mut result,
    );
    if let Some(screenshots) = &expected.screenshots {
        compare_screenshots(screenshots, snapshot, remote, &mut result);
    }
    if let Some(icon) = &expected.icon {
        compare_icon(icon, snapshot, remote, &mut result);
    }
    result
}

fn compare_texts(
    expected: &ExpectedAddon,
    snapshot: &AddonSnapshot,
    policy: Option<&PolicySnapshot>,
    result: &mut Comparison,
) {
    for locale in &expected.locales {
        for field in AmoField::ALL {
            let Some(want) = expected_field(locale, field) else {
                continue;
            };
            let target = Target::Field {
                locale: locale.code.clone(),
                field,
            };
            let actual_map = match field {
                AmoField::Name => &snapshot.name,
                AmoField::Summary => &snapshot.summary,
                AmoField::Description => &snapshot.description,
                AmoField::Homepage => &snapshot.homepage,
                AmoField::SupportUrl => &snapshot.support_url,
                AmoField::SupportEmail => &snapshot.support_email,
                AmoField::PrivacyPolicy => match policy {
                    Some(p) => &p.privacy_policy,
                    None => {
                        result.incomparable.push(NotComparable {
                            target,
                            reason: "eula_policy response was not read".to_string(),
                        });
                        continue;
                    }
                },
            };
            let got = lookup(actual_map, &locale.code).unwrap_or_default();
            if let Some((want, got)) = text_difference(field, want, got) {
                result.differences.push(Difference {
                    target,
                    expected: want,
                    actual: got,
                });
            }
        }
    }
}

/// テキストの欄が違うときの（期待値, 現在値）。Markdown の欄は現在値を平文に戻して比べ、
/// 戻せないものは一致にせず、現在値を AMO が返したまま示す
fn text_difference(field: AmoField, want: &str, got: &str) -> Option<(String, String)> {
    if !field.is_markdown() {
        let (want, got) = (normalize_text(want), normalize_text(got));
        return (want != got).then_some((want, got));
    }
    let want = normalize_body(want);
    match read_amo_plain_body(got) {
        Some(plain) => (want != plain).then_some((want, plain)),
        None => Some((want, normalize_body(got))),
    }
}

fn compare_set(
    expected: Option<&[String]>,
    actual: &[String],
    target: Target,
    result: &mut Comparison,
) {
    let Some(expected) = expected else { return };
    let sorted = |list: &[String]| {
        let mut v: Vec<String> = list.iter().map(|s| s.trim().to_lowercase()).collect();
        v.sort();
        v.dedup();
        v
    };
    if sorted(expected) != sorted(actual) {
        result.differences.push(Difference {
            target,
            expected: expected.join(", "),
            actual: actual.join(", "),
        });
    }
}

fn compare_screenshots(
    expected: &[super::expected::ExpectedScreenshot],
    snapshot: &AddonSnapshot,
    remote: &RemoteDigests,
    result: &mut Comparison,
) {
    if expected.len() != snapshot.previews.len() {
        result.differences.push(Difference {
            target: Target::ScreenshotCount,
            expected: expected.len().to_string(),
            actual: snapshot.previews.len().to_string(),
        });
    }
    for (index, (shot, preview)) in expected.iter().zip(&snapshot.previews).enumerate() {
        let at = |part: ScreenshotPart| Target::Screenshot { index, part };
        if same_size(&shot.image, preview) {
            match remote.get(&preview.image_url) {
                Some(Ok(digest)) => {
                    if *digest != shot.image.digest {
                        result.differences.push(Difference {
                            target: at(ScreenshotPart::Pixels),
                            expected: shot.image.digest.clone(),
                            actual: digest.clone(),
                        });
                    }
                }
                Some(Err(reason)) => result.incomparable.push(NotComparable {
                    target: at(ScreenshotPart::Pixels),
                    reason: reason.clone(),
                }),
                None => result.incomparable.push(NotComparable {
                    target: at(ScreenshotPart::Pixels),
                    reason: "remote image was not fetched".to_string(),
                }),
            }
        } else {
            result.differences.push(Difference {
                target: at(ScreenshotPart::Size),
                expected: format!("{}x{}", shot.image.width, shot.image.height),
                actual: format!("{}x{}", preview.width, preview.height),
            });
        }
        if let Some(caption) = &shot.caption {
            for (code, text) in caption_texts(caption, &snapshot.default_locale) {
                let want = normalize_text(&text);
                let got = normalize_text(lookup(&preview.caption, &code).unwrap_or_default());
                if want != got {
                    result.differences.push(Difference {
                        target: at(ScreenshotPart::Caption(code)),
                        expected: want,
                        actual: got,
                    });
                }
            }
        }
    }
}

fn compare_icon(
    icon: &ExpectedImage,
    snapshot: &AddonSnapshot,
    remote: &RemoteDigests,
    result: &mut Comparison,
) {
    let Some(url) = &snapshot.icon_url else {
        result.differences.push(Difference {
            target: Target::Icon,
            expected: icon.digest.clone(),
            actual: String::new(),
        });
        return;
    };
    match remote.get(url) {
        Some(Ok(digest)) => {
            if *digest != icon.digest {
                result.differences.push(Difference {
                    target: Target::Icon,
                    expected: icon.digest.clone(),
                    actual: digest.clone(),
                });
            }
        }
        Some(Err(reason)) => result.incomparable.push(NotComparable {
            target: Target::Icon,
            reason: reason.clone(),
        }),
        None => result.incomparable.push(NotComparable {
            target: Target::Icon,
            reason: "remote image was not fetched".to_string(),
        }),
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::super::expected::{ExpectedAddon, ExpectedLocale};

    pub fn locale(code: &str) -> ExpectedLocale {
        ExpectedLocale {
            code: code.to_string(),
            name: None,
            summary: None,
            description: None,
            homepage: None,
            support_url: None,
            support_email: None,
            privacy_policy: None,
        }
    }

    pub fn addon(locales: Vec<ExpectedLocale>) -> ExpectedAddon {
        ExpectedAddon {
            addon: "sample-addon".to_string(),
            locales,
            categories: None,
            tags: None,
            screenshots: None,
            icon: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{addon, locale};
    use super::*;
    use crate::amo::expected::test_support::solid_png;
    use crate::amo::expected::{ExpectedScreenshot, expected_image_from_bytes};
    use crate::amo::snapshot::fixtures::{addon_json, policy_json};
    use crate::amo::snapshot::{normalize_addon, normalize_policy};
    use std::path::Path;

    fn snapshot() -> AddonSnapshot {
        normalize_addon(&addon_json()).unwrap()
    }

    fn image(w: u32, h: u32, rgb: [u8; 3]) -> ExpectedImage {
        expected_image_from_bytes(Path::new("x.png"), &solid_png(w, h, rgb), "p").unwrap()
    }

    fn field_diffs(c: &Comparison) -> Vec<(String, AmoField)> {
        c.differences
            .iter()
            .filter_map(|d| match &d.target {
                Target::Field { locale, field } => Some((locale.clone(), *field)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn 一致するテキストは差分なし_改行と前後の空白は無視() {
        let mut en = locale("en-US");
        en.name = Some("Sample Addon".into());
        en.description = Some("\nLong text.\r\nSecond line.\n\n".into());
        en.homepage = Some("https://example.com/".into());
        let c = compare(&addon(vec![en]), &snapshot(), None, &RemoteDigests::new());
        assert!(c.is_match(), "{c:?}");
    }

    #[test]
    fn 違う欄だけを差分にする() {
        let mut ja = locale("ja");
        ja.name = Some("サンプル".into());
        ja.summary = Some("違う概要".into());
        let c = compare(&addon(vec![ja]), &snapshot(), None, &RemoteDigests::new());
        assert_eq!(field_diffs(&c), [("ja".to_string(), AmoField::Summary)]);
        assert_eq!(c.differences[0].expected, "違う概要");
        assert_eq!(c.differences[0].actual, "何かをします。");
    }

    #[test]
    fn markdownの欄だけは読み出し値を平文に戻して比べる() {
        let mut snapshot = snapshot();
        let mut set = |name: &str, description: &str| {
            snapshot.name.insert("en-US".into(), name.into());
            snapshot
                .description
                .insert("en-US".into(), description.into());
            snapshot.clone()
        };
        let mut en = locale("en-US");
        en.name = Some("A & B".into());
        en.description = Some("A & B".into());
        let expected = addon(vec![en]);
        let diff = |snapshot: &AddonSnapshot| {
            compare(&expected, snapshot, None, &RemoteDigests::new())
                .differences
                .into_iter()
                .map(|d| d.actual)
                .collect::<Vec<_>>()
        };
        assert!(diff(&set("A & B", "A &amp; B\r\n")).is_empty());
        // name は厳密に比べる。説明の差は平文で、平文に戻せなければ返ったまま示す
        assert_eq!(diff(&set("A &amp; B", "A &amp; C")), ["A &amp; B", "A & C"]);
        assert_eq!(
            diff(&set("A & B", "<b>A &amp; B</b>")),
            ["<b>A &amp; B</b>"]
        );
    }

    #[test]
    fn apiに無いロケールと値は空として差分にする() {
        let mut fr = locale("fr");
        fr.name = Some("Exemple".into());
        let mut ja = locale("ja");
        ja.description = Some("説明".into()); // API の ja の description は null
        ja.support_email = Some("a@example.com".into());
        let c = compare(
            &addon(vec![fr, ja]),
            &snapshot(),
            None,
            &RemoteDigests::new(),
        );
        assert_eq!(
            field_diffs(&c),
            [
                ("fr".to_string(), AmoField::Name),
                ("ja".to_string(), AmoField::Description),
                ("ja".to_string(), AmoField::SupportEmail),
            ]
        );
        assert_eq!(c.differences[0].actual, "");
    }

    #[test]
    fn ロケール名の大文字小文字は区別しない() {
        let mut en = locale("en-us");
        en.name = Some("Sample Addon".into());
        assert!(compare(&addon(vec![en]), &snapshot(), None, &RemoteDigests::new()).is_match());
    }

    #[test]
    fn 設定に書いていないロケールと欄は対象外() {
        // API には ja もあるが、設定は en-US の name だけ
        let mut en = locale("en-US");
        en.name = Some("Sample Addon".into());
        assert!(compare(&addon(vec![en]), &snapshot(), None, &RemoteDigests::new()).is_match());
    }

    #[test]
    fn プライバシーポリシーは規約の応答と比べる() {
        let policy = normalize_policy(&policy_json()).unwrap();
        let mut en = locale("en-US");
        en.privacy_policy = Some("We collect nothing.".into());
        let mut ja = locale("ja");
        ja.privacy_policy = Some("別の文".into());
        let c = compare(
            &addon(vec![en, ja]),
            &snapshot(),
            Some(&policy),
            &RemoteDigests::new(),
        );
        assert_eq!(
            field_diffs(&c),
            [("ja".to_string(), AmoField::PrivacyPolicy)]
        );
    }

    #[test]
    fn 規約の応答が無ければプライバシーポリシーは比較不能() {
        let mut en = locale("en-US");
        en.privacy_policy = Some("x".into());
        let c = compare(&addon(vec![en]), &snapshot(), None, &RemoteDigests::new());
        assert!(c.differences.is_empty());
        assert_eq!(c.incomparable.len(), 1);
        assert!(!c.is_match());
    }

    #[test]
    fn カテゴリとタグは順序を無視した集合で比べる() {
        let mut a = addon(vec![]);
        a.categories = Some(vec!["tabs".into(), "bookmarks".into()]);
        a.tags = Some(vec!["sync".into(), "notes".into()]);
        assert!(compare(&a, &snapshot(), None, &RemoteDigests::new()).is_match());
        a.categories = Some(vec!["bookmarks".into()]);
        a.tags = Some(vec!["notes".into(), "sync".into(), "extra".into()]);
        let c = compare(&a, &snapshot(), None, &RemoteDigests::new());
        let targets: Vec<_> = c.differences.iter().map(|d| d.target.clone()).collect();
        assert_eq!(targets, [Target::Categories, Target::Tags]);
        assert_eq!(c.differences[0].actual, "bookmarks, tabs");
    }

    fn shot(w: u32, h: u32, rgb: [u8; 3], caption: Option<AmoCaption>) -> ExpectedScreenshot {
        ExpectedScreenshot {
            image: image(w, h, rgb),
            caption,
        }
    }

    fn remote_for(snapshot: &AddonSnapshot, shots: &[&ExpectedScreenshot]) -> RemoteDigests {
        snapshot
            .previews
            .iter()
            .zip(shots)
            .map(|(p, s)| (p.image_url.clone(), Ok(s.image.digest.clone())))
            .collect()
    }

    #[test]
    fn スクリーンショットは寸法とダイジェストとキャプションで比べる() {
        let s = snapshot();
        // position 0 が id 11（キャプション無し）、position 1 が id 22（"Second"）
        let first = shot(1280, 800, [1, 2, 3], None);
        let second = shot(
            1280,
            800,
            [4, 5, 6],
            Some(AmoCaption::Localized(vec![(
                "en-US".into(),
                "Second".into(),
            )])),
        );
        let mut a = addon(vec![]);
        a.screenshots = Some(vec![first.clone(), second.clone()]);
        let remote = remote_for(&s, &[&first, &second]);
        assert!(compare(&a, &s, None, &remote).is_match());
        // 取るべき URL は寸法が一致した 2 枚
        assert_eq!(needed_image_urls(&a, &s).len(), 2);
    }

    #[test]
    fn 画素が違えば差分_寸法が違えば原本を取らずに差分() {
        let s = snapshot();
        let first = shot(1280, 800, [1, 2, 3], None);
        let wrong_size = shot(640, 400, [4, 5, 6], None);
        let mut a = addon(vec![]);
        a.screenshots = Some(vec![first.clone(), wrong_size]);
        let other_pixels = shot(1280, 800, [9, 9, 9], None);
        let remote = remote_for(&s, &[&other_pixels]);
        let c = compare(&a, &s, None, &remote);
        let parts: Vec<_> = c.differences.iter().map(|d| d.target.clone()).collect();
        assert_eq!(
            parts,
            [
                Target::Screenshot {
                    index: 0,
                    part: ScreenshotPart::Pixels
                },
                Target::Screenshot {
                    index: 1,
                    part: ScreenshotPart::Size
                },
            ]
        );
        assert_eq!(c.differences[1].expected, "640x400");
        assert_eq!(c.differences[1].actual, "1280x800");
        assert!(c.incomparable.is_empty());
        // 寸法の違う 2 枚目の原本は取らない
        assert_eq!(needed_image_urls(&a, &s).len(), 1);
    }

    #[test]
    fn 枚数の違いは差分_余った分は比べない() {
        let s = snapshot();
        let only = shot(1280, 800, [1, 2, 3], None);
        let mut a = addon(vec![]);
        a.screenshots = Some(vec![only.clone()]);
        let c = compare(&a, &s, None, &remote_for(&s, &[&only]));
        assert_eq!(c.differences.len(), 1);
        assert_eq!(c.differences[0].target, Target::ScreenshotCount);
        assert_eq!(
            (
                c.differences[0].expected.as_str(),
                c.differences[0].actual.as_str()
            ),
            ("1", "2")
        );
    }

    #[test]
    fn キャプションは文字列1つなら既定ロケールのもの() {
        let s = snapshot();
        let first = shot(
            1280,
            800,
            [1, 2, 3],
            Some(AmoCaption::Default("Hello".into())),
        );
        let second = shot(1280, 800, [4, 5, 6], None);
        let mut a = addon(vec![]);
        a.screenshots = Some(vec![first.clone(), second.clone()]);
        let c = compare(&a, &s, None, &remote_for(&s, &[&first, &second]));
        assert_eq!(c.differences.len(), 1);
        assert_eq!(
            c.differences[0].target,
            Target::Screenshot {
                index: 0,
                part: ScreenshotPart::Caption("en-US".into())
            }
        );
        assert_eq!(c.differences[0].actual, "");
    }

    #[test]
    fn 原本が取れなければ比較不能で一致扱いにしない() {
        let s = snapshot();
        let first = shot(1280, 800, [1, 2, 3], None);
        let second = shot(1280, 800, [4, 5, 6], None);
        let mut a = addon(vec![]);
        a.screenshots = Some(vec![first.clone(), second.clone()]);
        let mut remote = RemoteDigests::new();
        remote.insert(s.previews[0].image_url.clone(), Err("not a PNG".into()));
        // 2 枚目は未取得
        let c = compare(&a, &s, None, &remote);
        assert!(c.differences.is_empty());
        assert_eq!(c.incomparable.len(), 2);
        assert_eq!(c.incomparable[0].reason, "not a PNG");
        assert!(!c.is_match());
    }

    #[test]
    fn アイコンは原本のダイジェストで比べる() {
        let s = snapshot();
        let icon = image(128, 128, [7, 7, 7]);
        let mut a = addon(vec![]);
        a.icon = Some(icon.clone());
        let url = s.icon_url.clone().unwrap();
        let mut remote = RemoteDigests::new();
        remote.insert(url.clone(), Ok(icon.digest.clone()));
        assert!(compare(&a, &s, None, &remote).is_match());
        assert_eq!(needed_image_urls(&a, &s), std::slice::from_ref(&url));

        remote.insert(url.clone(), Ok("OTHER".into()));
        let c = compare(&a, &s, None, &remote);
        assert_eq!(c.differences[0].target, Target::Icon);

        remote.insert(url, Err("x".into()));
        let c = compare(&a, &s, None, &remote);
        assert!(c.differences.is_empty() && c.incomparable.len() == 1);
    }

    #[test]
    fn アイコンのurlが無ければ差分() {
        let mut j = addon_json();
        j.as_object_mut().unwrap().remove("icon_url");
        let s = normalize_addon(&j).unwrap();
        let mut a = addon(vec![]);
        a.icon = Some(image(128, 128, [7, 7, 7]));
        let c = compare(&a, &s, None, &RemoteDigests::new());
        assert_eq!(c.differences[0].target, Target::Icon);
        assert!(needed_image_urls(&a, &s).is_empty());
    }

    // ───────── compare_texts（欄ごとに自分の API の欄と比べる） ─────────

    fn field_diff(locale: &str, field: AmoField, expected: &str, actual: &str) -> Difference {
        Difference {
            target: Target::Field {
                locale: locale.to_string(),
                field,
            },
            expected: expected.to_string(),
            actual: actual.to_string(),
        }
    }

    /// 7 欄すべてに別々の値を持つ読み出し（`support_url`・`support_email` は実応答では null なので足す）
    fn snapshot_with_every_field() -> AddonSnapshot {
        let mut j = addon_json();
        j["support_url"] = serde_json::json!({ "url": { "en-US": "https://example.com/support" } });
        j["support_email"] = serde_json::json!({ "en-US": "support@example.com" });
        normalize_addon(&j).unwrap()
    }

    fn en_with_every_field(values: [&str; 7]) -> ExpectedAddon {
        let mut en = locale("en-US");
        en.name = Some(values[0].into());
        en.summary = Some(values[1].into());
        en.description = Some(values[2].into());
        en.homepage = Some(values[3].into());
        en.support_url = Some(values[4].into());
        en.support_email = Some(values[5].into());
        en.privacy_policy = Some(values[6].into());
        addon(vec![en])
    }

    #[test]
    fn 七欄すべてが自分のapiの欄と一致すれば差分なし() {
        let policy = normalize_policy(&policy_json()).unwrap();
        let a = en_with_every_field([
            "Sample Addon",
            "Does a thing.",
            "Long text.\nSecond line.",
            "https://example.com/",
            "https://example.com/support",
            "support@example.com",
            "We collect nothing.",
        ]);
        let c = compare(
            &a,
            &snapshot_with_every_field(),
            Some(&policy),
            &RemoteDigests::new(),
        );
        assert_eq!(c, Comparison::default());
    }

    #[test]
    fn 七欄すべてが違えば欄の固定順に自分のapiの値と並べて差分にする() {
        let policy = normalize_policy(&policy_json()).unwrap();
        let a = en_with_every_field([
            "n",
            "s",
            "d",
            "https://h",
            "https://u",
            "e@example.com",
            "p",
        ]);
        let c = compare(
            &a,
            &snapshot_with_every_field(),
            Some(&policy),
            &RemoteDigests::new(),
        );
        assert_eq!(
            c.differences,
            vec![
                field_diff("en-US", AmoField::Name, "n", "Sample Addon"),
                field_diff("en-US", AmoField::Summary, "s", "Does a thing."),
                field_diff(
                    "en-US",
                    AmoField::Description,
                    "d",
                    "Long text.\nSecond line."
                ),
                field_diff(
                    "en-US",
                    AmoField::Homepage,
                    "https://h",
                    "https://example.com/"
                ),
                field_diff(
                    "en-US",
                    AmoField::SupportUrl,
                    "https://u",
                    "https://example.com/support"
                ),
                field_diff(
                    "en-US",
                    AmoField::SupportEmail,
                    "e@example.com",
                    "support@example.com"
                ),
                field_diff("en-US", AmoField::PrivacyPolicy, "p", "We collect nothing."),
            ]
        );
        assert_eq!(c.incomparable, vec![]);
    }

    #[test]
    fn 差分はロケールの設定順に並ぶ() {
        let mut ja = locale("ja");
        ja.name = Some("違う".into());
        let mut en = locale("en-US");
        en.name = Some("Other".into());
        let c = compare(
            &addon(vec![ja, en]),
            &snapshot(),
            None,
            &RemoteDigests::new(),
        );
        assert_eq!(
            c.differences,
            vec![
                field_diff("ja", AmoField::Name, "違う", "サンプル"),
                field_diff("en-US", AmoField::Name, "Other", "Sample Addon"),
            ]
        );
    }

    #[test]
    fn 規約の応答が無いプライバシーポリシーは理由つきで比較不能_他の欄は比べる() {
        let mut en = locale("en-US");
        en.name = Some("Other".into());
        en.privacy_policy = Some("x".into());
        let c = compare(&addon(vec![en]), &snapshot(), None, &RemoteDigests::new());
        assert_eq!(
            c.differences,
            vec![field_diff("en-US", AmoField::Name, "Other", "Sample Addon")]
        );
        assert_eq!(
            c.incomparable,
            vec![NotComparable {
                target: Target::Field {
                    locale: "en-US".into(),
                    field: AmoField::PrivacyPolicy
                },
                reason: "eula_policy response was not read".into(),
            }]
        );
    }

    // ───────── compare_screenshots ─────────

    fn pixels_at(index: usize) -> Target {
        Target::Screenshot {
            index,
            part: ScreenshotPart::Pixels,
        }
    }

    fn caption_at(index: usize, code: &str) -> Target {
        Target::Screenshot {
            index,
            part: ScreenshotPart::Caption(code.into()),
        }
    }

    #[test]
    fn 設定が多ければ枚数の差分にし_対になる分だけ比べる() {
        let s = snapshot();
        let first = shot(1280, 800, [1, 2, 3], None);
        let second = shot(1280, 800, [4, 5, 6], None);
        let third = shot(1280, 800, [7, 8, 9], None);
        let mut a = addon(vec![]);
        a.screenshots = Some(vec![first.clone(), second.clone(), third]);
        let c = compare(&a, &s, None, &remote_for(&s, &[&first, &second]));
        assert_eq!(
            c.differences,
            vec![Difference {
                target: Target::ScreenshotCount,
                expected: "3".into(),
                actual: "2".into(),
            }]
        );
        assert_eq!(c.incomparable, vec![]);
    }

    #[test]
    fn 原本が取れない画像と未取得の画像は理由つきで比較不能() {
        let s = snapshot();
        let first = shot(1280, 800, [1, 2, 3], None);
        let second = shot(1280, 800, [4, 5, 6], None);
        let mut a = addon(vec![]);
        a.screenshots = Some(vec![first, second]);
        let mut remote = RemoteDigests::new();
        remote.insert(s.previews[0].image_url.clone(), Err("not a PNG".into()));
        let c = compare(&a, &s, None, &remote);
        assert_eq!(c.differences, vec![]);
        assert_eq!(
            c.incomparable,
            vec![
                NotComparable {
                    target: pixels_at(0),
                    reason: "not a PNG".into(),
                },
                NotComparable {
                    target: pixels_at(1),
                    reason: "remote image was not fetched".into(),
                },
            ]
        );
    }

    #[test]
    fn 寸法が違う画像もキャプションは比べる() {
        let s = snapshot();
        let first = shot(1280, 800, [1, 2, 3], None);
        let wrong_size = shot(
            640,
            400,
            [4, 5, 6],
            Some(AmoCaption::Localized(vec![(
                "en-US".into(),
                "Other".into(),
            )])),
        );
        let mut a = addon(vec![]);
        a.screenshots = Some(vec![first.clone(), wrong_size]);
        let c = compare(&a, &s, None, &remote_for(&s, &[&first]));
        assert_eq!(
            c.differences,
            vec![
                Difference {
                    target: Target::Screenshot {
                        index: 1,
                        part: ScreenshotPart::Size
                    },
                    expected: "640x400".into(),
                    actual: "1280x800".into(),
                },
                Difference {
                    target: caption_at(1, "en-US"),
                    expected: "Other".into(),
                    actual: "Second".into(),
                },
            ]
        );
    }

    #[test]
    fn キャプションのロケール名は大文字小文字を区別せず_改行と前後の空白も揃える() {
        let s = snapshot();
        let first = shot(1280, 800, [1, 2, 3], None);
        let second = shot(
            1280,
            800,
            [4, 5, 6],
            Some(AmoCaption::Localized(vec![(
                "EN-us".into(),
                "\r\nSecond \r\n".into(),
            )])),
        );
        let mut a = addon(vec![]);
        a.screenshots = Some(vec![first.clone(), second.clone()]);
        let c = compare(&a, &s, None, &remote_for(&s, &[&first, &second]));
        assert_eq!(c, Comparison::default());
    }

    #[test]
    fn 複数ロケールのキャプションは書いた順に比べ_違うものだけ差分() {
        let s = snapshot();
        let first = shot(1280, 800, [1, 2, 3], None);
        let second = shot(
            1280,
            800,
            [4, 5, 6],
            Some(AmoCaption::Localized(vec![
                ("ja".into(), "二枚目".into()),
                ("en-US".into(), "Second".into()),
                ("fr".into(), "Deuxième".into()),
            ])),
        );
        let mut a = addon(vec![]);
        a.screenshots = Some(vec![first.clone(), second.clone()]);
        let c = compare(&a, &s, None, &remote_for(&s, &[&first, &second]));
        assert_eq!(
            c.differences,
            vec![
                Difference {
                    target: caption_at(1, "ja"),
                    expected: "二枚目".into(),
                    actual: String::new(),
                },
                Difference {
                    target: caption_at(1, "fr"),
                    expected: "Deuxième".into(),
                    actual: String::new(),
                },
            ]
        );
    }

    // ───────── needed_image_urls ─────────

    const URL_11: &str = "https://addons.example.test/user-media/previews/full/11.png";
    const URL_22: &str = "https://addons.example.test/user-media/previews/full/22.png";
    const URL_ICON: &str = "https://addons.example.test/user-media/addon_icons/123/123456-64.png";

    #[test]
    fn 画像を何も書いていなければ原本は要らない() {
        assert_eq!(
            needed_image_urls(&addon(vec![]), &snapshot()),
            Vec::<String>::new()
        );
    }

    #[test]
    fn スクリーンショットの原本はプレビューの並びで_そのあとにアイコン() {
        let mut a = addon(vec![]);
        a.screenshots = Some(vec![
            shot(1280, 800, [1, 2, 3], None),
            shot(1280, 800, [4, 5, 6], None),
        ]);
        a.icon = Some(image(128, 128, [7, 7, 7]));
        assert_eq!(
            needed_image_urls(&a, &snapshot()),
            vec![URL_11.to_string(), URL_22.to_string(), URL_ICON.to_string()]
        );
    }

    #[test]
    fn アイコンを書いていなければ_apiにアイコンのurlがあっても原本は要らない() {
        let mut a = addon(vec![]);
        a.screenshots = Some(vec![shot(1280, 800, [1, 2, 3], None)]);
        assert_eq!(needed_image_urls(&a, &snapshot()), vec![URL_11.to_string()]);
    }

    #[test]
    fn 設定が多くても原本が要るのはプレビューと対になる分だけ() {
        let mut a = addon(vec![]);
        a.screenshots = Some(vec![
            shot(1280, 800, [1, 2, 3], None),
            shot(1280, 800, [4, 5, 6], None),
            shot(1280, 800, [7, 8, 9], None),
        ]);
        assert_eq!(
            needed_image_urls(&a, &snapshot()),
            vec![URL_11.to_string(), URL_22.to_string()]
        );
    }
}
