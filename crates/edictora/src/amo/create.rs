//! AMO の新規作成（`edictora amo create`）の手順と、送る前の検査。
//!
//! 手順は、GUID が未使用であることの確認（GET）→ パッケージのアップロード → 検証の完了待ち → アドオンの作成
//! （`POST addons/addon/`。最初のバージョンを listed で送る＝審査待ち）→ 応答の確認。続けて呼び出し側が、ソースの
//! 添付（[`attach_source`]）と掲載情報の書き込み（[`super::services::push`]）を行う。
//!
//! 安全策:
//! - 通信の前に [`prepare`] で、設定・パッケージの manifest（gecko id が `--item` と一致）・ソースを確かめ、
//!   送るファイルも読み終える。
//! - 既にある GUID には何も送らない（終了コード 4）。`PUT` は使わない（既存の GUID だと新しいバージョンが公開されうる）。
//! - 作成の要求より前の失敗は確定した失敗（1）。アップロードは、送った後の切断・5xx でも 1（使われないアップロードは
//!   アドオンにならず、実行し直しても安全）。作成の要求の 5xx・切断・時間切れ・中断と、その後のすべての失敗は結果不明（6）。
//! - 自動の再試行はしない（検証の完了待ちの GET を繰り返すだけ）。

use std::path::Path;
use std::time::Instant;

use serde_json::Value;

use crate::amo_api::AmoClient;
use crate::error::{Error, Result};
use crate::net::winhttp::{HttpMethod, MultipartPart};
use crate::package::read_manifest;
use crate::util::escape_data_string;
use crate::{tr, trs};

use super::compare::normalize_text;
use super::expected::ExpectedAddon;
use super::patch;
use super::services::{Progress, Upload, Writer, build_upload, http_failure};

/// パッケージとソースの大きさの上限（AMO の上限と同じ 200 MB）
pub const MAX_UPLOAD_BYTES: u64 = 200_000_000;
/// 検証の失敗で表示するエラーの件数
const MAX_VALIDATION_ERRORS: usize = 5;

// ───────── AMO が新しいアドオンに付ける既定ロケール ─────────
//
// addons-server は manifest の `default_locale` を `find_language`（`src/olympia/amo/utils.py`）で解決し、
// 本番で有効な言語ならそれを、解決できない・有効でない・manifest に無いときは要求の言語（このツールは `lang` を
// 送らないので `en-US`）を既定ロケールにする（`src/olympia/addons/models.py` の `initialize_addon_from_upload`）。
// 表は 2026-12-21 に原文で確認した。

/// AMO の本番の言語（`src/olympia/core/languages.py` の `PROD_LANGUAGES`。コミット 1761cf0e42e0）
const PROD_LANGUAGES: [&str; 44] = [
    "cs", "de", "dsb", "el", "en-CA", "en-GB", "en-US", "es-AR", "es-CL", "es-ES", "es-MX", "fa",
    "fi", "fr", "fur", "fy-NL", "he", "hr", "hsb", "hu", "ia", "it", "ja", "ka", "kab", "ko",
    "nb-NO", "nl", "nn-NO", "pl", "pt-BR", "pt-PT", "ro", "ru", "sk", "sl", "sq", "sr", "sv-SE",
    "tr", "uk", "vi", "zh-CN", "zh-TW",
];
/// 短い言語コードの読み替え（`src/olympia/lib/settings_base.py` の `SHORTER_LANGUAGES`）
const SHORTER_LANGUAGES: [(&str, &str); 6] = [
    ("en", "en-US"),
    ("es", "es-ES"),
    ("ga", "ga-IE"),
    ("pt", "pt-PT"),
    ("sv", "sv-SE"),
    ("zh", "zh-CN"),
];
/// manifest から決まらないときの既定ロケール
const FALLBACK_LOCALE: &str = "en-US";

/// manifest のロケールを AMO の表記にする（短いコードの読み替え、`en_us` → `en-US`）
fn amo_locale_code(code: &str) -> String {
    if let Some((_, long)) = SHORTER_LANGUAGES.iter().find(|(short, _)| *short == code) {
        return (*long).to_string();
    }
    match code.split_once(['_', '-']) {
        Some((language, region)) => format!(
            "{}-{}",
            language.to_ascii_lowercase(),
            region.to_ascii_uppercase()
        ),
        None => code.to_ascii_lowercase(),
    }
}

/// 作成されるアドオンの既定ロケールの候補。先頭が表から予想した値。表が AMO の実際とずれても誤って
/// 拒否しないように、表記をそろえただけの manifest のロケールも候補にする
fn default_locale_candidates(manifest_locale: Option<&str>) -> Vec<String> {
    let declared = manifest_locale.map(amo_locale_code);
    let predicted = declared
        .as_deref()
        .filter(|code| PROD_LANGUAGES.contains(code))
        .unwrap_or(FALLBACK_LOCALE)
        .to_string();
    std::iter::once(predicted).chain(declared).collect()
}

/// 作成後の `push` が既定ロケールに求める欄（`services` の `check_default_locale` と同じ `name`・`summary`）が
/// 設定にそろっているか
fn has_name_and_summary(expected: &ExpectedAddon, code: &str) -> bool {
    expected
        .locales
        .iter()
        .find(|l| l.code.eq_ignore_ascii_case(code))
        .is_some_and(|l| {
            [&l.name, &l.summary].into_iter().all(|value| {
                value
                    .as_deref()
                    .is_some_and(|v| !normalize_text(v).is_empty())
            })
        })
}

/// 送る前に確かめ終えた作成の内容
pub struct CreatePlan {
    guid: String,
    /// manifest の version
    version: String,
    license: String,
    /// （ロケール, 値）
    names: Vec<(String, String)>,
    summaries: Vec<(String, String)>,
    categories: Vec<String>,
    package: Upload,
    source: Option<Upload>,
}

/// 作成されたアドオン（応答の値）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedAddon {
    pub guid: String,
    pub id: u64,
    pub slug: String,
    pub status: String,
    pub version: String,
}

/// アップロードの検証の状態
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadState {
    Processing,
    Valid,
    /// 検証に通らない（エラーの先頭の数件）
    Invalid(Vec<String>),
}

/// アドオンの GUID の形か（`{uuid}` か `x@y`。addons-server の `ADDON_GUID_PATTERN` と同じ。大文字も可）
pub fn is_addon_guid(value: &str) -> bool {
    let part = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'))
    };
    if let Some(inner) = value.strip_prefix('{').and_then(|v| v.strip_suffix('}')) {
        let groups: Vec<&str> = inner.split('-').collect();
        return groups.len() == 5
            && groups
                .iter()
                .zip([8, 4, 4, 4, 12])
                .all(|(g, len)| g.len() == len && g.bytes().all(|b| b.is_ascii_hexdigit()));
    }
    value
        .split_once('@')
        .is_some_and(|(name, host)| part(name) && !host.is_empty() && part(host))
}

/// ソースのアーカイブの拡張子から、送るときの（固定のファイル名, `Content-Type`）を決める。対象外は None
pub fn source_kind(path: &str) -> Option<(&'static str, &'static str)> {
    let lower = path.to_ascii_lowercase();
    [
        (".zip", "source.zip", "application/zip"),
        (".tar.gz", "source.tar.gz", "application/gzip"),
        (".tgz", "source.tgz", "application/gzip"),
        (".tar.bz2", "source.tar.bz2", "application/x-bzip2"),
    ]
    .into_iter()
    .find(|(extension, ..)| lower.ends_with(extension))
    .map(|(_, name, content_type)| (name, content_type))
}

/// アップロードの詳細の応答（`processed`・`valid`・`validation`）を解釈する。欄が無ければ None
pub fn upload_state(json: &Value) -> Option<UploadState> {
    if !json.get("processed")?.as_bool()? {
        return Some(UploadState::Processing);
    }
    if json.get("valid")?.as_bool()? {
        return Some(UploadState::Valid);
    }
    let errors = json
        .pointer("/validation/messages")
        .and_then(Value::as_array)
        .map(|messages| {
            messages
                .iter()
                .filter(|m| m["type"] == "error")
                .filter_map(|m| {
                    let message = m["message"].as_str()?;
                    Some(match m["file"].as_str() {
                        Some(file) => format!("{message} ({file})"),
                        None => message.to_string(),
                    })
                })
                .take(MAX_VALIDATION_ERRORS)
                .collect()
        })
        .unwrap_or_default();
    Some(UploadState::Invalid(errors))
}

/// アップロードの作成の応答から uuid を取り出す（パスに使うので、英数字と `-` だけ）
fn upload_uuid(body: &str) -> Option<String> {
    let json: Value = serde_json::from_str(body).ok()?;
    let uuid = json.get("uuid")?.as_str()?;
    (!uuid.is_empty() && uuid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        .then(|| uuid.to_string())
}

/// 作成の応答を読む。`version` が無ければ manifest の版を使う
fn created_addon(body: &str, manifest_version: &str) -> Option<CreatedAddon> {
    let json: Value = serde_json::from_str(body).ok()?;
    Some(CreatedAddon {
        guid: json.get("guid")?.as_str()?.to_string(),
        id: json.get("id")?.as_u64()?,
        slug: json.get("slug")?.as_str()?.to_string(),
        status: json.get("status")?.as_str()?.to_string(),
        version: json
            .pointer("/version/version")
            .and_then(Value::as_str)
            .unwrap_or(manifest_version)
            .to_string(),
    })
}

/// 200 MB 以下の空でないファイルを、部品にして読む
fn file_part(name: &str, filename: &str, content_type: &str, path: &Path) -> Result<MultipartPart> {
    let unreadable = |e: std::io::Error| {
        Error::Config(tr!(
            "amo.create_cannot_read_the_file",
            path = path.display(),
            error = e
        ))
    };
    let meta = std::fs::metadata(path).map_err(unreadable)?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_UPLOAD_BYTES {
        return Err(Error::Config(tr!(
            "amo.create_file_size_is_not_valid",
            path = path.display()
        )));
    }
    Ok(MultipartPart {
        name: name.to_string(),
        // ファイル名は固定にする（ローカルのファイル名を送らない）
        filename: Some(filename.to_string()),
        content_type: Some(content_type.to_string()),
        data: std::fs::read(path).map_err(unreadable)?,
    })
}

/// 通信の前の検査と、送る本文の用意。`expected` は `--item` の GUID に一致する設定のエントリ
pub fn prepare(
    expected: &ExpectedAddon,
    guid: &str,
    package: &Path,
    license: &str,
    source: Option<&Path>,
) -> Result<CreatePlan> {
    let categories = expected.categories.clone().unwrap_or_default();
    if categories.is_empty() {
        return Err(Error::Config(tr!(
            "amo.create_needs_categories",
            addon = guid
        )));
    }
    let collect = |value: fn(&super::expected::ExpectedLocale) -> Option<&String>| {
        expected
            .locales
            .iter()
            .filter_map(|l| value(l).map(|v| (l.code.clone(), v.clone())))
            .collect::<Vec<_>>()
    };
    let names = collect(|l| l.name.as_ref());
    let summaries = collect(|l| l.summary.as_ref());
    if names.is_empty() || summaries.is_empty() {
        return Err(Error::Config(tr!(
            "amo.create_needs_name_and_summary",
            addon = guid
        )));
    }

    let is_xpi = package
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("xpi"));
    let filename = if is_xpi { "addon.xpi" } else { "addon.zip" };
    let part = file_part("upload", filename, "application/zip", package)?;
    let manifest = read_manifest(&part.data).map_err(|e| {
        Error::Config(tr!(
            "amo.create_cannot_read_the_package",
            path = package.display(),
            error = e
        ))
    })?;
    match manifest.gecko_id.as_deref() {
        None => {
            return Err(Error::Config(tr!(
                "amo.create_manifest_has_no_gecko_id",
                path = package.display()
            )));
        }
        Some(id) if id != guid => {
            return Err(Error::Config(tr!(
                "amo.create_gecko_id_does_not_match",
                actual = id,
                expected = guid
            )));
        }
        Some(_) => {}
    }
    // 無いまま作成すると、取り消せない作成の後の `push` が止まる（終了コード 6）
    let default_locales = default_locale_candidates(manifest.default_locale.as_deref());
    if !default_locales
        .iter()
        .any(|code| has_name_and_summary(expected, code))
    {
        return Err(Error::Config(tr!(
            "amo.create_needs_default_locale",
            addon = guid,
            locale = default_locales[0]
        )));
    }
    let version = manifest
        .version
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| {
            Error::Config(tr!(
                "amo.create_manifest_has_no_version",
                path = package.display()
            ))
        })?;
    let channel = MultipartPart {
        name: "channel".to_string(),
        filename: None,
        content_type: None,
        data: b"listed".to_vec(),
    };
    let package = build_upload(&[part, channel])?;

    let source = match source {
        Some(path) => {
            let (filename, content_type) =
                source_kind(&path.to_string_lossy()).ok_or_else(|| {
                    Error::Config(tr!(
                        "amo.create_source_extension_is_not_supported",
                        value = path.display()
                    ))
                })?;
            let part = file_part("source", filename, content_type, path)?;
            Some(build_upload(&[part])?)
        }
        None => None,
    };

    Ok(CreatePlan {
        guid: guid.to_string(),
        version,
        license: license.to_string(),
        names,
        summaries,
        categories,
        package,
        source,
    })
}

/// アドオンを作成する。返すのは、作成されたアドオンと、まだ送っていないソース
pub fn create(
    client: &AmoClient<'_>,
    plan: CreatePlan,
    progress: &Progress<'_>,
) -> Result<(CreatedAddon, Option<Upload>)> {
    let endpoints = client.endpoints();
    let guid = plan.guid.as_str();

    progress(&tr!("amo.create_checking_the_id", addon = guid));
    let response = client.get(guid, "/")?;
    match response.status {
        404 => {}
        200 => {
            return Err(Error::WriteBlocked(tr!(
                "amo.create_the_addon_already_exists",
                addon = guid
            )));
        }
        _ => return Err(Error::Api(http_failure("GET addon", &response))),
    }

    progress(trs!("amo.create_uploading_the_package"));
    let uuid = upload_package(client, plan.package)?;

    progress(trs!("amo.create_waiting_for_validation"));
    wait_for_validation(client, &uuid)?;

    progress(trs!("amo.create_creating_the_addon"));
    let body = patch::build_create_body(
        &plan.names,
        &plan.summaries,
        &plan.categories,
        &uuid,
        &plan.license,
    )
    .map_err(|e| {
        // アップロードは送った後なので、設定の誤り（通信前の 2）ではなく 1 にする
        Error::Api(tr!(
            "amo.cannot_build_the_request",
            addon = guid,
            detail = format!("{e:?}")
        ))
    })?;
    let response = Writer::new(client, 0).json(
        "POST addon",
        HttpMethod::Post,
        endpoints.target("addons/addon/", ""),
        &body,
    )?;

    // ここから先は作成済みなので、失敗はすべて結果不明
    let created = created_addon(&response.body, &plan.version)
        .ok_or_else(|| Error::OutcomeUnknown(http_failure("POST addon", &response)))?;
    if created.guid != plan.guid {
        return Err(Error::OutcomeUnknown(tr!(
            "amo.create_the_response_has_another_id",
            expected = guid,
            actual = created.guid
        )));
    }
    Ok((created, plan.source))
}

/// パッケージをアップロードして uuid を返す。失敗は送った後でも確定した失敗（1）にする。中断は 130
fn upload_package(client: &AmoClient<'_>, upload: Upload) -> Result<String> {
    let response = client
        .send_upload(
            HttpMethod::Post,
            client.endpoints().target("addons/upload/", ""),
            upload.body,
            &upload.content_type,
        )
        .map_err(|e| match e {
            Error::OutcomeUnknown(_) if client.cancel().is_cancelled() => Error::Cancelled,
            Error::OutcomeUnknown(m) => Error::Api(m),
            e => e,
        })?;
    if !response.is_success() {
        return Err(Error::Api(http_failure("POST upload", &response)));
    }
    upload_uuid(&response.body).ok_or_else(|| Error::Api(http_failure("POST upload", &response)))
}

/// 検証が終わるまで、間隔をあけて読み直す（上限を超えたら失敗）
fn wait_for_validation(client: &AmoClient<'_>, uuid: &str) -> Result<()> {
    let (interval, limit) = client.endpoints().poll();
    let target = client
        .endpoints()
        .target(&format!("addons/upload/{uuid}/"), "");
    let deadline = Instant::now() + limit;
    loop {
        let response = client.get_target(target.clone())?;
        let state = serde_json::from_str::<Value>(&response.body)
            .ok()
            .filter(|_| response.is_success())
            .and_then(|json| upload_state(&json))
            .ok_or_else(|| Error::Api(http_failure("GET upload", &response)))?;
        match state {
            UploadState::Valid => return Ok(()),
            UploadState::Invalid(errors) => {
                return Err(Error::Api(tr!(
                    "amo.create_validation_failed",
                    details = errors.join("\n")
                )));
            }
            UploadState::Processing => {}
        }
        if Instant::now() >= deadline {
            return Err(Error::Api(tr!(
                "amo.create_validation_timed_out",
                seconds = limit.as_secs()
            )));
        }
        client.cancel().sleep(interval)?;
    }
}

/// 作成したバージョンへソースを添付する（作成の要求の `version` には指定できないため、後から PATCH する）
pub fn attach_source(client: &AmoClient<'_>, created: &CreatedAddon, source: Upload) -> Result<()> {
    let target = client.endpoints().addon_target(
        &created.guid,
        &format!("/versions/v{}/", escape_data_string(&created.version)),
        "",
    );
    Writer::new(client, 1).upload(
        "PATCH source",
        HttpMethod::Patch,
        target,
        source.body,
        &source.content_type,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn guidは波括弧のuuidかアットマーク形式() {
        for ok in [
            "{01234567-89ab-cdef-0123-456789ABCDEF}",
            "my-addon@example.com",
            "@host",
            "A_b.c@d-e",
        ] {
            assert!(is_addon_guid(ok), "{ok}");
        }
        for ng in [
            "",
            "my-addon",
            "12345",
            "a@",
            "a@b@c",
            "a b@c",
            "{01234567-89ab-cdef-0123-456789abcde}",
            "{01234567-89ab-cdef-0123456789abcdef-}",
            "{g1234567-89ab-cdef-0123-456789abcdef}",
            "01234567-89ab-cdef-0123-456789abcdef",
            "{a@b}",
        ] {
            assert!(!is_addon_guid(ng), "{ng}");
        }
    }

    #[test]
    fn ソースは対応する拡張子だけで_名前は固定() {
        for (path, name) in [
            ("C:\\x\\Src.ZIP", "source.zip"),
            ("a.tar.gz", "source.tar.gz"),
            ("a.tgz", "source.tgz"),
            ("a.tar.bz2", "source.tar.bz2"),
        ] {
            assert_eq!(source_kind(path).map(|k| k.0), Some(name), "{path}");
        }
        for path in ["a.7z", "a.gz", "a.tar", "zip"] {
            assert_eq!(source_kind(path), None, "{path}");
        }
    }

    #[test]
    fn アップロードの状態を判定する() {
        let state = |j: Value| upload_state(&j);
        assert_eq!(
            state(json!({ "processed": false, "valid": false })),
            Some(UploadState::Processing)
        );
        assert_eq!(
            state(json!({ "processed": true, "valid": true })),
            Some(UploadState::Valid)
        );
        let messages: Vec<Value> = (0..8)
            .map(|i| json!({ "type": "error", "message": format!("e{i}"), "file": "m.js" }))
            .chain([json!({ "type": "warning", "message": "w" })])
            .collect();
        let Some(UploadState::Invalid(errors)) = state(
            json!({ "processed": true, "valid": false, "validation": { "messages": messages } }),
        ) else {
            panic!("検証の失敗になるはず");
        };
        assert_eq!(errors.len(), MAX_VALIDATION_ERRORS);
        assert_eq!(errors[0], "e0 (m.js)");
        assert_eq!(
            state(json!({ "processed": true, "valid": false, "validation": null })),
            Some(UploadState::Invalid(Vec::new()))
        );
        for broken in [json!({}), json!({ "processed": true }), json!(null)] {
            assert_eq!(state(broken.clone()), None, "{broken}");
        }
    }
}
