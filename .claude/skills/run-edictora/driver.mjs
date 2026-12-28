// debug 版の `edictora mcp` を隔離した保存先で起動し、initialize -> tools/list -> list_items まで通す。
// Chrome を開かず、ストアにも接続しない。画面は出ない。
// 使い方（リポジトリ直下）: bun --no-env-file .claude/skills/run-edictora/driver.mjs
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import readline from "node:readline";
import { spawn, spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");
const EXE = path.join(REPO, "target/debug/edictora.exe");
const work = fs.mkdtempSync(path.join(os.tmpdir(), "run-edictora-"));

// 架空の拡張機能 1 件の設定
const roaming = path.join(work, "roaming");
fs.mkdirSync(roaming, { recursive: true });
fs.writeFileSync(path.join(roaming, "store.txt"), "架空の拡張機能の説明\n");
fs.writeFileSync(path.join(roaming, "config.json"), JSON.stringify({ items: [{
  itemId: "a".repeat(32), name: "Paper Crane", baseDir: roaming,
  locales: { ja: { description: { file: "store.txt" } } },
}] }));
// 認証情報（CWS_* / AMO_JWT_*）は継がない。保存先は隔離する
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(CWS_|AMO_JWT_|EDICTORA_)/i.test(k)));
Object.assign(env, { EDICTORA_ROAMING_ROOT: roaming, EDICTORA_LOCAL_ROOT: path.join(work, "local"), EDICTORA_LANGUAGE: "en" });

let mcp;
try {
  mcp = spawn(EXE, ["mcp"], { env, cwd: work, windowsHide: true });
  mcp.stderr.on("data", (d) => process.stderr.write(d));
  const pending = new Map();
  readline.createInterface({ input: mcp.stdout }).on("line", (l) => { const m = JSON.parse(l); pending.get(m.id)?.(m); });
  let id = 0;
  const rpc = (method, params) => new Promise((ok, ng) => {
    const timer = setTimeout(() => ng(new Error(`MCP 応答なし: ${method}`)), 30000);
    pending.set(++id, (m) => { clearTimeout(timer); m.error || m.result?.isError ? ng(new Error(JSON.stringify(m))) : ok(m.result); });
    mcp.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
  });
  const init = await rpc("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "driver", version: "1" } });
  console.log(`起動: PID ${mcp.pid} ${init.serverInfo.name} ${init.serverInfo.version}`);
  const { tools } = await rpc("tools/list", {});
  console.log(`tools/list: ${tools.length} 個`);
  const listed = (await rpc("tools/call", { name: "edictora_list_items", arguments: {} })).content.map((c) => c.text).join("\n");
  console.log(`edictora_list_items:\n${listed}`);
  if (!listed.includes("Paper Crane")) throw new Error("設定のアイテムが出ない");

  // CLI: 未知のアイテムは Chrome を開く前に終了コード 2 で止まる
  const r = spawnSync(EXE, ["diff", "--item", "b".repeat(32)], { env, cwd: work, encoding: "utf8" });
  console.log(`diff（未知のアイテム）: 終了コード ${r.status} ${r.stderr.trim().split("\n")[0]}`);
  if (r.status !== 2) throw new Error("終了コード 2 にならない");
  console.log("OK");
} finally {
  if (mcp && mcp.exitCode === null) { mcp.stdin.end(); const t = setTimeout(() => mcp.kill(), 5000); await new Promise((r) => mcp.once("exit", r)); clearTimeout(t); }
  await new Promise((r) => setTimeout(r, 300));
  fs.rmSync(work, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 });
}
