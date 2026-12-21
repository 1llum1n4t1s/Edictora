//! 書き込み可否の判定（確認済みの状態の許可リスト以外はすべて止める。`dashboard/write_gate.rs` と同じ考え方）。
//!
//! 許す状態は定数にまとめてあり、実 API で確かめた状態が増えたらここだけを直す。

use super::snapshot::AddonSnapshot;

/// 書き込みを許すアドオンの種類
pub const WRITABLE_TYPES: &[&str] = &["extension"];

/// 書き込みを許す審査の状態（`status`）。公開済み（`public`）と、未公開の審査待ち（`nominated`）・未完成
/// （`incomplete`）。後の 2 つは、新規作成の直後の掲載情報の書き込みと、審査前の修正を通すため。
/// 拒否・無効化・削除などは止める
pub const WRITABLE_STATUSES: &[&str] = &["public", "nominated", "incomplete"];

/// 書き込みを止める理由
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteBlock {
    /// 許可リストにない種類（テーマ・辞書など）
    UnsupportedType(String),
    /// 開発者が無効にしている（`is_disabled`）
    Disabled,
    /// 許可リストにない状態
    UnsupportedStatus(String),
}

/// 書き込みを止める理由をすべて返す（空なら書き込める）。順序は種類 → 無効 → 状態
pub fn write_blocks(snapshot: &AddonSnapshot) -> Vec<WriteBlock> {
    let mut blocks = Vec::new();
    if !WRITABLE_TYPES.contains(&snapshot.addon_type.as_str()) {
        blocks.push(WriteBlock::UnsupportedType(snapshot.addon_type.clone()));
    }
    if snapshot.is_disabled {
        blocks.push(WriteBlock::Disabled);
    }
    if !WRITABLE_STATUSES.contains(&snapshot.status.as_str()) {
        blocks.push(WriteBlock::UnsupportedStatus(snapshot.status.clone()));
    }
    blocks
}

/// 書き込める状態か
pub fn is_writable(snapshot: &AddonSnapshot) -> bool {
    write_blocks(snapshot).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::amo::snapshot::fixtures::addon_json;
    use crate::amo::snapshot::normalize_addon;
    use serde_json::json;

    fn snapshot(addon_type: &str, status: &str, disabled: bool) -> AddonSnapshot {
        let mut j = addon_json();
        j["type"] = json!(addon_type);
        j["status"] = json!(status);
        j["is_disabled"] = json!(disabled);
        normalize_addon(&j).unwrap()
    }

    #[test]
    fn 公開済みの拡張機能で有効なら書ける() {
        let s = snapshot("extension", "public", false);
        assert!(is_writable(&s));
        assert!(write_blocks(&s).is_empty());
    }

    #[test]
    fn 許可していない状態はすべて止める() {
        for status in [
            "rejected", "disabled", "deleted", "unlisted", "approved", "",
        ] {
            assert_eq!(
                write_blocks(&snapshot("extension", status, false)),
                [WriteBlock::UnsupportedStatus(status.to_string())],
                "{status:?}"
            );
        }
    }

    #[test]
    fn 無効にしているアドオンは止める() {
        assert_eq!(
            write_blocks(&snapshot("extension", "public", true)),
            [WriteBlock::Disabled]
        );
    }

    #[test]
    fn 拡張機能以外の種類は止める() {
        for kind in ["statictheme", "dictionary", "language", "search"] {
            assert_eq!(
                write_blocks(&snapshot(kind, "public", false)),
                [WriteBlock::UnsupportedType(kind.to_string())],
                "{kind}"
            );
        }
    }

    #[test]
    fn 理由が重なればすべて返す() {
        assert_eq!(
            write_blocks(&snapshot("statictheme", "disabled", true)),
            [
                WriteBlock::UnsupportedType("statictheme".into()),
                WriteBlock::Disabled,
                WriteBlock::UnsupportedStatus("disabled".into()),
            ]
        );
    }
}
