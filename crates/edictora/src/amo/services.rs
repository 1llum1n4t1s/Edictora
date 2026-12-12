//! AMO の pull・diff・push の手順と中止判断（通信は [`AmoClient`]、判定・本文・計画は `amo` の純粋関数）。
//!
//! 安全策:
//! - 書き込み（`push`）の前に必ず読み出して比較し、[`gate`] の許可リスト（種類・無効・審査の状態）と既定ロケールの
//!   確認で止める（`Error::WriteBlocked`、終了コード 4）。比較できないものがあれば、どの書き込みよりも前に止める
//!   （アイコンだけは例外で、アイコンの書き込みを飛ばして残りを進める）。
//! - 本文は許可リストの欄だけから作り（[`patch`]）、null は送らない。本文の組み立て・画像ファイルの読み込みは
//!   最初の書き込みより前に済ませる（設定の誤りで途中まで書かれないようにする）。
//! - 順序: (1) アドオン本体の PATCH、(2) `eula_policy/` の PATCH、(3) スクリーンショット（作成 → 位置・キャプション
//!   → 削除）、(4) アイコン。差分の無い部分は呼ばない。
//! - 書き込みは自動再試行しない（[`Writer`]）。最初の書き込みが 4xx なら失敗（1）、5xx・通信の失敗・2 回目以降の失敗は
//!   結果不明（6）で、以後の書き込みをしない。
//! - 書いた後は読み直して一致を確かめる。一致を確認できなければ結果不明（6）。

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::amo_api::AmoClient;
use crate::amo_api::jwt;
use crate::cws_api::ApiResponse;
use crate::error::{Error, Result};
use crate::images::{parse_png_header, png};
use crate::net::winhttp::{HttpMethod, HttpTarget, MultipartPart, build_multipart};
use crate::{tr, trs};

use super::compare::{
    AmoField, Comparison, NotComparable, RemoteDigests, Target, compare, lookup, needed_image_urls,
    normalize_text,
};
use super::expected::ExpectedAddon;
use super::gate::{self, WriteBlock};
use super::patch::{self, PatchBody, PatchError};
use super::screenshots::{self, ScreenshotPlan, SlotPlan};
use super::snapshot::{AddonSnapshot, PolicySnapshot, normalize_addon, normalize_policy};

/// 進捗の出力先
pub type Progress<'a> = dyn Fn(&str) + 'a;

/// 1 分あたりの書き込みの上限（AMO の実装上の値。公開文書には無い）。超える計画は標準エラーに注意を出す
const WRITES_PER_MINUTE: usize = 20;
/// 応答の本文をエラー文に添える上限（文字）
const DETAIL_CHARS: usize = 300;

/// 読み出し結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    pub snapshot: AddonSnapshot,
    /// `privacyPolicy` を書いたときだけ読む
    pub policy: Option<PolicySnapshot>,
}

/// 原本 1 枚（取得してデコードしたもの）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedImage {
    pub width: u32,
    pub height: u32,
    /// 画素ダイジェスト
    pub digest: String,
}

/// URL → 原本（取得・デコードに失敗したら理由）
pub type FetchedImages = BTreeMap<String, std::result::Result<FetchedImage, String>>;

/// diff の結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffResult {
    pub reading: Reading,
    pub comparison: Comparison,
}

/// pull の結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullResult {
    pub reading: Reading,
    /// スクリーンショット・アイコンの原本（正本に書いたものだけ）
    pub images: FetchedImages,
}

/// push で行った書き込み
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushStep {
    /// アドオン本体の PATCH（送った API の欄名）
    Metadata(Vec<String>),
    /// `eula_policy/` の PATCH（送ったロケール）
    PrivacyPolicy(Vec<String>),
    /// スクリーンショット
    Screenshots {
        created: usize,
        patched: usize,
        deleted: usize,
    },
    /// アイコン
    Icon,
}

/// push の結果
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PushReport {
    /// 行った書き込み（順序どおり。空なら差分が無かった）
    pub steps: Vec<PushStep>,
    /// アイコンの書き込みを飛ばした理由
    pub icon_skipped: Option<String>,
}

// ───────── 読み出し ─────────

/// アドオン本体（と、`privacyPolicy` を書いていれば `eula_policy/`）を読む
pub fn read(client: &AmoClient<'_>, expected: &ExpectedAddon) -> Result<Reading> {
    let json = get_json(client, &expected.addon, "/")?;
    let mut snapshot = normalize_addon(&json).map_err(|e| not_comparable(&expected.addon, &e))?;
    // アイコンは、正本と同じ寸法の URL を比べる（`icon_url` は縮小版を指す）
    if let Some(icon) = &expected.icon {
        snapshot.icon_url = snapshot.icon_url_for_width(icon.width).map(str::to_string);
    }
    let policy = if expected.locales.iter().any(|l| l.privacy_policy.is_some()) {
        let json = get_json(client, &expected.addon, "/eula_policy/")?;
        Some(normalize_policy(&json).map_err(|e| not_comparable(&expected.addon, &e))?)
    } else {
        None
    };
    Ok(Reading { snapshot, policy })
}

fn not_comparable(addon: &str, problem: &dyn std::fmt::Display) -> Error {
    Error::Api(tr!(
        "amo.response_not_comparable",
        addon = addon,
        problem = problem
    ))
}

fn get_json(client: &AmoClient<'_>, addon: &str, tail: &str) -> Result<Value> {
    let response = client.get(addon, tail)?;
    if !response.is_success() {
        return Err(Error::Api(http_failure(&format!("GET {tail}"), &response)));
    }
    serde_json::from_str(&response.body).map_err(|e| not_comparable(addon, &e))
}

fn http_failure(what: &str, response: &ApiResponse) -> String {
    let detail: String = response
        .body
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(DETAIL_CHARS)
        .collect();
    tr!(
        "amo.request_failed",
        request = what,
        status = response.status,
        detail = detail
    )
}

/// 原本を取得してデコードする。中断以外の失敗は、その URL の結果（Err）にする
pub fn fetch_images(client: &AmoClient<'_>, urls: &[String]) -> Result<FetchedImages> {
    let mut out = FetchedImages::new();
    for url in urls.iter().collect::<BTreeSet<_>>() {
        let fetched = match client.get_image(url) {
            Ok(bytes) => decode(&bytes),
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(e) => Err(e.message()),
        };
        out.insert(url.clone(), fetched);
    }
    Ok(out)
}

fn decode(bytes: &[u8]) -> std::result::Result<FetchedImage, String> {
    let info =
        parse_png_header(bytes).ok_or_else(|| trs!("amo.the_file_is_not_a_png").to_string())?;
    let digest = png::pixel_digest_rgba(bytes)?;
    Ok(FetchedImage {
        width: info.width,
        height: info.height,
        digest,
    })
}

/// 比較用のダイジェストにする。アイコンが正本と違う寸法で配信されるときは比較不能にする
/// （画素ダイジェストでは必ず違いになり、push のたびに同じアイコンを書き直すことになるため）
fn digests(images: &FetchedImages, expected: &ExpectedAddon, reading: &Reading) -> RemoteDigests {
    let mut out: RemoteDigests = images
        .iter()
        .map(|(url, r)| (url.clone(), r.clone().map(|i| i.digest)))
        .collect();
    if let (Some(icon), Some(url)) = (&expected.icon, &reading.snapshot.icon_url)
        && let Some(Ok(fetched)) = images.get(url)
        && (fetched.width, fetched.height) != (icon.width, icon.height)
    {
        out.insert(
            url.clone(),
            Err(tr!(
                "amo.icon_served_at_another_size",
                actual = format!("{}x{}", fetched.width, fetched.height),
                expected = format!("{}x{}", icon.width, icon.height)
            )),
        );
    }
    out
}

/// 比較に要る原本の URL。`all_previews` なら、順序の違う一致を探すために全プレビューを含める
fn image_urls(
    expected: &ExpectedAddon,
    snapshot: &AddonSnapshot,
    all_previews: bool,
) -> Vec<String> {
    let mut urls = needed_image_urls(expected, snapshot);
    if all_previews && expected.screenshots.is_some() {
        urls.extend(snapshot.previews.iter().map(|p| p.image_url.clone()));
    }
    urls
}

/// 読み出して比較する
pub fn diff(
    client: &AmoClient<'_>,
    expected: &ExpectedAddon,
    progress: &Progress<'_>,
) -> Result<DiffResult> {
    progress(&tr!("amo.reading_the_addon", addon = expected.addon));
    let reading = read(client, expected)?;
    let images = fetch_images(client, &image_urls(expected, &reading.snapshot, false))?;
    let comparison = compare(
        expected,
        &reading.snapshot,
        reading.policy.as_ref(),
        &digests(&images, expected, &reading),
    );
    Ok(DiffResult {
        reading,
        comparison,
    })
}

/// 現在値を読み出す（読み取りのみ）
pub fn pull(
    client: &AmoClient<'_>,
    expected: &ExpectedAddon,
    progress: &Progress<'_>,
) -> Result<PullResult> {
    progress(&tr!("amo.reading_the_addon", addon = expected.addon));
    let reading = read(client, expected)?;
    let mut urls = Vec::new();
    if expected.screenshots.is_some() {
        urls.extend(
            reading
                .snapshot
                .previews
                .iter()
                .map(|p| p.image_url.clone()),
        );
    }
    if expected.icon.is_some()
        && let Some(url) = &reading.snapshot.icon_url
    {
        urls.push(url.clone());
    }
    let images = fetch_images(client, &urls)?;
    Ok(PullResult { reading, images })
}

// ───────── 書き込み ─────────

/// 書き込みの失敗の分類を 1 か所にする。`sent` は「反映されたかもしれない」書き込みの数
struct Writer<'a, 'c> {
    client: &'a AmoClient<'c>,
    sent: Cell<usize>,
}

impl Writer<'_, '_> {
    /// 2xx の応答だけを返す。失敗は、最初の書き込みの確定した失敗（4xx など）なら 1、
    /// 5xx・通信の失敗・2 回目以降の失敗は結果不明（6）
    fn call(
        &self,
        what: &str,
        method: HttpMethod,
        target: HttpTarget,
        body: Vec<u8>,
        content_type: Option<&str>,
    ) -> Result<ApiResponse> {
        let partial = self.sent.get() > 0;
        match self.client.send_write(method, target, body, content_type) {
            Ok(response) if response.is_success() => {
                self.sent.set(self.sent.get() + 1);
                Ok(response)
            }
            Ok(response) => {
                let message = http_failure(what, &response);
                if response.status >= 500 || partial {
                    Err(Error::OutcomeUnknown(message))
                } else {
                    Err(Error::Api(message))
                }
            }
            Err(Error::Cancelled) if partial => {
                Err(Error::OutcomeUnknown(trs!("error.cancelled").to_string()))
            }
            Err(Error::Cancelled) => Err(Error::Cancelled),
            Err(e @ Error::OutcomeUnknown(_)) => Err(e),
            Err(e) if partial => Err(Error::OutcomeUnknown(e.message())),
            Err(e) => Err(e),
        }
    }

    fn json(
        &self,
        what: &str,
        method: HttpMethod,
        target: HttpTarget,
        body: &Value,
    ) -> Result<ApiResponse> {
        self.call(
            what,
            method,
            target,
            body.to_string().into_bytes(),
            Some("application/json"),
        )
    }
}

/// 送る画像ファイル（最初の書き込みの前に読む）
struct Upload {
    content_type: String,
    body: Vec<u8>,
}

/// `field` の部品 1 つの multipart を作る（境界は乱数。中身に現れたら作り直す）
fn multipart_of(field: &str, path: &Path) -> Result<Upload> {
    let data = std::fs::read(path).map_err(|e| {
        Error::Config(tr!(
            "images.cannot_read_the_image_file",
            place = field,
            path = path.display(),
            error = e
        ))
    })?;
    let parts = [MultipartPart {
        name: field.to_string(),
        // ファイル名は固定にする（ローカルのファイル名を送らない）
        filename: Some(format!("{field}.png")),
        content_type: Some("image/png".to_string()),
        data,
    }];
    let mut last = String::new();
    for _ in 0..3 {
        let mut random = [0u8; 16];
        jwt::system_random(&mut random).map_err(|e| Error::Io(e.to_string()))?;
        match build_multipart(&format!("edictora-{}", jwt::to_hex(&random)), &parts) {
            Ok(m) => {
                return Ok(Upload {
                    content_type: m.content_type,
                    body: m.body,
                });
            }
            Err(e) => last = e,
        }
    }
    Err(Error::Io(last))
}

/// 既定ロケール（`default_locale`）の `name`・`summary` が、書き込みの後に空にならないことを確かめる
fn check_default_locale(expected: &ExpectedAddon, snapshot: &AddonSnapshot) -> Result<()> {
    let default = snapshot.default_locale.as_str();
    let managed = expected
        .locales
        .iter()
        .find(|l| l.code.eq_ignore_ascii_case(default));
    for (field, store, new) in [
        (
            AmoField::Name,
            &snapshot.name,
            managed.and_then(|l| l.name.as_deref()),
        ),
        (
            AmoField::Summary,
            &snapshot.summary,
            managed.and_then(|l| l.summary.as_deref()),
        ),
    ] {
        let value = new.or_else(|| lookup(store, default)).unwrap_or_default();
        if default.trim().is_empty() || normalize_text(value).is_empty() {
            return Err(Error::WriteBlocked(tr!(
                "amo.default_locale_has_no_value",
                addon = expected.addon,
                locale = default,
                field = field.config_key()
            )));
        }
    }
    Ok(())
}

fn check_gate(expected: &ExpectedAddon, snapshot: &AddonSnapshot) -> Result<()> {
    let reasons: Vec<String> = gate::write_blocks(snapshot)
        .into_iter()
        .map(|block| match block {
            WriteBlock::UnsupportedType(kind) => tr!("amo.blocked_type", value = kind),
            WriteBlock::Disabled => trs!("amo.blocked_disabled").to_string(),
            WriteBlock::UnsupportedStatus(status) => tr!("amo.blocked_status", value = status),
        })
        .collect();
    if reasons.is_empty() {
        return Ok(());
    }
    Err(Error::WriteBlocked(tr!(
        "amo.write_is_not_allowed",
        addon = expected.addon,
        reasons = reasons.join(", ")
    )))
}

fn patch_error(addon: &str, error: PatchError) -> Error {
    Error::Config(tr!(
        "amo.cannot_build_the_request",
        addon = addon,
        detail = format!("{error:?}")
    ))
}

/// 比較できない場所の一覧（1 行ずつ）
fn incomparable_lines(items: &[NotComparable]) -> String {
    items
        .iter()
        .map(|n| format!("{}: {}", n.target.label(), n.reason))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 書き込みの計画（すべて最初の書き込みの前に作る）
struct WritePlan {
    metadata: PatchBody,
    policy: PatchBody,
    screenshots: Option<(ScreenshotPlan, Vec<Upload>)>,
    icon: Option<Upload>,
}

impl WritePlan {
    fn is_empty(&self) -> bool {
        self.metadata.is_empty()
            && self.policy.is_empty()
            && self.screenshots.is_none()
            && self.icon.is_none()
    }

    /// 書き込みの要求の数の見込み（位置だけの PATCH は数えられないので下限に近い）
    fn request_count(&self) -> usize {
        usize::from(!self.metadata.is_empty())
            + usize::from(!self.policy.is_empty())
            + usize::from(self.icon.is_some())
            + self.screenshots.as_ref().map_or(0, |(p, _)| {
                p.create_count() + p.caption_patch_count() + p.deletes.len()
            })
    }
}

/// AMO の応答に現れるロケールのキー（欄・プレビューのキャプション・プライバシーポリシー）
fn remote_locale_keys(snapshot: &AddonSnapshot, policy: Option<&PolicySnapshot>) -> Vec<String> {
    let mut keys = BTreeSet::new();
    for map in [
        &snapshot.name,
        &snapshot.summary,
        &snapshot.description,
        &snapshot.homepage,
        &snapshot.support_url,
        &snapshot.support_email,
    ] {
        keys.extend(map.keys().cloned());
    }
    for preview in &snapshot.previews {
        keys.extend(preview.caption.keys().cloned());
    }
    if let Some(policy) = policy {
        keys.extend(policy.privacy_policy.keys().cloned());
    }
    keys.into_iter().collect()
}

fn plan_writes(
    expected: &ExpectedAddon,
    reading: &Reading,
    comparison: &Comparison,
    remote: &RemoteDigests,
) -> Result<WritePlan> {
    let addon = &expected.addon;
    let mut metadata =
        patch::build_patch_body(expected, comparison).map_err(|e| patch_error(addon, e))?;
    let mut policy = patch::build_privacy_policy_body(expected, comparison)
        .map_err(|e| patch_error(addon, e))?;
    // 送るロケールのキーは、応答にあるキーの大文字小文字に合わせる（比較は大文字小文字を無視しているため）
    let keys = remote_locale_keys(&reading.snapshot, reading.policy.as_ref());
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    patch::align_locale_keys(&mut metadata, &keys);
    patch::align_locale_keys(&mut policy, &keys);

    let screenshot_differs = comparison.differences.iter().any(|d| {
        matches!(
            d.target,
            Target::ScreenshotCount | Target::Screenshot { .. }
        )
    });
    let screenshots = match &expected.screenshots {
        Some(list) if screenshot_differs => {
            let plan = screenshots::plan(list, &reading.snapshot, remote);
            if plan.is_noop(&reading.snapshot) {
                None
            } else {
                let uploads = plan
                    .slots
                    .iter()
                    .filter_map(|s| match s {
                        SlotPlan::Create { file, .. } => Some(multipart_of("image", file)),
                        SlotPlan::Reuse { .. } => None,
                    })
                    .collect::<Result<Vec<_>>>()?;
                Some((plan, uploads))
            }
        }
        _ => None,
    };

    let icon = match &expected.icon {
        Some(icon)
            if comparison
                .differences
                .iter()
                .any(|d| d.target == Target::Icon) =>
        {
            Some(multipart_of("icon", &icon.path)?)
        }
        _ => None,
    };
    Ok(WritePlan {
        metadata,
        policy,
        screenshots,
        icon,
    })
}

/// 差分のある欄だけを書き換えて、読み直して一致を確かめる
pub fn push(
    client: &AmoClient<'_>,
    expected: &ExpectedAddon,
    progress: &Progress<'_>,
) -> Result<PushReport> {
    progress(&tr!("amo.reading_the_addon", addon = expected.addon));
    let reading = read(client, expected)?;
    check_gate(expected, &reading.snapshot)?;
    check_default_locale(expected, &reading.snapshot)?;

    let images = fetch_images(client, &image_urls(expected, &reading.snapshot, true))?;
    let remote = digests(&images, expected, &reading);
    let comparison = compare(
        expected,
        &reading.snapshot,
        reading.policy.as_ref(),
        &remote,
    );
    let mut report = PushReport::default();
    let (icon_problems, blocking): (Vec<_>, Vec<_>) = comparison
        .incomparable
        .iter()
        .cloned()
        .partition(|n| n.target == Target::Icon);
    if !blocking.is_empty() {
        return Err(Error::WriteBlocked(tr!(
            "amo.cannot_compare_so_nothing_was_written",
            addon = expected.addon,
            details = incomparable_lines(&blocking)
        )));
    }
    report.icon_skipped = icon_problems.into_iter().next().map(|n| n.reason);

    let plan = plan_writes(expected, &reading, &comparison, &remote)?;
    if plan.is_empty() {
        return Ok(report);
    }
    if plan.request_count() > WRITES_PER_MINUTE {
        progress(&tr!(
            "amo.many_writes_may_hit_the_rate_limit",
            count = plan.request_count(),
            limit = WRITES_PER_MINUTE
        ));
    }
    write(client, expected, &reading, plan, progress, &mut report)?;
    verify(client, expected, progress, report.icon_skipped.is_some())?;
    Ok(report)
}

fn write(
    client: &AmoClient<'_>,
    expected: &ExpectedAddon,
    reading: &Reading,
    plan: WritePlan,
    progress: &Progress<'_>,
    report: &mut PushReport,
) -> Result<()> {
    let writer = Writer {
        client,
        sent: Cell::new(0),
    };
    let endpoints = client.endpoints();
    let addon = expected.addon.as_str();
    let target = |tail: &str| endpoints.addon_target(addon, tail, "");

    if !plan.metadata.is_empty() {
        let fields: Vec<String> = plan
            .metadata
            .json
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        progress(&tr!("amo.writing_the_fields", fields = fields.join(", ")));
        writer.json(
            "PATCH addon",
            HttpMethod::Patch,
            target("/"),
            &plan.metadata.json,
        )?;
        report.steps.push(PushStep::Metadata(fields));
    }

    if !plan.policy.is_empty() {
        let locales: Vec<String> = plan.policy.json["privacy_policy"]
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        progress(trs!("amo.writing_the_privacy_policy"));
        writer.json(
            "PATCH eula_policy",
            HttpMethod::Patch,
            target("/eula_policy/"),
            &plan.policy.json,
        )?;
        report.steps.push(PushStep::PrivacyPolicy(locales));
    }

    if let Some((shots, uploads)) = plan.screenshots {
        progress(trs!("amo.writing_the_screenshots"));
        let step = write_screenshots(&writer, &reading.snapshot, addon, shots, uploads)?;
        report.steps.push(step);
    }

    if let Some(upload) = plan.icon {
        progress(trs!("amo.writing_the_icon"));
        writer.call(
            "PATCH icon",
            HttpMethod::Patch,
            target("/"),
            upload.body,
            Some(&upload.content_type),
        )?;
        report.steps.push(PushStep::Icon);
    }
    Ok(())
}

/// 作成の応答の `id` と `position`
fn created_preview(response: &ApiResponse) -> Result<(u64, Option<i64>)> {
    let json: Value = serde_json::from_str(&response.body).unwrap_or(Value::Null);
    match json.get("id").and_then(Value::as_u64) {
        Some(id) => Ok((id, json.get("position").and_then(Value::as_i64))),
        // 作成は受け付けられたが id が分からない。位置・キャプションを送れず、何が増えたかも特定できない
        None => Err(Error::OutcomeUnknown(http_failure(
            "POST previews",
            response,
        ))),
    }
}

/// 並びの 1 枚分（id・現在の position・送るキャプション）
type Entry<'a> = (u64, Option<i64>, &'a Vec<(String, String)>);

/// 作成 → 位置・キャプションの PATCH → 削除
fn write_screenshots(
    writer: &Writer<'_, '_>,
    snapshot: &AddonSnapshot,
    addon: &str,
    plan: ScreenshotPlan,
    uploads: Vec<Upload>,
) -> Result<PushStep> {
    let endpoints = writer.client.endpoints();
    let previews = |tail: &str| endpoints.addon_target(addon, &format!("/previews/{tail}"), "");
    let mut uploads = uploads.into_iter();
    // キャプションのキーは、応答にあるキーの大文字小文字に合わせる
    let keys = remote_locale_keys(snapshot, None);
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    // 並びの順の（id, 現在の position, 送るキャプション）
    let mut entries: Vec<Entry<'_>> = Vec::new();
    let mut created = 0;
    for slot in &plan.slots {
        match slot {
            SlotPlan::Reuse {
                preview_id,
                captions,
            } => {
                let position = snapshot
                    .previews
                    .iter()
                    .find(|p| p.id == *preview_id)
                    .map(|p| p.position);
                entries.push((*preview_id, position, captions));
            }
            SlotPlan::Create { captions, .. } => {
                let upload = uploads.next().expect("作成の数だけ用意してある");
                // 作成は 1 回だけ送る（送り直すと二重に作られる）
                let response = writer.call(
                    "POST previews",
                    HttpMethod::Post,
                    previews(""),
                    upload.body,
                    Some(&upload.content_type),
                )?;
                let (id, position) = created_preview(&response)?;
                created += 1;
                entries.push((id, position, captions));
            }
        }
    }

    // 並びが (position, id) の昇順になっていれば、位置は送らない
    let in_order = entries
        .windows(2)
        .all(|w| matches!((w[0].1, w[1].1), (Some(a), Some(b)) if (a, w[0].0) < (b, w[1].0)))
        && entries.iter().all(|e| e.1.is_some());
    let mut patched = 0;
    for (index, (id, position, captions)) in entries.iter().enumerate() {
        let index = index as i64;
        let mut body = Map::new();
        if !in_order && *position != Some(index) {
            body.insert("position".to_string(), json!(index));
        }
        if !captions.is_empty() {
            let map: Map<String, Value> = captions
                .iter()
                .map(|(code, text)| {
                    (
                        patch::canonical_locale(code, &keys),
                        Value::String(text.clone()),
                    )
                })
                .collect();
            body.insert("caption".to_string(), Value::Object(map));
        }
        if body.is_empty() {
            continue;
        }
        writer.json(
            "PATCH preview",
            HttpMethod::Patch,
            previews(&format!("{id}/")),
            &Value::Object(body),
        )?;
        patched += 1;
    }

    for id in &plan.deletes {
        writer.call(
            "DELETE preview",
            HttpMethod::Delete,
            previews(&format!("{id}/")),
            Vec::new(),
            None,
        )?;
    }
    Ok(PushStep::Screenshots {
        created,
        patched,
        deleted: plan.deletes.len(),
    })
}

/// 読み直して一致を確かめる。書き込んだ後なので、読めない・一致しないはいずれも結果不明（6）
fn verify(
    client: &AmoClient<'_>,
    expected: &ExpectedAddon,
    progress: &Progress<'_>,
    icon_skipped: bool,
) -> Result<()> {
    progress(trs!("amo.verifying"));
    let result = diff(client, expected, &|_| {}).map_err(|e| {
        Error::OutcomeUnknown(tr!(
            "amo.written_but_could_not_read_back",
            error = e.message()
        ))
    })?;
    let mut left: Vec<String> = result
        .comparison
        .differences
        .iter()
        .map(|d| d.target.label())
        .collect();
    left.extend(
        result
            .comparison
            .incomparable
            .iter()
            .filter(|n| !(icon_skipped && n.target == Target::Icon))
            .map(|n| format!("{}: {}", n.target.label(), n.reason)),
    );
    if left.is_empty() {
        Ok(())
    } else {
        Err(Error::OutcomeUnknown(tr!(
            "amo.written_but_does_not_match",
            details = left.join("\n")
        )))
    }
}
