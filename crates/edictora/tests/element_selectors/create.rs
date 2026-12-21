//! 一覧の画面の上限表示（「17/20 個の拡張機能の上限」）の読み取り。読み違えると上限を超えて作りに行くので、
//! 数が 1 つに決まらないときは読めないことにする。

use edictora::dashboard::selectors::parse_item_limit;
use edictora::dashboard::text::JA;

use crate::support::{With, el};

fn parse(texts: &[&str]) -> Option<(u32, u32)> {
    let buttons: Vec<_> = texts
        .iter()
        .enumerate()
        .map(|(i, t)| el(i as i32).text(t))
        .collect();
    parse_item_limit(&JA.create.unwrap(), &buttons)
}

mod parse_item_limit_ {
    use super::*;

    #[test]
    fn 他のボタンに混じった上限表示を読む() {
        assert_eq!(
            parse(&["新しいアイテムを追加", "17/20 個の拡張機能の上限"]),
            Some((17, 20))
        );
    }

    #[test]
    fn 区切りの前後の空白を許す() {
        assert_eq!(parse(&["0 / 20 個の拡張機能の上限"]), Some((0, 20)));
    }

    #[test]
    fn 上限表示の文言が無ければ読まない() {
        assert_eq!(parse(&["17/20"]), None);
    }

    #[test]
    fn 数が無ければ読まない() {
        assert_eq!(parse(&["個の拡張機能の上限"]), None);
    }

    #[test]
    fn 数が大きすぎれば読まない() {
        assert_eq!(parse(&["99999999999/20 個の拡張機能の上限"]), None);
    }

    #[test]
    fn 上限表示が複数あれば読まない() {
        assert_eq!(
            parse(&["1/20 個の拡張機能の上限", "2/20 個の拡張機能の上限"]),
            None
        );
    }
}
