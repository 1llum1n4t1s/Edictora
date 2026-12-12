//! Chrome Web Store API の要求（クエリ文字列・JSON 本文）の組み立て（純粋関数。通信しない）。
//!
//! 移植元は KG.cws-mcp の `buildReviewsQuery`・`buildMetricsQuery`・`buildPublishBody`・`buildRollbackBody`。
//! - **指定された値だけを送る。** 省略した値は CWS 側の既定に任せる（`false` を明示して送って既定を上書きしない）。
//! - metrics・dimensions は繰り返しのパラメータで、値ごとに 1 つずつ付ける（カンマで結合しない）。
//! - timeSpec は `timeSpec.firstDate.year` のように平坦化されるので、`YYYY-MM-DD` を年月日に分解して付ける。
//! - クエリの値は百分率符号化する（利用者の文字列でパラメータを増やせないように）。

use serde_json::{Map, Value, json};

use crate::util::{civil_from_days, days_from_civil, escape_data_string};

/// `queryMetrics` が受け付ける指標
pub const METRICS: [&str; 7] = [
    "installs",
    "installs-7d",
    "uninstalls",
    "users",
    "users-7d",
    "impressions",
    "page-views",
];

/// `queryMetrics` が受け付ける次元
pub const DIMENSIONS: [&str; 12] = [
    "os",
    "app-version",
    "country",
    "install-source",
    "install-type",
    "language",
    "enabled",
    "utm-campaign",
    "utm-content",
    "utm-medium",
    "utm-source",
    "utm-term",
];

/// 実在する日付（`YYYY-MM-DD`）を (年, 月, 日) にする。形式の誤り・存在しない日付は None
pub fn parse_date(text: &str) -> Option<(i32, u32, u32)> {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let digits = |range: std::ops::Range<usize>| -> Option<u32> {
        let part = &text[range];
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())
            .flatten()
    };
    let (y, m, d) = (digits(0..4)?, digits(5..7)?, digits(8..10)?);
    let year = i32::try_from(y).ok()?;
    // 暦に往復して、2 月 30 日のような存在しない日付を除く
    let round_trip = civil_from_days(days_from_civil(year, m, d));
    ((1..=12).contains(&m) && round_trip == (year, m, d)).then_some((year, m, d))
}

/// `fetchReviews` の引数
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReviewsQuery {
    pub page_size: Option<u32>,
    pub page_token: Option<String>,
    pub order_by: Option<String>,
    pub filter: Option<String>,
}

fn push_pair(parts: &mut Vec<String>, key: &str, value: &str) {
    parts.push(format!("{key}={}", escape_data_string(value)));
}

impl ReviewsQuery {
    /// クエリ文字列（`?` なし。引数が無ければ空）
    pub fn to_query(&self) -> String {
        let mut parts = Vec::new();
        if let Some(n) = self.page_size {
            push_pair(&mut parts, "pageSize", &n.to_string());
        }
        if let Some(v) = &self.page_token {
            push_pair(&mut parts, "pageToken", v);
        }
        if let Some(v) = &self.order_by {
            push_pair(&mut parts, "orderBy", v);
        }
        if let Some(v) = &self.filter {
            push_pair(&mut parts, "filter", v);
        }
        parts.join("&")
    }
}

/// `queryMetrics` の引数
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MetricsQuery {
    pub metrics: Vec<String>,
    pub dimension: Option<String>,
    /// `YYYY-MM-DD`（検査済み）
    pub first_date: Option<String>,
    pub last_date: Option<String>,
    pub page_size: Option<u32>,
    pub page_token: Option<String>,
}

impl MetricsQuery {
    /// クエリ文字列（`?` なし）
    pub fn to_query(&self) -> String {
        let mut parts = Vec::new();
        for metric in &self.metrics {
            push_pair(&mut parts, "metrics", metric);
        }
        if let Some(d) = &self.dimension {
            push_pair(&mut parts, "dimensions", d);
        }
        for (name, value) in [
            ("firstDate", &self.first_date),
            ("lastDate", &self.last_date),
        ] {
            if let Some((y, m, d)) = value.as_deref().and_then(parse_date) {
                push_pair(&mut parts, &format!("timeSpec.{name}.year"), &y.to_string());
                push_pair(
                    &mut parts,
                    &format!("timeSpec.{name}.month"),
                    &m.to_string(),
                );
                push_pair(&mut parts, &format!("timeSpec.{name}.day"), &d.to_string());
            }
        }
        if let Some(n) = self.page_size {
            push_pair(&mut parts, "pageSize", &n.to_string());
        }
        if let Some(v) = &self.page_token {
            push_pair(&mut parts, "pageToken", v);
        }
        parts.join("&")
    }
}

/// `publish` の引数
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PublishOptions {
    /// 審査通過後に自動公開せず、手動公開を待つ（STAGED_PUBLISH）
    pub staged: bool,
    /// 段階配信の初期割合（0-100）
    pub deploy_percentage: Option<u8>,
    /// 条件を満たせば審査を省く
    pub skip_review: bool,
    /// 警告があれば公開を止める
    pub block_on_warnings: bool,
}

impl PublishOptions {
    /// 本文の JSON。指定された値だけを入れる。何も指定が無ければ None（本文も Content-Type も付けない）
    pub fn to_body(&self) -> Option<String> {
        let mut body = Map::new();
        if self.staged {
            body.insert("publishType".into(), json!("STAGED_PUBLISH"));
        }
        if let Some(p) = self.deploy_percentage {
            body.insert("deployInfos".into(), json!([{ "deployPercentage": p }]));
        }
        if self.skip_review {
            body.insert("skipReview".into(), json!(true));
        }
        if self.block_on_warnings {
            body.insert("blockOnWarnings".into(), json!(true));
        }
        (!body.is_empty()).then(|| Value::Object(body).to_string())
    }
}

/// `rollback` の引数
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollbackOptions {
    pub new_version: String,
    pub reason: String,
    pub target_version: Option<String>,
    /// 検証だけ（実際には戻さない）
    pub validate_only: bool,
}

impl RollbackOptions {
    /// 本文の JSON。`targetCrxVersion`・`validateOnly` は指定時だけ入れる
    pub fn to_body(&self) -> String {
        let mut body = Map::new();
        body.insert("newVersion".into(), json!(self.new_version));
        body.insert("rollbackReason".into(), json!(self.reason));
        if let Some(v) = &self.target_version {
            body.insert("targetCrxVersion".into(), json!(v));
        }
        if self.validate_only {
            body.insert("validateOnly".into(), json!(true));
        }
        Value::Object(body).to_string()
    }
}

/// `setPublishedDeployPercentage` の本文
pub fn deploy_percentage_body(percent: u8) -> String {
    json!({ "deployPercentage": percent }).to_string()
}
