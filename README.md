<p align="center">
  <img src="src-tauri/icons/128x128@2x.png" width="120" alt="talkdude icon" />
</p>

<h1 align="center">talkdude</h1>

<p align="center">
  An AI chat app for Android, Windows, Mac and Linux.<br/>
  Runs a model on your device, or uses your own API key.
</p>

<p align="center">
  <a href="https://apps.obtainium.imranr.dev/redirect?r=obtainium://app/%7B%22id%22%3A%22io.github.ariastiadi.talkdude%22%2C%22url%22%3A%22https%3A%2F%2Fgithub.com%2FAriastiadi%2Ftalkdude%22%2C%22author%22%3A%22Ariastiadi%22%2C%22name%22%3A%22talkdude%22%7D"><img src="docs/badges/obtainium.png" height="48" alt="Get it on Obtainium" /></a>
</p>

<p align="center">
  <img src="docs/screenshots/welcome.png" width="200" alt="Choose how talkdude thinks" />
  <img src="docs/screenshots/characters.png" width="200" alt="Character gallery" />
  <img src="docs/screenshots/chat.png" width="200" alt="Chatting with Arfa" />
  <img src="docs/screenshots/create.png" width="200" alt="Create a Chat AI" />
  <img src="docs/screenshots/settings.png" width="200" alt="On-device models" />
</p>

There is no account and no talkdude server. Chats are stored on your device. The whole app, screen included, is written in Rust.

## New in 2.0.7

- The on-device AI keeps the chat in memory, so it no longer reads the whole chat again before every answer. 64-bit Android phones use faster processor instructions.
- Long answers, long chats and typing are smoother on slow phones. A chat opens with its newest 40 messages; the earlier ones load when you ask.
- Web search reads pages at the same time instead of one after another.
- The AI's default style is shorter and more direct.
- Fixed: a blank screen on phones with an old Android System WebView (80 to 96).
- Fixed: tapping a chat in the list on a phone sometimes did nothing.
- Fixed: Stop now ends a big Gemini upload at once.
- Fixed: a chat could open in the middle instead of at its newest message.

Older versions: [changelogs](fastlane/metadata/android/en-US/changelogs).

## Features

**AI**

- On-device models, no key needed: Qwen 3.5 (0.8B, 2B, 4B), Qwen 2.5 (0.5B, 1.5B) and Llama 3.2 1B. Qwen 3.5 can also read pictures.
- Your own key for Gemini, Claude, OpenAI, Groq, OpenRouter, DeepSeek, Mistral, Ollama or any OpenAI-compatible server. If a model hits its limit, another one of yours answers.
- Web search and link reading with every model, with sources listed. Search, thinking and Gemini code execution are switched on per chat.

**Chats**

- Edit any message or have an answer written again; earlier versions stay. Continue from any answer in a new chat.
- Memory: say “save to memory: I like coffee” or “forget the coffee”. You can read, edit and delete every note.
- Search, pin, archive, export to Markdown, and back up everything to one file.

**Files and voice**

- Attach pictures, PDF, Word, text and code. Gemini also takes sound, video and PDF up to 2 GB.
- Speak instead of typing (Whisper, on your device), have answers read aloud, or use hands-free voice chat with the camera.

**Characters**

- Chat with built-in characters or create your own. Imports and exports Character Cards V2/V3 (SillyTavern, Chub).

**Code and math**

- Coloured code with Copy, and Run for JavaScript in a closed-off worker without network or file access. Formulas are drawn properly.

## Install

**Android 7.0 or newer** (with Android System WebView 80 or newer): use the Obtainium badge above, [Komi Store](https://github-store.org/app?repo=Ariastiadi/talkdude), or the APK from [Releases](https://github.com/Ariastiadi/talkdude/releases/latest). Most phones need `arm64-v8a`; old 32-bit phones need `armeabi-v7a`. Updates install over the old version.

**Computers:** from [Releases](https://github.com/Ariastiadi/talkdude/releases/latest):

| System | File |
|--------|------|
| Windows 10/11 | `.exe` or `.msi` |
| Windows with Smart App Control | `talkdude-windows-edge-setup.zip`: runs inside Microsoft Edge, no admin rights needed. On-device AI is slower there and can't read pictures. |
| macOS 11+ (Apple Silicon) | `talkdude-macos-arm64.dmg`. Not signed by Apple: the first time, right-click the app and choose **Open**. |
| Linux (Ubuntu 24.04, Debian 13, Fedora 40 or newer) | `.AppImage`, `.deb` or `.rpm`. If the AppImage stops with an EGL error, use one of the other two. |

**On-device AI** needs about 1.5 GB of free memory for the small models, 3 GB for Qwen 3.5 2B and 5 GB for 4B. On 64-bit Android it also needs a processor from about 2018 or newer (ARMv8.2).

## Start

1. Tap **Download and start** for on-device AI, or paste a free [Gemini key](https://aistudio.google.com/app/apikey).
2. Add more providers in **Settings → AI providers**: paste a key, then **Test & get models**.
3. Switch models at the top of the screen.

To use Ollama on a PC from your phone, start it with `OLLAMA_HOST=0.0.0.0` and enter `http://<pc-ip>:11434/v1` as the Base URL.

## Privacy

- With on-device AI, what you type stays on the device. Links you paste are opened to read them.
- With a cloud provider, messages go from the app to that provider with your key, under its privacy policy. Large files for Gemini stay on Google's servers for 48 hours.
- Web search is off until you turn it on. It sends your search words to DuckDuckGo or Wikipedia, or to Google with Gemini.
- API keys are kept in Windows Credential Manager, macOS Keychain or the app's private storage. The screen can't read them back, and backups don't contain them.
- No ads, trackers or analytics.

## Verify the APK

SHA-256 of the signing certificate:

```
D4:5F:DB:5A:21:66:FB:3A:D6:0D:0D:3E:70:E6:66:AD:67:49:58:EF:27:D4:4A:81:F9:02:B4:5E:E8:8D:D0:44
```

## Build

| Folder | Contents |
|--------|----------|
| `ui/` | The screen: [Leptos](https://leptos.dev/), compiled to WebAssembly |
| `crates/core` | Providers, streaming, memory, web search, Markdown |
| `crates/app` | Database, answers, backup, documents, Whisper |
| `src-tauri` | The app itself: [Tauri v2](https://v2.tauri.app/), key store, [llama.cpp](https://github.com/ggml-org/llama.cpp) |
| `web/`, `windows-edge/` | The Edge version and its installer |

You need [Rust](https://www.rust-lang.org/), [Trunk](https://trunkrs.dev/), [Bun](https://bun.sh/), CMake, LLVM/clang and the [Tauri packages](https://v2.tauri.app/start/prerequisites/) for your system. Android also needs the SDK and NDK; without a keystore the APK is unsigned.

```bash
rustup target add wasm32-unknown-unknown && cargo install trunk
bun install
bun run tauri dev                 # run it
bun run tauri build               # desktop
bun run tauri android build --apk # Android
bash scripts/build-edge.sh windows-edge/talkdude-edge  # Edge
```

Tests:

```bash
(cd crates/core && cargo test --features net)
(cd crates/app && cargo test)
(cd ui && trunk build --release) && node tests/rust-ui.mjs ui/dist
node tests/edge.mjs windows-edge/talkdude-edge
```

GitHub Actions builds every platform on each push to `main`, and publishes a release when the version in `src-tauri/tauri.conf.json` is new.

## License

[GNU GPL v3.0 or later](LICENSE). talkdude started as a fork of [Lumi AI](https://github.com/iamlooper/Lumi-AI) by Looper (MIT); that license and the font credits are in [NOTICE.md](NOTICE.md). Model weights come from Hugging Face under their own licenses (Qwen: Apache-2.0, Llama 3.2: Llama 3.2 Community License).
