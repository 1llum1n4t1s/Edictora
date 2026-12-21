//! 集めた要素から目的の 1 つを選ぶ純粋関数群（C# の `ElementSelectors`）。
//!
//! ページ内スクリプト（page-scripts/）は候補要素の情報を集めて返すだけで、
//! 「どれを選ぶか」はすべてここで判断する（ブラウザなしでテストできるようにするため）。
//!
//! 曖昧なときに「最初の 1 つ」を選ぶと、別の欄を書き換える事故につながる。
//! そのため、候補がちょうど 1 つに絞れないときは必ず止める（`Dashboard` エラー）。

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::dashboard::PageImage;
use crate::dashboard::text::{DashboardLang, DashboardText};
use crate::dashboard::write_gate::ItemPageState;
use crate::error::{Error, Result};
use crate::listing::ListingField;
use crate::util::{contains_ic, eq_ic};
use crate::{tr, trs};

/// `document.documentElement.lang` の値から、ダッシュボードの表示言語を決める。
///
/// 主サブタグ（`ja-JP` の `ja`、`en-GB` の `en`）を大文字小文字・前後の空白を問わずに見る。
/// 日本語・英語以外は推測せずにエラーで止める。文言で要素を探すため、
/// 知らない言語の画面で操作を続けると、見つからないか、取り違える恐れがあるため。
/// lang が空（または読めない）ときは、英語対応の前と同じ日本語の文言セットにする。
/// 日本語表示の実画面で lang 属性の値をまだ確かめておらず、確認済みの日本語の経路を
/// lang 属性の有無で止めないため。英語の画面だった場合は日本語の文言が見つからずに止まる（安全側）。
/// 地域違いの英語（en-GB など）は同じ文言セットを使う。文言が違えば要素が見つからずに止まる（安全側）。
pub fn dashboard_lang(lang: Option<&str>) -> Result<DashboardLang> {
    let raw = lang.unwrap_or("").trim();
    let primary = raw
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match primary.as_str() {
        "ja" => Ok(DashboardLang::Ja),
        "en" => Ok(DashboardLang::En),
        _ if raw.is_empty() => Ok(DashboardLang::Ja),
        _ => Err(Error::Dashboard(tr!(
            "dashboard.the_dashboard_display_language_is_not_supported",
            raw = raw
        ))),
    }
}

/// [`dashboard_lang`] で決めた言語の文言セット
pub fn dashboard_text_for_lang(lang: Option<&str>) -> Result<&'static DashboardText> {
    dashboard_lang(lang).map(DashboardLang::text)
}

/// ページから集めた要素 1 つの情報（JS 側で集め、Rust 側で選ぶ）
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ElementInfo {
    /// ページ側の一時配列での位置（クリック・入力のときに使う）
    pub index: i32,
    /// タグ名（小文字）
    pub tag: String,
    /// innerText（前後空白を除いたもの）
    pub text: String,
    /// ラベル候補を連結した文字列（aria-label・aria-labelledby・label 要素・その欄だけを含む最大の祖先の innerText）
    pub label: String,
    /// disabled または aria-disabled="true"
    pub disabled: bool,
    /// readOnly または aria-readonly="true"
    pub read_only: bool,
    /// input の type（小文字。input 以外は空）
    pub r#type: String,
    /// チェックボックスの状態（チェックボックス以外は None）
    pub checked: Option<bool>,
    /// aria-expanded の値（"true"/"false"。属性が無ければ None）。コンボボックスの開閉判定に使う
    pub expanded: Option<String>,
    /// `fileInput` / `dialogFileInput` のみ: accept 属性
    pub accept: String,
    /// `fileInput` のみ: スロットの中の画像（画面の並び順）
    pub images: Vec<PageImage>,
    /// `slotImage` / `imageButton` のみ: 枠の大きさ（0 ならまだ表示されていない）。
    /// `listboxOption` では、所属する一覧の枠の大きさ（閉じている間は 0）
    pub width: i32,
    pub height: i32,
    /// `listboxOption` は `data-value` 属性、`itemRow` は行のリンクの href（無ければ空）
    pub data_value: String,
    /// `listboxOption` のみ: aria-selected（"true" / "false" 以外・無ければ None）
    pub selected: Option<bool>,
    /// `listboxOption` のみ: 所属する一覧の、ページ内の `[role=listbox]` の通し番号（一覧に属さなければ -1）。
    /// 同じラベルの一覧が複数あっても、選択肢が混ざったことに気づけるようにする
    pub group: i32,
}

/// 言語の選択肢 1 つ（「日本語 – ja」「英語 – en （デフォルト）」）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocaleOption {
    /// 言語名
    pub name: String,
    /// ロケールコード
    pub code: String,
    /// （デフォルト）表記があるか
    pub is_default: bool,
}

/// クリックしようとした要素が覆われていたときのエラー文を組み立てる（`point` の結果から）。
///
/// 目的: エラー文だけで原因（何が重なっていたか・画面の大きさ・要素の位置）を絞れるようにする。
/// これが無いと、呼び出した側（AI エージェントを含む）が「画面サイズのせいかも」と推測して
/// `--show-browser` で表示して試すことになり、利用者の画面にウィンドウが出てしまう（2026-11-15 に実際に起きた）。
/// 古いページ内スクリプトなどで項目が欠けていても、分かる部分だけを出す。
pub fn covered_error_message(what: &str, point: &Value) -> String {
    let num = |v: Option<&Value>| v.and_then(Value::as_f64).map(|n| n.round() as i64);
    let mut details = Vec::new();
    if let Some(cover) = point.get("cover").and_then(Value::as_str) {
        // ページ内スクリプトは出力の言語を知らないので、「中心が画面の外」は固定の印で返し、ここで文に直す
        let cover = if cover == OFFSCREEN_COVER {
            trs!("dashboard.no_element_the_center_is_outside_the")
        } else {
            cover
        };
        details.push(tr!("dashboard.element_at_the_center", element = cover));
    }
    if let (Some(x), Some(y)) = (num(point.get("x")), num(point.get("y"))) {
        details.push(tr!("dashboard.center", x = x, y = y));
    }
    if let Some(r) = point.get("rect")
        && let (Some(l), Some(t), Some(w), Some(h)) = (
            num(r.get("left")),
            num(r.get("top")),
            num(r.get("width")),
            num(r.get("height")),
        )
    {
        details.push(tr!(
            "dashboard.element_box_left_top_width_height",
            left = l,
            top = t,
            width = w,
            height = h
        ));
    }
    if let Some(v) = point.get("viewport")
        && let (Some(w), Some(h)) = (num(v.get("width")), num(v.get("height")))
    {
        details.push(tr!("dashboard.viewport", width = w, height = h));
    }
    if details.is_empty() {
        tr!(
            "dashboard.cannot_click_because_another_element_covers_it",
            what = what
        )
    } else {
        let joined = details.join(trs!("dashboard.list_separator"));
        tr!(
            "dashboard.cannot_click_because_another_element_covers_it_2",
            what = what,
            joined = joined
        )
    }
}

/// ページ内スクリプトの `point` が「中心に要素が無い（画面の外）」ときに `cover` へ入れる固定の印。
/// page-scripts/src/edictora.ts と同じ文字列にする（テストで固定）
pub const OFFSCREEN_COVER: &str = "__EDICTORA_OFFSCREEN__";

/// ページ内スクリプトの `get` が「要素が画面から消えた」ときに投げる例外の印（後ろに種類名が続く）。
/// page-scripts/src/edictora.ts と同じ文字列にする（テストで固定）
pub const ELEMENT_GONE_MARKER: &str = "EDICTORA_ELEMENT_GONE:";

/// ページ内スクリプトの例外の文（`cdp` の `JavaScript` エラーの本文）を、利用者向けの文に直す。
///
/// ページ内スクリプトは出力の言語を知らないので、「要素が画面から消えた」は固定の印と種類名だけを投げる。
/// 印の部分だけを文に置き換え、前後（cdp が付けた接頭辞・例外の種類・スタック）はそのまま残す
/// （日本語の文を以前の「要素が画面から消えました: <種類>」と同じにするため）。印が無ければ元の文のまま。
pub fn page_script_error_message(message: &str) -> String {
    message.replace(
        ELEMENT_GONE_MARKER,
        trs!("dashboard.the_element_disappeared_from_the_page"),
    )
}

/// 収集結果（JSON 配列）を [`ElementInfo`] に変換する（配列でなければ空）
pub fn parse_elements(array: &Value) -> Vec<ElementInfo> {
    let Some(items) = array.as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .map(|e| ElementInfo {
            index: e.get("index").and_then(Value::as_i64).unwrap_or(0) as i32,
            tag: str_of(e, "tag"),
            text: str_of(e, "text"),
            label: str_of(e, "label"),
            disabled: e.get("disabled") == Some(&Value::Bool(true)),
            read_only: e.get("readOnly") == Some(&Value::Bool(true)),
            r#type: str_of(e, "type"),
            checked: e.get("checked").and_then(Value::as_bool),
            expanded: e
                .get("expanded")
                .and_then(Value::as_str)
                .map(str::to_string),
            accept: str_of(e, "accept"),
            images: e
                .get("images")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|m| PageImage {
                            alt: str_of(m, "alt"),
                            src: str_of(m, "src"),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            width: e.get("width").and_then(Value::as_i64).unwrap_or(0) as i32,
            height: e.get("height").and_then(Value::as_i64).unwrap_or(0) as i32,
            data_value: str_of(e, "dataValue"),
            selected: match e.get("selected").and_then(Value::as_str) {
                Some("true") => Some(true),
                Some("false") => Some(false),
                _ => None,
            },
            group: e.get("group").and_then(Value::as_i64).unwrap_or(-1) as i32,
        })
        .collect()
}

/// 文字列配列（JSON）を変換する（文字列でない要素は空文字）
pub fn parse_strings(array: &Value) -> Vec<String> {
    array
        .as_array()
        .map(|a| {
            a.iter()
                .map(|x| x.as_str().unwrap_or("").to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn str_of(e: &Value, name: &str) -> String {
    e.get(name)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// 言語切替のコンボボックスを選ぶ。最初の combobox はパブリッシャー選択なので、ラベル「言語」で絞り込む
pub fn pick_language_combobox<'a>(
    t: &DashboardText,
    comboboxes: &'a [ElementInfo],
) -> Result<&'a ElementInfo> {
    pick_combobox_by_label(comboboxes, t.language_label)
}

/// コンボボックスを、ラベルで 1 つに絞って選ぶ（言語欄・カテゴリ欄で共通）。ちょうど 1 つでなければ止める。
///
/// 部分一致ではなく「ラベルの 1 行が完全一致」で選ぶ。
/// 実画面ではカテゴリ欄の親要素に「すべての言語用」という説明があり、部分一致だと
/// カテゴリ欄まで「言語」に当たって 2 件になった（2026-11-13 の実ダッシュボードで確認）。
fn pick_combobox_by_label<'a>(
    comboboxes: &'a [ElementInfo],
    label: &str,
) -> Result<&'a ElementInfo> {
    exactly_one(
        comboboxes.iter().filter(|c| {
            has_label_line(Some(&c.label), label) || has_label_line(Some(&c.text), label)
        }),
        || tr!("dashboard.the_combo_box_was_not_found_check", label = label),
        |n| {
            tr!(
                "dashboard.found_combo_boxes_cannot_identify_which_one",
                count = n,
                label = label
            )
        },
    )
}

/// 候補がちょうど 1 つならそれを返し、0 個・複数なら `Dashboard` エラーにする（`pick_*` 共通の判断）。
///
/// 曖昧なときに「最初の 1 つ」を選ばないという安全策（モジュール先頭のコメント参照）を 1 か所にまとめたもの。
/// エラー文言は呼び出し側ごとに違うので、0 個のとき・n 個のときの文言を作る関数を受け取る。
/// 0 個の文言は、ある言語の一覧を作るなど計算が要ることがあるため、失敗したときだけ呼ぶ（遅延評価）。
fn exactly_one<'a, T: 'a>(
    candidates: impl IntoIterator<Item = &'a T>,
    none_message: impl FnOnce() -> String,
    many_message: impl FnOnce(usize) -> String,
) -> Result<&'a T> {
    let matches: Vec<&'a T> = candidates.into_iter().collect();
    match matches.len() {
        1 => Ok(matches[0]),
        0 => Err(Error::Dashboard(none_message())),
        n => Err(Error::Dashboard(many_message(n))),
    }
}

/// 選択肢の表記「<言語名> – <code>」を解釈する。形式が違えば None。
///
/// 区切りは EN DASH（U+2013）。念のため EM DASH・ハイフンも受け付ける。
/// 後ろに「（デフォルト）」「(Default)」などが付くことがある（全角・半角のどちらの括弧も受ける）。
/// コードは完全一致で比べる（en が en-GB に当たらないように）。
/// 言語名にハイフンを含んでも（「Foo-Bar – en」）、末尾の区切りの後ろをコードとして読む。
/// そのため、コードの後ろに続く部分（rest）は、空白の後に区切りが来る形を受け付けない。
/// 言語名とコードの形は日本語・英語の画面で同じ（「日本語 – ja」「English – en (Default)」）なので、
/// 文言セットから使うのは既定の言語の表記（[`DashboardText::default_locale_marker`]）だけ。
pub fn parse_locale_option(t: &DashboardText, text: Option<&str>) -> Option<LocaleOption> {
    let text = text?;
    if text.trim().is_empty() {
        return None;
    }
    if text.contains('\n') {
        // 選択肢の innerText にアイコン等の行が混ざる場合に備え、解釈できた最後の行を使う
        return text
            .split('\n')
            .rev()
            .find_map(|line| parse_locale_option(t, Some(line)));
    }
    // 固定の正規表現は初回だけコンパイルする（LazyLock は初回参照時に 1 度だけ初期化され、スレッド安全）
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?P<name>.+?)\s*[–—-]\s*(?P<code>[A-Za-z]{2,3}(?:[-_][A-Za-z0-9]{2,8})*)(?P<rest>(?:\s*[（(]|\s+[^\s–—-]).*)?$")
            .expect("固定の正規表現")
    });
    let caps = RE.captures(text.trim())?;
    let code = caps["code"].replace('_', "-");
    let rest = caps.name("rest").map(|m| m.as_str()).unwrap_or("");
    Some(LocaleOption {
        name: caps["name"].trim().to_string(),
        code,
        // 「（デフォルト）」「(Default)」表記の判定。文言は text.rs に集めている。
        // 英語の大文字小文字の揺れ（"(default)"）に備えて区別しない（日本語には影響しない）
        is_default: contains_ic(rest, t.default_locale_marker),
    })
}

/// コンボボックスの表示テキストから、いま選ばれているロケールを読む。
/// 表示は「言語\n英語 – en （デフォルト）」のように複数行のことがあるので、最後に解釈できた行を使う
pub fn current_locale_code(t: &DashboardText, combobox: &ElementInfo) -> Option<String> {
    combobox
        .text
        .split('\n')
        .rev()
        .find_map(|line| parse_locale_option(t, Some(line)))
        .map(|p| p.code)
}

/// 言語が 1 つだけのアイテムの言語コード。
///
/// 選択欄の表示がコード付き（「日本語 – ja」）なら複数言語のアイテムなので None。
/// コードなしの言語名（「日本語」）だけなら、[`DashboardText::single_locale_names`] で対応するコードを返す。
/// 表示の最後の行（ラベル「言語」の繰り返しの後にある現在値）を、前後の空白を除いて完全一致で比べる。
/// 対応表に無い言語名も None（呼び出し側が「解釈できない」として止める）
pub fn single_locale_code(t: &DashboardText, combobox: &ElementInfo) -> Option<String> {
    if current_locale_code(t, combobox).is_some() {
        return None;
    }
    let shown = combobox
        .text
        .split('\n')
        .map(str::trim)
        .rfind(|line| !line.is_empty())?;
    t.single_locale_names
        .iter()
        .find(|(name, _)| *name == shown)
        .map(|(_, code)| (*code).to_string())
}

/// 選択肢一覧からロケールコードの一覧を作る（解釈できない行は無視、重複は除く）
pub fn locale_codes(t: &DashboardText, options: &[ElementInfo]) -> Vec<String> {
    let mut codes: Vec<String> = Vec::new();
    for o in options {
        if let Some(p) = parse_locale_option(t, Some(&o.text))
            && !codes.iter().any(|c| eq_ic(c, &p.code))
        {
            codes.push(p.code);
        }
    }
    codes
}

/// コードが完全一致する選択肢を 1 つ選ぶ
pub fn pick_locale_option<'a>(
    t: &DashboardText,
    options: &'a [ElementInfo],
    code: &str,
) -> Result<&'a ElementInfo> {
    exactly_one(
        options.iter().filter(|o| {
            parse_locale_option(t, Some(&o.text)).is_some_and(|p| eq_ic(&p.code, code))
        }),
        || {
            let have = locale_codes(t, options).join(", ");
            tr!(
                "dashboard.the_language_options_have_no_locale_available",
                code = code,
                have = have
            )
        },
        |n| {
            tr!(
                "dashboard.found_language_options_for_locale_cannot_identify",
                count = n,
                code = code
            )
        },
    )
}

/// 文言が完全一致するボタンを 1 つ選ぶ（前後の空白は無視）
pub fn pick_button<'a>(buttons: &'a [ElementInfo], text: &str) -> Result<&'a ElementInfo> {
    exactly_one(
        buttons.iter().filter(|b| b.text.trim() == text),
        || tr!("dashboard.the_button_was_not_found", text = text),
        |n| {
            tr!(
                "dashboard.found_buttons_cannot_identify_which_one_to",
                count = n,
                text = text
            )
        },
    )
}

/// ラベルで URL 欄を 1 つ選ぶ。空白の有無（「公式 URL」と「公式URL」）は区別しない
pub fn pick_field_by_label<'a>(
    t: &DashboardText,
    inputs: &'a [ElementInfo],
    field: ListingField,
) -> Result<&'a ElementInfo> {
    let Some(label) = t.field_label(field) else {
        return Err(Error::Dashboard(tr!(
            "dashboard.the_description_field_is_identified_by_its"
        )));
    };
    // 言語欄と同じ理由で、ラベルの 1 行が完全一致するものだけを選ぶ（親要素の説明文に別の欄名が含まれても当たらない）。
    exactly_one(
        inputs
            .iter()
            .filter(|i| has_label_line(Some(&i.label), label)),
        || tr!("dashboard.the_input_field_was_not_found", label = label),
        |n| {
            tr!(
                "dashboard.found_input_fields_cannot_identify_which_one",
                count = n,
                label = label
            )
        },
    )
}

/// 説明欄（textarea）を 1 つ選ぶ
pub fn pick_description(textareas: &[ElementInfo]) -> Result<&ElementInfo> {
    exactly_one(
        textareas,
        || tr!("dashboard.the_description_field_textarea_was_not_found"),
        |n| {
            tr!(
                "dashboard.found_textareas_cannot_identify_the_description_field",
                count = n
            )
        },
    )
}

/// 書き込み先として使える入力欄か確かめる（不可ならエラー）
pub fn ensure_writable(element: &ElementInfo, field: ListingField) -> Result<()> {
    let kind = if field == ListingField::Description {
        TextInputKind::TextArea
    } else {
        TextInputKind::SingleLine
    };
    ensure_text_input_writable(element, kind, field.display_name())
}

/// 書き込み先の入力欄の形（textarea の検査を 1 行入力へ広げないため、種類を明示して分ける）
enum TextInputKind {
    /// `textarea`
    TextArea,
    /// `input` の 1 行テキスト（type が空・`text`・`url`）
    SingleLine,
}

/// 入力欄の形が `kind` のとおりで、編集できることを確かめる。
/// 形が違えば `Dashboard`、無効・読み取り専用なら `WriteBlocked`（掲載情報の欄とプライバシータブの欄で共通）
fn ensure_text_input_writable(
    element: &ElementInfo,
    kind: TextInputKind,
    name: &str,
) -> Result<()> {
    let ok = match kind {
        TextInputKind::TextArea => element.tag == "textarea",
        TextInputKind::SingleLine => {
            element.tag == "input" && matches!(element.r#type.as_str(), "" | "text" | "url")
        }
    };
    if !ok {
        return Err(Error::Dashboard(tr!(
            "dashboard.the_field_is_not_a_text_input",
            name = name,
            tag = element.tag,
            input_type = element.r#type
        )));
    }
    if element.disabled || element.read_only {
        return Err(Error::WriteBlocked(tr!(
            "dashboard.the_field_cannot_be_edited",
            name = name
        )));
    }
    Ok(())
}

/// 常設の案内通知を除いた結果メッセージの一覧（案内通知の語が無い言語では除外しない）
pub fn result_messages<S: AsRef<str>>(t: &DashboardText, messages: &[S]) -> Vec<String> {
    messages
        .iter()
        .map(|m| m.as_ref().trim().to_string())
        .filter(|m| !m.is_empty() && !t.guide_notice_marker.is_some_and(|g| m.contains(g)))
        .collect()
}

/// 掲載情報の URL 欄（公式・ホームページ・サポート）。審査送信前の空欄の確認で読む対象
pub const URL_FIELDS: [ListingField; 3] = [
    ListingField::OfficialUrl,
    ListingField::HomepageUrl,
    ListingField::SupportUrl,
];

/// 画面から読んだ URL 欄の値のうち、空（空白だけを含む）の欄を元の並びのまま返す。
/// CWS はホームページ URL が空だと審査に送信できないので、送信前の確認と、送信ボタンが無効なときの原因表示に使う
pub fn blank_url_fields(values: &[(ListingField, String)]) -> Vec<ListingField> {
    values
        .iter()
        .filter(|(_, v)| v.trim().is_empty())
        .map(|(f, _)| *f)
        .collect()
}

/// 送信ボタンが無効で止まるときのエラー文。基本の文に、空欄の URL 欄の名前と、画面に出ている理由・警告メッセージを添える
/// （どちらも無ければ基本の文のまま）。`shown` は `result_messages` を通した一覧
pub fn submit_blocked_message(base: &str, blank: &[ListingField], shown: &[String]) -> String {
    let mut text = base.to_string();
    if !blank.is_empty() {
        let names = blank
            .iter()
            .map(|f| f.display_name())
            .collect::<Vec<_>>()
            .join(trs!("cli.name_separator"));
        text.push_str(&tr!("dashboard.empty_url_fields", names = names));
    }
    text.push_str(&shown_suffix(shown));
    text
}

/// 画面に出ている理由・警告メッセージ（`result_messages` を通した一覧）を、エラー文の末尾に足す文にする。
/// 1 件も無ければ空文字
pub(crate) fn shown_suffix(shown: &[String]) -> String {
    if shown.is_empty() {
        return String::new();
    }
    let joined = shown.join(" / ");
    tr!("dashboard.shown", joined = joined)
}

/// 1 つのメッセージが成功の語 `keyword` を表しているか。
///
/// - 日本語（`match_whole_word` が false）: 従来どおりの部分一致（実画面で確認した判定を変えない）
/// - 英語: 大文字小文字を区別しない単語単位の一致（"unsaved" の中の "saved" に当たらない）
/// - どちらも、[`DashboardText::failure_markers`] の語（"not"・"fail" など）を含むメッセージは成功と見なさない
///   （"could not be saved" を成功と取り違えない。日本語は空なので影響しない）
pub fn message_matches(t: &DashboardText, message: &str, keyword: &str) -> bool {
    let hit = if t.match_whole_word {
        contains_word_ic(message, keyword)
    } else {
        message.contains(keyword)
    };
    hit && !t.failure_markers.iter().any(|f| contains_ic(message, f))
}

/// 結果メッセージの中に、成功の語 `keyword` を表すものがあるか（[`message_matches`]）
pub fn has_message<S: AsRef<str>>(t: &DashboardText, messages: &[S], keyword: &str) -> bool {
    result_messages(t, messages)
        .iter()
        .any(|m| message_matches(t, m, keyword))
}

/// 大文字小文字を区別しない単語単位の一致（前後が英数字でない位置に `word` がある）
fn contains_word_ic(haystack: &str, word: &str) -> bool {
    let h = haystack.to_lowercase();
    let w = word.to_lowercase();
    if w.is_empty() {
        return false;
    }
    let mut from = 0;
    while let Some(off) = h[from..].find(&w) {
        let start = from + off;
        let end = start + w.len();
        let before = h[..start].chars().next_back();
        let after = h[end..].chars().next();
        let boundary = |c: Option<char>| !c.is_some_and(char::is_alphanumeric);
        if boundary(before) && boundary(after) {
            return true;
        }
        // 一致した先頭の次の文字から探し直す（UTF-8 の文字境界に合わせる）
        from = start + h[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// ページ本文から「ステータス: …」の値を取り出す。見つからなければ None
pub fn parse_status(t: &DashboardText, body_text: Option<&str>) -> Option<String> {
    let body = body_text.filter(|b| !b.is_empty())?;
    // 正規表現は言語ごとに初回だけコンパイルする（文言セットは 2 つだけなので static を言語ごとに持つ）
    static JA_RE: LazyLock<Regex> = LazyLock::new(|| status_regex(DashboardLang::Ja.text()));
    static EN_RE: LazyLock<Regex> = LazyLock::new(|| status_regex(DashboardLang::En.text()));
    let re = match t.lang {
        DashboardLang::Ja => &*JA_RE,
        DashboardLang::En => &*EN_RE,
    };
    re.captures(body).map(|c| c["status"].trim().to_string())
}

/// ステータス行の正規表現を組み立てる。
///
/// ラベルの文言は text.rs から組み立てる（正規表現の特殊文字を含んでも壊れないよう escape する）。
/// 区切りは半角の「:」と全角の「：」の両方を受け付ける（実画面の表記ゆれに備える）。
/// `status_at_line_start` の言語（英語）は、ラベルを行頭（前の空白は可）に限る。
/// 値は区切りと同じ行に限る。区切りの後ろの空白に改行を含めず、値は空白以外の文字で始める
/// （値が空のとき、次の行を値として読まないため）。
fn status_regex(t: &DashboardText) -> Regex {
    let prefix = if t.status_at_line_start {
        r"(?m)^[ \t]*"
    } else {
        ""
    };
    Regex::new(&format!(
        r"{prefix}{}\s*[:：][^\S\n]*(?P<status>[^\s][^\n]*)",
        regex::escape(t.status_label)
    ))
    .expect("固定の正規表現")
}

/// コンボボックスが「言語」に触れているか（ラベルか表示テキストに、空白を無視して「言語」を含む）。
///
/// [`pick_language_combobox`]（行単位の完全一致）より緩い、部分一致の条件。
/// 編集画面の待ち条件（`item_page` の `wait_for_editor_ready`）で、言語の選択欄が描画されたかの目安として使う。
/// ここでは特定（1 つに絞る）は要らないので、緩い条件で足りる。
pub fn mentions_language_label(t: &DashboardText, c: &ElementInfo) -> bool {
    contains_ignoring_space(Some(&c.label), t.language_label)
        || contains_ignoring_space(Some(&c.text), t.language_label)
}

/// 編集画面から集めた要素で、書き込み可否の判断材料（[`ItemPageState`]）を組み立てる。
///
/// CDP での収集（本文 → textarea → ボタンの順）は `item_page` 側に残し、ここは導出だけを行う（ブラウザなしでテストするため）。
/// - 説明欄: textarea がちょうど 1 つのときだけ「見つかった」とし、その 1 つが disabled / readOnly でなければ編集可
/// - 保存ボタン: 文言が「下書きとして保存する」と完全一致（前後空白は無視）するものがちょうど 1 つのときだけ「見つかった」とし、
///   その 1 つが disabled でなければ押せる
///
/// `textareas[0]` / `saves[0]` は `len() == 1 &&` の短絡評価で、要素があるときだけ読む。
pub fn item_page_state(
    t: &DashboardText,
    status: Option<String>,
    textareas: &[ElementInfo],
    buttons: &[ElementInfo],
) -> ItemPageState {
    let saves: Vec<&ElementInfo> = buttons
        .iter()
        .filter(|b| b.text.trim() == t.save_draft_button)
        .collect();
    ItemPageState {
        status_text: status,
        description_found: textareas.len() == 1,
        description_editable: textareas.len() == 1
            && !textareas[0].disabled
            && !textareas[0].read_only,
        save_button_found: saves.len() == 1,
        save_button_enabled: saves.len() == 1 && !saves[0].disabled,
    }
}

/// 審査送信の確認ダイアログにある「自動的に公開する」チェックの状態を読む（読むだけで変えない）。
///
/// - ラベルに「自動的に公開する」を含む（空白と大文字小文字は無視）チェックボックスがあれば、その状態（先頭のもの）
/// - 無ければ、チェックボックスがちょうど 1 つのときだけその状態
/// - それ以外は不明（None）
///
/// ラベルが一致した要素の状態が分からない（`checked` が None）ときは、チェックボックスが 1 つでも None を返す
/// （ラベルで見つけた要素を優先し、別の判断に切り替えない）。
pub fn auto_publish_state(t: &DashboardText, checks: &[ElementInfo]) -> Option<bool> {
    // 英語のラベルは文頭で大文字になりうる（"Automatically publish …"）ので大文字小文字を区別しない。日本語には影響しない
    let marker = remove_white_space(t.auto_publish_marker).to_lowercase();
    match checks.iter().find(|c| {
        remove_white_space(&c.label)
            .to_lowercase()
            .contains(&marker)
    }) {
        Some(c) => c.checked,
        None if checks.len() == 1 => checks[0].checked,
        None => None,
    }
}

/// 改行区切りのラベル文字列のどれか 1 行が、`label` と完全一致するか（空白の有無は無視）。
///
/// ラベル候補には「その欄だけを含む最大の祖先」の文字列も入るため、部分一致だと説明文中の語に誤って当たる。
/// 実画面ではラベルが単独の行（aria-labelledby の要素や aria-label）として現れるので、行単位の完全一致で十分に特定できる。
pub fn has_label_line(labels: Option<&str>, label: &str) -> bool {
    let Some(labels) = labels else { return false };
    let target = remove_white_space(label);
    labels
        .split('\n')
        .any(|line| remove_white_space(line) == target)
}

/// 空白を無視した部分一致
pub fn contains_ignoring_space(haystack: Option<&str>, needle: &str) -> bool {
    haystack.is_some_and(|h| remove_white_space(h).contains(&remove_white_space(needle)))
}

fn remove_white_space(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

// ───────── 掲載画像・「プライバシー」タブ・カテゴリ（主題ごとのファイルへ分けたもの。公開の道筋は変えない）─────────

mod category;
mod create;
mod distribution;
mod images;
mod language;
mod privacy;

pub use category::*;
pub use create::*;
pub use distribution::*;
pub use images::*;
pub use language::*;
pub use privacy::*;
