// snapshot()（失敗時の診断用テキスト スナップショット）の振る舞いを、偽 DOM（fake-dom.ts）で確かめる。
//
// 種別は純粋関数の形: 木を作り、snapshot() を 1 回呼び、出力の行を全体で比べる（1 テスト 1 例）。
// 偽 DOM はレイアウトを持たないので、矩形は既定の @0,0,100,20 を使い、表示状態は要素ごとに指定する。
// 実ブラウザの innerText・レイアウト・shadow DOM の実挙動は、ここでは確かめない（ブラウザでしか証明できない）。

import { describe, expect, test } from "bun:test";
import { el, FakeEl, loadApi, page, type PageOpts } from "./fake-dom";

/** 偽 DOM を据えて dist を評価し、snapshot() の出力を返す（評価ごとに window を作り直す） */
function snapshotOf(body: FakeEl, opts: PageOpts = {}): string {
  return loadApi(body, opts).snapshot();
}

/** ヘッダー（--- まで）を除いた本体の行 */
function bodyLines(out: string): string[] {
  const lines = out.split("\n");
  return lines.slice(lines.indexOf("---") + 1).filter((l) => l !== "");
}

/** 本体の行を、page(...) の子から作って返す */
function linesOf(...children: ConstructorParameters<typeof FakeEl>[3]): string[] {
  return bodyLines(snapshotOf(page(...children)));
}

const R = "@0,0,100,20";

describe("ヘッダー", () => {
  test("何も無い画面は、ヘッダーだけを出す", () => {
    expect(snapshotOf(page())).toEqual(
      [
        "# Edictora page snapshot (text)",
        "url: https://example.test/devconsole/PUB123/item/edit",
        'title: "Title"',
        'lang: "ja"',
        "viewport: 1280x900",
        "readyState: complete",
        'format: <role> "<name>" value="<value>" {<state>...} @x,y,w,h  (indent = nesting; text "..." = plain text; invisible elements omitted except option / file-input marked {hidden})',
        "---",
        "",
        "",
      ].join("\n"),
    );
  });

  test("タイトルが空なら空文字の引用", () => {
    const out = snapshotOf(page(), { title: "" });
    expect(out.split("\n")[2]).toEqual('title: ""');
  });

  test("長いタイトルは 2,000 文字で切り、元の文字数を添える", () => {
    const out = snapshotOf(page(), { title: "t".repeat(2500) });
    expect(out.split("\n")[2]).toEqual(`title: "${"t".repeat(2000)}...(2500 chars)"`);
  });

  test("body が無い文書は documentElement からたどる", () => {
    const html = el("html", {}, { rect: [0, 0, 1280, 900], props: { lang: "en" } }, el("button", {}, {}, "Go"));
    const out = loadApi(null, { documentElement: html }).snapshot();
    expect(bodyLines(out)).toEqual([`button "Go" ${R}`]);
  });
});

describe("役割（暗黙）", () => {
  test.each([
    ["button", "button"],
    ["dialog", "dialog"],
    ["nav", "navigation"],
    ["main", "main"],
    ["header", "banner"],
    ["footer", "contentinfo"],
    ["aside", "complementary"],
    ["form", "form"],
    ["ul", "list"],
    ["ol", "list"],
    ["li", "listitem"],
    ["table", "table"],
    ["tr", "row"],
    ["td", "cell"],
    ["th", "columnheader"],
    ["progress", "progressbar"],
    ["option", "option"],
    ["details", "group"],
    ["article", "article"],
    ["img", "img"],
  ])("<%s> は %s", (tag, role) => {
    expect(linesOf(el(tag))).toEqual([`${role} ${R}`]);
  });

  test.each([
    ["h1", "heading[1]"],
    ["h2", "heading[2]"],
    ["h3", "heading[3]"],
    ["h4", "heading[4]"],
    ["h5", "heading[5]"],
    ["h6", "heading[6]"],
  ])("<%s> は %s", (tag, role) => {
    expect(linesOf(el(tag))).toEqual([`${role} ${R}`]);
  });

  test("<textarea> は textbox", () => {
    expect(linesOf(el("textarea"))).toEqual([`textbox value="" ${R}`]);
  });

  test("<select> は combobox", () => {
    expect(linesOf(el("select"))).toEqual([`combobox value="" ${R}`]);
  });

  test("意味の無いタグ（div）は行を出さず、中の文字列だけを出す", () => {
    expect(linesOf(el("div", {}, {}, "plain"))).toEqual(['text "plain"']);
  });

  test("href のある a は link", () => {
    expect(linesOf(el("a", { href: "/x" }, {}, "Link"))).toEqual([`link "Link" ${R}`]);
  });

  test("href の無い a は行を出さない", () => {
    expect(linesOf(el("a", {}, {}, "no href"))).toEqual(['text "no href"']);
  });

  test("名前の無い section は行を出さない", () => {
    expect(linesOf(el("section", {}, {}, "a"))).toEqual(['text "a"']);
  });

  test("aria-label のある section は region", () => {
    expect(linesOf(el("section", { "aria-label": "R" }, {}, "b"))).toEqual([`region "R" ${R}`, '  text "b"']);
  });

  test("aria-labelledby のある section は region", () => {
    const heading = el("span", {}, {}, "Heading");
    const section = el("section", { "aria-labelledby": "h" }, {}, "b");
    const out = snapshotOf(page(section), { ids: { h: heading } });
    expect(bodyLines(out)).toEqual([`region "Heading" ${R}`, '  text "b"']);
  });

});

describe("役割（input / select）", () => {
  test.each([
    [{}, "textbox"],
    [{ type: "text" }, "textbox"],
    [{ type: "TEXT" }, "textbox"],
    [{ type: "email" }, "textbox"],
    [{ type: "button" }, "button"],
    [{ type: "submit" }, "button"],
    [{ type: "reset" }, "button"],
    [{ type: "image" }, "button"],
    [{ type: "radio" }, "radio"],
    [{ type: "range" }, "slider"],
    [{ type: "number" }, "spinbutton"],
    [{ type: "file" }, "file-input"],
    [{ list: "opts" }, "combobox"],
    [{ type: "number", list: "opts" }, "spinbutton"],
  ])("input %o は %s", (attrs, role) => {
    const lines = linesOf(el("input", attrs));
    expect(lines[0].split(" ")[0]).toEqual(role);
  });

  test("input[type=checkbox] は checkbox", () => {
    expect(linesOf(el("input", { type: "checkbox" }))).toEqual([`checkbox {checked=false} ${R}`]);
  });

  test("input[type=hidden] は行を出さない", () => {
    expect(linesOf(el("input", { type: "hidden" }))).toEqual([]);
  });

  test("通常の select は combobox", () => {
    expect(linesOf(el("select", { "aria-label": "S" }, { props: { size: 1 } }))).toEqual([
      `combobox "S" value="" ${R}`,
    ]);
  });

  test("multiple の select は listbox", () => {
    expect(linesOf(el("select", { "aria-label": "S" }, { props: { multiple: true } }))).toEqual([
      `listbox "S" value="" ${R}`,
    ]);
  });

  test("size が 2 以上の select は listbox", () => {
    expect(linesOf(el("select", { "aria-label": "S" }, { props: { size: 2 } }))).toEqual([
      `listbox "S" value="" ${R}`,
    ]);
  });
});

describe("役割（role 属性）", () => {
  test("role 属性は暗黙の役割より優先する", () => {
    expect(linesOf(el("button", { role: "tab" }, {}, "T1"))).toEqual([`tab "T1" ${R}`]);
  });

  test("role=combobox の div は子の文字列を字下げして出す", () => {
    expect(linesOf(el("div", { role: "combobox", "aria-expanded": "false" }, {}, "Pick"))).toEqual([
      `combobox {expanded=false} ${R}`,
      '  text "Pick"',
    ]);
  });

  test("role が複数の語なら先頭の語を使う", () => {
    expect(linesOf(el("div", { role: "tab button" }, {}, "T"))).toEqual([`tab "T" ${R}`]);
  });

  test("role の前後の空白は無視する", () => {
    expect(linesOf(el("div", { role: "  tab " }, {}, "T"))).toEqual([`tab "T" ${R}`]);
  });

  test("空白だけの role は暗黙の役割に戻る", () => {
    expect(linesOf(el("button", { role: "  " }, {}, "B"))).toEqual([`button "B" ${R}`]);
  });

  test.each(["presentation", "none", "generic"])("role=%s は行を出さず、子へ畳む", (role) => {
    expect(linesOf(el("div", { role }, {}, el("button", {}, {}, "inner")))).toEqual([`button "inner" ${R}`]);
  });

  test("role=presentation は暗黙の役割にも頼らない", () => {
    expect(linesOf(el("button", { role: "presentation" }, {}, "plain"))).toEqual(['text "plain"']);
  });
});

describe("見出しの段階", () => {
  test("aria-level は tag の段階より優先する", () => {
    expect(linesOf(el("h2", { "aria-level": "4" }, {}, "T"))).toEqual([`heading[4] "T" ${R}`]);
  });

  test("role=heading の div は aria-level を使う", () => {
    expect(linesOf(el("div", { role: "heading", "aria-level": "3" }, {}, "T"))).toEqual([`heading[3] "T" ${R}`]);
  });

  test("段階の分からない role=heading は段階なし", () => {
    expect(linesOf(el("div", { role: "heading" }, {}, "T"))).toEqual([`heading "T" ${R}`]);
  });

  test("role=heading の h2 は tag の段階を使う", () => {
    expect(linesOf(el("h2", { role: "heading" }, {}, "T"))).toEqual([`heading[2] "T" ${R}`]);
  });
});

describe("名前", () => {
  const ids = () => ({ lab: el("span", {}, {}, "By labelledby") });
  const label = () => el("label", {}, {}, "LBL");

  test("aria-label が最優先", () => {
    const input = el("input", { "aria-label": "AL", "aria-labelledby": "lab" }, { props: { labels: [label()] } });
    expect(bodyLines(snapshotOf(page(input), { ids: ids() }))).toEqual([`textbox "AL" value="" ${R}`]);
  });

  test("aria-label が空白だけなら aria-labelledby", () => {
    const input = el("input", { "aria-label": "  ", "aria-labelledby": "lab" });
    expect(bodyLines(snapshotOf(page(input), { ids: ids() }))).toEqual([`textbox "By labelledby" value="" ${R}`]);
  });

  test("aria-labelledby の次は label 要素", () => {
    const input = el("input", { "aria-labelledby": "missing" }, { props: { labels: [label()] } });
    expect(bodyLines(snapshotOf(page(input), { ids: ids() }))).toEqual([`textbox "LBL" value="" ${R}`]);
  });

  test("aria-labelledby の複数の id は空白 1 つでつなぐ", () => {
    const input = el("input", { "aria-labelledby": "a b" });
    const named = { a: el("span", {}, {}, "A"), b: el("span", {}, {}, "B") };
    expect(bodyLines(snapshotOf(page(input), { ids: named }))).toEqual([`textbox "A B" value="" ${R}`]);
  });

  test("label 要素の文字列が空白だけなら placeholder", () => {
    const input = el("input", { placeholder: "PH" }, { props: { labels: [el("label", {}, {}, "  ")] } });
    expect(linesOf(input)).toEqual([`textbox "PH" value="" ${R}`]);
  });

  test("placeholder は title より優先する", () => {
    expect(linesOf(el("input", { placeholder: "PH", title: "TT" }))).toEqual([`textbox "PH" value="" ${R}`]);
  });

  test("placeholder が無ければ title", () => {
    expect(linesOf(el("input", { title: "TT" }))).toEqual([`textbox "TT" value="" ${R}`]);
  });

  test("img は alt を名前にする", () => {
    expect(linesOf(el("img", { alt: "ALT", src: "a.png" }))).toEqual([`img "ALT" ${R}`]);
  });

  test("alt の無い img は内容を名前にせず title を使う", () => {
    expect(linesOf(el("img", { title: "TT" }, {}, "ignored"))).toEqual([`img "TT" ${R}`]);
  });

  test("button は内容を名前にする", () => {
    expect(linesOf(el("button", {}, {}, "Content"))).toEqual([`button "Content" ${R}`]);
  });

  test("内容で名前が決まる role でも aria-label が内容より優先する", () => {
    expect(linesOf(el("button", { "aria-label": "AL" }, {}, "Content"))).toEqual([`button "AL" ${R}`]);
  });

  test("内容で名前が決まらない role（textbox の div）は内容を名前にしない", () => {
    expect(linesOf(el("div", { role: "textbox" }, {}, "body"))).toEqual([`textbox ${R}`, '  text "body"']);
  });

  test("名前の空白は 1 つにまとめ、改行は出さない", () => {
    expect(linesOf(el("button", {}, {}, "  a \n  b  "))).toEqual([`button "a b" ${R}`]);
  });

  test("名前の引用符は JSON のようにエスケープする", () => {
    expect(linesOf(el("button", { "aria-label": 'say "hi"' }))).toEqual([`button "say \\"hi\\"" ${R}`]);
  });

  test("名前が 2,000 文字を超えたら切って元の文字数を添える", () => {
    expect(linesOf(el("button", { "aria-label": "n".repeat(2001) }))).toEqual([
      `button "${"n".repeat(2000)}...(2001 chars)" ${R}`,
    ]);
  });

  test("名前がちょうど 2,000 文字なら切らない", () => {
    expect(linesOf(el("button", { "aria-label": "n".repeat(2000) }))).toEqual([
      `button "${"n".repeat(2000)}" ${R}`,
    ]);
  });
});

describe("値", () => {
  test("textarea は値の改行を \\n で出し、子の初期テキストは出さない", () => {
    expect(linesOf(el("textarea", { "aria-label": "D" }, { props: { value: "L1\nL2" } }, "initial text"))).toEqual([
      `textbox "D" value="L1\\nL2" ${R}`,
    ]);
  });

  test("input の値は引用して出す", () => {
    expect(linesOf(el("input", { "aria-label": "I" }, { props: { value: "v" } }))).toEqual([
      `textbox "I" value="v" ${R}`,
    ]);
  });

  test("空の input は value=\"\" を出す", () => {
    expect(linesOf(el("input", { "aria-label": "I" }))).toEqual([`textbox "I" value="" ${R}`]);
  });

  test("値の引用符は JSON のようにエスケープする", () => {
    expect(linesOf(el("input", { "aria-label": "I" }, { props: { value: 'a"b' } }))).toEqual([
      `textbox "I" value="a\\"b" ${R}`,
    ]);
  });

  test("password は (masked) だけで、文字数も出さない", () => {
    expect(linesOf(el("input", { type: "password" }, { props: { value: "secret!" } }))).toEqual([
      `textbox value="(masked)" ${R}`,
    ]);
  });

  test.each(["checkbox", "radio", "button", "submit", "reset", "image", "file"])(
    "input[type=%s] は値を出さない",
    (type) => {
      const line = linesOf(el("input", { type }, { props: { value: "v" } }))[0];
      expect(line.includes("value=")).toBe(false);
    },
  );

  test("select は選択中の選択肢の文字列を「, 」でつなぎ、子の option はたどらない", () => {
    const sel = el(
      "select",
      { "aria-label": "S" },
      { props: { selectedOptions: [el("option", {}, {}, "Two"), el("option", {}, {}, "Three")] } },
      el("option", {}, {}, "One"),
    );
    expect(linesOf(sel)).toEqual([`combobox "S" value="Two, Three" ${R}`]);
  });

  test("select の選択肢の空白は 1 つにまとめる", () => {
    const sel = el(
      "select",
      { "aria-label": "S" },
      { props: { selectedOptions: [el("option", {}, {}, " A \n B ")] } },
    );
    expect(linesOf(sel)).toEqual([`combobox "S" value="A B" ${R}`]);
  });

  test("選ばれた選択肢が無い select は空の値", () => {
    expect(linesOf(el("select", { "aria-label": "S" }, { props: { size: 1 } }))).toEqual([
      `combobox "S" value="" ${R}`,
    ]);
  });

  test("入力欄でない要素（role=textbox の div）は値を出さない", () => {
    expect(linesOf(el("div", { role: "textbox", "aria-label": "T" }, { props: { value: "v" } }))).toEqual([
      `textbox "T" ${R}`,
    ]);
  });

  test("値が 2,001 文字なら 2,000 文字で切って元の文字数を添える", () => {
    expect(linesOf(el("textarea", { "aria-label": "D" }, { props: { value: "a".repeat(2001) } }))).toEqual([
      `textbox "D" value="${"a".repeat(2000)}...(2001 chars)" ${R}`,
    ]);
  });

  test("値がちょうど 2,000 文字なら切らない", () => {
    expect(linesOf(el("textarea", { "aria-label": "D" }, { props: { value: "a".repeat(2000) } }))).toEqual([
      `textbox "D" value="${"a".repeat(2000)}" ${R}`,
    ]);
  });

  test("本文の素の文字列も 2,000 文字で切る", () => {
    expect(linesOf("b".repeat(2500))).toEqual([`text "${"b".repeat(2000)}...(2500 chars)"`]);
  });
});

describe("状態", () => {
  test("disabled プロパティ", () => {
    expect(linesOf(el("button", {}, { props: { disabled: true } }, "B"))).toEqual([`button "B" {disabled} ${R}`]);
  });

  test("aria-disabled だけでも disabled", () => {
    expect(linesOf(el("div", { role: "button", "aria-disabled": "true" }, {}, "D"))).toEqual([
      `button "D" {disabled} ${R}`,
    ]);
  });

  test("aria-disabled=false は disabled にしない", () => {
    expect(linesOf(el("div", { role: "button", "aria-disabled": "false" }, {}, "D"))).toEqual([`button "D" ${R}`]);
  });

  test("readOnly プロパティ", () => {
    expect(linesOf(el("input", { "aria-label": "I" }, { props: { readOnly: true } }))).toEqual([
      `textbox "I" value="" {readonly} ${R}`,
    ]);
  });

  test("aria-readonly だけでも readonly", () => {
    expect(linesOf(el("div", { role: "textbox", "aria-readonly": "true" }))).toEqual([`textbox {readonly} ${R}`]);
  });

  test("required プロパティ", () => {
    expect(linesOf(el("input", { "aria-label": "I" }, { props: { required: true } }))).toEqual([
      `textbox "I" value="" {required} ${R}`,
    ]);
  });

  test("aria-required だけでも required", () => {
    expect(linesOf(el("div", { role: "textbox", "aria-required": "true" }))).toEqual([`textbox {required} ${R}`]);
  });

  test.each(["expanded", "selected", "pressed", "current", "invalid", "haspopup", "busy"])(
    "aria-%s は値つきで出す",
    (name) => {
      expect(linesOf(el("div", { role: "button", [`aria-${name}`]: "x" }))).toEqual([`button {${name}=x} ${R}`]);
    },
  );

  test("aria-expanded=false も出す（値のあるものはすべて）", () => {
    expect(linesOf(el("div", { role: "button", "aria-expanded": "false" }))).toEqual([
      `button {expanded=false} ${R}`,
    ]);
  });

  test("チェックされた checkbox は checked=true", () => {
    expect(linesOf(el("input", { type: "checkbox" }, { props: { checked: true } }))).toEqual([
      `checkbox {checked=true} ${R}`,
    ]);
  });

  test("チェックされていない radio は checked=false", () => {
    expect(linesOf(el("input", { type: "radio" }))).toEqual([`radio {checked=false} ${R}`]);
  });

  test("role=checkbox の div は aria-checked の値を出す", () => {
    expect(linesOf(el("div", { role: "checkbox", "aria-checked": "mixed" }, {}, "X"))).toEqual([
      `checkbox "X" {checked=mixed} ${R}`,
    ]);
  });

  test("aria-checked の無い role=checkbox の div は checked を出さない", () => {
    expect(linesOf(el("div", { role: "checkbox" }, {}, "X"))).toEqual([`checkbox "X" ${R}`]);
  });

  test("フォーカスのある要素は focused", () => {
    const input = el("input", { "aria-label": "I" });
    expect(bodyLines(snapshotOf(page(input), { active: input }))).toEqual([`textbox "I" value="" {focused} ${R}`]);
  });

  test("data-value は引用して出す", () => {
    expect(linesOf(el("div", { role: "option", "data-value": "tools" }, {}, "Tools"))).toEqual([
      `option "Tools" {data-value="tools"} ${R}`,
    ]);
  });

  test("空の data-value は出さない", () => {
    expect(linesOf(el("div", { role: "option", "data-value": "" }, {}, "Tools"))).toEqual([`option "Tools" ${R}`]);
  });

  test("状態は disabled・readonly・required・aria-*・checked・focused・data-value の順に並ぶ", () => {
    const input = el(
      "input",
      {
        type: "checkbox",
        "aria-label": "I",
        "aria-expanded": "true",
        "aria-busy": "true",
        "data-value": "d",
      },
      { props: { disabled: true, readOnly: true, required: true, checked: true } },
    );
    expect(bodyLines(snapshotOf(page(input), { active: input }))).toEqual([
      `checkbox "I" {disabled readonly required expanded=true busy=true checked=true focused data-value="d"} ${R}`,
    ]);
  });
});

describe("表示状態", () => {
  test("display:none は部分木ごと省く", () => {
    expect(linesOf(el("div", {}, { display: "none" }, el("button", {}, {}, "gone")))).toEqual([]);
  });

  test("visibility:hidden は部分木ごと省く", () => {
    expect(linesOf(el("div", {}, { visibility: "hidden" }, el("button", {}, {}, "gone")))).toEqual([]);
  });

  test("0x0 は自分の行を省いて子へ降り、素の文字列は出さない", () => {
    const hidden = el(
      "div",
      { role: "listbox", "aria-label": "L" },
      { rect: [0, 0, 0, 0] },
      "hidden text",
      el("button", {}, { rect: [5, 6, 30, 10] }, "visible child"),
    );
    expect(linesOf(hidden)).toEqual(['button "visible child" @5,6,30,10']);
  });

  test("0x0 の option は {hidden} つきで残す", () => {
    const option = el("li", { role: "option", "data-value": "tools", "aria-selected": "true" }, { rect: [0, 0, 0, 0] }, "Tools");
    expect(linesOf(option)).toEqual(['option "Tools" {hidden selected=true data-value="tools"} @0,0,0,0']);
  });

  test("0x0 の input[type=file] は {hidden} つきで残す", () => {
    expect(linesOf(el("input", { type: "file" }, { rect: [0, 0, 0, 0] }))).toEqual(["file-input {hidden} @0,0,0,0"]);
  });

  test("0x0 のそのほかの役割（button）は行を出さない", () => {
    expect(linesOf(el("button", {}, { rect: [0, 0, 0, 0] }, "zero button"))).toEqual([]);
  });

  test("幅だけが 0 の要素も 0x0 と同じに扱う", () => {
    expect(linesOf(el("button", {}, { rect: [0, 0, 0, 20] }, "narrow"))).toEqual([]);
  });

  test("display:contents は枠を持たないが子を描画する", () => {
    const contents = el("div", {}, { display: "contents", rect: [0, 0, 0, 0] }, el("button", {}, {}, "in contents"));
    expect(linesOf(contents)).toEqual([`button "in contents" ${R}`]);
  });

  test("display:contents の中の文字列は、親が描画されていれば出す", () => {
    expect(linesOf(el("div", {}, { display: "contents" }, "t"))).toEqual(['text "t"']);
  });

  test("0x0 の親の display:contents の中の文字列は出さない", () => {
    const inner = el("div", {}, { display: "contents" }, "t");
    expect(linesOf(el("div", {}, { rect: [0, 0, 0, 0] }, inner))).toEqual([]);
  });

  test("空白だけの文字列は出さない", () => {
    expect(linesOf("  \n ")).toEqual([]);
  });

  test("文字列の空白は 1 つにまとめる", () => {
    expect(linesOf("a   b\n c")).toEqual(['text "a b c"']);
  });

  test.each(["script", "style", "noscript", "template", "head", "meta", "link"])("<%s> は出さない", (tag) => {
    expect(linesOf(el(tag, {}, {}, "hidden content"))).toEqual([]);
  });

  test("名前の無い svg は出さない", () => {
    expect(linesOf(el("svg", {}))).toEqual([]);
  });

  test("名前のある svg は img にする", () => {
    expect(linesOf(el("svg", { "aria-label": "Logo" }))).toEqual(['img "Logo"']);
  });

  test("0x0 の名前のある svg は出さない", () => {
    expect(linesOf(el("svg", { "aria-label": "Logo" }, { rect: [0, 0, 0, 0] }))).toEqual([]);
  });

  test("svg の中はたどらない", () => {
    expect(linesOf(el("svg", {}, {}, el("button", {}, {}, "in svg")))).toEqual([]);
  });
});

describe("字下げ", () => {
  test("ナビゲーション > リスト > リスト項目 > 文字列は 1 段ずつ字下げする", () => {
    expect(linesOf(el("nav", {}, {}, el("ul", {}, {}, el("li", {}, {}, el("span", {}, {}, "item")))))).toEqual([
      `navigation ${R}`,
      `  list ${R}`,
      `    listitem ${R}`,
      '      text "item"',
    ]);
  });

  test("役割の無い入れ子は字下げを増やさない", () => {
    const nested = el("div", {}, {}, el("div", {}, {}, el("button", {}, {}, "B")));
    expect(linesOf(nested)).toEqual([`button "B" ${R}`]);
  });
});

describe("shadowRoot・slot・iframe", () => {
  test("open な shadowRoot があれば、light DOM ではなくその中をたどる", () => {
    const host = el("div", {}, {}, el("button", {}, {}, "light"));
    host.shadowRoot = { childNodes: [el("button", {}, {}, "shadow")] };
    expect(linesOf(host)).toEqual([`button "shadow" ${R}`]);
  });

  test("slot は割り当てられたノードをたどる", () => {
    const slot = el("slot", {}, { props: { assignedNodes: () => [el("button", {}, {}, "assigned")] } }, el("button", {}, {}, "fallback"));
    expect(linesOf(slot)).toEqual([`button "assigned" ${R}`]);
  });

  test("割り当てが無い slot は子（フォールバック）をたどる", () => {
    const slot = el("slot", {}, { props: { assignedNodes: () => [] } }, el("button", {}, {}, "fallback"));
    expect(linesOf(slot)).toEqual([`button "fallback" ${R}`]);
  });

  test("同一オリジンの iframe は行（矩形つき）を出して中を 1 段字下げでたどる", () => {
    const frame = el("iframe", { title: "Inner" }, { rect: [1, 2, 300, 200] });
    frame.contentDocument = { body: el("body", {}, { rect: [0, 0, 300, 200] }, el("button", {}, {}, "in frame")) };
    expect(linesOf(frame)).toEqual(['iframe "Inner" @1,2,300,200', `  button "in frame" ${R}`]);
  });

  test("title の無い iframe は空の引用", () => {
    const frame = el("iframe", {}, { rect: [1, 2, 300, 200] });
    frame.contentDocument = { body: null };
    expect(linesOf(frame)).toEqual(['iframe "" @1,2,300,200']);
  });

  test("body の無い iframe は行だけを出す", () => {
    const frame = el("iframe", { title: "Empty" }, { rect: [1, 2, 300, 200] });
    frame.contentDocument = { body: null };
    expect(linesOf(frame)).toEqual(['iframe "Empty" @1,2,300,200']);
  });

  test("contentDocument が null の iframe は読めない印を付ける", () => {
    const frame = el("iframe", { title: "Blank" }, { rect: [1, 2, 300, 200] });
    frame.contentDocument = null;
    expect(linesOf(frame)).toEqual(['iframe "Blank" (not readable: cross-origin) @1,2,300,200']);
  });

  test("cross-origin の iframe（contentDocument が例外）は印と矩形だけ", () => {
    const frame = el("iframe", { title: "Ext" }, { rect: [1, 2, 300, 200] });
    Object.defineProperty(frame, "contentDocument", {
      get() {
        throw new Error("SecurityError");
      },
    });
    expect(linesOf(frame)).toEqual(['iframe "Ext" (not readable: cross-origin) @1,2,300,200']);
  });

  test("0x0 の iframe は行を出さず、中は字下げ 1 段でたどる", () => {
    const frame = el("iframe", { title: "Zero" }, { rect: [0, 0, 0, 0] });
    frame.contentDocument = { body: el("body", {}, { rect: [0, 0, 300, 200] }, el("button", {}, {}, "in frame")) };
    expect(linesOf(frame)).toEqual([`  button "in frame" ${R}`]);
  });
});

describe("上限と例外", () => {
  const manyButtons = () => Array.from({ length: 40000 }, (_, i) => el("button", {}, {}, `button number ${i}`));

  test("全体が 1,000,000 文字を超えたら、最後の行に印を付けて打ち切る", () => {
    const lines = bodyLines(snapshotOf(page(...manyButtons())));
    expect(lines[lines.length - 1]).toEqual("... (truncated: output size limit reached)");
  });

  test("打ち切っても、先頭の行は残る", () => {
    const lines = bodyLines(snapshotOf(page(...manyButtons())));
    expect(lines[0]).toEqual(`button "button number 0" ${R}`);
  });

  test("打ち切りの印は 1 回だけ付く", () => {
    const lines = bodyLines(snapshotOf(page(...manyButtons())));
    expect(lines.filter((l) => l.startsWith("... (truncated")).length).toBe(1);
  });

  test("本体は 1,000,000 文字以内に収まる", () => {
    const lines = bodyLines(snapshotOf(page(...manyButtons())));
    expect(lines.join("\n").length).toBeLessThanOrEqual(1_000_000 + 100);
  });

  const nested = (wrappers: number) => {
    let node: FakeEl = el("button", {}, {}, "deep");
    for (let i = 0; i < wrappers; i++) node = el("div", {}, {}, node);
    return node;
  };

  test("深さが上限ちょうど（80）なら出す", () => {
    expect(linesOf(nested(79))).toEqual([`button "deep" ${R}`]);
  });

  test("深さが上限（80）を 1 つ超えたら切って印を付ける", () => {
    expect(linesOf(nested(80))).toEqual(["... (truncated: depth limit reached)"]);
  });

  test("途中で例外が出たら、それまでの行に印を足して打ち切る", () => {
    const bad = el("div", {}, {});
    bad.getBoundingClientRect = () => {
      throw new Error("boom");
    };
    expect(linesOf(el("button", {}, {}, "before"), bad, el("button", {}, {}, "after"))).toEqual([
      `button "before" ${R}`,
      "... (snapshot error: boom)",
    ]);
  });

  test("Error でない値が投げられても、その文字列を印に使う", () => {
    const bad = el("div", {}, {});
    bad.getBoundingClientRect = () => {
      throw "plain string";
    };
    expect(linesOf(bad)).toEqual(["... (snapshot error: plain string)"]);
  });
});
