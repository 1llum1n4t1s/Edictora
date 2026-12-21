//! CLI（C# の `Edictora.Cli`）。手順の中身は [`crate::services`] に任せ、ここは入出力と終了コードだけを扱う。
//!
//! 設定・引数の誤りは、Chrome を開く前にすべて検出して終了コード 2 で止める。
//! 画面へ出す文字列にも publisherId が混ざらないよう、エラーは `logging::redact` を通して出す。
//! 進捗は標準エラー、結果は標準出力へ出す（スクリプトから扱いやすくする）。

pub mod amo;
pub mod amo_args;
pub mod api;
pub mod api_args;
pub mod args;
mod create;
pub mod diff_formatter;
pub mod relogin;

use std::cell::RefCell;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use crate::amo_api::AmoApiSetup;
use crate::app_paths::AppPaths;
use crate::cancel::CancelToken;
use crate::config::{self, EdictoraConfig};
use crate::cws_api::CwsApiSetup;
use crate::dashboard::browser::{DashboardBrowser, DashboardBrowserOptions};
use crate::error::{Error, Result};
use crate::images::fetch::WinHttpImageFetcher;
use crate::images::{self, ImageSlot, slot_label};
use crate::listing::{
    ComparisonStatus, ExpectedItem, ItemSnapshot, ListingField, build_expected,
    build_expected_images,
};
use crate::listing::{category, language, visibility};
use crate::logging::{LogLevel, log, log_error_detail, redact};
use crate::privacy::{self, PrivacySnapshot};
use crate::redirect;
use crate::services::{self, ImageSnapshot, LocalePushOutcome};
use crate::update::UpdateOutcome;
use crate::update::lock::{LockFile, is_held_by_another, profile_lock_path};
use crate::update::source::UpdateSource;
use crate::util::{eq_ic, format_n0, utf16_len};
use crate::{tr, trs};
use args::{CliCommand, CliCommandKind, help_text};

/// 終了コード
pub mod exit_codes {
    pub const SUCCESS: i32 = 0;
    pub const FAILURE: i32 = 1;
    pub const USAGE: i32 = 2;
    pub const DIFFERENCES: i32 = 3;
    pub const BLOCKED: i32 = 4;
    pub const LOGIN_REQUIRED: i32 = 5;
    /// 結果不明・一部だけ反映されたかもしれない（`api` の書き込みは再実行の前に `api status` で、
    /// `amo push` は `amo diff` で確かめる）
    pub const OUTCOME_UNKNOWN: i32 = 6;
    pub const CANCELLED: i32 = 130;
}

/// login の既定の待ち時間
const DEFAULT_LOGIN_WAIT: Duration = Duration::from_secs(10 * 60);

/// ブラウザを開く関数（テストでは Chrome を開かないものに差し替える）
pub type BrowserOpener<'a> =
    dyn Fn(&DashboardBrowserOptions, &CancelToken) -> Result<DashboardBrowser> + 'a;

/// 実際に Chrome を開く既定の関数
pub fn open_real_browser(
    options: &DashboardBrowserOptions,
    cancel: &CancelToken,
) -> Result<DashboardBrowser> {
    DashboardBrowser::open(options, cancel)
}

/// 更新処理を行う関数（配信元・実行中ロックの場所・進捗・中断を受け取る）。
/// 本物は [`run_real_update`]。既定（テスト）は [`refuse_update`] で、ネットワークにも Update.exe にも届かない
pub type UpdateRunner<'a> =
    dyn Fn(&UpdateSource, &Path, &dyn Fn(&str), &CancelToken) -> Result<UpdateOutcome> + 'a;

/// 実行中の exe のインストール先で、本物の配信元・Update.exe を使って更新する（`main` が渡す）
pub fn run_real_update(
    source: &UpdateSource,
    running_lock: &Path,
    progress: &dyn Fn(&str),
    cancel: &CancelToken,
) -> Result<UpdateOutcome> {
    crate::update::run_installed_update(source, running_lock, progress, cancel)
}

/// 既定の更新処理（何もせずに失敗する）。`main` 以外（テスト）から本物の更新に届かないようにする
pub fn refuse_update(
    _source: &UpdateSource,
    _running_lock: &Path,
    _progress: &dyn Fn(&str),
    _cancel: &CancelToken,
) -> Result<UpdateOutcome> {
    Err(Error::Update(
        trs!("cli.updates_are_not_available_in_this_environment").to_string(),
    ))
}

/// CLI のコマンド実行
pub struct CliApp<'a> {
    out: RefCell<&'a mut dyn Write>,
    err: RefCell<&'a mut dyn Write>,
    paths: AppPaths,
    open_browser: &'a BrowserOpener<'a>,
    show_browser: bool,
    /// `update` で使う更新処理（既定は refuse_update）
    update_runner: &'a UpdateRunner<'a>,
    /// 環境変数 EDICTORA_UPDATE_URL の生の値（main が読んで渡す。None なら本番の配信元）
    update_source_override: Option<String>,
    /// `api` で使う接続先と環境変数の値（main が作って渡す。None なら API は使えない）
    cws_api: Option<&'a CwsApiSetup>,
    /// `amo` で使う接続先と環境変数の値（main が作って渡す。None なら AMO は使えない）
    amo_api: Option<&'a AmoApiSetup>,
}

impl<'a> CliApp<'a> {
    /// 作る。`paths` は保存先、`open_browser` はブラウザを開く関数
    pub fn new(
        out: &'a mut dyn Write,
        err: &'a mut dyn Write,
        paths: AppPaths,
        open_browser: &'a BrowserOpener<'a>,
    ) -> CliApp<'a> {
        CliApp {
            out: RefCell::new(out),
            err: RefCell::new(err),
            paths,
            open_browser,
            show_browser: false,
            update_runner: &refuse_update,
            update_source_override: None,
            cws_api: None,
            amo_api: None,
        }
    }

    /// `amo` で使う接続先と環境変数の値を渡す（扱いは [`CliApp::with_cws_api`] と同じ）
    pub fn with_amo_api(mut self, setup: &'a AmoApiSetup) -> CliApp<'a> {
        self.amo_api = Some(setup);
        self
    }

    /// `update` で使う更新処理と、配信元を差し替える値（環境変数 EDICTORA_UPDATE_URL の値）を渡す。
    /// 環境変数を読むのは main だけにし、テストでは偽の更新処理を差し込む
    pub fn with_update(
        mut self,
        runner: &'a UpdateRunner<'a>,
        source_override: Option<String>,
    ) -> CliApp<'a> {
        self.update_runner = runner;
        self.update_source_override = source_override;
        self
    }

    /// `api` で使う接続先と環境変数の値を渡す。環境変数を読むのは main だけにし、テストでは loopback の接続先と
    /// 偽の値を差し込む。渡さない（既定）と API の action は「この環境では使えない」で失敗し、通信しない
    pub fn with_cws_api(mut self, setup: &'a CwsApiSetup) -> CliApp<'a> {
        self.cws_api = Some(setup);
        self
    }

    fn outln(&self, text: &str) {
        let mut w = self.out.borrow_mut();
        let _ = writeln!(w, "{text}");
        let _ = w.flush();
    }

    fn out_raw(&self, text: &str) {
        let mut w = self.out.borrow_mut();
        let _ = write!(w, "{text}");
        let _ = w.flush();
    }

    fn errln(&self, text: &str) {
        let mut w = self.err.borrow_mut();
        let _ = writeln!(w, "{text}");
        let _ = w.flush();
    }

    /// 実行中の印（共有ロック）を取る。更新の適用側に、これから動くコマンドがあることを知らせる
    /// （`run`・`api`・`amo` が共有する）。
    ///
    /// - 更新の適用中（排他で持たれている）なら、メッセージを出して `Err(終了コード 1)`。呼び出し側はそのまま返す。
    /// - ロックファイル自体を開けない（フォルダーを作れないなど）ときは、使えなくしないようログに残して `Ok(None)`
    ///   （インストールされていない実行でも無害）。
    ///
    /// 戻した `LockFile` は、コマンドの終わりまで呼び出し側が持つ（drop で解放）
    fn acquire_running_lock(&self) -> std::result::Result<Option<LockFile>, i32> {
        match LockFile::try_acquire_shared(&self.paths.running_lock_path()) {
            Ok(lock) => Ok(Some(lock)),
            Err(e) if is_held_by_another(&e) => {
                self.errln(trs!("cli.error_an_edictora_update_is_being_applied"));
                Err(exit_codes::FAILURE)
            }
            Err(e) => {
                log(
                    &format!("実行中を知らせるロックファイルを開けませんでした（続行します）: {e}"),
                    LogLevel::Warning,
                );
                Ok(None)
            }
        }
    }

    /// 進捗は標準エラーへ（publisherId は伏せる）
    fn progress(&self) -> impl Fn(&str) + '_ {
        move |m: &str| self.errln(&redact(m))
    }

    /// 引数を解釈して実行し、終了コードを返す
    pub fn run<S: AsRef<str>>(&mut self, args: &[S], cancel: &CancelToken) -> i32 {
        let command = match args::parse(args) {
            Ok(c) => c,
            Err(e) => {
                self.errln(&error_line(&e.message()));
                return exit_codes::USAGE;
            }
        };

        match command.kind {
            CliCommandKind::Help => {
                self.outln(help_text());
                return exit_codes::SUCCESS;
            }
            CliCommandKind::Version => {
                self.outln(&format!("edictora {}", env!("CARGO_PKG_VERSION")));
                return exit_codes::SUCCESS;
            }
            // 更新は設定を読まない（設定が壊れていても更新できるように）。Chrome も開かない
            CliCommandKind::Update => return self.update(cancel),
            // API も設定を読まず Chrome を開かない（設定が壊れていても使える）
            CliCommandKind::Api => return self.run_api(&command, cancel),
            // AMO は設定（amoAddons）を読むが Chrome・プロファイルは使わない
            CliCommandKind::Amo => return self.run_amo(&command, cancel),
            _ => {}
        }

        // ── ここから先は設定の検証（まだ Chrome は開かない）──
        // login と create は items[] を使わないので、設定ファイルは無くてもよい
        let uses_items = !matches!(command.kind, CliCommandKind::Login | CliCommandKind::Create);
        let prepared = config::load(
            command.config_path.as_deref(),
            command.profile_dir.as_deref(),
            command.chrome_path.as_deref(),
            uses_items,
            &self.paths,
        )
        .and_then(|config| {
            let targets = if uses_items {
                select_targets(&config, &command)?
            } else {
                Vec::new()
            };
            // create のパッケージも Chrome を開く前に検査する
            let package = match command.kind {
                CliCommandKind::Create => Some(create::prepare_package(&command)?),
                _ => None,
            };
            Ok((config, targets, package))
        });
        let (config, targets, package) = match prepared {
            Ok(v) => v,
            Err(e @ (Error::Config(_) | Error::Usage(_))) => {
                self.errln(&error_line(&e.message()));
                return exit_codes::USAGE;
            }
            Err(e) => {
                // 設定の段階で起きるのは Config / Usage だけのはずだが、念のため実行時エラーとして扱う
                self.errln(&error_line(&redact(&e.message())));
                return exit_codes::FAILURE;
            }
        };

        // ── 既定の設定ファイルがアプリ専用領域（MSIX パッケージ内のアプリの仮想化先）から読まれていれば警告 ──
        // --config で明示された場合は利用者の指定なので対象にしない。標準エラーなので MCP の JSON-RPC も壊さない
        if command.config_path.is_none()
            && let Some(warning) = redirect::config_warning(&config.source_path)
        {
            self.errln(&warning);
        }

        // ── 実行中の印（更新の適用側に、Chrome を開くコマンドが動いていることを知らせる）──
        // Update.exe の apply がインストール先配下のプロセスを止めて push の途中で落とすのを防ぐため、
        // ブラウザ操作の間だけ共有ロックを持つ（CLI 同士は同時に動ける）。更新の適用中（排他で持たれている）
        // なら Chrome を開かずに止める。ロックファイル自体を開けない（フォルダーを作れないなど）ときは
        // 使えなくしないよう、ログに残して続ける（インストールされていない実行でも無害）
        let _running = match self.acquire_running_lock() {
            Ok(lock) => lock,
            Err(code) => return code,
        };

        // ── プロファイルのロック（同じプロファイルで 2 つの edictora が同じ Chrome・作業タブを操作しないように）──
        // 実行中の印（共有）の後に排他で取り、run の終わりまで持つ（drop で解放）。後発は待たずに止める。
        // 開けないときは実行中の印と違い続行しない（排他を確かめられないまま Chrome を開かない）
        let profile_lock_path = profile_lock_path(&config.profile_directory);
        let _profile = match LockFile::try_acquire(&profile_lock_path) {
            Ok(lock) => lock,
            Err(e) if is_held_by_another(&e) => {
                self.errln(&tr!(
                    "cli.error_the_chrome_profile_is_in_use",
                    profile_directory = config.profile_directory.display()
                ));
                return exit_codes::FAILURE;
            }
            Err(e) => {
                self.errln(&tr!(
                    "cli.error_cannot_open_the_profile_lock_file",
                    lock_path = profile_lock_path.display(),
                    error = e
                ));
                return exit_codes::FAILURE;
            }
        };

        // ── ブラウザ操作 ──
        self.show_browser = command.show_browser;
        let result = match command.kind {
            CliCommandKind::Login => self.login(&config, &command, cancel),
            CliCommandKind::Pull => self.pull(&config, &targets, cancel),
            CliCommandKind::Diff => self.diff(&config, &targets, cancel, false),
            CliCommandKind::Push if command.yes => self.push(&config, &targets, cancel),
            CliCommandKind::Push => self.diff(&config, &targets, cancel, true),
            CliCommandKind::Submit => self.submit(&config, &targets[0], cancel),
            CliCommandKind::Create => match &package {
                Some(package) => self.create(&config, package, cancel),
                None => Ok(exit_codes::USAGE),
            },
            CliCommandKind::Help
            | CliCommandKind::Version
            | CliCommandKind::Update
            | CliCommandKind::Api
            | CliCommandKind::Amo => Ok(exit_codes::USAGE),
        };
        match result {
            Ok(code) => code,
            Err(Error::Cancelled) => {
                self.errln(&Error::Cancelled.message());
                exit_codes::CANCELLED
            }
            Err(Error::LoginRequired) => {
                self.errln(&error_line(&Error::LoginRequired.message()));
                exit_codes::LOGIN_REQUIRED
            }
            Err(Error::WriteBlocked(m)) => {
                self.errln(&tr!("cli.aborted", detail = redact(&m)));
                exit_codes::BLOCKED
            }
            Err(Error::OutcomeUnknown(m)) => {
                log_error_detail(&format!("{} の結果が不明", command.kind.name()), &m);
                self.errln(&error_line(&redact(&m)));
                exit_codes::OUTCOME_UNKNOWN
            }
            Err(e) => {
                log_error_detail(
                    &format!("{} の実行に失敗", command.kind.name()),
                    &format!("{}: {}", e.kind_name(), e.message()),
                );
                self.errln(&error_line(&redact(&e.message())));
                exit_codes::FAILURE
            }
        }
    }

    /// `update`: 更新を確認し、新しい版があればダウンロードして Update.exe に適用を任せる。
    /// 結果は標準エラーへ出す（標準出力は使わない）。最新・更新の開始は 0、失敗・別の更新処理が動いているときは 1
    fn update(&self, cancel: &CancelToken) -> i32 {
        let source = match UpdateSource::from_override(self.update_source_override.as_deref()) {
            Ok(s) => s,
            Err(m) => {
                self.errln(&error_line(&m));
                return exit_codes::USAGE;
            }
        };
        let progress = |m: &str| {
            log(&format!("update: {m}"), LogLevel::Info);
            self.errln(m);
        };
        let running_lock = self.paths.running_lock_path();
        match (self.update_runner)(&source, &running_lock, &progress, cancel) {
            Ok(outcome) => {
                let message = outcome.message();
                log(&format!("update: {message}"), LogLevel::Info);
                self.errln(&message);
                match outcome {
                    UpdateOutcome::Busy | UpdateOutcome::AppInUse { .. } => exit_codes::FAILURE,
                    _ => exit_codes::SUCCESS,
                }
            }
            Err(Error::Cancelled) => {
                self.errln(&Error::Cancelled.message());
                exit_codes::CANCELLED
            }
            Err(e) => {
                log_error_detail(
                    "update の実行に失敗",
                    &format!("{}: {}", e.kind_name(), e.message()),
                );
                self.errln(&error_line(&e.message()));
                exit_codes::FAILURE
            }
        }
    }

    fn browser_options(
        &self,
        config: &EdictoraConfig,
        show_browser: bool,
    ) -> DashboardBrowserOptions {
        DashboardBrowserOptions {
            profile_directory: config.profile_directory.clone(),
            chrome_path: config.chrome_path.clone(),
            show_browser,
            google_account: config.google_account.clone(),
            diagnostics_directory: self.paths.diagnostics_directory(),
        }
    }

    fn login(
        &self,
        config: &EdictoraConfig,
        command: &CliCommand,
        cancel: &CancelToken,
    ) -> Result<i32> {
        // 予告は進捗なので標準エラーへ出す（標準出力は結果だけ）
        self.errln(&tr!(
            "cli.opening_chrome_profile",
            profile_directory = config.profile_directory.display()
        ));
        // ログインは利用者が画面で操作するので、常にウィンドウを表示する
        let options = self.browser_options(config, false).visible();
        let mut browser = (self.open_browser)(&options, cancel)?;
        // プロファイルはここで新規に作られうるので、作成後に仮想化先へ入っていないか確かめる
        self.warn_profile_redirect(config);
        let progress = self.progress();
        let result = browser.wait_for_login(
            command.login_wait.unwrap_or(DEFAULT_LOGIN_WAIT),
            &progress,
            cancel,
        );
        browser.close();
        result?;
        self.outln(trs!("cli.saved_the_sign_in_to_the_profile"));
        Ok(exit_codes::SUCCESS)
    }

    /// Chrome プロファイルがアプリ専用領域へリダイレクトされていれば、標準エラーへ警告を 1 回出す
    fn warn_profile_redirect(&self, config: &EdictoraConfig) {
        if let Some(warning) = redirect::profile_warning(&config.profile_directory) {
            self.errln(&warning);
        }
    }

    /// ログイン済みのブラウザを開く。既定はヘッドレス（作業中に前面へ出てこない）。--show-browser のときだけウィンドウを表示する
    fn open_logged_in(
        &self,
        config: &EdictoraConfig,
        cancel: &CancelToken,
    ) -> Result<DashboardBrowser> {
        let warned = std::cell::Cell::new(false);
        // 失敗したら drop で閉じる（自分で起動した Chrome は Browser.close で正常終了させる）。
        // 再ログインが要るときは、表示つきの Chrome でログインを待ってから開き直す（1 回だけ）
        relogin::open_with_relogin(
            || {
                let browser =
                    (self.open_browser)(&self.browser_options(config, self.show_browser), cancel)?;
                if !warned.replace(true) {
                    self.warn_profile_redirect(config);
                }
                Ok(browser)
            },
            |browser| browser.ensure_logged_in(cancel),
            || {
                self.errln(trs!("cli.sign_in_required_opening_chrome_to_sign_in"));
                log(
                    "再ログインが必要なため、ログイン用の Chrome を表示して待ちます",
                    LogLevel::Info,
                );
                let mut browser =
                    (self.open_browser)(&self.browser_options(config, false).visible(), cancel)?;
                let progress = self.progress();
                let result = browser.wait_for_login(DEFAULT_LOGIN_WAIT, &progress, cancel);
                browser.close();
                result
            },
            |e| {
                self.errln(&tr!(
                    "cli.could_not_finish_signing_in",
                    detail = redact(&e.message())
                ));
            },
        )
    }

    fn pull(
        &self,
        config: &EdictoraConfig,
        targets: &[ExpectedItem],
        cancel: &CancelToken,
    ) -> Result<i32> {
        let browser = self.open_logged_in(config, cancel)?;
        let mut page = browser.create_item_page()?;
        let progress = self.progress();
        let fetcher = WinHttpImageFetcher;
        let mut failed = false;

        for expected in targets {
            let mut header_done = false;
            if expected.has_text() {
                let snapshot = services::pull(&mut page, expected, &progress, cancel)?;
                self.outln(&item_header(
                    expected,
                    snapshot.status_text.as_deref(),
                    &snapshot.available_locales,
                ));
                header_done = true;
                failed |= self.print_pulled_text(expected, &snapshot);
            }
            if expected.has_images() {
                let snapshot =
                    services::pull_images(&mut page, &fetcher, expected, &progress, cancel)?;
                if !header_done {
                    self.outln(&item_header(
                        expected,
                        snapshot.status_text.as_deref(),
                        &snapshot.available_locales,
                    ));
                }
                failed |= self.print_pulled_images(&snapshot);
                header_done = true;
            }
            if expected.has_privacy() {
                let snapshot = services::pull_privacy(&mut page, expected, &progress, cancel)?;
                if !header_done {
                    self.outln(&item_header(expected, snapshot.status_text.as_deref(), &[]));
                }
                header_done = true;
                failed |= self.print_pulled_privacy(expected, &snapshot);
            }
            if expected.has_distribution() {
                let snapshot = services::pull_distribution(&mut page, expected, &progress, cancel)?;
                if !header_done {
                    self.outln(&item_header(expected, snapshot.status_text.as_deref(), &[]));
                }
                match (&snapshot.error, snapshot.visibility) {
                    (None, Some(value)) => {
                        self.outln(&format!("-- {}", trs!("distribution.visibility")));
                        self.outln(value.key());
                    }
                    (error, _) => {
                        failed = true;
                        self.outln(&format!("  {}", error_line(error.as_deref().unwrap_or(""))));
                    }
                }
            }
            self.outln("");
        }
        Ok(if failed {
            exit_codes::FAILURE
        } else {
            exit_codes::SUCCESS
        })
    }

    /// pull のテキスト部分を表示する。失敗があれば true
    fn print_pulled_text(&self, expected: &ExpectedItem, snapshot: &ItemSnapshot) -> bool {
        let mut failed = false;
        if let Some(err) = &snapshot.error {
            self.outln(&format!("  {}", error_line(err)));
            return true;
        }
        for locale in &expected.locales {
            let current = snapshot.find(&locale.code);
            let current = match current {
                Some(c) if c.error.is_none() => c,
                other => {
                    failed = true;
                    let msg = other
                        .and_then(|c| c.error.clone())
                        .unwrap_or_else(|| trs!("cli.could_not_read_the_values").to_string());
                    self.outln(&format!("-- [{}] {}", locale.code, error_line(&msg)));
                    continue;
                }
            };
            for field in locale.fields() {
                let value = current.values.get(&field).cloned().unwrap_or_default();
                if field == ListingField::Description {
                    self.outln(&tr!(
                        "cli.characters",
                        locale = locale.code,
                        display_name = field.display_name(),
                        length = format_n0(utf16_len(&value))
                    ));
                } else {
                    self.outln(&format!("-- [{}] {}", locale.code, field.display_name()));
                }
                self.outln(&value);
            }
        }
        // カテゴリ（全言語共通。ロケールの後に 1 回）
        if let Some(read) = &snapshot.category {
            let name = trs!("listing.category");
            match read {
                Ok(value) => {
                    self.outln(&format!("-- {name}"));
                    self.outln(&category::describe_value(value));
                }
                Err(message) => {
                    failed = true;
                    self.outln(&format!("-- {name} {}", error_line(message)));
                }
            }
        }
        if let Some(read) = &snapshot.language {
            let name = trs!("listing.language");
            match read {
                Ok(value) => {
                    self.outln(&format!("-- {name}"));
                    self.outln(&language::describe_value(value));
                }
                Err(message) => {
                    failed = true;
                    self.outln(&format!("-- {name} {}", error_line(message)));
                }
            }
        }
        failed
    }

    /// pull の「プライバシー」タブ部分を表示する（正本に書いた欄の現在値）。失敗があれば true
    fn print_pulled_privacy(&self, expected: &ExpectedItem, snapshot: &PrivacySnapshot) -> bool {
        if let Some(err) = &snapshot.error {
            self.outln(&format!("  {}", error_line(err)));
            return true;
        }
        let (Some(targets), Some(reading)) = (&expected.privacy, &snapshot.reading) else {
            return true;
        };
        // 画面に無い欄・未対応の欄の理由は、比較と同じ文にする（欄ごとの Error 行を借りる）
        let comparison = privacy::compare(
            &expected.item_id,
            &expected.display_name,
            targets,
            Some(reading),
        );
        let mut failed = false;
        for row in &comparison.rows {
            let name = row.field.display_name();
            match (&row.status, &row.current) {
                (ComparisonStatus::Error, _) => {
                    failed = true;
                    self.out_raw(&privacy::describe(row));
                }
                (_, Some(value)) => {
                    if row.field.is_long_text() {
                        self.outln(&tr!(
                            "cli.privacy_characters",
                            label = name,
                            length = format_n0(utf16_len(value))
                        ));
                    } else {
                        self.outln(&tr!("cli.privacy_field_header", label = name));
                    }
                    self.outln(value);
                }
                _ => {
                    failed = true;
                    self.outln(&tr!("cli.privacy_field_not_read", label = name));
                }
            }
        }
        failed
    }

    /// pull の画像部分を表示する（枚数・alt・原本のハッシュの先頭）。失敗があれば true
    fn print_pulled_images(&self, snapshot: &ImageSnapshot) -> bool {
        if let Some(err) = &snapshot.error {
            self.outln(&format!("  {}", error_line(err)));
            return true;
        }
        let mut failed = false;
        for reading in &snapshot.slots {
            let label = slot_label(reading.slot, reading.locale.as_deref());
            match &reading.images {
                Err(m) => {
                    failed = true;
                    self.outln(&format!("-- {label} {}", error_line(m)));
                }
                Ok(images) => {
                    self.outln(&tr!(
                        "cli.image_slot_header",
                        label = label,
                        count = images.len()
                    ));
                    for (i, image) in images.iter().enumerate() {
                        let hash = match &image.pixel_sha256 {
                            Ok(h) => h.chars().take(12).collect::<String>(),
                            Err(m) => {
                                failed = true;
                                error_line(m)
                            }
                        };
                        self.outln(&format!("  {}. {}  {hash}", i + 1, image.alt));
                    }
                }
            }
        }
        failed
    }

    fn diff(
        &self,
        config: &EdictoraConfig,
        targets: &[ExpectedItem],
        cancel: &CancelToken,
        push_hint: bool,
    ) -> Result<i32> {
        let browser = self.open_logged_in(config, cancel)?;
        let mut page = browser.create_item_page()?;
        let progress = self.progress();
        let fetcher = WinHttpImageFetcher;
        let mut tally = DiffTally::default();

        for expected in targets {
            self.warn_missing_homepage(expected);
            let mut header_done = false;
            if expected.has_text() {
                let (snapshot, rows) = services::diff(&mut page, expected, &progress, cancel)?;
                self.outln(&item_header(
                    expected,
                    snapshot.status_text.as_deref(),
                    &snapshot.available_locales,
                ));
                header_done = true;
                for row in &rows {
                    self.out_raw(&diff_formatter::format(row));
                    tally.record(row.status());
                }
                // 「言語」欄（全言語共通）の行
                if let Some(row) = language::compare(expected, Some(&snapshot)) {
                    self.out_raw(&language::describe(&row));
                    tally.record(row.status);
                }
                // カテゴリ（全言語共通）の行
                if let Some(row) = category::compare(expected, Some(&snapshot)) {
                    self.out_raw(&category::describe(&row));
                    tally.record(row.status);
                }
            }
            if expected.has_images() {
                let (snapshot, rows) =
                    services::diff_images(&mut page, &fetcher, expected, &progress, cancel)?;
                if !header_done {
                    self.outln(&item_header(
                        expected,
                        snapshot.status_text.as_deref(),
                        &snapshot.available_locales,
                    ));
                }
                if let Some(err) = &snapshot.error {
                    self.outln(&format!("  {}", error_line(err)));
                    tally.mark_error();
                }
                for row in &rows {
                    if snapshot.error.is_none() {
                        self.outln(&images::describe(row));
                    }
                    tally.record(row.status);
                }
                header_done = true;
            }
            if expected.has_privacy() {
                let (snapshot, comparison) =
                    services::diff_privacy(&mut page, expected, &progress, cancel)?;
                if !header_done {
                    self.outln(&item_header(expected, snapshot.status_text.as_deref(), &[]));
                }
                if let Some(err) = &snapshot.error {
                    self.outln(&format!("  {}", error_line(err)));
                    tally.mark_error();
                }
                header_done = true;
                if snapshot.error.is_none() {
                    for row in &comparison.rows {
                        self.out_raw(&privacy::describe(row));
                        tally.record(row.status);
                    }
                }
            }
            if expected.has_distribution() {
                let (snapshot, row) =
                    services::diff_distribution(&mut page, expected, &progress, cancel)?;
                if !header_done {
                    self.outln(&item_header(expected, snapshot.status_text.as_deref(), &[]));
                }
                if let Some(err) = &snapshot.error {
                    self.outln(&format!("  {}", error_line(err)));
                    tally.mark_error();
                } else if let Some(row) = row {
                    self.out_raw(&visibility::describe(&row));
                    tally.record(row.status);
                }
            }
            self.outln("");
        }

        if push_hint && tally.any_diff {
            self.outln(trs!("cli.to_update_the_fields_that_differ_run"));
        }
        Ok(tally.exit_code())
    }

    fn push(
        &self,
        config: &EdictoraConfig,
        targets: &[ExpectedItem],
        cancel: &CancelToken,
    ) -> Result<i32> {
        let browser = self.open_logged_in(config, cancel)?;
        let mut page = browser.create_item_page()?;
        let progress = self.progress();
        let fetcher = WinHttpImageFetcher;

        // 1 件でも失敗したら残りは行わない（エラーがそのまま run へ上がる）
        for expected in targets {
            self.warn_missing_homepage(expected);
            if expected.has_text() {
                let result = services::push(&mut page, expected, &progress, cancel)?;
                for line in push_text_lines(&result, expected.category.as_deref()) {
                    self.outln(&line);
                }
            }
            // 画像は、テキストの保存・照合が終わってから（同じアイテムの別の保存として行う）
            if expected.has_images() {
                let result =
                    services::push_images(&mut page, &fetcher, expected, &progress, cancel)?;
                for line in push_images_lines(&result, !expected.has_text()) {
                    self.outln(&line);
                }
            }
            // 「プライバシー」タブは、テキスト・画像の保存・照合が終わってから（別の保存として行う）
            if expected.has_privacy() {
                let result = services::push_privacy(&mut page, expected, &progress, cancel)?;
                let with_title = !expected.has_text() && !expected.has_images();
                for line in push_privacy_lines(&result, with_title) {
                    self.outln(&line);
                }
            }
            // 「配布」タブは最後（公開設定は、掲載情報がそろってから変える）
            if expected.has_distribution() {
                let result = services::push_distribution(&mut page, expected, &progress, cancel)?;
                if !expected.has_text() && !expected.has_images() && !expected.has_privacy() {
                    self.outln(&item_title(&result.item_name, &result.item_id));
                }
                self.outln(&match (result.updated, expected.visibility) {
                    (true, Some(value)) => tr!(
                        "cli.visibility_saved_as_draft_and_verified",
                        value = value.key()
                    ),
                    _ => trs!("cli.visibility_no_changes").to_string(),
                });
            }
        }
        self.outln(trs!("cli.done_nothing_was_submitted_for_review_run"));
        Ok(exit_codes::SUCCESS)
    }

    /// 設定のホームページ URL が未設定・空なら、審査送信には必須であることを標準エラーへ警告する。
    /// エラーにはしない（空欄を正本にする設定は有効なまま。push / diff の結果と終了コードは変えない）
    fn warn_missing_homepage(&self, expected: &ExpectedItem) {
        if let Some(line) = homepage_warning(expected) {
            self.errln(&line);
        }
    }

    fn submit(
        &self,
        config: &EdictoraConfig,
        target: &ExpectedItem,
        cancel: &CancelToken,
    ) -> Result<i32> {
        let browser = self.open_logged_in(config, cancel)?;
        let mut page = browser.create_item_page()?;
        let progress = self.progress();

        let mut confirm = |dialog: &crate::dashboard::SubmitDialogInfo| -> Result<bool> {
            // --yes で同意済み。確認ダイアログの内容は記録として表示する
            self.outln(trs!("cli.confirmation_dialog"));
            self.outln(&indent(&dialog.text));
            self.outln(&tr!(
                "cli.publish_automatically_unchanged",
                auto_publish = auto_publish_text(dialog.auto_publish)
            ));
            Ok(true)
        };
        let result = services::submit(&mut page, &target.item_id, &mut confirm, &progress, cancel)?;

        self.outln(&item_title(&target.display_name, &target.item_id));
        self.outln(&tr!(
            "cli.result",
            message = result.message.as_deref().unwrap_or(trs!("cli.no_message"))
        ));
        self.outln(&tr!(
            "cli.status",
            status = result.status_text.as_deref().unwrap_or(trs!("cli.unknown"))
        ));
        self.outln(&tr!(
            "cli.publish_automatically",
            auto_publish = auto_publish_text(result.dialog.auto_publish)
        ));
        Ok(exit_codes::SUCCESS)
    }
}

/// 対象アイテムを選び、正本を組み立てる（説明文をファイルから取り出し、画像を検証する）。
/// --item はすべて設定に存在する必要がある（打ち間違いで別のアイテムを触らないため）。
///
/// `--only` で対象の種類を、`--image-scope` で画像の範囲を絞る。`--locale` はテキストのロケールと
/// ローカライズ版スクリーンショットのロケールに効く（全言語向けの画像はロケールを持たないので絞らない）
pub fn select_targets(config: &EdictoraConfig, command: &CliCommand) -> Result<Vec<ExpectedItem>> {
    if config.items.is_empty() {
        return Err(Error::Config(tr!(
            "cli.the_config_file_has_no_items",
            source_path = config.source_path.display()
        )));
    }

    let items: Vec<&config::ItemConfig> = if command.item_ids.is_empty() {
        config.items.iter().collect()
    } else {
        command
            .item_ids
            .iter()
            .map(|id| {
                config.find_item(id).ok_or_else(|| {
                    Error::Config(tr!("cli.item_is_not_in_the_config_file", id = id))
                })
            })
            .collect::<Result<_>>()?
    };

    let explicit = !command.item_ids.is_empty();
    let codes = &command.locale_codes;
    let mut result = Vec::new();
    for item in items {
        // カテゴリ・言語だけを書いたアイテムも、テキスト（--only text）の対象にする
        let want_text = command.only.text()
            && (!item.locales.is_empty() || item.category.is_some() || item.language.is_some());
        let want_images = command.only.images() && item.images.is_some();
        // 「プライバシー」タブ・「配布」タブは全言語共通なので、--locale では絞らない（全言語向けの画像と同じ）
        let want_privacy = command.only.privacy() && item.privacy.is_some();
        let visibility = item.visibility.filter(|_| command.only.distribution());

        // ロケールの指定が、このアイテムのどこに当たるか（テキストの言語・ローカライズ版スクリーンショットの言語）
        let in_text = |c: &str| want_text && item.locales.iter().any(|l| eq_ic(&l.code, c));
        let in_images = |c: &str| {
            want_images
                && command
                    .image_scope
                    .includes(ImageSlot::LocalizedScreenshots)
                && item
                    .images
                    .as_ref()
                    .is_some_and(|i| i.localized_screenshots.iter().any(|(l, _)| eq_ic(l, c)))
        };
        let matched: Vec<String> = codes
            .iter()
            .filter(|c| in_text(c) || in_images(c))
            .cloned()
            .collect();
        if !codes.is_empty() {
            if explicit {
                // アイテムを明示したなら、指定ロケールが無いのは誤り
                if let Some(missing) = codes.iter().find(|c| !in_text(c) && !in_images(c)) {
                    return Err(Error::Config(tr!(
                        "listing.has_no_locale_in_the_config_file",
                        display_name = item.display_name,
                        item_id = item.item_id,
                        code = missing
                    )));
                }
            } else if matched.is_empty() {
                // 全アイテムが対象なら、指定ロケールを持つアイテムだけを残す
                continue;
            }
        }

        let mut expected = if want_text {
            let mut e = build_expected(item)?;
            if !codes.is_empty() {
                let text_codes: Vec<String> =
                    codes.iter().filter(|c| in_text(c)).cloned().collect();
                if text_codes.is_empty() {
                    // ロケールの指定がローカライズ版スクリーンショットだけに当たる。テキストは今回は対象外
                    e.locales.clear();
                } else {
                    e = e.filter_locales(&text_codes)?;
                }
            }
            e
        } else {
            ExpectedItem {
                item_id: item.item_id.clone(),
                display_name: item.display_name.clone(),
                locales: Vec::new(),
                category: None,
                language: None,
                visibility: None,
                images: None,
                privacy: None,
            }
        };
        if want_images {
            expected.images = build_expected_images(item, command.image_scope, codes)?;
        }

        if want_privacy {
            expected.privacy = privacy::build_expected(item)?;
        }
        expected.visibility = visibility;

        let has_work = expected.has_text()
            || expected.has_images()
            || expected.has_privacy()
            || expected.has_distribution();
        if !has_work {
            if explicit {
                return Err(Error::Config(tr!(
                    "cli.the_item_has_nothing_to_do_with_these_options",
                    id = item.item_id
                )));
            }
            continue;
        }
        result.push(expected);
    }

    if result.is_empty() {
        return Err(Error::Config(if codes.is_empty() {
            trs!("cli.no_item_in_the_config_file_has_targets").to_string()
        } else {
            tr!(
                "cli.no_item_in_the_config_file_has",
                locale_codes = codes.join(", ")
            )
        }));
    }
    Ok(result)
}

/// push のテキスト部分の出力行（見出し・カテゴリ・ロケールごとの結果）。`category` は正本のカテゴリのキー
fn push_text_lines(result: &services::PushResult, category: Option<&str>) -> Vec<String> {
    let mut lines = vec![item_title(&result.item_name, &result.item_id)];
    if let Some(key) = category {
        lines.push(if result.category_updated {
            tr!("cli.category_saved_as_draft_and_verified", value = key)
        } else {
            trs!("cli.category_no_changes").to_string()
        });
    }
    if result.language_updated {
        lines.push(trs!("cli.language_saved_as_draft_and_verified").to_string());
    }
    for locale in &result.locales {
        lines.push(if locale.outcome == LocalePushOutcome::Saved {
            let names: Vec<&str> = locale
                .updated_fields
                .iter()
                .map(|f| f.display_name())
                .collect();
            tr!(
                "cli.saved_as_draft_and_verified",
                locale = locale.locale,
                text = names.join(trs!("cli.name_separator"))
            )
        } else {
            tr!(
                "cli.no_changes_matches_the_source_files",
                locale = locale.locale
            )
        });
    }
    lines
}

/// push の画像部分の出力行。`with_title` は、同じアイテムのテキストが先に見出しを出していないとき true
fn push_images_lines(result: &services::ImagePushResult, with_title: bool) -> Vec<String> {
    let mut lines = Vec::new();
    if with_title {
        lines.push(item_title(&result.item_name, &result.item_id));
    }
    for label in &result.saved {
        lines.push(tr!("cli.images_saved_as_draft_and_verified", label = label));
    }
    for label in &result.unchanged {
        lines.push(tr!("cli.images_no_changes", label = label));
    }
    lines
}

/// push の「プライバシー」タブ部分の出力行。`with_title` は、テキストも画像も先に見出しを出していないとき true
fn push_privacy_lines(result: &services::PrivacyPushResult, with_title: bool) -> Vec<String> {
    let mut lines = Vec::new();
    if with_title {
        lines.push(item_title(&result.item_name, &result.item_id));
    }
    if result.updated.is_empty() {
        lines.push(trs!("cli.privacy_no_changes").to_string());
    } else {
        let names: Vec<String> = result.updated.iter().map(|f| f.display_name()).collect();
        lines.push(tr!(
            "cli.privacy_saved_as_draft_and_verified",
            text = names.join(trs!("cli.name_separator"))
        ));
    }
    lines
}

fn item_header(item: &ExpectedItem, status: Option<&str>, locales: &[String]) -> String {
    let status = status
        .map(|s| tr!("cli.status", status = s))
        .unwrap_or_default();
    let locales = if locales.is_empty() {
        String::new()
    } else {
        tr!("cli.languages", locales = locales.join(", "))
    };
    format!(
        "{}{status}{locales}",
        item_title(&item.display_name, &item.item_id)
    )
}

/// diff の集計。差分と、失敗に数える状態（Error・NotFetched）を覚え、終了コードを決める
#[derive(Default)]
struct DiffTally {
    any_diff: bool,
    any_error: bool,
}

impl DiffTally {
    /// 1 行の状態を集計する
    fn record(&mut self, status: ComparisonStatus) {
        self.any_diff |= status == ComparisonStatus::Different;
        self.any_error |= matches!(
            status,
            ComparisonStatus::Error | ComparisonStatus::NotFetched
        );
    }

    /// 行にならない失敗（読み出しエラーなど）を数える
    fn mark_error(&mut self) {
        self.any_error = true;
    }

    /// 失敗 > 差分あり > 成功 の順
    fn exit_code(&self) -> i32 {
        if self.any_error {
            exit_codes::FAILURE
        } else if self.any_diff {
            exit_codes::DIFFERENCES
        } else {
            exit_codes::SUCCESS
        }
    }
}

/// アイテムの見出し行（`== 名前 (ID)`）。出力の書式を 1 か所に固定する
/// ホームページ URL が未設定・空のアイテムへの警告文（該当しなければ None）。判定は `ExpectedItem::lacks_homepage_url`
pub fn homepage_warning(expected: &ExpectedItem) -> Option<String> {
    expected.lacks_homepage_url().then(|| {
        let name = format!("{} ({})", expected.display_name, expected.item_id);
        tr!(
            "cli.homepage_url_is_required_to_submit_for_review",
            name = name
        )
    })
}

fn item_title(name: &str, id: &str) -> String {
    format!("== {name} ({id})")
}

/// 自動公開の表示
pub fn auto_publish_text(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => trs!("cli.on"),
        Some(false) => trs!("cli.off"),
        None => trs!("cli.unknown"),
    }
}

/// 「エラー: <本文>」の 1 行（接頭辞を表示言語に合わせる。本文は作った時点の言語のまま）
fn error_line(message: &str) -> String {
    tr!("cli.error_2", message = message)
}

fn indent(text: &str) -> String {
    text.split('\n')
        .map(|l| format!("  {l}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::images::CurrentImage;
    use crate::listing::{ExpectedLocale, FieldValues, LocaleSnapshot};
    use crate::privacy::{ExpectedPrivacy, ExpectedRemoteCode, PrivacyReading};
    use crate::services::SlotReading;

    /// Chrome を開いてはいけないテストで渡す関数（呼ばれたら失敗させる）
    fn no_browser(_: &DashboardBrowserOptions, _: &CancelToken) -> Result<DashboardBrowser> {
        panic!("このテストでは Chrome を開いてはいけません");
    }

    /// 表示用の関数を、書き込み先を差し替えた CliApp で呼び、(戻り値, 標準出力) を返す。保存先は使わない
    fn print_with<R>(print: impl FnOnce(&CliApp) -> R) -> (R, String) {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let opener: &BrowserOpener = &no_browser;
        let result = {
            let app = CliApp::new(
                &mut out,
                &mut err,
                AppPaths::new("unused", "unused"),
                opener,
            );
            print(&app)
        };
        (result, String::from_utf8(out).unwrap())
    }

    fn values(pairs: &[(ListingField, &str)]) -> FieldValues {
        pairs.iter().map(|(f, v)| (*f, v.to_string())).collect()
    }

    fn expected_with(locales: Vec<ExpectedLocale>) -> ExpectedItem {
        ExpectedItem {
            item_id: "abcdefghijklmnopabcdefghijklmnop".to_string(),
            display_name: "テスト".to_string(),
            locales,
            category: None,
            language: None,
            visibility: None,
            images: None,
            privacy: None,
        }
    }

    fn item_snapshot(locales: Vec<LocaleSnapshot>) -> ItemSnapshot {
        ItemSnapshot {
            item_id: "abcdefghijklmnopabcdefghijklmnop".to_string(),
            status_text: None,
            available_locales: Vec::new(),
            locales,
            category: None,
            language: None,
            error: None,
        }
    }

    /// `select_targets` は設定（説明文のファイルや画像を持たない形）から対象を選ぶ
    mod select_targets {
        use std::collections::BTreeMap;
        use std::path::PathBuf;

        use super::*;
        use crate::config::{ItemConfig, LocaleConfig};

        const ITEM_A: &str = "abcdefghijklmnopabcdefghijklmnop";
        const ITEM_B: &str = "ponmlkjihgfedcbaponmlkjihgfedcba";

        fn locale_config(code: &str) -> LocaleConfig {
            LocaleConfig {
                code: code.to_string(),
                description: None,
                urls: BTreeMap::from([(
                    ListingField::HomepageUrl,
                    format!("https://example.com/{code}"),
                )]),
            }
        }

        fn item_config(id: &str, name: &str, locales: &[&str]) -> ItemConfig {
            ItemConfig {
                item_id: id.to_string(),
                display_name: name.to_string(),
                base_directory: PathBuf::from("C:/repo"),
                locales: locales.iter().map(|c| locale_config(c)).collect(),
                category: None,
                language: None,
                visibility: None,
                images: None,
                privacy: None,
            }
        }

        fn config_of(items: Vec<ItemConfig>) -> EdictoraConfig {
            EdictoraConfig {
                source_path: PathBuf::from("C:/repo/config.json"),
                profile_directory: PathBuf::from("C:/profile"),
                chrome_path: None,
                google_account: None,
                items,
                amo_addons: Vec::new(),
            }
        }

        /// 2 件: A（ja・en）と B（ja のみ）
        fn two_items() -> EdictoraConfig {
            config_of(vec![
                item_config(ITEM_A, "A", &["ja", "en"]),
                item_config(ITEM_B, "B", &["ja"]),
            ])
        }

        fn select(config: &EdictoraConfig, args: &[&str]) -> Result<Vec<ExpectedItem>> {
            select_targets(config, &args::parse(args).unwrap())
        }

        /// 選ばれたアイテムの ID と、そのテキストのロケールのコード
        fn chosen(result: Result<Vec<ExpectedItem>>) -> Vec<(String, Vec<String>)> {
            result
                .unwrap()
                .into_iter()
                .map(|i| (i.item_id, i.locales.into_iter().map(|l| l.code).collect()))
                .collect()
        }

        fn config_message(result: Result<Vec<ExpectedItem>>) -> String {
            match result {
                Err(Error::Config(message)) => message,
                other => panic!("設定の誤りになるはず: {other:?}"),
            }
        }

        fn pair(id: &str, locales: &[&str]) -> (String, Vec<String>) {
            (
                id.to_string(),
                locales.iter().map(|l| l.to_string()).collect(),
            )
        }

        #[test]
        fn アイテムが無い設定() {
            let result = select(&config_of(Vec::new()), &["diff"]);

            assert_eq!(
                config_message(result),
                "設定ファイルに items がありません: C:/repo/config.json"
            );
        }

        #[test]
        fn 指定が無ければ全アイテムを設定の並びで選ぶ() {
            let result = select(&two_items(), &["diff"]);

            assert_eq!(
                chosen(result),
                vec![pair(ITEM_A, &["ja", "en"]), pair(ITEM_B, &["ja"])]
            );
        }

        #[test]
        fn アイテムは指定した順に選ぶ() {
            let result = select(&two_items(), &["diff", "--item", ITEM_B, "--item", ITEM_A]);

            assert_eq!(
                chosen(result),
                vec![pair(ITEM_B, &["ja"]), pair(ITEM_A, &["ja", "en"])]
            );
        }

        #[test]
        fn 設定に無いアイテム() {
            let config = config_of(vec![item_config(ITEM_A, "A", &["ja"])]);

            let result = select(&config, &["diff", "--item", ITEM_A, "--item", ITEM_B]);

            assert_eq!(
                config_message(result),
                format!("設定ファイルにアイテム {ITEM_B} がありません")
            );
        }

        #[test]
        fn ロケールを指定すると全件では持つアイテムだけを残しロケールを絞る() {
            let result = select(&two_items(), &["diff", "--locale", "EN"]);

            assert_eq!(chosen(result), vec![pair(ITEM_A, &["en"])]);
        }

        #[test]
        fn ロケールは設定の並びで残る() {
            let result = select(&two_items(), &["diff", "--locale", "en", "--locale", "ja"]);

            assert_eq!(
                chosen(result),
                vec![pair(ITEM_A, &["en", "ja"]), pair(ITEM_B, &["ja"])]
            );
        }

        #[test]
        fn 一部のロケールだけ当たるアイテムはその分だけ残る() {
            let result = select(&two_items(), &["diff", "--locale", "ja", "--locale", "fr"]);

            assert_eq!(
                chosen(result),
                vec![pair(ITEM_A, &["ja"]), pair(ITEM_B, &["ja"])]
            );
        }

        #[test]
        fn どのアイテムにも無いロケール() {
            let result = select(&two_items(), &["diff", "--locale", "fr", "--locale", "de"]);

            assert_eq!(
                config_message(result),
                "指定したロケール（fr, de）を持つアイテムが設定にありません"
            );
        }

        #[test]
        fn 明示したアイテムに無いロケールは誤り() {
            let result = select(&two_items(), &["diff", "--item", ITEM_B, "--locale", "en"]);

            assert_eq!(
                config_message(result),
                format!("B ({ITEM_B}) の設定にロケール en がありません")
            );
        }

        #[test]
        fn 明示したアイテムの最初に欠けたロケールを示す() {
            let result = select(
                &two_items(),
                &[
                    "diff", "--item", ITEM_A, "--locale", "ja", "--locale", "fr", "--locale", "de",
                ],
            );

            assert_eq!(
                config_message(result),
                format!("A ({ITEM_A}) の設定にロケール fr がありません")
            );
        }

        #[test]
        fn 明示したアイテムが持つロケール() {
            let result = select(&two_items(), &["diff", "--item", ITEM_A, "--locale", "en"]);

            assert_eq!(chosen(result), vec![pair(ITEM_A, &["en"])]);
        }

        #[test]
        fn カテゴリだけのアイテムはロケールが空のままテキストの対象になる() {
            let mut only_category = item_config(ITEM_B, "B", &[]);
            only_category.category = Some("tools".to_string());
            let config = config_of(vec![only_category]);

            let result = select(&config, &["diff"]);

            let items = result.unwrap();
            assert_eq!(
                items,
                vec![ExpectedItem {
                    item_id: ITEM_B.to_string(),
                    display_name: "B".to_string(),
                    locales: Vec::new(),
                    category: Some("tools".to_string()),
                    language: None,
                    visibility: None,
                    images: None,
                    privacy: None,
                }]
            );
        }

        #[test]
        fn テキストもカテゴリも無いアイテムは全件では飛ばす() {
            let config = config_of(vec![
                item_config(ITEM_B, "B", &[]),
                item_config(ITEM_A, "A", &["ja"]),
            ]);

            let result = select(&config, &["diff"]);

            assert_eq!(chosen(result), vec![pair(ITEM_A, &["ja"])]);
        }

        #[test]
        fn テキストもカテゴリも無いアイテムを明示したら誤り() {
            let config = config_of(vec![item_config(ITEM_B, "B", &[])]);

            let result = select(&config, &["diff", "--item", ITEM_B]);

            assert_eq!(
                config_message(result),
                format!(
                    "アイテム {ITEM_B} には、指定したオプションで処理する対象がありません（--only・--image-scope と、設定の images・locales を確認してください）"
                )
            );
        }

        #[test]
        fn 対象を持つアイテムが1つも無い() {
            let result = select(&two_items(), &["diff", "--only", "images"]);

            assert_eq!(
                config_message(result),
                "指定したオプションで処理する対象を持つアイテムが設定ファイルにありません"
            );
        }

        #[test]
        fn only_textの外ではテキストを対象にしない() {
            let result = select(&two_items(), &["diff", "--only", "privacy"]);

            assert!(matches!(result, Err(Error::Config(_))), "{result:?}");
        }
    }

    mod push_text_lines {
        use super::*;
        use crate::services::{LocalePushResult, PushResult};

        fn result(category_updated: bool, locales: Vec<LocalePushResult>) -> PushResult {
            PushResult {
                item_id: "abcdefghijklmnopabcdefghijklmnop".to_string(),
                item_name: "テスト".to_string(),
                category_updated,
                language_updated: false,
                locales,
                final_comparison: Vec::new(),
            }
        }

        fn locale(
            code: &str,
            outcome: LocalePushOutcome,
            fields: &[ListingField],
        ) -> LocalePushResult {
            LocalePushResult {
                locale: code.to_string(),
                outcome,
                updated_fields: fields.to_vec(),
            }
        }

        const TITLE: &str = "== テスト (abcdefghijklmnopabcdefghijklmnop)";

        #[test]
        fn 見出しだけ() {
            assert_eq!(push_text_lines(&result(false, Vec::new()), None), [TITLE]);
        }

        #[test]
        fn 保存したロケールは更新した欄を中黒でつなぐ() {
            let saved = locale(
                "ja",
                LocalePushOutcome::Saved,
                &[ListingField::Description, ListingField::HomepageUrl],
            );

            assert_eq!(
                push_text_lines(&result(false, vec![saved]), None),
                [TITLE, "  [ja] 下書き保存・照合済み: 説明・ホームページ URL"]
            );
        }

        #[test]
        fn 差分の無いロケールは変更なし() {
            let unchanged = locale("en", LocalePushOutcome::Unchanged, &[]);

            assert_eq!(
                push_text_lines(&result(false, vec![unchanged]), None),
                [TITLE, "  [en] 変更なし（正本と一致）"]
            );
        }

        #[test]
        fn ロケールは渡された順に並ぶ() {
            let locales = vec![
                locale("en", LocalePushOutcome::Unchanged, &[]),
                locale("ja", LocalePushOutcome::Saved, &[ListingField::Description]),
            ];

            assert_eq!(
                push_text_lines(&result(false, locales), None),
                [
                    TITLE,
                    "  [en] 変更なし（正本と一致）",
                    "  [ja] 下書き保存・照合済み: 説明"
                ]
            );
        }

        #[test]
        fn カテゴリを保存したらロケールの前に出す() {
            let unchanged = locale("ja", LocalePushOutcome::Unchanged, &[]);

            assert_eq!(
                push_text_lines(&result(true, vec![unchanged]), Some("developer_tools")),
                [
                    TITLE,
                    "  [カテゴリ] 下書き保存・照合済み: developer_tools",
                    "  [ja] 変更なし（正本と一致）"
                ]
            );
        }

        #[test]
        fn カテゴリが正本にあって差分が無ければ変更なし() {
            assert_eq!(
                push_text_lines(&result(false, Vec::new()), Some("developer_tools")),
                [TITLE, "  [カテゴリ] 変更なし（正本と一致）"]
            );
        }

        #[test]
        fn カテゴリが正本に無ければ更新済みでも出さない() {
            assert_eq!(push_text_lines(&result(true, Vec::new()), None), [TITLE]);
        }
    }

    mod push_images_lines {
        use super::*;
        use crate::services::ImagePushResult;

        fn result(saved: &[&str], unchanged: &[&str]) -> ImagePushResult {
            ImagePushResult {
                item_id: "abcdefghijklmnopabcdefghijklmnop".to_string(),
                item_name: "テスト".to_string(),
                saved: saved.iter().map(|s| s.to_string()).collect(),
                unchanged: unchanged.iter().map(|s| s.to_string()).collect(),
                final_comparison: Vec::new(),
            }
        }

        const TITLE: &str = "== テスト (abcdefghijklmnopabcdefghijklmnop)";

        #[test]
        fn テキストが見出しを出していれば出さない() {
            assert_eq!(
                push_images_lines(&result(&["アイコン"], &[]), false),
                ["  アイコン: 下書き保存して照合しました"]
            );
        }

        #[test]
        fn 画像だけなら見出しから出す() {
            assert_eq!(
                push_images_lines(&result(&[], &["アイコン"]), true),
                [TITLE, "  アイコン: 変更なし（正本と一致）"]
            );
        }

        #[test]
        fn 保存したものを先に_変更なしを後に並べる() {
            assert_eq!(
                push_images_lines(&result(&["A", "B"], &["C"]), false),
                [
                    "  A: 下書き保存して照合しました",
                    "  B: 下書き保存して照合しました",
                    "  C: 変更なし（正本と一致）"
                ]
            );
        }

        #[test]
        fn 何も無ければ空() {
            assert_eq!(
                push_images_lines(&result(&[], &[]), false),
                Vec::<String>::new()
            );
        }
    }

    mod push_privacy_lines {
        use super::*;
        use crate::privacy::{PrivacyComparison, PrivacyField};
        use crate::services::PrivacyPushResult;

        fn result(updated: Vec<PrivacyField>) -> PrivacyPushResult {
            PrivacyPushResult {
                item_id: "abcdefghijklmnopabcdefghijklmnop".to_string(),
                item_name: "テスト".to_string(),
                updated,
                final_comparison: PrivacyComparison {
                    item_id: "abcdefghijklmnopabcdefghijklmnop".to_string(),
                    item_name: "テスト".to_string(),
                    rows: Vec::new(),
                    error: None,
                },
            }
        }

        const TITLE: &str = "== テスト (abcdefghijklmnopabcdefghijklmnop)";

        #[test]
        fn 差分が無ければ変更なし() {
            assert_eq!(
                push_privacy_lines(&result(Vec::new()), false),
                ["「プライバシー」タブ: 変更なし（正本と一致）"]
            );
        }

        #[test]
        fn 更新した欄を中黒でつなぐ() {
            let updated = vec![
                PrivacyField::SinglePurpose,
                PrivacyField::Permission("activeTab".to_string()),
            ];

            assert_eq!(
                push_privacy_lines(&result(updated), false),
                [
                    "「プライバシー」タブ: 下書き保存して照合しました（単一用途の説明・権限の正当性（activeTab））"
                ]
            );
        }

        #[test]
        fn 先の節が見出しを出していなければ見出しから出す() {
            assert_eq!(
                push_privacy_lines(&result(Vec::new()), true),
                [TITLE, "「プライバシー」タブ: 変更なし（正本と一致）"]
            );
        }
    }

    mod homepage_warning {
        use super::*;

        fn item(homepages: &[Option<&str>]) -> ExpectedItem {
            let locales = homepages
                .iter()
                .enumerate()
                .map(|(i, h)| {
                    let pairs: Vec<(ListingField, &str)> = h
                        .map(|v| (ListingField::HomepageUrl, v))
                        .into_iter()
                        .chain([(ListingField::OfficialUrl, "https://example.com")])
                        .collect();
                    ExpectedLocale::new(&format!("l{i}"), values(&pairs))
                })
                .collect();
            expected_with(locales)
        }

        #[test]
        fn 未設定なら警告する() {
            let line = homepage_warning(&item(&[None])).unwrap();
            assert!(line.contains("homepageUrl"));
            assert!(line.contains("abcdefghijklmnopabcdefghijklmnop"));
        }

        #[test]
        fn 空文字や空白だけでも警告する() {
            assert!(homepage_warning(&item(&[Some("")])).is_some());
            assert!(homepage_warning(&item(&[Some("  ")])).is_some());
        }

        #[test]
        fn 値があれば警告しない() {
            assert!(homepage_warning(&item(&[Some("https://example.com")])).is_none());
        }

        #[test]
        fn どれかのロケールに値があれば警告しない() {
            assert!(homepage_warning(&item(&[None, Some("https://example.com")])).is_none());
        }

        #[test]
        fn テキストのロケールが無ければ判断できないので警告しない() {
            assert!(homepage_warning(&item(&[])).is_none());
        }
    }

    mod print_pulled_text {
        use super::*;

        fn print(expected: &ExpectedItem, snapshot: &ItemSnapshot) -> (bool, String) {
            print_with(|app| app.print_pulled_text(expected, snapshot))
        }

        #[test]
        fn アイテム全体の読み出し失敗() {
            let expected = expected_with(vec![]);
            let mut snapshot = item_snapshot(vec![]);
            snapshot.error = Some("開けません".to_string());

            let (failed, output) = print(&expected, &snapshot);

            assert_eq!((failed, output.as_str()), (true, "  エラー: 開けません\n"));
        }

        #[test]
        fn 説明は文字数つきの見出しでそのほかの欄は見出しだけ() {
            let expected = expected_with(vec![ExpectedLocale::new(
                "ja",
                values(&[
                    (ListingField::Description, "x"),
                    (ListingField::OfficialUrl, "x"),
                ]),
            )]);
            let snapshot = item_snapshot(vec![LocaleSnapshot::ok(
                "ja",
                values(&[
                    (ListingField::Description, "日本語"),
                    (ListingField::OfficialUrl, "https://example.com/"),
                ]),
            )]);

            let (failed, output) = print(&expected, &snapshot);

            assert_eq!(
                (failed, output.as_str()),
                (
                    false,
                    "-- [ja] 説明（3 文字）\n日本語\n-- [ja] 公式 URL\nhttps://example.com/\n"
                )
            );
        }

        #[test]
        fn 読み出した値に欄が無ければ空の本文を出す() {
            let expected = expected_with(vec![ExpectedLocale::new(
                "ja",
                values(&[(ListingField::SupportUrl, "x")]),
            )]);
            let snapshot = item_snapshot(vec![LocaleSnapshot::ok("ja", values(&[]))]);

            let (failed, output) = print(&expected, &snapshot);

            assert_eq!(
                (failed, output.as_str()),
                (false, "-- [ja] サポート URL\n\n")
            );
        }

        #[test]
        fn ロケールが読み出し結果に無ければ読み出せなかったと出す() {
            let expected = expected_with(vec![ExpectedLocale::new(
                "ja",
                values(&[(ListingField::OfficialUrl, "x")]),
            )]);
            let snapshot = item_snapshot(vec![]);

            let (failed, output) = print(&expected, &snapshot);

            assert_eq!(
                (failed, output.as_str()),
                (true, "-- [ja] エラー: 読み出せませんでした\n")
            );
        }

        #[test]
        fn ロケールの読み出しが失敗していればその理由を出す() {
            let expected = expected_with(vec![ExpectedLocale::new(
                "ja",
                values(&[(ListingField::OfficialUrl, "x")]),
            )]);
            let snapshot = item_snapshot(vec![LocaleSnapshot::failed("ja", "タイムアウト")]);

            let (failed, output) = print(&expected, &snapshot);

            assert_eq!(
                (failed, output.as_str()),
                (true, "-- [ja] エラー: タイムアウト\n")
            );
        }

        #[test]
        fn ロケールの失敗は次のロケールの表示を止めない() {
            let expected = expected_with(vec![
                ExpectedLocale::new("ja", values(&[(ListingField::OfficialUrl, "x")])),
                ExpectedLocale::new("en", values(&[(ListingField::OfficialUrl, "x")])),
            ]);
            let snapshot = item_snapshot(vec![
                LocaleSnapshot::failed("ja", "x"),
                LocaleSnapshot::ok("en", values(&[(ListingField::OfficialUrl, "u")])),
            ]);

            let (failed, output) = print(&expected, &snapshot);

            assert_eq!(
                (failed, output.as_str()),
                (true, "-- [ja] エラー: x\n-- [en] 公式 URL\nu\n")
            );
        }

        #[test]
        fn カテゴリは全言語共通でロケールの後に1回出す() {
            let expected = expected_with(vec![ExpectedLocale::new(
                "ja",
                values(&[(ListingField::OfficialUrl, "x")]),
            )]);
            let mut snapshot = item_snapshot(vec![LocaleSnapshot::ok(
                "ja",
                values(&[(ListingField::OfficialUrl, "u")]),
            )]);
            snapshot.category = Some(Ok("未知の値".to_string()));

            let (failed, output) = print(&expected, &snapshot);

            assert_eq!(
                (failed, output.as_str()),
                (false, "-- [ja] 公式 URL\nu\n-- カテゴリ\n未知の値\n")
            );
        }

        #[test]
        fn カテゴリの読み出し失敗は失敗として数える() {
            let expected = expected_with(vec![]);
            let mut snapshot = item_snapshot(vec![]);
            snapshot.category = Some(Err("見つかりません".to_string()));

            let (failed, output) = print(&expected, &snapshot);

            assert_eq!(
                (failed, output.as_str()),
                (true, "-- カテゴリ エラー: 見つかりません\n")
            );
        }
    }

    mod print_pulled_images {
        use super::*;

        fn snapshot(slots: Vec<SlotReading>) -> ImageSnapshot {
            ImageSnapshot {
                item_id: "abcdefghijklmnopabcdefghijklmnop".to_string(),
                status_text: None,
                available_locales: Vec::new(),
                slots,
                error: None,
            }
        }

        fn image(alt: &str, hash: std::result::Result<&str, &str>) -> CurrentImage {
            CurrentImage {
                alt: alt.to_string(),
                pixel_sha256: hash.map(str::to_string).map_err(str::to_string),
            }
        }

        fn print(snapshot: &ImageSnapshot) -> (bool, String) {
            print_with(|app| app.print_pulled_images(snapshot))
        }

        #[test]
        fn アイテム全体の読み出し失敗() {
            let mut snapshot = snapshot(vec![]);
            snapshot.error = Some("開けません".to_string());

            let (failed, output) = print(&snapshot);

            assert_eq!((failed, output.as_str()), (true, "  エラー: 開けません\n"));
        }

        #[test]
        fn スロットが無ければ何も出さない() {
            let (failed, output) = print(&snapshot(vec![]));

            assert_eq!((failed, output.as_str()), (false, ""));
        }

        #[test]
        fn 画像は枚数と通し番号とaltと原本のハッシュの先頭12文字を出す() {
            let reading = SlotReading {
                slot: ImageSlot::GlobalScreenshots,
                locale: None,
                images: Ok(vec![
                    image("スクリーンショット 1", Ok("0123456789ABCDEF0123")),
                    image("スクリーンショット 2", Ok("FEDCBA987654")),
                ]),
            };

            let (failed, output) = print(&snapshot(vec![reading]));

            assert_eq!(
                (failed, output.as_str()),
                (
                    false,
                    "-- 全言語向けスクリーンショット（2 枚）\n  1. スクリーンショット 1  0123456789AB\n  2. スクリーンショット 2  FEDCBA987654\n"
                )
            );
        }

        #[test]
        fn ハッシュが12文字に満たなければそのまま出す() {
            let reading = SlotReading {
                slot: ImageSlot::Icon,
                locale: None,
                images: Ok(vec![image("アイコン", Ok("ABC"))]),
            };

            let (_, output) = print(&snapshot(vec![reading]));

            assert_eq!(output, "-- ショップ アイコン（1 枚）\n  1. アイコン  ABC\n");
        }

        #[test]
        fn ローカライズ版のスロットはロケールつきの見出しにする() {
            let reading = SlotReading {
                slot: ImageSlot::LocalizedScreenshots,
                locale: Some("ja".to_string()),
                images: Ok(vec![]),
            };

            let (failed, output) = print(&snapshot(vec![reading]));

            assert_eq!(
                (failed, output.as_str()),
                (false, "-- [ja] ローカライズ版スクリーンショット（0 枚）\n")
            );
        }

        #[test]
        fn スロットの読み出し失敗は理由を出して失敗にする() {
            let reading = SlotReading {
                slot: ImageSlot::Marquee,
                locale: None,
                images: Err("読めません".to_string()),
            };

            let (failed, output) = print(&snapshot(vec![reading]));

            assert_eq!(
                (failed, output.as_str()),
                (
                    true,
                    "-- マーキー プロモーション タイル エラー: 読めません\n"
                )
            );
        }

        #[test]
        fn ハッシュを作れない画像はハッシュの代わりに理由を出して失敗にする() {
            let reading = SlotReading {
                slot: ImageSlot::Icon,
                locale: None,
                images: Ok(vec![image("アイコン", Err("デコード失敗"))]),
            };

            let (failed, output) = print(&snapshot(vec![reading]));

            assert_eq!(
                (failed, output.as_str()),
                (
                    true,
                    "-- ショップ アイコン（1 枚）\n  1. アイコン  エラー: デコード失敗\n"
                )
            );
        }
    }

    mod print_pulled_privacy {
        use super::*;

        fn snapshot(reading: Option<PrivacyReading>, error: Option<&str>) -> PrivacySnapshot {
            PrivacySnapshot {
                item_id: "abcdefghijklmnopabcdefghijklmnop".to_string(),
                status_text: None,
                reading,
                error: error.map(str::to_string),
            }
        }

        fn expected_item(privacy: Option<ExpectedPrivacy>) -> ExpectedItem {
            let mut item = expected_with(vec![]);
            item.privacy = privacy;
            item
        }

        fn print(expected: &ExpectedItem, snapshot: &PrivacySnapshot) -> (bool, String) {
            print_with(|app| app.print_pulled_privacy(expected, snapshot))
        }

        #[test]
        fn 読み出し失敗() {
            let expected = expected_item(Some(ExpectedPrivacy::default()));

            let (failed, output) = print(&expected, &snapshot(None, Some("開けません")));

            assert_eq!((failed, output.as_str()), (true, "  エラー: 開けません\n"));
        }

        #[test]
        fn 読み出した値が無ければ何も出さずに失敗にする() {
            let expected = expected_item(Some(ExpectedPrivacy::default()));

            let (failed, output) = print(&expected, &snapshot(None, None));

            assert_eq!((failed, output.as_str()), (true, ""));
        }

        #[test]
        fn 正本にプライバシーの対象が無ければ何も出さずに失敗にする() {
            let reading = PrivacyReading::default();

            let (failed, output) = print(&expected_item(None), &snapshot(Some(reading), None));

            assert_eq!((failed, output.as_str()), (true, ""));
        }

        #[test]
        fn 長い本文の欄は文字数つきの見出しで短い欄は見出しだけ() {
            let expected = expected_item(Some(ExpectedPrivacy {
                single_purpose: Some("x".to_string()),
                policy_url: Some("x".to_string()),
                ..ExpectedPrivacy::default()
            }));
            let reading = PrivacyReading {
                single_purpose: Some("日本語".to_string()),
                policy_url: Some("https://example.com/p".to_string()),
                ..PrivacyReading::default()
            };

            let (failed, output) = print(&expected, &snapshot(Some(reading), None));

            assert_eq!(
                (failed, output.as_str()),
                (
                    false,
                    "-- [プライバシー] 単一用途の説明（3 文字）\n日本語\n-- [プライバシー] プライバシー ポリシーの URL\nhttps://example.com/p\n"
                )
            );
        }

        #[test]
        fn 画面に欄が無ければ比較と同じ文で理由を出して失敗にする() {
            let expected = expected_item(Some(ExpectedPrivacy {
                policy_url: Some("x".to_string()),
                ..ExpectedPrivacy::default()
            }));

            let (failed, output) =
                print(&expected, &snapshot(Some(PrivacyReading::default()), None));

            assert_eq!(
                (failed, output.as_str()),
                (
                    true,
                    "[プライバシー] プライバシー ポリシーの URL: エラー: ダッシュボードの「プライバシー」タブに「プライバシー ポリシーの URL」の欄がありません\n"
                )
            );
        }

        #[test]
        fn 未対応のリモートコードの欄は理由を出して失敗にする() {
            let expected = expected_item(Some(ExpectedPrivacy {
                remote_code: Some(ExpectedRemoteCode {
                    uses: false,
                    justification: None,
                }),
                ..ExpectedPrivacy::default()
            }));

            let (failed, output) =
                print(&expected, &snapshot(Some(PrivacyReading::default()), None));

            assert_eq!(
                (failed, output.as_str()),
                (
                    true,
                    "[プライバシー] リモートコードの使用: エラー: リモートコードの欄はまだ扱えません（ダッシュボード上の構造を実画面で確認できていないため）\n"
                )
            );
        }

        #[test]
        fn 設定に無い権限が画面にあれば不整合として出して失敗にする() {
            let expected = expected_item(Some(ExpectedPrivacy {
                permissions: Some(vec![("tabs".to_string(), "x".to_string())]),
                ..ExpectedPrivacy::default()
            }));
            let reading = PrivacyReading {
                screen_permissions: vec!["tabs".to_string(), "storage".to_string()],
                permissions: [("tabs".to_string(), "タブ用".to_string())].into(),
                ..PrivacyReading::default()
            };

            let (failed, output) = print(&expected, &snapshot(Some(reading), None));

            assert_eq!(
                (failed, output.as_str()),
                (
                    true,
                    "-- [プライバシー] 権限の正当性（tabs）（3 文字）\nタブ用\n[プライバシー] 権限の正当性（storage）: エラー: ダッシュボードに権限「storage」の欄がありますが、設定の privacy.permissions にありません\n"
                )
            );
        }
    }
}
