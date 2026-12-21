//! アイテムの一覧と「新しいアイテムを追加」のダイアログを CDP で操作する [`CreatePage`] 実装。
//!
//! 下書きは削除できないので、ファイルを設定した後は取り消せない。一覧を読み切れないときは設定まで進まない。
//! 要素の選択と判定は `selectors` の純粋関数で行い、表示言語の判定・クリック・要素の収集は
//! [`DashboardItemPage`] から借りる。文言は日本語の画面だけ持つ。

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::cancel::CancelToken;
use crate::dashboard::item_page::{DashboardItemPage, poll, try_poll};
use crate::dashboard::page_scripts::{self as scripts, kinds};
use crate::dashboard::selectors::{self as sel, ElementInfo};
use crate::dashboard::text::CreateText;
use crate::dashboard::{CreatePage, EditorPage, ItemList, UploadOutcome, urls};
use crate::error::{Error, Result};
use crate::tr;

/// 一覧のページ送りを追う上限。超えたら読み切れなかったものとして止める
const MAX_LIST_PAGES: usize = 100;

/// 行が 1 つも無い一覧を「本当に 0 件」とみなすまで、変わらないことを確かめる時間
const EMPTY_LIST_STABLE: Duration = Duration::from_secs(10);

/// ファイルを設定してから、新しいアイテムの編集画面へ移るのを待つ上限
const NEW_ITEM_TIMEOUT: Duration = Duration::from_secs(180);

/// 一覧と新規追加の操作
pub struct DashboardCreatePage<'a> {
    editor: DashboardItemPage<'a>,
    /// [`CreatePage::prepare_upload`] で 1 つに絞った file input の位置
    upload_input: Option<i32>,
}

impl<'a> DashboardCreatePage<'a> {
    pub fn new(editor: DashboardItemPage<'a>) -> DashboardCreatePage<'a> {
        DashboardCreatePage {
            editor,
            upload_input: None,
        }
    }

    /// 一覧の画面の文言（日本語の画面だけ）
    fn text(&self) -> Result<&'static CreateText> {
        self.editor.t()?.create.as_ref().ok_or_else(|| {
            Error::Dashboard(tr!(
                "dashboard.creating_is_only_supported_on_a_japanese_dashboard"
            ))
        })
    }

    fn url(&self, cancel: &CancelToken) -> Result<Option<String>> {
        self.editor.page.get_url(cancel)
    }

    fn ensure_on_list(&self, cancel: &CancelToken) -> Result<()> {
        if urls::is_list_page(self.url(cancel)?.as_deref()) {
            Ok(())
        } else {
            Err(Error::Dashboard(tr!("dashboard.create_left_the_item_list")))
        }
    }

    /// 表示中のページの行（未解析）
    fn raw_rows(&self, cancel: &CancelToken) -> Result<Vec<ElementInfo>> {
        self.editor.collect(kinds::ITEM_ROW, cancel)
    }

    /// 追加ボタンと上限表示が出て、行が 2 回続けて同じになるまで待つ
    fn wait_for_list(&self, cancel: &CancelToken) -> Result<()> {
        let c = self.text()?;
        let mut previous: Option<Vec<(String, String)>> = None;
        let mut unchanged_since = Instant::now();
        poll(
            || {
                let buttons = self.editor.collect(kinds::BUTTON, cancel)?;
                let (Ok(_), Some((used, _))) = (
                    sel::pick_add_item_button(c, &buttons),
                    sel::parse_item_limit(c, &buttons),
                ) else {
                    previous = None;
                    return Ok(None);
                };
                let rows = keys(&self.raw_rows(cancel)?);
                let same = previous.as_ref() == Some(&rows);
                if !same {
                    unchanged_since = Instant::now();
                }
                let empty = rows.is_empty();
                previous = Some(rows);
                // 行の描画の前を「0 件」と読むと同名の確認が抜けるので、0 件は長めに変わらないことを確かめる
                let ready = same
                    && (!empty || (used == 0 && unchanged_since.elapsed() >= EMPTY_LIST_STABLE));
                Ok(ready.then_some(()))
            },
            Duration::from_secs(60),
            &tr!("dashboard.create_the_item_list"),
            cancel,
        )
    }

    /// 次のページへ進み、行が入れ替わって落ち着くまで待つ
    fn turn_page(&self, index: i32, cancel: &CancelToken) -> Result<()> {
        let before = keys(&self.raw_rows(cancel)?);
        self.editor.click(
            kinds::BUTTON,
            index,
            &tr!("dashboard.create_the_next_page_button"),
            cancel,
        )?;
        let mut previous: Option<Vec<(String, String)>> = None;
        poll(
            || {
                let rows = keys(&self.raw_rows(cancel)?);
                let settled =
                    !rows.is_empty() && rows != before && previous.as_ref() == Some(&rows);
                previous = Some(rows);
                Ok(settled.then_some(()))
            },
            Duration::from_secs(30),
            &tr!("dashboard.create_the_next_page_of_the_list"),
            cancel,
        )
    }
}

/// 行が変わったかを見るための (href, 名前) の列
fn keys(rows: &[ElementInfo]) -> Vec<(String, String)> {
    rows.iter()
        .map(|r| (r.data_value.clone(), r.text.clone()))
        .collect()
}

impl CreatePage for DashboardCreatePage<'_> {
    fn open_list(&mut self, cancel: &CancelToken) -> Result<()> {
        self.upload_input = None;
        self.editor.page.prepare_for_input(cancel)?;
        let url = urls::with_authuser(
            &urls::list_url(&self.editor.publisher_id),
            self.editor.google_account.as_deref(),
        );
        self.editor
            .page
            .navigate(&url, cancel)
            .map_err(|e| match e {
                Error::Cdp(m) => Error::Dashboard(tr!(
                    "dashboard.create_could_not_open_the_item_list",
                    detail = m
                )),
                other => other,
            })?;
        if urls::is_login_page(self.url(cancel)?.as_deref()) {
            return Err(Error::LoginRequired);
        }
        self.editor.detect_language(cancel)?;
        self.wait_for_list(cancel)?;
        self.ensure_on_list(cancel)
    }

    fn read_list(&mut self, cancel: &CancelToken) -> Result<ItemList> {
        let c = self.text()?;
        self.editor.page.prepare_for_input(cancel)?;
        let mut rows = Vec::new();
        for _ in 0..MAX_LIST_PAGES {
            cancel.check()?;
            rows.extend(sel::list_rows(&self.raw_rows(cancel)?)?);
            let buttons = self.editor.collect(kinds::BUTTON, cancel)?;
            let next = sel::pick_next_page_button(c, &buttons)?;
            if next.disabled {
                let Some((used, limit)) = sel::parse_item_limit(c, &buttons) else {
                    return Err(Error::Dashboard(tr!(
                        "dashboard.create_could_not_read_the_item_limit"
                    )));
                };
                return Ok(ItemList { rows, used, limit });
            }
            self.turn_page(next.index, cancel)?;
        }
        Err(Error::Dashboard(tr!(
            "dashboard.create_the_item_list_has_too_many_pages"
        )))
    }

    fn prepare_upload(&mut self, cancel: &CancelToken) -> Result<()> {
        let c = self.text()?;
        self.upload_input = None;
        self.editor.page.prepare_for_input(cancel)?;
        if !self.editor.dialogs(cancel)?.is_empty() {
            return Err(Error::Dashboard(tr!(
                "dashboard.create_a_dialog_is_already_open"
            )));
        }
        let buttons = self.editor.collect(kinds::BUTTON, cancel)?;
        let add = sel::pick_add_item_button(c, &buttons)?;
        if add.disabled {
            return Err(Error::WriteBlocked(tr!(
                "dashboard.create_the_add_button_is_disabled"
            )));
        }
        self.editor.click(
            kinds::BUTTON,
            add.index,
            &tr!("dashboard.create_the_add_button"),
            cancel,
        )?;
        let inputs = poll(
            || {
                if !sel::is_add_item_dialog(c, &self.editor.dialogs(cancel)?) {
                    return Ok(None);
                }
                let inputs = self.editor.collect(kinds::DIALOG_FILE_INPUT, cancel)?;
                Ok((!inputs.is_empty()).then_some(inputs))
            },
            Duration::from_secs(15),
            &tr!("dashboard.create_the_add_item_dialog"),
            cancel,
        )?;
        let index = sel::pick_upload_input(&inputs)?.index;
        self.ensure_on_list(cancel)?;
        self.upload_input = Some(index);
        Ok(())
    }

    fn check_upload_target(&mut self, cancel: &CancelToken) -> Result<()> {
        if !sel::is_add_item_dialog(self.text()?, &self.editor.dialogs(cancel)?) {
            return Err(Error::Dashboard(tr!(
                "dashboard.create_upload_input_not_found"
            )));
        }
        self.ensure_on_list(cancel)
    }

    fn upload(&mut self, package: &Path, cancel: &CancelToken) -> Result<()> {
        let t = self.editor.t()?;
        let Some(index) = self.upload_input.take() else {
            return Err(Error::Dashboard(tr!(
                "dashboard.create_upload_input_not_found"
            )));
        };
        // パスは CDP の引数で渡す（ページ内スクリプトには埋め込まない）
        let expression = scripts::element(t, kinds::DIALOG_FILE_INPUT, index);
        self.editor
            .page
            .set_file_input_files(&expression, &[package.to_path_buf()], cancel)
    }

    fn wait_for_new_item(
        &mut self,
        known: &BTreeSet<String>,
        cancel: &CancelToken,
    ) -> Result<UploadOutcome> {
        let c = self.text()?;
        let mut outcome = UploadOutcome::TimedOut;
        try_poll(
            || {
                let url = self.url(cancel)?;
                if urls::is_login_page(url.as_deref()) {
                    return Err(Error::LoginRequired);
                }
                if let Some(id) =
                    urls::edit_page_item_id(url.as_deref()).filter(|id| !known.contains(id))
                {
                    outcome = UploadOutcome::Created(id);
                    return Ok(Some(()));
                }
                // 画面が移る途中はダイアログを読めないことがあるので、読めなければ次の回で見る
                let dialogs = self.editor.dialogs(cancel).unwrap_or_default();
                let Some(message) = sel::upload_rejection(c, &dialogs) else {
                    return Ok(None);
                };
                outcome = UploadOutcome::Rejected(message.to_string());
                Ok(Some(()))
            },
            NEW_ITEM_TIMEOUT,
            cancel,
        )?;
        Ok(outcome)
    }

    fn capture_diagnostics(&mut self, label: &str) -> Option<String> {
        self.editor.capture_diagnostics(label)
    }
}
