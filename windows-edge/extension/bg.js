// Opens talkdude when the start page (the shortcut's page) or the toolbar button asks.
// Everything else in talkdude runs in Rust (WebAssembly).
const APP = chrome.runtime.getURL("index.html");

chrome.runtime.onMessage.addListener((msg, sender) => {
  if (msg && msg.open && sender.tab && sender.tab.id !== undefined) {
    chrome.tabs.update(sender.tab.id, { url: APP });
  }
});

chrome.action.onClicked.addListener(() => {
  chrome.windows.create({ url: APP, type: "popup", width: 1100, height: 760 });
});
