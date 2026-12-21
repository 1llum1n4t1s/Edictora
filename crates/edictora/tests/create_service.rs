//! 新規作成の手順（`services::create_item`）を、メモリ上の偽の一覧画面で確かめる（Chrome は使わない）。
//! 下書きは削除できないので、重ねて作らないことと、結果を確かめられないときの扱いを見る。

use std::collections::BTreeSet;
use std::path::Path;

use edictora::Error;
use edictora::cancel::CancelToken;
use edictora::dashboard::selectors::ListRow;
use edictora::dashboard::{CreatePage, ItemList, UploadOutcome};
use edictora::services::{self, NewPackage};

/// 一覧が読めるのは `list` に残っている回数まで
struct FakeCreatePage {
    lists: Vec<edictora::Result<ItemList>>,
    log: Vec<&'static str>,
}

impl CreatePage for FakeCreatePage {
    fn open_list(&mut self, _: &CancelToken) -> edictora::Result<()> {
        self.log.push("open");
        Ok(())
    }

    fn read_list(&mut self, _: &CancelToken) -> edictora::Result<ItemList> {
        self.log.push("read");
        self.lists.remove(0)
    }

    fn prepare_upload(&mut self, _: &CancelToken) -> edictora::Result<()> {
        self.log.push("prepare");
        Ok(())
    }

    fn check_upload_target(&mut self, _: &CancelToken) -> edictora::Result<()> {
        Ok(())
    }

    fn upload(&mut self, _: &Path, _: &CancelToken) -> edictora::Result<()> {
        self.log.push("upload");
        Ok(())
    }

    fn wait_for_new_item(
        &mut self,
        _: &BTreeSet<String>,
        _: &CancelToken,
    ) -> edictora::Result<UploadOutcome> {
        self.log.push("wait");
        Ok(UploadOutcome::TimedOut)
    }

    fn capture_diagnostics(&mut self, _: &str) -> Option<String> {
        None
    }
}

fn list(names: &[&str]) -> ItemList {
    ItemList {
        rows: names
            .iter()
            .enumerate()
            .map(|(i, name)| ListRow {
                item_id: char::from(b'a' + i as u8).to_string().repeat(32),
                name: name.to_string(),
            })
            .collect(),
        used: names.len() as u32,
        limit: 20,
    }
}

fn run(page: &mut FakeCreatePage) -> edictora::Result<services::CreatedItem> {
    let package = NewPackage {
        path: "C:\\repo\\dist\\extension.zip".into(),
        name: "テスト拡張".to_string(),
        candidate_names: vec!["テスト拡張".to_string()],
    };
    services::create_item(page, &package, &|_: &str| {}, &CancelToken::new())
}

#[test]
fn ファイル設定後に移らず一覧も読めなければ結果不明にする() {
    let mut page = FakeCreatePage {
        lists: vec![
            Ok(list(&["別の拡張"])),
            Err(Error::Dashboard("一覧を読めません".to_string())),
        ],
        log: Vec::new(),
    };

    let result = run(&mut page);

    assert!(
        matches!(result, Err(Error::OutcomeUnknown(_))),
        "{result:?}"
    );
    assert_eq!(
        page.log,
        ["open", "read", "prepare", "upload", "wait", "open", "read"]
    );
}

#[test]
fn 同じ名前の行があればアップロードしない() {
    // 前の実行で作られた下書きが一覧にある（create を流し直した状況）
    let mut page = FakeCreatePage {
        lists: vec![Ok(list(&["テスト拡張"]))],
        log: Vec::new(),
    };

    let result = run(&mut page);

    assert!(matches!(result, Err(Error::WriteBlocked(_))), "{result:?}");
    assert_eq!(page.log, ["open", "read"]);
}
