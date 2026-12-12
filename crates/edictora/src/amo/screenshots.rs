//! スクリーンショット（プレビュー）の書き込み計画（純粋関数。通信・ファイルの読み込みはしない）。
//!
//! 正本（期待値）の並びを作るために、既存のプレビューを**再利用できるものは再利用し**、足りない分だけ作り、
//! 使わなくなった分だけ消す。作成 → 位置・キャプションの PATCH → 削除の順で実行する（作成に失敗したら既存を消さない）。
//!
//! - 再利用できるのは、寸法と画素ダイジェストが正本と一致するプレビュー（取得できない・デコードできない原本は再利用しない）。
//!   同じ位置のプレビューを先に当て、無ければ位置の違う一致を使う（並べ替えや途中の 1 枚の削除で作り直さないため）。
//! - 再利用するプレビューのキャプションは、**差のあるロケールだけ**を送る。作成するプレビューのキャプションは、
//!   正本のすべてのロケールを送る（作成の要求ではキャプションを送れないので、直後の PATCH で送る）。
//! - 位置（`position`）は実行時に決める（作成の応答で位置が分かるため）。ここでは並びだけを決める。

use std::collections::HashSet;
use std::path::PathBuf;

use super::compare::{RemoteDigests, caption_texts, lookup, normalize_text};
use super::expected::ExpectedScreenshot;
use super::snapshot::{AddonSnapshot, PreviewSnapshot};

/// 期待する並びの 1 枚分
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotPlan {
    /// 既存のプレビューを使う。`captions` は PATCH で送るもの（ロケール → 正本の文字列。差のあるロケールだけ）
    Reuse {
        preview_id: u64,
        captions: Vec<(String, String)>,
    },
    /// 新しく作る。`captions` は作成の後の PATCH で送るもの（正本のすべてのロケール）
    Create {
        file: PathBuf,
        captions: Vec<(String, String)>,
    },
}

/// 書き込み計画
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenshotPlan {
    /// 期待する並び（先頭が position の最小）
    pub slots: Vec<SlotPlan>,
    /// 使わなくなったプレビューの id（昇順の並びで）
    pub deletes: Vec<u64>,
}

impl ScreenshotPlan {
    /// 新しく作る枚数
    pub fn create_count(&self) -> usize {
        self.slots
            .iter()
            .filter(|s| matches!(s, SlotPlan::Create { .. }))
            .count()
    }

    /// キャプションを送る枚数（位置の PATCH は実行時に決まるので含めない）
    pub fn caption_patch_count(&self) -> usize {
        self.slots
            .iter()
            .filter(|s| match s {
                SlotPlan::Reuse { captions, .. } | SlotPlan::Create { captions, .. } => {
                    !captions.is_empty()
                }
            })
            .count()
    }

    /// 現状と同じ並び・同じキャプションで、作る・消すものが無い（何も書かなくてよい）
    pub fn is_noop(&self, snapshot: &AddonSnapshot) -> bool {
        self.deletes.is_empty()
            && self.slots.len() == snapshot.previews.len()
            && self
                .slots
                .iter()
                .zip(&snapshot.previews)
                .all(|(slot, preview)| {
                    matches!(slot, SlotPlan::Reuse { preview_id, captions }
                        if *preview_id == preview.id && captions.is_empty())
                })
    }
}

/// 計画を立てる。`remote` は各プレビューの `image_url` → 画素ダイジェスト（取得・デコードに失敗したものは Err）
pub fn plan(
    expected: &[ExpectedScreenshot],
    snapshot: &AddonSnapshot,
    remote: &RemoteDigests,
) -> ScreenshotPlan {
    let mut used: HashSet<u64> = HashSet::new();
    let mut slots = Vec::with_capacity(expected.len());
    for (index, shot) in expected.iter().enumerate() {
        let matches = |p: &PreviewSnapshot| {
            !used.contains(&p.id)
                && (p.width, p.height) == (shot.image.width, shot.image.height)
                && matches!(remote.get(&p.image_url), Some(Ok(d)) if *d == shot.image.digest)
        };
        // 同じ位置（並びの順）のものを先に、無ければ未使用の一致の先頭
        let found = snapshot
            .previews
            .get(index)
            .filter(|p| matches(p))
            .or_else(|| snapshot.previews.iter().find(|p| matches(p)));
        let all_captions = shot
            .caption
            .as_ref()
            .map(|c| caption_texts(c, &snapshot.default_locale))
            .unwrap_or_default();
        match found {
            Some(preview) => {
                used.insert(preview.id);
                let captions = all_captions
                    .into_iter()
                    .filter(|(code, text)| {
                        normalize_text(text)
                            != normalize_text(lookup(&preview.caption, code).unwrap_or_default())
                    })
                    .collect();
                slots.push(SlotPlan::Reuse {
                    preview_id: preview.id,
                    captions,
                });
            }
            None => slots.push(SlotPlan::Create {
                file: shot.image.path.clone(),
                captions: all_captions,
            }),
        }
    }
    let deletes = snapshot
        .previews
        .iter()
        .filter(|p| !used.contains(&p.id))
        .map(|p| p.id)
        .collect();
    ScreenshotPlan { slots, deletes }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::amo::expected::ExpectedImage;
    use crate::amo::snapshot::fixtures::addon_json;
    use crate::amo::snapshot::normalize_addon;
    use crate::config::amo::AmoCaption;
    use serde_json::json;
    use std::path::PathBuf;

    fn shot(digest: &str, caption: Option<AmoCaption>) -> ExpectedScreenshot {
        ExpectedScreenshot {
            image: ExpectedImage {
                path: PathBuf::from(format!("{digest}.png")),
                width: 1280,
                height: 800,
                digest: digest.to_string(),
            },
            caption,
        }
    }

    /// 既存の 2 枚（id 11 が position 0・キャプション無し、id 22 が position 1・en-US "Second"）
    fn snapshot() -> AddonSnapshot {
        normalize_addon(&addon_json()).unwrap()
    }

    fn remote(pairs: &[(&str, &str)]) -> RemoteDigests {
        pairs
            .iter()
            .map(|(url, d)| (url.to_string(), Ok(d.to_string())))
            .collect()
    }

    const URL_11: &str = "https://addons.example.test/user-media/previews/full/11.png";
    const URL_22: &str = "https://addons.example.test/user-media/previews/full/22.png";

    #[test]
    fn 同じなら何もしない() {
        let s = snapshot();
        let expected = [
            shot("A", None),
            shot("B", Some(AmoCaption::Default("Second".into()))),
        ];
        let p = plan(&expected, &s, &remote(&[(URL_11, "A"), (URL_22, "B")]));
        assert!(p.is_noop(&s), "{p:?}");
        assert_eq!(p.create_count(), 0);
        assert_eq!(p.caption_patch_count(), 0);
    }

    #[test]
    fn 並べ替えは作り直さず再利用する() {
        let s = snapshot();
        let expected = [shot("B", None), shot("A", None)];
        let p = plan(&expected, &s, &remote(&[(URL_11, "A"), (URL_22, "B")]));
        assert_eq!(
            p.slots
                .iter()
                .map(|s| match s {
                    SlotPlan::Reuse { preview_id, .. } => *preview_id,
                    SlotPlan::Create { .. } => 0,
                })
                .collect::<Vec<_>>(),
            [22, 11]
        );
        assert!(p.deletes.is_empty());
        assert!(!p.is_noop(&s));
    }

    #[test]
    fn 一致しない分は作り足りない分だけ消す() {
        let s = snapshot();
        let expected = [shot("A", None), shot("NEW", None), shot("NEW2", None)];
        let p = plan(&expected, &s, &remote(&[(URL_11, "A"), (URL_22, "B")]));
        assert_eq!(p.create_count(), 2);
        assert_eq!(p.deletes, [22]);
        assert!(matches!(p.slots[0], SlotPlan::Reuse { preview_id: 11, .. }));
    }

    #[test]
    fn 原本が取れないプレビューは再利用せず作り直す() {
        let s = snapshot();
        let mut r = remote(&[(URL_22, "B")]);
        r.insert(URL_11.to_string(), Err("cannot decode".to_string()));
        let p = plan(&[shot("A", None), shot("B", None)], &s, &r);
        assert_eq!(p.create_count(), 1);
        assert_eq!(p.deletes, [11]);
    }

    #[test]
    fn キャプションは再利用では差のあるロケールだけ_作成では全部() {
        let s = snapshot();
        let caption = AmoCaption::Localized(vec![
            ("en-US".into(), "Second".into()),
            ("ja".into(), "二枚目".into()),
        ]);
        let p = plan(
            &[shot("B", Some(caption.clone())), shot("NEW", Some(caption))],
            &s,
            &remote(&[(URL_11, "A"), (URL_22, "B")]),
        );
        assert_eq!(
            p.slots[0],
            SlotPlan::Reuse {
                preview_id: 22,
                captions: vec![("ja".into(), "二枚目".into())]
            }
        );
        let SlotPlan::Create { captions, .. } = &p.slots[1] else {
            panic!("作成のはず");
        };
        assert_eq!(captions.len(), 2);
        assert_eq!(p.deletes, [11]);
    }

    #[test]
    fn 寸法が違えば画素が同じでも再利用しない() {
        let mut j = addon_json();
        j["previews"][0]["image_size"] = json!([640, 400]);
        let s = normalize_addon(&j).unwrap();
        // position 0 の id 11 は 640x400 に変えた（j の previews[0] は position 1 の id 22）
        let p = plan(
            &[shot("A", None), shot("B", None)],
            &s,
            &remote(&[(URL_11, "A"), (URL_22, "B")]),
        );
        assert_eq!(p.create_count(), 1);
    }

    #[test]
    fn 既定ロケールの文字列のキャプションは既定ロケールに送る() {
        let s = snapshot();
        let p = plan(
            &[shot("NEW", Some(AmoCaption::Default("Hello".into())))],
            &s,
            &RemoteDigests::new(),
        );
        let SlotPlan::Create { captions, .. } = &p.slots[0] else {
            panic!("作成のはず");
        };
        assert_eq!(captions, &[("en-US".to_string(), "Hello".to_string())]);
        assert_eq!(p.deletes, [11, 22]);
    }
}
