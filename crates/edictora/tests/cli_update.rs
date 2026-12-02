//! `edictora update` のテスト。
//!
//! 更新処理は偽物を差し込み、本物の配信元・Update.exe には届かない。CliApp の既定（`with_update` を
//! 呼ばない状態）は refuse_update で、テストからは構造的に本物の更新を呼べない。
//! ブラウザを開く関数には「呼ばれたら失敗する」ものを渡す（update が Chrome を開かないことを確かめる）。
//!
//! 更新の適用中に Chrome を開くコマンドが止まること（実行中ロックの排他側）は `cli_profile_lock.rs` が持つ
//! （プロファイルのロックより先に止まることまで確かめる）。ここは共有側と `update` 自身の扱いを確かめる。
// テスト名に Chrome などの英大文字を含めるため
#![allow(non_snake_case)]

mod common;

use std::cell::RefCell;
use std::path::Path;

use common::{test_paths, work_dir};
use edictora::Error;
use edictora::cancel::CancelToken;
use edictora::cli::args::{CliCommandKind, parse};
use edictora::cli::{BrowserOpener, CliApp, UpdateRunner};
use edictora::dashboard::browser::{DashboardBrowser, DashboardBrowserOptions};
use edictora::update::UpdateOutcome;
use edictora::update::lock::{LockFile, is_held_by_another};
use edictora::update::source::UpdateSource;
use edictora::update::version::Version;

fn no_browser(_: &DashboardBrowserOptions, _: &CancelToken) -> edictora::Result<DashboardBrowser> {
    panic!("update では Chrome を開いてはいけません");
}

/// CliApp を実行し、(終了コード, 標準出力, 標準エラー) を返す
fn run(
    dir_name: &str,
    args: &[&str],
    runner: Option<&UpdateRunner>,
    source_override: Option<&str>,
    cancel: &CancelToken,
) -> (i32, String, String) {
    let dir = work_dir(dir_name);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let opener: &BrowserOpener = &no_browser;
    let mut app = CliApp::new(&mut out, &mut err, test_paths(&dir), opener);
    if let Some(runner) = runner {
        app = app.with_update(runner, source_override.map(str::to_string));
    }
    let code = app.run(args, cancel);
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

/// `edictora update` を、決まった結果を返す更新処理で実行する
fn run_update_returning(
    dir_name: &str,
    result: edictora::Result<UpdateOutcome>,
) -> (i32, String, String) {
    let runner = move |_: &UpdateSource,
                       _: &Path,
                       _: &dyn Fn(&str),
                       _: &CancelToken|
          -> edictora::Result<UpdateOutcome> { result.clone() };
    run(
        dir_name,
        &["update"],
        Some(&runner as &UpdateRunner),
        None,
        &CancelToken::new(),
    )
}

fn v(s: &str) -> Version {
    Version::parse(s).unwrap()
}

mod parse_update {
    use super::*;

    #[test]
    fn updateはUpdateコマンド() {
        assert_eq!(parse(&["update"]).unwrap().kind, CliCommandKind::Update);
    }

    #[test]
    fn コマンド名は大文字小文字を区別しない() {
        assert_eq!(parse(&["UPDATE"]).unwrap().kind, CliCommandKind::Update);
    }

    #[test]
    fn 知らないオプションは使い方の誤り() {
        assert!(matches!(parse(&["update", "--yes"]), Err(Error::Usage(_))));
    }

    #[test]
    fn 設定ファイルの指定は取らない() {
        assert!(matches!(
            parse(&["update", "--config", "c.json"]),
            Err(Error::Usage(_))
        ));
    }

    #[test]
    fn 余分な引数は使い方の誤り() {
        assert!(matches!(parse(&["update", "x"]), Err(Error::Usage(_))));
    }

    #[test]
    fn helpはどこにあっても使い方() {
        assert_eq!(
            parse(&["update", "--help"]).unwrap().kind,
            CliCommandKind::Help
        );
    }
}

mod run_update_command {
    use super::*;

    #[test]
    fn ヘルプにupdateの説明がある() {
        let (code, output, _) = run(
            "cli-update-help",
            &["--help"],
            None,
            None,
            &CancelToken::new(),
        );
        assert_eq!(code, 0);
        assert!(output.contains("edictora update"));
        assert!(output.contains("edictora.kagayoi.com"));
        assert!(output.contains(r"%LOCALAPPDATA%\Edictora.Data\chrome-profile"));
    }

    #[test]
    fn 既定では本物の更新に届かず終了コード1() {
        let (code, out, err) = run(
            "cli-update-refuse",
            &["update"],
            None,
            None,
            &CancelToken::new(),
        );
        assert_eq!(code, 1);
        assert_eq!(out, "");
        assert!(err.contains("更新処理を使えません"), "{err}");
    }

    #[test]
    fn 設定を読まずに更新処理を呼び_進捗と結果を標準エラーへ出す() {
        let seen = RefCell::new(Vec::new());
        let runner = |source: &UpdateSource,
                      _: &Path,
                      progress: &dyn Fn(&str),
                      _: &CancelToken|
         -> edictora::Result<UpdateOutcome> {
            seen.borrow_mut().push(source.display_url());
            progress("更新を確認しています");
            Ok(UpdateOutcome::UpToDate {
                current: v("1.0.6"),
                latest: v("1.0.6"),
            })
        };
        // 設定ファイルが無い作業フォルダーでも成功する（update は config を読まない）
        let (code, out, err) = run(
            "cli-update-uptodate",
            &["update"],
            Some(&runner as &UpdateRunner),
            None,
            &CancelToken::new(),
        );
        assert_eq!(code, 0);
        assert_eq!(out, "");
        assert_eq!(
            err,
            "更新を確認しています\n最新です（現在 1.0.6、配信元の最新 1.0.6）。\n"
        );
        // 差し替えが無ければ本番の配信元
        assert_eq!(
            *seen.borrow(),
            vec!["https://edictora.kagayoi.com".to_string()]
        );
    }

    #[test]
    fn 更新を始めたら0() {
        let (code, _, err) = run_update_returning(
            "cli-update-started",
            Ok(UpdateOutcome::ApplyStarted {
                from: v("1.0.5"),
                to: v("1.0.6"),
                package: "Edictora-1.0.6-full.nupkg".into(),
            }),
        );
        assert_eq!(code, 0);
        assert_eq!(
            err,
            "1.0.5 → 1.0.6 の更新をダウンロードしました。このプロセスの終了後に Update.exe が差し替えます。\n"
        );
    }

    #[test]
    fn 別の更新処理が動いていれば1() {
        let (code, _, err) = run_update_returning("cli-update-busy", Ok(UpdateOutcome::Busy));
        assert_eq!(code, 1);
        assert_eq!(err, "別の更新処理が動いているため、何もしませんでした。\n");
    }

    #[test]
    fn 実行中のedictoraがあって適用を後に回したら1() {
        let (code, _, err) = run_update_returning(
            "cli-update-inuse",
            Ok(UpdateOutcome::AppInUse {
                from: v("1.0.5"),
                to: v("1.0.6"),
            }),
        );
        assert_eq!(code, 1);
        assert!(
            err.starts_with("1.0.5 → 1.0.6 の更新はダウンロード済みですが、"),
            "{err}"
        );
    }

    #[test]
    fn 更新の失敗は1() {
        let (code, _, err) = run_update_returning(
            "cli-update-fail",
            Err(Error::Update("検証に失敗しました".to_string())),
        );
        assert_eq!(code, 1);
        assert!(err.contains("エラー: 検証に失敗しました"), "{err}");
    }

    #[test]
    fn 中断は130() {
        let (code, _, err) = run_update_returning("cli-update-cancel", Err(Error::Cancelled));
        assert_eq!(code, 130);
        assert!(err.contains("中断しました"), "{err}");
    }
}

mod update_source_override {
    use super::*;

    /// 差し替えを渡して実行し、(終了コード, 標準エラー, 更新処理が呼ばれた回数と見た配信元) を返す
    fn run_with_override(dir_name: &str, value: &str) -> (i32, String, Vec<String>) {
        let seen = RefCell::new(Vec::new());
        let runner = |source: &UpdateSource,
                      _: &Path,
                      _: &dyn Fn(&str),
                      _: &CancelToken|
         -> edictora::Result<UpdateOutcome> {
            seen.borrow_mut().push(source.display_url());
            Ok(UpdateOutcome::Busy)
        };
        let (code, _, err) = run(
            dir_name,
            &["update"],
            Some(&runner as &UpdateRunner),
            Some(value),
            &CancelToken::new(),
        );
        (code, err, seen.into_inner())
    }

    #[test]
    fn 誤りなら更新処理を呼ばず終了コード2() {
        let (code, err, seen) = run_with_override("cli-update-badurl", "http://example.com");
        assert_eq!(code, 2);
        assert_eq!(
            err,
            "エラー: 環境変数 EDICTORA_UPDATE_URL の値が正しくありません: 平文の http は 127.0.0.1 だけに使えます\n"
        );
        assert_eq!(seen, Vec::<String>::new());
    }

    #[test]
    fn ループバックの平文は許し_差し替えた配信元で更新処理を呼ぶ() {
        let (_, _, seen) = run_with_override("cli-update-loopback", "http://127.0.0.1:8080/");
        assert_eq!(seen, vec!["http://127.0.0.1:8080".to_string()]);
    }

    #[test]
    fn オプションの誤りも2で更新処理は呼ばない() {
        let called = RefCell::new(0);
        let runner = |_: &UpdateSource,
                      _: &Path,
                      _: &dyn Fn(&str),
                      _: &CancelToken|
         -> edictora::Result<UpdateOutcome> {
            *called.borrow_mut() += 1;
            Ok(UpdateOutcome::Busy)
        };
        let (code, _, _) = run(
            "cli-update-usage",
            &["update", "--yes"],
            Some(&runner as &UpdateRunner),
            None,
            &CancelToken::new(),
        );
        assert_eq!(code, 2);
        assert_eq!(*called.borrow(), 0);
    }
}

// ───────── 実行中の印（更新の適用との排他）─────────

/// 有効な設定ファイルを書く（Chrome を開く手前まで進めるため）
fn write_config(dir_name: &str) -> String {
    let dir = work_dir(dir_name);
    let config = dir.join("config.json");
    std::fs::write(
        &config,
        format!(
            r#"{{ "items": [ {{ "itemId": "{}", "locales": {{ "ja": {{ "homepageUrl": "https://example.com/" }} }} }} ] }}"#,
            common::ITEM_A
        ),
    )
    .unwrap();
    config.to_str().unwrap().to_string()
}

mod running_lock {
    use super::*;

    #[test]
    fn Chromeを開くコマンドは共有ロックを持ち_同士は同時に動ける() {
        let name = "cli-running-shared";
        let lock_path = test_paths(&work_dir(name)).running_lock_path();
        // 別の CLI が実行中（共有で持っている）でも動ける
        let other = LockFile::try_acquire_shared(&lock_path).unwrap();
        let opened = RefCell::new(0);
        let seen_exclusive_blocked = RefCell::new(None);
        {
            let config = write_config(name);
            let dir = work_dir(name);
            let mut out = Vec::new();
            let mut err = Vec::new();
            let opener = |_: &DashboardBrowserOptions,
                          _: &CancelToken|
             -> edictora::Result<DashboardBrowser> {
                *opened.borrow_mut() += 1;
                // 実行中は更新側が排他で取れない
                *seen_exclusive_blocked.borrow_mut() =
                    Some(match LockFile::try_acquire(&lock_path) {
                        Err(e) => is_held_by_another(&e),
                        Ok(_) => false,
                    });
                Err(Error::Dashboard("テスト用".to_string()))
            };
            CliApp::new(&mut out, &mut err, test_paths(&dir), &opener)
                .run(&["diff", "--config", &config], &CancelToken::new());
        }
        assert_eq!(*opened.borrow(), 1);
        assert_eq!(*seen_exclusive_blocked.borrow(), Some(true));
        drop(other);
        // 終われば手放している（更新側が排他で取れる）
        assert!(LockFile::try_acquire(&lock_path).is_ok());
    }

    #[test]
    fn updateは実行中の印を持たず_更新処理へロックの場所だけを渡す() {
        let name = "cli-update-no-running-mark";
        let expected = test_paths(&work_dir(name)).running_lock_path();
        let runner = |_: &UpdateSource,
                      lock: &Path,
                      _: &dyn Fn(&str),
                      _: &CancelToken|
         -> edictora::Result<UpdateOutcome> {
            assert_eq!(lock, expected.as_path());
            // update 自身は共有ロックを持っていない（持っていたら自分の適用を妨げる）
            assert!(LockFile::try_acquire(lock).is_ok());
            Ok(UpdateOutcome::Busy)
        };
        let (code, _, _) = run(
            name,
            &["update"],
            Some(&runner as &UpdateRunner),
            None,
            &CancelToken::new(),
        );
        // 偽の更新処理の中のアサートが失敗していれば panic で、ここへ来ない
        assert_eq!(code, 1);
    }
}
