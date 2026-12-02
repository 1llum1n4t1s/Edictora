//! プロファイルのロック（同じ Chrome プロファイルを 2 つの edictora が同時に使わない）のテスト。
//!
//! ブラウザを開く関数は偽物（呼ばれた回数を数えて失敗する）で、Chrome は起動しない。
//! ロックファイルは test_paths の一時領域の既定プロファイルにだけ作る。作業フォルダーは実行ごとに新しく作る
//! （前の実行が作ったロックファイルが残っていると、「作っていない」ことを確かめられないため）。
// テスト名に Chrome などの英大文字を含めるため
#![allow(non_snake_case)]

mod common;

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use common::{Scratch, test_paths};
use edictora::Error;
use edictora::cancel::CancelToken;
use edictora::cli::CliApp;
use edictora::dashboard::browser::{DashboardBrowser, DashboardBrowserOptions};
use edictora::update::lock::{LockFile, is_held_by_another, profile_lock_path};

/// 有効な設定ファイルを書く（Chrome を開く手前まで進めるため）
fn write_config(dir: &Path) -> String {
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

/// 既定のプロファイル（設定に profileDir が無いとき）のロックの場所
fn lock_path_of(dir: &Path) -> PathBuf {
    profile_lock_path(&test_paths(dir).default_profile_directory())
}

/// diff を実行する。opener が呼ばれたら、そのときプロファイルのロックが排他で持たれているかを記録する
fn run_diff(dir: &Path, opened: &RefCell<Vec<bool>>) -> (i32, String) {
    let config = write_config(dir);
    let lock_path = lock_path_of(dir);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let opener =
        |_: &DashboardBrowserOptions, _: &CancelToken| -> edictora::Result<DashboardBrowser> {
            let held = match LockFile::try_acquire(&lock_path) {
                Err(e) => is_held_by_another(&e),
                Ok(_) => false,
            };
            opened.borrow_mut().push(held);
            Err(Error::Dashboard("テスト用: ブラウザは開かない".to_string()))
        };
    let code = CliApp::new(&mut out, &mut err, test_paths(dir), &opener)
        .run(&["diff", "--config", &config], &CancelToken::new());
    (code, String::from_utf8(err).unwrap())
}

#[test]
fn run_別のedictoraがプロファイルを使っていればChromeを開かず終了コード1() {
    let dir = Scratch::new("cli-profile-lock-busy");
    let _held = LockFile::try_acquire(&lock_path_of(&dir)).unwrap();
    let opened = RefCell::new(Vec::new());
    let (code, err) = run_diff(&dir, &opened);
    assert_eq!(code, 1);
    assert!(err.contains("別の edictora"), "{err}");
    assert!(opened.borrow().is_empty());
}

#[test]
fn run_プロファイルが空いていればChromeを開く手前まで進み_その間は排他で持つ() {
    let dir = Scratch::new("cli-profile-lock-free");
    let opened = RefCell::new(Vec::new());
    let (code, _) = run_diff(&dir, &opened);
    // 偽のブラウザ関数が失敗を返すので終了コードは 1
    assert_eq!(code, 1);
    assert_eq!(*opened.borrow(), vec![true]);
}

#[test]
fn run_終わればプロファイルのロックを手放している() {
    let dir = Scratch::new("cli-profile-lock-release");
    let opened = RefCell::new(Vec::new());
    run_diff(&dir, &opened);
    assert_eq!(opened.borrow().len(), 1);
    assert!(LockFile::try_acquire(&lock_path_of(&dir)).is_ok());
}

#[test]
fn run_更新の適用中はプロファイルのロックより先に止まる() {
    let dir = Scratch::new("cli-profile-lock-applying");
    let held = LockFile::try_acquire(&test_paths(&dir).running_lock_path()).unwrap();
    let opened = RefCell::new(Vec::new());
    let (code, err) = run_diff(&dir, &opened);
    drop(held);
    assert_eq!(code, 1);
    assert!(err.contains("更新を適用している最中"), "{err}");
    assert!(opened.borrow().is_empty());
    // プロファイルのロックファイルは作っていない
    assert!(!lock_path_of(&dir).exists());
}
