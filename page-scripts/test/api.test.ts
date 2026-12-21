// window.__edictora の API（snapshot 以外）の振る舞いを、偽 DOM（fake-dom.ts）で確かめる。
//
// 種別は純粋関数の形: 木を作り、API を 1 回呼び、戻り値を全体で比べる（1 テスト 1 例）。
// 収集の対象を選ぶ判断（どの要素を使うか）は Rust 側（selectors/）にあり、ここは「何を集め、何を返すか」だけを確かめる。
// 実ブラウザの innerText・レイアウト・ヒットテスト・実際のフォーカス移動は、ここでは確かめない（ブラウザでしか証明できない）。

import { describe, expect, test } from "bun:test";
import { el, evaluateBundle, FakeEl, installPage, loadApi, page, type PageOpts } from "./fake-dom";

type Children = ConstructorParameters<typeof FakeEl>[3];

/** 偽 DOM を据えて dist を評価し、API を返す */
const apiOf = (opts: PageOpts, ...children: Children) => loadApi(page(...children), opts);

/** 要素 1 つの情報の既定値（種類ごとに違う欄だけを上書きして期待値を書く） */
const info = (o: Record<string, unknown>) => ({
  index: 0,
  tag: "",
  text: "",
  label: "",
  disabled: false,
  readOnly: false,
  type: "",
  expanded: null,
  checked: null,
  ...o,
});

const gone = (kind: string) => new Error(`EDICTORA_ELEMENT_GONE:${kind}`);

describe("collect: 要素の情報", () => {
  const collectButtons = (opts: PageOpts, ...children: Children) => apiOf(opts, ...children).collect("button");

  test("タグは小文字、文字列は前後の空白を除いて返す", () => {
    expect(collectButtons({}, el("button", {}, {}, "  Go  "))).toEqual([info({ tag: "button", text: "Go" })]);
  });

  test("文字列の CRLF は LF にそろえる", () => {
    expect(collectButtons({}, el("button", {}, {}, "a\r\nb"))).toEqual([info({ tag: "button", text: "a\nb" })]);
  });

  test("同じ種類の要素には、文書順に 0 から番号を付ける", () => {
    const result = collectButtons({}, el("button", {}, {}, "A"), el("button", {}, {}, "B"));
    expect(result.map((r) => [r.index, r.text])).toEqual([
      [0, "A"],
      [1, "B"],
    ]);
  });

  test("disabled プロパティ", () => {
    expect(collectButtons({}, el("button", {}, { props: { disabled: true } }))).toEqual([
      info({ tag: "button", disabled: true }),
    ]);
  });

  test("aria-disabled=true だけでも disabled", () => {
    expect(collectButtons({}, el("div", { role: "button", "aria-disabled": "true" }))).toEqual([
      info({ tag: "div", disabled: true }),
    ]);
  });

  test("aria-disabled=false は disabled にしない", () => {
    expect(collectButtons({}, el("div", { role: "button", "aria-disabled": "false" }))).toEqual([info({ tag: "div" })]);
  });

  test("readOnly プロパティ", () => {
    const input = el("input", { type: "text" }, { props: { readOnly: true } });
    expect(apiOf({}, input).collect("textInput")).toEqual([info({ tag: "input", type: "text", readOnly: true })]);
  });

  test("aria-readonly=true だけでも readOnly", () => {
    expect(collectButtons({}, el("div", { role: "button", "aria-readonly": "true" }))).toEqual([
      info({ tag: "div", readOnly: true }),
    ]);
  });

  test("aria-expanded の値はそのまま返す", () => {
    expect(collectButtons({}, el("div", { role: "button", "aria-expanded": "true" }))).toEqual([
      info({ tag: "div", expanded: "true" }),
    ]);
  });

  test("input の type は小文字にそろえる", () => {
    const [first] = apiOf({}, el("input", { type: "URL" })).collect("textInput");
    expect(first.type).toEqual("url");
  });

  test("input 以外の type は空", () => {
    const [first] = apiOf({}, el("textarea", { type: "x" })).collect("textarea");
    expect(first.type).toEqual("");
  });

  test("checkbox の input はチェック状態を返す", () => {
    const input = el("input", { type: "checkbox" }, { props: { checked: true } });
    expect(apiOf({}, input).collect("checkbox")).toEqual([
      info({ tag: "input", type: "checkbox", checked: true }),
    ]);
  });

  test("チェックされていない checkbox の input は false", () => {
    expect(apiOf({}, el("input", { type: "checkbox" })).collect("checkbox")).toEqual([
      info({ tag: "input", type: "checkbox", checked: false }),
    ]);
  });

  test("role=checkbox は aria-checked=true のとき true", () => {
    expect(apiOf({}, el("div", { role: "checkbox", "aria-checked": "true" })).collect("checkbox")).toEqual([
      info({ tag: "div", checked: true }),
    ]);
  });

  test("role=checkbox は aria-checked=mixed のとき false", () => {
    expect(apiOf({}, el("div", { role: "checkbox", "aria-checked": "mixed" })).collect("checkbox")).toEqual([
      info({ tag: "div", checked: false }),
    ]);
  });

  test("role=checkbox は aria-checked が無いとき false", () => {
    expect(apiOf({}, el("div", { role: "checkbox" })).collect("checkbox")).toEqual([info({ tag: "div", checked: false })]);
  });

  test("checkbox でない要素のチェック状態は null", () => {
    expect(collectButtons({}, el("button"))).toEqual([info({ tag: "button", checked: null })]);
  });
});

describe("collect: ラベル", () => {
  const field = (attrs: Record<string, string>, props: Record<string, unknown> = {}) => el("input", attrs, { props });
  const labelOf = (opts: PageOpts, ...children: Children) => apiOf(opts, ...children).collect("textInput")[0].label;

  test("aria-label", () => {
    expect(labelOf({}, field({ "aria-label": "公式 URL" }))).toEqual("公式 URL");
  });

  test("aria-labelledby が指す要素の文字列", () => {
    expect(labelOf({ ids: { lab: el("span", {}, {}, "By id") } }, field({ "aria-labelledby": "lab" }))).toEqual("By id");
  });

  test("aria-labelledby の複数の id は行ごとに並べ、見つからない id は除く", () => {
    const ids = { a: el("span", {}, {}, "A"), b: el("span", {}, {}, "B") };
    expect(labelOf({ ids }, field({ "aria-labelledby": "a missing b" }))).toEqual("A\nB");
  });

  test("空の aria-labelledby は無いものとして扱う", () => {
    expect(labelOf({}, field({ "aria-labelledby": "" }))).toEqual("");
  });

  test("label 要素の文字列", () => {
    expect(labelOf({}, field({}, { labels: [el("label", {}, {}, "LBL")] }))).toEqual("LBL");
  });

  test("複数の label 要素は 1 つずつ行にする", () => {
    const labels = [el("label", {}, {}, "L1"), el("label", {}, {}, "L2")];
    expect(labelOf({}, field({}, { labels }))).toEqual("L1\nL2");
  });

  test("その欄だけを含む最大の祖先の文字列", () => {
    const outer = el("div", {}, {}, "Outer ", el("div", {}, {}, "Inner ", field({})));
    expect(labelOf({}, outer)).toEqual("Outer Inner");
  });

  test("別の欄を含む祖先には広げない", () => {
    const inner = el("div", {}, {}, "Inner ", field({}));
    const outer = el("div", {}, {}, "Other ", el("input", { type: "text" }), inner);
    expect(apiOf({}, outer).collect("textInput").map((r) => r.label)).toEqual(["", "Inner"]);
  });

  test("body 直下の欄は祖先の文字列を持たない", () => {
    expect(labelOf({}, field({}))).toEqual("");
  });

  test("aria-label・aria-labelledby・label・祖先の順に、改行で並べる", () => {
    const ids = { lab: el("span", {}, {}, "ID") };
    const input = field({ "aria-label": "AL", "aria-labelledby": "lab" }, { labels: [el("label", {}, {}, "LBL")] });
    expect(labelOf({ ids }, el("div", {}, {}, "Anc ", input))).toEqual("AL\nID\nLBL\nAnc");
  });
});

describe("collect: combobox と表示判定", () => {
  const combo = (opts: Record<string, unknown> = {}, attrs: Record<string, string> = {}, ...children: Children) =>
    el("div", { role: "combobox", ...attrs }, opts, ...children);
  const collectCombos = (...children: Children) => apiOf({}, ...children).collect("combobox");

  test("見えている combobox を集める", () => {
    expect(collectCombos(combo({}, { "aria-label": "言語", "aria-expanded": "false" }, "日本語"))).toEqual([
      info({ tag: "div", text: "日本語", label: "言語", expanded: "false" }),
    ]);
  });

  test("display:none は集めない", () => {
    expect(collectCombos(combo({ display: "none" }))).toEqual([]);
  });

  test("visibility:hidden は集めない", () => {
    expect(collectCombos(combo({ visibility: "hidden" }))).toEqual([]);
  });

  test("幅が 0 なら集めない", () => {
    expect(collectCombos(combo({ rect: [0, 0, 0, 20] }))).toEqual([]);
  });

  test("高さが 0 なら集めない", () => {
    expect(collectCombos(combo({ rect: [0, 0, 100, 0] }))).toEqual([]);
  });

  test("aria-hidden の祖先の中は集めない", () => {
    expect(collectCombos(el("div", { "aria-hidden": "true" }, {}, combo()))).toEqual([]);
  });

  test("aria-hidden=false の祖先の中は集める", () => {
    expect(collectCombos(el("div", { "aria-hidden": "false" }, {}, combo())).length).toBe(1);
  });

  test("文書から外れた要素は集めない", () => {
    expect(collectCombos(combo({ props: { isConnected: false } }))).toEqual([]);
  });
});

describe("collect: option", () => {
  const option = (...children: Children) => el("div", { role: "option" }, {}, ...children);
  const listbox = (rect: [number, number, number, number], ...children: Children) =>
    el("ul", { role: "listbox" }, { rect }, ...children);
  const texts = (...children: Children) => apiOf({}, ...children).collect("option").map((r) => r.text);

  test("一覧に属さない見えている option を集める", () => {
    expect(texts(option("A"))).toEqual(["A"]);
  });

  test("枠に大きさのある一覧の option を集める", () => {
    expect(texts(listbox([0, 0, 200, 300], option("A")))).toEqual(["A"]);
  });

  test("閉じた（0x0 の）一覧の option は、option 自身が見えていても集めない", () => {
    expect(texts(listbox([0, 0, 0, 0], option("A")))).toEqual([]);
  });

  test("幅だけが 0 の一覧の option は集めない", () => {
    expect(texts(listbox([0, 0, 0, 300], option("A")))).toEqual([]);
  });

  test("高さだけが 0 の一覧の option は集めない", () => {
    expect(texts(listbox([0, 0, 200, 0], option("A")))).toEqual([]);
  });

  test("見えていない option は集めない", () => {
    expect(texts(el("div", { role: "option" }, { display: "none" }, "A"))).toEqual([]);
  });
});

describe("collect: button", () => {
  const texts = (...children: Children) => apiOf({}, ...children).collect("button").map((r) => r.text);

  test("button と role=button を文書順に集める", () => {
    expect(texts(el("button", {}, {}, "A"), el("div", { role: "button" }, {}, "B"))).toEqual(["A", "B"]);
  });

  test("role=dialog の中は集めない", () => {
    expect(texts(el("div", { role: "dialog" }, {}, el("button", {}, {}, "in dialog")))).toEqual([]);
  });

  test("role=alertdialog の中は集めない", () => {
    expect(texts(el("div", { role: "alertdialog" }, {}, el("button", {}, {}, "in dialog")))).toEqual([]);
  });

  test("見えていない button は集めない", () => {
    expect(texts(el("button", {}, { display: "none" }, "hidden"))).toEqual([]);
  });
});

describe("collect: textarea / textInput", () => {
  test("見えている textarea を集める", () => {
    expect(apiOf({}, el("textarea", {}, {}, "t")).collect("textarea")).toEqual([info({ tag: "textarea", text: "t" })]);
  });

  test("見えていない textarea は集めない", () => {
    expect(apiOf({}, el("textarea", {}, { display: "none" })).collect("textarea")).toEqual([]);
  });

  test.each([
    ["type 属性なし", {}],
    ["type=text", { type: "text" }],
    ["type=url", { type: "url" }],
    ["type=URL（大文字）", { type: "URL" }],
  ])("textInput は %s の input を集める", (_name, attrs) => {
    expect(apiOf({}, el("input", attrs)).collect("textInput").length).toBe(1);
  });

  test.each(["password", "checkbox", "file", "email", "hidden"])("textInput は type=%s の input を集めない", (type) => {
    expect(apiOf({}, el("input", { type })).collect("textInput")).toEqual([]);
  });

  test("textInput は見えていない input を集めない", () => {
    expect(apiOf({}, el("input", {}, { visibility: "hidden" })).collect("textInput")).toEqual([]);
  });
});

describe("collect: ダイアログ", () => {
  const dialog = (...children: Children) => el("div", { role: "dialog" }, {}, ...children);
  const dialogButtons = (opts: PageOpts, guide: string | null, ...children: Children) =>
    loadApi(page(...children), opts, guide).collect("dialogButton").map((r) => r.text);

  test("ダイアログが 1 つなら、その中の見えている button を集める", () => {
    expect(dialogButtons({}, null, dialog(el("button", {}, {}, "OK"), el("button", {}, { display: "none" }, "hidden")))).toEqual([
      "OK",
    ]);
  });

  test("ダイアログの中の role=button も集める", () => {
    expect(dialogButtons({}, null, dialog(el("div", { role: "button" }, {}, "OK")))).toEqual(["OK"]);
  });

  test("role=alertdialog もダイアログとして数える", () => {
    expect(dialogButtons({}, null, el("div", { role: "alertdialog" }, {}, el("button", {}, {}, "OK")))).toEqual(["OK"]);
  });

  test("ダイアログが無ければ空", () => {
    expect(dialogButtons({}, null, el("button", {}, {}, "page"))).toEqual([]);
  });

  test("ダイアログが 2 つ以上なら、どれか決められないので空", () => {
    expect(
      dialogButtons({}, null, dialog(el("button", {}, {}, "A")), dialog(el("button", {}, {}, "B"))),
    ).toEqual([]);
  });

  test("見えていないダイアログは数えない", () => {
    const hidden = el("div", { role: "dialog" }, { display: "none" }, el("button", {}, {}, "H"));
    expect(dialogButtons({}, null, hidden, dialog(el("button", {}, {}, "A")))).toEqual(["A"]);
  });

  test("文字列の無い（空の）ダイアログは数えない", () => {
    expect(dialogButtons({}, null, dialog(), dialog(el("button", {}, {}, "A")))).toEqual(["A"]);
  });

  test("案内通知の語を含むダイアログは数えない", () => {
    const guide = dialog("ガイドやヒント ", el("button", {}, {}, "G"));
    expect(dialogButtons({}, "ガイドやヒント", guide, dialog(el("button", {}, {}, "A")))).toEqual(["A"]);
  });

  test("案内通知の語が null なら、どのダイアログも除外しない", () => {
    expect(dialogButtons({}, null, dialog("ガイドやヒント ", el("button", {}, {}, "G")))).toEqual(["G"]);
  });

  test("ダイアログの checkbox は、見えていなくても集める", () => {
    const checkbox = el("input", { type: "checkbox" }, { display: "none" });
    expect(loadApi(page(dialog("text", checkbox))).collect("dialogCheckbox")).toEqual([
      info({ tag: "input", type: "checkbox", checked: false, label: "text" }),
    ]);
  });

  test("ダイアログの role=checkbox も集める", () => {
    expect(loadApi(page(dialog("text", el("div", { role: "checkbox" })))).collect("dialogCheckbox").length).toBe(1);
  });

  test("ダイアログが 2 つなら checkbox は空", () => {
    const api = loadApi(page(dialog("a", el("input", { type: "checkbox" })), dialog("b")));
    expect(api.collect("dialogCheckbox")).toEqual([]);
  });

  test("ページ本体の checkbox（ダイアログの外）だけを集める", () => {
    const inDialog = dialog("text", el("input", { type: "checkbox", "aria-label": "in" }));
    const outside = el("input", { type: "checkbox", "aria-label": "out" });
    expect(loadApi(page(inDialog, outside)).collect("checkbox").map((r) => r.label)).toEqual(["out"]);
  });

  test("ページ本体の checkbox も、見えていないものは集めない", () => {
    expect(loadApi(page(el("input", { type: "checkbox" }, { display: "none" }))).collect("checkbox")).toEqual([]);
  });
});

describe("collect: fileInput（画像の欄）", () => {
  const img = (attrs: Record<string, string>, props: Record<string, unknown> = {}) => el("img", attrs, { props });
  const file = (attrs: Record<string, string> = {}, props: Record<string, unknown> = {}, rect?: [number, number, number, number]) =>
    el("input", { type: "file", ...attrs }, { props, rect });
  const slot = (...children: Children) => el("div", {}, {}, ...children);
  const collectFiles = (...children: Children) => apiOf({}, ...children).collect("fileInput");

  test("入力の情報（タグ・種類・accept・無効）と、枠の文字列と画像を返す", () => {
    const slotEl = slot("Screenshots 1280x800", img({ alt: "S1", src: "a.png" }), file({ accept: ".png" }));
    expect(collectFiles(slotEl)).toEqual([
      {
        index: 0,
        tag: "input",
        text: "Screenshots 1280x800",
        label: "",
        disabled: false,
        readOnly: false,
        type: "file",
        expanded: null,
        checked: null,
        accept: ".png",
        images: [{ alt: "S1", src: "a.png" }],
      },
    ]);
  });

  test("accept 属性が無ければ空文字", () => {
    expect(collectFiles(slot("x", file()))[0].accept).toEqual("");
  });

  test("disabled の入力は disabled", () => {
    expect(collectFiles(slot("x", file({}, { disabled: true })))[0].disabled).toBe(true);
  });

  test("見えていない（0 幅の）入力も集める", () => {
    expect(collectFiles(slot("x", file({}, {}, [0, 0, 0, 48]))).length).toBe(1);
  });

  test("画像の src は currentSrc を優先する", () => {
    const slotEl = slot(img({ alt: "A", src: "a.png" }, { currentSrc: "https://cdn.example/a=w160" }), file());
    expect(collectFiles(slotEl)[0].images).toEqual([{ alt: "A", src: "https://cdn.example/a=w160" }]);
  });

  test("currentSrc が空なら src 属性を使う", () => {
    expect(collectFiles(slot(img({ alt: "A", src: "a.png" }, { currentSrc: "" }), file()))[0].images).toEqual([
      { alt: "A", src: "a.png" },
    ]);
  });

  test("alt の無い画像の alt は空文字", () => {
    expect(collectFiles(slot(img({ src: "a.png" }), file()))[0].images).toEqual([{ alt: "", src: "a.png" }]);
  });

  test("src 属性が空の画像は数えない", () => {
    expect(collectFiles(slot(img({ alt: "deleted", src: "" }), file()))[0].images).toEqual([]);
  });

  test("src が空白だけの画像は数えない", () => {
    expect(collectFiles(slot(img({ alt: "blank", src: "  " }), file()))[0].images).toEqual([]);
  });

  test("src 属性の無い画像は数えない", () => {
    expect(collectFiles(slot(img({ alt: "none" }), file()))[0].images).toEqual([]);
  });

  test("枠は、その入力だけを含む最大の祖先（別の枠には広がらない）", () => {
    const first = slot("First", img({ alt: "1", src: "1.png" }), file());
    const second = slot("Second", file());
    const result = collectFiles(el("div", {}, {}, first, second));
    expect(result.map((r) => [r.text, (r.images as unknown[]).length])).toEqual([
      ["First", 1],
      ["Second", 0],
    ]);
  });

  test("入力の外側の包みも枠に含める", () => {
    const wrapped = el("div", {}, {}, "Head ", el("span", {}, {}, file()));
    expect(collectFiles(el("div", {}, {}, wrapped, slot("Other", file())))[0].text).toEqual("Head");
  });

  test("body 直下の入力は自分自身を枠にする", () => {
    expect(collectFiles(file())[0].text).toEqual("");
  });

  test("slotImage と imageButton は collect では空（collectSlot で集める）", () => {
    const api = apiOf({}, slot(file()));
    expect([api.collect("slotImage"), api.collect("imageButton")]).toEqual([[], []]);
  });
});

describe("collect: listboxOption", () => {
  const option = (attrs: Record<string, string>, rect: [number, number, number, number], ...children: Children) =>
    el("li", { role: "option", ...attrs }, { rect }, ...children);
  const listbox = (attrs: Record<string, string>, rect: [number, number, number, number], ...children: Children) =>
    el("ul", { role: "listbox", ...attrs }, { rect }, ...children);

  test("閉じた一覧の選択肢も含め、一覧のラベル・値・選択・枠の大きさを返す", () => {
    const list = listbox(
      { "aria-label": "Category" },
      [0, 0, 0, 0],
      option({ "data-value": "TOOLS", "aria-selected": "true" }, [0, 0, 0, 0], "Tools"),
    );
    expect(apiOf({}, list).collect("listboxOption")).toEqual([
      info({
        tag: "li",
        text: "Tools",
        label: "Category",
        dataValue: "TOOLS",
        selected: "true",
        group: 0,
        width: 0,
        height: 0,
      }),
    ]);
  });

  test("枠の大きさは一覧のもの（四捨五入）", () => {
    const list = listbox({}, [0, 0, 200.4, 300.6], option({}, [0, 0, 1, 1], "A"));
    const [first] = apiOf({}, list).collect("listboxOption");
    expect([first.width, first.height]).toEqual([200, 301]);
  });

  test("一覧の aria-labelledby の文字列も、aria-label の後に並べる", () => {
    const list = listbox({ "aria-label": "AL", "aria-labelledby": "lab" }, [0, 0, 10, 10], option({}, [0, 0, 1, 1], "A"));
    const [first] = apiOf({ ids: { lab: el("span", {}, {}, "By id") } }, list).collect("listboxOption");
    expect(first.label).toEqual("AL\nBy id");
  });

  test("data-value と aria-selected が無ければ、空文字と null", () => {
    const list = listbox({}, [0, 0, 10, 10], option({}, [0, 0, 1, 1], "A"));
    const [first] = apiOf({}, list).collect("listboxOption");
    expect([first.dataValue, first.selected]).toEqual(["", null]);
  });

  test("aria-disabled=true の選択肢は disabled", () => {
    const list = listbox({}, [0, 0, 10, 10], option({ "aria-disabled": "true" }, [0, 0, 1, 1], "A"));
    expect(apiOf({}, list).collect("listboxOption")[0].disabled).toBe(true);
  });

  test("一覧は、ページ内の [role=listbox] の通し番号で区別する", () => {
    const first = listbox({}, [0, 0, 10, 10], option({}, [0, 0, 1, 1], "A"));
    const second = listbox({}, [0, 0, 10, 10], option({}, [0, 0, 1, 1], "B"));
    expect(apiOf({}, first, second).collect("listboxOption").map((r) => [r.text, r.group])).toEqual([
      ["A", 0],
      ["B", 1],
    ]);
  });

  test("一覧に属さない選択肢は group が -1、ラベルは空、枠の大きさは自身のもの", () => {
    expect(apiOf({}, option({}, [0, 0, 30.4, 20], "A")).collect("listboxOption")).toEqual([
      info({ tag: "li", text: "A", dataValue: "", selected: null, group: -1, width: 30, height: 20 }),
    ]);
  });

  test("見えていない選択肢も集める", () => {
    expect(apiOf({}, el("li", { role: "option" }, { display: "none" }, "A")).collect("listboxOption").length).toBe(1);
  });
});

describe("collectSlot", () => {
  const img = (attrs: Record<string, string>, rect?: [number, number, number, number]) => el("img", attrs, { rect });
  const file = () => el("input", { type: "file" });

  /** 先に collect("fileInput") を呼んでスロットを集めた API を返す */
  const slotsApi = (opts: PageOpts, ...children: Children) => {
    const api = apiOf(opts, ...children);
    api.collect("fileInput");
    return api;
  };

  test("slotImage は、そのスロットの実画像の情報（alt・枠の大きさ）を返す", () => {
    const slot = el("div", {}, {}, img({ alt: "S1", src: "a.png" }, [0, 0, 160.4, 90.6]), file());
    expect(slotsApi({}, slot).collectSlot("slotImage", 0)).toEqual([
      info({ tag: "img", label: "S1", width: 160, height: 91 }),
    ]);
  });

  test("slotImage は src の空の画像を数えない", () => {
    const slot = el("div", {}, {}, img({ alt: "deleted", src: "" }), file());
    expect(slotsApi({}, slot).collectSlot("slotImage", 0)).toEqual([]);
  });

  test("slotImage は alt の無い画像のラベルを空にする", () => {
    const slot = el("div", {}, {}, img({ src: "a.png" }), file());
    expect(slotsApi({}, slot).collectSlot("slotImage", 0)[0].label).toEqual("");
  });

  test("imageButton は aria-label のある button と role=button を集め、ラベルは aria-label そのもの", () => {
    const slot = el(
      "div",
      {},
      {},
      "Slot text",
      el("button", { "aria-label": "画像を削除 A" }, {}, "x"),
      el("div", { role: "button", "aria-label": "追加", "aria-expanded": "false", "aria-disabled": "true" }, {}, "+"),
      el("button", {}, {}, "no label"),
      file(),
    );
    expect(slotsApi({}, slot).collectSlot("imageButton", 0)).toEqual([
      info({ tag: "button", text: "x", label: "画像を削除 A", width: 100, height: 20 }),
      info({ index: 1, tag: "div", text: "+", label: "追加", disabled: true, expanded: "false", width: 100, height: 20 }),
    ]);
  });

  test("imageButton の disabled プロパティも disabled", () => {
    const slot = el("div", {}, {}, el("button", { "aria-label": "L" }, { props: { disabled: true } }), file());
    expect(slotsApi({}, slot).collectSlot("imageButton", 0)[0].disabled).toBe(true);
  });

  test("slotIndex で別のスロットの中だけを集める", () => {
    const first = el("div", {}, {}, el("button", { "aria-label": "first" }), file());
    const second = el("div", {}, {}, el("button", { "aria-label": "second" }), file());
    expect(slotsApi({}, first, second).collectSlot("imageButton", 1).map((r) => r.label)).toEqual(["second"]);
  });

  test("collect(fileInput) の前は、要素が消えた印で失敗する", () => {
    expect(() => apiOf({}, el("div", {}, {}, file())).collectSlot("slotImage", 0)).toThrow(gone("fileInput"));
  });

  test("範囲外の slotIndex は、要素が消えた印で失敗する", () => {
    expect(() => slotsApi({}, el("div", {}, {}, file())).collectSlot("slotImage", 1)).toThrow(gone("fileInput"));
  });

  test("入力が文書から外れていたら、要素が消えた印で失敗する", () => {
    const input = el("input", { type: "file" });
    const api = slotsApi({}, el("div", {}, {}, input));
    input.isConnected = false;
    expect(() => api.collectSlot("slotImage", 0)).toThrow(gone("fileInput"));
  });

  test("スロットの中から集められない種類は、その種類名つきの印で失敗する", () => {
    expect(() => slotsApi({}, el("div", {}, {}, file())).collectSlot("button", 0)).toThrow(gone("button"));
  });
});

describe("element / scrollTo", () => {
  const withButton = () => {
    const button = el("button", {}, {}, "B");
    const api = apiOf({}, button);
    api.collect("button");
    return { api, button };
  };

  test("element は集めた要素そのものを返す", () => {
    const { api, button } = withButton();
    expect(api.element("button", 0)).toBe(button);
  });

  test("集める前の種類は、種類名つきの印で失敗する", () => {
    const { api } = withButton();
    expect(() => api.element("textarea", 0)).toThrow(gone("textarea"));
  });

  test("範囲外の番号は、種類名つきの印で失敗する", () => {
    const { api } = withButton();
    expect(() => api.element("button", 1)).toThrow(gone("button"));
  });

  test("文書から外れた要素は、種類名つきの印で失敗する", () => {
    const { api, button } = withButton();
    button.isConnected = false;
    expect(() => api.element("button", 0)).toThrow(gone("button"));
  });

  test("集め直すと、前の集合の番号は新しい集合を指す", () => {
    const first = el("button", {}, {}, "A");
    const api = apiOf({}, first);
    api.collect("button");
    first.display = "none";
    api.collect("button");
    expect(() => api.element("button", 0)).toThrow(gone("button"));
  });

  test("scrollTo は要素を中央へ即座にスクロールし、true を返す", () => {
    const { api, button } = withButton();
    expect([api.scrollTo("button", 0), button.scrolled]).toEqual([
      true,
      [{ block: "center", inline: "center", behavior: "instant" }],
    ]);
  });

  test("scrollTo も、消えた要素は印で失敗する", () => {
    const { api } = withButton();
    expect(() => api.scrollTo("button", 5)).toThrow(gone("button"));
  });
});

describe("point", () => {
  const OFFSCREEN = "__EDICTORA_OFFSCREEN__";
  const viewport = { width: 1280, height: 900 };

  /** 中心にある要素を hit が返す状態で、button（rect 指定）の point を求める */
  const pointOf = (
    rect: [number, number, number, number],
    hit: (button: FakeEl) => FakeEl | null,
    ...extra: Children
  ) => {
    const button = el("button", {}, { rect });
    const api = apiOf({ hit: () => hit(button) }, button, ...extra);
    api.collect("button");
    return api.point("button", 0);
  };

  test("要素自身が中心にあれば、中心の座標・枠・画面の大きさを返す", () => {
    expect(pointOf([10, 20, 100, 40], (b) => b)).toEqual({
      x: 60,
      y: 40,
      hit: true,
      cover: null,
      rect: { left: 10, top: 20, width: 100, height: 40 },
      viewport,
    });
  });

  test("elementFromPoint には中心の座標を渡す", () => {
    const button = el("button", {}, { rect: [10, 20, 100, 40] });
    const api = apiOf({ hit: (x, y) => (x === 60 && y === 40 ? button : null) }, button);
    api.collect("button");
    expect(api.point("button", 0).hit).toBe(true);
  });

  test("中心にあるのが子孫でも、覆われていない", () => {
    const child = el("span");
    const button = el("button", {}, { rect: [0, 0, 100, 20] }, child);
    const api = apiOf({ hit: () => child }, button);
    api.collect("button");
    expect(api.point("button", 0).hit).toBe(true);
  });

  test("別の要素が中心にあれば、覆われていて、その要素を役割と文言で説明する", () => {
    const cover = el("div", { role: "dialog" }, {}, "Hello");
    expect(pointOf([0, 0, 100, 20], () => cover).cover).toEqual("div[role=dialog]「Hello」");
  });

  test("役割の無い覆う要素はタグ名で説明し、aria-label を文言より優先する", () => {
    const cover = el("span", { "aria-label": "Close" }, {}, "x");
    expect(pointOf([0, 0, 100, 20], () => cover).cover).toEqual("span「Close」");
  });

  test("覆う要素の文言は 1 行にまとめ、先頭 40 文字まで", () => {
    const cover = el("p", {}, {}, `a  b\n${"c".repeat(60)}`);
    expect(pointOf([0, 0, 100, 20], () => cover).cover).toEqual(`p「a b ${"c".repeat(36)}」`);
  });

  test("覆う要素に文言が無ければ、役割かタグ名だけ", () => {
    expect(pointOf([0, 0, 100, 20], () => el("div", { role: "presentation" })).cover).toEqual("div[role=presentation]");
  });

  test("画面の外（中心に要素が無い）なら、覆われていて、固定の印を返す", () => {
    expect(pointOf([0, 0, 100, 20], () => null).cover).toEqual(OFFSCREEN);
  });

  test("画面の外のときも hit は false", () => {
    expect(pointOf([0, 0, 100, 20], () => null).hit).toBe(false);
  });

  test("枠は四捨五入した整数で返し、座標は丸めない", () => {
    const point = pointOf([10.5, 20.5, 100, 40], (b) => b);
    expect([point.x, point.y, point.rect]).toEqual([60.5, 40.5, { left: 11, top: 21, width: 100, height: 40 }]);
  });
});

describe("focusSelectAll", () => {
  const input = (value: string, props: Record<string, unknown> = {}) =>
    el("input", { type: "text" }, { props: { value, ...props } });
  const run = (target: FakeEl) => {
    const api = apiOf({}, target);
    api.collect("textInput");
    return api;
  };
  const activeElement = () => (globalThis as unknown as { document: { activeElement: unknown } }).document.activeElement;

  test("フォーカスして全体を選択し、true を返す", () => {
    expect(run(input("hello")).focusSelectAll("textInput", 0)).toBe(true);
  });

  test("要素にフォーカスを移す", () => {
    const target = input("hello");
    run(target).focusSelectAll("textInput", 0);
    expect(activeElement()).toBe(target);
  });

  test("選択範囲は 0 から値の長さまで", () => {
    const target = input("hello");
    run(target).focusSelectAll("textInput", 0);
    expect([target.selectionStart, target.selectionEnd]).toEqual([0, 5]);
  });

  test("値の長さは文字数（UTF-16 の長さ）で数える", () => {
    const target = input("あい");
    run(target).focusSelectAll("textInput", 0);
    expect(target.selectionEnd).toBe(2);
  });

  test("setSelectionRange が無ければ select() で全体を選択する", () => {
    const target = input("hello", { setSelectionRange: undefined });
    expect(run(target).focusSelectAll("textInput", 0)).toBe(true);
  });

  test("select() で選んだときも、選択範囲は 0 から値の長さまで", () => {
    const target = input("hello", { setSelectionRange: undefined });
    run(target).focusSelectAll("textInput", 0);
    expect([target.selectionStart, target.selectionEnd]).toEqual([0, 5]);
  });

  test("focus が無ければ、フォーカスが移らないので false", () => {
    expect(run(input("hello", { focus: undefined })).focusSelectAll("textInput", 0)).toBe(false);
  });

  test("選択の手段が無ければ、選択できていないので false", () => {
    const target = input("hello", { setSelectionRange: undefined, select: undefined });
    expect(run(target).focusSelectAll("textInput", 0)).toBe(false);
  });

  test("文字列でない値（value の無い要素）は長さ 0 として扱い、true を返す", () => {
    const target = el("div", { role: "button" });
    const api = apiOf({}, target);
    api.collect("button");
    expect(api.focusSelectAll("button", 0)).toBe(true);
  });

  test("消えた要素は印で失敗する", () => {
    expect(() => run(input("x")).focusSelectAll("textInput", 3)).toThrow(gone("textInput"));
  });
});

describe("value", () => {
  test("集めた要素の value を返す", () => {
    const api = apiOf({}, el("textarea", {}, { props: { value: "abc" } }));
    api.collect("textarea");
    expect(api.value("textarea", 0)).toEqual("abc");
  });

  test("value を持たない要素は undefined", () => {
    const api = apiOf({}, el("div", { role: "button" }));
    api.collect("button");
    expect(api.value("button", 0)).toBeUndefined();
  });

  test("消えた要素は印で失敗する", () => {
    expect(() => apiOf({}).value("textarea", 0)).toThrow(gone("textarea"));
  });
});

describe("messages / dialogs / bodyText", () => {
  test("messages は role=alert・role=status・aria-live の文字列を文書順に返す", () => {
    const api = apiOf(
      {},
      el("div", { role: "status" }, {}, "S"),
      el("div", { "aria-live": "polite" }, {}, "L"),
      el("div", { role: "alert" }, {}, "A"),
    );
    expect(api.messages()).toEqual(["S", "L", "A"]);
  });

  test("messages は空の（空白だけの）通知を除く", () => {
    expect(apiOf({}, el("div", { role: "alert" }, {}, "   "), el("div", { role: "status" }, {}, "S")).messages()).toEqual([
      "S",
    ]);
  });

  test("messages は通知が無ければ空", () => {
    expect(apiOf({}, el("div", {}, {}, "plain")).messages()).toEqual([]);
  });

  test("dialogs は見えているダイアログの文字列を返す", () => {
    const api = apiOf(
      {},
      el("div", { role: "dialog" }, {}, "Hello"),
      el("div", { role: "alertdialog" }, {}, "Warn"),
      el("div", { role: "dialog" }, { display: "none" }, "Hidden"),
    );
    expect(api.dialogs()).toEqual(["Hello", "Warn"]);
  });

  test("dialogs は案内通知の語を含むダイアログを除く", () => {
    const body = page(el("div", { role: "dialog" }, {}, "ガイドやヒント"), el("div", { role: "dialog" }, {}, "Real"));
    expect(loadApi(body, {}, "ガイドやヒント").dialogs()).toEqual(["Real"]);
  });

  test("dialogs はナビゲーションの中のダイアログ（一覧の左メニュー）を除く", () => {
    const body = page(
      el("nav", {}, {}, el("div", { role: "dialog" }, {}, "Drawer")),
      el("div", { role: "navigation" }, {}, el("div", { role: "dialog" }, {}, "Drawer2")),
      el("div", { role: "dialog" }, {}, "Real"),
    );
    expect(loadApi(body).dialogs()).toEqual(["Real"]);
  });

  test("bodyText は body の文字列", () => {
    expect(apiOf({}, "Hello ", el("b", {}, {}, "World")).bodyText()).toEqual("Hello World");
  });

  test("body が無ければ bodyText は空文字", () => {
    const html = el("html", {}, { rect: [0, 0, 1280, 900], props: { lang: "ja" } });
    expect(loadApi(null, { documentElement: html }).bodyText()).toEqual("");
  });
});

describe("導入", () => {
  test("評価を重ねても API を作り直さない", () => {
    installPage(page());
    const first = evaluateBundle();
    expect(evaluateBundle()).toBe(first);
  });

  test("作り直さないので、収集した要素の store を次の評価でも使える", () => {
    const button = el("button", {}, {}, "B");
    installPage(page(button));
    evaluateBundle().collect("button");
    expect(evaluateBundle().element("button", 0)).toBe(button);
  });

  test("window が新しければ、API も新しく作る", () => {
    installPage(page());
    const first = evaluateBundle();
    installPage(page());
    expect(evaluateBundle()).not.toBe(first);
  });
});
