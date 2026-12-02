//! ダッシュボードの画像 URL から、原本を取りに行く接続先を作る（`images::fetch::original_target`）。
//!
//! 接続先は https の `*.googleusercontent.com` だけで、末尾のサイズ指定は `=s0`（原寸）にそろえる。
//! 実際の取得（WinHTTP）は行わない（通信は net_winhttp.rs）。

use edictora::Error;
use edictora::images::fetch::original_target;
use edictora::net::winhttp::HttpTarget;

fn target(host: &str, path: &str) -> HttpTarget {
    HttpTarget {
        secure: true,
        host: host.to_string(),
        port: 443,
        path: path.to_string(),
    }
}

/// 取得を断る理由の文言（`src` は表示用に省略したもの）
fn refused(src: &str) -> String {
    format!("この画像 URL は取得しません（https の *.googleusercontent.com だけ許可）: {src}")
}

fn refusal(src: &str) -> String {
    match original_target(src) {
        Err(Error::Dashboard(message)) => message,
        other => panic!("取得を断るはずでした: {other:?}"),
    }
}

// ───────── 取りに行く URL ─────────

#[test]
fn サイズ指定のある縮小版は原寸の指定にそろえる() {
    assert_eq!(
        original_target("https://lh3.googleusercontent.com/a/ABC123=s160-c").unwrap(),
        target("lh3.googleusercontent.com", "/a/ABC123=s0")
    );
}

#[test]
fn 原寸の指定のあるurlはそのまま() {
    assert_eq!(
        original_target("https://lh3.googleusercontent.com/a/ABC123=s0").unwrap(),
        target("lh3.googleusercontent.com", "/a/ABC123=s0")
    );
}

#[test]
fn サイズ指定の無いurlには原寸の指定を足す() {
    assert_eq!(
        original_target("https://lh3.googleusercontent.com/a/ABC123").unwrap(),
        target("lh3.googleusercontent.com", "/a/ABC123=s0")
    );
}

#[test]
fn 最後の区切りより前の等号はサイズ指定として外さない() {
    assert_eq!(
        original_target("https://lh3.googleusercontent.com/a=b/ABC123").unwrap(),
        target("lh3.googleusercontent.com", "/a=b/ABC123=s0")
    );
}

#[test]
fn ドメイン自体も許す() {
    assert_eq!(
        original_target("https://googleusercontent.com/ABC123=s64").unwrap(),
        target("googleusercontent.com", "/ABC123=s0")
    );
}

#[test]
fn ホスト名の大文字小文字は区別しない() {
    assert_eq!(
        original_target("https://LH3.GoogleUserContent.com/ABC123=s64").unwrap(),
        target("lh3.googleusercontent.com", "/ABC123=s0")
    );
}

#[test]
fn 前後の空白は取り除く() {
    assert_eq!(
        original_target("  https://lh3.googleusercontent.com/ABC123=s64\n").unwrap(),
        target("lh3.googleusercontent.com", "/ABC123=s0")
    );
}

// ───────── 取りに行かない URL ─────────

#[test]
fn 平文のhttpは断る() {
    let src = "http://lh3.googleusercontent.com/ABC123=s64";
    assert_eq!(refusal(src), refused(src));
}

#[test]
fn 別のホストは断る() {
    let src = "https://example.com/ABC123=s64";
    assert_eq!(refusal(src), refused(src));
}

#[test]
fn ドメイン名が末尾だけ似ているホストは断る() {
    let src = "https://evilgoogleusercontent.com/ABC123=s64";
    assert_eq!(refusal(src), refused(src));
}

#[test]
fn ドメイン名を先頭に持つ別のホストは断る() {
    let src = "https://googleusercontent.com.evil.example/ABC123=s64";
    assert_eq!(refusal(src), refused(src));
}

#[test]
fn クエリがあれば断る() {
    let src = "https://lh3.googleusercontent.com/ABC123=s64?x=1";
    assert_eq!(refusal(src), refused(src));
}

#[test]
fn フラグメントがあれば断る() {
    let src = "https://lh3.googleusercontent.com/ABC123=s64#top";
    assert_eq!(refusal(src), refused(src));
}

#[test]
fn 利用者情報があれば断る() {
    let src = "https://user@lh3.googleusercontent.com/ABC123=s64";
    assert_eq!(refusal(src), refused(src));
}

#[test]
fn ポートの指定があれば断る() {
    let src = "https://lh3.googleusercontent.com:8443/ABC123=s64";
    assert_eq!(refusal(src), refused(src));
}

#[test]
fn urlでない文字列は断る() {
    assert_eq!(refusal("not a url"), refused("not a url"));
}

#[test]
fn ホストの無い相対パスは断る() {
    assert_eq!(refusal("/a/ABC123=s64"), refused("/a/ABC123=s64"));
}

#[test]
fn 断る理由に出すurlは60文字までで省略する() {
    // 61 文字目以降を「...」にする（URL が長くても、エラー文を読める長さにする）
    let src = format!("https://example.com/{}", "a".repeat(60));
    let shown: String = src.chars().take(60).collect();
    assert_eq!(refusal(&src), refused(&format!("{shown}...")));
}

#[test]
fn 断る理由に出すurlがちょうど60文字なら省略しない() {
    let src = format!("https://example.com/{}", "a".repeat(40));
    assert_eq!(src.chars().count(), 60);
    assert_eq!(refusal(&src), refused(&src));
}
