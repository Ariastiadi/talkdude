<p align="center">
  <img src="src-tauri/icons/128x128@2x.png" width="120" alt="talkdude icon" />
</p>

<h1 align="center">talkdude</h1>

<p align="center">
  A free, private AI chat companion for Android, Windows, Mac and Linux.<br/>
  No account. No chat limits. Works offline.
</p>

<p align="center">
  <a href="https://apps.obtainium.imranr.dev/redirect?r=obtainium://app/%7B%22id%22%3A%22io.github.ariastiadi.talkdude%22%2C%22url%22%3A%22https%3A%2F%2Fgithub.com%2FAriastiadi%2Ftalkdude%22%2C%22author%22%3A%22Ariastiadi%22%2C%22name%22%3A%22talkdude%22%7D"><img src="docs/badges/obtainium.png" height="48" alt="Get it on Obtainium" /></a>
</p>

---

> **New in 2.0.7:** faster. The on-device AI keeps the chat in memory between answers, so the next answer starts in a moment instead of reading the whole chat again, and on 64-bit phones it uses the faster instructions of 2018-and-newer processors. The screen keeps up with long answers on slower phones, long chats open at once (newest messages first, earlier ones on request), and typing no longer lags. Fixed: tapping a chat in the list on a phone sometimes did nothing, and a chat could open in the middle instead of at its newest message.
>
> **New in 2.0.6:** each chat keeps its own **Tools** (web search, thinking, code execution) as in talkdude 1. Gemini gets **big files** again: sound, video and PDF up to 2 GB go through Gemini's Files API (kept there 48 hours), and **PDFs go to Gemini as files**, so scanned PDFs can be read too (other AIs still get the PDF's text).
>
> **New in 2.0.5:** the last things from talkdude 1 are back: **archive** chats, **pinned memories** per chat (always sent to the AI there), editing **any** of your messages while the chat as it was stays as a version (‹ 1/2 ›), **continue from an answer in a new chat**, chat titles written by the AI, **copy** a character, sound and video files for Gemini, an OpenRouter preset with all models, and removing a model's picture support on its own. Chats moved from talkdude 1 by 2.0.0–2.0.4 get back their pinned memories, archive, earlier answers and edit versions.
>
> **New in 2.0.4:** smaller again (Android about 11 MB, Windows, Mac and Linux about 1.7 MB smaller): **Run** now uses the device's own JavaScript engine in a closed-off worker. The Linux version runs on Ubuntu 24.04, Debian 13, Fedora 40 and newer again (2.0.2 and 2.0.3 needed Ubuntu 26.04), and its AppImage is about 8 MB smaller.
>
> **New in 2.0.3:** a smaller download (about 1 MB less for Android, a third less for the Edge version) with the same speed, and the character editor asks before throwing away unsaved changes.
>
> **New in 2.0.2:** a full review fixed about 60 problems: Gemini 3 Pro works, Google search sources stay with the answer, Back on Android and Escape close the window on top instead of leaving the app, answers can be selected and copied, "forget …" removes the right memory, runaway JavaScript in Run stops by itself, backups now include your settings and instructions, the microphone and camera work on Linux, and more.
>
> **New in 2.0: rebuilt in Rust, safer.** The whole app (screen and engine) is now written in Rust. Your API keys are kept in the system's key store (Windows Credential Manager, macOS Keychain, Android's private app storage) and never reach the screen; all requests to AI providers go through the app's Rust core; answers are shown with strict safety rules, so text from an AI or a web page can't run code. Your chats, providers, keys, memory and characters from talkdude 1 are moved over automatically on the first start.
>
> Voice comes along too: speak instead of typing, hands-free voice chat and answers read aloud. Speech recognition is now Whisper running in Rust on your device.
>
> Everything from talkdude 1 is back: the "Create a Chat AI" character creator, Tools (web search, thinking levels, Gemini code execution, your own instructions), switching to another model when one hits its limit, answer versions, editing answers, pinning to memory, math and coloured code, pictures made by Gemini, voice chat with the camera, backup and Character Cards. The Windows Edge version is Rust too now. (Running Python code from 1.x is not back yet; JavaScript runs.)

<p align="center">
  <img src="docs/screenshots/welcome.png" width="200" alt="Choose how talkdude thinks" />
  <img src="docs/screenshots/characters.png" width="200" alt="Character gallery" />
  <img src="docs/screenshots/chat.png" width="200" alt="Chatting with Arfa" />
  <img src="docs/screenshots/create.png" width="200" alt="Create a Chat AI" />
  <img src="docs/screenshots/settings.png" width="200" alt="On-device models" />
</p>

## What it does

talkdude is a chat app for talking with AI: ask questions, write, brainstorm, or role-play with characters in the style of Chai and Character.AI. Pick how it thinks on the first launch:

- **On-device AI:** a small open model (Qwen 3.5, Qwen 2.5 or Llama 3.2) runs inside the app. Free, unlimited, private and offline. Qwen 3.5 can also look at pictures.
- **Cloud AI with your own free key:** Google Gemini, Groq, OpenRouter's free models, or paid providers like OpenAI and Claude.

Your chats are stored only on your device. talkdude has no server of its own.

## Features

- **Works with no key at all.** Download a model once in Settings → On-device AI, then chat as much as you like, even in airplane mode: Qwen 3.5 0.8B (580 MB), 2B (1.4 GB) or 4B (3 GB), Qwen 2.5 0.5B / 1.5B, or Llama 3.2 1B. Downloads that get cut off continue where they stopped. On 64-bit Android the on-device AI needs a processor from about 2018 or newer (ARMv8.2); older phones can use Gemini or another provider.
- **The built-in AI can see.** Add picture support to a Qwen 3.5 model (one extra download) and attach a photo, fully offline. Qwen 3.5 can also **Think** before answering.
- **Many providers in one model picker.** Gemini and Gemma, Claude, OpenAI, Groq, OpenRouter (free models), DeepSeek, Mistral, Ollama, or any OpenAI-compatible server.
- **Memory, like ChatGPT, Gemini and Claude.** talkdude learns what you tell it about yourself and you can say it out loud: *“save to memory: I live in Bandung”*, *“ingat ya, aku suka kopi”*, *“lupakan soal kopi”*. The relevant notes go to the AI in every chat. See, search, edit or delete everything in Settings → Memory.
- **Files, links and web search for every AI.** Attach pictures, PDF, Word (.docx), text and code files; they are read on your device. With Gemini you can also attach sound and video, and PDFs go to Gemini as files (big files up to 2 GB through Gemini's Files API, kept there 48 hours). Links in your message are opened, and **Tools → Web search** searches DuckDuckGo (with DuckDuckGo Lite and Wikipedia as backups); Gemini searches Google itself. Answers list their sources.
- **Tools under the message box.** Web search, **Think first** (with Low / Medium / High for Gemini 3), Gemini **code execution** (it writes and runs Python to work things out), and your own instructions, each switched on with one tap.
- **Keeps going.** When a model hits its limit, another of your models answers (you can turn this off). The Gemini content filter can be switched off in Settings (18+).
- **Voice for every AI.** Tap the mic to speak instead of typing, or the wave button for a hands-free **voice chat**: talkdude listens, sends what you said, reads the answer and listens again. Turn on the camera in voice chat and the AI also sees what you show it. Speech is turned into text on your device by OpenAI's Whisper running in Rust ([candle](https://github.com/huggingface/candle)); Indonesian and English are detected automatically. Pick Whisper tiny (42 MB) or base (290 MB, better Indonesian) in Settings → Voice. Answers can be read aloud with your device's own voices.
- **Characters.** Chat with built-in characters (Sora, Captain Reyes, Arfa, Detective Lin…) or **Create a Chat AI** in three steps: a photo or emoji, personality traits, how they talk and what they are to you, then the first message. Built-ins can be edited and reset. Import Character Card V2/V3 files (JSON or PNG, as used by SillyTavern and Chub) and export your own as cards.
- **Your style.** Tell talkdude your name, how it should answer, and add your own instructions to switch on and off (Settings → You & style).
- **Chats.** Search, pin, archive, rename and delete chats (one by one or several at once); a new chat gets a short title from its AI. Edit any of your messages (the chat as it was stays as a version you can flip back to with ‹ ›), have an answer written again and flip between its versions, edit an answer, or continue from any answer in a new chat. **Pinned memories** (the pin button on an answer, or the pin at the top) are always sent to the AI in that chat. Save a chat as a Markdown file with the export button.
- **Code and math.** Code in answers is coloured and has a Copy button; JavaScript also has **Run**: the code runs in a closed-off worker with no access to your files, the network or the app, and is stopped after 8 seconds (the Edge version uses the [Boa](https://boajs.dev) engine). Math ($…$) is shown as real formulas. Pictures made by Gemini image models can be saved with one tap.
- **Backup.** Settings → Data → *Back up everything* saves your chats, memory, characters and settings (never your API keys) to one file in Downloads; *Restore a backup* brings them back on any device, also from talkdude 1 backups.
- **No chat limits.** talkdude never counts your messages.
- **Nothing-inspired look.** Black and white, a single red dot, dot-matrix headings. Dark, light or follow the system.

## Privacy and security

- Chats, characters, memory and settings are stored on your device in the app's own database. There is no talkdude account or server.
- API keys are stored by the Rust side of the app (Windows Credential Manager, macOS Keychain, or private app storage on Android and Linux). The screen can save or remove a key but can never read it back. On Android the keys are left out of phone backups and phone-to-phone transfers. (The Edge version keeps keys in the browser's private storage for the talkdude extension.)
- The screen runs with a strict Content Security Policy and only talks to the app itself; answers are rendered with raw HTML switched off and only http(s) links allowed. Servers on the internet must use https:// (http:// only for this device or your home network, e.g. Ollama).
- On-device models run entirely on your device. After the one-time download from Hugging Face, nothing you type leaves the device, except links you paste into a message: talkdude opens those to read them.
- When you use a cloud provider, your messages go straight from the app to that provider with your own key, under that provider's privacy policy.
- Voice input never leaves your device: Whisper turns it into text on the device and only the text goes to the AI you chose. The microphone is on only while the mic button or voice chat is active.
- Web search is off until you switch it on. When on, the words you search for are sent to DuckDuckGo (or Wikipedia); Gemini models search with Google instead.
- No ads, no trackers, no analytics. The code is open for anyone to check.

## Install

### Android

Pick one:

- **Obtainium:** tap the badge above, or add `https://github.com/Ariastiadi/talkdude`. Obtainium keeps the app updated.
- **Komi Store:** [open talkdude in Komi Store](https://github-store.org/app?repo=Ariastiadi/talkdude)
- **Manually:** download `talkdude-android-arm64-v8a.apk` from [Releases](https://github.com/Ariastiadi/talkdude/releases/latest). Most phones need `arm64-v8a`; older 32-bit phones need `armeabi-v7a`.

Updates install over the old version without uninstalling.

### Windows, Mac and Linux

Download from [Releases](https://github.com/Ariastiadi/talkdude/releases/latest):

| Platform | Files |
|----------|-------|
| Windows  | `.exe` installer or `.msi` |
| Windows with Smart App Control | `talkdude-windows-edge-setup.zip`: unzip it and run the setup. It runs talkdude inside Microsoft Edge, so Smart App Control doesn't block it, and needs no admin rights. Same Rust app, compiled to WebAssembly; its on-device AI is slower than the app's and can't see pictures. Chats from talkdude 1 for Edge move over on the first start. |
| Mac (Apple Silicon) | `talkdude-macos-arm64.dmg`. It isn't signed with an Apple developer ID yet: the first time, right-click the app → **Open**. |
| Linux    | `.AppImage`, `.deb` or `.rpm` |

`talkdude-android-play.aab` is the app bundle for publishing on Google Play. An iPhone version needs an Apple developer account and isn't available yet.

> **Arch/Fedora:** if the AppImage crashes with an EGL display error, use the `.rpm` or convert the `.deb` with `debtap`.

## Getting started

1. Open talkdude and choose **On-device AI → Download and start** (free, no key), or paste a free [Gemini API key](https://aistudio.google.com/app/apikey) and tap **Start**.
2. More providers: **Settings → AI providers**, pick one (Groq, OpenRouter, Claude, …), paste your key, then **Test & get models**.
3. Switch models any time from the model picker at the top.

**Ollama on your phone:** run Ollama on a PC in the same Wi-Fi network with `OLLAMA_HOST=0.0.0.0`, then use `http://<pc-ip>:11434/v1` as the Base URL.

## Verify the APK

Every Android release is signed with the same key. The SHA-256 fingerprint of the signing certificate is:

```
D4:5F:DB:5A:21:66:FB:3A:D6:0D:0D:3E:70:E6:66:AD:67:49:58:EF:27:D4:4A:81:F9:02:B4:5E:E8:8D:D0:44
```

## Requirements

- Android 7.0 (API 24) or newer. On-device models need roughly 1.5 GB of free RAM for the small ones, 3 GB for Qwen 3.5 2B and 5 GB for Qwen 3.5 4B.
- Windows 10/11, macOS 11+ on Apple Silicon, or a recent 64-bit Linux desktop.

## Build from source

talkdude is written in Rust:

- `ui/`: the screen, [Leptos](https://leptos.dev/) compiled to WebAssembly.
- `crates/core`: providers, streaming, memory, web search, safe Markdown with code colours and math.
- `crates/app`: the app backend (SQLite, answers, learning, backup, documents, Run, Whisper), shared by both versions below.
- `src-tauri`: the app for Android, Windows, macOS and Linux ([Tauri v2](https://v2.tauri.app/), key store, on-device AI with [llama.cpp](https://github.com/ggml-org/llama.cpp)).
- `web/`: the Edge version's backend, running in a worker (SQLite in the browser's private storage, on-device AI with [candle](https://github.com/huggingface/candle)). `windows-edge/` packs it as an Edge extension with an installer.

You need [Rust](https://www.rust-lang.org/) with the `wasm32-unknown-unknown` target, [Trunk](https://trunkrs.dev/), [Bun](https://bun.sh/) (for the Tauri CLI), CMake and LLVM/clang (for llama.cpp, and SQLite in the Edge version), the [Tauri system packages](https://v2.tauri.app/start/prerequisites/) for your platform and, for Android, the Android SDK and NDK. Android release builds are signed when `src-tauri/gen/android/keystore.properties` (or the `ANDROID_KEYSTORE_*` variables) is present; without it the APK is built unsigned.

```bash
rustup target add wasm32-unknown-unknown && cargo install trunk
bun install
bun run tauri dev                 # development build
bun run tauri build               # desktop release build
bun run tauri android build --apk # Android
bash scripts/build-edge.sh windows-edge/talkdude-edge  # Edge version
```

Tests: `cargo test` in `crates/core` (with `--features net`) and `crates/app`; after `trunk build --release` in `ui/`, `node tests/rust-ui.mjs ui/dist` (the screen with a stand-in backend); and `node tests/edge.mjs windows-edge/talkdude-edge` (the real backend inside the Edge extension, in Chromium). GitHub Actions runs them and builds every platform on each push to `main`. When the `version` in `src-tauri/tauri.conf.json` has no release yet, a new GitHub Release is published.

## License

talkdude is free software under the [GNU General Public License v3.0 or later](LICENSE).

It started as a fork of [Lumi AI](https://github.com/iamlooper/Lumi-AI) by Looper (MIT). The original MIT license text and third-party credits (Doto font, OFL) are in [NOTICE.md](NOTICE.md). On-device model weights are downloaded from Hugging Face and keep their own licenses (Qwen 2.5 and Qwen 3.5: Apache-2.0; Llama 3.2: Llama 3.2 Community License).
