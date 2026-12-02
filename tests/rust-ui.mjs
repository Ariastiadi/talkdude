// End-to-end test of the Rust (Leptos) screen with a stand-in for the Rust backend.
// Usage: node tests/rust-ui.mjs [path/to/ui/dist]
import { chromium } from "playwright";
import http from "node:http";
import fs from "node:fs";
import path from "node:path";

const dist = path.resolve(process.argv[2] || "ui/dist");
const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm", ".css": "text/css", ".svg": "image/svg+xml" };
const server = http.createServer((req, res) => {
  const p = path.join(dist, decodeURIComponent(new URL(req.url, "http://x").pathname));
  const file = fs.existsSync(p) && fs.statSync(p).isFile() ? p : path.join(dist, "index.html");
  res.writeHead(200, { "content-type": types[path.extname(file)] || "application/octet-stream" });
  fs.createReadStream(file).pipe(res);
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const url = `http://127.0.0.1:${server.address().port}/`;

// The fake backend: same commands and shapes as src-tauri/src/app/mod.rs.
const mock = () => {
  const db = { providers: [], keys: {}, settings: { systemPrompt: "", theme: "system", selectedModel: "" }, convs: [], msgs: [], calls: [], opened: [], stops: 0 };
  window.__db = db;
  let n = 0;
  const id = () => `id${++n}`;
  class Channel { constructor() { this.onmessage = () => {}; } }
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const running = {};
  async function invoke(cmd, a = {}) {
    db.calls.push(cmd);
    await sleep(5);
    switch (cmd) {
      case "td_providers": return db.providers.map((p) => ({ ...p, hasKey: !!db.keys[p.id] }));
      case "td_provider_save": {
        const p = { ...a.provider };
        if (!p.baseUrl.startsWith("https://") && !p.baseUrl.startsWith("http://localhost")) throw "The Base URL must start with https://";
        if (!p.id) p.id = id();
        const i = db.providers.findIndex((x) => x.id === p.id);
        if (i >= 0) db.providers[i] = p; else db.providers.push(p);
        if (a.apiKey != null) { if (a.apiKey) db.keys[p.id] = a.apiKey; else delete db.keys[p.id]; }
        return { ...p, hasKey: !!db.keys[p.id] };
      }
      case "td_provider_delete": db.providers = db.providers.filter((p) => p.id !== a.id); delete db.keys[a.id]; return null;
      case "td_provider_models": if (!db.keys[a.id]) throw "add an API key first."; return ["m-a", "m-b"];
      case "td_settings": return db.settings;
      case "td_settings_save": db.settings = a.settings; return null;
      case "td_conversations": return [...db.convs].sort((x, y) => y.updated - x.updated);
      case "td_messages": return db.msgs.filter((m) => m.conversationId === a.conversationId);
      case "td_conversation_create": { const c = { id: id(), title: a.title, model: a.model, created: Date.now(), updated: Date.now() }; db.convs.push(c); return c; }
      case "td_conversation_rename": db.convs.find((c) => c.id === a.id).title = a.title; return null;
      case "td_conversation_model": return null;
      case "td_conversation_delete": db.convs = db.convs.filter((c) => c.id !== a.id); db.msgs = db.msgs.filter((m) => m.conversationId !== a.id); return null;
      case "td_message_add": { const m = { ...a.message, id: a.message.id || id(), created: Date.now() }; db.msgs.push(m); return m; }
      case "td_messages_truncate": { const i = db.msgs.findIndex((m) => m.id === a.messageId); if (i >= 0) db.msgs.splice(i); return null; }
      case "td_chat_stop": db.stops++; if (running[a.conversationId]) running[a.conversationId].stop = true; return null;
      case "td_chat": {
        const ch = a.onEvent;
        const req = a.request;
        db.lastRequest = req;
        if (!db.keys[req.providerId]) { ch.onmessage({ type: "error", value: "Groq: add an API key in Settings first." }); ch.onmessage({ type: "done" }); throw "Groq: add an API key in Settings first."; }
        const last = req.turns[req.turns.length - 1].text;
        const r = (running[a.conversationId] = { stop: false });
        const pieces = last.includes("slow")
          ? Array.from({ length: 40 }, (_, i) => `word${i} `)
          : ["Hello! Here is **bo", "ld** text, ", "<img src=x onerror=\"window.__xss=1\"> ", "and [a link](https://example.com).", `\n\nRun ${db.calls.filter((c) => c === "td_chat").length}`];
        ch.onmessage({ type: "thinking", value: "Let me think." });
        let text = "";
        for (const p of pieces) {
          if (r.stop) break;
          await sleep(last.includes("slow") ? 100 : 30);
          text += p;
          ch.onmessage({ type: "text", value: p });
        }
        ch.onmessage({ type: "done" });
        if (r.stop && !text) return null;
        const m = { id: id(), conversationId: a.conversationId, role: "model", text, thinking: "Let me think.", images: [], error: null, created: Date.now() };
        db.msgs.push(m);
        return m;
      }
      case "plugin:window|show": return null;
      case "plugin:opener|open_url": db.opened.push(a.url); return null;
      default: throw `unknown command ${cmd}`;
    }
  }
  window.__TAURI__ = { core: { invoke, Channel } };
};

const browser = await chromium.launch();
let failures = 0;
const check = (name, ok, extra = "") => { console.log(`${ok ? "ok  " : "FAIL"} ${name}${extra ? " — " + extra : ""}`); if (!ok) failures++; };

async function run(viewport) {
  const page = await browser.newPage({ viewport });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.addInitScript(mock);
  await page.goto(url);
  return { page, errors };
}

{
  const { page, errors } = await run({ width: 1200, height: 800 });
  await page.waitForSelector(".welcome");
  check("welcome asks for a provider", await page.isVisible("text=Add AI provider"));
  check("window shown", (await page.evaluate(() => __db.calls)).includes("plugin:window|show"));

  // Add Groq with a key.
  await page.click("text=Add AI provider");
  await page.selectOption(".add-row select", "groq");
  await page.click(".add-row .btn-primary");
  await page.fill("input[type=password]", "gsk_test_key");
  await page.click(".form-actions >> text=Save");
  await page.waitForSelector(".status.ok");
  check("key saved, field emptied", (await page.inputValue("input[type=password]")) === "");
  check("key placeholder says saved", (await page.getAttribute("input[type=password]", "placeholder")).startsWith("Saved"));
  await page.click(".form-actions >> text=Test & get models");
  await page.waitForSelector(".status.ok >> text=Connected");
  check("test connection", true);
  await page.click(".form-actions >> text=Back");
  check("provider listed with key", await page.isVisible(".prov-row >> text=key saved"));

  // Bad base URL is refused with a clear message.
  await page.click(".prov-row");
  await page.fill("input[type=url]", "ftp://nope");
  await page.click(".form-actions >> text=Save");
  await page.waitForSelector(".status.bad");
  check("bad base URL refused", (await page.textContent(".status.bad")).includes("https://"));
  await page.fill("input[type=url]", "https://api.groq.com/openai/v1");
  await page.click(".form-actions >> text=Save");
  await page.click(".form-actions >> text=Back");

  // Persona and theme.
  await page.click(".tab >> text=Persona");
  await page.fill(".form textarea", "Answer briefly.");
  await page.click(".form-actions >> text=Save");
  await page.click(".tab >> text=Appearance");
  await page.click("text=Dark");
  check("dark theme applied", await page.evaluate(() => document.documentElement.classList.contains("theme-dark")));
  await page.click(".dialog-head .icon-btn");

  const models = await page.$$eval(".model-picker option", (o) => o.map((x) => x.textContent));
  check("model picker lists models", models.includes("llama-3.3-70b-versatile"), models.join(","));

  // Chat.
  await page.fill(".composer textarea", "Hello there, how are you?");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".msg.user >> text=Hello there");
  await page.waitForSelector(".msg.model:not(.live) .md strong");
  check("answer rendered as markdown", (await page.textContent(".msg.model .md strong")) === "bold");
  check("raw HTML not rendered", (await page.$$(".md img")).length === 0 && !(await page.evaluate(() => window.__xss)));
  check("thinking shown", await page.isVisible(".msg.model details.thinking"));
  check("chat in sidebar with title", (await page.textContent(".conv.active .conv-title")).includes("Hello there"));
  const req = await page.evaluate(() => __db.lastRequest);
  check("system prompt + model sent", req.system === "Answer briefly." && req.model === "llama-3.3-70b-versatile" && req.providerId);
  check("input cleared", (await page.inputValue(".composer textarea")) === "");

  // Links open outside the app.
  await page.click(".md a");
  await page.waitForTimeout(100);
  check("link opened in browser", (await page.evaluate(() => __db.opened)).includes("https://example.com") && page.url() === url);

  // Regenerate replaces the last answer.
  await page.click(".regen-btn");
  await page.waitForSelector(".msg.model:not(.live) >> text=Run 2");
  check("regenerate", (await page.$$(".msg.model:not(.live)")).length === 1);

  // Second turn keeps history.
  await page.fill(".composer textarea", "And again");
  await page.click(".send-btn");
  await page.waitForSelector(".msg.model:not(.live) >> text=Run 3");
  const turns = (await page.evaluate(() => __db.lastRequest)).turns;
  if (process.env.SHOT_DESKTOP) await page.screenshot({ path: process.env.SHOT_DESKTOP });
  check("history sent in order", turns.map((t) => t.role).join(",") === "user,model,user", turns.map((t) => t.role).join(","));

  // Stop while streaming.
  await page.fill(".composer textarea", "please be slow");
  await page.click(".send-btn");
  await page.waitForSelector(".send-btn.stop");
  await page.waitForSelector(".msg.live >> text=word2");
  await page.click(".send-btn.stop");
  await page.waitForSelector(".send-btn:not(.stop)");
  const lastText = await page.textContent(".msg.model:not(.live):last-of-type .md");
  check("stop keeps the partial answer", lastText.includes("word") && !lastText.includes("word39"), lastText.slice(0, 60));

  // Shift+Enter makes a new line, double send is impossible.
  await page.fill(".composer textarea", "line1");
  await page.keyboard.press("Shift+Enter");
  await page.keyboard.type("line2");
  check("shift+enter newline", (await page.inputValue(".composer textarea")) === "line1\nline2");
  await page.fill(".composer textarea", "");

  // New chat, then delete the old one.
  await page.click(".btn-new");
  await page.waitForSelector(".welcome");
  await page.click(".conv >> nth=0");
  await page.waitForSelector(".msg.user");
  await page.click(".conv.active .icon-btn");
  await page.click(".danger-chip");
  await page.waitForSelector(".welcome");
  check("chat deleted", (await page.$$(".conv")).length === 0);

  // Missing key: clear error, no crash.
  await page.evaluate(() => { __db.keys = {}; });
  await page.fill(".composer textarea", "no key now");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".msg-error");
  check("missing key explained", (await page.textContent(".msg-error")).includes("API key"));
  check("composer usable again", await page.isVisible(".send-btn:not(.stop)"));

  check("no errors in console", errors.length === 0, errors.join(" | "));
  await page.close();
}

{
  // Phone.
  const { page, errors } = await run({ width: 390, height: 800 });
  await page.waitForSelector(".welcome");
  check("drawer hidden on phone", !(await page.evaluate(() => { const r = document.querySelector(".sidebar").getBoundingClientRect(); return r.right > 0; })));
  await page.click(".menu-btn");
  await page.waitForTimeout(300);
  check("drawer opens", await page.evaluate(() => document.querySelector(".sidebar").getBoundingClientRect().left >= 0));
  await page.click(".side-settings");
  check("settings full screen", await page.evaluate(() => document.querySelector(".dialog").getBoundingClientRect().width === 390));
  check("no horizontal scroll", await page.evaluate(() => document.documentElement.scrollWidth <= 390));
  check("no errors on phone", errors.length === 0, errors.join(" | "));
  await page.screenshot({ path: process.env.SHOT || "/tmp/td-phone.png" });
  await page.close();
}

await browser.close();
server.close();
console.log(failures ? `${failures} FAILED` : "all passed");
process.exit(failures ? 1 : 0);
