//! 専用プロファイルの Chrome と、その 1 タブへの CDP 接続をまとめたもの（C# の `DashboardBrowser`）。
//!
//! 使い方: [`DashboardBrowser::open`] → [`DashboardBrowser::ensure_logged_in`]（または [`DashboardBrowser::wait_for_login`]）
//! → [`DashboardBrowser::create_item_page`] で編集画面を操作 → [`DashboardBrowser::close`]（drop でも閉じる）。
//! publisherId はログイン確認時に URL から取り出してメモリにだけ持つ。外へは出さない。
//!
//! ログイン待ちの間はタブに接続しない（2026-11-13 の検証で手動ログインできたのは、タブに何も接続していない状態だったため）。
//! ブラウザ全体の接続から Target.getTargets で URL を見るだけにし、タブへの接続はログイン確認後の操作時に行う。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::cancel::CancelToken;
use crate::cdp::{CdpClient, CdpPage, DEFAULT_TIMEOUT};
use crate::chrome::{ChromeInstance, ChromeLaunchOptions, find_chrome, launch_or_attach};
use crate::dashboard::create_page::DashboardCreatePage;
use crate::dashboard::item_page::DashboardItemPage;
use crate::dashboard::page_scripts as scripts;
use crate::dashboard::selectors as sel;
use crate::dashboard::urls;
use crate::error::{Error, Result};
use crate::logging::{LogLevel, log};
use crate::tr;
use crate::util::starts_with_ic;

/// `Browser.getVersion` の UA が、画面なし（ヘッドレス）の Chrome のものか（純粋関数）。
/// UA が読めないときは false（止めずに従来どおり待つ）
pub fn is_headless_user_agent(user_agent: Option<&str>) -> bool {
    user_agent.is_some_and(|ua| ua.contains("HeadlessChrome"))
}

/// ダッシュボード用ブラウザの開き方
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashboardBrowserOptions {
    /// 専用プロファイル（ログイン状態を保持する。削除しない）
    pub profile_directory: PathBuf,
    /// chrome.exe（None なら自動検出）
    pub chrome_path: Option<PathBuf>,
    /// ウィンドウを表示するか。false（既定）ならヘッドレスで起動し、作業中に前面へ出てこない。
    /// ログインは利用者の操作が要るので true で開くこと
    pub show_browser: bool,
    /// CWS で使う Google アカウントのメールアドレス（設定の `googleAccount`。None なら既定のアカウントのまま）
    pub google_account: Option<String>,
    /// 失敗時のページのスナップショット（テキスト）の保存先
    pub diagnostics_directory: PathBuf,
}

impl DashboardBrowserOptions {
    /// 同じ指定でウィンドウを表示する版（ログイン用）
    pub fn visible(&self) -> DashboardBrowserOptions {
        DashboardBrowserOptions {
            show_browser: true,
            ..self.clone()
        }
    }
}

/// 専用プロファイルの Chrome と 1 タブへの接続
pub struct DashboardBrowser {
    chrome: ChromeInstance,
    client: Arc<CdpClient>,
    page: Option<CdpPage>,
    publisher_id: Option<String>,
    /// 設定の `googleAccount`。入口の URL の `authuser` と、画面のアカウントとの照合に使う
    google_account: Option<String>,
    diagnostics_directory: PathBuf,
    disposed: bool,
}

impl DashboardBrowser {
    /// Chrome を起動（または既存に接続）し、ブラウザ全体の CDP に接続する。タブにはまだ接続しない。
    /// ウィンドウを表示して新しく起動する場合は最初からダッシュボードの入口を開く
    pub fn open(
        options: &DashboardBrowserOptions,
        cancel: &CancelToken,
    ) -> Result<DashboardBrowser> {
        let chrome_path = options
            .chrome_path
            .clone()
            .or_else(find_chrome)
            .ok_or_else(|| {
                Error::Dashboard(tr!("dashboard.chrome_was_not_found_specify_chrome_exe"))
            })?;
        if !chrome_path.is_file() {
            let shown = chrome_path.display();
            return Err(Error::Dashboard(tr!(
                "dashboard.chrome_exe_does_not_exist",
                shown = shown
            )));
        }

        let mut chrome = launch_or_attach(
            &ChromeLaunchOptions {
                chrome_path,
                user_data_dir: options.profile_directory.clone(),
                // ヘッドレスでは UA の差し替え（get_page）より前にダッシュボードへ通信しないよう、空のページで起動する。
                // 入口へは ensure_logged_in が移動する
                start_url: if options.show_browser {
                    urls::root_url(options.google_account.as_deref())
                } else {
                    "about:blank".to_string()
                },
                headless: !options.show_browser,
            },
            cancel,
        )?;

        match CdpClient::connect(chrome.browser_ws_url()) {
            Ok(client) => Ok(DashboardBrowser {
                chrome,
                client,
                page: None,
                publisher_id: None,
                google_account: options.google_account.clone(),
                diagnostics_directory: options.diagnostics_directory.clone(),
                disposed: false,
            }),
            Err(e) => {
                chrome.close(None);
                Err(e)
            }
        }
    }

    /// Chrome との接続が生きているか（利用者が Chrome を閉じると false）
    pub fn is_connected(&self) -> bool {
        !self.disposed && self.client.is_connected()
    }

    /// ダッシュボードの入口を開き、ログイン済みか確かめる。未ログインなら `LoginRequired`
    pub fn ensure_logged_in(&mut self, cancel: &CancelToken) -> Result<()> {
        if !self.is_connected() {
            return Err(Error::Dashboard(tr!(
                "dashboard.the_connection_to_chrome_was_lost_open"
            )));
        }
        self.get_page(cancel)?;
        if self.publisher_id.is_some() {
            return Ok(());
        }
        let page = self.page.as_ref().expect("get_page 済み");
        page.prepare_for_input(cancel)?;
        page.navigate(&urls::root_url(self.google_account.as_deref()), cancel)?;

        // ダッシュボードは読み込み後に publisherId 付きの URL へ移る。ログイン画面へ移れば未ログイン
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            let url = page.get_url(cancel)?;
            if let Some(pid) = urls::try_parse_publisher_id(url.as_deref()) {
                // 設定のアカウントで開けているかを、書き込みの前に確かめる（別のアカウントなら publisherId を保持せず止める）
                self.verify_account(page, cancel)?;
                self.publisher_id = Some(pid);
                log("ダッシュボードへのログインを確認しました", LogLevel::Info);
                return Ok(());
            }
            if urls::is_login_page(url.as_deref()) {
                return Err(Error::LoginRequired);
            }
            cancel.sleep(Duration::from_millis(500))?;
        }
        Err(Error::Dashboard(tr!(
            "dashboard.could_not_reach_the_dashboard_30_seconds"
        )))
    }

    /// 設定の `googleAccount` があれば、画面のアカウント ボタンの名前のメールと照合する（無ければ何もしない）。
    /// ボタンは読み込み後に現れるので、一致・不一致が分かるまで少し待つ。不一致・読めないときはエラー。
    /// メールはエラー文にもログにも出さない
    fn verify_account(&self, page: &CdpPage, cancel: &CancelToken) -> Result<()> {
        let Some(expected) = self.google_account.as_deref() else {
            return Ok(());
        };
        // 言語の判定前なので、日本語の文言セットで読む（スナップショットは文言を使わない）
        let text = sel::dashboard_text_for_lang(Some(""))?;
        let script = scripts::snapshot(text);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let snapshot = page.evaluate(&script, cancel)?;
            match urls::check_account(expected, snapshot.as_str().unwrap_or("")) {
                urls::AccountCheck::Match => {
                    log(
                        "Google アカウントが設定と一致することを確認しました",
                        LogLevel::Info,
                    );
                    return Ok(());
                }
                urls::AccountCheck::Mismatch => {
                    log(
                        "ダッシュボードのアカウントが設定の googleAccount と異なるため止めます",
                        LogLevel::Error,
                    );
                    return Err(Error::Dashboard(tr!("dashboard.google_account_mismatch")));
                }
                urls::AccountCheck::NotFound => {}
            }
            if Instant::now() >= deadline {
                log(
                    "ダッシュボードのアカウントを読み取れないため止めます",
                    LogLevel::Error,
                );
                return Err(Error::Dashboard(tr!("dashboard.google_account_not_found")));
            }
            cancel.sleep(Duration::from_millis(500))?;
        }
    }

    /// 利用者が手動でログインしてダッシュボードに着くまで待つ。
    /// パスワードや確認コードには一切触れない（入力は利用者が Chrome の画面で行う）。タブにも接続しない
    pub fn wait_for_login(
        &mut self,
        timeout: Duration,
        progress: &dyn Fn(&str),
        cancel: &CancelToken,
    ) -> Result<()> {
        // 表示つきで開くつもりが、同じプロファイルで画面なしのまま残っている Chrome（孤児や同時実行の別 edictora）に
        // 接続したときは、窓が出ずに待ち続けてしまう。待たずに理由つきで止める
        if !self.chrome.owned_by_tool() {
            let version = self.browser_send("Browser.getVersion", None, cancel)?;
            if is_headless_user_agent(version.get("userAgent").and_then(Value::as_str)) {
                return Err(Error::Dashboard(tr!(
                    "dashboard.cannot_show_the_sign_in_window_headless_chrome"
                )));
            }
        }
        // 既に開いていた Chrome に接続した場合は、入口のタブを新しく開く（起動した場合は起動時に開いている）
        if !self.chrome.owned_by_tool() && self.find_dashboard_url(cancel)?.is_none() {
            self.browser_send(
                "Target.createTarget",
                Some(json!({ "url": urls::root_url(self.google_account.as_deref()) })),
                cancel,
            )?;
        }
        progress(&tr!("dashboard.sign_in_to_google_in_the_opened"));

        let deadline = Instant::now() + timeout;
        let mut announced = false;
        while Instant::now() < deadline {
            if !self.is_connected() {
                return Err(Error::Dashboard(tr!(
                    "dashboard.stopped_waiting_for_sign_in_because_chrome"
                )));
            }
            let (dashboard_url, on_login_page) = self.scan_targets(cancel)?;
            if let Some(pid) = urls::try_parse_publisher_id(dashboard_url.as_deref()) {
                self.publisher_id = Some(pid);
                progress(&tr!("dashboard.confirmed_sign_in_to_the_dashboard"));
                log("login: ダッシュボード到達を確認", LogLevel::Info);
                return Ok(());
            }
            if !announced && on_login_page {
                progress(&tr!("dashboard.the_google_sign_in_page_is_shown"));
                announced = true;
            }
            cancel.sleep(Duration::from_secs(1))?;
        }
        let minutes = timeout.as_secs() / 60;
        Err(Error::Dashboard(tr!(
            "dashboard.waited_minutes_for_sign_in_to_finish",
            minutes = minutes
        )))
    }

    /// アイテムの編集画面を操作するオブジェクトを作る（先にログイン確認が必要）
    pub fn create_item_page(&self) -> Result<DashboardItemPage<'_>> {
        match (&self.publisher_id, &self.page) {
            (Some(pid), Some(page)) => Ok(DashboardItemPage::new(
                page,
                pid.clone(),
                self.google_account.clone(),
                self.diagnostics_directory.clone(),
            )),
            _ => Err(Error::Dashboard(tr!(
                "dashboard.check_the_sign_in_with_ensure_logged"
            ))),
        }
    }

    /// アイテムの一覧と新規追加を操作するオブジェクトを作る（先にログイン確認が必要）
    pub fn create_list_page(&self) -> Result<DashboardCreatePage<'_>> {
        Ok(DashboardCreatePage::new(self.create_item_page()?))
    }

    fn browser_send(
        &self,
        method: &str,
        params: Option<Value>,
        cancel: &CancelToken,
    ) -> Result<Value> {
        self.client
            .send_with_cancel(method, params, None, DEFAULT_TIMEOUT, Some(cancel))
    }

    fn target_infos(&self, cancel: &CancelToken) -> Result<Vec<Value>> {
        let mut targets = self.browser_send("Target.getTargets", None, cancel)?;
        // 配列を所有権ごと取り出す（clone しない）。配列でなければ（欠落・別の型）空として扱う
        Ok(match targets.get_mut("targetInfos").map(Value::take) {
            Some(Value::Array(a)) => a,
            _ => Vec::new(),
        })
    }

    /// ブラウザ全体の接続から、全タブの URL を見る（タブには接続しない）
    fn scan_targets(&self, cancel: &CancelToken) -> Result<(Option<String>, bool)> {
        Ok(scan_target_urls(&self.target_infos(cancel)?))
    }

    fn find_dashboard_url(&self, cancel: &CancelToken) -> Result<Option<String>> {
        for t in self.target_infos(cancel)? {
            let url = t.get("url").and_then(Value::as_str).unwrap_or("");
            if t.get("type").and_then(Value::as_str) == Some("page")
                && starts_with_ic(url, urls::ROOT)
            {
                return Ok(Some(url.to_string()));
            }
        }
        Ok(None)
    }

    /// 操作に使うタブへ接続する（初回だけ）
    fn get_page(&mut self, cancel: &CancelToken) -> Result<()> {
        if self.page.is_some() {
            return Ok(());
        }
        let target_id = self.pick_page_target(cancel)?;
        let attach = self.browser_send(
            "Target.attachToTarget",
            Some(json!({ "targetId": target_id, "flatten": true })),
            cancel,
        )?;
        let session_id = attach
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Dashboard(tr!("dashboard.failed_to_attach_to_the_tab")))?
            .to_string();

        let page = CdpPage::new(self.client.clone(), session_id, target_id);
        page.enable(cancel)?;
        self.hide_headless_user_agent(&page, cancel)?;
        page.prepare_for_input(cancel)?;
        self.page = Some(page);
        Ok(())
    }

    /// ヘッドレスの UA に含まれる "HeadlessChrome" を "Chrome" に置き換え、通常の Chrome と同じ見え方にする。
    ///
    /// 2026-11-13 の検証ではこの置き換えをした状態でダッシュボードを操作できた。置き換えない状態は試していないため、
    /// サイト側の判定を変えないよう常に置き換える。ウィンドウ表示時の UA には含まれないので何もしない。
    fn hide_headless_user_agent(&self, page: &CdpPage, cancel: &CancelToken) -> Result<()> {
        let version = self.browser_send("Browser.getVersion", None, cancel)?;
        let Some(ua) = version.get("userAgent").and_then(Value::as_str) else {
            return Ok(());
        };
        if !ua.contains("HeadlessChrome") {
            return Ok(());
        }
        page.send(
            "Emulation.setUserAgentOverride",
            Some(json!({ "userAgent": ua.replace("HeadlessChrome", "Chrome") })),
            DEFAULT_TIMEOUT,
            cancel,
        )
        .map(|_| ())
    }

    /// 操作に使うタブを選ぶ。ダッシュボードを開いているタブがあればそれを、なければ通常のタブを使う。
    /// タブが 1 つも無ければ新しく作る
    fn pick_page_target(&self, cancel: &CancelToken) -> Result<String> {
        if let Some(id) = choose_page_target(&self.target_infos(cancel)?) {
            return Ok(id);
        }
        let created = self.browser_send(
            "Target.createTarget",
            Some(json!({ "url": "about:blank" })),
            cancel,
        )?;
        created
            .get("targetId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| Error::Dashboard(tr!("dashboard.could_not_create_a_tab")))
    }

    /// 終了する。自分で起動した Chrome は Browser.close で正常終了させる（プロファイルは残す）。
    /// 既に開いていた Chrome には接続を切るだけで、ウィンドウは閉じない。中断の合図は見ない
    pub fn close(&mut self) {
        if std::mem::replace(&mut self.disposed, true) {
            return;
        }
        self.publisher_id = None;
        if self.chrome.owned_by_tool() {
            self.chrome.close(Some(&self.client));
        } else if let Some(page) = &self.page {
            // 切断済みなら何もしない
            let _ = self.client.send(
                "Target.detachFromTarget",
                Some(json!({ "sessionId": page.session_id() })),
                None,
                Duration::from_secs(5),
            );
        }
        self.client.close();
    }
}

impl Drop for DashboardBrowser {
    fn drop(&mut self) {
        self.close();
    }
}

/// 全タブの情報（`Target.getTargets` の `targetInfos`）から、ログイン待ちの判断材料を取り出す（純粋関数）。
/// 戻り値は（publisherId 付きのダッシュボードの URL のうち最初のもの, ログイン画面のタブがあるか）。
/// `type` が `page` のタブだけを見る（拡張機能・サービスワーカーなどは数えない）
fn scan_target_urls(targets: &[Value]) -> (Option<String>, bool) {
    let mut dashboard = None;
    let mut login = false;
    for t in targets {
        if t.get("type").and_then(Value::as_str) != Some("page") {
            continue;
        }
        let url = t.get("url").and_then(Value::as_str);
        if dashboard.is_none() && urls::try_parse_publisher_id(url).is_some() {
            dashboard = url.map(str::to_string);
        }
        if urls::is_login_page(url) {
            login = true;
        }
    }
    (dashboard, login)
}

/// 全タブの情報から、操作に使うタブの `targetId` を選ぶ（純粋関数）。ダッシュボードの入口を開いているタブがあれば
/// それ、なければ最初の通常のタブ（`devtools://` のタブは除く）。どちらも無ければ `None`（呼び出し側が新しく作る）。
/// `type` が `page` で `targetId` があるタブだけを見る
fn choose_page_target(targets: &[Value]) -> Option<String> {
    let mut fallback: Option<String> = None;
    for t in targets {
        if t.get("type").and_then(Value::as_str) != Some("page") {
            continue;
        }
        let Some(id) = t.get("targetId").and_then(Value::as_str) else {
            continue;
        };
        let url = t.get("url").and_then(Value::as_str).unwrap_or("");
        if starts_with_ic(url, urls::ROOT) {
            return Some(id.to_string());
        }
        if !starts_with_ic(url, "devtools://") && fallback.is_none() {
            fallback = Some(id.to_string());
        }
    }
    fallback
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 全タブの情報の 1 件
    fn target(kind: &str, id: &str, url: &str) -> Value {
        json!({ "type": kind, "targetId": id, "url": url })
    }

    /// 架空の publisherId を持つダッシュボードの URL
    fn dashboard(rest: &str) -> String {
        format!(
            "https://chrome.google.com/webstore/devconsole/00000000-1111-2222-3333-444444444444{rest}"
        )
    }

    mod scan_target_urls {
        use super::*;

        #[test]
        fn no_tabs() {
            assert_eq!(scan_target_urls(&[]), (None, false));
        }

        #[test]
        fn a_dashboard_tab() {
            let url = dashboard("/abc/edit");
            let targets = [target("page", "T1", &url)];
            assert_eq!(scan_target_urls(&targets), (Some(url), false));
        }

        #[test]
        fn a_login_tab() {
            let targets = [target("page", "T1", "https://accounts.google.com/signin")];
            assert_eq!(scan_target_urls(&targets), (None, true));
        }

        #[test]
        fn a_dashboard_tab_and_a_login_tab() {
            let url = dashboard("");
            let targets = [
                target("page", "T1", "https://accounts.google.com/signin"),
                target("page", "T2", &url),
            ];
            assert_eq!(scan_target_urls(&targets), (Some(url), true));
        }

        #[test]
        fn two_dashboard_tabs_report_the_first() {
            let first = dashboard("/first");
            let second = dashboard("/second");
            let targets = [target("page", "T1", &first), target("page", "T2", &second)];
            assert_eq!(scan_target_urls(&targets), (Some(first), false));
        }

        #[test]
        fn the_dashboard_entrance_without_a_publisher_id() {
            let targets = [target("page", "T1", urls::ROOT)];
            assert_eq!(scan_target_urls(&targets), (None, false));
        }

        #[test]
        fn a_dashboard_url_in_a_tab_that_is_not_a_page() {
            let url = dashboard("/abc/edit");
            let targets = [
                target("service_worker", "T1", &url),
                target(
                    "background_page",
                    "T2",
                    "https://accounts.google.com/signin",
                ),
            ];
            assert_eq!(scan_target_urls(&targets), (None, false));
        }

        #[test]
        fn a_tab_without_a_url() {
            let targets = [json!({ "type": "page", "targetId": "T1" })];
            assert_eq!(scan_target_urls(&targets), (None, false));
        }

        #[test]
        fn a_tab_without_a_type() {
            let url = dashboard("/abc/edit");
            let targets = [json!({ "targetId": "T1", "url": url })];
            assert_eq!(scan_target_urls(&targets), (None, false));
        }
    }

    mod choose_page_target {
        use super::*;

        #[test]
        fn no_tabs() {
            assert_eq!(choose_page_target(&[]), None);
        }

        #[test]
        fn a_dashboard_tab_after_a_blank_tab() {
            let url = dashboard("/abc/edit");
            let targets = [
                target("page", "BLANK", "about:blank"),
                target("page", "DASH", &url),
            ];
            assert_eq!(choose_page_target(&targets), Some("DASH".to_string()));
        }

        #[test]
        fn the_dashboard_entrance_in_capitals() {
            let targets = [
                target("page", "BLANK", "about:blank"),
                target("page", "DASH", &urls::ROOT.to_uppercase()),
            ];
            assert_eq!(choose_page_target(&targets), Some("DASH".to_string()));
        }

        #[test]
        fn the_first_ordinary_tab_when_there_is_no_dashboard() {
            let targets = [
                target("page", "A", "https://example.com/"),
                target("page", "B", "about:blank"),
            ];
            assert_eq!(choose_page_target(&targets), Some("A".to_string()));
        }

        #[test]
        fn a_devtools_tab_is_skipped() {
            let targets = [
                target(
                    "page",
                    "TOOLS",
                    "devtools://devtools/bundled/inspector.html",
                ),
                target("page", "A", "about:blank"),
            ];
            assert_eq!(choose_page_target(&targets), Some("A".to_string()));
        }

        #[test]
        fn only_a_devtools_tab() {
            let targets = [target(
                "page",
                "TOOLS",
                "devtools://devtools/bundled/inspector.html",
            )];
            assert_eq!(choose_page_target(&targets), None);
        }

        #[test]
        fn a_tab_that_is_not_a_page() {
            let targets = [target("service_worker", "SW", "about:blank")];
            assert_eq!(choose_page_target(&targets), None);
        }

        #[test]
        fn a_tab_without_a_target_id() {
            let targets = [json!({ "type": "page", "url": "about:blank" })];
            assert_eq!(choose_page_target(&targets), None);
        }

        #[test]
        fn a_tab_without_a_url_counts_as_an_ordinary_tab() {
            let targets = [json!({ "type": "page", "targetId": "A" })];
            assert_eq!(choose_page_target(&targets), Some("A".to_string()));
        }

        #[test]
        fn a_dashboard_tab_wins_over_an_earlier_ordinary_tab_and_a_devtools_tab() {
            let url = dashboard("");
            let targets = [
                target(
                    "page",
                    "TOOLS",
                    "devtools://devtools/bundled/inspector.html",
                ),
                target("page", "A", "https://example.com/"),
                target("page", "DASH", &url),
            ];
            assert_eq!(choose_page_target(&targets), Some("DASH".to_string()));
        }
    }
}
