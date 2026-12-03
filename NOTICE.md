# NOTICE

talkdude is licensed under the GNU General Public License v3.0 or later (see `LICENSE`).

talkdude began as a fork of **Lumi AI** by Looper (iamlooper),
https://github.com/iamlooper/Lumi-AI, which is licensed under the MIT License.
The MIT license text and copyright notice are preserved below as required.
All modifications made in talkdude are Copyright (c) 2026 Ariastiadi and are
distributed under the GPL-3.0-or-later.

## Third-party assets

- **Doto** dot-matrix font (subset, embedded in `ui/assets/theme.css`) — Copyright 2024
  The Doto Project Authors (https://github.com/oliverlalan/Doto), SIL Open Font
  License 1.1.

## Original Lumi AI license (MIT)

```
MIT License

Copyright (c) 2026 Looper

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## On-device AI

The app runs on-device models with [llama.cpp](https://github.com/ggml-org/llama.cpp) (MIT, © The ggml authors) through [llama-cpp-2](https://github.com/utilityai/llama-cpp-rs) (MIT or Apache-2.0). The Edge version runs them with [candle](https://github.com/huggingface/candle) (MIT or Apache-2.0, © Hugging Face) compiled to WebAssembly.

Model weights are not bundled. They are downloaded on request from Hugging Face and keep their own licenses: Qwen 2.5 (Apache-2.0) and Llama 3.2 (Llama 3.2 Community License, "Built with Llama").

The idea of combining speech input, pictures and spoken answers came from [abuhanifah86/multimodal-AI](https://github.com/abuhanifah86/multimodal-AI) (Whisper + LLaVA + gTTS); no code was taken from it.

## Qwen 3.5

The optional on-device Qwen 3.5 models and their vision projectors are made by the Qwen team (Alibaba Cloud), Apache License 2.0, and are downloaded from Hugging Face (bartowski's GGUF builds) only if you choose them.

## talkdude 2 (Rust)

talkdude 2's screen and app core use these Rust libraries, each under its own license: [Leptos](https://github.com/leptos-rs/leptos) (MIT), [wasm-bindgen](https://github.com/rustwasm/wasm-bindgen) and web-sys (MIT or Apache-2.0), [Tauri](https://github.com/tauri-apps/tauri) (MIT or Apache-2.0), [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark) (MIT), [regex](https://github.com/rust-lang/regex) (MIT or Apache-2.0), [serde](https://github.com/serde-rs/serde) (MIT or Apache-2.0), [reqwest](https://github.com/seanmonstar/reqwest) with rustls (MIT or Apache-2.0), [tokio](https://github.com/tokio-rs/tokio) (MIT), [rusqlite](https://github.com/rusqlite/rusqlite) with SQLite (MIT; SQLite is public domain), [keyring](https://github.com/hwchen/keyring-rs) (MIT or Apache-2.0), [pdf-extract](https://github.com/jrmuizel/pdf-extract) (MIT), [zip](https://github.com/zip-rs/zip2) (MIT), [quick-xml](https://github.com/tafia/quick-xml) (MIT), [uuid](https://github.com/uuid-rs/uuid) and [url](https://github.com/servo/rust-url) (MIT or Apache-2.0). The screen is built with [Trunk](https://github.com/trunk-rs/trunk).

Voice input in talkdude 2 uses [candle](https://github.com/huggingface/candle) (MIT or Apache-2.0, © Hugging Face) to run OpenAI's [Whisper](https://github.com/openai/whisper) (MIT License, © OpenAI). The app includes Whisper's multilingual vocabulary (from the openai-whisper package) and the mel filter bank from candle's Whisper example. The models are downloaded when you choose them: Whisper tiny in the quantized GGUF build published by [lmz/candle-whisper](https://huggingface.co/lmz/candle-whisper), and Whisper base from [openai/whisper-base](https://huggingface.co/openai/whisper-base).

The **Run** button for JavaScript code in the Edge version uses the [Boa](https://github.com/boa-dev/boa) engine (MIT or Unlicense). Character cards are read and written with [base64](https://github.com/marshallpierce/rust-base64) (MIT or Apache-2.0).

Math in answers is turned into MathML with [latex2mathml](https://github.com/osanshouo/latex2mathml) (MIT). The Edge version keeps its data with SQLite through [sqlite-wasm-rs and sqlite-wasm-vfs](https://github.com/Spxg/sqlite-wasm-rs) (MIT; SQLite is public domain) and reads model tokenizers with [fancy-regex](https://github.com/fancy-regex/fancy-regex) (MIT). Whisper's log-mel spectrogram in `crates/app/src/mel.rs` follows candle's implementation (MIT or Apache-2.0), itself after whisper.cpp (MIT).

Also used: [tauri-plugin-opener](https://github.com/tauri-apps/plugins-workspace) (MIT or Apache-2.0), [tauri-plugin-android-fs](https://github.com/aiueo13/tauri-plugin-android-fs) (MIT or Apache-2.0), [webkit2gtk-rs](https://github.com/tauri-apps/webkit2gtk-rs) on Linux (MIT), [gloo-timers](https://github.com/rustwasm/gloo) (MIT or Apache-2.0), [futures](https://github.com/rust-lang/futures-rs) (MIT or Apache-2.0), [serde-wasm-bindgen](https://github.com/RReverser/serde-wasm-bindgen) (MIT), [console_error_panic_hook](https://github.com/rustwasm/console_error_panic_hook) (MIT or Apache-2.0), [getrandom](https://github.com/rust-random/getrandom) and js-sys (MIT or Apache-2.0). Each of these libraries keeps its own copyright notice and license; the full license texts are in each project's repository and in the crate sources on crates.io.
