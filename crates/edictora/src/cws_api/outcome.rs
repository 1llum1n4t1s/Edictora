//! Chrome Web Store API の応答の判定（純粋関数。通信しない）。
//!
//! 移植元は KG.cws-mcp の `formatUploadResponse`（upload の成否判定）・`summarizeStatus`（status の要約）・
//! `interpretCwsError`（エラーの助言）。
//!
//! 守ること:
//! - **HTTP が成功でも、ZIP の処理が終わったとは限らない。** upload は `uploadState` と `itemError` で判定し、
//!   SUCCEEDED（互換で SUCCESS）以外は成功にしない。処理中・判定不能は「結果不明」（終了コード 6）として、
//!   publish に進ませない・再アップロードさせない。
//! - status の `lastAsyncUploadState` は「24 時間以内で最新の非同期アップロード」でしかなく、特定の ZIP を
//!   指せない（別のアップロードがあれば食い違う）。要約はこの前提を呼び出し側が伝える。
//! - 要約は「Issues なし＝承認」と誤読されないよう、拒否理由を取り出せなかったときも明示する。

use serde_json::Value;

use crate::{tr, trs};

/// upload の結果の分類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadOutcome {
    /// 処理が完了した（2xx・itemError なし・uploadState が SUCCEEDED / SUCCESS）
    Succeeded,
    /// 失敗が確定した（HTTP エラー・FAILED・NOT_FOUND・itemError あり）。publish に進まない（終了コード 1）
    Failed,
    /// まだ処理中（IN_PROGRESS・PROCESSING・UPLOAD_IN_PROGRESS）。終了コード 6
    Processing,
    /// 完了を確認できない（uploadState が無い・知らない値・解釈できない応答）。終了コード 6
    Unconfirmed,
}

/// 応答本文の JSON オブジェクト（オブジェクトでなければ None）
fn json_object(body: &str) -> Option<serde_json::Map<String, Value>> {
    match serde_json::from_str::<Value>(body) {
        Ok(Value::Object(map)) => Some(map),
        _ => None,
    }
}

/// 応答の `uploadState`（文字列のときだけ）
pub fn upload_state_of(body: &str) -> Option<String> {
    json_object(body)?
        .get("uploadState")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// upload の応答を分類する。2xx 以外は失敗（応答を受け取っているので確定）
pub fn classify_upload(status: u16, body: &str) -> UploadOutcome {
    // 5xx はサーバー側で処理済みかもしれないので、失敗と決めつけず「未確認」にする（再アップロードさせない）
    if status >= 500 {
        return UploadOutcome::Unconfirmed;
    }
    if !(200..300).contains(&status) {
        return UploadOutcome::Failed;
    }
    let object = json_object(body);
    let state = object
        .as_ref()
        .and_then(|o| o.get("uploadState"))
        .and_then(Value::as_str);
    // itemError は null と空の配列だけを「無い」とみなす（ほかの形は失敗として扱い、publish に進ませない）
    let has_item_error = match object.as_ref().and_then(|o| o.get("itemError")) {
        None | Some(Value::Null) => false,
        Some(Value::Array(a)) => !a.is_empty(),
        Some(_) => true,
    };
    if has_item_error || matches!(state, Some("FAILED" | "NOT_FOUND")) {
        return UploadOutcome::Failed;
    }
    match state {
        Some("SUCCEEDED" | "SUCCESS") => UploadOutcome::Succeeded,
        Some("IN_PROGRESS" | "PROCESSING" | "UPLOAD_IN_PROGRESS") => UploadOutcome::Processing,
        _ => UploadOutcome::Unconfirmed,
    }
}

/// 文字列（空でない）か数値を文字列にして返す（最初に見つかったキー）
fn pick(source: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<String> {
    for key in keys {
        match source.get(*key) {
            Some(Value::String(s)) if !s.is_empty() => return Some(s.clone()),
            Some(Value::Number(n)) => return Some(n.to_string()),
            _ => {}
        }
    }
    None
}

/// 公開版・申請版の配信チャネルの要約の種類
#[derive(Clone, Copy)]
enum Revision {
    Published,
    Submitted,
}

/// 版の要約の行を足す。チャネルの番号は API の `distributionChannels` 内の位置（1 始まり）で、
/// 表示しないチャネル（オブジェクトでない・版も配信率もない）があっても後ろの番号は詰めない
fn append_revision(lines: &mut Vec<String>, kind: Revision, revision: Option<&Value>) {
    let Some(Value::Object(record)) = revision else {
        return;
    };
    if let Some(state) = pick(record, &["state"]) {
        lines.push(match kind {
            Revision::Published => tr!("api.summary_published_state", value = state),
            Revision::Submitted => tr!("api.summary_submitted_state", value = state),
        });
    }
    let Some(Value::Array(channels)) = record.get("distributionChannels") else {
        return;
    };
    for (index, channel) in channels.iter().enumerate() {
        let Value::Object(values) = channel else {
            continue;
        };
        let mut details = Vec::new();
        if let Some(v) = pick(values, &["crxVersion"]) {
            details.push(format!("version={v}"));
        }
        if let Some(d) = pick(values, &["deployPercentage"]) {
            details.push(format!("deploy={d}%"));
        }
        if details.is_empty() {
            continue;
        }
        let details = details.join(", ");
        let index = index + 1;
        lines.push(match kind {
            Revision::Published => {
                tr!(
                    "api.summary_published_channel",
                    index = index,
                    details = details
                )
            }
            Revision::Submitted => {
                tr!(
                    "api.summary_submitted_channel",
                    index = index,
                    details = details
                )
            }
        });
    }
}

/// 拒否理由・違反・警告・詳細メッセージを再帰的に集める（深さ 6 まで）
fn collect_reasons(node: &Value, depth: usize, reasons: &mut Vec<String>) {
    if depth > 6 {
        return;
    }
    match node {
        Value::Array(items) => {
            for item in items {
                collect_reasons(item, depth + 1, reasons);
            }
        }
        Value::Object(map) => {
            for (key, value) in map {
                let lower = key.to_lowercase();
                let looks_like_issue = [
                    "reason",
                    "violation",
                    "rejection",
                    "warning",
                    "detail",
                    "message",
                ]
                .iter()
                .any(|w| lower.contains(w));
                match value {
                    Value::String(s) if looks_like_issue && !s.trim().is_empty() => {
                        reasons.push(format!("{key}: {}", s.trim()));
                    }
                    Value::Array(items) if looks_like_issue => {
                        for item in items {
                            match item {
                                Value::String(s) if !s.trim().is_empty() => {
                                    reasons.push(format!("{key}: {}", s.trim()));
                                }
                                Value::String(_) => {}
                                other => collect_reasons(other, depth + 1, reasons),
                            }
                        }
                    }
                    other => collect_reasons(other, depth + 1, reasons),
                }
            }
        }
        _ => {}
    }
}

/// fetchStatus の応答から、人向けの短い要約を作る（解釈できなければ None）。
/// v2 のフィールド名には幅があるので防御的に拾い、拒否理由・違反・警告も集める
pub fn summarize_status(body: &str) -> Option<String> {
    let obj = json_object(body)?;
    let mut lines: Vec<String> = Vec::new();

    let taken_down = obj.get("takenDown").and_then(Value::as_bool);
    let warned = obj.get("warned").and_then(Value::as_bool);
    if let Some(v) = taken_down {
        lines.push(tr!("api.summary_taken_down", value = v));
    }
    if let Some(v) = warned {
        lines.push(tr!("api.summary_warned", value = v));
    }
    if let Some(v) = pick(&obj, &["lastAsyncUploadState"]) {
        lines.push(tr!("api.summary_last_upload_state", value = v));
    }
    if taken_down == Some(true) || warned == Some(true) {
        lines.push(trs!("api.summary_policy_action_required").to_string());
    }
    if let Some(v) = pick(&obj, &["status", "state", "reviewStatus", "itemStatus"]) {
        lines.push(tr!("api.summary_state", value = v));
    }
    if let Some(v) = pick(&obj, &["crxVersion", "version", "publishedVersion"]) {
        lines.push(tr!("api.summary_version", value = v));
    }
    if let Some(v) = pick(&obj, &["deployPercentage", "publishedDeployPercentage"]) {
        lines.push(tr!("api.summary_deploy", value = v));
    }
    append_revision(
        &mut lines,
        Revision::Published,
        obj.get("publishedItemRevisionStatus"),
    );
    append_revision(
        &mut lines,
        Revision::Submitted,
        obj.get("submittedItemRevisionStatus"),
    );

    let mut reasons: Vec<String> = Vec::new();
    if taken_down == Some(true) {
        reasons.push(trs!("api.summary_reason_taken_down").to_string());
    }
    if warned == Some(true) {
        reasons.push(trs!("api.summary_reason_warned").to_string());
    }
    collect_reasons(&Value::Object(obj.clone()), 0, &mut reasons);
    let mut unique: Vec<String> = Vec::new();
    for reason in reasons {
        if !unique.contains(&reason) {
            unique.push(reason);
        }
    }
    if unique.is_empty() {
        // 拒否理由を取り出せなくても「Issues なし＝承認」と読まれないようにする
        lines.push(trs!("api.summary_issues_none").to_string());
    } else {
        lines.push(trs!("api.summary_issues").to_string());
        for reason in unique.iter().take(20) {
            lines.push(format!("  - {reason}"));
        }
    }
    Some(format!(
        "── {} ──\n{}",
        trs!("api.summary_title"),
        lines.join("\n")
    ))
}

/// 既知のエラーを「次に何をすればよいか」の助言にする（該当しなければ None）。判定の順序は移植元と同じ
pub fn error_hint(status: u16, body: &str) -> Option<String> {
    let b = body.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| b.contains(w));

    // アイテム ID が空・不正・未作成（URL に有効なアイテム ID が無い）
    if b.contains("could not find handler") {
        return Some(trs!("api.hint_item_id_malformed").to_string());
    }
    // 発行者が見つからない（一般の 404 より先に判定）
    if b.contains("publisher") && (b.contains("not found") || b.contains("no publisher")) {
        return Some(trs!("api.hint_publisher_not_found").to_string());
    }
    // 認証・権限
    if status == 401
        || status == 403
        || has(&[
            "invalid_grant",
            "unauthorized",
            "invalid credentials",
            "insufficient permission",
        ])
    {
        return Some(trs!("api.hint_authentication_failed").to_string());
    }
    // 審査中で更新できない。自動で取り消させない（利用者が望むときだけ）
    if has(&[
        "in review",
        "pending review",
        "being reviewed",
        "not updatable",
        "item_not_updatable",
        "review in progress",
    ]) {
        return Some(trs!("api.hint_in_review").to_string());
    }
    // 版の重複
    if has(&[
        "version already exists",
        "already been uploaded",
        "duplicate version",
    ]) || (b.contains("version") && b.contains("conflict"))
    {
        return Some(trs!("api.hint_version_exists").to_string());
    }
    // レート制限・quota
    if status == 429 || has(&["quota", "rate limit", "too many requests"]) {
        return Some(trs!("api.hint_rate_limited").to_string());
    }
    // 上記以外の 404 / not found はアイテムが無い扱い
    if status == 404 || b.contains("not found") {
        return Some(trs!("api.hint_item_not_found").to_string());
    }
    None
}
