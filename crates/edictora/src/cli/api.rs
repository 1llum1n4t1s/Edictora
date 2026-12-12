//! `edictora api <action>`（Chrome Web Store API）の実行。入出力の整形と終了コードへの対応づけだけを受け持つ
//! （手順は [`crate::cws_api::actions`]、認証・通信は [`crate::cws_api`]）。
//!
//! 守ること:
//! - 設定（config.json）は読まない（`update` と同じ。設定が壊れていても、リダイレクトの警告も出さずに使える）。
//!   プロファイルのロックも取らない（Chrome を使わない）。実行中ロック（更新の適用側に動作中を知らせる）は
//!   通信の前に共有で取る。更新の適用中（排他で持たれている）なら 1 で止め、ロックファイルを開けないだけなら
//!   ログに残して続ける（`run` と同じ）。
//! - 環境変数の不足・不正は、通信の前に終了コード 2（不足した変数の名前だけを出す）。
//!   API の注入が無い（`with_cws_api` を呼んでいない）ときは「この環境では使えない」で 1、通信しない。
//! - **標準出力・標準エラー・ログへ書く文字列は、例外なく [`SecretRedactor`] を通す。**
//!   ログに書くのは action 名・HTTP ステータス・段階だけで、URL・ヘッダー・本文は書かない。

use crate::cancel::CancelToken;
use crate::cws_api::actions::{self, ApiExit};
use crate::cws_api::redact::SecretRedactor;
use crate::cws_api::{CwsClient, CwsCredentials};
use crate::error::Error;
use crate::logging::{LogLevel, log};
use crate::trs;
use crate::update::lock::{LockFile, is_held_by_another};

use super::args::CliCommand;
use super::{CliApp, error_line, exit_codes};

impl CliApp<'_> {
    /// `api <action>` を実行して終了コードを返す
    pub(super) fn run_api(&self, command: &CliCommand, cancel: &CancelToken) -> i32 {
        let Some(api) = &command.api else {
            return exit_codes::USAGE;
        };
        let name = api.action.name();
        let Some(setup) = self.cws_api else {
            self.errln(&error_line(trs!("api.not_available_in_this_environment")));
            return exit_codes::FAILURE;
        };

        // 環境変数の検査（通信しない。エラー文には変数の名前だけを出す）
        let credentials = match setup.env.credentials() {
            Ok(c) => c,
            Err(e) => {
                self.errln(&error_line(&e.message()));
                return exit_codes::USAGE;
            }
        };
        let mut redactor = redactor_for(&credentials);

        // 実行中の印（共有）。更新の適用中なら通信せずに止める
        let _running = match LockFile::try_acquire_shared(&self.paths.running_lock_path()) {
            Ok(lock) => Some(lock),
            Err(e) if is_held_by_another(&e) => {
                self.errln(trs!("cli.error_an_edictora_update_is_being_applied"));
                return exit_codes::FAILURE;
            }
            Err(e) => {
                log(
                    &format!("実行中を知らせるロックファイルを開けませんでした（続行します）: {e}"),
                    LogLevel::Warning,
                );
                None
            }
        };

        log(&format!("api {name} を実行します"), LogLevel::Info);
        let client = match CwsClient::connect(&setup.endpoints, &credentials, cancel) {
            Ok(c) => c,
            Err(e) => return self.api_error(name, &e, &redactor),
        };
        // アクセストークンも、以後の出力・ログから伏せる
        redactor.add_secret(client.token_value());

        let output = actions::execute(&client, &api.item_id, &api.action);
        if !output.stdout.is_empty() {
            self.outln(&redactor.apply(&output.stdout));
        }
        for note in &output.notes {
            self.errln(&redactor.apply(note));
        }
        for stage in &output.stages {
            log(
                &redactor.apply(&format!("api {name}: {stage}")),
                LogLevel::Info,
            );
        }
        let code = match output.exit {
            ApiExit::Success => exit_codes::SUCCESS,
            ApiExit::Failure => exit_codes::FAILURE,
            ApiExit::OutcomeUnknown => exit_codes::OUTCOME_UNKNOWN,
            ApiExit::Cancelled => exit_codes::CANCELLED,
        };
        log(
            &format!("api {name} を終了します（終了コード {code}）"),
            LogLevel::Info,
        );
        code
    }

    /// 実行前の失敗（トークンの取得など）を表示して終了コードにする
    fn api_error(&self, name: &str, error: &Error, redactor: &SecretRedactor) -> i32 {
        log(
            &format!("api {name} が失敗しました（{}）", error.kind_name()),
            LogLevel::Warning,
        );
        match error {
            Error::Cancelled => {
                self.errln(&Error::Cancelled.message());
                exit_codes::CANCELLED
            }
            other => {
                self.errln(&error_line(&redactor.apply(&other.message())));
                exit_codes::FAILURE
            }
        }
    }
}

/// 認証情報の値を伏せ字器に登録する（トークンは取得後に足す）
fn redactor_for(credentials: &CwsCredentials) -> SecretRedactor {
    let mut redactor = SecretRedactor::new();
    redactor.add_publisher(&credentials.publisher_id);
    redactor.add_secret(&credentials.client_id);
    redactor.add_secret(&credentials.client_secret);
    redactor.add_secret(&credentials.refresh_token);
    redactor
}
