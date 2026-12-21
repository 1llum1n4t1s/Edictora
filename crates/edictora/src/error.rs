//! Edictora 全体で使うエラー型。
//!
//! C# 版の例外階層を 1 つの enum に写したもの。
//! - `Usage` / `Config` … 引数・設定の誤り（終了コード 2。Chrome を開く前に検出する）
//! - `Dashboard` / `WriteBlocked` / `LoginRequired` … ダッシュボード操作の失敗（C# の `DashboardException` 系）。
//!   `WriteBlocked` は AMO（`edictora amo`）の書き込みの中止にも使う（終了コード 4）
//! - `Cdp` / `Timeout` / `JavaScript` / `Io` … 下位層の失敗（C# では `DashboardException` ではない例外）
//! - `Update` … 自動更新（`edictora update`・`edictora-updater.exe`）の失敗（未インストール・配信元に届かない・
//!   フィードの形の誤り・ダウンロードの検証失敗・Update.exe を起動できない）。終了コード 1
//! - `Api` / `OutcomeUnknown` … API（Chrome Web Store API の `edictora api` と、AMO API の `edictora amo`）の
//!   失敗。前者は失敗が確定（終了コード 1）、後者は書き込みを送った後に結果が分からない（終了コード 6）
//! - `Cancelled` … Ctrl+C による中断（終了コード 130）
//!
//! 手順側（`services.rs`）は「DashboardException 系か」で扱いを変えるため、
//! [`Error::is_dashboard`] で C# の `catch (DashboardException)` と同じ範囲を判定する。

use std::fmt;

use crate::trs;

/// Edictora のエラー
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// コマンドライン引数の誤り（C# の `CliUsageException`）
    Usage(String),
    /// 設定ファイルの誤り（C# の `ConfigException`）
    Config(String),
    /// ダッシュボード操作の失敗（要素が見つからない・タイムアウト・照合不一致など）
    Dashboard(String),
    /// 書き込みを中止した（ダッシュボードの審査待ち・ロック中・状態を判定できない、AMO の許可しない種類・状態・
    /// 欄など）。安全側に倒した結果
    WriteBlocked(String),
    /// ログインしていない（Google のログイン画面へ移った）
    LoginRequired,
    /// CDP コマンドがエラー応答を返した・接続が閉じた（C# の `CdpException`）
    Cdp(String),
    /// 応答・イベント待ちのタイムアウト（C# の `TimeoutException`）
    Timeout(String),
    /// ページ内スクリプトの実行失敗（C# の `JavaScriptException`）
    JavaScript(String),
    /// ファイル・プロセスなどの入出力の失敗
    Io(String),
    /// 自動更新の失敗（未インストール・通信・フィード・検証・Update.exe の起動）
    Update(String),
    /// API（Chrome Web Store API の `edictora api`、AMO API の `edictora amo`）の失敗が確定した
    /// （HTTP エラー・トークンの取得や JWT の作成の失敗・読み取りの通信失敗など）。終了コード 1
    Api(String),
    /// API への書き込みを送った後、結果が分からない・一部だけ反映されたかもしれない
    /// （応答が無いまま通信が切れた・時間切れ・中断、CWS の upload が処理中・upload 後の publish の失敗、
    /// AMO の 5xx・2 回目以降の書き込みの失敗など）。
    /// 再実行すると二重に反映されうるので、利用者に状態の確認を促す。終了コード 6
    OutcomeUnknown(String),
    /// 利用者による中断（Ctrl+C）
    Cancelled,
}

impl Error {
    /// C# の `DashboardException`（とその派生）に当たるか
    pub fn is_dashboard(&self) -> bool {
        matches!(
            self,
            Error::Dashboard(_) | Error::WriteBlocked(_) | Error::LoginRequired
        )
    }

    /// メッセージ本文（種類の接頭辞を付けない）。
    /// 文字列を持つ種類は作った時点の言語のまま返し、定型文（ログイン切れ・中断）だけここで表示言語を選ぶ
    pub fn message(&self) -> String {
        match self {
            Error::Usage(m)
            | Error::Config(m)
            | Error::Dashboard(m)
            | Error::WriteBlocked(m)
            | Error::Cdp(m)
            | Error::Timeout(m)
            | Error::JavaScript(m)
            | Error::Io(m)
            | Error::Update(m)
            | Error::Api(m)
            | Error::OutcomeUnknown(m) => m.clone(),
            Error::LoginRequired => trs!("error.login_required").to_string(),
            Error::Cancelled => trs!("error.cancelled").to_string(),
        }
    }

    /// 種類の名前（ログ用）
    pub fn kind_name(&self) -> &'static str {
        match self {
            Error::Usage(_) => "Usage",
            Error::Config(_) => "Config",
            Error::Dashboard(_) => "Dashboard",
            Error::WriteBlocked(_) => "WriteBlocked",
            Error::LoginRequired => "LoginRequired",
            Error::Cdp(_) => "Cdp",
            Error::Timeout(_) => "Timeout",
            Error::JavaScript(_) => "JavaScript",
            Error::Io(_) => "Io",
            Error::Update(_) => "Update",
            Error::Api(_) => "Api",
            Error::OutcomeUnknown(_) => "OutcomeUnknown",
            Error::Cancelled => "Cancelled",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e.to_string())
    }
}

/// Edictora の Result
pub type Result<T> = std::result::Result<T, Error>;
