// Opens talkdude when the start page (the shortcut's page) or the toolbar button asks.
// Everything else in talkdude runs in Rust (WebAssembly).
const APP = chrome.runtime.getURL("index.html");

// talkdude's storage can only be open in one window at a time: reuse it.
async function focusOpen() {
  // The extension's own open pages (needs no extra permission; Edge 116 and newer).
  if (typeof chrome.runtime.getContexts !== "function") return false;
  let open;
  try {
    open = await chrome.runtime.getContexts({ contextTypes: ["TAB"] });
  } catch (e) {
    return false;
  }
  const t = open.find((x) => x.documentUrl && x.documentUrl.startsWith(APP) && x.tabId >= 0);
  if (!t) return false;
  try {
    await chrome.tabs.update(t.tabId, { active: true });
    if (t.windowId >= 0) await chrome.windows.update(t.windowId, { focused: true });
    return true;
  } catch (e) {
    return false;
  }
}

chrome.runtime.onMessage.addListener((msg, sender) => {
  if (!(msg && msg.open && sender.tab && sender.tab.id !== undefined)) return;
  const launcher = sender.tab.id;
  focusOpen()
    .catch(() => false)
    .then((found) => {
      if (found) chrome.tabs.remove(launcher);
      else chrome.tabs.update(launcher, { url: APP });
    });
});

chrome.action.onClicked.addListener(() => {
  focusOpen()
    .catch(() => false)
    .then((found) => {
      if (!found) chrome.windows.create({ url: APP, type: "popup", width: 1100, height: 760 });
    });
});
