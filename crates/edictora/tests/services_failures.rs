//! 掲載情報（テキスト）の push と審査送信の、依存（画面）の失敗と繰り返し。
//! 画面の代わりにメモリ上の値で動く偽ページで、`services::push` / `services::submit` の
//! 失敗の記録（診断スナップショット）と、同じ呼び出しの 2 回目を確かめる（Chrome は使わない）。
//! 成功の流れと不一致での中止は `listing_service.rs` が確かめる。

use std::cell::RefCell;

use edictora::Error;
use edictora::cancel::CancelToken;
use edictora::dashboard::write_gate::ItemPageState;
use edictora::dashboard::{EditorPage, ListingPage, SubmitConfirm, SubmitDialogInfo, SubmitResult};
use edictora::listing::{ExpectedItem, ExpectedLocale, FieldValues, ListingField};
use edictora::services::{self, LocalePushOutcome, LocalePushResult};

mod common;

use common::ITEM_A as ITEM;

/// 画面の代わりに、ロケール `en` の説明欄 1 つだけをメモリ上で持つ ListingPage
struct FakePage {
    /// 保存済み（読み込み直すと見える）説明
    saved: String,
    /// 編集中（未保存）の説明
    editing: String,
    status: String,
    /// 呼び出しの記録（読み取りは含めない）
    log: Vec<String>,
    /// capture_diagnostics が返す保存先（None なら保存できなかった扱い）
    shot: Option<String>,
    fail_write: Option<Error>,
    fail_save: Option<Error>,
    fail_submit: Option<Error>,
    /// 「言語」の指定欄の保存済みの値と、編集中の値（指定欄の無いアイテムでは読まれない）
    saved_language: String,
    editing_language: String,
}

impl FakePage {
    fn new() -> FakePage {
        FakePage {
            saved: "Old EN".to_string(),
            editing: String::new(),
            status: "公開済み".to_string(),
            log: Vec::new(),
            shot: Some("C:\\diagnostics\\snapshot.txt".to_string()),
            fail_write: None,
            fail_save: None,
            fail_submit: None,
            saved_language: "ja".to_string(),
            editing_language: String::new(),
        }
    }
}

impl EditorPage for FakePage {
    fn open_item(&mut self, item_id: &str, _: &CancelToken) -> edictora::Result<()> {
        self.log.push(format!("open {item_id}"));
        self.editing = self.saved.clone();
        self.editing_language = self.saved_language.clone();
        Ok(())
    }

    fn reload(&mut self, _: &CancelToken) -> edictora::Result<()> {
        self.log.push("reload".to_string());
        self.editing = self.saved.clone();
        self.editing_language = self.saved_language.clone();
        Ok(())
    }

    fn get_state(&mut self, _: &CancelToken) -> edictora::Result<ItemPageState> {
        Ok(ItemPageState {
            status_text: Some(self.status.clone()),
            description_found: true,
            description_editable: true,
            save_button_found: true,
            save_button_enabled: true,
        })
    }

    fn get_locales(&mut self, _: &CancelToken) -> edictora::Result<Vec<String>> {
        Ok(vec!["en".to_string()])
    }

    fn switch_locale(&mut self, code: &str, _: &CancelToken) -> edictora::Result<()> {
        self.log.push(format!("switch {code}"));
        Ok(())
    }

    fn save_draft(&mut self, _: &CancelToken) -> edictora::Result<()> {
        self.log.push("save".to_string());
        if let Some(e) = &self.fail_save {
            return Err(e.clone());
        }
        self.saved = self.editing.clone();
        self.saved_language = self.editing_language.clone();
        Ok(())
    }

    fn capture_diagnostics(&mut self, label: &str) -> Option<String> {
        self.log.push(format!("capture {label}"));
        self.shot.clone()
    }
}

impl ListingPage for FakePage {
    fn read_fields(
        &mut self,
        fields: &[ListingField],
        _: &CancelToken,
    ) -> edictora::Result<FieldValues> {
        Ok(fields.iter().map(|f| (*f, self.editing.clone())).collect())
    }

    fn write_field(
        &mut self,
        field: ListingField,
        value: &str,
        _: &CancelToken,
    ) -> edictora::Result<()> {
        self.log.push(format!("write en {}", field.name()));
        if let Some(e) = &self.fail_write {
            return Err(e.clone());
        }
        self.editing = value.to_string();
        Ok(())
    }

    fn read_category(&mut self, _: &CancelToken) -> edictora::Result<String> {
        unreachable!("カテゴリを正本に書いていないので読まない")
    }

    fn write_category(&mut self, _: &str, _: &CancelToken) -> edictora::Result<()> {
        unreachable!("カテゴリを正本に書いていないので書かない")
    }

    fn read_language(&mut self, _: &CancelToken) -> edictora::Result<String> {
        Ok(self.editing_language.clone())
    }

    fn write_language(&mut self, value: &str, _: &CancelToken) -> edictora::Result<()> {
        self.log.push(format!("write-language {value}"));
        self.editing_language = value.to_string();
        Ok(())
    }

    fn submit_for_review(
        &mut self,
        confirm: &mut SubmitConfirm<'_>,
        _: &CancelToken,
    ) -> edictora::Result<SubmitResult> {
        self.log.push("submit-dialog".to_string());
        if let Some(e) = &self.fail_submit {
            return Err(e.clone());
        }
        let dialog = SubmitDialogInfo {
            text: "「テスト」を審査のために送信しますか？".to_string(),
            auto_publish: None,
        };
        let submitted = confirm(&dialog)?;
        if submitted {
            self.status = "審査待ち".to_string();
        }
        Ok(SubmitResult {
            submitted,
            dialog,
            message: None,
            status_text: Some(self.status.clone()),
        })
    }
}

/// ロケール `en` の説明を「New EN」にしたい正本（画面は「Old EN」）
fn expected() -> ExpectedItem {
    let values: FieldValues = [(ListingField::Description, "New EN".to_string())]
        .into_iter()
        .collect();
    ExpectedItem {
        item_id: ITEM.to_string(),
        display_name: "テスト".to_string(),
        category: None,
        language: None,
        visibility: None,
        locales: vec![ExpectedLocale::new("en", values)],
        images: None,
        privacy: None,
    }
}

/// 進捗の文を集める
fn progress_log() -> RefCell<Vec<String>> {
    RefCell::new(Vec::new())
}

const SNAPSHOT_SAVED: &str =
    "失敗時のページのスナップショット（テキスト）を保存しました: C:\\diagnostics\\snapshot.txt";

mod push {
    use super::*;

    /// 失敗する push を 1 回流し、結果を返す
    fn push_with(
        page: &mut FakePage,
        progress: &RefCell<Vec<String>>,
    ) -> edictora::Result<services::PushResult> {
        services::push(
            page,
            &expected(),
            &|m: &str| progress.borrow_mut().push(m.to_string()),
            &CancelToken::new(),
        )
    }

    #[test]
    fn writing_a_field_fails() {
        let mut page = FakePage::new();
        page.fail_write = Some(Error::Dashboard("書き込めません".to_string()));
        let progress = progress_log();

        let result = push_with(&mut page, &progress);

        assert_eq!(result, Err(Error::Dashboard("書き込めません".to_string())));
        assert_eq!(
            page.log,
            vec![
                format!("open {ITEM}"),
                "switch en".to_string(),
                "write en Description".to_string(),
                format!("capture push-{ITEM}"),
            ]
        );
        assert_eq!(page.saved, "Old EN");
        assert_eq!(
            progress.borrow().last().map(String::as_str),
            Some(SNAPSHOT_SAVED)
        );
    }

    #[test]
    fn saving_the_draft_fails() {
        let mut page = FakePage::new();
        page.fail_save = Some(Error::Dashboard("保存できません".to_string()));
        let progress = progress_log();

        let result = push_with(&mut page, &progress);

        assert_eq!(result, Err(Error::Dashboard("保存できません".to_string())));
        assert_eq!(
            page.log,
            vec![
                format!("open {ITEM}"),
                "switch en".to_string(),
                "write en Description".to_string(),
                "save".to_string(),
                format!("capture push-{ITEM}"),
            ]
        );
        assert_eq!(page.saved, "Old EN");
        assert_eq!(
            progress.borrow().last().map(String::as_str),
            Some(SNAPSHOT_SAVED)
        );
    }

    #[test]
    fn the_snapshot_cannot_be_saved() {
        let mut page = FakePage::new();
        page.fail_write = Some(Error::Dashboard("書き込めません".to_string()));
        page.shot = None;
        let progress = progress_log();

        let result = push_with(&mut page, &progress);

        assert_eq!(result, Err(Error::Dashboard("書き込めません".to_string())));
        assert_eq!(
            page.log.last().map(String::as_str),
            Some(format!("capture push-{ITEM}").as_str())
        );
        assert!(
            !progress.borrow().iter().any(|m| m == SNAPSHOT_SAVED),
            "保存できなかったときは保存先を進捗に出さない: {:?}",
            progress.borrow()
        );
    }

    #[test]
    fn the_login_expires_while_writing() {
        let mut page = FakePage::new();
        page.fail_write = Some(Error::LoginRequired);
        let progress = progress_log();

        let result = push_with(&mut page, &progress);

        assert_eq!(result, Err(Error::LoginRequired));
        assert_eq!(
            page.log,
            vec![
                format!("open {ITEM}"),
                "switch en".to_string(),
                "write en Description".to_string(),
            ]
        );
    }

    #[test]
    fn a_failure_that_is_not_from_the_dashboard() {
        let mut page = FakePage::new();
        page.fail_write = Some(Error::Cdp("接続が切れました".to_string()));
        let progress = progress_log();

        let result = push_with(&mut page, &progress);

        assert_eq!(result, Err(Error::Cdp("接続が切れました".to_string())));
        assert_eq!(
            page.log,
            vec![
                format!("open {ITEM}"),
                "switch en".to_string(),
                "write en Description".to_string(),
            ]
        );
    }

    #[test]
    fn the_same_push_twice() {
        let mut page = FakePage::new();
        let progress = progress_log();
        push_with(&mut page, &progress).unwrap();
        page.log.clear();

        let second = push_with(&mut page, &progress).unwrap();

        assert_eq!(
            second.locales,
            vec![LocalePushResult {
                locale: "en".to_string(),
                outcome: LocalePushOutcome::Unchanged,
                updated_fields: Vec::new(),
            }]
        );
        assert_eq!(
            page.log,
            vec![format!("open {ITEM}"), "switch en".to_string()]
        );
        assert_eq!(page.saved, "New EN");
    }
}

/// `language`（_locales の無いアイテムの「言語」欄）を正本に持つ push
mod push_language {
    use super::*;

    fn push(page: &mut FakePage) -> edictora::Result<services::PushResult> {
        let expected = ExpectedItem {
            language: Some("en".to_string()),
            ..expected()
        };
        services::push(page, &expected, &|_: &str| {}, &CancelToken::new())
    }

    #[test]
    fn 言語の下書き保存に失敗したら掲載文を書かない() {
        let mut page = FakePage::new();
        page.fail_save = Some(Error::Dashboard("保存できません".to_string()));

        let result = push(&mut page);

        assert_eq!(result, Err(Error::Dashboard("保存できません".to_string())));
        assert_eq!(
            page.log,
            vec![
                format!("open {ITEM}"),
                "write-language en".to_string(),
                "save".to_string(),
                format!("capture push-{ITEM}"),
            ]
        );
    }

    #[test]
    fn 二度目は同じ値なので選び直さず保存もしない() {
        let mut page = FakePage::new();
        assert!(push(&mut page).unwrap().language_updated);
        page.log.clear();

        let second = push(&mut page).unwrap();

        assert!(!second.language_updated);
        assert_eq!(
            page.log,
            vec![format!("open {ITEM}"), "switch en".to_string()]
        );
    }
}

mod submit {
    use super::*;

    fn submit_with(page: &mut FakePage) -> edictora::Result<SubmitResult> {
        services::submit(
            page,
            ITEM,
            &mut |_| Ok(true),
            &|_: &str| {},
            &CancelToken::new(),
        )
    }

    #[test]
    fn the_dialog_fails() {
        let mut page = FakePage::new();
        page.fail_submit = Some(Error::Dashboard("ダイアログが開きません".to_string()));

        let result = submit_with(&mut page);

        assert_eq!(
            result,
            Err(Error::Dashboard("ダイアログが開きません".to_string()))
        );
        assert_eq!(
            page.log,
            vec![
                format!("open {ITEM}"),
                "submit-dialog".to_string(),
                format!("capture submit-{ITEM}"),
            ]
        );
    }

    #[test]
    fn the_login_expires_while_submitting() {
        let mut page = FakePage::new();
        page.fail_submit = Some(Error::LoginRequired);

        let result = submit_with(&mut page);

        assert_eq!(result, Err(Error::LoginRequired));
        assert_eq!(
            page.log,
            vec![format!("open {ITEM}"), "submit-dialog".to_string()]
        );
    }

    #[test]
    fn a_failure_that_is_not_from_the_dashboard() {
        let mut page = FakePage::new();
        page.fail_submit = Some(Error::Cdp("接続が切れました".to_string()));

        let result = submit_with(&mut page);

        assert_eq!(result, Err(Error::Cdp("接続が切れました".to_string())));
        assert_eq!(
            page.log,
            vec![format!("open {ITEM}"), "submit-dialog".to_string()]
        );
    }

    #[test]
    fn the_same_submit_twice() {
        let mut page = FakePage::new();
        let first = submit_with(&mut page).unwrap();
        assert!(first.submitted);
        page.log.clear();

        let second = submit_with(&mut page);

        assert_eq!(
            second,
            Err(Error::WriteBlocked(
                "ステータスが「審査待ち」のため書き込みません（審査の取り消しはしません）"
                    .to_string()
            ))
        );
        assert_eq!(
            page.log,
            vec![format!("open {ITEM}"), format!("capture submit-{ITEM}")]
        );
    }
}
