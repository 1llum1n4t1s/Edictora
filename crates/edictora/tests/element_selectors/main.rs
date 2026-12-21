//! `dashboard::selectors` の純粋関数のうち、掲載情報（言語・説明・URL・画像・カテゴリ）の要素の選び方。
//! C# の ElementSelectors.test.cs の移植（実画面の回帰を含む）。主題ごとにファイルを分け、関数ごとに `mod` を切る。
//! 「プライバシー」タブの選び方は `tests/privacy_selectors.rs`。

mod category;
mod covered_error;
mod create;
mod images;
mod language;
mod listing;
mod locale;
mod support;
