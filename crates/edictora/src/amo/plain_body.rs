//! `description`・`privacy_policy` の平文と、AMO の表現との変換（純粋関数）。
//!
//! AMO はこの 2 欄を Markdown として解釈し、読み出しでは URL を `<a href="<外部リンクの中継>/…" rel="nofollow">URL</a>`
//! にして返す。正本はただの平文なので、送るときは Markdown に整形されないよう記号をエスケープし
//! （[`encode_plain_body`]）、読み戻しは AMO の自動リンクと文字参照だけを平文へ戻す（[`read_amo_plain_body`]）。
//! `name`・`summary`・URL・キャプションには使わない。
//!
//! 判定は、実績のある `vava` の `update-amo-listing.mjs`（`encodePlainBody`）と `amo-verification.mjs`
//! （`readAmoPlainBody`）に合わせる。JS の `\s` は [`is_js_whitespace`]、`\d` と `/i` は ASCII だけ。
//! URL の成否（JS の `new URL()`）は、依存クレートを足さずに、WHATWG が通すもののうち主な形だけを通す
//! （[`is_http_url`]）。

use std::net::Ipv6Addr;

use crate::config::section::{is_js_whitespace, normalize_new_lines};

/// Markdown の記号（AMO に整形させないため backslash を前置する）。AMO は `&gt;` を Markdown の処理前に
/// 戻すので、`>` も含める
const MARKDOWN_PUNCTUATION: &str = "\\`*_{}[]()#+.!>-";

/// AMO の外部リンクの中継（本番の `get_outgoing_url()` が返す接頭辞）
const OUTGOING_PREFIXES: [&str; 2] = [
    "https://outgoing.prod.mozaws.net/v1/",
    "https://prod.outgoing.prod.webservices.mozgcp.net/v1/",
];

/// 平文の比較・送信の前の正規化（改行を `\n` に寄せ、前後の空白（JS の `trim()` 相当）を落とす）
pub fn normalize_body(text: &str) -> String {
    normalize_new_lines(text)
        .trim_matches(is_js_whitespace)
        .to_string()
}

// ───────── 送信 ─────────

/// 平文を、AMO で同じ文字のまま表示される Markdown にする。backtick で囲んだ URL だけは明示リンクにする
/// （自動リンクが直後の日本語や backtick まで URL に取り込むのを防ぐ）
pub fn encode_plain_body(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    let (mut written, mut searched) = (0, 0);
    while let Some(found) = value[searched..].find('`') {
        let start = searched + found;
        let Some((url, end)) = inline_url(value, start) else {
            searched = start + 1;
            continue;
        };
        // URL として読めないものも、この区間は使い切る（閉じの backtick から次を探し始めない）
        searched = end;
        if is_http_url(url) {
            push_text(&mut result, &value[written..start]);
            push_link(&mut result, url);
            written = end;
        }
    }
    push_text(&mut result, &value[written..]);
    result
}

/// `start` の backtick から始まる「backtick で囲んだ URL」。URL と、閉じの backtick の次の位置
fn inline_url(value: &str, start: usize) -> Option<(&str, usize)> {
    if value[..start].ends_with(['\\', '`']) {
        return None;
    }
    let rest = &value[start + 1..];
    let host = rest
        .strip_prefix("https://")
        .or_else(|| rest.strip_prefix("http://"))?;
    let stop = host.find(|c: char| is_js_whitespace(c) || "`<>\\\"'".contains(c))?;
    let tail = host[stop..].strip_prefix('`')?;
    if stop == 0 || tail.starts_with('`') {
        return None;
    }
    let length = rest.len() - host.len() + stop;
    Some((&rest[..length], start + length + 2))
}

fn push_html(out: &mut String, c: char) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        _ => out.push(c),
    }
}

fn push_text(out: &mut String, text: &str) {
    for c in text.chars() {
        if MARKDOWN_PUNCTUATION.contains(c) {
            out.push('\\');
        }
        push_html(out, c);
    }
}

/// `` `[URL](URL)` ``（backtick は文字として残す）
fn push_link(out: &mut String, url: &str) {
    out.push_str("\\`[");
    push_text(out, url);
    out.push_str("](");
    for c in url.chars() {
        if matches!(c, '\\' | '(' | ')') {
            out.push('\\');
        }
        push_html(out, c);
    }
    out.push_str(")\\`");
}

// ───────── 読み戻し ─────────

/// AMO の読み出し値を平文に戻す。戻せない（AMO の自動リンク以外の HTML・表示と違う行き先・
/// 解釈が定まらない文字参照がある）ときは None
pub fn read_amo_plain_body(value: &str) -> Option<String> {
    let normalized = normalize_body(value);
    let mut rest = normalized.as_str();
    let mut result = String::with_capacity(rest.len());
    // タグの一括除去はしない。送信側は HTML をエスケープするので、AMO の自動リンクだけを許す
    while let Some(start) = rest.find('<') {
        result.push_str(&decode_html_references(&rest[..start])?);
        let (attributes, label, length) = match_link(&rest[start..])?;
        let href = read_href(attributes)?;
        let label = decode_html_references(label)?;
        if !same_link_destination(href.as_deref(), &label) {
            return None;
        }
        result.push_str(&label);
        rest = &rest[start + length..];
    }
    result.push_str(&decode_html_references(rest)?);
    Some(result)
}

/// HTML の文字参照を 1 回だけ復号する（復号した結果は再解釈しない）。HTML はセミコロンの無い名前や
/// 不正な番号も表示で変換するので、参照に見えるのに解釈できないものがあれば None
fn decode_html_references(value: &str) -> Option<String> {
    let mut result = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find('&') {
        result.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        if let Some((decoded, length)) = html_reference(after) {
            result.push(decoded?);
            rest = &after[length..];
        } else if after.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '#') {
            return None;
        } else {
            result.push('&');
            rest = after;
        }
    }
    result.push_str(rest);
    Some(result)
}

/// `&` の直後が参照の形なら、(文字。表示できない番号は None, 読んだ長さ)
fn html_reference(after: &str) -> Option<(Option<char>, usize)> {
    let end = after.find(';')?;
    let name = &after[..end];
    let decoded = match name {
        "amp" | "AMP" => Some('&'),
        "lt" | "LT" => Some('<'),
        "gt" | "GT" => Some('>'),
        "quot" | "QUOT" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let number = name.strip_prefix('#')?;
            let (digits, radix) = match number.strip_prefix(['x', 'X']) {
                Some(hex) => (hex, 16),
                None => (number, 10),
            };
            if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
                return None;
            }
            // 桁あふれは不正な番号
            u32::from_str_radix(digits, radix)
                .ok()
                .and_then(displayable_char)
        }
    };
    Some((decoded, end + 1))
}

/// 数値参照で書いてそのまま表示される文字（サロゲート・制御文字・非文字は None）
fn displayable_char(point: u32) -> Option<char> {
    let invalid = point == 0
        || (point < 0x20 && !matches!(point, 9 | 10 | 13))
        || (0x7F..=0x9F).contains(&point)
        || (0xFDD0..=0xFDEF).contains(&point)
        || matches!(point % 0x10000, 0xFFFE | 0xFFFF);
    char::from_u32(point).filter(|_| !invalid)
}

/// 先頭の `<a …>ラベル</a>`。(属性の部分, ラベル, 全体の長さ)
fn match_link(text: &str) -> Option<(&str, &str, usize)> {
    let after_name = text.strip_prefix("<a")?;
    let attributes = after_name.trim_start_matches(is_js_whitespace);
    if attributes.len() == after_name.len() {
        return None;
    }
    let end = attributes.find(['<', '>'])?;
    let label = attributes[end..].strip_prefix('>')?;
    let label_end = label.find(['<', '>'])?;
    let rest = label[label_end..].strip_prefix("</a>")?;
    Some((
        &attributes[..end],
        &label[..label_end],
        text.len() - rest.len(),
    ))
}

/// リンクの属性を読み、`href`（無ければ中身が None）を返す。`href` と `rel="nofollow"` 以外があれば None
fn read_href(attributes: &str) -> Option<Option<String>> {
    let (mut href, mut rel) = (None, None);
    let mut rest = attributes;
    while !rest.is_empty() {
        let text = rest.trim_start_matches(is_js_whitespace);
        let name_end = text
            .find(|c: char| !c.is_ascii_lowercase())
            .unwrap_or(text.len());
        let (name, text) = text.split_at(name_end);
        let slot = match name {
            "href" => &mut href,
            "rel" => &mut rel,
            _ => return None,
        };
        let text = text
            .trim_start_matches(is_js_whitespace)
            .strip_prefix('=')?
            .trim_start_matches(is_js_whitespace);
        let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, after) = text[1..].split_once(quote)?;
        rest = after.trim_start_matches(is_js_whitespace);
        // 属性の後は、空白か終わり
        if slot.is_some() || (!after.is_empty() && rest.len() == after.len()) {
            return None;
        }
        *slot = Some(decode_html_references(value)?);
    }
    rel.is_none_or(|r| r == "nofollow").then_some(href)
}

/// リンクの行き先が、表示している文字列そのもの（直接か、AMO の中継経由）か
fn same_link_destination(href: Option<&str>, label: &str) -> bool {
    let unusable = |c: char| is_js_whitespace(c) || matches!(c, '<' | '>' | '\0'..='\x1f' | '\x7f');
    if label.is_empty() || label.contains(unusable) {
        return false;
    }
    let destination = if label.starts_with("http://") || label.starts_with("https://") {
        label.to_string()
    } else if is_bare_domain_link(label) {
        format!("http://{label}")
    } else {
        return false;
    };
    let Some(href) = href else { return false };
    is_http_url(&destination)
        && (href == destination
            || outgoing_target(href).and_then(percent_decode).as_deref()
                == Some(destination.as_str()))
}

/// AMO が自動リンクで `http://` を補う、ASCII の裸のドメイン（利用者情報・ポートは含めない）
fn is_bare_domain_link(label: &str) -> bool {
    let host = label.split(['/', '?', '#']).next().unwrap_or_default();
    let parts: Vec<&str> = host.split('.').collect();
    let is_part = |part: &str| {
        part.len() <= 63
            && part.starts_with(|c: char| c.is_ascii_alphanumeric())
            && part.ends_with(|c: char| c.is_ascii_alphanumeric())
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    host.len() <= 253
        && parts.len() >= 2
        && !label.contains('\\')
        && parts.iter().all(|part| is_part(part))
        && parts
            .last()
            .is_some_and(|last| last.starts_with(|c: char| c.is_ascii_alphabetic()))
}

/// 中継の URL に内包された行き先（パーセント符号化のまま）
fn outgoing_target(href: &str) -> Option<&str> {
    let rest = OUTGOING_PREFIXES
        .iter()
        .find_map(|prefix| href.strip_prefix(prefix))?;
    let (hash, target) = rest.split_once('/')?;
    let is_hash = hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let one_line = !target.contains(['\n', '\r', '\u{2028}', '\u{2029}']);
    (is_hash && !target.is_empty() && one_line).then_some(target)
}

/// JS の `decodeURIComponent` 相当。不正な `%` と不正な UTF-8 は None
fn percent_decode(text: &str) -> Option<String> {
    let mut parts = text.split('%');
    let mut bytes = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        let hex = part
            .get(..2)
            .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))?;
        bytes.push(u8::from_str_radix(hex, 16).ok()?);
        bytes.extend_from_slice(&part.as_bytes()[2..]);
    }
    String::from_utf8(bytes).ok()
}

// ───────── URL の成否 ─────────

/// `http://`・`https://` の URL を JS の `new URL()` が受け付けるか（WHATWG の規則。非 ASCII のホストは
/// 不可視の文字の除去と、全角英数記号・句点の置き換えだけを行い、IDNA の残りの検査（`xn--` の中身を含む）はしない）
fn is_http_url(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    let authority = rest
        .trim_start_matches(['/', '\\'])
        .split(['/', '\\', '?', '#'])
        .next()
        .unwrap_or_default();
    let host_port = authority.rsplit('@').next().unwrap_or_default();
    // IPv6 リテラルの中の `:` はポートの区切りではない
    let after_address = host_port.find(']').map_or(0, |i| i + 1);
    let (host, port) = match host_port[after_address..].find(':') {
        Some(i) => (
            &host_port[..after_address + i],
            &host_port[after_address + i + 1..],
        ),
        None => (host_port, ""),
    };
    let port_ok = port.is_empty()
        || (port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok());
    port_ok && is_url_host(host)
}

fn is_url_host(host: &str) -> bool {
    if let Some(address) = host.strip_prefix('[') {
        return address
            .strip_suffix(']')
            .is_some_and(|a| a.parse::<Ipv6Addr>().is_ok());
    }
    let Some(domain) = percent_decode(host) else {
        return false;
    };
    // IDNA は不可視の文字（ソフトハイフン・ゼロ幅空白など）を取り除いてから解釈する
    let domain: String = domain
        .chars()
        .filter(|c| !matches!(c, '\u{ad}' | '\u{200b}' | '\u{2060}' | '\u{feff}'))
        .map(to_ascii_form)
        .collect();
    let forbidden = |c: char| {
        c.is_control() || c.is_whitespace() || c == '\u{fffd}' || " #%/:<>?@[\\]^|".contains(c)
    };
    if domain.is_empty() || domain.contains(forbidden) {
        return false;
    }
    // 末尾が数値のホストは IPv4 として解釈される
    let name = domain.strip_suffix('.').unwrap_or(&domain);
    let last = name.rsplit('.').next().unwrap_or_default();
    let hex = last.strip_prefix("0x").or_else(|| last.strip_prefix("0X"));
    let numeric = (!last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()))
        || hex.is_some_and(|h| h.bytes().all(|b| b.is_ascii_hexdigit()));
    !numeric || is_ipv4(name)
}

/// IDNA の写像のうち、ホストの判定に効くもの（全角英数記号と句点）
fn to_ascii_form(c: char) -> char {
    match c {
        '\u{3002}' | '\u{ff61}' => '.',
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(u32::from(c) - 0xFEE0).unwrap_or(c),
        _ => c,
    }
}

/// WHATWG の IPv4（4 組まで。最後の組が残りの桁をまとめて表せる）
fn is_ipv4(name: &str) -> bool {
    let Some(numbers) = name.split('.').map(ipv4_number).collect::<Option<Vec<_>>>() else {
        return false;
    };
    let Some((last, head)) = numbers.split_last() else {
        return false;
    };
    head.len() < 4 && head.iter().all(|n| *n <= 255) && *last < 1 << (8 * (4 - head.len()))
}

/// IPv4 の 1 組（`0x` は 16 進、先頭の `0` は 8 進）
fn ipv4_number(part: &str) -> Option<u64> {
    let (digits, radix) =
        if let Some(hex) = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
            (hex, 16)
        } else if part.len() > 1 && part.starts_with('0') {
            (&part[1..], 8)
        } else if part.is_empty() {
            return None;
        } else {
            (part, 10)
        };
    if !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    if digits.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(digits, radix).ok()
}

/// 期待値は、移植元の JS（`encodePlainBody`・`readAmoPlainBody`）の出力と同じ
#[cfg(test)]
mod tests {
    use super::*;

    fn read(value: &str) -> Option<String> {
        read_amo_plain_body(value)
    }

    #[test]
    fn 記号はbackslashで守りbacktickのurlだけを明示リンクにする() {
        assert_eq!(
            encode_plain_body("- a_b (c) > <d> & `https://example.com/a(1)`。"),
            "\\- a\\_b \\(c\\) \\&gt; &lt;d\\&gt; &amp; \
             \\`[https://example\\.com/a\\(1\\)](https://example.com/a\\(1\\))\\`。"
        );
    }

    #[test]
    fn 文字参照は1回だけ復号し解釈が定まらないものは戻さない() {
        assert_eq!(
            read("&amp;amp; &LT;&gt;&quot;&apos;&#39;&#x3042; a & b &;").as_deref(),
            Some("&amp; <>\"''あ a & b &;")
        );
        for broken in [
            "&copy;",
            "&amp",
            "&APOS;",
            "&#x;",
            "&#1a;",
            "&#0;",
            "&#128;",
            "&#xD800;",
            "&#xFFFE;",
            "&#x110000;",
            "&#99999999999;",
        ] {
            assert_eq!(read(broken), None, "{broken}");
        }
    }

    #[test]
    fn amoの自動リンクだけを表示の文字列に戻す() {
        let hash = "0a".repeat(32);
        let bounce = format!("{}{hash}/", OUTGOING_PREFIXES[1]);
        let linked = format!(
            r#"see <a href="{bounce}https%3A//example.com/%25E3" rel="nofollow">https://example.com/%E3</a>."#
        );
        assert_eq!(
            read(&linked).as_deref(),
            Some("see https://example.com/%E3.")
        );
        assert_eq!(
            read("<a rel='nofollow' href='http://example.com/p'>example.com/p</a>").as_deref(),
            Some("example.com/p")
        );
    }

    #[test]
    fn 属性や行き先が違うリンクと他のhtmlは戻さない() {
        let hash = "0a".repeat(32);
        let bounce = format!("{}{hash}/", OUTGOING_PREFIXES[0]);
        let upper = format!("{}{}/", OUTGOING_PREFIXES[0], "0A".repeat(32));
        let link = |attributes: &str| format!("<a {attributes}>https://example.com/</a>");
        let ok = format!(r#"href="{bounce}https%3A//example.com/""#);
        assert!(read(&link(&ok)).is_some());
        for attributes in [
            r#"href="https://other.example/""#.to_string(),
            format!(r#"href="{bounce}https%3A//other.example/""#),
            format!(r#"href="{upper}https%3A//example.com/""#),
            format!(r#"href="{bounce}https%3A//example.com/%zz""#),
            format!(r#"{ok} rel="noopener""#),
            format!(r#"{ok} class="a""#),
            format!("{ok} {ok}"),
            format!(r#"{ok}rel="nofollow""#),
            "href=https://example.com/".to_string(),
            r#"rel="nofollow""#.to_string(),
        ] {
            assert_eq!(read(&link(&attributes)), None, "{attributes}");
        }
        for html in [
            "<p>text</p>",
            "a < b",
            r#"<a href="https://localhost">localhost</a>"#,
            r#"<a href="http://a.1b">a.1b</a>"#,
            r#"<a href="http://example.com">example.com:80</a>"#,
            r#"<a href="https://example.com/ x">https://example.com/ x</a>"#,
        ] {
            assert_eq!(read(html), None, "{html}");
        }
    }

    #[test]
    fn urlとして読めるものだけをリンクにする() {
        let links = |url: &str| encode_plain_body(&format!("`{url}`")).starts_with("\\`[");
        for url in [
            "https://example.com:443/p",
            "https://*.example.com/*",
            "http://日本.jp/パス",
            "https://[::1]:8/",
            "https://u@example.com/",
            "https:///80",
            "https://0x7f.0.0.010",
            "https://１.２.３.４。",
        ] {
            assert!(links(url), "{url}");
        }
        for url in [
            "https://?x",
            "https://u@/",
            "https://example.com:65536/",
            "https://exa%20mple.com/",
            "https://a％b/",
            "https://[zz]/",
            "https://1.2.3.4.5/",
            "https://999.1.1.1/",
            "https://09.1/",
            "https://4294967296/",
            "https://a.0x100000000000000000/",
        ] {
            assert!(!links(url), "{url}");
        }
    }
}
