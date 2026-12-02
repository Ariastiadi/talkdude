//! On-device AI in the browser: Qwen 2.5 and Llama 3.2 GGUF models run with
//! candle (pure Rust, WebAssembly). Slower than the app's llama.cpp, but private
//! and offline.

use candle_core::quantized::gguf_file;
use candle_core::{Device, IndexOp, Tensor};
use candle_transformers::generation::{LogitsProcessor, Sampling};
use candle_transformers::models::{quantized_llama, quantized_qwen2};
use tokio::sync::watch;

use talkdude_app::answer::device_messages;
use talkdude_app::{DeviceJob, Emit};
use talkdude_core::device::DeviceModel;
use talkdude_core::StreamEvent;

use crate::bpe::Bpe;
use crate::opfs;

/// Models the browser version can run (no Qwen 3.5: its design is not in candle yet).
pub const WEB_MODELS: &[&str] = &["qwen2.5-0.5b", "llama3.2-1b", "qwen2.5-1.5b"];

pub const N_CTX: u32 = 2048;
pub const MAX_OUT: u32 = 512;

enum Weights {
    Qwen2(quantized_qwen2::ModelWeights),
    Llama(quantized_llama::ModelWeights),
}

impl Weights {
    fn forward(&mut self, x: &Tensor, pos: usize) -> candle_core::Result<Tensor> {
        match self {
            Weights::Qwen2(m) => m.forward(x, pos),
            Weights::Llama(m) => m.forward(x, pos),
        }
    }
    fn clear(&mut self) {
        match self {
            Weights::Qwen2(m) => m.clear_kv_cache(),
            Weights::Llama(m) => m.clear_kv_cache(),
        }
    }
}

pub struct Llm {
    pub file: String,
    weights: Weights,
    tok: Bpe,
    llama: bool,
    stops: Vec<u32>,
}

pub async fn load(m: &DeviceModel) -> Result<Llm, String> {
    let h = opfs::sync_handle(m.file(), false).await?;
    let mut r = opfs::SyncReader::new(h)?;
    let ct = gguf_file::Content::read(&mut r).map_err(|e| e.to_string())?;
    let arch = ct.metadata.get("general.architecture").and_then(|v| v.to_string().ok()).cloned().unwrap_or_default();
    let tok = Bpe::from_gguf(&ct)?;
    let device = Device::Cpu;
    let llama = arch == "llama";
    let weights = if llama {
        Weights::Llama(quantized_llama::ModelWeights::from_gguf(ct, &mut r, &device).map_err(|e| e.to_string())?)
    } else {
        Weights::Qwen2(quantized_qwen2::ModelWeights::from_gguf(ct, &mut r, &device).map_err(|e| e.to_string())?)
    };
    let stops: Vec<u32> = ["<|im_end|>", "<|endoftext|>", "<|eot_id|>", "<|end_of_text|>", "<|eom_id|>"]
        .iter()
        .filter_map(|t| tok.id(t))
        .collect();
    Ok(Llm { file: m.file().to_string(), weights, tok, llama, stops })
}

impl Llm {
    fn prompt(&self, msgs: &[talkdude_core::device::LocalMessage]) -> String {
        let mut p = String::new();
        if self.llama {
            p.push_str("<|begin_of_text|>");
            for m in msgs {
                p.push_str(&format!("<|start_header_id|>{}<|end_header_id|>\n\n{}<|eot_id|>", m.role, m.content.trim()));
            }
            p.push_str("<|start_header_id|>assistant<|end_header_id|>\n\n");
        } else {
            for m in msgs {
                p.push_str(&format!("<|im_start|>{}\n{}<|im_end|>\n", m.role, m.content.trim()));
            }
            p.push_str("<|im_start|>assistant\n");
        }
        p
    }

    /// Writes an answer, yielding to the browser between tokens so "Stop" works.
    pub async fn generate(&mut self, job: &DeviceJob, cancel: &watch::Receiver<bool>, emit: &mut Emit) -> Result<bool, String> {
        let msgs = device_messages(&job.system, &job.turns, N_CTX, MAX_OUT, false);
        let mut tokens = self.tok.encode(&self.prompt(&msgs));
        let limit = (N_CTX - MAX_OUT) as usize;
        if tokens.len() > limit {
            tokens.drain(..tokens.len() - limit);
        }
        self.weights.clear();
        let device = Device::Cpu;
        let mut lp = LogitsProcessor::from_sampling(
            js_sys::Date::now() as u64,
            Sampling::TopKThenTopP { k: 40, p: 0.9, temperature: 0.7 },
        );
        // Read the prompt in pieces.
        let mut pos = 0;
        let mut logits = None;
        for chunk in tokens.chunks(64) {
            if *cancel.borrow() {
                return Ok(false);
            }
            let input = Tensor::new(chunk, &device).and_then(|t| t.unsqueeze(0)).map_err(|e| e.to_string())?;
            logits = Some(self.weights.forward(&input, pos).map_err(|e| e.to_string())?);
            pos += chunk.len();
            yield_now().await;
        }
        let mut logits = logits.ok_or("Empty prompt")?;
        let mut out: Vec<u32> = Vec::new();
        let mut pending: Vec<u8> = Vec::new();
        let mut got = false;
        for _ in 0..MAX_OUT {
            if *cancel.borrow() {
                break;
            }
            let l = logits.squeeze(0).and_then(|l| if l.rank() == 2 { l.i(l.dim(0)? - 1) } else { Ok(l) }).map_err(|e| e.to_string())?;
            let start = out.len().saturating_sub(64);
            let l = candle_transformers::utils::apply_repeat_penalty(&l, 1.1, &out[start..]).map_err(|e| e.to_string())?;
            let next = lp.sample(&l).map_err(|e| e.to_string())?;
            if self.stops.contains(&next) {
                break;
            }
            out.push(next);
            pending.extend(self.tok.token_bytes(next));
            let text = take_utf8(&mut pending);
            if !text.is_empty() {
                got = true;
                emit(StreamEvent::Text(text));
            }
            let input = Tensor::new(&[next], &device).and_then(|t| t.unsqueeze(0)).map_err(|e| e.to_string())?;
            logits = self.weights.forward(&input, pos).map_err(|e| e.to_string())?;
            pos += 1;
            yield_now().await;
        }
        if !pending.is_empty() {
            let rest = String::from_utf8_lossy(&pending).into_owned();
            if !rest.is_empty() {
                got = true;
                emit(StreamEvent::Text(rest));
            }
        }
        Ok(got)
    }
}

fn take_utf8(buf: &mut Vec<u8>) -> String {
    let valid = match std::str::from_utf8(buf) {
        Ok(_) => buf.len(),
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        Err(_) => {
            let s = String::from_utf8_lossy(buf).into_owned();
            buf.clear();
            return s;
        }
    };
    let s = String::from_utf8(buf[..valid].to_vec()).unwrap_or_default();
    buf.drain(..valid);
    s
}

/// Lets the browser handle messages (like "Stop") before going on.
pub async fn yield_now() {
    gloo_timers::future::TimeoutFuture::new(0).await;
}
