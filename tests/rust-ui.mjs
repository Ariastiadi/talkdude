// End-to-end test of the Rust (Leptos) screen with a stand-in for the Rust backend.
// Usage: node tests/rust-ui.mjs [path/to/ui/dist]
import { chromium } from "playwright";
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import crypto from "node:crypto";

const dist = path.resolve(process.argv[2] || "ui/dist");
const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm", ".css": "text/css", ".svg": "image/svg+xml" };
// The app's Content Security Policy (as Tauri sends it, with its inline start script
// allowed by hash), so the test catches anything the real app would block.
const conf = JSON.parse(fs.readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8"));
const cspDirectives = { ...conf.app.security.csp };
const html = fs.existsSync(path.join(dist, "index.html")) ? fs.readFileSync(path.join(dist, "index.html"), "utf8") : "";
for (const m of html.matchAll(/<script[^>]*>([\s\S]*?)<\/script>/g)) {
  if (m[1].trim()) cspDirectives["script-src"] += ` 'sha256-${crypto.createHash("sha256").update(m[1]).digest("base64")}'`;
}
const csp = Object.entries(cspDirectives).map(([k, v]) => `${k} ${v}`).join("; ");
const server = http.createServer((req, res) => {
  const p = path.join(dist, decodeURIComponent(new URL(req.url, "http://x").pathname));
  const file = fs.existsSync(p) && fs.statSync(p).isFile() ? p : path.join(dist, "index.html");
  const headers = { "content-type": types[path.extname(file)] || "application/octet-stream" };
  if (file.endsWith("index.html")) headers["content-security-policy"] = csp;
  res.writeHead(200, headers);
  fs.createReadStream(file).pipe(res);
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const url = `http://127.0.0.1:${server.address().port}/`;

// The fake backend: same commands and shapes as src-tauri/src/app/mod.rs.
const mock = () => {
  const db = { providers: [], keys: {}, settings: { systemPrompt: "", theme: "system", selectedModel: "", learning: true, web: false, think: false, autoRead: false, speechRate: 1, importedV1: false },
    persona: { name: "", description: "" }, convs: [], msgs: [], notes: [], chars: [], calls: [], opened: [], stops: 0, imported: null,
    device: [
      { key: "qwen2.5-0.5b", name: "Qwen 2.5 0.5B", url: "https://hf.example/q.gguf", size: 1000, ctx: 4096, visionUrl: null, visionSize: 0, thinks: false, note: "Small", file: "q.gguf", visionFile: null, downloaded: false, visionDownloaded: false },
      { key: "qwen3.5-0.8b", name: "Qwen 3.5 0.8B", url: "https://hf.example/q35.gguf", size: 2000, ctx: 8192, visionUrl: "https://hf.example/mm.gguf", visionSize: 500, thinks: true, note: "Sees", file: "q35.gguf", visionFile: "mm.gguf", downloaded: false, visionDownloaded: false },
    ], stt: [
      { key: "tiny", name: "Whisper tiny", url: "https://hf.example/t.gguf", file: "whisper-tiny-q80.gguf", size: 300, note: "Small", downloaded: false },
      { key: "base", name: "Whisper base", url: "https://hf.example/b.safetensors", file: "whisper-base.safetensors", size: 900, note: "Better", downloaded: false },
    ] };
  db.branches = {};
  window.__db = db;
  const withCounts = (list) => list.map((m) => m.branch ? { ...m, branchCount: Math.max((db.branches[m.branch] || []).length, (m.branchIndex || 0) + 1) } : m);
  let n = 0;
  const id = () => `id${++n}`;
  class Channel { constructor() { this.onmessage = () => {}; } }
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const running = {};
  const builtins = [
    { id: "builtin-sora", name: "Sora", avatar: "☕", tagline: "Night-shift barista", personality: "warm", scenario: "", greeting: "Oh, hey {{user}}. Rough night?", exampleDialogue: "", tags: [], builtIn: true, customized: false, updated: 0 },
  ];
  const allChars = () => [...db.chars.filter((c) => !c.id.startsWith("builtin-")), ...builtins.map((b) => db.chars.find((c) => c.id === b.id) ?? b)];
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
      case "td_provider_models": { const at = db.providers.find((x) => x.id === a.id)?.baseUrl ?? ""; if (at.includes("ovh.net") || at.includes("kilo.ai")) { if (db.offline) throw "No connection to OVHcloud."; return at.includes("kilo.ai") ? ["kilo-auto/free", "openrouter/free"] : ["bge-m3", "gpt-oss-120b", "Qwen3.8-27B", "Qwen3.5-9B"]; } } if (!db.keys[a.id]) throw "add an API key first."; return ["whisper-large-v3", "openai/gpt-oss-20b", "openai/gpt-oss-120b"];
      case "td_settings": return db.settings;
      case "td_settings_save": db.settings = a.settings; return null;
      case "td_persona": return db.persona;
      case "td_persona_save": db.persona = a.persona; return null;
      case "td_conversations": {
        const list = [...db.convs].sort((x, y) => (y.pinned - x.pinned) || (y.updated - x.updated));
        if (!a.query) return list;
        const q = a.query.toLowerCase();
        return list.filter((c) => c.title.toLowerCase().includes(q) || db.msgs.some((m) => m.conversationId === c.id && m.text.toLowerCase().includes(q)));
      }
      case "td_messages": return withCounts(db.msgs.filter((m) => m.conversationId === a.conversationId));
      case "td_conversation_create": {
        const ch = a.characterId ? allChars().find((c) => c.id === a.characterId) : null;
        const c = { id: id(), title: ch ? ch.name : a.title, model: a.model, created: Date.now(), updated: Date.now(), characterId: ch ? ch.id : null, pinned: false };
        db.convs.push(c);
        if (ch) db.msgs.push({ id: id(), conversationId: c.id, role: "model", text: ch.greeting.replace("{{user}}", db.persona.name || "the user"), thinking: "", images: [], error: null, created: Date.now(), files: [], sources: [] });
        return c;
      }
      case "td_conversation_rename": db.convs.find((c) => c.id === a.id).title = a.title; return null;
      case "td_conversation_model": return null;
      case "td_conversation_pin": db.convs.find((c) => c.id === a.id).pinned = a.pinned; return null;
      case "td_conversation_delete": db.convs = db.convs.filter((c) => c.id !== a.id); db.msgs = db.msgs.filter((m) => m.conversationId !== a.id); return null;
      case "td_conversations_delete_all": db.convs = []; db.msgs = []; return null;
      case "td_message_add": { const m = { files: [], sources: [], ...a.message, id: a.message.id || id(), created: Date.now() }; db.msgs.push(m); return m; }
      case "td_message_edit": {
        const i = db.msgs.findIndex((m) => m.id === a.messageId);
        const first = db.msgs[i];
        const branch = first.branch || id();
        const list = (db.branches[branch] ||= []);
        const tail = db.msgs.filter((m, k) => k >= i && m.conversationId === first.conversationId).map((m) => ({ ...m }));
        tail[0].branch = branch;
        list[first.branchIndex || 0] = tail;
        db.msgs = db.msgs.filter((m) => !tail.some((t) => t.id === m.id));
        const m = { ...first, id: id(), text: a.text, created: Date.now(), branch, branchIndex: list.length, branchCount: list.length + 1 };
        db.msgs.push(m);
        return m;
      }
      case "td_message_branch": {
        const i = db.msgs.findIndex((m) => m.id === a.messageId);
        const first = db.msgs[i];
        const list = db.branches[first.branch];
        const tail = db.msgs.filter((m, k) => k >= i && m.conversationId === a.conversationId).map((m) => ({ ...m }));
        list[first.branchIndex] = tail;
        db.msgs = db.msgs.filter((m) => !tail.some((t) => t.id === m.id));
        const target = list[a.index].map((m) => ({ ...m }));
        target[0].branchIndex = a.index;
        db.msgs.push(...target);
        return withCounts(db.msgs.filter((m) => m.conversationId === a.conversationId));
      }
      case "td_conversation_branch": {
        const src = db.convs.find((c) => c.id === a.conversationId);
        const c = { ...src, id: id(), title: `Branch: ${src.title}`, pinned: false, archived: false, created: Date.now(), updated: Date.now() };
        db.convs.push(c);
        const msgs = db.msgs.filter((m) => m.conversationId === src.id);
        const upto = msgs.findIndex((m) => m.id === a.messageId);
        for (const m of msgs.slice(0, upto + 1)) db.msgs.push({ ...m, id: id(), conversationId: c.id, branch: "", branchIndex: 0, branchCount: 0 });
        return c;
      }
      case "td_conversation_title": {
        const first = db.msgs.find((m) => m.conversationId === a.conversationId && m.role === "user");
        if (a.model.startsWith("device::") || !first || !first.text.includes("name this chat")) throw "No title.";
        db.convs.find((c) => c.id === a.conversationId).title = "Named by AI";
        return "Named by AI";
      }
      case "td_conversations_archive": for (const cid of a.ids) { const c = db.convs.find((x) => x.id === cid); c.archived = a.archived; if (a.archived) c.pinned = false; } return null;
      case "td_chat_memory_add": { const c = db.convs.find((x) => x.id === a.conversationId); c.memories = [...(c.memories || []), { id: id(), text: a.text, created: 1 }]; return c.memories; }
      case "td_chat_memory_remove": { const c = db.convs.find((x) => x.id === a.conversationId); c.memories = (c.memories || []).filter((m) => m.id !== a.id); return c.memories; }
      case "td_conversation_tools": { const c = db.convs.find((x) => x.id === a.id); if (c) c.tools = a.tools; return null; }
      case "td_gemini_upload_start": db.upload = { name: a.name, mime: a.mime, size: a.size, got: 0, chunks: 0, offsets: [] }; return "up1";
      case "td_gemini_upload_chunk": {
        const u = db.upload;
        u.offsets.push(a.offset); u.chunks++; u.got += atob(a.data).length;
        while (db.uploadWaits && !db.uploadCancelled) await new Promise((r) => setTimeout(r, 50));
        if (!a.last) return null;
        return { mime: u.mime, data: "", name: u.name, file: { uri: "https://generativelanguage.googleapis.com/v1beta/files/abc", provider: "gemini", expires: Date.now() + 47 * 3600e3, size: u.size } };
      }
      case "td_gemini_upload_cancel": db.uploadCancelled = true; return null;
      case "td_import_v1_extras": db.extras = a.data; db.settings.importedV1Extras = true; return null;
      case "td_chat_stop": db.stops++; if (running[a.conversationId]) running[a.conversationId].stop = true; return null;
      case "td_extract": {
        const text = atob(a.data);
        if (a.name.endsWith(".bin")) throw `${a.name}: this kind of file can't be read.`;
        return { name: a.name, text, truncated: false };
      }
      case "td_notes": return db.notes;
      case "td_note_add": db.notes.unshift({ id: id(), text: a.text, created: 1, updated: 1, uses: 0 }); return null;
      case "td_note_update": db.notes.find((x) => x.id === a.id).text = a.text; return null;
      case "td_note_delete": db.notes = db.notes.filter((x) => x.id !== a.id); return null;
      case "td_notes_clear": db.notes = []; return null;
      case "td_characters": return allChars();
      case "td_character_save": { const c = { ...a.character }; if (!c.id) c.id = id(); c.builtIn = c.id.startsWith("builtin-"); c.customized = c.builtIn; c.updated = Date.now(); db.chars = db.chars.filter((x) => x.id !== c.id); db.chars.push(c); return c; }
      case "td_character_delete": db.chars = db.chars.filter((x) => x.id !== a.id); return null;
      case "td_device_models": return db.device;
      case "td_stt_models": return db.stt;
      case "td_transcribe": { db.transcribed = (db.transcribed || 0) + 1; db.lastAudio = { len: a.audio.length, model: a.model, language: a.language }; await sleep(100); return "halo dari suara"; }
      case "td_transcribe_stop": return null;
      case "td_stt_unload": return null;
      case "llm_download": {
        const sm = db.stt.find((d) => d.file === a.file);
        if (sm) { for (let k = 1; k <= 3; k++) { await sleep(50); a.onProgress.onmessage(sm.size * k / 3); } sm.downloaded = true; return null; }
        const m = db.device.find((d) => d.file === a.file || d.visionFile === a.file);
        const size = m.file === a.file ? m.size : m.visionSize;
        for (let k = 1; k <= 4; k++) { await sleep(60); a.onProgress.onmessage(size * k / 4); }
        if (m.file === a.file) m.downloaded = true; else m.visionDownloaded = true;
        return null;
      }
      case "llm_delete": { const m = db.device.find((d) => d.file === a.file); if (m) m.downloaded = false; return null; }
      case "llm_cancel_download": return null;
      case "td_import_v1": {
        db.imported = a.data;
        db.settings.importedV1 = true;
        const convs = a.data.conversations || [];
        for (const c of convs) db.convs.push({ id: c.id, title: c.title, model: c.model, created: 1, updated: 1, characterId: null, pinned: false });
        return { conversations: convs.length, messages: (a.data.messages || []).length, providers: 1, notes: 0, characters: 0 };
      }
      case "td_chat": {
        const ch = a.onEvent;
        const opt = a.options;
        let turns = db.msgs.filter((m) => m.conversationId === a.conversationId);
        if (opt.replace) turns = turns.slice(0, turns.findIndex((m) => m.id === opt.replace));
        db.lastRequest = { options: opt, turns, now: a.now };
        const [pid] = opt.model.split("::");
        if (pid !== "device" && !db.keys[pid]) { ch.onmessage({ type: "error", value: "Groq: add an API key in Settings first." }); ch.onmessage({ type: "done" }); throw "Groq: add an API key in Settings first."; }
        const last = [...turns].reverse().find((t) => t.role === "user")?.text ?? "";
        const r = (running[a.conversationId] = { stop: false });
        if (/^save to memory/i.test(last)) { db.notes.unshift({ id: id(), text: last.replace(/^save to memory:\s*/i, ""), created: 1, updated: 1, uses: 0 }); ch.onmessage({ type: "memory", value: "Saved to memory: " + last.replace(/^save to memory:\s*/i, "") }); }
        let sources = [];
        if (opt.web) {
          ch.onmessage({ type: "status", value: "Searching the web…" });
          await sleep(150);
          sources = [{ url: "https://news.example/a", title: "News A" }];
          ch.onmessage({ type: "sources", value: sources });
        }
        const pieces = last.includes("slow")
          ? Array.from({ length: 40 }, (_, i) => `word${i} `)
          : last.includes("math please") ? ["The area is $\\pi r^2$.\n\n$$\\frac{a}{b}$$\n"]
          : last.includes("picture please") ? ["Here is your picture."]
          : last.includes("code please") ? ["Try this:\n\n```js\nconst xs = [1, 2, 3];\nconsole.log(xs.map(x => x * 2).join(','));\n```\n\n```js\nnope(\n```\n\n```js\nfunction f(){ for(let i=0;i<1e9;i++); } for(;;) f();\n```\n\n```js\nconsole.log(typeof fetch, typeof XMLHttpRequest, typeof indexedDB);\n```\n"]
          : ["Hello! Here is **bo", "ld** text, ", "<img src=x onerror=\"window.__xss=1\"> ", "and [a link](https://example.com).", `\n\nRun ${db.calls.filter((c) => c === "td_chat").length}`];
        ch.onmessage({ type: "thinking", value: "Let me think." });
        const picture = last.includes("picture please") ? { mime: "image/png", data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==" } : null;
        if (picture) ch.onmessage({ type: "image", value: picture });
        let text = "";
        for (const p of pieces) {
          if (r.stop) break;
          await sleep(last.includes("slow") ? 100 : 30);
          text += p;
          ch.onmessage({ type: "text", value: p });
        }
        ch.onmessage({ type: "done" });
        if (r.stop && !text) return null;
        if (opt.replace) {
          const old = db.msgs.find((x) => x.id === opt.replace);
          if (!old.variants || !old.variants.length) old.variants = [{ text: old.text, thinking: old.thinking, sources: old.sources, error: old.error }];
          old.variants.push({ text, thinking: "Let me think.", sources, error: null });
          Object.assign(old, { text, thinking: "Let me think.", sources, error: null, variant: old.variants.length - 1 });
          return old;
        }
        const m = { id: id(), conversationId: a.conversationId, role: "model", text, thinking: "Let me think.", images: picture ? [picture] : [], error: null, created: Date.now(), files: [], sources, variants: [], variant: 0 };
        db.msgs.push(m);
        return m;
      }
      case "td_message_variant": {
        const m = db.msgs.find((x) => x.id === a.messageId);
        if (a.index < m.variants.length) { m.variants[m.variant] = { text: m.text, thinking: m.thinking, sources: m.sources, error: m.error }; Object.assign(m, m.variants[a.index]); m.variant = a.index; }
        return m;
      }
      case "td_run_code": throw "The app runs code on the screen; td_run_code must not be called.";
      case "td_export_chat": db.exported = a.conversationId; return "/home/u/Downloads/chat.md";
      case "td_save_file": db.savedFile = a.name; return "/home/u/Downloads/" + a.name;
      case "td_message_set_text": { const m = db.msgs.find((x) => x.id === a.messageId); m.text = a.text; return m; }
      case "td_backup": return "/home/u/Downloads/talkdude-backup-2026-12-02.json";
      case "td_restore": {
        const b = JSON.parse(a.data);
        if (b.app !== "talkdude") throw "This file is not a talkdude backup.";
        for (const c of b.conversations) if (!db.convs.some((x) => x.id === c.id)) db.convs.push(c);
        db.msgs.push(...b.messages.filter((m) => !db.msgs.some((x) => x.id === m.id)));
        return { conversations: b.conversations.length, notes: b.notes.length, characters: b.characters.length };
      }
      case "td_character_import": {
        const card = JSON.parse(atob(a.data));
        const d = card.data || card;
        if (!d.name) throw "This file is not a character card.";
        const c = { id: id(), name: d.name, avatar: a.avatar || "🙂", tagline: d.creator_notes || "", personality: d.description || "", scenario: d.scenario || "", greeting: d.first_mes || "", exampleDialogue: "", tags: [], builtIn: false, customized: false, updated: Date.now() };
        db.chars.push(c);
        return c;
      }
      case "td_character_export": db.exportedChar = a.id; return "/home/u/Downloads/card.json";
      case "plugin:window|show": return null;
      case "plugin:opener|open_url": db.opened.push(a.url); return null;
      default: throw `unknown command ${cmd}`;
    }
  }
  window.__TAURI__ = { core: { invoke, Channel } };
};

const browser = await chromium.launch({ args: ["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream", "--autoplay-policy=no-user-gesture-required"] });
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
  await page.waitForSelector(".welcome >> text=Download and start");
  await page.waitForSelector(".welcome >> text=Get a free key at Google AI Studio");
  check("first start offers on-device AI and a free Gemini key", true);
  check("welcome asks for a provider", true);
  check("window shown", (await page.evaluate(() => __db.calls)).includes("plugin:window|show"));

  // Cloud AI without a key: one tap. When it can't be reached, nothing is left behind.
  await page.evaluate(() => { __db.offline = true; });
  await page.click(".setup-card >> text=Start now");
  await page.waitForSelector(".setup-card .status.bad >> text=No connection");
  check("no half-added provider", await page.evaluate(() => __db.providers.length === 0));
  await page.evaluate(() => { __db.offline = false; });
  await page.click(".setup-card >> text=Start now");
  await page.waitForSelector(".toast >> text=OVHcloud is ready");
  const free = await page.evaluate(() => __db.providers[0]);
  check("starts without a key", free.models[0] === "gpt-oss-120b" && !free.models.includes("bge-m3") && !free.models.includes("gpt-oss-20b") && (await page.$eval(".model-picker", (s) => s.value)).endsWith("::gpt-oss-120b"), JSON.stringify(free));
  await page.selectOption(".model-picker", "__add");
  check("listed as needing no key", (await page.textContent(".prov-row")).includes("no key needed"));
  await page.selectOption(".dialog .add-row select", "kilo");
  await page.click(".dialog .add-row .btn-primary");
  check("Kilo says what happens to messages", (await page.textContent(".dialog .form .hint")).includes("don't share anything private"));
  await page.click(".form-actions >> text=Save");
  await page.waitForSelector(".status.ok >> text=Connected");
  check("a provider without a key is checked too", (await page.inputValue(".dialog textarea")).startsWith("kilo-auto/free"));
  await page.click(".form-actions >> text=Delete");
  await page.click(".form-actions >> text=Yes, delete");
  await page.click(".prov-row");
  await page.click(".form-actions >> text=Delete");
  await page.click(".form-actions >> text=Yes, delete");
  await page.waitForSelector(".prov-row", { state: "detached" });
  await page.click(".dialog-head .icon-btn");
  await page.waitForSelector(".welcome >> text=Other AI providers");

  // Add Groq with a key.
  await page.click(".welcome >> text=Other AI providers");
  await page.selectOption(".dialog .add-row select", "groq");
  await page.click(".dialog .add-row .btn-primary");
  await page.fill(".dialog input[type=password]", "gsk_test_key");
  await page.click(".form-actions >> text=Save");
  await page.waitForSelector(".status.ok");
  check("key saved, field emptied", (await page.inputValue(".dialog input[type=password]")) === "");
  check("key placeholder says saved", (await page.getAttribute(".dialog input[type=password]", "placeholder")).startsWith("Saved"));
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
  await page.click(".tab >> text=You & style");
  await page.fill(".form textarea >> nth=1", "Answer briefly.");
  await page.click(".form-actions >> text=Save");
  await page.click(".tab >> text=Appearance");
  await page.click("text=Dark");
  check("dark theme applied", await page.evaluate(() => document.documentElement.classList.contains("theme-dark")));
  await page.click(".dialog-head .icon-btn");

  const models = await page.$$eval(".model-picker option", (o) => o.map((x) => x.textContent));
  check("model picker lists models", models.includes("openai/gpt-oss-120b") && !models.join().includes("whisper"), models.join(","));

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
  check("model and date sent", req.options.model.endsWith("::openai/gpt-oss-120b") && req.now.length > 8, JSON.stringify(req.options));
  check("persona/instructions saved", await page.evaluate(() => __db.settings.systemPrompt === "Answer briefly."));
  check("input cleared", (await page.inputValue(".composer textarea")) === "");

  // Links open outside the app.
  await page.click(".md a");
  await page.waitForTimeout(100);
  check("link opened in browser", (await page.evaluate(() => __db.opened)).includes("https://example.com") && page.url() === url);

  // Regenerate replaces the last answer.
  await page.click(".regen-btn");
  await page.waitForSelector(".msg.model:not(.live) >> text=Run 2");
  check("regenerate", (await page.$$(".msg.model:not(.live)")).length === 1);
  check("regenerate keeps the old answer", (await page.textContent(".variant-count")) === "2/2");
  check("regenerate sends history without the old answer", await page.evaluate(() => __db.lastRequest.turns.length === 1 && !!__db.lastRequest.options.replace));
  await page.click('[aria-label="Previous version"]');
  await page.waitForSelector(".msg.model:not(.live) >> text=Run 1");
  check("swipe back to first answer", (await page.textContent(".variant-count")) === "1/2");
  await page.click('[aria-label="Next version"]');
  await page.waitForSelector(".msg.model:not(.live) >> text=Run 2");
  check("swipe forward", true);

  // Export this chat.
  await page.click(".export-btn");
  await page.waitForSelector(".toast >> text=Downloads/chat.md");
  check("chat exported", await page.evaluate(() => !!__db.exported));

  // Second turn keeps history.
  await page.fill(".composer textarea", "And again");
  await page.click(".send-btn");
  await page.waitForSelector(".msg.model:not(.live) >> text=Run 3");
  const turns = (await page.evaluate(() => __db.lastRequest)).turns.filter((t) => !t.error);
  if (process.env.SHOT_DESKTOP) await page.screenshot({ path: process.env.SHOT_DESKTOP });
  check("history sent in order", turns.map((t) => t.role).join(",") === "user,model,user", turns.map((t) => t.role).join(","));

  // Code blocks: copy and run JavaScript.
  await page.fill(".composer textarea", "code please");
  await page.click(".send-btn");
  await page.waitForSelector(".msg.model:not(.live) .code");
  check("code block has a bar", (await page.textContent(".msg.model:not(.live) .code-lang")) === "js");
  await page.click(".msg.model:not(.live) .code >> nth=0 >> [data-act=run]");
  await page.waitForSelector(".code-out:not([hidden]) >> text=2,4,6");
  check("run shows output", true);
  await page.click(".msg.model:not(.live) .code >> nth=1 >> [data-act=run]");
  await page.waitForSelector(".code-out.bad");
  check("run shows the error", (await page.textContent(".code-out.bad")).length > 3);
  // Endless code is stopped; the code can't reach the network or storage.
  await page.click(".msg.model:not(.live) .code >> nth=2 >> [data-act=run]");
  await page.waitForSelector(".code >> nth=2 >> .code-out.bad >> text=too long", { timeout: 15000 });
  check("endless code is stopped", true);
  await page.click(".msg.model:not(.live) .code >> nth=3 >> [data-act=run]");
  await page.waitForSelector(".code >> nth=3 >> .code-out:not([hidden]) >> text=undefined");
  check("code has no network", (await page.textContent(".code >> nth=3 >> .code-out")).trim() === "undefined undefined undefined");
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.click(".msg.model:not(.live) .code >> nth=0 >> [data-act=copy]");
  await page.waitForTimeout(150);
  const copied = await page.evaluate(() => navigator.clipboard.readText().catch(() => ""));
  check("copy code", copied.includes("xs.map"), copied.slice(0, 40));
  if (process.env.SHOT_CODE) await page.screenshot({ path: process.env.SHOT_CODE });
  check("code is coloured", (await page.$$(".msg.model:not(.live) .code .hl-k")).length > 0);

  // Math becomes MathML.
  await page.fill(".composer textarea", "math please");
  await page.click(".send-btn");
  await page.waitForSelector(".msg.model:not(.live) .md math");
  check("math shown", (await page.$$(".msg.model:not(.live) .md math")).length === 2);

  // Pictures made by the AI, saved with Download.
  await page.fill(".composer textarea", "picture please");
  await page.click(".send-btn");
  await page.waitForSelector(".msg.model:not(.live) .gen-image img");
  await page.click(".msg.model:not(.live) .gen-image >> text=Download");
  await page.waitForSelector(".toast >> text=talkdude-image-1.png");
  check("AI picture shown and saved", await page.evaluate(() => __db.savedFile === "talkdude-image-1.png"));

  // Edit an answer; pin an answer to memory.
  await page.click('.msg.model:not(.live) >> nth=-1 >> [aria-label="Edit reply"]');
  await page.fill(".msg.model .edit-box textarea", "Edited answer.");
  await page.click(".msg.model .edit-box >> text=Save");
  await page.waitForSelector(".msg.model:not(.live) >> text=Edited answer.");
  check("answer edited", await page.evaluate(() => __db.msgs.some((m) => m.text === "Edited answer.")));
  await page.click('.msg.model:not(.live) >> nth=-1 >> [aria-label="Pin to memory"]');
  await page.waitForSelector(".toast >> text=Pinned to this chat's memory");
  check("answer pinned to this chat", await page.evaluate(() => __db.convs.some((c) => (c.memories || []).some((m) => m.text === "Edited answer."))));
  await page.click(".pins-btn");
  await page.waitForSelector(".pins-panel >> text=Edited answer.");
  check("pinned memories listed with a count", (await page.textContent(".pin-count")) === "1");
  await page.fill(".pins-add input", "The user is in Jakarta");
  await page.press(".pins-add input", "Enter");
  await page.waitForSelector(".pins-panel >> text=The user is in Jakarta");
  await page.click('.pins-panel .pin-row >> nth=0 >> [aria-label="Unpin"]');
  await page.waitForFunction(() => document.querySelectorAll(".pins-panel .pin-row").length === 1);
  check("pin added and removed in the panel", await page.evaluate(() => __db.convs.some((c) => (c.memories || []).length === 1 && c.memories[0].text === "The user is in Jakarta")));
  await page.keyboard.press("Escape");
  await page.waitForSelector(".pins-panel", { state: "detached" });
  check("escape closes the pinned memories", true);

  // Your instructions: added in Settings, switched in Tools, sent with the settings.
  await page.click(".side-settings");
  await page.click(".tab >> text=You & style");
  await page.fill(".dialog input[placeholder='Add an instruction']", "Always answer in Indonesian");
  await page.click(".dialog .add-row >> text=Add");
  await page.waitForFunction(() => __db.settings.instructions && __db.settings.instructions.length === 1 && __db.settings.instructions[0].on);
  check("instruction added", true);
  await page.click(".dialog-head .icon-btn");
  await page.click(".tools-btn");
  await page.click(".ins-row");
  await page.waitForFunction(() => __db.settings.instructions[0].on === false);
  check("instruction switched off in Tools", true);
  await page.click(".popup-backdrop");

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
  await page.click(".conv >> nth=0 >> .conv-name");
  await page.waitForSelector(".msg.user");
  await page.click('.conv.active [aria-label="Delete chat"]');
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

  // Keys back for the rest.
  await page.evaluate(() => { __db.keys = { [__db.providers[0].id]: "gsk" }; });

  // Web search: status, then numbered sources under the answer.
  await page.click(".btn-new");
  await page.click(".tools-btn");
  await page.click(".tool-row >> text=Web search");
  await page.waitForFunction(() => __db.settings.web === true);
  check("web search on from Tools", await page.isVisible(".active-chip >> text=Web"));
  await page.click(".popup-backdrop");
  await page.fill(".composer textarea", "latest news?");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".status-text >> text=Searching the web");
  check("search status shown", true);
  await page.waitForSelector(".msg.model:not(.live) .sources");
  check("sources listed", (await page.textContent(".msg.model:not(.live) .sources summary")).includes("Sources (1)"));
  check("web option sent", await page.evaluate(() => __db.lastRequest.options.web === true));
  await page.click(".active-chip >> text=Web");
  await page.waitForFunction(() => __db.settings.web === false);

  // Tools belong to each chat: web search on here, off in another chat.
  await page.click(".tools-btn");
  await page.click(".tool-row >> text=Web search");
  await page.click(".popup-backdrop");
  await page.waitForFunction(() => __db.convs.some((c) => c.tools && c.tools.web));
  await page.click(".btn-new");
  await page.fill(".composer textarea", "hello B");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".send-btn:not(.stop)");
  await page.click(".active-chip >> text=Web");
  await page.waitForFunction(() => __db.convs.some((c) => c.title.startsWith("hello B") && c.tools && !c.tools.web));
  await page.click(".conv-name >> text=latest news?");
  await page.waitForSelector(".active-chip >> text=Web");
  check("a chat keeps its own Tools", true);
  await page.click(".conv-name >> text=hello B");
  await page.waitForSelector(".active-chip >> text=Web", { state: "detached" });
  check("another chat keeps its own", true);
  await page.click(".conv-name >> text=latest news?");
  await page.waitForSelector(".active-chip >> text=Web");
  await page.click(".active-chip >> text=Web");
  await page.waitForFunction(() => __db.settings.web === false);

  // Memory command shows a notice; Memory tab lists it.
  await page.fill(".composer textarea", "save to memory: I like kopi susu");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".toast >> text=Saved to memory");
  check("memory notice", true);
  await page.waitForSelector(".send-btn:not(.stop)");
  await page.click(".side-settings");
  await page.click(".tab >> text=Memory");
  await page.waitForSelector(".note-row input");
  check("memory listed", (await page.$$eval(".note-row input", (l) => l.map((x) => x.value))).includes("I like kopi susu"));
  const notesBefore = (await page.$$(".note-row")).length;
  await page.fill(".dialog .add-row input", "The user lives in Bandung");
  await page.click(".dialog .add-row .btn-primary");
  await page.waitForFunction((n) => document.querySelectorAll(".note-row").length === n + 1, notesBefore);
  check("memory added by hand", true);
  await page.click(".note-row >> nth=0 >> .icon-btn");
  await page.waitForFunction((n) => document.querySelectorAll(".note-row").length === n, notesBefore);
  check("memory deleted", true);

  // On-device model: download with progress, then use it.
  await page.click(".tab >> text=On-device AI");
  await page.click(".dev-row >> nth=1 >> text=Download");
  await page.waitForSelector(".bar-fill");
  check("download progress shown", true);
  await page.waitForSelector(".dev-row >> nth=1 >> text=Use");
  await page.waitForSelector(".dev-row >> nth=1 >> text=Add picture support");
  check("picture support offered", true);
  await page.click(".dev-row >> nth=1 >> text=Use");
  await page.waitForFunction(() => __db.settings.selectedModel === "device::qwen3.5-0.8b");
  check("device model selected", true);
  if (await page.isVisible(".dialog-head .icon-btn")) await page.click(".dialog-head .icon-btn");
  await page.click(".tools-btn");
  await page.waitForSelector(".tool-row >> text=Think first");
  check("think switch for thinking model", true);
  await page.click(".popup-backdrop");
  const groups = await page.$$eval(".model-picker optgroup", (g) => g.map((x) => x.label));
  check("device group in picker", groups[0] === "On this device", groups.join(","));

  // Attachments: a text file and a picture go with the message.
  await page.click(".btn-new");
  await page.setInputFiles(".hidden-input", [
    { name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("Quarterly premium grew 12%.") },
    { name: "dot.png", mimeType: "image/png", buffer: Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==", "base64") },
  ]);
  await page.waitForSelector(".attach-row .pic-chip img");
  await page.waitForSelector(".attach-row .file-chip >> text=notes.txt");
  check("attachments shown before sending", true);
  await page.setInputFiles(".hidden-input", [{ name: "x.bin", mimeType: "application/octet-stream", buffer: Buffer.from([0, 1]) }]);
  await page.waitForSelector(".toast >> text=can't be read");
  check("unreadable file explained", true);
  await page.fill(".composer textarea", "What does this say?");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".msg.user .msg-img");
  await page.waitForSelector(".msg.model:not(.live) .md");
  const sent = await page.evaluate(() => __db.lastRequest.turns.find((t) => t.role === "user"));
  check("file and picture saved with message", sent.files[0].text === "Quarterly premium grew 12%." && sent.images[0].mime === "image/jpeg", JSON.stringify(sent.files));
  check("attach row cleared", (await page.$$(".attach-row")).length === 0);

  // Edit the last message: answer is written again; the chat as it was stays as version 1.
  const beforeEdit = await page.textContent(".msg.user >> nth=-1 >> .bubble");
  await page.click(".msg.user >> nth=-1 >> .edit-btn");
  await page.fill(".edit-box textarea", "What does it say, briefly?");
  await page.click(".edit-box >> text=Send");
  await page.waitForSelector(".msg.user >> text=briefly");
  await page.waitForSelector(".send-btn:not(.stop)");
  check("edit resends", (await page.$$(".msg.model:not(.live)")).length === 1);
  check("edited message shows versions", (await page.textContent(".msg.user >> nth=-1 >> .variant-count")) === "2/2");
  await page.click('.msg.user >> nth=-1 >> [aria-label="Previous chat version"]');
  await page.waitForSelector(`.msg.user >> nth=-1 >> .bubble >> text=${JSON.stringify(beforeEdit.trim())}`);
  check("earlier version of the chat comes back", (await page.textContent(".msg.user >> nth=-1 >> .variant-count")) === "1/2");
  await page.click('.msg.user >> nth=-1 >> [aria-label="Next chat version"]');
  await page.waitForSelector(".msg.user >> nth=-1 >> .bubble >> text=briefly");
  check("and the edited one again", true);

  // Continue from an answer in a new chat.
  const convsBefore = await page.evaluate(() => __db.convs.length);
  await page.click('.msg.model:not(.live) >> nth=-1 >> [aria-label="Continue in a new chat"]');
  await page.waitForSelector(".conv.active >> text=Branch:");
  check("continued in a new chat", (await page.evaluate(() => __db.convs.length)) === convsBefore + 1 && (await page.$$(".msg.user")).length >= 1);

  // Archive a chat: it leaves the list, shows under Archived, and comes back.
  await page.hover(".conv.active");
  await page.click('.conv.active [aria-label="Archive"]');
  await page.waitForSelector(".archived-toggle >> text=Archived (1)");
  check("archived chat moves to Archived", !(await page.isVisible(".conv-list > .conv >> text=Branch:")));
  await page.click(".archived-toggle");
  await page.waitForSelector('.conv [aria-label="Unarchive"]');
  await page.click('.conv [aria-label="Unarchive"]');
  await page.waitForSelector(".archived-toggle", { state: "detached" });
  check("archived chat brought back", await page.evaluate(() => __db.convs.every((c) => !c.archived)));

  // A cloud AI names a new chat after its first answer (on-device models keep the first words).
  await page.click(".btn-new");
  await page.fill(".composer textarea", "Hi, please name this chat");
  await page.press(".composer textarea", "Enter");
  await page.waitForSelector(".send-btn:not(.stop)");
  await page.waitForTimeout(300);
  check("on-device chat keeps its first words", !(await page.evaluate(() => __db.calls.includes("td_conversation_title"))) || (await page.isVisible(".conv.active >> text=Hi, please name")));
  const cloud = await page.evaluate(() => [...document.querySelectorAll(".model-picker option")].map((o) => o.value).find((v) => v.includes("gpt-oss-120b")));
  const deviceModel = await page.evaluate(() => __db.settings.selectedModel);
  await page.selectOption(".model-picker", cloud);
  await page.click(".btn-new");
  await page.fill(".composer textarea", "Hello, name this chat please");
  await page.press(".composer textarea", "Enter");
  await page.waitForSelector(".conv.active >> text=Named by AI");
  check("new chat named by the AI", true);
  await page.selectOption(".model-picker", deviceModel);


  // Voice: download a speech model, dictate, then a short voice chat.
  await page.click(".btn-new");
  await page.click(".mic-btn");
  await page.waitForSelector(".tab.active >> text=Voice");
  check("mic asks for a speech model first", true);
  await page.click(".dev-row >> nth=0 >> text=Download");
  await page.waitForSelector(".dev-row >> nth=0 >> text=In use");
  check("speech model downloaded and chosen", await page.evaluate(() => __db.settings.sttModel === "tiny"));
  await page.selectOption(".plain-select", "id");
  await page.waitForFunction(() => __db.settings.sttLanguage === "id");
  await page.click(".dialog-head .icon-btn");
  await page.click(".mic-btn");
  await page.waitForSelector(".mic-btn.rec");
  await page.waitForTimeout(1500);
  await page.click(".mic-btn");
  await page.waitForFunction(() => document.querySelector(".composer textarea").value.includes("halo dari suara"));
  const audio = await page.evaluate(() => __db.lastAudio);
  check("dictation writes into the box", audio.model === "tiny" && audio.language === "id" && audio.len > 20000, JSON.stringify(audio));
  await page.fill(".composer textarea", "");
  await page.click(".wave-btn");
  await page.waitForSelector(".voice-chat .voice-label >> text=Listening");
  check("voice chat listens", true);
  await page.waitForTimeout(1200);
  await page.click(".voice-orb");
  await page.waitForFunction(() => __db.msgs.some((m) => m.role === "user" && m.text === "halo dari suara"));
  check("voice chat sends what was said", true);
  await page.waitForFunction(() => /Speaking|Listening/.test(document.querySelector(".voice-label")?.textContent ?? ""), null, { timeout: 15000 });
  check("voice chat answers and listens again", true);
  await page.click(".voice-close");
  await page.waitForSelector(".voice-chat", { state: "detached" });
  check("voice chat closes", true);

  // Backup and restore.
  await page.click(".side-settings");
  await page.click(".tab >> text=Data");
  await page.click("text=Back up everything");
  await page.waitForSelector(".toast >> text=Backup saved");
  check("backup saved", true);
  const backup = { app: "talkdude", version: 2, exportedAt: 1, conversations: [{ id: "bk1", title: "From backup", model: "x::y", created: 1, updated: 1, characterId: null, pinned: false }],
    messages: [{ id: "bkm", conversationId: "bk1", role: "user", text: "restored hi", thinking: "", images: [], error: null, created: 1, files: [], sources: [], variants: [], variant: 0 }], notes: [], characters: [], persona: null, systemPrompt: "", providers: [] };
  await page.setInputFiles(".dialog input[type=file]", { name: "b.json", mimeType: "application/json", buffer: Buffer.from(JSON.stringify(backup)) });
  await page.waitForSelector(".toast >> text=Restored 1 chat,");
  await page.waitForSelector(".conv-title >> text=From backup");
  check("backup restored", true);
  await page.setInputFiles(".dialog input[type=file]", { name: "x.json", mimeType: "application/json", buffer: Buffer.from("{}") });
  await page.waitForSelector(".toast >> text=not a talkdude backup");
  check("wrong backup file explained", true);
  await page.click(".dialog-head .icon-btn");

  // Character card import and export.
  await page.click(".side-link >> text=Characters");
  const card = { spec: "chara_card_v2", data: { name: "Mira", description: "Sky pirate", first_mes: "Ahoy!", creator_notes: "Pirate" } };
  await page.setInputFiles(".chars-head input[type=file]", { name: "mira.json", mimeType: "application/json", buffer: Buffer.from(JSON.stringify(card)) });
  await page.waitForSelector(".sheet-title >> text=Mira");
  check("character card imported", await page.isVisible(".char-name >> text=Mira"));
  await page.click(".sheet >> text=Export card");
  await page.waitForSelector(".toast >> text=card.json");
  check("character card exported", await page.evaluate(() => !!__db.exportedChar));
  await page.click(".sheet-scrim", { position: { x: 5, y: 5 } });
  await page.click(".chip >> text=Mine");
  check("category filter", (await page.$$(".char-card")).length === 1);
  await page.click(".chip >> text=All");
  await page.click(".btn-new");

  // Characters: start a chat, greeting first, avatar in header.
  await page.click(".side-link >> text=Characters");
  await page.waitForSelector(".char-card");
  await page.click(".char-card >> text=Sora");
  await page.click(".sheet >> text=Chat");
  await page.waitForSelector(".msg.model >> text=Rough night?");
  check("character greeting", true);
  check("character in header", (await page.textContent(".char-title")).includes("Sora"));
  await page.click(".side-link >> text=Characters");
  await page.click(".chars-head >> text=Create");
  await page.click(".char-form >> text=Next");
  check("creator asks for a name", (await page.textContent(".char-form .status.bad")).includes("name"));
  await page.fill(".char-form label:has-text('Name') input", "Budi");
  // Closing with unsaved changes asks first.
  await page.click(".char-form-head [aria-label=Close]");
  check("editor asks before discarding", await page.isVisible(".discard-ask"));
  await page.click(".discard-ask >> text=Keep editing");
  check("keep editing keeps the draft", (await page.inputValue(".char-form label:has-text('Name') input")) === "Budi");
  await page.click(".emoji >> text=🦊");
  await page.click(".char-form >> text=Next");
  await page.click(".chip-picker >> text=Cheerful");
  await page.click(".chip-picker >> text=Best friend");
  await page.click(".char-form >> text=Next");
  await page.fill(".char-form label:has-text('First message') textarea", "Halo bos!");
  await page.click(".char-form >> text=Create & chat");
  await page.waitForSelector(".msg.model >> text=Halo bos!");
  const budi = await page.evaluate(() => __db.chars.find((c) => c.name === "Budi"));
  check("own character with quick picks", budi.avatar === "🦊" && budi.traits[0] === "Cheerful" && budi.relation === "Best friend", JSON.stringify(budi).slice(0, 120));

  // Pick several chats and delete them.
  const before2 = (await page.$$(".conv")).length;
  await page.click(".select-btn");
  await page.click(".conv >> nth=0 >> .conv-check");
  await page.click(".conv >> nth=1 >> .conv-check");
  check("two chats picked", (await page.textContent(".select-count")).startsWith("2"));
  await page.click('[aria-label="Delete selected"]');
  await page.waitForFunction((n) => document.querySelectorAll(".conv").length === n - 2, before2);
  check("picked chats deleted", true);

  // Search and pin.
  await page.fill(".side-search", "kopi");
  await page.waitForFunction(() => document.querySelectorAll(".conv").length === 1);
  check("search chats", true);
  await page.fill(".side-search", "");
  await page.waitForFunction(() => document.querySelectorAll(".conv").length > 1);
  const before = await page.textContent(".conv >> nth=-1");
  await page.hover(".conv >> nth=-1");
  await page.click(".conv >> nth=-1 >> [aria-label=Pin]");
  await page.waitForFunction((t) => document.querySelector(".conv .conv-title").textContent.includes(t.trim().slice(0, 8)), before);
  check("pinned chat goes on top", await page.isVisible(".side-label >> text=Pinned"));

  // Renaming: the box is ready to type, and tapping elsewhere keeps the new name.
  await page.hover(".conv >> nth=0");
  await page.click(".conv >> nth=0 >> [aria-label=Rename]");
  await page.waitForSelector(".conv-rename");
  check("rename box focused", await page.evaluate(() => document.activeElement?.classList.contains("conv-rename")));
  await page.keyboard.type("Renamed by blur");
  await page.click(".chat");
  await page.waitForSelector(".conv-title >> text=Renamed by blur");
  check("rename kept on blur", true);

  // Answers can be selected and copied.
  check("answer text selectable", await page.evaluate(() => {
    const m = document.createElement("div"); m.className = "md"; document.querySelector(".chat").append(m);
    const ok = getComputedStyle(m).userSelect === "text" || getComputedStyle(m).webkitUserSelect === "text"; m.remove(); return ok; }));

  // The model picker stays on the chosen model after "+ Add AI provider…".
  const chosen = await page.$eval(".model-picker", (s) => s.value);
  await page.selectOption(".model-picker", "__add");
  await page.waitForSelector(".dialog");
  check("picker stays on the model", (await page.$eval(".model-picker", (s) => s.value)) === chosen);

  // Escape inside a field with text only leaves the field; the window stays open.
  await page.click(".tab >> text=Memory");
  await page.fill(".dialog .add-row input", "half-typed note");
  await page.press(".dialog .add-row input", "Escape");
  await page.waitForTimeout(200);
  check("escape in a field keeps the window", await page.isVisible(".dialog"));
  await page.fill(".dialog .add-row input", "");

  // Back (Android) and Escape close windows instead of leaving the app.
  await page.goBack();
  await page.waitForSelector(".dialog", { state: "detached" });
  check("back closes settings, app stays", page.url().startsWith(url) && (await page.isVisible(".composer")));
  await page.click(".side-link >> text=Characters");
  await page.waitForSelector(".char-card");
  await page.click(".char-card >> nth=0");
  await page.waitForSelector(".sheet");
  await page.keyboard.press("Escape");
  await page.waitForSelector(".sheet", { state: "detached" });
  check("escape closes the character page", await page.isVisible(".char-card"));
  await page.goBack();
  await page.waitForSelector(".composer");
  check("back leaves characters, app stays", page.url().startsWith(url));
  await page.click(".side-settings");
  await page.click(".dialog-head .icon-btn");
  await page.waitForTimeout(300);
  check("closing on screen leaves history alone", page.url().startsWith(url) && (await page.evaluate(() => history.length)) >= 1);

  check("no errors in console", errors.length === 0, errors.join(" | "));
  await page.close();
}

{
  // Phone with a touch screen: a tap on a chat in the list opens it, at its newest message.
  const page = await browser.newPage({ viewport: { width: 390, height: 800 }, isMobile: true, hasTouch: true });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.addInitScript(mock);
  await page.addInitScript(() => {
    const db = window.__db;
    db.providers.push({ id: "p1", kind: "openai", name: "Groq", baseUrl: "https://api.groq.com/openai/v1", models: ["m"] });
    db.keys.p1 = "k";
    Object.assign(db.settings, { selectedModel: "p1::m", importedV1: true, importedV1Extras: true, importedV1Tools: true });
    db.convs.push({ id: "long", title: "A long chat about many things, with a long title", model: "p1::m", created: 1, updated: 5, characterId: null, pinned: true, archived: false, memories: [] });
    for (let i = 0; i < 90; i++) db.msgs.push({ id: "L" + i, conversationId: "long", role: i % 2 ? "model" : "user", text: i % 2 ? "Answer " + i + ". " + "More words here. ".repeat(20) : "Question " + i, thinking: "", images: [], error: null, created: i, files: [], sources: [], variants: [], variant: 0 });
  });
  await page.goto(url);
  await page.waitForSelector(".composer textarea");
  await page.tap(".menu-btn");
  await page.waitForTimeout(300);
  await page.tap(".conv-name >> text=A long chat");
  await page.waitForSelector(".msg.model >> text=Answer 89.");
  check("tap on a chat in the list opens it", !(await page.evaluate(() => document.querySelector(".shell").classList.contains("drawer-open"))));
  await page.waitForTimeout(300);
  check("chat opens at the newest message", await page.evaluate(() => { const c = document.querySelector(".chat"); return c.scrollHeight - c.scrollTop - c.clientHeight < 4; }));
  check("long chat shows the newest 40 first", (await page.$$(".msg")).length === 40);
  await page.evaluate(() => { document.querySelector(".chat").scrollTop = 0; });
  await page.tap(".earlier-btn");
  await page.waitForFunction(() => document.querySelectorAll(".msg").length === 80);
  check("earlier messages on request", true);
  // While an answer is written: it is followed, unless the reader scrolls up.
  const end = () => page.evaluate(() => { const c = document.querySelector(".chat"); return Math.round(c.scrollHeight - c.scrollTop - c.clientHeight); });
  await page.fill(".composer textarea", "slow please");
  await page.click(".send-btn");
  await page.waitForSelector(".msg.live .thinking");
  await page.waitForTimeout(400);
  check("a sent message goes to the end", (await end()) < 8, String(await end()));
  await page.waitForFunction(() => /word3/.test(document.querySelector(".msg.live .md")?.textContent ?? ""));
  check("thinking folds away when the answer starts", !(await page.$eval(".msg.live .thinking", (e) => e.open)));
  await page.click(".msg.live .thinking summary");
  await page.waitForTimeout(500);
  check("thinking can be opened while the answer is written", await page.$eval(".msg.live .thinking", (e) => e.open));
  await page.evaluate(() => { document.querySelector(".chat").scrollTop -= 700; });
  await page.waitForTimeout(100);
  // Where the text in the middle of the screen is.
  const spot = () => page.evaluate(() => { window.__spot ??= [...document.querySelectorAll(".msg")].find((m) => { const r = m.getBoundingClientRect(); return r.top < 400 && r.bottom > 300; }); return [Math.round(window.__spot.getBoundingClientRect().top), window.__spot.isConnected]; });
  const top = await spot();
  await page.waitForFunction(() => !document.querySelector(".msg.live"));
  await page.waitForTimeout(300);
  const after = await spot();
  check("reading further up isn't interrupted when the answer ends", after[1] && Math.abs(after[0] - top[0]) < 6, `${top} -> ${after}`);
  await page.click(".menu-btn");
  await page.click(".side-link >> text=Characters");
  await page.click(".char-card >> text=Sora");
  await page.click(".sheet-actions >> text=Chat");
  await page.waitForSelector(".title-name");
  const name = await page.$eval(".title-name", (e) => [e.textContent, e.offsetWidth, e.scrollWidth, innerWidth]);
  check("character's name fits in the top bar", name[0] === "Sora" && name[1] > 20 && name[2] <= name[1] + 1, JSON.stringify(name));
  check("no errors on a touch phone", errors.length === 0, errors.join(" | "));
  await page.close();
}

{
  // Phone.
  const { page, errors } = await run({ width: 390, height: 800, deviceScaleFactor: 2 });
  await page.waitForSelector(".welcome");
  check("drawer hidden on phone", !(await page.evaluate(() => { const r = document.querySelector(".sidebar").getBoundingClientRect(); return r.right > 0; })));
  await page.click(".menu-btn");
  await page.waitForTimeout(300);
  check("drawer opens", await page.evaluate(() => document.querySelector(".sidebar").getBoundingClientRect().left >= 0));
  await page.click(".side-settings");
  check("settings full screen", await page.evaluate(() => document.querySelector(".dialog").getBoundingClientRect().width === 390));
  check("no horizontal scroll", await page.evaluate(() => document.documentElement.scrollWidth <= 390));
  if (process.env.SHOT_SETTINGS) {
    await page.emulateMedia({ colorScheme: "dark" });
    for (const t of ["AI providers", "On-device AI", "Voice", "Data"]) {
      await page.click(`.tab >> text=${t}`);
      await page.waitForTimeout(200);
      await page.screenshot({ path: process.env.SHOT_SETTINGS.replace(".png", `-${t.replace(/\W+/g, "")}.png`) });
    }
    await page.emulateMedia({ colorScheme: "light" });
    await page.click(".tab >> text=AI providers");
  }
  check("no errors on phone", errors.length === 0, errors.join(" | "));
  await page.screenshot({ path: process.env.SHOT || "/tmp/td-phone.png" });
  await page.close();
}

{
  // talkdude 1.x data in IndexedDB is moved over on first start; keys are removed from it.
  const page = await browser.newPage({ viewport: { width: 1000, height: 700 } });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(url + "seed.html");
  await page.evaluate(() => new Promise((resolve, reject) => {
    const r = indexedDB.open("LumiAI", 60);
    r.onupgradeneeded = () => {
      const d = r.result;
      d.createObjectStore("settings", { keyPath: "key" });
      d.createObjectStore("conversations", { keyPath: "id" });
      d.createObjectStore("messages", { keyPath: "id" });
      d.createObjectStore("characters", { keyPath: "id" });
    };
    r.onsuccess = () => {
      const d = r.result;
      const tx = d.transaction(["settings", "conversations", "messages"], "readwrite");
      tx.objectStore("settings").put({ key: "gemini_api_key", value: "AIzaOld" });
      tx.objectStore("settings").put({ key: "talkdude_providers", value: [{ id: "p1", type: "openai", name: "Groq", baseUrl: "https://api.groq.com/openai/v1", apiKey: "gsk_old", models: ["m"] }] });
      tx.objectStore("conversations").put({ id: "old1", title: "Old chat", model: "p1::m", createdAt: 1, updatedAt: 2 });
      tx.objectStore("messages").put({ id: "om1", conversationId: "old1", role: "user", createdAt: 1, parts: [{ type: "text", text: "hi" }] });
      tx.oncomplete = () => { d.close(); resolve(); };
      tx.onerror = () => reject(tx.error);
    };
    r.onerror = () => reject(r.error);
  }));
  await page.addInitScript(mock);
  await page.goto(url);
  await page.waitForSelector(".conv-title >> text=Old chat");
  check("1.x chats moved", true);
  const imp = await page.evaluate(() => __db.imported);
  check("1.x data sent to backend", imp.settings.some((s) => s.key === "gemini_api_key") && imp.messages.length === 1);
  await page.waitForSelector(".toast >> text=Moved from talkdude 1");
  const left = await page.evaluate(() => new Promise((resolve) => {
    const r = indexedDB.open("LumiAI");
    r.onsuccess = () => {
      const tx = r.result.transaction("settings");
      const g = tx.objectStore("settings").getAll();
      g.onsuccess = () => resolve(g.result);
    };
  }));
  check("old keys removed from 1.x storage", !left.some((s) => s.key === "gemini_api_key") && left.find((s) => s.key === "talkdude_providers").value[0].apiKey === "", JSON.stringify(left));
  check("no errors in migration", errors.length === 0, errors.join(" | "));
  await page.close();
}

{
  // Gemini: a big video goes up in pieces (Files API), a PDF goes as a file with its text for other AIs.
  const page = await browser.newPage({ viewport: { width: 1200, height: 800 } });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.addInitScript(mock);
  await page.addInitScript(() => {
    const db = window.__db;
    db.providers.push({ id: "gemini", kind: "gemini", name: "Google Gemini", baseUrl: "https://generativelanguage.googleapis.com/v1beta", models: ["gemini-3.1-flash-lite"] });
    db.keys.gemini = "AIzaX";
    Object.assign(db.settings, { selectedModel: "gemini::gemini-3.1-flash-lite", importedV1: true, importedV1Extras: true, importedV1Tools: true });
  });
  await page.goto(url);
  await page.waitForSelector(".composer textarea");
  await page.setInputFiles(".hidden-input", [{ name: "talk.mp4", mimeType: "video/mp4", buffer: Buffer.alloc(17 * 1024 * 1024, 7) }]);
  await page.waitForFunction(() => [...document.querySelectorAll(".attach-row .file-chip")].some((e) => e.textContent.trim() === "talk.mp4"), null, { timeout: 60000 });
  const up = await page.evaluate(() => __db.upload);
  check("big video sent to Gemini in pieces", up.chunks === 3 && up.got === 17 * 1024 * 1024 && up.offsets[1] === 8 * 1024 * 1024, JSON.stringify({ ...up }));
  await page.setInputFiles(".hidden-input", [{ name: "r.pdf", mimeType: "application/pdf", buffer: Buffer.from("%PDF-1.4 quarterly report") }]);
  await page.waitForFunction(() => [...document.querySelectorAll(".attach-row .file-chip")].some((e) => e.textContent.trim() === "r.pdf"));
  await page.waitForTimeout(300);
  check("PDF shown once", (await page.$$eval(".attach-row .file-chip", (els) => els.filter((e) => e.textContent.includes("r.pdf")).length)) === 1);
  await page.fill(".composer textarea", "What is in these?");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".msg.model:not(.live) .md");
  const sentG = await page.evaluate(() => __db.lastRequest.turns.find((t) => t.role === "user"));
  const vid = sentG.images.find((i) => i.mime === "video/mp4");
  const pdfI = sentG.images.find((i) => i.mime === "application/pdf");
  check("video kept as a Gemini file", vid && vid.file && vid.file.uri.endsWith("/files/abc") && vid.data === "", JSON.stringify(vid));
  check("PDF sent as a file, its text kept for other AIs", pdfI && pdfI.data.length > 0 && pdfI.name === "r.pdf" && sentG.files.length === 1 && sentG.files[0].native === true, JSON.stringify(sentG.files));
  check("message shows the files once", (await page.$$eval(".msg.user .file-chip", (els) => els.map((e) => e.textContent.trim()))).join(",") === "talk.mp4,r.pdf");
  // Stopping an upload half way.
  await page.evaluate(() => { __db.uploadWaits = true; });
  await page.setInputFiles(".hidden-input", [{ name: "long.mov", mimeType: "video/quicktime", buffer: Buffer.alloc(40 * 1024 * 1024, 1) }]);
  await page.waitForSelector('.attach-row [aria-label="Stop sending"]');
  await page.click('.attach-row [aria-label="Stop sending"]');
  await page.waitForFunction(() => __db.uploadCancelled === true, null, { timeout: 30000 });
  check("upload can be stopped", (await page.$$(".attach-row .file-chip")).length === 0);
  check("no errors with Gemini files", errors.length === 0, errors.join(" | "));
  await page.close();
}

{
  // No 1.x data: nothing is created and the check is not repeated.
  const page = await browser.newPage();
  await page.addInitScript(mock);
  await page.goto(url);
  await page.waitForSelector(".welcome");
  await page.waitForFunction(() => __db.settings.importedV1 === true);
  check("fresh install marks import done", true);
  const dbs = await page.evaluate(() => indexedDB.databases());
  check("no empty 1.x database created", !dbs.some((d) => d.name === "LumiAI"), JSON.stringify(dbs));
  await page.close();
}

await browser.close();
server.close();
console.log(failures ? `${failures} FAILED` : "all passed");
process.exit(failures ? 1 : 0);
