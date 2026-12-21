//! 掲載情報の読み出し・比較・書き換え・審査送信の手順（C# の `ListingService`）。
//!
//! 画面操作そのものは [`ListingPage`] に任せ、ここでは「何をどの順でやり、どこで止めるか」だけを決める。
//! 安全策:
//! - 書き込みの前に `write_gate` で状態を確かめ、確認できない状態なら止める（審査の取り消しはしない）
//! - ロケールごとに「切替 → 書換 → 全欄照合 → 保存 → 再読込 → 照合」を行う（複数言語をまとめて保存する手順は未検証のため）
//! - 途中で 1 つでも失敗したら、そのアイテムの残りは行わない（未保存の変更を次の保存に巻き込まないため）
//! - 最後にもう一度読み込み直して、全対象欄が正本と一致するか確かめる
//!
//! 掲載画像（`pull_images` / `diff_images` / `push_images`）は別の手順で、画面操作は [`ImagePage`] だけを受け取る。
//! `ImagePage` に審査送信は無いので、画像の手順は型の上で審査送信を呼べない。
//!
//! 「プライバシー」タブ（`pull_privacy` / `diff_privacy` / `push_privacy`）も同じ作りで、画面操作は [`PrivacyPage`] だけを受け取る
//! （審査送信は持たない）。「配布」タブ（`*_distribution`）も同じで、[`DistributionPage`] だけを受け取る。
//!
//! 新規作成（[`create_item`]）は [`CreatePage`] だけを受け取る。下書きは削除できないので、ファイルを設定した後は
//! 「作られた」「作られていない」を確かめ、確かめられなければ結果不明にする。

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use crate::cancel::CancelToken;
use crate::dashboard::selectors::{NewItem, ensure_can_create, judge_new_items};
use crate::dashboard::write_gate::ensure_allowed;
use crate::dashboard::{
    CreatePage, DistributionPage, EditorPage, ImagePage, ListingPage, LocaleSwitch, PrivacyPage,
    SubmitConfirm, SubmitResult, UploadOutcome,
};
use crate::error::{Error, Result};
use crate::images::fetch::ImageFetcher;
use crate::images::{
    CurrentImage, ExpectedImages, ExpectedSlot, ImageComparison, ImageSlot, compare_slot,
};
use crate::listing::visibility::{self, DistributionSnapshot, Visibility, VisibilityComparison};
use crate::listing::{
    ComparisonStatus, ExpectedItem, ExpectedLocale, FieldValues, ItemSnapshot, ListingField,
    LocaleComparison, LocaleSnapshot, compare, compare_value,
};
use crate::listing::{category, language};
use crate::logging::{LogLevel, log, redact};
use crate::privacy::{
    self, ExpectedPrivacy, PrivacyComparison, PrivacyField, PrivacyReading, PrivacySnapshot,
};
use crate::util::eq_ic;
use crate::{tr, trs};

/// 進捗の出力先
pub type Progress<'a> = dyn Fn(&str) + 'a;

/// ロケール 1 件の書き換え結果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalePushOutcome {
    /// 差分がなく、何もしなかった
    Unchanged,
    /// 書き換えて下書き保存し、読み直して一致を確認した
    Saved,
}

/// ロケール 1 件の書き換え結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalePushResult {
    pub locale: String,
    pub outcome: LocalePushOutcome,
    pub updated_fields: Vec<ListingField>,
}

/// アイテム 1 件の書き換え結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushResult {
    pub item_id: String,
    pub item_name: String,
    /// カテゴリを書き換えて下書き保存し、読み直して一致を確認したか（正本にカテゴリが無い・差分が無ければ false）
    pub category_updated: bool,
    /// 「言語」欄を書き換えて下書き保存し、読み直して一致を確認したか（正本に言語が無い・差分が無ければ false）
    pub language_updated: bool,
    /// 完了したロケール
    pub locales: Vec<LocalePushResult>,
    /// 最後に読み直して照合した結果
    pub final_comparison: Vec<LocaleComparison>,
}

/// 現在値を読み出す（読み取りのみ）。ロケール単位の失敗はそのロケールのエラーとして返し、他は続ける
pub fn pull(
    page: &mut dyn ListingPage,
    expected: &ExpectedItem,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<ItemSnapshot> {
    progress(&tr!(
        "services.opening_the_edit_page",
        display_name = expected.display_name
    ));
    let result = pull_core(page, expected, progress, cancel);
    item_read_outcome(
        page,
        &expected.item_id,
        "読み出し失敗",
        result,
        progress,
        |error| ItemSnapshot {
            item_id: expected.item_id.clone(),
            status_text: None,
            available_locales: Vec::new(),
            locales: Vec::new(),
            category: None,
            language: None,
            error: Some(error),
        },
    )
}

/// 読み出し（pull 系）の結果を、アイテム単位の結果へ整える。
/// - 成功はそのまま返す
/// - ログイン切れは素通しでエラーにする（先に判定する）
/// - ダッシュボード系の失敗は、失敗時のページの記録を取り、エラー文入りの結果（`failed` が作る）を成功として返す
/// - それ以外はそのままエラーにする
///
/// `log_head` はログの頭（`<log_head> <item_id>` の形になる）。
/// エラー文は標準出力へ出るので、中のダッシュボード URL の publisherId を伏せる（ログと同じ redact。欄の値や差分本文には掛けない）。
fn item_read_outcome<T>(
    page: &mut dyn EditorPage,
    item_id: &str,
    log_head: &str,
    result: Result<T>,
    progress: &Progress<'_>,
    failed: impl FnOnce(String) -> T,
) -> Result<T> {
    match result {
        Ok(s) => Ok(s),
        Err(Error::LoginRequired) => Err(Error::LoginRequired),
        Err(e) if e.is_dashboard() => {
            let error = read_failure_text(
                page,
                item_id,
                None,
                &format!("{log_head} {item_id}"),
                &e,
                progress,
            );
            Ok(failed(error))
        }
        Err(e) => Err(e),
    }
}

fn pull_core(
    page: &mut dyn ListingPage,
    expected: &ExpectedItem,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<ItemSnapshot> {
    page.open_item(&expected.item_id, cancel)?;
    let state = page.get_state(cancel)?;
    let available = page.get_locales(cancel)?;

    // カテゴリは全言語共通なので、ロケールのループの外で 1 回だけ読む。失敗はこの欄だけのエラーにして、
    // ロケールの読み出しは続ける
    let category = if expected.category.is_some() {
        progress(&tr!(
            "services.reading_the_category",
            display_name = expected.display_name
        ));
        match page.read_category(cancel) {
            Ok(value) => Some(Ok(value)),
            Err(e) if e.is_dashboard() => Some(Err(read_failure_text(
                page,
                &expected.item_id,
                Some("category"),
                &format!("カテゴリの読み出し失敗 {}", expected.item_id),
                &e,
                progress,
            ))),
            Err(e) => return Err(e),
        }
    } else {
        None
    };

    // 「言語」欄も全言語共通。カテゴリと同じく、失敗はこの欄だけのエラーにする
    let language = if expected.language.is_some() {
        progress(&tr!(
            "services.reading_the_language",
            display_name = expected.display_name
        ));
        match page.read_language(cancel) {
            Ok(value) => Some(Ok(value)),
            Err(e) if e.is_dashboard() => Some(Err(read_failure_text(
                page,
                &expected.item_id,
                Some("language"),
                &format!("言語の読み出し失敗 {}", expected.item_id),
                &e,
                progress,
            ))),
            Err(e) => return Err(e),
        }
    } else {
        None
    };

    let mut locales = Vec::new();
    for locale in &expected.locales {
        cancel.check()?;
        // 言語が未指定のアイテム（一覧が空）は、正本の language と同じロケールだけ、切り替えずに読める
        let unset = available.is_empty();
        let readable = if unset {
            expected
                .language
                .as_deref()
                .is_some_and(|v| eq_ic(&language::locale_code(v), &locale.code))
        } else {
            available.iter().any(|c| eq_ic(c, &locale.code))
        };
        if !readable {
            let message = if unset {
                tr!(
                    "services.the_language_is_not_specified_on_the_dashboard",
                    locale = locale.code
                )
            } else {
                tr!(
                    "listing.locale_is_not_on_the_dashboard_available",
                    locale = locale.code,
                    available_locales = available.join(", ")
                )
            };
            locales.push(LocaleSnapshot::failed(&locale.code, message));
            continue;
        }

        progress(&tr!(
            "services.reading",
            display_name = expected.display_name,
            locale = locale.code
        ));
        let switched = if unset {
            Ok(())
        } else {
            page.switch_locale(&locale.code, cancel)
        };
        let read = switched.and_then(|_| page.read_fields(&locale.fields(), cancel));
        match read {
            Ok(values) => locales.push(LocaleSnapshot::ok(&locale.code, values)),
            // C# 版と同じく、ロケール単位では DashboardException 系（ログイン切れも含む）をそのロケールのエラーにする
            Err(e) if e.is_dashboard() => {
                let message = read_failure_text(
                    page,
                    &expected.item_id,
                    Some(&locale.code),
                    &format!("読み出し失敗 {} [{}]", expected.item_id, locale.code),
                    &e,
                    progress,
                );
                locales.push(LocaleSnapshot::failed(&locale.code, message));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(ItemSnapshot {
        item_id: expected.item_id.clone(),
        status_text: state.status_text,
        available_locales: available,
        locales,
        category,
        language,
        error: None,
    })
}

/// 読み出し失敗の後処理を 1 か所に集める: スナップショットの保存（進捗を出す）→ 日本語のログ → 結果に入れるエラー文を返す。
/// ログイン切れは画面を見ても原因が分からないので保存しない（push / submit と同じ）。
/// 結果（標準出力）へ入るエラー文は publisherId を伏せる。`log_head` は「読み出し失敗 <id> [<locale>]」のようなログの頭
fn read_failure_text(
    page: &mut dyn EditorPage,
    item_id: &str,
    shot_scope: Option<&str>,
    log_head: &str,
    e: &Error,
    progress: &Progress<'_>,
) -> String {
    let shot = if *e == Error::LoginRequired {
        None
    } else {
        capture_read_failure(page, item_id, shot_scope, progress)
    };
    log(
        &format!("{log_head}: {e}{}", log_shot_suffix(&shot)),
        LogLevel::Warning,
    );
    redact(&format!("{}{}", e.message(), shot_suffix(&shot)))
}

/// 読み出しに失敗したときのページのスナップショット（テキスト）を診断用に保存し、保存先を返す（保存できなければ None）。
///
/// pull / diff は読み取りだけで続行するため、以前は画面を残していなかった。そのため原因を調べる側
/// （AI エージェントを含む）が `--show-browser` で表示して確かめようとし、利用者の画面にウィンドウが出ていた。
/// 保存先はエラー文（標準出力の結果）にも含める。標準エラーを捨てて実行されても場所が分かるように。
/// - 画面のラベル: `pull-<item_id>` または `pull-<item_id>-<locale>`
fn capture_read_failure(
    page: &mut dyn EditorPage,
    item_id: &str,
    locale: Option<&str>,
    progress: &Progress<'_>,
) -> Option<String> {
    let label = match locale {
        Some(code) => format!("pull-{item_id}-{code}"),
        None => format!("pull-{item_id}"),
    };
    let shot = page.capture_diagnostics(&label);
    if let Some(s) = &shot {
        progress(&tr!(
            "services.saved_a_page_snapshot_of_the_failure",
            path = s
        ));
    }
    shot
}

/// エラー文の後ろに付ける「（失敗時のページのスナップショット: <パス>）」（保存できなかったときは空）。
/// 結果（標準出力）に入るので表示言語に合わせる。ログには [`log_shot_suffix`] を使う
fn shot_suffix(shot: &Option<String>) -> String {
    shot.as_ref()
        .map(|s| tr!("services.failure_page_snapshot", path = s))
        .unwrap_or_default()
}

/// ログ用の「（失敗時のページのスナップショット: <パス>）」。ログは作者の調査用なので表示言語によらず日本語
fn log_shot_suffix(shot: &Option<String>) -> String {
    shot.as_ref()
        .map(|s| format!("（失敗時のページのスナップショット: {s}）"))
        .unwrap_or_default()
}

/// 読み出して比較する（読み取りのみ）
pub fn diff(
    page: &mut dyn ListingPage,
    expected: &ExpectedItem,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<(ItemSnapshot, Vec<LocaleComparison>)> {
    let snapshot = pull(page, expected, progress, cancel)?;
    let rows = compare(expected, Some(&snapshot));
    Ok((snapshot, rows))
}

/// 差分のある欄だけを書き換えて下書き保存し、読み直して照合する。
/// 失敗したらエラー（`WriteBlocked` / `Dashboard` など）。失敗時はページのスナップショットを診断用に保存する
pub fn push(
    page: &mut dyn ListingPage,
    expected: &ExpectedItem,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<PushResult> {
    let result = push_core(page, expected, progress, cancel);
    reported_push_failure(page, "push", &expected.item_id, result, progress)
}

/// push 系の失敗の記録。ダッシュボード系の失敗のうちログイン切れ以外で `report_failure` を呼んでから、そのエラーを返す。
/// 書き込み不可（WriteBlocked）でも記録する。submit もこの関数を通す。
fn reported_push_failure<T>(
    page: &mut dyn EditorPage,
    operation: &str,
    item_id: &str,
    result: Result<T>,
    progress: &Progress<'_>,
) -> Result<T> {
    match result {
        Ok(r) => Ok(r),
        Err(e) if e.is_dashboard() && e != Error::LoginRequired => {
            report_failure(page, operation, item_id, &e, progress);
            Err(e)
        }
        Err(e) => Err(e),
    }
}

/// 失敗時の記録: ページのスナップショット（テキスト）を診断用に保存し、エラーログを書き、保存できたら進捗にその場所を出す。
///
/// push と submit で同じ形だった処理をまとめたもの。どの失敗で呼ぶか（保存の条件）は
/// 呼び出し側ごとに違うため、ここでは判断せず、呼ばれたら必ず記録する。
/// - ラベル: `<operation>-<item_id>`（診断ファイル名の一部になる）
/// - ログ: `<operation> 失敗 <item_id>: <エラー>（スナップショット: <パス>）`（保存できなければ括弧部分なし）
/// - 進捗: `失敗時のページのスナップショット（テキスト）を保存しました: <パス>`（保存できたときだけ）
fn report_failure(
    page: &mut dyn EditorPage,
    operation: &str,
    item_id: &str,
    error: &Error,
    progress: &Progress<'_>,
) {
    let shot = page.capture_diagnostics(&format!("{operation}-{item_id}"));
    log(
        &format!(
            "{operation} 失敗 {item_id}: {error}{}",
            shot.as_ref()
                .map(|s| format!("（スナップショット: {s}）"))
                .unwrap_or_default()
        ),
        LogLevel::Error,
    );
    if let Some(s) = shot {
        progress(&tr!(
            "services.saved_a_page_snapshot_of_the_failure",
            path = s
        ));
    }
}

fn push_core(
    page: &mut dyn ListingPage,
    expected: &ExpectedItem,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<PushResult> {
    let name = &expected.display_name;
    progress(&tr!("services.opening_the_edit_page_2", name = name));
    page.open_item(&expected.item_id, cancel)?;
    ensure_allowed(&page.get_state(cancel)?)?;

    // 「言語」欄（_locales の無いアイテム）は、掲載文の言語を決めるので最初に書く
    let language_updated = match &expected.language {
        Some(value) => push_language(page, expected, value, progress, cancel)?,
        None => false,
    };

    let available = page.get_locales(cancel)?;
    if available.is_empty() && !expected.locales.is_empty() {
        return Err(Error::Dashboard(
            trs!("services.set_the_language_before_pushing").to_string(),
        ));
    }
    let missing: Vec<&str> = expected
        .locales
        .iter()
        .filter(|l| !available.iter().any(|c| eq_ic(c, &l.code)))
        .map(|l| l.code.as_str())
        .collect();
    if !missing.is_empty() {
        return Err(Error::Dashboard(tr!(
            "services.locale_is_not_on_the_dashboard_available",
            missing = missing.join(", "),
            available = available.join(", ")
        )));
    }

    // カテゴリ（全言語共通）は、ロケールの切替の影響を受けないよう、ロケールのループの前に独立した 1 サイクルで行う
    // （不足ロケールの確認より後なので、不足で止まる push がカテゴリだけ書くことはない）
    let category_updated = match &expected.category {
        Some(key) => push_category(page, name, key, progress, cancel)?,
        None => false,
    };

    let mut results = Vec::new();
    for locale in &expected.locales {
        cancel.check()?;
        results.push(push_locale(page, name, locale, progress, cancel)?);
    }

    // 最後にもう一度読み込み直し、全対象ロケールを照合する（あるロケールの保存が他に影響していないか）
    let final_rows = if results
        .iter()
        .any(|r| r.outcome == LocalePushOutcome::Saved)
    {
        reload_and_verify_all(page, expected, &available, progress, cancel)?
    } else {
        let snapshots = expected
            .locales
            .iter()
            .map(|l| LocaleSnapshot::ok(&l.code, l.values.clone()))
            .collect();
        compare(
            expected,
            Some(&snapshot_of(expected, &available, snapshots)),
        )
    };

    Ok(PushResult {
        item_id: expected.item_id.clone(),
        item_name: expected.display_name.clone(),
        category_updated,
        language_updated,
        locales: results,
        final_comparison: final_rows,
    })
}

/// ロケール 1 件の「切替 → 読む → 差分なしなら何もしない → 書く → 保存前照合 → 保存 → 再読込 → 切替 → 照合」
/// （[`push_category`] と対になる 1 サイクル。`cancel.check()` は呼び出し側のループが行う）
fn push_locale(
    page: &mut dyn ListingPage,
    name: &str,
    locale: &ExpectedLocale,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<LocalePushResult> {
    let code = &locale.code;
    progress(&tr!(
        "services.checking_the_current_values_of",
        name = name,
        code = code
    ));
    page.switch_locale(code, cancel)?;
    let fields = locale.fields();
    let current = page.read_fields(&fields, cancel)?;
    let targets = mismatched_fields(locale, &fields, &current);
    if targets.is_empty() {
        progress(&tr!(
            "services.matches_the_source_files",
            name = name,
            code = code
        ));
        return Ok(LocalePushResult {
            locale: code.clone(),
            outcome: LocalePushOutcome::Unchanged,
            updated_fields: Vec::new(),
        });
    }

    for field in &targets {
        progress(&tr!(
            "services.updating",
            display_name = field.display_name(),
            name = name,
            code = code
        ));
        page.write_field(*field, &locale.values[field], cancel)?;
    }

    // 保存前に、このロケールの全対象欄が正本どおりか確かめる（書き換えていない欄が動いていないかも含む）
    ensure_matches(
        locale,
        &fields,
        &page.read_fields(&fields, cancel)?,
        trs!("services.pre_save_check"),
    )?;

    // 保存の直前にも状態を確かめる
    ensure_allowed(&page.get_state(cancel)?)?;
    progress(&tr!("services.saving_as_draft", name = name, code = code));
    page.save_draft(cancel)?;

    // 読み込み直して、保存された値を確かめる
    page.reload(cancel)?;
    page.switch_locale(code, cancel)?;
    ensure_matches(
        locale,
        &fields,
        &page.read_fields(&fields, cancel)?,
        trs!("services.post_save_check"),
    )?;
    progress(&tr!(
        "services.saved_reloaded_and_confirmed_it_matches",
        name = name,
        code = code
    ));
    Ok(LocalePushResult {
        locale: code.clone(),
        outcome: LocalePushOutcome::Saved,
        updated_fields: targets,
    })
}

/// 再読込 → カテゴリの照合 → 全ロケールの読み直し → 正本と照合（1 つでも一致しなければ止める）。
/// ロケールが 1 つでも保存されたときだけ呼ぶ
fn reload_and_verify_all(
    page: &mut dyn ListingPage,
    expected: &ExpectedItem,
    available: &[String],
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<Vec<LocaleComparison>> {
    progress(&tr!(
        "services.reloading_and_checking_all_languages",
        name = expected.display_name
    ));
    page.reload(cancel)?;
    // ロケールの保存がカテゴリ（全言語共通）を動かしていないかも確かめる
    if let Some(key) = &expected.category {
        ensure_category_matches(page, key, trs!("services.post_save_check"), cancel)?;
    }
    if let Some(value) = &expected.language {
        ensure_language_matches(page, value, trs!("services.post_save_check"), cancel)?;
    }
    let mut snapshots = Vec::new();
    for locale in &expected.locales {
        page.switch_locale(&locale.code, cancel)?;
        snapshots.push(LocaleSnapshot::ok(
            &locale.code,
            page.read_fields(&locale.fields(), cancel)?,
        ));
    }
    let rows = compare(expected, Some(&snapshot_of(expected, available, snapshots)));
    let bad: Vec<&LocaleComparison> = rows
        .iter()
        .filter(|c| c.status() != ComparisonStatus::Match)
        .collect();
    if !bad.is_empty() {
        let detail: Vec<String> = bad
            .iter()
            .map(|b| {
                let names: Vec<&str> = b
                    .different_fields()
                    .iter()
                    .map(|f| f.display_name())
                    .collect();
                format!("[{}] {}", b.locale, names.join(trs!("cli.name_separator")))
            })
            .collect();
        return Err(Error::Dashboard(tr!(
            "services.some_fields_do_not_match_the_source",
            text = detail.join(trs!("services.list_separator"))
        )));
    }
    Ok(rows)
}

fn snapshot_of(
    expected: &ExpectedItem,
    available: &[String],
    locales: Vec<LocaleSnapshot>,
) -> ItemSnapshot {
    ItemSnapshot {
        item_id: expected.item_id.clone(),
        status_text: None,
        available_locales: available.to_vec(),
        locales,
        category: None,
        language: None,
        error: None,
    }
}

/// 「言語」欄を書き換えて下書き保存し、読み直して照合する（[`push_category`] と同じ順の 1 サイクル）。書き換えたら true。
/// この欄のあるアイテムの言語は 1 つだけなので、書き換える前に、正本のロケールがその言語だけかを確かめる
fn push_language(
    page: &mut dyn ListingPage,
    expected: &ExpectedItem,
    value: &str,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<bool> {
    cancel.check()?;
    let name = &expected.display_name;
    progress(&tr!("services.checking_the_language", name = name));
    let current = page.read_language(cancel)?;
    let code = language::locale_code(value);
    let others: Vec<&str> = expected
        .locales
        .iter()
        .filter(|l| !eq_ic(&l.code, &code))
        .map(|l| l.code.as_str())
        .collect();
    if !others.is_empty() {
        return Err(Error::Dashboard(tr!(
            "services.locales_do_not_match_the_language",
            language = value,
            locales = others.join(", ")
        )));
    }
    if current == value {
        progress(&tr!("services.language_matches_the_source", name = name));
        return Ok(false);
    }
    progress(&tr!(
        "services.updating_the_language",
        name = name,
        value = value
    ));
    page.write_language(value, cancel)?;
    ensure_language_matches(page, value, trs!("services.pre_save_check"), cancel)?;

    ensure_allowed(&page.get_state(cancel)?)?;
    progress(&tr!("services.saving_the_language_as_draft", name = name));
    page.save_draft(cancel)?;

    page.reload(cancel)?;
    ensure_language_matches(page, value, trs!("services.post_save_check"), cancel)?;
    progress(&tr!(
        "services.language_saved_reloaded_and_confirmed",
        name = name
    ));
    Ok(true)
}

/// いまの「言語」欄の選択が正本の値か確かめる
fn ensure_language_matches(
    page: &mut dyn ListingPage,
    value: &str,
    phase: &str,
    cancel: &CancelToken,
) -> Result<()> {
    let current = page.read_language(cancel)?;
    if current == value {
        return Ok(());
    }
    Err(Error::Dashboard(tr!(
        "services.the_language_does_not_match_the_source",
        current = language::describe_value(&current),
        expected = value,
        phase = phase
    )))
}

/// カテゴリを書き換えて下書き保存し、読み直して照合する（1 サイクル）。差分が無ければ何もしない。
/// 書き換えたら true。順序は ロケールの push と同じ: 読む → 書く → 保存前の照合 → 書き込み可否 → 下書き保存 → 読み込み直し → 照合
fn push_category(
    page: &mut dyn ListingPage,
    name: &str,
    key: &str,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<bool> {
    cancel.check()?;
    let data_value = category::data_value_of(key).ok_or_else(|| {
        // 設定の検証で弾かれているので来ない（来たら書かずに止める）
        Error::Dashboard(tr!("services.unknown_category_key", key = key))
    })?;
    progress(&tr!("services.checking_the_category", name = name));
    let current = page.read_category(cancel)?;
    if current == data_value {
        progress(&tr!("services.category_matches_the_source", name = name));
        return Ok(false);
    }
    progress(&tr!(
        "services.updating_the_category",
        name = name,
        key = key
    ));
    page.write_category(data_value, cancel)?;
    ensure_category_matches(page, key, trs!("services.pre_save_check"), cancel)?;

    // 保存の直前にも状態を確かめる
    ensure_allowed(&page.get_state(cancel)?)?;
    progress(&tr!("services.saving_the_category_as_draft", name = name));
    page.save_draft(cancel)?;

    // 読み込み直して、保存された値を確かめる
    page.reload(cancel)?;
    ensure_category_matches(page, key, trs!("services.post_save_check"), cancel)?;
    progress(&tr!(
        "services.category_saved_reloaded_and_confirmed",
        name = name
    ));
    Ok(true)
}

/// いまのカテゴリが正本のキーの選択肢か確かめる。違えば現在値と正本を示す `Dashboard` エラー。
/// `phase` は表示言語に合わせた照合の名前（呼び出し側で `trs!` で渡す）
fn ensure_category_matches(
    page: &mut dyn ListingPage,
    key: &str,
    phase: &str,
    cancel: &CancelToken,
) -> Result<()> {
    let current = page.read_category(cancel)?;
    if category::data_value_of(key) == Some(current.as_str()) {
        return Ok(());
    }
    Err(Error::Dashboard(tr!(
        "services.the_category_does_not_match_the_source",
        current = category::describe_value(&current),
        expected = key,
        phase = phase
    )))
}

/// 審査に送信する（1 アイテムずつ）。送信前に書き込み可否を確かめ、確認ダイアログの内容を `confirm` に渡す
pub fn submit(
    page: &mut dyn ListingPage,
    item_id: &str,
    confirm: &mut SubmitConfirm<'_>,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<SubmitResult> {
    let run =
        |page: &mut dyn ListingPage, confirm: &mut SubmitConfirm<'_>| -> Result<SubmitResult> {
            progress(&tr!("services.opening_the_edit_page_3", item_id = item_id));
            page.open_item(item_id, cancel)?;
            ensure_allowed(&page.get_state(cancel)?)?;
            progress(&tr!(
                "services.opening_the_submit_for_review_confirmation_dialog",
                item_id = item_id
            ));
            page.submit_for_review(confirm, cancel)
        };
    let result = run(page, confirm);
    // スナップショットを保存する条件は push 系と同じ（ダッシュボード系の失敗のうち、ログイン切れ以外）。
    // 送信ボタンが無効で止まった（WriteBlocked）ときも、原因（空欄の欄・画面の警告）を後から確かめられるよう保存する。
    reported_push_failure(page, "submit", item_id, result, progress)
}

/// 対象欄のうち、読み出した値が正本と一致しない欄を `fields` の並びのまま返す。
///
/// push の「書き換える欄を決める」と「保存前後の照合」の両方で同じ判定を使うためにまとめている。
/// 一致の判定は比較（`compare_value`）と同じ規則で、読み出せなかった欄（`values` に無い欄）は不一致として扱う。
/// `fields` は呼び出し側が `locale.fields()` で一度だけ作ったものを渡す（同じ一覧を何度も作り直さない）。
fn mismatched_fields(
    locale: &ExpectedLocale,
    fields: &[ListingField],
    values: &FieldValues,
) -> Vec<ListingField> {
    fields
        .iter()
        .copied()
        .filter(|f| {
            compare_value(&locale.values[f], values.get(f).map(String::as_str))
                != ComparisonStatus::Match
        })
        .collect()
}

/// 対象欄がすべて正本と一致するか確かめる。一致しない欄があれば、その欄名を並べた `Dashboard` エラー。
/// `phase` は表示言語に合わせた照合の名前（呼び出し側で `trs!` で渡す）
fn ensure_matches(
    locale: &ExpectedLocale,
    fields: &[ListingField],
    values: &FieldValues,
    phase: &str,
) -> Result<()> {
    let bad: Vec<&str> = mismatched_fields(locale, fields, values)
        .into_iter()
        .map(|f| f.display_name())
        .collect();
    if bad.is_empty() {
        Ok(())
    } else {
        Err(Error::Dashboard(tr!(
            "services.some_fields_do_not_match_the_source_2",
            locale = locale.code,
            text = bad.join(trs!("cli.name_separator")),
            phase = phase
        )))
    }
}

// ───────── 掲載画像 ─────────

/// ダッシュボードから読んだスロット 1 つの現在値
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotReading {
    pub slot: ImageSlot,
    /// ローカライズ版のときのロケール
    pub locale: Option<String>,
    /// 画像（原本のハッシュつき）。読めなかったら理由
    pub images: std::result::Result<Vec<CurrentImage>, String>,
}

/// アイテム 1 件の画像の現在値
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageSnapshot {
    pub item_id: String,
    /// ステータス表示（読めなければ None）
    pub status_text: Option<String>,
    pub available_locales: Vec<String>,
    pub slots: Vec<SlotReading>,
    /// アイテム全体の読み出し失敗の理由（成功なら None）
    pub error: Option<String>,
}

/// 画像の書き換え結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImagePushResult {
    pub item_id: String,
    pub item_name: String,
    /// 置き換えて下書き保存し、読み直して一致を確認したスロット（表示名）
    pub saved: Vec<String>,
    /// 差分がなく、何もしなかったスロット（表示名）
    pub unchanged: Vec<String>,
    /// 最後に読み直して照合した結果
    pub final_comparison: Vec<ImageComparison>,
}

/// 画像の現在値を読む（読み取りのみ）。失敗はアイテム単位のエラーとして返し、他のアイテムは続ける
pub fn pull_images(
    page: &mut dyn ImagePage,
    fetcher: &dyn ImageFetcher,
    expected: &ExpectedItem,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<ImageSnapshot> {
    progress(&tr!(
        "services.opening_the_edit_page",
        display_name = expected.display_name
    ));
    let result = pull_images_core(page, fetcher, expected, progress, cancel);
    item_read_outcome(
        page,
        &expected.item_id,
        "画像の読み出し失敗",
        result,
        progress,
        |error| ImageSnapshot {
            item_id: expected.item_id.clone(),
            status_text: None,
            available_locales: Vec::new(),
            slots: Vec::new(),
            error: Some(error),
        },
    )
}

/// 読み出して正本と比べる（読み取りのみ）
pub fn diff_images(
    page: &mut dyn ImagePage,
    fetcher: &dyn ImageFetcher,
    expected: &ExpectedItem,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<(ImageSnapshot, Vec<ImageComparison>)> {
    let snapshot = pull_images(page, fetcher, expected, progress, cancel)?;
    let rows = compare_images(expected, &snapshot);
    Ok((snapshot, rows))
}

/// 画像の現在値と正本を比べる（正本の並び順）。読めなかったスロットは `Error`（比較不能）
pub fn compare_images(expected: &ExpectedItem, snapshot: &ImageSnapshot) -> Vec<ImageComparison> {
    let Some(images) = &expected.images else {
        return Vec::new();
    };
    images
        .slots
        .iter()
        .map(|slot| {
            let reading = snapshot
                .slots
                .iter()
                .find(|r| r.slot == slot.slot && locale_eq(&r.locale, &slot.locale));
            let mut row = match reading.map(|r| &r.images) {
                Some(Ok(current)) => {
                    compare_slot(&expected.item_id, &expected.display_name, slot, current)
                }
                other => {
                    let mut row =
                        compare_slot(&expected.item_id, &expected.display_name, slot, &[]);
                    row.status = ComparisonStatus::Error;
                    row.error = Some(match other {
                        Some(Err(m)) => m.clone(),
                        _ => snapshot
                            .error
                            .clone()
                            .unwrap_or_else(|| trs!("services.images_not_read").to_string()),
                    });
                    row
                }
            };
            // アイテム全体の読み出し失敗は、どのスロットも同じ理由で比較不能
            if let Some(e) = &snapshot.error {
                row.status = ComparisonStatus::Error;
                row.error = Some(e.clone());
            }
            row
        })
        .collect()
}

fn locale_eq(a: &Option<String>, b: &Option<String>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => eq_ic(x, y),
        _ => false,
    }
}

fn pull_images_core(
    page: &mut dyn ImagePage,
    fetcher: &dyn ImageFetcher,
    expected: &ExpectedItem,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<ImageSnapshot> {
    let images = expected.images.clone().unwrap_or_default();
    page.open_item(&expected.item_id, cancel)?;
    let state = page.get_state(cancel)?;
    let available = page.get_locales(cancel)?;
    ensure_image_targets(&images, &available)?;

    let mut slots = Vec::new();
    for slot in images.global_slots() {
        slots.push(read_slot(
            page,
            fetcher,
            slot,
            &expected.display_name,
            progress,
            cancel,
        )?);
    }
    for code in images.localized_locales() {
        cancel.check()?;
        page.switch_locale(code, cancel)?;
        for slot in images.localized_slots(code) {
            slots.push(read_slot(
                page,
                fetcher,
                slot,
                &expected.display_name,
                progress,
                cancel,
            )?);
        }
    }
    Ok(ImageSnapshot {
        item_id: expected.item_id.clone(),
        status_text: state.status_text,
        available_locales: available,
        slots,
        error: None,
    })
}

/// 画像の対象にするロケールがダッシュボードにあるか確かめる。
/// 無ければ（言語が 1 つだけのアイテムを含む）全体を止め、`--image-scope global` か `--locale` を案内する
/// （一部のロケールだけ黙って飛ばすと、書き換え漏れに気づけないため。テキストの `push` と同じ方針）
fn ensure_image_targets(images: &ExpectedImages, available: &[String]) -> Result<()> {
    let wanted = images.localized_locales();
    if wanted.is_empty() {
        return Ok(());
    }
    if available.len() <= 1 {
        return Err(Error::Dashboard(tr!(
            "services.this_item_has_only_one_language_so_localized_screenshots",
            available = available.join(", ")
        )));
    }
    let missing: Vec<&str> = wanted
        .iter()
        .copied()
        .filter(|c| !available.iter().any(|a| eq_ic(a, c)))
        .collect();
    if !missing.is_empty() {
        return Err(Error::Dashboard(tr!(
            "services.image_locale_is_not_on_the_dashboard",
            missing = missing.join(", "),
            available = available.join(", ")
        )));
    }
    Ok(())
}

/// スロット 1 つを読む（画像ごとに原本を取得してハッシュにする）
fn read_slot(
    page: &mut dyn ImagePage,
    fetcher: &dyn ImageFetcher,
    slot: &ExpectedSlot,
    name: &str,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<SlotReading> {
    progress(&tr!(
        "services.reading_images",
        name = name,
        label = slot.label()
    ));
    let images = match read_current(page, fetcher, slot.slot, cancel) {
        Ok(v) => Ok(v),
        // 取得できないのは「比較不能」としてそのスロットに記録する（他は続ける）
        Err(Error::Dashboard(m)) => Err(m),
        Err(e) => return Err(e),
    };
    Ok(SlotReading {
        slot: slot.slot,
        locale: slot.locale.clone(),
        images,
    })
}

/// 画面の画像と、その原本のハッシュ。取得に失敗した画像は `sha256` が Err（比較不能）
fn read_current(
    page: &mut dyn ImagePage,
    fetcher: &dyn ImageFetcher,
    slot: ImageSlot,
    cancel: &CancelToken,
) -> Result<Vec<CurrentImage>> {
    let mut current = Vec::new();
    for image in page.read_images(slot, cancel)? {
        cancel.check()?;
        let pixel_sha256 = match fetcher.pixel_digest_of(&image.src, slot, cancel) {
            Ok(h) => Ok(h),
            Err(Error::Dashboard(m)) => Err(m),
            Err(e) => return Err(e),
        };
        current.push(CurrentImage {
            alt: image.alt,
            pixel_sha256,
        });
    }
    Ok(current)
}

/// 現在の画像が正本と一致するか（比較不能なら `Dashboard` エラー。一致扱いにも常に置換にもしない）。
/// 読んだ画像（原本のハッシュつき）も返す（無保存の最終照合で読み直さないため）
fn slot_matches(
    page: &mut dyn ImagePage,
    fetcher: &dyn ImageFetcher,
    slot: &ExpectedSlot,
    cancel: &CancelToken,
) -> Result<(bool, Vec<CurrentImage>)> {
    let current = read_current(page, fetcher, slot.slot, cancel)?;
    let row = compare_slot("", "", slot, &current);
    match row.status {
        ComparisonStatus::Match => Ok((true, current)),
        ComparisonStatus::Different => Ok((false, current)),
        _ => Err(Error::Dashboard(tr!(
            "services.cannot_compare_images",
            label = slot.label(),
            error = row.error.unwrap_or_default()
        ))),
    }
}

/// 差分のある画像を置き換えて下書き保存し、読み直して照合する。
///
/// 順序: テキストの push は呼び出し側が済ませる → 編集画面を開く → 書き込み可否 → 全言語向け（アイコン → 小タイル → マーキー →
/// スクリーンショット。差分のあるスロットだけ全入れ替え）→ 保存 → 読み直して照合 → ロケールごとに
/// （切替 → 置換 → 保存 → 読み直し → 切替 → 照合）→ 保存したスロットがある場合は、最後に読み直して全対象スロットを再照合
/// （何も保存していなければ、最初の照合で読んだ画像から結果を作り、読み直さない）。
/// どの段の失敗でも保存せず、そのアイテムの残りは行わない。失敗時はページのスナップショットを診断用に保存する
pub fn push_images(
    page: &mut dyn ImagePage,
    fetcher: &dyn ImageFetcher,
    expected: &ExpectedItem,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<ImagePushResult> {
    let result = push_images_core(page, fetcher, expected, progress, cancel);
    reported_push_failure(page, "push-images", &expected.item_id, result, progress)
}

fn push_images_core(
    page: &mut dyn ImagePage,
    fetcher: &dyn ImageFetcher,
    expected: &ExpectedItem,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<ImagePushResult> {
    let name = &expected.display_name;
    let images = expected.images.clone().unwrap_or_default();
    progress(&tr!("services.opening_the_edit_page_2", name = name));
    page.open_item(&expected.item_id, cancel)?;
    // 最初の削除の前に書き込み可否を確かめる（審査待ちなどでは何も触らない）
    ensure_allowed(&page.get_state(cancel)?)?;
    // 言語一覧はローカライズ版の対象があるときだけ使う。無ければ言語欄を開く画面操作を省く
    let available = if images.localized_locales().is_empty() {
        Vec::new()
    } else {
        page.get_locales(cancel)?
    };
    ensure_image_targets(&images, &available)?;

    let mut saved: Vec<String> = Vec::new();
    let mut unchanged: Vec<String> = Vec::new();
    // 最初の照合で一致したスロットが読んだ画像（`images.slots` の位置が鍵）。何も保存しなかったときの最終照合が使う
    let mut matched: HashMap<usize, Vec<CurrentImage>> = HashMap::new();

    // ── 全言語向け ──
    let global = images.global_slots();
    let mut replaced: Vec<&ExpectedSlot> = Vec::new();
    for slot in &global {
        cancel.check()?;
        match replace_if_different(page, fetcher, slot, name, &|| Ok(()), progress, cancel)? {
            None => replaced.push(slot),
            Some(current) => {
                unchanged.push(slot.label());
                matched.insert(slot_index(&images, slot), current);
            }
        }
    }
    if !replaced.is_empty() {
        ensure_allowed(&page.get_state(cancel)?)?;
        progress(&tr!("services.saving_images_as_draft", name = name));
        page.save_draft(cancel)?;
        page.reload(cancel)?;
        for slot in &global {
            verify_slot(
                page,
                fetcher,
                slot,
                trs!("services.post_save_check"),
                cancel,
            )?;
        }
        saved.extend(replaced.iter().map(|slot| slot.label()));
        progress(&tr!(
            "services.images_saved_reloaded_and_confirmed",
            name = name
        ));
    }

    // ── ローカライズ版（ロケールごと）──
    for code in images.localized_locales() {
        cancel.check()?;
        let switched = page.switch_locale_for_images(code, cancel)?;
        // 画面の中身が新しい言語のものに入れ替わったと確かめられないときは、最初の削除の前に止める。
        // 差分が無く書き込まないなら止めない（読むだけなので取り違えても画面は変わらない）
        let before_write = || {
            if switched == LocaleSwitch::ContentUnchanged {
                return Err(Error::WriteBlocked(tr!(
                    "services.cannot_confirm_the_localized_content_switched",
                    code = code
                )));
            }
            Ok(())
        };
        for slot in images.localized_slots(code) {
            if let Some(current) =
                replace_if_different(page, fetcher, slot, name, &before_write, progress, cancel)?
            {
                unchanged.push(slot.label());
                matched.insert(slot_index(&images, slot), current);
                continue;
            }
            ensure_allowed(&page.get_state(cancel)?)?;
            progress(&tr!("services.saving_images_as_draft", name = name));
            page.save_draft(cancel)?;
            page.reload(cancel)?;
            // 保存後の照合が別の言語の中身を読まないよう、入れ替わりを確かめられなければ成功と報告しない
            if page.switch_locale_for_images(code, cancel)? == LocaleSwitch::ContentUnchanged {
                return Err(Error::Dashboard(tr!(
                    "services.cannot_confirm_the_localized_content_switched_after_save",
                    code = code
                )));
            }
            verify_slot(
                page,
                fetcher,
                slot,
                trs!("services.post_save_check"),
                cancel,
            )?;
            saved.push(slot.label());
            progress(&tr!(
                "services.images_saved_reloaded_and_confirmed",
                name = name
            ));
        }
    }

    // ── 最後に読み込み直して、全対象スロットを照合する（保存が他のスロットに影響していないか）──
    let final_rows = final_image_rows(
        page,
        fetcher,
        expected,
        &images,
        saved.is_empty().then_some(&matched),
        progress,
        cancel,
    )?;

    Ok(ImagePushResult {
        item_id: expected.item_id.clone(),
        item_name: expected.display_name.clone(),
        saved,
        unchanged,
        final_comparison: final_rows,
    })
}

/// `images.slots` の中での位置（`slot` は `images.slots` の要素そのもの）。
/// ラベルや src URL ではなく位置を鍵にする（同じラベル・URL の別スロットを取り違えないため）
fn slot_index(images: &ExpectedImages, slot: &ExpectedSlot) -> usize {
    images
        .slots
        .iter()
        .position(|s| std::ptr::eq(s, slot))
        .expect("slot は images.slots の要素")
}

/// スロット 1 つについて、現在値を照合し、違えば置き換える（未保存）。
/// 一致していて何もしなかったら、そのとき読んだ画像を `Some` で返す。置き換えたら `None`。
/// 保存の頻度と `cancel.check()` は呼び出し側ごとに違うため、ここには入れない。
/// `before_write` は差分があり置き換える前（最初の削除の前）に 1 回呼び、エラーなら何も触らずに返す
fn replace_if_different(
    page: &mut dyn ImagePage,
    fetcher: &dyn ImageFetcher,
    slot: &ExpectedSlot,
    name: &str,
    before_write: &dyn Fn() -> Result<()>,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<Option<Vec<CurrentImage>>> {
    progress(&tr!(
        "services.checking_images",
        name = name,
        label = slot.label()
    ));
    let (is_match, current) = slot_matches(page, fetcher, slot, cancel)?;
    if is_match {
        progress(&tr!(
            "services.images_match_the_source_files",
            name = name,
            label = slot.label()
        ));
        return Ok(Some(current));
    }
    before_write()?;
    replace_slot(page, slot, name, progress, cancel)?;
    Ok(None)
}

/// 最後の照合の行を作る。
/// - 保存したスロットがある（`unsaved_reads` が `None`）: 読み込み直し、全スロットを読み直して、1 つでも一致しなければ止める
/// - 何も保存していない（`Some`）: 最初の照合で一致を確かめた直後で書き込みは無いので、そのとき読んだ画像から行を作り直す
///   （画像の取得とロケールの切替をやり直さない）。`matched` に無いスロットは読み直す（黙って一致扱いにしない）
fn final_image_rows(
    page: &mut dyn ImagePage,
    fetcher: &dyn ImageFetcher,
    expected: &ExpectedItem,
    images: &ExpectedImages,
    unsaved_reads: Option<&HashMap<usize, Vec<CurrentImage>>>,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<Vec<ImageComparison>> {
    let name = &expected.display_name;
    let any_saved = unsaved_reads.is_none();
    let mut final_rows = Vec::new();
    if any_saved {
        progress(&tr!(
            "services.reloading_and_checking_all_languages",
            name = name
        ));
        page.reload(cancel)?;
    }
    let mut current_locale: Option<&str> = None;
    for (index, slot) in images.slots.iter().enumerate() {
        cancel.check()?;
        let cached = unsaved_reads.and_then(|reads| reads.get(&index));
        if let Some(current) = cached {
            final_rows.push(compare_slot(&expected.item_id, name, slot, current));
            continue;
        }
        if let Some(code) = slot.locale.as_deref()
            && current_locale != Some(code)
        {
            page.switch_locale(code, cancel)?;
            current_locale = Some(code);
        }
        let current = read_current(page, fetcher, slot.slot, cancel)?;
        let row = compare_slot(&expected.item_id, name, slot, &current);
        if any_saved && row.status != ComparisonStatus::Match {
            return Err(Error::Dashboard(tr!(
                "services.images_do_not_match_the_source",
                text = crate::images::describe(&row)
            )));
        }
        final_rows.push(row);
    }
    Ok(final_rows)
}

/// スロットを正本どおりに置き換える（未保存）。
/// 既存を末尾から 1 枚ずつ削除（毎回「枚数が 1 枚減る」を待つ）→ 正本を先頭から 1 枚ずつ追加
/// （毎回「枚数が 1 枚増える・alt の番号・エラー表示なし」を待つ）→ 保存前に枚数を照合する
fn replace_slot(
    page: &mut dyn ImagePage,
    slot: &ExpectedSlot,
    name: &str,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<()> {
    let current = page.read_images(slot.slot, cancel)?;
    progress(&tr!(
        "services.replacing_images",
        name = name,
        label = slot.label(),
        current = current.len(),
        expected = slot.files.len()
    ));
    for position in (0..current.len()).rev() {
        cancel.check()?;
        page.delete_image(slot.slot, position, cancel)?;
    }
    for file in &slot.files {
        cancel.check()?;
        page.upload_image(slot.slot, &file.path, cancel)?;
    }
    let now = page.read_images(slot.slot, cancel)?;
    if now.len() != slot.files.len() {
        return Err(Error::Dashboard(tr!(
            "services.the_image_count_does_not_match_before_saving",
            label = slot.label(),
            now = now.len(),
            expected = slot.files.len()
        )));
    }
    Ok(())
}

/// 保存後の照合（原本のハッシュが正本と順序まで一致すること）
fn verify_slot(
    page: &mut dyn ImagePage,
    fetcher: &dyn ImageFetcher,
    slot: &ExpectedSlot,
    phase: &str,
    cancel: &CancelToken,
) -> Result<()> {
    let current = read_current(page, fetcher, slot.slot, cancel)?;
    let row = compare_slot("", "", slot, &current);
    match row.status {
        ComparisonStatus::Match => Ok(()),
        _ => Err(Error::Dashboard(tr!(
            "services.the_images_do_not_match_the_source",
            text = crate::images::describe(&row),
            phase = phase
        ))),
    }
}

// ───────── 「プライバシー」タブ ─────────
//
// テキストの push・画像の push とは別の手順（別の保存）で、画面操作は [`PrivacyPage`] だけを受け取る。
// `PrivacyPage` に審査送信は無いので、この手順は型の上で審査送信を呼べない（画像と同じ保証）。

/// 「プライバシー」タブの書き換え結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyPushResult {
    pub item_id: String,
    pub item_name: String,
    /// 書き換えて下書き保存し、読み直して一致を確認した欄（差分がなければ空）
    pub updated: Vec<PrivacyField>,
    /// 最後に読み直して照合した結果
    pub final_comparison: PrivacyComparison,
}

/// 「プライバシー」タブの現在値を読む（読み取りのみ）。失敗はアイテム単位のエラーとして返し、他のアイテムは続ける
pub fn pull_privacy(
    page: &mut dyn PrivacyPage,
    expected: &ExpectedItem,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<PrivacySnapshot> {
    progress(&tr!(
        "services.opening_the_privacy_tab",
        display_name = expected.display_name
    ));
    let result = pull_privacy_core(page, expected, cancel);
    item_read_outcome(
        page,
        &expected.item_id,
        "プライバシー タブの読み出し失敗",
        result,
        progress,
        |error| PrivacySnapshot {
            item_id: expected.item_id.clone(),
            status_text: None,
            reading: None,
            error: Some(error),
        },
    )
}

fn pull_privacy_core(
    page: &mut dyn PrivacyPage,
    expected: &ExpectedItem,
    cancel: &CancelToken,
) -> Result<PrivacySnapshot> {
    let privacy = expected.privacy.clone().unwrap_or_default();
    page.open_privacy(&expected.item_id, cancel)?;
    let state = page.get_state(cancel)?;
    let reading = page.read_privacy(&privacy, cancel)?;
    Ok(PrivacySnapshot {
        item_id: expected.item_id.clone(),
        status_text: state.status_text,
        reading: Some(reading),
        error: None,
    })
}

/// 読み出して正本と比べる（読み取りのみ）
pub fn diff_privacy(
    page: &mut dyn PrivacyPage,
    expected: &ExpectedItem,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<(PrivacySnapshot, PrivacyComparison)> {
    let snapshot = pull_privacy(page, expected, progress, cancel)?;
    let row = compare_privacy(expected, &snapshot);
    Ok((snapshot, row))
}

/// 「プライバシー」タブの現在値と正本を比べる。アイテム全体の読み出し失敗は、全欄「未取得」＋エラー
pub fn compare_privacy(expected: &ExpectedItem, snapshot: &PrivacySnapshot) -> PrivacyComparison {
    let privacy = expected.privacy.clone().unwrap_or_default();
    let mut comparison = privacy::compare(
        &expected.item_id,
        &expected.display_name,
        &privacy,
        snapshot.reading.as_ref(),
    );
    comparison.error = snapshot.error.clone();
    comparison
}

/// 差分のある欄を書き換えて下書き保存し、読み直して照合する。
///
/// 順序: 編集画面（プライバシー タブ）を開く → 書き込み可否 → 現在値を読んで比較 → 画面に無い欄・設定に無い権限があれば
/// 何も書かずに止める → 差分のある欄だけ書き換え → 保存前に全欄を照合 → 書き込み可否 → 下書き保存 → 読み込み直して全欄を再照合。
/// どの段の失敗でも保存せず、そのアイテムの残りは行わない。失敗時はページのスナップショットを診断用に保存する
pub fn push_privacy(
    page: &mut dyn PrivacyPage,
    expected: &ExpectedItem,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<PrivacyPushResult> {
    let result = push_privacy_core(page, expected, progress, cancel);
    reported_push_failure(page, "push-privacy", &expected.item_id, result, progress)
}

fn push_privacy_core(
    page: &mut dyn PrivacyPage,
    expected: &ExpectedItem,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<PrivacyPushResult> {
    let name = &expected.display_name;
    let privacy = expected.privacy.clone().unwrap_or_default();
    progress(&tr!("services.opening_the_privacy_tab_2", name = name));
    page.open_privacy(&expected.item_id, cancel)?;
    // 最初の書き換えの前に書き込み可否を確かめる（審査待ちなどでは何も触らない）
    ensure_allowed(&page.get_state(cancel)?)?;

    progress(&tr!("services.checking_the_privacy_tab", name = name));
    let current = page.read_privacy(&privacy, cancel)?;
    let before = privacy::compare(&expected.item_id, name, &privacy, Some(&current));
    // 画面に無い欄・設定に無い権限・未対応の欄は、書き換えでは直せない。何も書かずに止める
    let blockers = before.blockers();
    if !blockers.is_empty() {
        return Err(Error::WriteBlocked(tr!(
            "services.the_privacy_tab_does_not_match_the_config",
            text = blockers.join(trs!("services.list_separator"))
        )));
    }
    let targets: Vec<PrivacyField> = before.different_fields().into_iter().cloned().collect();
    if targets.is_empty() {
        progress(&tr!(
            "services.the_privacy_tab_matches_the_source",
            name = name
        ));
        return Ok(PrivacyPushResult {
            item_id: expected.item_id.clone(),
            item_name: name.clone(),
            updated: Vec::new(),
            final_comparison: before,
        });
    }

    for field in &targets {
        cancel.check()?;
        progress(&tr!(
            "services.updating_the_privacy_field",
            display_name = field.display_name(),
            name = name
        ));
        write_privacy_field(page, &privacy, field, cancel)?;
    }

    // 保存前に、対象の全欄が正本どおりか確かめる（書き換えていない欄が動いていないかも含む）
    ensure_privacy_matches(
        &expected.item_id,
        name,
        &privacy,
        &page.read_privacy(&privacy, cancel)?,
        trs!("services.pre_save_check"),
    )?;

    // 保存の直前にも状態を確かめる
    ensure_allowed(&page.get_state(cancel)?)?;
    progress(&tr!(
        "services.saving_the_privacy_tab_as_draft",
        name = name
    ));
    page.save_draft(cancel)?;

    // 読み込み直して、保存された値を確かめる
    page.reload(cancel)?;
    let after = ensure_privacy_matches(
        &expected.item_id,
        name,
        &privacy,
        &page.read_privacy(&privacy, cancel)?,
        trs!("services.post_save_check"),
    )?;
    progress(&tr!(
        "services.the_privacy_tab_saved_reloaded_and_confirmed",
        name = name
    ));
    Ok(PrivacyPushResult {
        item_id: expected.item_id.clone(),
        item_name: name.clone(),
        updated: targets,
        final_comparison: after,
    })
}

/// 欄 1 つを書き換える（未保存）
fn write_privacy_field(
    page: &mut dyn PrivacyPage,
    privacy: &ExpectedPrivacy,
    field: &PrivacyField,
    cancel: &CancelToken,
) -> Result<()> {
    match field {
        PrivacyField::SinglePurpose | PrivacyField::Permission(_) => {
            let value = privacy.value_of(field).unwrap_or_default();
            page.write_privacy_text(field, &value, cancel)
        }
        PrivacyField::DataCollected => match &privacy.data_usage {
            Some(usage) => page.set_data_kinds(&usage.collected, cancel),
            None => Ok(()),
        },
        PrivacyField::Certify => page.check_certifications(cancel),
        PrivacyField::PolicyUrl => {
            let value = privacy.value_of(field).unwrap_or_default();
            page.write_policy_url(&value, cancel)
        }
        // 画面側が未対応の欄。比較の段階で止まるので、ここには来ない（来たら書かずに止める）
        PrivacyField::RemoteCodeUses | PrivacyField::RemoteCodeJustification => Err(
            Error::WriteBlocked(trs!("privacy.remote_code_is_not_supported").to_string()),
        ),
    }
}

/// 対象の全欄が正本と一致するか確かめて、比較結果を返す。一致しない欄があれば、その欄名を並べた `Dashboard` エラー。
/// `phase` は表示言語に合わせた照合の名前（呼び出し側で `trs!` で渡す）
fn ensure_privacy_matches(
    item_id: &str,
    name: &str,
    privacy: &ExpectedPrivacy,
    reading: &PrivacyReading,
    phase: &str,
) -> Result<PrivacyComparison> {
    let rows = privacy::compare(item_id, name, privacy, Some(reading));
    if rows.status() == ComparisonStatus::Match {
        return Ok(rows);
    }
    let bad: Vec<String> = rows
        .rows
        .iter()
        .filter(|r| r.status != ComparisonStatus::Match)
        .map(|r| r.field.display_name())
        .collect();
    Err(Error::Dashboard(tr!(
        "services.some_privacy_fields_do_not_match_the_source",
        text = bad.join(trs!("cli.name_separator")),
        phase = phase
    )))
}

// ── 「配布」タブ（公開設定）──

/// 公開設定の書き換え結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DistributionPushResult {
    pub item_id: String,
    pub item_name: String,
    /// 書き換えて下書き保存し、読み直して一致を確認したか（差分がなければ false）
    pub updated: bool,
}

/// 公開設定の現在値を読む（読み取りのみ）。失敗はアイテム単位のエラーとして返し、他のアイテムは続ける
pub fn pull_distribution(
    page: &mut dyn DistributionPage,
    expected: &ExpectedItem,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<DistributionSnapshot> {
    progress(&tr!(
        "services.opening_the_distribution_tab",
        display_name = expected.display_name
    ));
    let result = (|| {
        page.open_distribution(&expected.item_id, cancel)?;
        let state = page.get_state(cancel)?;
        Ok(DistributionSnapshot {
            item_id: expected.item_id.clone(),
            status_text: state.status_text,
            visibility: Some(page.read_visibility(cancel)?),
            error: None,
        })
    })();
    item_read_outcome(
        page,
        &expected.item_id,
        "配布タブの読み出し失敗",
        result,
        progress,
        |error| DistributionSnapshot {
            item_id: expected.item_id.clone(),
            status_text: None,
            visibility: None,
            error: Some(error),
        },
    )
}

/// 読み出して正本と比べる（読み取りのみ）。正本に公開設定が無ければ比較は None
pub fn diff_distribution(
    page: &mut dyn DistributionPage,
    expected: &ExpectedItem,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<(DistributionSnapshot, Option<VisibilityComparison>)> {
    let snapshot = pull_distribution(page, expected, progress, cancel)?;
    let row = visibility::compare(expected, Some(&snapshot));
    Ok((snapshot, row))
}

/// 公開設定が正本と違えば書き換えて下書き保存し、読み直して照合する。正本に公開設定が無ければ何も開かない。
///
/// 順序: 「配布」タブを開く → 今の値を読む（同じなら何もしない）→ 書き込み可否 → ラジオを切り替える（押せなければ止める）→
/// 保存前の照合 → 書き込み可否 → 下書き保存 → 読み込み直して照合。失敗時はページのスナップショットを診断用に保存する
pub fn push_distribution(
    page: &mut dyn DistributionPage,
    expected: &ExpectedItem,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<DistributionPushResult> {
    let result = push_distribution_core(page, expected, progress, cancel);
    reported_push_failure(
        page,
        "push-distribution",
        &expected.item_id,
        result,
        progress,
    )
}

fn push_distribution_core(
    page: &mut dyn DistributionPage,
    expected: &ExpectedItem,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<DistributionPushResult> {
    let name = &expected.display_name;
    let done = |updated| DistributionPushResult {
        item_id: expected.item_id.clone(),
        item_name: name.clone(),
        updated,
    };
    let Some(wanted) = expected.visibility else {
        return Ok(done(false));
    };
    progress(&tr!(
        "services.opening_the_distribution_tab",
        display_name = name
    ));
    page.open_distribution(&expected.item_id, cancel)?;
    if page.read_visibility(cancel)? == wanted {
        progress(&tr!("services.visibility_matches_the_source", name = name));
        return Ok(done(false));
    }

    ensure_allowed(&page.get_state(cancel)?)?;
    cancel.check()?;
    progress(&tr!(
        "services.updating_the_visibility",
        name = name,
        value = wanted.key()
    ));
    page.write_visibility(wanted, cancel)?;
    ensure_visibility_matches(page, wanted, trs!("services.pre_save_check"), cancel)?;

    ensure_allowed(&page.get_state(cancel)?)?;
    progress(&tr!("services.saving_the_visibility_as_draft", name = name));
    page.save_draft(cancel)?;

    page.reload(cancel)?;
    ensure_visibility_matches(page, wanted, trs!("services.post_save_check"), cancel)?;
    progress(&tr!(
        "services.visibility_saved_reloaded_and_confirmed",
        name = name
    ));
    Ok(done(true))
}

fn ensure_visibility_matches(
    page: &mut dyn DistributionPage,
    wanted: Visibility,
    phase: &str,
    cancel: &CancelToken,
) -> Result<()> {
    let current = page.read_visibility(cancel)?;
    if current == wanted {
        return Ok(());
    }
    Err(Error::Dashboard(tr!(
        "services.the_visibility_does_not_match_the_source",
        current = current.key(),
        expected = wanted.key(),
        phase = phase
    )))
}

// ── 新規作成 ──

/// 新しいアイテムにするパッケージ（中身の検査は呼び出し側で済ませる）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPackage {
    /// パッケージ（ZIP）の絶対パス
    pub path: PathBuf,
    /// 進捗に出す名前
    pub name: String,
    /// 一覧の行と突き合わせる名前（manifest の生の値と、解決した全ロケールの値）
    pub candidate_names: Vec<String>,
}

/// 作成したアイテム
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedItem {
    pub item_id: String,
    pub name: String,
}

/// パッケージから新しいアイテム（下書き）を作る。
///
/// 順序: 一覧を開いて全ページの行を読む → 同名の行と上限を確かめる → 追加ダイアログを開く → ファイルを設定する →
/// 新しいアイテムの編集画面へ移るのを待つ → 移らなければ一覧の増分で判定する。
/// ファイルを設定した後は取り消せないので、確かめられない失敗（中断を含む）はすべて `OutcomeUnknown` にする
pub fn create_item(
    page: &mut dyn CreatePage,
    package: &NewPackage,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<CreatedItem> {
    let result = create_item_core(page, package, progress, cancel);
    if let Err(e) = &result
        && (e.is_dashboard() || matches!(e, Error::OutcomeUnknown(_)))
        && *e != Error::LoginRequired
    {
        let shot = page.capture_diagnostics("create");
        log(
            &format!("create 失敗: {e}{}", log_shot_suffix(&shot)),
            LogLevel::Error,
        );
        if let Some(s) = shot {
            progress(&tr!(
                "services.saved_a_page_snapshot_of_the_failure",
                path = s
            ));
        }
    }
    result
}

fn create_item_core(
    page: &mut dyn CreatePage,
    package: &NewPackage,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<CreatedItem> {
    let name = &package.name;
    progress(trs!("create.reading_the_item_list"));
    page.open_list(cancel)?;
    let before = page.read_list(cancel)?;
    ensure_can_create(
        &before.rows,
        (before.used, before.limit),
        &package.candidate_names,
    )?;
    let known: BTreeSet<String> = before.rows.iter().map(|r| r.item_id.clone()).collect();

    page.prepare_upload(cancel)?;
    cancel.check()?;
    progress(&tr!("create.uploading_the_package", name = name));
    // 設定すると取り消せないので、直前に画面を照合し直す（ここまでの失敗は「作られていない」）
    page.check_upload_target(cancel)?;
    // ここから先は取り消せない。設定の呼び出しが失敗しても、届いていたかもしれないので結果を確かめる
    let upload_error = page.upload(&package.path, cancel).err();
    let item_id = confirm_created(page, &known, upload_error.as_ref(), progress, cancel)?;
    log(&format!("アイテムを作成: {item_id}"), LogLevel::Info);
    Ok(CreatedItem {
        item_id,
        name: name.clone(),
    })
}

/// ファイルを設定した後、できたアイテムの ID を確かめる
fn confirm_created(
    page: &mut dyn CreatePage,
    known: &BTreeSet<String>,
    upload_error: Option<&Error>,
    progress: &Progress<'_>,
    cancel: &CancelToken,
) -> Result<String> {
    let unknown = |detail: String| {
        Error::OutcomeUnknown(tr!(
            "create.the_result_is_unknown",
            detail = redact(&detail)
        ))
    };
    let rejection = match page.wait_for_new_item(known, cancel) {
        Ok(UploadOutcome::Created(item_id)) => return Ok(item_id),
        Ok(UploadOutcome::Rejected(message)) => Some(message),
        Ok(UploadOutcome::TimedOut) => None,
        Err(e) => return Err(unknown(e.message())),
    };

    // 画面が移らなかった。一覧を開き直して増えた ID を見る
    progress(trs!("create.checking_the_item_list_again"));
    let after = page
        .open_list(cancel)
        .and_then(|_| page.read_list(cancel))
        .map_err(|e| unknown(e.message()))?;
    match judge_new_items(known, &after.rows) {
        NewItem::One(item_id) => Ok(item_id),
        // 「作られなかった」と言い切るのは、拒否の表示を確認できたときだけ（表示が無ければ遅れて作られうる）
        NewItem::NotCreated => Err(match rejection {
            Some(detail) => Error::Dashboard(tr!(
                "create.the_item_was_not_created",
                detail = redact(&detail)
            )),
            None => unknown(
                upload_error
                    .map_or_else(|| tr!("create.no_upload_error_was_shown"), Error::message),
            ),
        }),
        NewItem::Ambiguous(count) => Err(unknown(tr!(
            "create.several_new_items_appeared",
            count = count
        ))),
    }
}
