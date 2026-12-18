//! 行単位の簡易差分（LCS）。CLI の diff 表示に使う（C# の `TextDiff`）。
//!
//! 説明欄は最大 16,000 文字なので行数は多くても数百行。O(n×m) の表で十分速い。
//! 念のため表が大きすぎるときは、行ごとの対応づけを諦めて「全削除 + 全追加」で返す。

use crate::{tr, trs};

/// 差分 1 行の種類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    /// 共通行
    Same,
    /// 現在値にだけある行（正本で消える行）
    Removed,
    /// 正本にだけある行（正本で増える行）
    Added,
}

/// 差分 1 行
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffKind,
    pub text: String,
}

/// LCS 表の上限セル数（これを超えたら簡易表示）
const MAX_CELLS: u64 = 4_000_000;

/// 現在値（before）から正本（after）への行差分を返す
pub fn compute(before: &str, after: &str) -> Vec<DiffLine> {
    let before = before.replace("\r\n", "\n");
    let after = after.replace("\r\n", "\n");
    let a: Vec<&str> = before.split('\n').collect();
    let b: Vec<&str> = after.split('\n').collect();

    let line = |kind, text: &str| DiffLine {
        kind,
        text: text.to_string(),
    };

    if (a.len() as u64) * (b.len() as u64) > MAX_CELLS {
        return a
            .iter()
            .map(|l| line(DiffKind::Removed, l))
            .chain(b.iter().map(|l| line(DiffKind::Added, l)))
            .collect();
    }

    // lcs[i][j] = a[i..] と b[j..] の最長共通部分列の長さ
    let w = b.len() + 1;
    let mut lcs = vec![0u32; (a.len() + 1) * w];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i * w + j] = if a[i] == b[j] {
                lcs[(i + 1) * w + j + 1] + 1
            } else {
                lcs[(i + 1) * w + j].max(lcs[i * w + j + 1])
            };
        }
    }

    let mut result = Vec::new();
    let (mut x, mut y) = (0usize, 0usize);
    while x < a.len() && y < b.len() {
        if a[x] == b[y] {
            result.push(line(DiffKind::Same, a[x]));
            x += 1;
            y += 1;
        } else if lcs[(x + 1) * w + y] >= lcs[x * w + y + 1] {
            result.push(line(DiffKind::Removed, a[x]));
            x += 1;
        } else {
            result.push(line(DiffKind::Added, b[y]));
            y += 1;
        }
    }
    result.extend(a[x..].iter().map(|l| line(DiffKind::Removed, l)));
    result.extend(b[y..].iter().map(|l| line(DiffKind::Added, l)));
    result
}

/// 変更行の前後 `context` 行だけを残した表示用テキストにする。
/// 「-」は現在値にだけある行、「+」は正本にだけある行。省略した共通行は「…」で示す。
pub fn format(lines: &[DiffLine], context: usize) -> String {
    let mut keep = vec![false; lines.len()];
    for (i, l) in lines.iter().enumerate() {
        if l.kind == DiffKind::Same {
            continue;
        }
        let from = i.saturating_sub(context);
        let to = (i + context).min(lines.len() - 1);
        for k in keep.iter_mut().take(to + 1).skip(from) {
            *k = true;
        }
    }

    let mut out = String::new();
    let mut skipped = false;
    for (i, l) in lines.iter().enumerate() {
        if !keep[i] {
            skipped = true;
            continue;
        }
        if skipped {
            out.push_str("  …\n");
            skipped = false;
        }
        let prefix = match l.kind {
            DiffKind::Removed => "- ",
            DiffKind::Added => "+ ",
            DiffKind::Same => "  ",
        };
        out.push_str(prefix);
        out.push_str(&l.text);
        out.push('\n');
    }
    if skipped {
        out.push_str("  …\n");
    }
    out
}

/// 長い本文（説明・プライバシー欄の本文）の差分を、表示用の文字列にする。
///
/// 行単位の差分（前後 2 行の文脈つき）を返す。行単位では同じ（不可視文字・行末空白などの違い）ときは、
/// 差分の行が出せないので「n 文字目に見えない違いがある」という案内にする。
/// 位置は食い違いがあれば必ずあるが、念のため無ければ位置を出さない文言にする
pub(crate) fn describe_long_text(current: &str, expected: &str) -> String {
    let lines = compute(current, expected);
    if lines.iter().all(|l| l.kind == DiffKind::Same) {
        return match first_difference_position(current, expected) {
            Some(at) => tr!(
                "cli.lines_are_identical_there_is_an_invisible",
                position = at
            ),
            None => trs!("cli.lines_are_identical_there_is_an_invisible_2").to_string(),
        };
    }
    format(&lines, 2)
}

/// 最初に食い違う文字の位置（0 始まり、UTF-16 単位）。一致していれば -1。
/// 行差分では見えない行末空白や不可視文字の違いを知らせるために使う。
pub fn first_difference_index(a: &str, b: &str) -> i64 {
    let a: Vec<u16> = a.encode_utf16().collect();
    let b: Vec<u16> = b.encode_utf16().collect();
    let n = a.len().min(b.len());
    for i in 0..n {
        if a[i] != b[i] {
            return i as i64;
        }
    }
    if a.len() == b.len() { -1 } else { n as i64 }
}

/// 利用者に見せる「何文字目から違うか」（1 始まり、UTF-16 単位）。一致していれば None。
/// [`first_difference_index`] は 0 始まりなので、画面・CLI の「○ 文字目」には必ずこちらを使う
/// （0 始まりのまま出すと、先頭の相違が「0 文字目」と表示されてしまう）。
pub fn first_difference_position(a: &str, b: &str) -> Option<i64> {
    match first_difference_index(a, b) {
        -1 => None,
        i => Some(i + 1),
    }
}
