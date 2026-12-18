//! WinHTTP を FFI で直接使う、最小限の HTTP クライアント（HTTP/TLS crate は使わない。AGENTS.md の規約）。
//!
//! 自動更新のフィード取得・パッケージのダウンロード（`update`）、掲載画像の原本の取得（`images::fetch`）、
//! Chrome Web Store API（`cws_api`）・Firefox アドオン（AMO）の API（`amo_api`）が使う。要求は GET・DELETE（本文なし）と、
//! メモリ上の本文を 1 回で送る POST・PATCH だけ（ストリーミング・分割送信・PUT などは持たない）。
//! multipart/form-data の本文は [`build_multipart`] でメモリ上に組み立て、POST（AMO ではアイコンの PATCH も）の本文として 1 回で送る。守る性質:
//! - 平文（http）は 127.0.0.1 だけに限る（テスト用の偽サーバー向け）。本番の接続先は各利用側の固定値。
//! - リダイレクトは無効にする（Authorization などのヘッダーを別のホストへ運ばない・配信元を勝手に変えない）。
//!   3xx はそのままステータスとして返し、利用側が失敗として扱う。
//! - 応答の本文には上限を設ける（メモリへ受けるときは [`ResponseSink::Memory`] の `max_bytes`、
//!   ファイルへ受けるときは [`ResponseSink::File`] の `max_bytes`）。
//! - WinHTTP の同期呼び出しはブロックするので、ワーカースレッドで実行する。呼び出し側は短い間隔で
//!   中断（Ctrl+C）と全体の期限を確かめ、中断なら [`HttpError::Cancelled`]、期限切れなら [`HttpError::TimedOut`] で抜ける
//!   （何秒待ったと伝えるかは利用側が決める）。
//!   抜けた後のワーカーは、読み取りの合間に中止の合図を見て止まるか、WinHTTP 側のタイムアウトで自然に終わる
//!   （プロセス終了でも止まる）。
//! - ヘッダー（秘密を含みうる）と要求の本文（OAuth の client_secret・refresh_token を運ぶ）は、エラー文・ログ・Debug 表示に出さない。
//!   そのため [`HttpRequest`] は Debug を導出しない。
//! - POST・PATCH の本文は `Content-Type` などのヘッダーを呼び出し側が渡す。本文が空の POST にも `Content-Length: 0` が付くこと
//!   （偽サーバーのテストで確認済み）。POST・PATCH・DELETE の通信失敗・期限切れ・中断は、サーバーが処理した後かもしれないので、
//!   呼び出し側が「結果不明」として扱う。
//! - エラー文は「{service} への通信で…」の形にし、どの相手との通信かを利用者に示す（service は呼び出し側が渡す）。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::cancel::CancelToken;

/// 接続先
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpTarget {
    /// HTTPS なら true。false（平文）は 127.0.0.1 のときだけ許す
    pub secure: bool,
    /// ホスト名
    pub host: String,
    /// ポート
    pub port: u16,
    /// パス（`/` から始まる。クエリ文字列を含めてよい）
    pub path: String,
}

/// 要求の種類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    /// 取得（本文は送れない）
    Get,
    /// 本文をメモリから 1 回で送る
    Post,
    /// 部分更新。本文をメモリから 1 回で送る
    Patch,
    /// 削除（本文は送れない）
    Delete,
}

impl HttpMethod {
    fn verb(self) -> &'static str {
        match self {
            HttpMethod::Get => "GET",
            HttpMethod::Post => "POST",
            HttpMethod::Patch => "PATCH",
            HttpMethod::Delete => "DELETE",
        }
    }

    /// 本文を送れない種類か（GET・DELETE）
    fn forbids_body(self) -> bool {
        matches!(self, HttpMethod::Get | HttpMethod::Delete)
    }
}

/// multipart/form-data の部品 1 つ
pub struct MultipartPart {
    /// フォームの欄名
    pub name: String,
    /// ファイル名（ファイルの部品のときだけ）
    pub filename: Option<String>,
    /// 部品の `Content-Type`（ファイルの部品のとき。None なら付けない）
    pub content_type: Option<String>,
    /// 部品の中身
    pub data: Vec<u8>,
}

impl std::fmt::Debug for MultipartPart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // 中身は出さない（秘密を含みうる）
        f.debug_struct("MultipartPart")
            .field("name", &self.name)
            .field("data_len", &self.data.len())
            .finish()
    }
}

/// 組み立てた multipart/form-data（`Content-Type` の値と本文）
pub struct MultipartBody {
    /// `multipart/form-data; boundary=…`
    pub content_type: String,
    /// 本文
    pub body: Vec<u8>,
}

/// 境界文字列の長さの範囲
const MULTIPART_BOUNDARY_LEN: std::ops::RangeInclusive<usize> = 16..=70;

/// multipart/form-data の本文を組み立てる。
///
/// `boundary` は呼び出し側が（乱数から）決める。ASCII の英数字・`-`・`_` の 16〜70 文字で、どの部品の中身にも
/// 現れてはならない（現れたら失敗するので、呼び出し側は別の境界で作り直す）。欄名・ファイル名・`Content-Type` に
/// 引用符・改行・NUL を含めてはならない（ヘッダーの注入を防ぐ）。部品は 1 つ以上要る。
pub fn build_multipart(boundary: &str, parts: &[MultipartPart]) -> Result<MultipartBody, String> {
    if !MULTIPART_BOUNDARY_LEN.contains(&boundary.len())
        || !boundary
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(crate::trs!("net.the_multipart_boundary_is_not_usable").to_string());
    }
    if parts.is_empty() {
        return Err(crate::trs!("net.a_multipart_form_needs_at_least_one_part").to_string());
    }
    let delimiter = format!("--{boundary}");
    let unsafe_header_char = |s: &str| s.chars().any(|c| matches!(c, '"' | '\r' | '\n' | '\0'));
    let mut body = Vec::new();
    for part in parts {
        let header_values = [
            Some(part.name.as_str()),
            part.filename.as_deref(),
            part.content_type.as_deref(),
        ];
        // 欄名は空にできない。値は出さない（秘密を含みうるため）
        if part.name.is_empty()
            || header_values
                .iter()
                .flatten()
                .any(|v| unsafe_header_char(v))
        {
            return Err(crate::trs!("net.a_multipart_part_header_is_not_valid").to_string());
        }
        if part
            .data
            .windows(delimiter.len())
            .any(|w| w == delimiter.as_bytes())
        {
            return Err(crate::trs!("net.the_multipart_boundary_is_not_usable").to_string());
        }
        body.extend_from_slice(delimiter.as_bytes());
        body.extend_from_slice(b"\r\nContent-Disposition: form-data; name=\"");
        body.extend_from_slice(part.name.as_bytes());
        body.push(b'"');
        if let Some(filename) = &part.filename {
            body.extend_from_slice(b"; filename=\"");
            body.extend_from_slice(filename.as_bytes());
            body.push(b'"');
        }
        body.extend_from_slice(b"\r\n");
        if let Some(content_type) = &part.content_type {
            body.extend_from_slice(b"Content-Type: ");
            body.extend_from_slice(content_type.as_bytes());
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(&part.data);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(delimiter.as_bytes());
    body.extend_from_slice(b"--\r\n");
    Ok(MultipartBody {
        content_type: format!("multipart/form-data; boundary={boundary}"),
        body,
    })
}

/// 要求 1 回分（フィード・パッケージ・画像の取得、API の GET / POST / PATCH / DELETE）。
/// ヘッダーと本文に秘密を含みうるので Debug は導出しない
pub struct HttpRequest {
    /// 要求の種類
    pub method: HttpMethod,
    /// 接続先
    pub target: HttpTarget,
    /// 送る本文（POST・PATCH のときだけ。GET・DELETE では空でなければならない。`u32::MAX` バイトまで）
    pub body: Vec<u8>,
    /// 追加ヘッダー（`名前: 値`）。CR・LF・NUL を含めてはならない
    pub headers: Vec<String>,
    /// 名前解決・接続・送信・受信それぞれのタイムアウト（WinHTTP の操作ごと）
    pub timeout: Duration,
    /// 呼び出し全体の期限（これを過ぎたら待つのをやめる）
    pub total_timeout: Duration,
    /// エラー文に出す相手の名前（例 `更新の配信元`）
    pub service: &'static str,
}

/// 応答本文の受け先
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResponseSink {
    /// メモリへ受ける（`max_bytes` を超えたら失敗）
    Memory { max_bytes: usize },
    /// ファイルへ書く（ステータスが 200 のときだけ。`max_bytes` を超えたら失敗）。
    /// ファイルは新規作成または切り詰めて書く。失敗時に残った途中のファイルは呼び出し側が片付ける
    File { path: PathBuf, max_bytes: u64 },
}

/// 応答
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    /// HTTP ステータスコード
    pub status: u16,
    /// 本文（[`ResponseSink::Memory`] のとき。ファイルへ受けたときは空）
    pub body: Vec<u8>,
    /// 受け取った本文のバイト数（ファイルへ書いた量を含む）
    pub received_bytes: u64,
}

/// 失敗
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpError {
    /// 利用者による中断（Ctrl+C）
    Cancelled,
    /// 全体の期限（`total_timeout`）までに応答が返らなかった
    TimedOut,
    /// 通信の失敗（接続不可・タイムアウト・上限超え・検証エラーなど）。ヘッダーの値は含まない
    Failed(String),
}

/// 中断を待ちの合間に確かめる間隔
const CANCEL_POLL: Duration = Duration::from_millis(50);

/// 要求を送り、応答を受け取る
pub fn send(
    request: HttpRequest,
    sink: ResponseSink,
    cancel: &CancelToken,
) -> Result<HttpResponse, HttpError> {
    validate(&request).map_err(HttpError::Failed)?;
    if cancel.is_cancelled() {
        return Err(HttpError::Cancelled);
    }

    let total_timeout = request.total_timeout;
    // ワーカーが読み取りの合間に見る「やめて」の合図（中断・期限切れのとき呼び出し側が立てる）
    let abandon = Arc::new(AtomicBool::new(false));
    let worker_abandon = Arc::clone(&abandon);
    let worker_cancel = cancel.clone();
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("edictora-winhttp".to_string())
        .spawn(move || {
            let stop =
                move || worker_abandon.load(Ordering::SeqCst) || worker_cancel.is_cancelled();
            // 受け手が先に抜けていたら送れないが、それで構わない
            let _ = tx.send(sys::send_blocking(&request, &sink, &stop));
        })
        .map_err(|e| {
            HttpError::Failed(crate::tr!(
                "net.could_not_create_the_network_thread",
                error = e
            ))
        })?;

    let deadline = Instant::now() + total_timeout;
    loop {
        if cancel.is_cancelled() {
            abandon.store(true, Ordering::SeqCst);
            return Err(HttpError::Cancelled);
        }
        match rx.recv_timeout(CANCEL_POLL) {
            Ok(result) => return result.map_err(HttpError::Failed),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if Instant::now() >= deadline {
                    abandon.store(true, Ordering::SeqCst);
                    return Err(HttpError::TimedOut);
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(HttpError::Failed(
                    crate::trs!("net.the_network_thread_terminated_abnormally").to_string(),
                ));
            }
        }
    }
}

/// 送る前の検査（平文は 127.0.0.1 だけ、ヘッダーに改行を含めない）
fn validate(request: &HttpRequest) -> Result<(), String> {
    let t = &request.target;
    if !t.secure && t.host != "127.0.0.1" {
        return Err(crate::trs!("net.plain_http_can_only_be_sent_to").to_string());
    }
    if t.host.is_empty() || !t.path.starts_with('/') {
        return Err(crate::trs!("net.the_destination_is_not_valid").to_string());
    }
    if t.path.chars().any(|c| c.is_control() || c == ' ') {
        return Err(crate::trs!("net.the_destination_path_contains_spaces_or_control").to_string());
    }
    // 値は出さない（トークンを含みうるため）
    if request
        .headers
        .iter()
        .any(|h| h.contains('\r') || h.contains('\n') || h.contains('\0'))
    {
        return Err(crate::trs!("net.a_header_contains_line_breaks_or_other").to_string());
    }
    if request.timeout.is_zero() || request.total_timeout.is_zero() {
        return Err(crate::trs!("net.the_timeout_is_0").to_string());
    }
    // 本文は GET・DELETE には付けられない。WinHTTP の本文の長さは 32 ビット
    if request.method.forbids_body() && !request.body.is_empty() {
        return Err(crate::trs!("net.a_get_or_delete_request_cannot_have_a_body").to_string());
    }
    if u32::try_from(request.body.len()).is_err() {
        return Err(crate::trs!("net.the_request_body_is_too_large").to_string());
    }
    Ok(())
}

#[cfg(windows)]
mod sys {
    //! WinHTTP の宣言と同期の送受信の本体（ワーカースレッドで呼ぶ）

    use std::ffi::c_void;
    use std::io::Write;
    use std::ptr::{null, null_mut};

    use super::{HttpRequest, HttpResponse, ResponseSink};

    type HInternet = *mut c_void;

    const WINHTTP_ACCESS_TYPE_NO_PROXY: u32 = 1;
    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_OPTION_DISABLE_FEATURE: u32 = 63;
    const WINHTTP_DISABLE_REDIRECTS: u32 = 0x0000_0002;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
    /// ヘッダー文字列が NUL 終端であることを示す長さ（-1L）
    const NUL_TERMINATED: u32 = u32::MAX;
    /// ファイルへ受けるときに 1 回で読む上限（中止の合図を見る間隔にもなる）
    const FILE_CHUNK: u32 = 256 * 1024;

    #[link(name = "winhttp")]
    unsafe extern "system" {
        fn WinHttpOpen(
            agent: *const u16,
            access_type: u32,
            proxy: *const u16,
            proxy_bypass: *const u16,
            flags: u32,
        ) -> HInternet;
        fn WinHttpSetTimeouts(
            handle: HInternet,
            resolve: i32,
            connect: i32,
            send: i32,
            receive: i32,
        ) -> i32;
        fn WinHttpConnect(
            session: HInternet,
            server: *const u16,
            port: u16,
            reserved: u32,
        ) -> HInternet;
        fn WinHttpOpenRequest(
            connect: HInternet,
            verb: *const u16,
            object_name: *const u16,
            version: *const u16,
            referrer: *const u16,
            accept_types: *const *const u16,
            flags: u32,
        ) -> HInternet;
        fn WinHttpSetOption(
            handle: HInternet,
            option: u32,
            buffer: *const c_void,
            length: u32,
        ) -> i32;
        fn WinHttpSendRequest(
            request: HInternet,
            headers: *const u16,
            headers_length: u32,
            optional: *const c_void,
            optional_length: u32,
            total_length: u32,
            context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(request: HInternet, reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            request: HInternet,
            info_level: u32,
            name: *const u16,
            buffer: *mut c_void,
            buffer_length: *mut u32,
            index: *mut u32,
        ) -> i32;
        fn WinHttpQueryDataAvailable(request: HInternet, available: *mut u32) -> i32;
        fn WinHttpReadData(
            request: HInternet,
            buffer: *mut c_void,
            to_read: u32,
            read: *mut u32,
        ) -> i32;
        fn WinHttpCloseHandle(handle: HInternet) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLastError() -> u32;
    }

    /// WinHTTP のハンドル（drop で閉じる）
    struct Handle(HInternet);

    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: WinHttpOpen 系が返した有効なハンドルを 1 回だけ閉じる
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 失敗した API 名と GetLastError を、利用者に分かる文にする（ヘッダーや本文は含めない）
    fn failure(service: &str, api: &str) -> String {
        // SAFETY: 引数なしの読み取り
        let code = unsafe { GetLastError() };
        let hint = match code {
            12002 => crate::trs!("net.the_request_timed_out"),
            12007 => crate::trs!("net.the_server_name_could_not_be_resolved"),
            12017 => crate::trs!("net.the_request_was_cancelled"),
            12029 => crate::trs!("net.the_server_could_not_be_reached"),
            12030 => crate::trs!("net.the_connection_was_lost"),
            12152 => crate::trs!("net.the_server_response_was_invalid"),
            12175 => crate::trs!("net.tls_certificate_validation_failed"),
            _ => crate::trs!("net.the_request_failed"),
        };
        crate::tr!(
            "net.communication_with_failed_winhttp_error",
            service = service,
            hint = hint,
            api = api,
            code = code
        )
    }

    fn ok(result: i32, service: &str, api: &str) -> Result<(), String> {
        if result != 0 {
            Ok(())
        } else {
            Err(failure(service, api))
        }
    }

    fn handle(h: HInternet, service: &str, api: &str) -> Result<Handle, String> {
        if h.is_null() {
            Err(failure(service, api))
        } else {
            Ok(Handle(h))
        }
    }

    /// 同期で送受信する（ブロックする）。`stop` が true を返したら読み取りの合間に止める
    pub fn send_blocking(
        request: &HttpRequest,
        sink: &ResponseSink,
        stop: &dyn Fn() -> bool,
    ) -> Result<HttpResponse, String> {
        let service = request.service;
        let target = &request.target;
        let timeout_ms = i32::try_from(request.timeout.as_millis()).unwrap_or(i32::MAX);

        let agent = wide(concat!("Edictora/", env!("CARGO_PKG_VERSION")));
        // 127.0.0.1（テスト）はプロキシを通さない。本番は OS のプロキシ設定に従う
        let access = if target.secure {
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
        } else {
            WINHTTP_ACCESS_TYPE_NO_PROXY
        };

        // SAFETY: 以下の WinHTTP 呼び出しには、NUL 終端の UTF-16 文字列と、この関数内で生きている
        // バッファ・ハンドルだけを渡す。ハンドルは Handle の drop で逆順に閉じる
        unsafe {
            let session = handle(
                WinHttpOpen(agent.as_ptr(), access, null(), null(), 0),
                service,
                "WinHttpOpen",
            )?;
            ok(
                WinHttpSetTimeouts(session.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms),
                service,
                "WinHttpSetTimeouts",
            )?;

            let host = wide(&target.host);
            let connect = handle(
                WinHttpConnect(session.0, host.as_ptr(), target.port, 0),
                service,
                "WinHttpConnect",
            )?;

            let verb = wide(request.method.verb());
            let path = wide(&target.path);
            let flags = if target.secure {
                WINHTTP_FLAG_SECURE
            } else {
                0
            };
            let req = handle(
                WinHttpOpenRequest(
                    connect.0,
                    verb.as_ptr(),
                    path.as_ptr(),
                    null(),
                    null(),
                    null(),
                    flags,
                ),
                service,
                "WinHttpOpenRequest",
            )?;

            // リダイレクトを追わない（ヘッダーを別ホストへ運ばない・配信元を勝手に変えない）
            let disable = WINHTTP_DISABLE_REDIRECTS;
            ok(
                WinHttpSetOption(
                    req.0,
                    WINHTTP_OPTION_DISABLE_FEATURE,
                    (&disable as *const u32).cast(),
                    std::mem::size_of::<u32>() as u32,
                ),
                service,
                "WinHttpSetOption",
            )?;

            let headers = wide(&request.headers.join("\r\n"));
            let (headers_ptr, headers_len) = if request.headers.is_empty() {
                (null(), 0)
            } else {
                (headers.as_ptr(), NUL_TERMINATED)
            };
            // 本文は 1 回で送る（長さは validate で u32 に収まると確かめ済み）。GET と空の POST は本文なし
            let body_len = request.body.len() as u32;
            let body_ptr: *const c_void = if request.body.is_empty() {
                null()
            } else {
                request.body.as_ptr().cast()
            };
            ok(
                WinHttpSendRequest(
                    req.0,
                    headers_ptr,
                    headers_len,
                    body_ptr,
                    body_len,
                    body_len,
                    0,
                ),
                service,
                "WinHttpSendRequest",
            )?;
            ok(
                WinHttpReceiveResponse(req.0, null_mut()),
                service,
                "WinHttpReceiveResponse",
            )?;

            let mut status: u32 = 0;
            let mut size = std::mem::size_of::<u32>() as u32;
            ok(
                WinHttpQueryHeaders(
                    req.0,
                    WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                    null(),
                    (&mut status as *mut u32).cast(),
                    &mut size,
                    null_mut(),
                ),
                service,
                "WinHttpQueryHeaders",
            )?;
            let status = u16::try_from(status).unwrap_or(0);

            match sink {
                ResponseSink::Memory { max_bytes } => {
                    let body = read_to_memory(req.0, service, *max_bytes, stop)?;
                    Ok(HttpResponse {
                        status,
                        received_bytes: body.len() as u64,
                        body,
                    })
                }
                ResponseSink::File { path, max_bytes } => {
                    // 200 以外の本文（エラーページなど）はファイルにしない
                    if status != 200 {
                        return Ok(HttpResponse {
                            status,
                            body: Vec::new(),
                            received_bytes: 0,
                        });
                    }
                    let mut file = std::fs::File::create(path).map_err(|e| {
                        crate::tr!(
                            "net.could_not_create_the_download_file",
                            path = path.display(),
                            error = e
                        )
                    })?;
                    let written = read_to_file(req.0, service, &mut file, *max_bytes, stop)?;
                    file.flush().and_then(|_| file.sync_all()).map_err(|e| {
                        crate::tr!(
                            "net.could_not_finish_writing_the_downloaded_file",
                            error = e
                        )
                    })?;
                    Ok(HttpResponse {
                        status,
                        body: Vec::new(),
                        received_bytes: written,
                    })
                }
            }
        }
    }

    /// 本文をメモリへ読む（上限つき）
    ///
    /// # Safety
    /// `req` は有効な要求ハンドル
    unsafe fn read_to_memory(
        req: HInternet,
        service: &str,
        max_bytes: usize,
        stop: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>, String> {
        let mut body: Vec<u8> = Vec::new();
        loop {
            if stop() {
                return Err(crate::tr!(
                    "net.receiving_from_was_aborted",
                    service = service
                ));
            }
            let mut available: u32 = 0;
            // SAFETY: 呼び出し側が有効なハンドルを渡す。available はこの関数内の変数
            ok(
                unsafe { WinHttpQueryDataAvailable(req, &mut available) },
                service,
                "WinHttpQueryDataAvailable",
            )?;
            if available == 0 {
                break;
            }
            if body.len() + available as usize > max_bytes {
                return Err(crate::tr!(
                    "net.the_response_from_is_too_large_exceeded",
                    service = service,
                    max_bytes = max_bytes
                ));
            }
            let start = body.len();
            body.resize(start + available as usize, 0);
            let mut read: u32 = 0;
            // SAFETY: body[start..] は available バイトの書き込み可能な領域
            ok(
                unsafe {
                    WinHttpReadData(req, body[start..].as_mut_ptr().cast(), available, &mut read)
                },
                service,
                "WinHttpReadData",
            )?;
            body.truncate(start + read as usize);
            if read == 0 {
                break;
            }
        }
        Ok(body)
    }

    /// 本文をファイルへ書く（上限つき）。書いたバイト数を返す
    ///
    /// # Safety
    /// `req` は有効な要求ハンドル
    unsafe fn read_to_file(
        req: HInternet,
        service: &str,
        file: &mut std::fs::File,
        max_bytes: u64,
        stop: &dyn Fn() -> bool,
    ) -> Result<u64, String> {
        let mut buffer = vec![0u8; FILE_CHUNK as usize];
        let mut written: u64 = 0;
        loop {
            if stop() {
                return Err(crate::tr!(
                    "net.downloading_from_was_aborted",
                    service = service
                ));
            }
            let mut available: u32 = 0;
            // SAFETY: 呼び出し側が有効なハンドルを渡す
            ok(
                unsafe { WinHttpQueryDataAvailable(req, &mut available) },
                service,
                "WinHttpQueryDataAvailable",
            )?;
            if available == 0 {
                break;
            }
            let to_read = available.min(FILE_CHUNK);
            if written + u64::from(to_read) > max_bytes {
                return Err(crate::tr!(
                    "net.the_data_from_is_larger_than_declared",
                    service = service,
                    max_bytes = max_bytes
                ));
            }
            let mut read: u32 = 0;
            // SAFETY: buffer は FILE_CHUNK バイト以上の書き込み可能な領域で、to_read はそれ以下
            ok(
                unsafe { WinHttpReadData(req, buffer.as_mut_ptr().cast(), to_read, &mut read) },
                service,
                "WinHttpReadData",
            )?;
            if read == 0 {
                break;
            }
            file.write_all(&buffer[..read as usize])
                .map_err(|e| crate::tr!("net.could_not_write_the_downloaded_data", error = e))?;
            written += u64::from(read);
        }
        Ok(written)
    }
}

#[cfg(not(windows))]
mod sys {
    use super::{HttpRequest, HttpResponse, ResponseSink};

    /// Windows 以外は対象外（配布物は Windows 向けだけ）
    pub fn send_blocking(
        request: &HttpRequest,
        _sink: &ResponseSink,
        _stop: &dyn Fn() -> bool,
    ) -> Result<HttpResponse, String> {
        Err(crate::tr!(
            "net.communication_with_is_available_only_on_windows",
            service = request.service
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOUNDARY: &str = "edictora-boundary-0123456789";

    fn text_part(name: &str, value: &str) -> MultipartPart {
        MultipartPart {
            name: name.to_string(),
            filename: None,
            content_type: None,
            data: value.as_bytes().to_vec(),
        }
    }

    #[test]
    fn multipartは欄とファイルを規格の形で組み立てる() {
        let parts = [
            text_part("caption", "ja"),
            MultipartPart {
                name: "image".to_string(),
                filename: Some("a.png".to_string()),
                content_type: Some("image/png".to_string()),
                data: vec![0x89, b'P', 0xFF, 0x00],
            },
        ];
        let built = build_multipart(BOUNDARY, &parts).unwrap();
        assert_eq!(
            built.content_type,
            format!("multipart/form-data; boundary={BOUNDARY}")
        );
        let mut expected = Vec::new();
        expected.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"caption\"\r\n\r\nja\r\n\
                 --{BOUNDARY}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"a.png\"\r\n\
                 Content-Type: image/png\r\n\r\n"
            )
            .as_bytes(),
        );
        expected.extend_from_slice(&[0x89, b'P', 0xFF, 0x00]);
        expected.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
        assert_eq!(built.body, expected);
    }

    #[test]
    fn multipartの境界が不正なら失敗する() {
        let parts = [text_part("a", "b")];
        for boundary in [
            "short",
            "has space has space ",
            "日本語日本語日本語日本語日本語",
            &"a".repeat(71),
        ] {
            assert!(build_multipart(boundary, &parts).is_err(), "{boundary}");
        }
    }

    #[test]
    fn multipartは部品が無ければ失敗する() {
        assert!(build_multipart(BOUNDARY, &[]).is_err());
    }

    #[test]
    fn multipartの中身に境界が現れたら失敗する() {
        let parts = [text_part("a", &format!("x--{BOUNDARY}y"))];
        assert!(build_multipart(BOUNDARY, &parts).is_err());
    }

    #[test]
    fn multipartのヘッダーに引用符と改行を入れさせない() {
        for bad in ["a\"b", "a\r\nX: y", "a\nb", "a\0b", ""] {
            let parts = [text_part(bad, "v")];
            assert!(build_multipart(BOUNDARY, &parts).is_err(), "{bad:?}");
        }
        let mut file = text_part("f", "v");
        file.filename = Some("x\".png".to_string());
        assert!(build_multipart(BOUNDARY, &[file]).is_err());
        let mut typed = text_part("f", "v");
        typed.content_type = Some("image/png\r\nX: y".to_string());
        assert!(build_multipart(BOUNDARY, &[typed]).is_err());
    }

    fn boundary_error() -> Option<String> {
        Some(crate::trs!("net.the_multipart_boundary_is_not_usable").to_string())
    }

    #[test]
    fn multipartの境界は16文字から70文字まで() {
        let parts = [text_part("a", "b")];
        for (length, usable) in [(15, false), (16, true), (70, true), (71, false)] {
            let boundary = "a".repeat(length);
            assert_eq!(
                build_multipart(&boundary, &parts).is_ok(),
                usable,
                "{length}"
            );
        }
    }

    #[test]
    fn multipartの境界に使える記号はハイフンとアンダースコアだけ() {
        let parts = [text_part("a", "b")];
        assert!(build_multipart("a-b_c-d_e-f_g-h_", &parts).is_ok());
        for boundary in ["a=b=c=d=e=f=g=h=", "a.b.c.d.e.f.g.h.", "a/b/c/d/e/f/g/h/"] {
            assert_eq!(
                build_multipart(boundary, &parts).err(),
                boundary_error(),
                "{boundary}"
            );
        }
    }

    #[test]
    fn multipartの境界の誤りは境界の文で知らせる() {
        let parts = [text_part("a", "b")];
        assert_eq!(build_multipart("short", &parts).err(), boundary_error());
    }

    #[test]
    fn multipartの部品が無い誤りは専用の文で知らせる() {
        assert_eq!(
            build_multipart(BOUNDARY, &[]).err(),
            Some(crate::trs!("net.a_multipart_form_needs_at_least_one_part").to_string())
        );
    }

    #[test]
    fn multipartのヘッダーの誤りはヘッダーの文で知らせ値を出さない() {
        let message = Some(crate::trs!("net.a_multipart_part_header_is_not_valid").to_string());
        assert_eq!(
            build_multipart(BOUNDARY, &[text_part("SECRET\"", "v")]).err(),
            message
        );
        let mut nul = text_part("f", "v");
        nul.filename = Some("SECRET\0.png".to_string());
        assert_eq!(build_multipart(BOUNDARY, &[nul]).err(), message);
        let mut quoted = text_part("f", "v");
        quoted.content_type = Some("image/\"png\"".to_string());
        assert_eq!(build_multipart(BOUNDARY, &[quoted]).err(), message);
    }

    #[test]
    fn multipartの中身の境界は後ろの部品でも見つけて失敗する() {
        let parts = [
            text_part("a", "fine"),
            text_part("b", &format!("--{BOUNDARY}")),
        ];
        assert_eq!(build_multipart(BOUNDARY, &parts).err(), boundary_error());
    }

    #[test]
    fn multipartは境界に似ているだけの中身を受け付ける() {
        // 先頭の `--` と境界の一部だけでは境界にならない
        let looks_like = format!("--{}", &BOUNDARY[..BOUNDARY.len() - 1]);
        assert!(build_multipart(BOUNDARY, &[text_part("a", &looks_like)]).is_ok());
    }

    #[test]
    fn multipartのファイル名だけの部品はcontent_typeの行を付けない() {
        let part = MultipartPart {
            name: "f".to_string(),
            filename: Some("画像.png".to_string()),
            content_type: None,
            data: b"x".to_vec(),
        };

        let built = build_multipart(BOUNDARY, &[part]).unwrap();

        assert_eq!(
            built.body,
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"f\"; filename=\"画像.png\"\r\n\r\nx\r\n--{BOUNDARY}--\r\n"
            )
            .into_bytes()
        );
    }

    #[test]
    fn multipartのcontent_typeだけの部品はファイル名を付けずに型の行を付ける() {
        let part = MultipartPart {
            name: "meta".to_string(),
            filename: None,
            content_type: Some("application/json".to_string()),
            data: b"{}".to_vec(),
        };

        let built = build_multipart(BOUNDARY, &[part]).unwrap();

        assert_eq!(
            built.body,
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"meta\"\r\nContent-Type: application/json\r\n\r\n{{}}\r\n--{BOUNDARY}--\r\n"
            )
            .into_bytes()
        );
    }

    #[test]
    fn multipartの空の中身は空の本文の部品になる() {
        let built = build_multipart(BOUNDARY, &[text_part("a", "")]).unwrap();

        assert_eq!(
            built.body,
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\n\r\n--{BOUNDARY}--\r\n"
            )
            .into_bytes()
        );
    }

    #[test]
    fn multipartの部品のdebugは中身を出さない() {
        let part = text_part("f", "SECRET-VALUE");
        assert!(!format!("{part:?}").contains("SECRET-VALUE"));
    }
}
