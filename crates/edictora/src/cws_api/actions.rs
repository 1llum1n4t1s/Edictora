//! `edictora api <action>` の手順（action ごとの API 呼び出しと、結果から終了コード・出力を決める部分）。
//!
//! 出力の約束:
//! - 標準出力（[`ApiOutput::stdout`]）は CWS の生の JSON だけ。upload-and-publish だけは各段階の応答をまとめた
//!   合成 JSON（`{"steps":[{"step","httpStatus","ok","response"}]}`）。
//! - 標準エラー（[`ApiOutput::notes`]）は人向けの要約・助言・注意（表示言語の文言）。
//! - 伏せ字（秘密値）は、ここでは掛けない。CLI（`cli::api`）が、出力・ログのすべてに [`super::redact::SecretRedactor`]
//!   を通してから書く。
//!
//! 終了コード（[`ApiExit`]）: 成功 0・失敗 1・結果不明 6・書き込みを送る前の中断 130。
//! 結果不明は、upload が処理中・完了不明のとき、upload 成功後の publish が失敗したとき、書き込みを送った後に
//! 応答が無いまま通信が失敗したときで、利用者に `api status` での確認を促す（再アップロードはさせない）。

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::error::Error;
use crate::{tr, trs};

use super::outcome::{
    UploadOutcome, classify_upload, error_hint, summarize_status, upload_state_of,
};
use super::query::{
    MetricsQuery, PublishOptions, ReviewsQuery, RollbackOptions, deploy_percentage_body,
};
use super::{ApiResponse, CwsClient};

/// ZIP の最大サイズ（Chrome Web Store の上限は 2 GiB）
pub const MAX_ZIP_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// 実行する API の操作
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiAction {
    Status,
    Upload {
        zip: PathBuf,
    },
    Publish(PublishOptions),
    UploadAndPublish {
        zip: PathBuf,
        publish: PublishOptions,
        /// アップロード前にアイテムの存在を確かめる
        preflight: bool,
    },
    CancelSubmission,
    DeployPercentage {
        percent: u8,
    },
    Rollback(RollbackOptions),
    Reviews(ReviewsQuery),
    RatingSummary,
    Metrics(MetricsQuery),
}

impl ApiAction {
    /// action 名（CLI の名前。ログにも使う）
    pub fn name(&self) -> &'static str {
        match self {
            ApiAction::Status => "status",
            ApiAction::Upload { .. } => "upload",
            ApiAction::Publish(_) => "publish",
            ApiAction::UploadAndPublish { .. } => "upload-and-publish",
            ApiAction::CancelSubmission => "cancel-submission",
            ApiAction::DeployPercentage { .. } => "deploy-percentage",
            ApiAction::Rollback(_) => "rollback",
            ApiAction::Reviews(_) => "reviews",
            ApiAction::RatingSummary => "rating-summary",
            ApiAction::Metrics(_) => "metrics",
        }
    }

    /// `--yes`（MCP では `confirm`）が要る書き込みか。rollback の `--validate-only` は検証だけなので要らない
    pub fn requires_confirmation(&self) -> bool {
        match self {
            ApiAction::Status
            | ApiAction::Reviews(_)
            | ApiAction::RatingSummary
            | ApiAction::Metrics(_) => false,
            ApiAction::Rollback(options) => !options.validate_only,
            _ => true,
        }
    }
}

/// 終了コードに対応する結果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiExit {
    /// 0
    Success,
    /// 1
    Failure,
    /// 6（結果不明・一部だけ反映されたかもしれない）
    OutcomeUnknown,
    /// 130（書き込みを送る前の中断）
    Cancelled,
}

/// 実行結果（標準出力・標準エラーの内容・終了コード・ログ用の段階一覧）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiOutput {
    /// 標準出力（CWS の生の JSON。空なら何も出さない）
    pub stdout: String,
    /// 標準エラーへ出す文（1 要素 1 回の出力。複数行でもよい）
    pub notes: Vec<String>,
    pub exit: ApiExit,
    /// ログに書く「段階: HTTP ステータス」の一覧（URL・ヘッダー・本文は入れない）
    pub stages: Vec<String>,
}

impl ApiOutput {
    fn new(exit: ApiExit) -> ApiOutput {
        ApiOutput {
            stdout: String::new(),
            notes: Vec::new(),
            exit,
            stages: Vec::new(),
        }
    }

    /// 結果不明のときの共通の案内を足して返す
    fn finish(mut self) -> ApiOutput {
        if self.exit == ApiExit::OutcomeUnknown {
            self.notes.push(trs!("api.outcome_unknown").to_string());
        }
        self
    }
}

/// 通信などの失敗（`Error`）を出力にする
fn from_error(mut out: ApiOutput, error: Error) -> ApiOutput {
    match error {
        Error::Cancelled => {
            out.exit = ApiExit::Cancelled;
            out.notes.push(Error::Cancelled.message());
        }
        Error::OutcomeUnknown(m) => {
            out.exit = ApiExit::OutcomeUnknown;
            out.notes.push(m);
        }
        other => {
            out.exit = ApiExit::Failure;
            out.notes.push(other.message());
        }
    }
    out.finish()
}

/// HTTP の失敗（2xx 以外）の説明（ステータスと、あれば助言）
fn http_failure_notes(response: &ApiResponse) -> Vec<String> {
    let mut notes = vec![tr!("api.http_error", status = response.status)];
    if let Some(hint) = error_hint(response.status, &response.body) {
        notes.push(hint);
    }
    notes
}

/// 単一の API 呼び出しの結果から出力を作る。成功のときの `success_notes` は 2xx のときだけ足す
fn simple_output(stage: &str, response: &ApiResponse, success_notes: Vec<String>) -> ApiOutput {
    let mut out = ApiOutput::new(if response.is_success() {
        ApiExit::Success
    } else {
        ApiExit::Failure
    });
    out.stages
        .push(format!("{stage}: HTTP {}", response.status));
    out.stdout = response.body.trim_end().to_string();
    if response.is_success() {
        out.notes.extend(success_notes);
    } else {
        out.notes.extend(http_failure_notes(response));
    }
    out
}

/// 書き込み（POST）の結果から出力を作る。5xx はサーバー側で処理済みかもしれないので「結果不明」（6）にする
/// （4xx など確定した拒否は 1。`changes` が false（検証だけ）のときは何も変わらないので 5xx でも 1）
fn write_output(
    stage: &str,
    response: &ApiResponse,
    success_notes: Vec<String>,
    changes: bool,
) -> ApiOutput {
    let mut out = simple_output(stage, response, success_notes);
    if changes && response.status >= 500 {
        out.exit = ApiExit::OutcomeUnknown;
    }
    out.finish()
}

/// ZIP を読む（存在・大きさ・先頭の署名を、通信の直前にもう一度確かめる）
fn read_zip(path: &Path) -> Result<Vec<u8>, Error> {
    let shown = path.display().to_string();
    let unreadable =
        |e: std::io::Error| Error::Api(tr!("api.zip_could_not_be_read", path = shown, error = e));
    let meta = std::fs::metadata(path).map_err(unreadable)?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_ZIP_BYTES {
        return Err(Error::Api(tr!("api.zip_size_is_not_valid", path = shown)));
    }
    let bytes = std::fs::read(path).map_err(unreadable)?;
    if !bytes.starts_with(b"PK\x03\x04") {
        return Err(Error::Api(tr!(
            "api.zip_signature_is_not_valid",
            path = shown
        )));
    }
    Ok(bytes)
}

/// action を実行する。通信の失敗も含め、すべて [`ApiOutput`] にする（終了コードは `exit`）
pub fn execute(client: &CwsClient<'_>, item_id: &str, action: &ApiAction) -> ApiOutput {
    match action {
        ApiAction::Status => status(client, item_id),
        ApiAction::Upload { zip } => upload(client, item_id, zip),
        ApiAction::Publish(options) => publish(client, item_id, options),
        ApiAction::UploadAndPublish {
            zip,
            publish,
            preflight,
        } => upload_and_publish(client, item_id, zip, publish, *preflight),
        ApiAction::CancelSubmission => match client.post_json(item_id, ":cancelSubmission", None) {
            Ok(r) => write_output(
                "cancelSubmission",
                &r,
                vec![trs!("api.cancel_submission_accepted").to_string()],
                true,
            ),
            Err(e) => from_error(ApiOutput::new(ApiExit::Failure), e),
        },
        ApiAction::DeployPercentage { percent } => {
            let body = deploy_percentage_body(*percent);
            match client.post_json(item_id, ":setPublishedDeployPercentage", Some(&body)) {
                Ok(r) => write_output(
                    "setPublishedDeployPercentage",
                    &r,
                    vec![tr!("api.deploy_percentage_accepted", percent = percent)],
                    true,
                ),
                Err(e) => from_error(ApiOutput::new(ApiExit::Failure), e),
            }
        }
        ApiAction::Rollback(options) => rollback(client, item_id, options),
        ApiAction::Reviews(q) => read_only(
            client,
            item_id,
            ":fetchReviews",
            &q.to_query(),
            "fetchReviews",
        ),
        ApiAction::RatingSummary => {
            read_only(client, item_id, "/ratingSummary", "", "ratingSummary")
        }
        ApiAction::Metrics(q) => read_only(
            client,
            item_id,
            ":queryMetrics",
            &q.to_query(),
            "queryMetrics",
        ),
    }
}

/// 読み取りだけの action（reviews・rating-summary・metrics）
fn read_only(
    client: &CwsClient<'_>,
    item_id: &str,
    tail: &str,
    query: &str,
    stage: &str,
) -> ApiOutput {
    match client.get(item_id, tail, query) {
        Ok(r) => simple_output(stage, &r, Vec::new()),
        Err(e) => from_error(ApiOutput::new(ApiExit::Failure), e),
    }
}

fn status(client: &CwsClient<'_>, item_id: &str) -> ApiOutput {
    let response = match client.get(item_id, ":fetchStatus", "") {
        Ok(r) => r,
        Err(e) => return from_error(ApiOutput::new(ApiExit::Failure), e),
    };
    let mut notes = Vec::new();
    if response.is_success() {
        if let Some(summary) = summarize_status(&response.body) {
            notes.push(summary);
        }
        if response.body.contains("lastAsyncUploadState") {
            notes.push(trs!("api.last_upload_state_caveat").to_string());
        }
    }
    simple_output("fetchStatus", &response, notes)
}

/// upload の結果から出力を作る（`upload` 単独と upload-and-publish の途中で共通）
fn upload_notes(response: &ApiResponse, outcome: UploadOutcome) -> Vec<String> {
    let state = upload_state_of(&response.body).unwrap_or_else(|| "-".to_string());
    let mut notes = Vec::new();
    match outcome {
        UploadOutcome::Succeeded => {
            notes.push(tr!("api.upload_succeeded", status = response.status));
        }
        UploadOutcome::Failed => {
            if response.is_success() {
                notes.push(tr!(
                    "api.upload_failed",
                    status = response.status,
                    state = state
                ));
            } else {
                notes.push(tr!("api.http_error", status = response.status));
            }
            if let Some(hint) = error_hint(response.status, &response.body) {
                notes.push(hint);
            }
            notes.push(trs!("api.publish_not_attempted").to_string());
        }
        UploadOutcome::Processing | UploadOutcome::Unconfirmed => {
            let key = if outcome == UploadOutcome::Processing {
                tr!(
                    "api.upload_still_processing",
                    status = response.status,
                    state = state
                )
            } else {
                tr!(
                    "api.upload_not_confirmed",
                    status = response.status,
                    state = state
                )
            };
            notes.push(key);
            notes.push(trs!("api.publish_not_attempted").to_string());
            if let Some(hint) = error_hint(response.status, &response.body) {
                notes.push(hint);
            }
            notes.push(trs!("api.upload_do_not_reupload").to_string());
            notes.push(trs!("api.last_upload_state_caveat").to_string());
        }
    }
    notes
}

fn exit_of(outcome: UploadOutcome) -> ApiExit {
    match outcome {
        UploadOutcome::Succeeded => ApiExit::Success,
        UploadOutcome::Failed => ApiExit::Failure,
        UploadOutcome::Processing | UploadOutcome::Unconfirmed => ApiExit::OutcomeUnknown,
    }
}

fn upload(client: &CwsClient<'_>, item_id: &str, zip: &Path) -> ApiOutput {
    let bytes = match read_zip(zip) {
        Ok(b) => b,
        Err(e) => return from_error(ApiOutput::new(ApiExit::Failure), e),
    };
    let response = match client.post_zip(item_id, bytes) {
        Ok(r) => r,
        Err(e) => return from_error(ApiOutput::new(ApiExit::Failure), e),
    };
    let outcome = classify_upload(response.status, &response.body);
    let mut out = ApiOutput::new(exit_of(outcome));
    out.stages.push(format!("upload: HTTP {}", response.status));
    out.stdout = response.body.trim_end().to_string();
    out.notes = upload_notes(&response, outcome);
    out.finish()
}

fn publish(client: &CwsClient<'_>, item_id: &str, options: &PublishOptions) -> ApiOutput {
    let body = options.to_body();
    match client.post_json(item_id, ":publish", body.as_deref()) {
        Ok(r) => write_output(
            "publish",
            &r,
            vec![trs!("api.publish_accepted").to_string()],
            true,
        ),
        Err(e) => from_error(ApiOutput::new(ApiExit::Failure), e),
    }
}

fn rollback(client: &CwsClient<'_>, item_id: &str, options: &RollbackOptions) -> ApiOutput {
    let body = options.to_body();
    let response = match client.post_json(item_id, ":rollback", Some(&body)) {
        Ok(r) => r,
        Err(e) => return from_error(ApiOutput::new(ApiExit::Failure), e),
    };
    // 成功時の本文は空なので、検証だけ（dry run）と実際の rollback を、文で区別して知らせる
    let target = match &options.target_version {
        Some(v) => tr!("api.rollback_target_version", version = v),
        None => trs!("api.rollback_target_last_published").to_string(),
    };
    let note = if options.validate_only {
        tr!(
            "api.rollback_validated",
            target = target,
            version = options.new_version
        )
    } else {
        tr!(
            "api.rollback_started",
            target = target,
            version = options.new_version
        )
    };
    write_output("rollback", &response, vec![note], !options.validate_only)
}

/// 合成 JSON の段階 1 つ
struct Step {
    step: &'static str,
    http_status: u16,
    ok: bool,
    response: Value,
}

impl Step {
    fn of(step: &'static str, response: &ApiResponse, ok: bool) -> Step {
        // JSON ならそのまま、そうでなければ文字列として入れる
        let value = serde_json::from_str::<Value>(&response.body)
            .unwrap_or_else(|_| Value::String(response.body.clone()));
        Step {
            step,
            http_status: response.status,
            ok,
            response: value,
        }
    }
}

fn steps_json(steps: &[Step]) -> String {
    let list: Vec<Value> = steps
        .iter()
        .map(|s| {
            json!({
                "step": s.step,
                "httpStatus": s.http_status,
                "ok": s.ok,
                "response": s.response,
            })
        })
        .collect();
    serde_json::to_string_pretty(&json!({ "steps": list })).unwrap_or_default()
}

/// 段階の一覧（人向け。成否の印と HTTP ステータス）
fn steps_note(steps: &[Step]) -> String {
    let mut text = trs!("api.steps_title").to_string();
    for s in steps {
        text.push_str(&format!(
            "\n  {} {} (HTTP {})",
            if s.ok { "✓" } else { "✗" },
            s.step,
            s.http_status
        ));
    }
    text
}

/// upload が確定した後に publish の結果が得られなかったときの説明。送る前の中断（何も送っていない）でも、
/// ZIP は下書きに反映済みなので「結果不明」（6）にする。送った後の失敗は公開の結果そのものが分からない
fn publish_unsent_or_unknown_notes(error: Error) -> Vec<String> {
    let guidance = if error == Error::Cancelled {
        trs!("api.draft_uploaded_retry_publish_alone")
    } else {
        trs!("api.publish_result_unknown_after_upload")
    };
    vec![error.message(), guidance.to_string()]
}

/// upload-and-publish: ①ZIP 検査 ②preflight ③upload ④publish ⑤最後の status（1 回だけ・待たない）
fn upload_and_publish(
    client: &CwsClient<'_>,
    item_id: &str,
    zip: &Path,
    options: &PublishOptions,
    preflight: bool,
) -> ApiOutput {
    let mut steps: Vec<Step> = Vec::new();
    let mut out = ApiOutput::new(ApiExit::Success);
    // 結果を作る（段階の一覧は標準出力の合成 JSON と標準エラーの両方へ）
    let conclude = |mut out: ApiOutput, steps: &[Step], exit: ApiExit, mut notes: Vec<String>| {
        out.exit = exit;
        out.stdout = steps_json(steps);
        out.notes.append(&mut notes);
        if !steps.is_empty() {
            out.notes.push(steps_note(steps));
        }
        out.stages = steps
            .iter()
            .map(|s| format!("{}: HTTP {}", s.step, s.http_status))
            .collect();
        out.finish()
    };

    // ① ZIP は最初に検査する（通信の前に分かりやすく失敗させる）
    let bytes = match read_zip(zip) {
        Ok(b) => b,
        Err(e) => return conclude(out, &steps, ApiExit::Failure, vec![e.message()]),
    };

    // ② preflight: アイテムが無いと分かったらここで止める。ほかの HTTP の失敗は記録して続ける
    if preflight {
        match client.get(item_id, ":fetchStatus", "") {
            Ok(r) => {
                let missing = !r.is_success()
                    && (r.status == 404
                        || r.body.to_lowercase().contains("could not find handler"));
                steps.push(Step::of("preflight", &r, r.is_success()));
                if missing {
                    let mut notes = vec![tr!("api.preflight_item_not_found", status = r.status)];
                    notes.extend(error_hint(r.status, &r.body));
                    return conclude(out, &steps, ApiExit::Failure, notes);
                }
                if !r.is_success() {
                    out.notes
                        .push(tr!("api.preflight_failed_continuing", status = r.status));
                }
            }
            // 何も送っていない段階の失敗（読み取りの通信失敗・中断）は、そこで止める
            Err(e) => {
                let exit = if e == Error::Cancelled {
                    ApiExit::Cancelled
                } else {
                    ApiExit::Failure
                };
                return conclude(out, &steps, exit, vec![e.message()]);
            }
        }
    }

    // ③ upload: 成功が確認できたときだけ publish に進む
    let upload = match client.post_zip(item_id, bytes) {
        Ok(r) => r,
        Err(Error::Cancelled) => {
            return conclude(
                out,
                &steps,
                ApiExit::Cancelled,
                vec![Error::Cancelled.message()],
            );
        }
        Err(e) => {
            // 送った後の通信失敗: ZIP が届いたかどうか分からない
            return conclude(
                out,
                &steps,
                ApiExit::OutcomeUnknown,
                vec![e.message(), trs!("api.upload_do_not_reupload").to_string()],
            );
        }
    };
    let outcome = classify_upload(upload.status, &upload.body);
    steps.push(Step::of(
        "upload",
        &upload,
        outcome == UploadOutcome::Succeeded,
    ));
    if outcome != UploadOutcome::Succeeded {
        let notes = upload_notes(&upload, outcome);
        return conclude(out, &steps, exit_of(outcome), notes);
    }

    // ④ publish: ここから先の失敗は「ZIP は下書きにある」状態。再アップロードさせない
    let body = options.to_body();
    let published = match client.post_json(item_id, ":publish", body.as_deref()) {
        Ok(r) => r,
        Err(e) => {
            let notes = publish_unsent_or_unknown_notes(e);
            return conclude(out, &steps, ApiExit::OutcomeUnknown, notes);
        }
    };
    steps.push(Step::of("publish", &published, published.is_success()));
    if !published.is_success() {
        let mut notes = vec![tr!(
            "api.publish_failed_after_upload",
            status = published.status
        )];
        notes.extend(error_hint(published.status, &published.body));
        notes.push(trs!("api.draft_uploaded_retry_publish_alone").to_string());
        return conclude(out, &steps, ApiExit::OutcomeUnknown, notes);
    }

    // ⑤ 最後の status は 1 回だけ（待たない）。失敗しても publish は成功しているので終了コードは 0 のまま警告する
    let mut notes = vec![trs!("api.release_submitted").to_string()];
    match client.get(item_id, ":fetchStatus", "") {
        Ok(r) => {
            steps.push(Step::of("status", &r, r.is_success()));
            if r.is_success() {
                notes.extend(summarize_status(&r.body));
                if r.body.contains("lastAsyncUploadState") {
                    notes.push(trs!("api.last_upload_state_caveat").to_string());
                }
            } else {
                notes.push(tr!(
                    "api.final_status_failed",
                    detail = format!("HTTP {}", r.status)
                ));
            }
        }
        Err(e) => {
            notes.push(tr!("api.final_status_failed", detail = e.message()));
        }
    }
    notes.push(trs!("api.do_not_rerun_upload_and_publish").to_string());
    conclude(out, &steps, ApiExit::Success, notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 公開を送る前の中断は下書きだけを再公開する案内になる() {
        let notes = publish_unsent_or_unknown_notes(Error::Cancelled);

        assert_eq!(notes[1], trs!("api.draft_uploaded_retry_publish_alone"));
    }

    #[test]
    fn 公開を送った後の失敗は公開の結果が不明という案内になる() {
        let notes = publish_unsent_or_unknown_notes(Error::OutcomeUnknown("x".to_string()));

        assert_eq!(
            notes,
            ["x", trs!("api.publish_result_unknown_after_upload")]
        );
    }

    mod upload_notes {
        use super::*;

        fn response(status: u16, body: &str) -> ApiResponse {
            ApiResponse {
                status,
                body: body.to_string(),
            }
        }

        #[test]
        fn 完了は成功の1行だけ() {
            let r = response(200, r#"{"uploadState":"SUCCEEDED"}"#);

            assert_eq!(
                upload_notes(&r, UploadOutcome::Succeeded),
                [tr!("api.upload_succeeded", status = 200)]
            );
        }

        #[test]
        fn 成功扱いのhttpでも失敗なら状態を示し公開しなかったことを添える() {
            let r = response(200, r#"{"uploadState":"FAILED"}"#);

            assert_eq!(
                upload_notes(&r, UploadOutcome::Failed),
                [
                    tr!("api.upload_failed", status = 200, state = "FAILED"),
                    trs!("api.publish_not_attempted").to_string(),
                ]
            );
        }

        #[test]
        fn 状態が文字列でなければ状態はハイフンで示す() {
            let r = response(200, r#"{"uploadState":3,"itemError":"boom"}"#);

            assert_eq!(
                upload_notes(&r, UploadOutcome::Failed),
                [
                    tr!("api.upload_failed", status = 200, state = "-"),
                    trs!("api.publish_not_attempted").to_string(),
                ]
            );
        }

        #[test]
        fn 成功扱いのhttpの失敗でも助言があればその間に挟む() {
            let r = response(
                200,
                r#"{"uploadState":"FAILED","error":"item is in review"}"#,
            );

            assert_eq!(
                upload_notes(&r, UploadOutcome::Failed),
                [
                    tr!("api.upload_failed", status = 200, state = "FAILED"),
                    trs!("api.hint_in_review").to_string(),
                    trs!("api.publish_not_attempted").to_string(),
                ]
            );
        }

        #[test]
        fn httpの失敗はステータスと助言と公開しなかったことを示す() {
            let r = response(403, "");

            assert_eq!(
                upload_notes(&r, UploadOutcome::Failed),
                [
                    tr!("api.http_error", status = 403),
                    trs!("api.hint_authentication_failed").to_string(),
                    trs!("api.publish_not_attempted").to_string(),
                ]
            );
        }

        #[test]
        fn 助言の無いhttpの失敗は助言なし() {
            let r = response(400, "bad");

            assert_eq!(
                upload_notes(&r, UploadOutcome::Failed),
                [
                    tr!("api.http_error", status = 400),
                    trs!("api.publish_not_attempted").to_string(),
                ]
            );
        }

        #[test]
        fn 処理中は再アップロードを止める案内と注意を添える() {
            let r = response(200, r#"{"uploadState":"IN_PROGRESS"}"#);

            assert_eq!(
                upload_notes(&r, UploadOutcome::Processing),
                [
                    tr!(
                        "api.upload_still_processing",
                        status = 200,
                        state = "IN_PROGRESS"
                    ),
                    trs!("api.publish_not_attempted").to_string(),
                    trs!("api.upload_do_not_reupload").to_string(),
                    trs!("api.last_upload_state_caveat").to_string(),
                ]
            );
        }

        #[test]
        fn 完了を確認できなければ知らない状態を示す() {
            let r = response(200, r#"{"uploadState":"SOMETHING_NEW"}"#);

            assert_eq!(
                upload_notes(&r, UploadOutcome::Unconfirmed),
                [
                    tr!(
                        "api.upload_not_confirmed",
                        status = 200,
                        state = "SOMETHING_NEW"
                    ),
                    trs!("api.publish_not_attempted").to_string(),
                    trs!("api.upload_do_not_reupload").to_string(),
                    trs!("api.last_upload_state_caveat").to_string(),
                ]
            );
        }

        #[test]
        fn サーバーエラーの未確認は助言を公開しなかったことの後ろに足す() {
            let r = response(503, "quota exceeded");

            assert_eq!(
                upload_notes(&r, UploadOutcome::Unconfirmed),
                [
                    tr!("api.upload_not_confirmed", status = 503, state = "-"),
                    trs!("api.publish_not_attempted").to_string(),
                    trs!("api.hint_rate_limited").to_string(),
                    trs!("api.upload_do_not_reupload").to_string(),
                    trs!("api.last_upload_state_caveat").to_string(),
                ]
            );
        }
    }
}
