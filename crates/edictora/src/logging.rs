//! ログ出力（C# の `LoggerService` 相当の簡単な実装）。
//!
//! - `%LOCALAPPDATA%\Edictora.Data\logs\Edictora_yyyy-MM-dd.log` へ 1 行ずつ追記する（UTF-8）
//! - 形式: `yyyy-MM-dd HH:mm:ss.ffff [LEVEL] message`
//! - 保持は 7 日。初期化時に、日付がそれより古い自アプリのログファイルだけを消す
//! - [`init`] を呼ぶまでは何も書かない（テストはログを書かない）
//! - ダッシュボードの URL に含まれる publisherId は、書く直前に [`redact`] で必ず伏せる
//!
//! C# 版（SuperLightLogger）にあった 10 MB ごとの分割は持たない（1 回の実行で書く量が小さいため）。

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use regex::Regex;

use crate::util::LocalTime;

/// ログレベル
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Debug,
    Info,
    Warning,
    Error,
}

impl LogLevel {
    fn label(self) -> &'static str {
        match self {
            LogLevel::Debug => "DEBUG",
            LogLevel::Info => "INFO",
            LogLevel::Warning => "WARN",
            LogLevel::Error => "ERROR",
        }
    }
}

/// ログファイル名の接頭辞
const FILE_PREFIX: &str = "Edictora";

/// ログ保持日数
const RETENTION_DAYS: i64 = 7;

/// 最小ログレベル（デバッグビルドは Debug、リリースは Info）
const MIN_LEVEL: LogLevel = if cfg!(debug_assertions) {
    LogLevel::Debug
} else {
    LogLevel::Info
};

/// 出力先（未初期化なら None）
static LOG_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// ロガーを初期化する（フォルダーを作れなければファイルログは無効のまま）
pub fn init(directory: &Path) {
    if std::fs::create_dir_all(directory).is_err() {
        return;
    }
    if let Ok(mut guard) = LOG_DIR.lock() {
        *guard = Some(directory.to_path_buf());
    }
    cleanup_old_log_files(directory);
    log("Logger initialized", LogLevel::Debug);
}

/// ログの出力を止める
pub fn shutdown() {
    if let Ok(mut guard) = LOG_DIR.lock() {
        *guard = None;
    }
}

/// ログを出力する（publisherId は自動で伏せる）
pub fn log(message: &str, level: LogLevel) {
    if level < MIN_LEVEL {
        return;
    }
    write_line(message, level);
}

/// 詳細付きのエラーログ（常に Error レベル）
pub fn log_error_detail(message: &str, detail: &str) {
    write_line(&format!("{message}\n{detail}"), LogLevel::Error);
}

fn write_line(message: &str, level: LogLevel) {
    let Ok(guard) = LOG_DIR.lock() else { return };
    let Some(dir) = guard.as_ref() else { return };
    let now = LocalTime::now();
    let path = dir.join(format!("{FILE_PREFIX}_{}.log", now.date_string()));
    // 書式は `yyyy-MM-dd HH:mm:ss.ffff [LEVEL] message`（時刻部分は LocalTime::log_timestamp）
    let line = format!(
        "{} [{}] {}\n",
        now.log_timestamp(),
        level.label(),
        redact(message)
    );
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(line.as_bytes());
    }
}

/// 文字列中のダッシュボード URL から publisherId を伏せる。
/// 「devconsole/」の直後のパス要素を `<publisher>` に置き換える。
///
/// C# 版の正規表現にあった否定先読み `(?!<publisher>)` は、Rust の regex では使えない。
/// ただし置き換える文字の集合が `<` を含まないため、`<publisher>` は元から一致しない（先読みなしで同じ結果）。
pub fn redact(text: &str) -> String {
    // 固定の正規表現は初回参照時に 1 度だけコンパイルする
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)(?P<prefix>devconsole/)[^/\s?#"'<>]+"#).expect("固定の正規表現")
    });
    // Chrome Web Store API の URL（`.../v2/publishers/<publisherId>/items/...`）にも publisherId が入る
    static API: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)(?P<prefix>publishers/)[^/\s?#"'<>]+"#).expect("固定の正規表現")
    });
    let dashboard = RE.replace_all(text, "${prefix}<publisher>");
    API.replace_all(&dashboard, "${prefix}<publisher>")
        .into_owned()
}

/// 診断用スナップショットの保存前の伏せ字。
///
/// - URL 以外（リンク先・属性値・本文）にも publisherId が現れうるため、分かっている publisherId の文字列そのものを
///   先に `<publisher>` へ置き換え、続けて [`redact`] を通す（空文字は置き換えない。全文字の間に挿入されてしまうため）
/// - テキストのスナップショットには、PNG では写らなかったアカウント ボタンの名前
///   （「Google アカウント: <氏名> (<メール>)」）が入るため、[`redact_account`] で氏名とメールアドレスも伏せる
pub fn redact_diagnostics(text: &str, publisher_id: &str) -> String {
    let text = if publisher_id.is_empty() {
        text.to_owned()
    } else {
        text.replace(publisher_id, "<publisher>")
    };
    redact_account(&redact(&text))
}

/// アカウントの氏名とメールアドレスを伏せる（診断用スナップショット向け。MCP の panic の内容をログへ書くときにも使う）。
///
/// - 氏名: Google のアカウント ボタンの名前「Google アカウント: <氏名> (」「Google Account: <氏名> (」の氏名を `<name>` にする
///   （ボタンの名前の言語は画面の言語に従うため、ja と en の表記を持つ）
/// - メールアドレス: `local@domain.tld` の形を `<email>` にする。説明文中のサポート用アドレスなども伏せるが、
///   診断の目的（画面の構造と状態を読む）には影響しない
pub fn redact_account(text: &str) -> String {
    // 固定の正規表現は初回参照時に 1 度だけコンパイルする
    static NAME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?P<prefix>Google (?:アカウント|Account)\s*[:：]\s*)[^()\n]+?(?P<suffix>\s*[(（])")
            .expect("固定の正規表現")
    });
    static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[A-Za-z0-9._%+\-]+@[A-Za-z0-9\-]+(?:\.[A-Za-z0-9\-]+)+")
            .expect("固定の正規表現")
    });
    let named = NAME.replace_all(text, "${prefix}<name>${suffix}");
    EMAIL.replace_all(&named, "<email>").into_owned()
}

/// 保持期間を超えた古いログファイルを片付ける（自アプリのログファイルだけが対象）
fn cleanup_old_log_files(directory: &Path) {
    let cutoff = LocalTime::now().days() - RETENTION_DAYS;
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_expired_log_file(&name, cutoff) {
            // 使用中なら次回に回す
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// 自アプリのログファイル名（`Edictora_yyyy-MM-dd.log`）で、日付が `cutoff`（1970-01-01 からの日数）より古いか。
/// 自アプリのログでない名前・日付が読めない名前は、古くても対象にしない
fn is_expired_log_file(name: &str, cutoff: i64) -> bool {
    let Some(stem) = name.strip_suffix(".log") else {
        return false;
    };
    if !stem.starts_with(&format!("{FILE_PREFIX}_")) {
        return false;
    }
    let parts: Vec<&str> = stem.split('_').collect();
    if parts.len() < 2 {
        return false;
    }
    parse_date(parts[1]).is_some_and(|days| days < cutoff)
}

/// "yyyy-MM-dd" を日数にする
fn parse_date(s: &str) -> Option<i64> {
    let mut it = s.split('-');
    let (y, m, d) = (it.next()?, it.next()?, it.next()?);
    if it.next().is_some() || y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return None;
    }
    let (y, m, d): (i32, u32, u32) = (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(crate::util::days_from_civil(y, m, d))
}

#[cfg(test)]
mod tests {
    use super::*;

    mod is_expired_log_file {
        use super::*;

        /// 基準の日（この日のログは残し、前の日のログから古い扱い）
        fn cutoff() -> i64 {
            crate::util::days_from_civil(2026, 12, 10)
        }

        fn expired(name: &str) -> bool {
            is_expired_log_file(name, cutoff())
        }

        #[test]
        fn a_log_the_day_before_the_cutoff() {
            assert!(expired("Edictora_2026-12-09.log"));
        }

        #[test]
        fn a_log_on_the_cutoff_day() {
            assert!(!expired("Edictora_2026-12-10.log"));
        }

        #[test]
        fn a_log_after_the_cutoff() {
            assert!(!expired("Edictora_2026-12-11.log"));
        }

        #[test]
        fn a_log_with_a_suffix_after_the_date() {
            assert!(expired("Edictora_2000-01-01_extra.log"));
        }

        #[test]
        fn a_file_that_is_not_a_log() {
            assert!(!expired("Edictora_2000-01-01.txt"));
        }

        #[test]
        fn a_log_of_another_app() {
            assert!(!expired("Other_2000-01-01.log"));
        }

        #[test]
        fn a_prefix_without_an_underscore() {
            assert!(!expired("Edictora2000-01-01.log"));
        }

        #[test]
        fn a_name_that_is_only_the_prefix() {
            assert!(!expired("Edictora.log"));
        }

        #[test]
        fn a_date_that_is_not_a_date() {
            assert!(!expired("Edictora_yesterday.log"));
        }

        #[test]
        fn a_month_of_one_digit() {
            assert!(!expired("Edictora_2000-1-01.log"));
        }

        #[test]
        fn a_date_with_a_fourth_part() {
            assert!(!expired("Edictora_2000-01-01-02.log"));
        }

        #[test]
        fn a_month_after_december() {
            assert!(!expired("Edictora_2000-13-01.log"));
        }

        #[test]
        fn a_day_after_the_thirty_first() {
            assert!(!expired("Edictora_2000-01-32.log"));
        }

        #[test]
        fn a_day_of_zero() {
            assert!(!expired("Edictora_2000-01-00.log"));
        }

        #[test]
        fn an_empty_name() {
            assert!(!expired(""));
        }
    }

    mod cleanup_old_log_files {
        use super::*;

        /// 一時フォルダーの下に作る作業フォルダー。値を手放すと中身ごと消す
        struct Dir(PathBuf);

        impl Dir {
            fn new(name: &str) -> Dir {
                let dir = std::env::temp_dir()
                    .join("edictora-logging-unit")
                    .join(format!("{}-{name}", std::process::id()));
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(&dir).expect("作業フォルダーを作れません");
                Dir(dir)
            }

            fn touch(&self, name: &str) {
                std::fs::write(self.0.join(name), "log").expect("ファイルを作れません");
            }

            fn names(&self) -> Vec<String> {
                let mut names: Vec<String> = std::fs::read_dir(&self.0)
                    .expect("読めません")
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect();
                names.sort();
                names
            }
        }

        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
                if let Some(parent) = self.0.parent() {
                    let _ = std::fs::remove_dir(parent);
                }
            }
        }

        #[test]
        fn only_old_logs_of_this_app_are_removed() {
            let dir = Dir::new("only-old-logs");
            dir.touch("Edictora_2000-01-01.log");
            dir.touch("Edictora_2999-01-01.log");
            dir.touch("Other_2000-01-01.log");
            dir.touch("notes.txt");

            cleanup_old_log_files(&dir.0);

            assert_eq!(
                dir.names(),
                vec![
                    "Edictora_2999-01-01.log".to_string(),
                    "Other_2000-01-01.log".to_string(),
                    "notes.txt".to_string(),
                ]
            );
        }

        #[test]
        fn running_it_twice() {
            let dir = Dir::new("twice");
            dir.touch("Edictora_2000-01-01.log");
            dir.touch("Edictora_2999-01-01.log");
            cleanup_old_log_files(&dir.0);

            cleanup_old_log_files(&dir.0);

            assert_eq!(dir.names(), vec!["Edictora_2999-01-01.log".to_string()]);
        }

        #[test]
        fn a_folder_that_does_not_exist() {
            let dir = Dir::new("missing");
            let missing = dir.0.join("none");

            cleanup_old_log_files(&missing);

            assert!(!missing.exists());
        }
    }
}
