// End-to-end test of talkdude for Microsoft Edge: the real Rust screen and the
// real Rust app backend (worker, SQLite in OPFS) inside the Edge extension, in
// Chromium, against a local stand-in for an AI provider.
// Usage: node tests/edge.mjs <folder with index.html and app/>   (from scripts/build-edge.sh)
// Optional: QWEN_GGUF=/path/Qwen2.5-0.5B-Instruct-Q4_K_M.gguf also tests on-device AI;
// WHISPER_GGUF=/path/model-tiny-q80.gguf with SPEECH_WAV=/path/speech.wav tests voice input.
import { chromium } from "playwright";
import http from "node:http";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const root = path.resolve(process.argv[2] || "windows-edge/build");
if (!root.endsWith("talkdude-edge")) throw new Error("the build folder must be named talkdude-edge (the start page is matched by that name)");
const ext = path.join(root, "app");
const manifest = JSON.parse(fs.readFileSync(path.join(ext, "manifest.json"), "utf8"));

// A stand-in OpenAI-compatible provider, plus a web page to read.
const seen = [];
const provider = http.createServer((req, res) => {
  let body = "";
  req.on("data", (c) => (body += c));
  req.on("end", () => {
    seen.push({ url: req.url, auth: req.headers.authorization || "", body });
    if (req.url === "/v1/models") {
      res.writeHead(200, { "content-type": "application/json" });
      return res.end(JSON.stringify({ data: [{ id: "mock-1" }, { id: "mock-2" }] }));
    }
    if (req.url === "/page") {
      res.writeHead(200, { "content-type": "text/html" });
      return res.end("<html><head><title>Local page</title></head><body><p>The secret word is pineapple.</p></body></html>");
    }
    if (req.url === "/v1/chat/completions") {
      const j = JSON.parse(body);
      const last = [...j.messages].reverse().find((m) => m.role === "user");
      const text = typeof last.content === "string" ? last.content : last.content.map((c) => c.text || "").join(" ");
      if (text.includes("limit please") && j.model === "mock-1") {
        res.writeHead(429, { "content-type": "application/json" });
        return res.end(JSON.stringify({ error: { message: "quota" } }));
      }
      const answer = text.includes("code please")
        ? "Here:\n\n```js\nconsole.log([1,2,3].map(x => x * 2).join(','));\n```\n"
        : `You said: ${text}. Messages: ${j.messages.length}. Model: ${j.model}.`;
      res.writeHead(200, { "content-type": "text/event-stream" });
      const parts = answer.match(/.{1,7}/gs);
      let i = 0;
      const t = setInterval(() => {
        if (i < parts.length) res.write(`data: ${JSON.stringify({ choices: [{ delta: { content: parts[i++] } }] })}\n\n`);
        else { res.write("data: [DONE]\n\n"); res.end(); clearInterval(t); }
      }, 15);
      return;
    }
    if (req.url === "/whisper.gguf" && process.env.WHISPER_GGUF) {
      res.writeHead(200, { "content-type": "application/octet-stream" });
      return fs.createReadStream(process.env.WHISPER_GGUF).pipe(res);
    }
    if (req.url === "/qwen.gguf" && process.env.QWEN_GGUF) {
      res.writeHead(200, { "content-type": "application/octet-stream", "access-control-allow-origin": "*" });
      return fs.createReadStream(process.env.QWEN_GGUF).pipe(res);
    }
    res.writeHead(404);
    res.end();
  });
});
await new Promise((r) => provider.listen(0, "127.0.0.1", r));
const base = `http://127.0.0.1:${provider.address().port}`;

const profile = fs.mkdtempSync(path.join(os.tmpdir(), "td-edge-"));
const ctx = await chromium.launchPersistentContext(profile, {
  channel: "chromium",
  headless: true,
  acceptDownloads: true,
  viewport: { width: 1200, height: 800 },
  args: [`--disable-extensions-except=${ext}`, `--load-extension=${ext}`, "--allow-file-access-from-files", "--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream",
    ...(process.env.SPEECH_WAV ? [`--use-file-for-fake-audio-capture=${process.env.SPEECH_WAV}`] : [])],
});
let failures = 0;
const check = (name, ok, extra = "") => { console.log(`${ok ? "ok  " : "FAIL"} ${name}${extra ? " — " + extra : ""}`); if (!ok) failures++; };
const errors = [];
const watch = (page) => {
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => m.type() === "error" && !/favicon|ERR_FILE_NOT_FOUND/.test(m.text()) && errors.push(m.text()));
};

try {
  // talkdude 1 for Edge kept its data in the start page's storage (file://).
  fs.writeFileSync(path.join(root, "seed.html"), "<!doctype html><title>seed</title>");
  const seed = await ctx.newPage();
  await seed.goto("file://" + path.join(root, "seed.html"));
  await seed.evaluate((base) => new Promise((resolve, reject) => {
    const r = indexedDB.open("LumiAI", 60);
    r.onupgradeneeded = () => {
      const d = r.result;
      for (const s of ["settings", "conversations", "messages", "characters"]) d.createObjectStore(s, { keyPath: s === "settings" ? "key" : "id" });
    };
    r.onsuccess = () => {
      const d = r.result;
      const tx = d.transaction(["settings", "conversations", "messages"], "readwrite");
      tx.objectStore("settings").put({ key: "talkdude_providers", value: [{ id: "p1", type: "openai", name: "Mock", baseUrl: base + "/v1", apiKey: "sk-test-key", models: ["mock-1", "mock-2"] }] });
      tx.objectStore("settings").put({ key: "talkdude_selected_model", value: "p1::mock-1" });
      tx.objectStore("conversations").put({ id: "old1", title: "Old chat", model: "p1::mock-1", createdAt: 1, updatedAt: 2 });
      tx.objectStore("messages").put({ id: "om1", conversationId: "old1", role: "user", createdAt: 1, parts: [{ type: "text", text: "hi from 1.x" }] });
      tx.oncomplete = () => { d.close(); resolve(); };
      tx.onerror = () => reject(tx.error);
    };
    r.onerror = () => reject(r.error);
  }), base);
  await seed.close();

  // The shortcut opens the start page; the extension hands over the data and opens talkdude.
  const page = await ctx.newPage();
  watch(page);
  await page.goto("file://" + path.join(root, "index.html"));
  await page.waitForURL(/^chrome-extension:\/\/.*\/index\.html/, { timeout: 20000 });
  check("start page opens talkdude", true);
  const appUrl = page.url();
  await page.waitForSelector(".conv-title >> text=Old chat", { timeout: 30000 });
  check("talkdude 1 chats moved over", true);
  await page.waitForSelector(".toast >> text=Moved from talkdude 1");
  check("move reported", true);
  const left = await page.evaluate(() => chrome.storage.local.get("v1"));
  check("handed-over copy removed", !left.v1);

  // The moved provider works, with its key kept by the backend.
  await page.click(".btn-new");
  await page.waitForSelector(".composer textarea");
  const models = await page.$$eval(".model-picker option", (o) => o.map((x) => x.value));
  check("moved provider in the model picker", models.includes("p1::mock-1"), models.join(","));
  await page.selectOption(".model-picker", "p1::mock-1");
  await page.fill(".composer textarea", "Hello there");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".msg.model:not(.live) >> text=You said: Hello there", { timeout: 30000 });
  check("answer streamed from the provider", true);
  const chatReq = seen.find((s) => s.url === "/v1/chat/completions");
  check("key sent by the backend", chatReq && chatReq.auth === "Bearer sk-test-key");
  check("screen never had the key", !(await page.content()).includes("sk-test-key"));

  // Saved in SQLite: still there after closing and opening again.
  await page.reload();
  await page.waitForSelector(".conv-title >> text=Hello there", { timeout: 30000 });
  await page.click(".conv-title >> text=Hello there");
  await page.waitForSelector(".msg.model >> text=You said: Hello there");
  check("chat kept after reopening", true);

  // Links in a message are read by the backend (no CORS in the way).
  await page.fill(".composer textarea", `what does ${base}/page say?`);
  await page.keyboard.press("Enter");
  await page.waitForSelector(".msg.model:not(.live) .sources", { timeout: 30000 });
  const sys = JSON.parse(seen.filter((s) => s.url === "/v1/chat/completions").pop().body).messages[0].content;
  check("link read into the prompt", sys.includes("pineapple"));

  // A model out of quota: another one answers.
  await page.fill(".composer textarea", "limit please");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".msg.model:not(.live) >> text=Model: mock-2", { timeout: 30000 });
  check("another model answers when one hits its limit", !(await page.isVisible(".msg.model:not(.live) .msg-error")));

  // Write again keeps both versions.
  await page.click(".regen-btn");
  await page.waitForSelector(".variant-count >> text=2/2", { timeout: 30000 });
  check("answer versions", true);

  // Run JavaScript from an answer, in the Rust sandbox.
  await page.fill(".composer textarea", "code please");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".msg.model:not(.live) .code [data-act=run]", { timeout: 30000 });
  await page.click(".msg.model:not(.live) .code [data-act=run]");
  await page.waitForSelector(".code-out:not([hidden]) >> text=2,4,6", { timeout: 30000 });
  check("Run JavaScript", true);

  // Memory command.
  await page.fill(".composer textarea", "save to memory: I like kopi susu");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".toast >> text=Saved to memory", { timeout: 30000 });
  check("memory saved", true);
  await page.waitForSelector(".send-btn:not(.stop)");

  // Edit an earlier question: the chat as it was stays as a version (‹ 1/2 ›).
  await page.click(".msg.user >> nth=-2 >> .edit-btn");
  await page.fill(".edit-box textarea", "hello again");
  await page.click(".edit-box >> text=Send");
  await page.waitForSelector(".msg.user >> nth=-1 >> text=hello again", { timeout: 30000 });
  await page.waitForSelector(".send-btn:not(.stop)");
  check("edit keeps the earlier chat as a version", (await page.textContent(".msg.user >> nth=-1 >> .variant-count")) === "2/2");
  await page.click('.msg.user >> nth=-1 >> [aria-label="Previous chat version"]');
  await page.waitForSelector(".msg.user >> text=save to memory", { timeout: 30000 });
  await page.click('.msg.user >> nth=-2 >> [aria-label="Next chat version"]');
  await page.waitForSelector(".msg.user >> nth=-1 >> text=hello again", { timeout: 30000 });
  check("versions switch back and forth", true);

  // Pin an answer to this chat, then archive the chat and bring it back.
  await page.click('.msg.model:not(.live) >> nth=-1 >> [aria-label="Pin to memory"]');
  await page.waitForSelector(".toast >> text=Pinned to this chat's memory", { timeout: 30000 });
  check("pinned to this chat", (await page.textContent(".pin-count")) === "1");
  await page.hover(".conv.active");
  await page.click('.conv.active [aria-label="Archive"]');
  await page.waitForSelector(".archived-toggle", { timeout: 30000 });
  await page.click(".archived-toggle");
  await page.click('.conv [aria-label="Unarchive"]');
  await page.waitForSelector(".archived-toggle", { state: "detached", timeout: 30000 });
  check("archive and bring back", true);

  // Export and backup go to Downloads; the backup has no keys.
  const [dl] = await Promise.all([page.waitForEvent("download"), page.click(".export-btn")]);
  check("chat exported as Markdown", dl.suggestedFilename().endsWith(".md"), dl.suggestedFilename());
  await page.click(".side-settings");
  await page.click(".tab >> text=Data");
  const [bk] = await Promise.all([page.waitForEvent("download"), page.click("text=Back up everything")]);
  const backup = fs.readFileSync(await bk.path(), "utf8");
  check("backup saved", bk.suggestedFilename().startsWith("talkdude-backup-") && backup.includes("kopi susu"));
  check("backup has no keys", !backup.includes("sk-test-key"));
  const bj = JSON.parse(backup);
  check("backup keeps chat versions and pins", bj.branches.length >= 1 && bj.conversations.some((c) => c.memories.length === 1));

  // Provider test (model list) through the backend.
  await page.click(".tab >> text=Providers");
  await page.click(".prov-row >> text=Mock");
  await page.click(".form-actions >> text=Test & get models");
  await page.waitForSelector(".status.ok >> text=Connected", { timeout: 30000 });
  check("provider test", true);
  await page.click(".dialog-head .icon-btn");

  // Only the models the browser version can run are offered.
  await page.click(".side-settings");
  await page.click(".tab >> text=On-device AI");
  const names = await page.$$eval(".dev-row", (r) => r.map((x) => x.textContent));
  check("on-device list fits the browser", names.length === 3 && !names.some((n) => n.includes("3.5")), names.map((n) => n.slice(0, 16)).join(" | "));
  await page.click(".dialog-head .icon-btn");

  // Put model files in place (as finished downloads would).
  const place = (url, name) => page.evaluate(async ([url, name]) => {
    const root = await navigator.storage.getDirectory();
    const dir = await root.getDirectoryHandle("models", { create: true });
    const fh = await dir.getFileHandle(name, { create: true });
    const w = await fh.createWritable();
    const r = await fetch(url);
    await r.body.pipeTo(w);
  }, [url, name]);

  if (process.env.WHISPER_GGUF && process.env.SPEECH_WAV) {
    await place(base + "/whisper.gguf", "whisper-tiny-q80.gguf");
    await page.reload();
    await page.waitForSelector(".composer textarea", { timeout: 30000 });
    await page.waitForTimeout(2000); // the speech model list loads after start
    await page.click(".btn-new");
    await page.click(".mic-btn");
    await page.waitForTimeout(1500);
    if (process.env.MICSHOT) await page.screenshot({ path: process.env.MICSHOT });
    await page.waitForSelector(".mic-btn.rec");
    await page.waitForTimeout(4000);
    const t0 = Date.now();
    await page.click(".mic-btn");
    await page.waitForFunction(() => document.querySelector(".composer textarea").value.trim().length > 3 || document.querySelector(".toast"), null, { timeout: 180000 }).catch(() => {});
    const said = (await page.inputValue(".composer textarea")) || (await page.textContent(".toast").catch(() => "")) || "(nothing)";
    check("voice input (Whisper in the browser)", /weather|today|hello|what is/i.test(said), `${said.slice(0, 60)} (${Math.round((Date.now() - t0) / 1000)} s)`);
    await page.fill(".composer textarea", "");
  }

  if (process.env.QWEN_GGUF) {
    await place(base + "/qwen.gguf", "Qwen2.5-0.5B-Instruct-Q4_K_M.gguf");
    await page.reload();
    await page.waitForSelector(".composer textarea", { timeout: 30000 });
    await page.click(".btn-new");
    await page.selectOption(".model-picker", "device::qwen2.5-0.5b");
    await page.fill(".composer textarea", "What is the capital of France? Answer in one word.");
    await page.keyboard.press("Enter");
    const t0 = Date.now();
    await page.waitForSelector(".msg.model:not(.live) .md", { timeout: 600000 });
    const ans = await page.textContent(".msg.model:not(.live) .md");
    check("on-device answer", /paris/i.test(ans), `${ans.trim().slice(0, 60)} (${Math.round((Date.now() - t0) / 1000)} s)`);
  }

  if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT });
  check("extension id fixed by the manifest key", !!manifest.key && appUrl.startsWith("chrome-extension://"));
  check("no errors in console", errors.length === 0, errors.join(" | "));

  // A second window can't open the same storage: it says so plainly.
  const second = await ctx.newPage();
  await second.goto(appUrl);
  await second.waitForSelector(".fatal", { timeout: 30000 });
  check("second window explains itself", /already open/i.test(await second.textContent(".fatal")));
  await second.close();
} finally {
  await ctx.close();
  provider.close();
  fs.rmSync(profile, { recursive: true, force: true });
  fs.rmSync(path.join(root, "seed.html"), { force: true });
}
console.log(failures ? `${failures} FAILED` : "all passed");
process.exit(failures ? 1 : 0);
