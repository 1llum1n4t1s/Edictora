//! 更新用 exe（`edictora-updater.exe`）の入口 `run_logon_update` の、ネットワークを使わない経路のテスト。
//!
//! 本物の exe を起動するが、保存先は環境変数で作業フォルダーの下へ向けるので、利用者の保存先・HKCU には触れない
//! （Velopack のフック `--veloapp-*` は Run キーを書くので渡さない）。コンソールが無い exe なので、
//! 結果は終了コードと作業フォルダーのログで確かめる。インストール済みの場所から動く経路
//! （更新の確認・試し直し・MCP 登録のやり直し）は、Update.exe と通信が要るので、ここでは動かさない。

use std::path::Path;

use edictora::app_paths::{LOCAL_ROOT_ENV, ROAMING_ROOT_ENV};
use edictora::update::source::SOURCE_URL_ENV;

mod common;
use common::work_dir;

/// 更新用 exe を起動し、(終了コード, ログの全文) を返す
fn run_updater(dir_name: &str, update_url: Option<&str>) -> (i32, String) {
    let dir = work_dir(dir_name);
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_edictora-updater"));
    command
        .env(LOCAL_ROOT_ENV, dir.join("local"))
        .env(ROAMING_ROOT_ENV, dir.join("roaming"))
        .env_remove(SOURCE_URL_ENV);
    if let Some(url) = update_url {
        command.env(SOURCE_URL_ENV, url);
    }
    let status = command.status().expect("edictora-updater を起動できません");
    (status.code().unwrap_or(-1), logs_in(&dir.join("local")))
}

fn logs_in(local_root: &Path) -> String {
    let mut text = String::new();
    for entry in std::fs::read_dir(local_root.join("logs"))
        .into_iter()
        .flatten()
        .flatten()
    {
        text.push_str(&std::fs::read_to_string(entry.path()).unwrap_or_default());
    }
    text
}

#[test]
fn 配信元の指定が不正なら終了コード2で理由をログに残す() {
    let (code, log) = run_updater("updater-bad-url", Some("ftp://example.com"));

    assert_eq!(code, 2, "{log}");
    assert!(
        log.contains("updater: ") && log.contains(SOURCE_URL_ENV),
        "{log}"
    );
}

#[test]
fn インストールされていない場所から動かせば何もせず終了コード0() {
    let (code, log) = run_updater("updater-not-installed", None);

    assert_eq!(code, 0, "{log}");
    assert!(
        log.contains("updater: インストールされていないため何もしません"),
        "{log}"
    );
}
