// Runs only on talkdude's start page (index.html in the install folder).
// The first time after talkdude 1 for Edge, its chats and settings (kept in the
// start page's storage) are handed to talkdude 2, which moves them into its own
// database and keeps the API keys there. Then talkdude opens.
(async () => {
  const OLD = "LumiAI";
  const STORES = ["settings", "conversations", "messages", "characters", "customInstructions"];

  const request = (r) => new Promise((ok, fail) => { r.onsuccess = () => ok(r.result); r.onerror = () => fail(r.error); });

  async function handOver() {
    if (localStorage.getItem("td2-handover") === "1") return;
    const dbs = indexedDB.databases ? await indexedDB.databases() : [];
    if (!dbs.some((d) => d.name === OLD)) { localStorage.setItem("td2-handover", "1"); return; }
    const db = await request(indexedDB.open(OLD));
    const data = {};
    for (const s of STORES) {
      if (db.objectStoreNames.contains(s)) data[s] = await request(db.transaction(s).objectStore(s).getAll());
    }
    await chrome.storage.local.set({ v1: data });
    // The keys now wait in talkdude 2's storage; remove them from the old place.
    if (db.objectStoreNames.contains("settings")) {
      const st = db.transaction("settings", "readwrite").objectStore("settings");
      await request(st.delete("gemini_api_key"));
      const p = (data.settings || []).find((x) => x.key === "talkdude_providers");
      if (p && Array.isArray(p.value)) await request(st.put({ ...p, value: p.value.map((x) => ({ ...x, apiKey: "" })) }));
    }
    db.close();
    localStorage.setItem("td2-handover", "1");
  }

  try { await handOver(); } catch (e) { console.warn("talkdude: talkdude 1 data was not handed over", e); }
  chrome.runtime.sendMessage({ open: true });
})();
