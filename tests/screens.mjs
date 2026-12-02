import { chromium } from "playwright";
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
const dist = path.resolve("ui/dist");
const src = fs.readFileSync("tests/rust-ui.mjs", "utf8");
const mockSrc = src.slice(src.indexOf("const mock = () => {"), src.indexOf("\nconst browser"));
const mock = eval("(" + mockSrc.replace("const mock = ", "").trim().replace(/;$/, "") + ")");
const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm", ".css": "text/css", ".svg": "image/svg+xml" };
const server = http.createServer((req, res) => {
  const p = path.join(dist, decodeURIComponent(new URL(req.url, "http://x").pathname));
  const file = fs.existsSync(p) && fs.statSync(p).isFile() ? p : path.join(dist, "index.html");
  res.writeHead(200, { "content-type": types[path.extname(file)] || "application/octet-stream" });
  fs.createReadStream(file).pipe(res);
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const url = `http://127.0.0.1:${server.address().port}/`;
const out = process.argv[2] || "/tmp/claude-0/shots";
fs.mkdirSync(out, { recursive: true });
const browser = await chromium.launch();
for (const scheme of (process.env.SCHEMES || "dark,light").split(",")) {
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 1, colorScheme: scheme });
  await page.addInitScript(mock);
  await page.goto(url);
  await page.waitForSelector(".welcome");
  const shot = (n) => page.screenshot({ path: `${out}/${scheme}-${n}.png` });
  await shot("1-welcome");
  // A provider and a chat.
  await page.click(".welcome >> text=Other AI providers");
  await page.selectOption(".dialog .add-row select", "groq");
  await page.click(".dialog .add-row .btn-primary");
  await page.fill(".dialog input[type=password]", "gsk_test_key");
  await page.click(".form-actions >> text=Save");
  await page.waitForSelector(".status.ok");
  await shot("0-provider-form");
  await page.click(".form-actions >> text=Back");
  await page.click(".dialog-head .icon-btn");
  await page.fill(".composer textarea", "math please and code please");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".msg.model:not(.live) .md");
  await page.waitForTimeout(300);
  await shot("2-chat");
  await page.click(".menu-btn");
  await page.waitForTimeout(400);
  await shot("3-drawer");
  await page.click(".side-link >> text=Characters");
  await page.waitForTimeout(400);
  await shot("4-characters");
  await page.click(".menu-btn").catch(() => {});
  await page.waitForTimeout(300);
  await page.click(".side-settings").catch(() => {});
  await page.waitForTimeout(300);
  for (const t of ["AI providers", "On-device AI", "You & style", "Memory", "Voice", "Appearance", "Data"]) {
    await page.click(`.tab >> text=${t}`);
    await page.waitForTimeout(150);
    await shot(`5-settings-${t.replace(/\W+/g, "")}`);
  }
  await page.close();
}
await browser.close();
server.close();
