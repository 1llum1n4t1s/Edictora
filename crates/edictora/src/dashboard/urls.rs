//! デベロッパー ダッシュボードの URL を組み立て・解釈する（C# の `DashboardUrls`）。
//!
//! publisherId はログイン後の URL（/webstore/devconsole/<publisherId>）から実行時に取得する。
//! コード・設定・ログには書かない（ログは `logging::redact` で伏せる）。

use std::sync::LazyLock;

use regex::Regex;

use crate::config::is_valid_item_id;
use crate::util::{escape_data_string, parse_absolute_url};

/// ダッシュボードのホスト
pub const HOST: &str = "chrome.google.com";

/// ダッシュボードの入口（ログイン済みなら publisherId 付きの URL へ移る）
pub const ROOT: &str = "https://chrome.google.com/webstore/devconsole/";

/// 設定の `googleAccount`（CWS で使う Google アカウントのメールアドレス）の形式か。
/// 前後の空白は許さない（呼び出し側で trim 済みの値を渡す）。到達可否までは確かめない
pub fn is_valid_account_email(value: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[A-Za-z0-9._%+'\-]+@[A-Za-z0-9\-]+(?:\.[A-Za-z0-9\-]+)+$")
            .expect("固定の正規表現")
    });
    RE.is_match(value)
}

/// URL に `authuser=<メール>`（URL エンコード）を付ける。アカウントが None なら元の URL のまま。
/// 既にクエリがあれば `&` で足す。フラグメントは考慮しない（ダッシュボードの URL には付かない）
pub fn with_authuser(url: &str, account: Option<&str>) -> String {
    match account {
        None => url.to_string(),
        Some(email) => {
            let separator = if url.contains('?') { '&' } else { '?' };
            format!("{url}{separator}authuser={}", escape_data_string(email))
        }
    }
}

/// ダッシュボードの入口の URL。アカウントを指定すると、複数の Google アカウントにログイン中でも、
/// 既定のアカウントではなく指定のアカウントで開く
pub fn root_url(account: Option<&str>) -> String {
    with_authuser(ROOT, account)
}

/// 画面上のアカウントと設定のアカウントの照合結果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountCheck {
    /// 一致（大文字小文字は区別しない）
    Match,
    /// 別のアカウントで開いている
    Mismatch,
    /// アカウント ボタンの名前が見つからない・読めない
    NotFound,
}

/// アカウント ボタンの名前「Google アカウント: <氏名> (<メール>)」/「Google Account: <氏名> (<メール>)」から
/// メールアドレスを取り出す（`logging::redact_account` が伏せるのと同じ形）。テキストのスナップショット全体を渡せる
pub fn extract_account_email(text: &str) -> Option<String> {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)Google (?:アカウント|Account)\s*[:：]\s*[^()（）\n]*?[(（]\s*([^\s()（）,]+@[^\s()（）,]+?)\s*[)）]",
        )
        .expect("固定の正規表現")
    });
    RE.captures(text).map(|c| c[1].to_string())
}

/// 画面のテキスト（スナップショット）のアカウントが、設定のアカウントと同じか照合する
pub fn check_account(expected: &str, snapshot: &str) -> AccountCheck {
    match extract_account_email(snapshot) {
        None => AccountCheck::NotFound,
        Some(actual) if actual.eq_ignore_ascii_case(expected.trim()) => AccountCheck::Match,
        Some(_) => AccountCheck::Mismatch,
    }
}

/// URL から publisherId を取り出す。ダッシュボードの URL でなければ None
pub fn try_parse_publisher_id(url: Option<&str>) -> Option<String> {
    let u = parse_absolute_url(url?)?;
    if u.scheme != "https" || !u.host.eq_ignore_ascii_case(HOST) {
        return None;
    }
    let segments: Vec<&str> = u.path.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() < 3 {
        return None;
    }
    if !segments[0].eq_ignore_ascii_case("webstore")
        || !segments[1].eq_ignore_ascii_case("devconsole")
    {
        return None;
    }
    let candidate = segments[2];
    // publisherId は英数字とハイフンからなる識別子（GUID 形式）。それ以外の文字は受け付けない。
    let len = candidate.chars().count();
    if !(8..=64).contains(&len)
        || !candidate
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return None;
    }
    Some(candidate.to_string())
}

/// Google のログイン画面か
pub fn is_login_page(url: Option<&str>) -> bool {
    url.and_then(parse_absolute_url)
        .is_some_and(|u| u.host.eq_ignore_ascii_case("accounts.google.com"))
}

/// アイテムの編集画面（ストアの掲載情報）の URL
pub fn edit_url(publisher_id: &str, item_id: &str) -> String {
    debug_assert!(!publisher_id.trim().is_empty() && !item_id.trim().is_empty());
    format!(
        "{ROOT}{}/{}/edit",
        escape_data_string(publisher_id),
        escape_data_string(item_id)
    )
}

/// アイテムの「プライバシー」タブの URL（編集画面の `/privacy`。2026-11-18 の実画面で確認）
pub fn privacy_url(publisher_id: &str, item_id: &str) -> String {
    format!("{}/privacy", edit_url(publisher_id, item_id))
}

/// URL がそのアイテムの「プライバシー」タブか（publisherId は問わない）
pub fn is_privacy_page_of(url: Option<&str>, item_id: &str) -> bool {
    if try_parse_publisher_id(url).is_none() {
        return false;
    }
    let Some(u) = url.and_then(parse_absolute_url) else {
        return false;
    };
    let path = u.path.trim_end_matches('/').to_lowercase();
    path.ends_with(&format!("/{}/edit/privacy", item_id.to_lowercase()))
}

/// URL がそのアイテムの編集画面か（publisherId は問わない）
pub fn is_edit_page_of(url: Option<&str>, item_id: &str) -> bool {
    if try_parse_publisher_id(url).is_none() {
        return false;
    }
    let Some(u) = url.and_then(parse_absolute_url) else {
        return false;
    };
    let path = u.path.trim_end_matches('/').to_lowercase();
    path.ends_with(&format!("/{}/edit", item_id.to_lowercase()))
}

/// アイテムの「配布」タブの URL（編集画面の `/distribution`。2026-12-21 の実画面で確認）
pub fn distribution_url(publisher_id: &str, item_id: &str) -> String {
    format!("{}/distribution", edit_url(publisher_id, item_id))
}

/// URL がそのアイテムの「配布」タブか（publisherId は問わない）
pub fn is_distribution_page_of(url: Option<&str>, item_id: &str) -> bool {
    if try_parse_publisher_id(url).is_none() {
        return false;
    }
    let Some(u) = url.and_then(parse_absolute_url) else {
        return false;
    };
    let path = u.path.trim_end_matches('/').to_lowercase();
    path.ends_with(&format!("/{}/edit/distribution", item_id.to_lowercase()))
}

/// アイテムの一覧（`devconsole/<publisherId>`）の URL
pub fn list_url(publisher_id: &str) -> String {
    debug_assert!(!publisher_id.trim().is_empty());
    format!("{ROOT}{}", escape_data_string(publisher_id))
}

/// URL がアイテムの一覧そのものか（publisherId より下の階層が無い）
pub fn is_list_page(url: Option<&str>) -> bool {
    try_parse_publisher_id(url).is_some()
        && url
            .and_then(parse_absolute_url)
            .is_some_and(|u| u.path.split('/').filter(|s| !s.is_empty()).count() == 3)
}

/// 編集画面の URL（`devconsole/<publisherId>/<アイテム ID>/edit`）のアイテム ID。それ以外の URL は None
pub fn edit_page_item_id(url: Option<&str>) -> Option<String> {
    try_parse_publisher_id(url)?;
    let u = parse_absolute_url(url?)?;
    match u
        .path
        .split('/')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .as_slice()
    {
        [_, _, _, id, edit] if edit.eq_ignore_ascii_case("edit") && is_valid_item_id(id) => {
            Some((*id).to_string())
        }
        _ => None,
    }
}
