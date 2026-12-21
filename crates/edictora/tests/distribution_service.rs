//! 「配布」タブの公開設定の手順（`services::push_distribution`）を、メモリ上の偽ページで確かめる（Chrome は使わない）。

use edictora::Error;
use edictora::cancel::CancelToken;
use edictora::dashboard::write_gate::ItemPageState;
use edictora::dashboard::{DistributionPage, EditorPage};
use edictora::listing::ExpectedItem;
use edictora::listing::visibility::Visibility;
use edictora::services;

const ITEM: &str = "abcdefghijklmnopabcdefghijklmnop";

struct FakeDistributionPage {
    saved: Visibility,
    editing: Visibility,
    fail_save: bool,
    log: Vec<&'static str>,
}

impl EditorPage for FakeDistributionPage {
    fn open_item(&mut self, _: &str, _: &CancelToken) -> edictora::Result<()> {
        unreachable!("配布タブは open_distribution で開く")
    }

    fn reload(&mut self, _: &CancelToken) -> edictora::Result<()> {
        self.log.push("reload");
        self.editing = self.saved;
        Ok(())
    }

    fn get_state(&mut self, _: &CancelToken) -> edictora::Result<ItemPageState> {
        Ok(ItemPageState {
            status_text: Some("公開済み".to_string()),
            description_found: true,
            description_editable: true,
            save_button_found: true,
            save_button_enabled: true,
        })
    }

    fn get_locales(&mut self, _: &CancelToken) -> edictora::Result<Vec<String>> {
        unreachable!("配布タブに言語は無い")
    }

    fn switch_locale(&mut self, _: &str, _: &CancelToken) -> edictora::Result<()> {
        unreachable!("配布タブに言語は無い")
    }

    fn save_draft(&mut self, _: &CancelToken) -> edictora::Result<()> {
        self.log.push("save");
        if self.fail_save {
            return Err(Error::Dashboard("保存できません".to_string()));
        }
        self.saved = self.editing;
        Ok(())
    }

    fn capture_diagnostics(&mut self, _: &str) -> Option<String> {
        None
    }
}

impl DistributionPage for FakeDistributionPage {
    fn open_distribution(&mut self, _: &str, _: &CancelToken) -> edictora::Result<()> {
        self.log.push("open");
        self.editing = self.saved;
        Ok(())
    }

    fn read_visibility(&mut self, _: &CancelToken) -> edictora::Result<Visibility> {
        self.log.push("read");
        Ok(self.editing)
    }

    fn write_visibility(&mut self, value: Visibility, _: &CancelToken) -> edictora::Result<()> {
        self.log.push("write");
        self.editing = value;
        Ok(())
    }
}

fn page(saved: Visibility, fail_save: bool) -> FakeDistributionPage {
    FakeDistributionPage {
        saved,
        editing: saved,
        fail_save,
        log: Vec::new(),
    }
}

fn push(page: &mut FakeDistributionPage) -> edictora::Result<services::DistributionPushResult> {
    let expected = ExpectedItem {
        item_id: ITEM.to_string(),
        display_name: "テスト".to_string(),
        locales: Vec::new(),
        category: None,
        language: None,
        visibility: Some(Visibility::Unlisted),
        images: None,
        privacy: None,
    };
    services::push_distribution(page, &expected, &|_: &str| {}, &CancelToken::new())
}

#[test]
fn 下書き保存に失敗したら読み込み直さない() {
    let mut page = page(Visibility::Public, true);

    let result = push(&mut page);

    assert_eq!(
        result.map(|r| r.updated),
        Err(Error::Dashboard("保存できません".to_string()))
    );
    assert_eq!(page.log, ["open", "read", "write", "read", "save"]);
}

#[test]
fn 二度目は同じ値なので押さず保存もしない() {
    let mut page = page(Visibility::Public, false);
    assert!(push(&mut page).unwrap().updated);
    page.log.clear();

    let second = push(&mut page).unwrap();

    assert!(!second.updated);
    assert_eq!(page.log, ["open", "read"]);
}
