//! `create`（新しいアイテムを作る）の入出力。手順は [`services::create_item`]。
//!
//! 下書きは削除できないので、パッケージの検査は Chrome を開く前に済ませる（誤りは終了コード 2）。
//! 設定ファイルは書き換えない（作ったアイテムの ID は利用者が items[] に書く）。

use crate::cancel::CancelToken;
use crate::config::EdictoraConfig;
use crate::error::{Error, Result};
use crate::package::{self, Manifest};
use crate::services::{self, NewPackage};
use crate::{tr, trs};

use super::args::CliCommand;
use super::{CliApp, api_args, exit_codes};

/// 検査を済ませたパッケージ
pub(super) struct PreparedPackage {
    package: NewPackage,
    /// `default_locale` が無い（作った後に「言語」欄の指定が要る）
    needs_language: bool,
}

/// `--package` を読んで、ストアへ送れる形かを確かめる
pub(super) fn prepare_package(command: &CliCommand) -> Result<PreparedPackage> {
    let path = api_args::check_zip(command.package_path.as_deref().unwrap_or_default())?;
    let shown = path.display().to_string();
    let unreadable = |e: std::io::Error| {
        Error::Usage(tr!(
            "create.the_package_could_not_be_read",
            path = shown,
            error = e
        ))
    };
    let bytes = std::fs::read(&path).map_err(unreadable)?;
    let manifest = package::read_manifest(&bytes).map_err(|detail| {
        Error::Usage(tr!(
            "create.the_package_is_not_valid",
            path = shown,
            detail = detail
        ))
    })?;
    if manifest.manifest_version != Some(3) {
        return Err(Error::Usage(tr!(
            "create.the_manifest_version_must_be_3",
            path = shown
        )));
    }
    let Some((name, candidate_names)) = names(&manifest) else {
        return Err(Error::Usage(tr!(
            "create.the_name_cannot_be_resolved",
            path = shown
        )));
    };
    Ok(PreparedPackage {
        package: NewPackage {
            // ブラウザへ渡すパスは絶対パスにする（Chrome の作業フォルダーは別）
            path: std::path::absolute(&path).map_err(unreadable)?,
            name,
            candidate_names,
        },
        needs_language: manifest.default_locale.is_none(),
    })
}

/// (進捗に出す名前, 一覧と突き合わせる名前)。名前を解決できなければ None
fn names(manifest: &Manifest) -> Option<(String, Vec<String>)> {
    let raw = manifest.name.as_deref().filter(|n| !n.trim().is_empty())?;
    let localized = &manifest.localized_names;
    if raw.contains("__MSG_") && localized.is_empty() {
        return None;
    }
    let display = localized
        .iter()
        .find(|l| Some(&l.locale) == manifest.default_locale.as_ref())
        .or_else(|| localized.first())
        .map_or(raw, |l| l.name.as_str());
    let candidates = std::iter::once(raw.to_string())
        .chain(localized.iter().map(|l| l.name.clone()))
        .collect();
    Some((display.to_string(), candidates))
}

impl CliApp<'_> {
    /// `create`: パッケージから下書きを 1 つ作り、ID と次の手順を出す
    pub(super) fn create(
        &self,
        config: &EdictoraConfig,
        prepared: &PreparedPackage,
        cancel: &CancelToken,
    ) -> Result<i32> {
        let mut browser = self.open_logged_in(config, cancel)?;
        let result = browser.create_list_page().and_then(|mut page| {
            services::create_item(&mut page, &prepared.package, &self.progress(), cancel)
        });
        browser.close();
        let created = result?;

        self.outln(&tr!(
            "create.created_a_new_draft",
            name = created.name,
            item_id = created.item_id
        ));
        self.outln(trs!("create.next_steps"));
        self.outln(&tr!(
            "create.step_write_the_item_id",
            item_id = created.item_id
        ));
        if prepared.needs_language {
            self.outln(trs!("create.step_write_the_language"));
        }
        // コマンドだけの行は訳す語が無いので、辞書を通さない
        self.outln(&format!(
            "  - edictora push --item {} --yes",
            created.item_id
        ));
        self.outln(&tr!("create.step_submit", item_id = created.item_id));
        Ok(exit_codes::SUCCESS)
    }
}
