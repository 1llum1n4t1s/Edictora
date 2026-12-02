//! 利用者に見せる文言の表示言語（9 言語: ja・en・zh-CN・zh-TW・ko・es・fr・de・pt-BR）と、辞書の引き方。
//!
//! 目的: 日本語以外の利用者にも、CLI の進捗・結果・エラー・差分表示を母語で届ける。
//!
//! 設計:
//! - 文言は言語ごとの JSON 辞書（`locales/<タグ>.json`、`include_str!` で埋め込む）に持ち、コードは
//!   安定した識別子のキーで参照する（[`tr!`] / [`trs!`]）。プレースホルダーは `{name}` 形式で全言語同じ集合にする。
//!   辞書に無いキーは英語、英語にも無ければキーそのものを返す（落ちない）。整合は `tests/localization.rs` が固める。
//! - 言語はプロセスで 1 つ。初回の [`current`] で [`detect`] を 1 回だけ行い、以後は使い回す。
//!   設定ファイルや引数には頼らず、失敗しない決め方にしている（フックや引数の誤りより前でも決められる）。
//!   判定順: `EDICTORA_LANGUAGE` → `EDICTORA_LANG`（旧名。互換のために読む） → `LC_ALL` → `LC_MESSAGES` → `LANG`
//!   （空・`C`・`POSIX` は未設定扱い）→ OS の表示言語（`GetUserDefaultUILanguage`）→ 判定できなければ英語。
//! - AI が読む文言（MCP のツール説明・入力スキーマ・AI に返す応答とエラー）は英語に統一し、辞書を通さない。
//!   `edictora mcp` はプロセスの言語を [`init`] で英語に固定する（応答の本体は CLI の出力を使い回すため）。
//! - 訳さないもの: 利用者のデータ（掲載文）、識別子・コマンド・パス・設定キー、OS や外部 API のエラー原文。
//! - ログ（`logging`）の定型文は作者が原因を調べるためのものなので日本語のままにする。
//!   ただし、ログに埋め込むエラー文や更新結果の文（利用者にも見せる文）は表示言語のまま記録される。
//! - ダッシュボードの画面の文言（要素を探すための文字列）はこれとは別で、`dashboard::text` が画面の言語ごとに持つ。

use std::collections::HashMap;
use std::sync::OnceLock;

/// 表示言語
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Japanese,
    English,
    ChineseSimplified,
    ChineseTraditional,
    Korean,
    Spanish,
    French,
    German,
    PortugueseBrazil,
}

impl Language {
    /// 対応する全言語。辞書ファイルの一覧・整合テストはこの並びを基準にする
    pub const ALL: [Language; 9] = [
        Language::Japanese,
        Language::English,
        Language::ChineseSimplified,
        Language::ChineseTraditional,
        Language::Korean,
        Language::Spanish,
        Language::French,
        Language::German,
        Language::PortugueseBrazil,
    ];

    /// 辞書ファイル名にも使う言語タグ
    pub fn tag(self) -> &'static str {
        match self {
            Language::Japanese => "ja",
            Language::English => "en",
            Language::ChineseSimplified => "zh-CN",
            Language::ChineseTraditional => "zh-TW",
            Language::Korean => "ko",
            Language::Spanish => "es",
            Language::French => "fr",
            Language::German => "de",
            Language::PortugueseBrazil => "pt-BR",
        }
    }

    /// 辞書の JSON 原文（コンパイル時に埋め込む）
    pub fn dictionary_source(self) -> &'static str {
        match self {
            Language::Japanese => include_str!("locales/ja.json"),
            Language::English => include_str!("locales/en.json"),
            Language::ChineseSimplified => include_str!("locales/zh-CN.json"),
            Language::ChineseTraditional => include_str!("locales/zh-TW.json"),
            Language::Korean => include_str!("locales/ko.json"),
            Language::Spanish => include_str!("locales/es.json"),
            Language::French => include_str!("locales/fr.json"),
            Language::German => include_str!("locales/de.json"),
            Language::PortugueseBrazil => include_str!("locales/pt-BR.json"),
        }
    }

    fn index(self) -> usize {
        Language::ALL
            .iter()
            .position(|language| *language == self)
            .expect("every language is listed")
    }
}

/// 表示言語を上書きする環境変数。MCP クライアントの登録や CI で言語を固定するのに使う
pub const LANGUAGE_ENV: &str = "EDICTORA_LANGUAGE";
/// 旧名の環境変数（ja / en だけだった頃の名前）。互換のために読む。両方あれば [`LANGUAGE_ENV`] が優先
pub const LEGACY_LANGUAGE_ENV: &str = "EDICTORA_LANG";

static CURRENT: OnceLock<Language> = OnceLock::new();

/// 現在の表示言語。初回の呼び出しで判定し、以後は同じ値を返す
pub fn current() -> Language {
    *CURRENT.get_or_init(detect)
}

/// 表示言語を決め打ちする（プロセスで最初の 1 回だけ有効。`current` が先に呼ばれていれば無視する）。
/// `edictora mcp` が AI 向けに英語へ固定するのに使う
pub fn init(language: Language) {
    let _ = CURRENT.set(language);
}

/// 表示言語を決める。失敗しない（フックの処理より前に呼んでも終了コードに影響しない）
pub fn detect() -> Language {
    // 明示の上書きと POSIX のロケール変数は、空・C・POSIX 以外なら最初に見つかった値で決める
    for name in [
        LANGUAGE_ENV,
        LEGACY_LANGUAGE_ENV,
        "LC_ALL",
        "LC_MESSAGES",
        "LANG",
    ] {
        if let Some(language) = std::env::var(name).ok().as_deref().and_then(parse) {
            return language;
        }
    }
    os_language().unwrap_or(Language::English)
}

/// `ja`、`ja_JP.UTF-8`、`zh-Hant-TW`、`pt_BR`、`Japanese_Japan.932` などを対応言語に照合する。
/// 照合規則: `zh-Hans`・`zh-CN`・`zh-SG` は zh-CN、`zh-Hant`・`zh-TW`・`zh-HK`・`zh-MO` は zh-TW、
/// `pt`（`pt-PT` を含む）は pt-BR、それ以外は主言語で照合する。未対応の言語は英語。
/// 空文字・`C`・`POSIX`（`C.UTF-8` を含む）は判定材料にならないため None を返す
pub fn parse(value: &str) -> Option<Language> {
    let value = value.trim();
    let base = value
        .split(['.', '@'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if base.is_empty() || base == "c" || base == "posix" {
        return None;
    }
    let mut subtags = base.split(['_', '-']);
    let primary = subtags.next().unwrap_or_default();
    let rest: Vec<&str> = subtags.collect();
    Some(match primary {
        "ja" | "japanese" => Language::Japanese,
        "zh" => chinese(&rest),
        // Windows の英語名ロケール（`Chinese (Traditional)_Taiwan.950` など）
        name if name.starts_with("chinese") => {
            if ["traditional", "taiwan", "hong kong", "macao", "macau"]
                .iter()
                .any(|marker| base.contains(marker))
            {
                Language::ChineseTraditional
            } else {
                Language::ChineseSimplified
            }
        }
        "ko" | "korean" => Language::Korean,
        "es" | "spanish" => Language::Spanish,
        "fr" | "french" => Language::French,
        "de" | "german" => Language::German,
        "pt" | "portuguese" => Language::PortugueseBrazil,
        _ => Language::English,
    })
}

/// `zh` の続きのタグから簡体字・繁体字を決める。文字体系（Hans/Hant）を地域より優先し、
/// どちらも無い `zh` だけの指定は簡体字とする
fn chinese(rest: &[&str]) -> Language {
    if rest.contains(&"hant") {
        return Language::ChineseTraditional;
    }
    if rest.contains(&"hans") {
        return Language::ChineseSimplified;
    }
    if rest.iter().any(|tag| ["tw", "hk", "mo"].contains(tag)) {
        return Language::ChineseTraditional;
    }
    Language::ChineseSimplified
}

/// Windows の LANGID を対応言語へ変換する。未対応の言語は英語
pub fn language_from_langid(id: u16) -> Language {
    // 下位 10 ビットが主言語、上位 6 ビットが副言語。中国語は副言語で簡体字・繁体字を分ける
    match id & 0x3ff {
        0x11 => Language::Japanese,
        0x12 => Language::Korean,
        0x0a => Language::Spanish,
        0x0c => Language::French,
        0x07 => Language::German,
        // pt-PT（0x0816）も pt-BR として扱う
        0x16 => Language::PortugueseBrazil,
        0x04 => match id >> 10 {
            // 台湾 0x01・香港 0x03・マカオ 0x05・zh-Hant（0x7c04 → 0x1f）は繁体字
            0x01 | 0x03 | 0x05 | 0x1f => Language::ChineseTraditional,
            _ => Language::ChineseSimplified,
        },
        _ => Language::English,
    }
}

#[cfg(windows)]
fn os_language() -> Option<Language> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    // SAFETY: 引数なしで LANGID を返すだけの API
    Some(language_from_langid(unsafe { GetUserDefaultUILanguage() }))
}

#[cfg(not(windows))]
fn os_language() -> Option<Language> {
    // Windows 専用のツール。ほかの OS では判定しない（ビルドを通すためだけの分岐）
    None
}

type Dictionary = HashMap<String, String>;

/// 言語ごとの辞書。初回参照時に JSON を読み、以後は使い回す（壊れた辞書は空として扱い、英語へ落とす。
/// 壊れていないことは整合テストが確かめる）
fn dictionary(language: Language) -> &'static Dictionary {
    static DICTIONARIES: [OnceLock<Dictionary>; 9] = [const { OnceLock::new() }; 9];
    DICTIONARIES[language.index()]
        .get_or_init(|| serde_json::from_str(language.dictionary_source()).unwrap_or_default())
}

/// 指定した言語でキーの文言を返す。辞書に無ければ英語、英語にも無ければキーそのもの
pub fn tr_in(language: Language, key: &'static str) -> &'static str {
    dictionary(language)
        .get(key)
        .or_else(|| dictionary(Language::English).get(key))
        .map_or(key, String::as_str)
}

/// 現在の表示言語でキーの文言を返す
pub fn tr(key: &'static str) -> &'static str {
    tr_in(current(), key)
}

/// `{name}` 形式のプレースホルダーを値に置き換える。置換後の文字列の中身は再度は置換しない
pub fn fill(template: &str, values: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('}') {
            Some(len) => {
                let name = &after[..len];
                match values.iter().find(|(n, _)| *n == name) {
                    Some((_, value)) => out.push_str(value),
                    // 値の無い名前（または波括弧そのもの）はそのまま残す
                    None => {
                        out.push('{');
                        out.push_str(name);
                        out.push('}');
                    }
                }
                rest = &after[len + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// 現在の表示言語でキーの文言を返し、プレースホルダーを置き換える
pub fn tr_with(key: &'static str, values: &[(&str, String)]) -> String {
    fill(tr(key), values)
}

/// 辞書のキーから、現在の表示言語の文言（`String`）を作る。値は `名前 = 式`（`Display`）で渡す。
///
/// 例: `tr!("cli.item_is_not_in_the_config_file", id = id)`。辞書側は `"Item {id} is not in the config file"`。
/// 値が無ければキーだけでよい（`trs!` と違い `String` を返す）。
#[macro_export]
macro_rules! tr {
    ($key:literal $(, $name:ident = $value:expr)* $(,)?) => {
        $crate::i18n::tr_with(
            $key,
            &[$((::std::stringify!($name), ::std::string::ToString::to_string(&$value))),*],
        )
    };
}

/// 辞書のキーから、現在の表示言語の固定文字列（`&'static str`。書式なし）を返す
#[macro_export]
macro_rules! trs {
    ($key:literal $(,)?) => {
        $crate::i18n::tr($key)
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    mod parse {
        use super::*;

        // ───── 判定材料にならない値 ─────

        #[test]
        fn 空文字列() {
            assert_eq!(parse(""), None);
        }

        #[test]
        fn 空白だけ() {
            assert_eq!(parse("  "), None);
        }

        #[test]
        fn c() {
            assert_eq!(parse("C"), None);
        }

        #[test]
        fn c_にエンコーディングが付いたもの() {
            assert_eq!(parse("C.UTF-8"), None);
        }

        #[test]
        fn posix() {
            assert_eq!(parse("POSIX"), None);
        }

        // ───── 区切りと大文字小文字 ─────

        #[test]
        fn 前後の空白は無視する() {
            assert_eq!(parse(" ja "), Some(Language::Japanese));
        }

        #[test]
        fn エンコーディング付き() {
            assert_eq!(parse("ja_JP.UTF-8"), Some(Language::Japanese));
        }

        #[test]
        fn ハイフン区切りの地域() {
            assert_eq!(parse("ja-JP"), Some(Language::Japanese));
        }

        #[test]
        fn 大文字小文字の混在() {
            assert_eq!(parse("JA_jp"), Some(Language::Japanese));
        }

        #[test]
        fn アットマーク付きの修飾子() {
            assert_eq!(parse("ja_JP@calendar=japanese"), Some(Language::Japanese));
        }

        // ───── 主言語 ─────

        #[test]
        fn windowsの英語名の日本語() {
            assert_eq!(parse("Japanese_Japan.932"), Some(Language::Japanese));
        }

        #[test]
        fn 英語() {
            assert_eq!(parse("en_US.UTF-8"), Some(Language::English));
        }

        #[test]
        fn 未対応の言語は英語() {
            assert_eq!(parse("it_IT"), Some(Language::English));
        }

        #[test]
        fn 韓国語() {
            assert_eq!(parse("ko_KR.UTF-8"), Some(Language::Korean));
        }

        #[test]
        fn windowsの英語名の韓国語() {
            assert_eq!(parse("Korean_Korea.949"), Some(Language::Korean));
        }

        #[test]
        fn スペイン語は地域に関わらずスペイン語() {
            assert_eq!(parse("es-419"), Some(Language::Spanish));
        }

        #[test]
        fn windowsの英語名のスペイン語() {
            assert_eq!(parse("Spanish_Spain.1252"), Some(Language::Spanish));
        }

        #[test]
        fn フランス語はユーロ修飾子付きでも読める() {
            assert_eq!(parse("fr_FR@euro"), Some(Language::French));
        }

        #[test]
        fn windowsの英語名のフランス語() {
            assert_eq!(parse("French_France.1252"), Some(Language::French));
        }

        #[test]
        fn ドイツ語は地域に関わらずドイツ語() {
            assert_eq!(parse("de-CH"), Some(Language::German));
        }

        #[test]
        fn windowsの英語名のドイツ語() {
            assert_eq!(parse("German_Germany.1252"), Some(Language::German));
        }

        #[test]
        fn ポルトガル語だけの指定はブラジル() {
            assert_eq!(parse("pt"), Some(Language::PortugueseBrazil));
        }

        #[test]
        fn ポルトガルもブラジルとして扱う() {
            assert_eq!(parse("pt-PT"), Some(Language::PortugueseBrazil));
        }

        #[test]
        fn windowsの英語名のポルトガル語() {
            assert_eq!(
                parse("Portuguese_Brazil.1252"),
                Some(Language::PortugueseBrazil)
            );
        }

        // ───── 中国語（タグ形式）─────

        #[test]
        fn zh_だけは簡体字() {
            assert_eq!(parse("zh"), Some(Language::ChineseSimplified));
        }

        #[test]
        fn zh_cn_は簡体字() {
            assert_eq!(parse("zh_CN.UTF-8"), Some(Language::ChineseSimplified));
        }

        #[test]
        fn zh_hans_は簡体字() {
            assert_eq!(parse("zh-Hans"), Some(Language::ChineseSimplified));
        }

        #[test]
        fn zh_sg_は簡体字() {
            assert_eq!(parse("zh-SG"), Some(Language::ChineseSimplified));
        }

        #[test]
        fn 簡体字の文字体系は繁体字の地域より優先する() {
            assert_eq!(parse("zh-Hans-HK"), Some(Language::ChineseSimplified));
        }

        #[test]
        fn zh_tw_は繁体字() {
            assert_eq!(parse("zh_TW.UTF-8"), Some(Language::ChineseTraditional));
        }

        #[test]
        fn zh_hant_は繁体字() {
            assert_eq!(parse("zh-Hant"), Some(Language::ChineseTraditional));
        }

        #[test]
        fn zh_hk_は繁体字() {
            assert_eq!(parse("zh-HK"), Some(Language::ChineseTraditional));
        }

        #[test]
        fn zh_mo_は繁体字() {
            assert_eq!(parse("zh-MO"), Some(Language::ChineseTraditional));
        }

        #[test]
        fn 繁体字の文字体系は簡体字の地域より優先する() {
            assert_eq!(parse("zh-Hant-CN"), Some(Language::ChineseTraditional));
        }

        // ───── 中国語（Windows の英語名）─────

        #[test]
        fn windowsの英語名の中国語は簡体字() {
            assert_eq!(
                parse("Chinese_China.936"),
                Some(Language::ChineseSimplified)
            );
        }

        #[test]
        fn windowsの英語名の繁体字は括弧つきでも読める() {
            assert_eq!(
                parse("Chinese (Traditional)_Taiwan.950"),
                Some(Language::ChineseTraditional)
            );
        }

        #[test]
        fn windowsの英語名の香港は繁体字() {
            assert_eq!(
                parse("Chinese_Hong Kong SAR.950"),
                Some(Language::ChineseTraditional)
            );
        }

        #[test]
        fn windowsの英語名のマカオは繁体字() {
            assert_eq!(
                parse("Chinese_Macao SAR.950"),
                Some(Language::ChineseTraditional)
            );
        }
    }

    mod fill {
        use super::*;

        #[test]
        fn 名前を値に置き換える() {
            assert_eq!(fill("a {x} b", &[("x", "1".into())]), "a 1 b");
        }

        #[test]
        fn 同じ名前が複数あればすべて置き換える() {
            assert_eq!(fill("{x}-{x}", &[("x", "1".into())]), "1-1");
        }

        #[test]
        fn 値の無い名前はそのまま残す() {
            assert_eq!(fill("a {z}", &[("x", "1".into())]), "a {z}");
        }

        #[test]
        fn 置換後の値の中の波括弧は再度置換しない() {
            assert_eq!(
                fill("{y}", &[("x", "1".into()), ("y", "{x}".into())]),
                "{x}"
            );
        }

        #[test]
        fn 閉じていない波括弧はそのまま残す() {
            assert_eq!(fill("a {x", &[("x", "1".into())]), "a {x");
        }

        #[test]
        fn 隣り合う名前() {
            assert_eq!(
                fill("{a}{b}", &[("a", "1".into()), ("b", "2".into())]),
                "12"
            );
        }

        #[test]
        fn 空の名前は値があっても置き換えない() {
            assert_eq!(fill("a {} b", &[("x", "1".into())]), "a {} b");
        }

        #[test]
        fn 名前の無い文面() {
            assert_eq!(fill("そのまま", &[("x", "1".into())]), "そのまま");
        }

        #[test]
        fn 空の文面() {
            assert_eq!(fill("", &[("x", "1".into())]), "");
        }

        #[test]
        fn 非ascii文字を挟んでも置き換える() {
            assert_eq!(fill("あ{x}い", &[("x", "日本語".into())]), "あ日本語い");
        }
    }

    mod language {
        use super::*;

        #[test]
        fn 言語タグはすべて異なる() {
            let tags: std::collections::BTreeSet<_> =
                Language::ALL.iter().map(|l| l.tag()).collect();

            assert_eq!(tags.len(), Language::ALL.len());
        }

        #[test]
        fn 言語タグをparseすると同じ言語に戻る() {
            let round_trip: Vec<_> = Language::ALL.iter().map(|l| parse(l.tag())).collect();

            let expected: Vec<_> = Language::ALL.iter().map(|l| Some(*l)).collect();
            assert_eq!(round_trip, expected);
        }
    }
}
