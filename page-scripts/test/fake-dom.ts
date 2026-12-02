// ページ内スクリプト（dist/edictora.js）のテスト用の、手書きの最小の偽 DOM と評価の補助。
//
// - 本番で評価されるのは dist/edictora.js（Bun で src から生成）なので、dist を読んで評価する。
//   dist が古いときは先に `bun run build` が要る（CI では `bun run check` が最新かを確かめる）。
// - 依存は増やさない（happy-dom / jsdom は使わない）。偽 DOM はレイアウトを持たないので、
//   矩形・表示状態は要素ごとに指定する。ブラウザは起動しない。
// - セレクタは src が実際に使う形（タグ・[属性]・[属性=値]・カンマ区切り）だけを解釈し、
//   それ以外は例外にする（偽 DOM の取りこぼしを黙って通さないため）。
// - 評価ごとに使うグローバルをすべて作り直すので、テストの順序に依存しない。
// - この test/ は tsconfig の対象外（bun:test の型を入れないため）。typecheck は src だけを見る。

import { readFileSync } from "node:fs";
import { join } from "node:path";

export type Attrs = Record<string, string>;
export type Rect = [number, number, number, number];

export interface Opts {
  rect?: Rect;
  display?: string;
  visibility?: string;
  props?: Record<string, unknown>;
}

export class FakeText {
  nodeType = 3;
  constructor(public textContent: string) {}
}

type Child = FakeEl | FakeText | string;

// カンマ区切りのどれかに合えば真
function matches(e: FakeEl, selector: string): boolean {
  return selector.split(",").some((part) => matchesCompound(e, part.trim()));
}

// 1 つの複合セレクタ（タグ名 + 0 個以上の [属性] / [属性=値] / [属性="値"]）
function matchesCompound(e: FakeEl, compound: string): boolean {
  const m = /^([a-z][a-z0-9]*)?((?:\[[^\]]+\])*)$/.exec(compound);
  if (!m) throw new Error(`偽 DOM が未対応のセレクタ: ${compound}`);
  const [, tag, attrs] = m;
  if (tag && e.tagName.toLowerCase() !== tag) return false;
  for (const a of attrs.matchAll(/\[([a-z-]+)(?:=(?:"([^"]*)"|([^\]]*)))?\]/g)) {
    const got = e.getAttribute(a[1]);
    const want = a[2] ?? a[3];
    if (got === null) return false;
    if (want !== undefined && got !== want) return false;
  }
  return true;
}

export class FakeEl {
  nodeType = 1;
  childNodes: (FakeEl | FakeText)[] = [];
  shadowRoot: { childNodes: (FakeEl | FakeText)[] } | null = null;
  parentElement: FakeEl | null = null;
  isConnected = true;
  rect: Rect;
  display: string;
  visibility: string;
  /** scrollIntoView の呼び出しの引数（呼ばれた順） */
  scrolled: unknown[] = [];
  [key: string]: unknown;
  constructor(
    public tagName: string,
    public attrs: Attrs,
    opts: Opts,
    children: Child[],
  ) {
    this.rect = opts.rect ?? [0, 0, 100, 20];
    this.display = opts.display ?? "block";
    this.visibility = opts.visibility ?? "visible";
    // 実際の input / textarea / select が常に持つプロパティの既定値
    if (tagName === "INPUT" || tagName === "TEXTAREA") this.value = "";
    if (tagName === "INPUT") {
      this.type = (attrs.type ?? "text").toLowerCase();
      this.checked = false;
    }
    if (tagName === "INPUT" || tagName === "TEXTAREA" || tagName === "SELECT") this.labels = [];
    if (tagName === "SELECT") this.selectedOptions = [];
    Object.assign(this, opts.props ?? {});
    for (const c of children) {
      const node = typeof c === "string" ? new FakeText(c) : c;
      if (node instanceof FakeEl) node.parentElement = this;
      this.childNodes.push(node);
    }
  }
  getAttribute(n: string): string | null {
    return n in this.attrs ? this.attrs[n] : null;
  }
  hasAttribute(n: string): boolean {
    return n in this.attrs;
  }
  getBoundingClientRect() {
    const [left, top, width, height] = this.rect;
    return { left, top, width, height };
  }
  get textContent(): string {
    return this.childNodes.map((c) => c.textContent).join("");
  }
  get innerText(): string {
    return this.textContent;
  }
  /** 子孫の要素（文書順）。shadowRoot の中は含めない */
  descendants(): FakeEl[] {
    const out: FakeEl[] = [];
    for (const c of this.childNodes) {
      if (c instanceof FakeEl) out.push(c, ...c.descendants());
    }
    return out;
  }
  querySelectorAll(selector: string): FakeEl[] {
    return this.descendants().filter((d) => matches(d, selector));
  }
  /** 自分を含む祖先のうち、最も近いもの */
  closest(selector: string): FakeEl | null {
    for (let cur: FakeEl | null = this; cur; cur = cur.parentElement) {
      if (matches(cur, selector)) return cur;
    }
    return null;
  }
  contains(other: FakeEl): boolean {
    for (let cur: FakeEl | null = other; cur; cur = cur.parentElement) {
      if (cur === this) return true;
    }
    return false;
  }
  scrollIntoView(arg: unknown): void {
    this.scrolled.push(arg);
  }
  // 入力欄の操作。無い要素を作るには props で undefined を渡す
  focus(): void {
    currentActive.value = this;
  }
  setSelectionRange(start: number, end: number): void {
    this.selectionStart = start;
    this.selectionEnd = end;
  }
  select(): void {
    this.selectionStart = 0;
    this.selectionEnd = typeof this.value === "string" ? this.value.length : 0;
  }
}

// focus() が書き換える、いま評価中の文書の activeElement
const currentActive: { value: FakeEl | null } = { value: null };

/** 要素を作る（タグは大文字にそろえる） */
export const el = (tag: string, attrs: Attrs = {}, opts: Opts = {}, ...children: Child[]) =>
  new FakeEl(tag.toUpperCase(), attrs, opts, children);

/** 画面の既定の大きさの body */
export const page = (...children: Child[]) => el("body", {}, { rect: [0, 0, 1280, 900] }, ...children);

export interface PageOpts {
  /** document.activeElement の初期値 */
  active?: FakeEl;
  /** getElementById が（木の外から）返す要素。木の中の id 属性も引ける */
  ids?: Record<string, FakeEl>;
  /** document.elementFromPoint の答え */
  hit?: (x: number, y: number) => FakeEl | null;
  /** documentElement を差し替える（body が無い文書を作るとき） */
  documentElement?: FakeEl;
  /** 現在の URL */
  href?: string;
  /** document.title */
  title?: string;
}

const bundlePath = join(import.meta.dir, "..", "dist", "edictora.js");
const bundle = readFileSync(bundlePath, "utf8");

export interface EdictoraApi {
  collect(kind: string): Record<string, unknown>[];
  collectSlot(kind: string, slotIndex: number): Record<string, unknown>[];
  element(kind: string, i: number): FakeEl;
  scrollTo(kind: string, i: number): true;
  point(kind: string, i: number): Record<string, unknown>;
  focusSelectAll(kind: string, i: number): boolean;
  value(kind: string, i: number): unknown;
  messages(): string[];
  dialogs(): string[];
  bodyText(): string;
  snapshot(): string;
}

/** 偽 DOM をグローバルに据える（window も作り直すので、前の評価の導入は残らない） */
export function installPage(body: FakeEl | null, page: PageOpts = {}): void {
  const g = globalThis as Record<string, unknown>;
  const html =
    page.documentElement ?? el("html", {}, { rect: [0, 0, 1280, 900], props: { lang: "ja" } }, ...(body ? [body] : []));
  currentActive.value = page.active ?? null;
  g.window = {};
  g.Node = { TEXT_NODE: 3, ELEMENT_NODE: 1 };
  g.innerWidth = 1280;
  g.innerHeight = 900;
  g.location = { href: page.href ?? "https://example.test/devconsole/PUB123/item/edit" };
  g.getComputedStyle = (e: FakeEl) => ({ display: e.display, visibility: e.visibility });
  g.document = {
    body,
    documentElement: html,
    title: page.title ?? "Title",
    readyState: "complete",
    get activeElement() {
      return currentActive.value;
    },
    getElementById: (id: string) =>
      page.ids?.[id] ?? [html, ...html.descendants()].find((e) => e.getAttribute("id") === id) ?? null,
    querySelectorAll: (selector: string) =>
      [html, ...html.descendants()].filter((e) => matches(e, selector)),
    elementFromPoint: (x: number, y: number) => page.hit?.(x, y) ?? null,
  };
}

/** 据えた偽 DOM の上で dist を評価する。`guide` は __EDICTORA_GUIDE__ の差し込み値（Rust 側の JSON 化と同じく null か文字列） */
export function evaluateBundle(guide: string | null = null): EdictoraApi {
  (0, eval)(bundle.replaceAll("__EDICTORA_GUIDE__", JSON.stringify(guide)));
  return (globalThis as unknown as { window: { __edictora: EdictoraApi } }).window.__edictora;
}

/** 偽 DOM を据えて dist を評価し、API を返す */
export function loadApi(body: FakeEl | null, page: PageOpts = {}, guide: string | null = null): EdictoraApi {
  installPage(body, page);
  return evaluateBundle(guide);
}
