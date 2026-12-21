//! 「配布」タブの公開設定（公開・限定公開・非公開）の値と比較。
//!
//! 正本にできるのは公開と限定公開だけ（非公開は読み取るが、設定には書けない）。料金と販売地域は扱わない。

use crate::listing::{ComparisonStatus, ExpectedItem};
use crate::{tr, trs};

/// 公開設定
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    /// 公開
    Public,
    /// 限定公開
    Unlisted,
    /// 非公開（現在値としてだけ現れる）
    Private,
}

impl Visibility {
    /// 設定の値（`public`・`unlisted`）と表示に使うキー
    pub fn key(self) -> &'static str {
        match self {
            Visibility::Public => "public",
            Visibility::Unlisted => "unlisted",
            Visibility::Private => "private",
        }
    }

    /// 設定の値を解釈する。`private` を含む他の値は None
    pub fn parse_config(value: &str) -> Option<Visibility> {
        [Visibility::Public, Visibility::Unlisted]
            .into_iter()
            .find(|v| v.key() == value)
    }
}

/// 「配布」タブから読み出したアイテム 1 件の現在値
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DistributionSnapshot {
    pub item_id: String,
    /// ステータス表示（読めなければ None）
    pub status_text: Option<String>,
    /// 公開設定の現在値（読めなければ None）
    pub visibility: Option<Visibility>,
    /// 読み出し失敗の理由（成功なら None）
    pub error: Option<String>,
}

/// 公開設定の比較結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibilityComparison {
    /// 正本の値
    pub expected: Visibility,
    /// 現在値（読めなければ None）
    pub current: Option<Visibility>,
    pub status: ComparisonStatus,
    /// 読み出しに失敗した理由
    pub error: Option<String>,
}

/// 正本の公開設定と現在値を比べる。正本に公開設定が無ければ None。
/// 読み出し失敗は「エラー」、読み出しが無ければ「未取得」
pub fn compare(
    expected: &ExpectedItem,
    snapshot: Option<&DistributionSnapshot>,
) -> Option<VisibilityComparison> {
    let want = expected.visibility?;
    let current = snapshot.and_then(|s| s.visibility);
    let error = snapshot.and_then(|s| s.error.clone());
    let status = match (&error, current) {
        (Some(_), _) => ComparisonStatus::Error,
        (None, None) => ComparisonStatus::NotFetched,
        (None, Some(value)) if value == want => ComparisonStatus::Match,
        (None, Some(_)) => ComparisonStatus::Different,
    };
    Some(VisibilityComparison {
        expected: want,
        current,
        status,
        error,
    })
}

/// 比較結果 1 行の説明（表示言語に合わせる。末尾に改行）
pub fn describe(row: &VisibilityComparison) -> String {
    match row.status {
        ComparisonStatus::Match => format!(
            "{}\n",
            tr!("distribution.row_match", value = row.expected.key())
        ),
        ComparisonStatus::NotFetched => {
            format!("{}\n", trs!("distribution.row_not_fetched"))
        }
        ComparisonStatus::Error => format!(
            "{}\n",
            tr!(
                "distribution.row_error",
                error = row.error.as_deref().unwrap_or("")
            )
        ),
        ComparisonStatus::Different => format!(
            "{}\n- {}\n+ {}\n",
            trs!("distribution.row_different"),
            row.current.map(Visibility::key).unwrap_or(""),
            row.expected.key()
        ),
    }
}
