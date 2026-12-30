//! Attachments: pictures are made smaller on the device; documents are read by
//! the Rust side of the app (PDF, Word, text, code).

use futures_util::future::{select, Either};
use leptos::prelude::*;
use base64::Engine as _;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

use talkdude_core::Image;

use crate::bridge;
use crate::state::{Attachment, Ctx};

const MAX_SIDE: f64 = 1536.0;

async fn picture(file: &web_sys::File) -> Result<(String, Image), String> {
    let w = web_sys::window().ok_or("no window")?;
    let bmp = JsFuture::from(w.create_image_bitmap_with_blob(file).map_err(|_| "This picture can't be opened.")?)
        .await
        .map_err(|_| "This picture can't be opened.")?
        .dyn_into::<web_sys::ImageBitmap>()
        .map_err(|_| "This picture can't be opened.")?;
    let (bw, bh) = (bmp.width() as f64, bmp.height() as f64);
    let scale = (MAX_SIDE / bw.max(bh)).min(1.0);
    let (cw, ch) = ((bw * scale).round().max(1.0), (bh * scale).round().max(1.0));
    let doc = w.document().ok_or("no document")?;
    let canvas = doc
        .create_element("canvas")
        .map_err(|_| "canvas")?
        .dyn_into::<web_sys::HtmlCanvasElement>()
        .map_err(|_| "canvas")?;
    canvas.set_width(cw as u32);
    canvas.set_height(ch as u32);
    let ctx = canvas
        .get_context("2d")
        .ok()
        .flatten()
        .and_then(|c| c.dyn_into::<web_sys::CanvasRenderingContext2d>().ok())
        .ok_or("canvas")?;
    // White behind transparent pictures (JPEG has no transparency).
    ctx.set_fill_style_str("#ffffff");
    ctx.fill_rect(0.0, 0.0, cw, ch);
    ctx.draw_image_with_image_bitmap_and_dw_and_dh(&bmp, 0.0, 0.0, cw, ch).map_err(|_| "draw")?;
    bmp.close();
    let url = canvas
        .to_data_url_with_type_and_encoder_options("image/jpeg", &wasm_bindgen::JsValue::from_f64(0.85))
        .map_err(|_| "encode")?;
    let data = url.split_once(',').map(|x| x.1.to_string()).unwrap_or_default();
    Ok((file.name(), Image { mime: "image/jpeg".into(), data, ..Default::default() }))
}

/// A small square avatar (data URL) from a picture.
pub async fn avatar_from(file: &web_sys::File) -> Option<String> {
    let w = web_sys::window()?;
    let bmp = JsFuture::from(w.create_image_bitmap_with_blob(file).ok()?).await.ok()?.dyn_into::<web_sys::ImageBitmap>().ok()?;
    let (bw, bh) = (bmp.width() as f64, bmp.height() as f64);
    let side = bw.min(bh);
    let canvas = w.document()?.create_element("canvas").ok()?.dyn_into::<web_sys::HtmlCanvasElement>().ok()?;
    canvas.set_width(256);
    canvas.set_height(256);
    let ctx = canvas.get_context("2d").ok()??.dyn_into::<web_sys::CanvasRenderingContext2d>().ok()?;
    ctx.draw_image_with_image_bitmap_and_sw_and_sh_and_dx_and_dy_and_dw_and_dh(&bmp, (bw - side) / 2.0, (bh - side) / 2.0, side, side, 0.0, 0.0, 256.0, 256.0).ok()?;
    bmp.close();
    canvas.to_data_url_with_type_and_encoder_options("image/jpeg", &wasm_bindgen::JsValue::from_f64(0.85)).ok()
}

pub async fn read_text(file: &web_sys::File) -> Result<String, String> {
    let t = JsFuture::from(file.text()).await.map_err(|_| "The file couldn't be read.")?;
    t.as_string().ok_or_else(|| "The file couldn't be read.".to_string())
}

pub async fn read_base64(file: &web_sys::File) -> Result<String, String> {
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes_of(file).await?))
}

async fn bytes_of(file: &web_sys::File) -> Result<Vec<u8>, String> {
    let buf = JsFuture::from(file.array_buffer()).await.map_err(|_| "The file couldn't be read.")?;
    Ok(js_sys::Uint8Array::new(&buf).to_vec())
}

/// Files up to this size go to Gemini inside the message; bigger ones through its Files API.
const INLINE_MAX: f64 = 15.0 * 1024.0 * 1024.0;
/// Gemini's limit for one file.
const MAX_GEMINI_FILE: f64 = 2.0 * 1024.0 * 1024.0 * 1024.0;
/// Upload pieces (a multiple of 256 KiB, as Google's uploads want).
const CHUNK: f64 = 8.0 * 1024.0 * 1024.0;

async fn slice_bytes(file: &web_sys::File, start: f64, end: f64) -> Result<Vec<u8>, String> {
    let blob = file.slice_with_f64_and_f64(start, end).map_err(|_| "The file couldn't be read.")?;
    let buf = JsFuture::from(blob.array_buffer()).await.map_err(|_| "The file couldn't be read.")?;
    Ok(js_sys::Uint8Array::new(&buf).to_vec())
}

/// Sends a sound, video or PDF file to Gemini: small ones in the message, big ones uploaded (kept 48 hours).
fn send_to_gemini(c: Ctx, f: web_sys::File, name: String, mime: String, provider: String) {
    let tag = format!("{name}#{}", js_sys::Math::random());
    let size = f.size();
    if size <= INLINE_MAX {
        c.attachments.update(|a| a.push(Attachment::Reading(tag.clone())));
        spawn_local(async move {
            let result = bytes_of(&f).await.map(|b| {
                Attachment::Picture(name.clone(), Image { mime: mime.clone(), data: base64::engine::general_purpose::STANDARD.encode(b), name: name.clone(), file: None })
            });
            finish(c, &tag, result);
        });
        return;
    }
    c.attachments.update(|a| a.push(Attachment::Uploading(tag.clone(), name.clone(), 0)));
    spawn_local(async move {
        let still_wanted = |c: Ctx, tag: &str| c.attachments.with_untracked(|a| a.iter().any(|x| matches!(x, Attachment::Uploading(t, _, _) if t == tag)));
        let id = match bridge::gemini_upload_start(&provider, &name, &mime, size as u64).await {
            Ok(id) => id,
            Err(e) => return finish(c, &tag, Err(e)),
        };
        let mut offset = 0.0;
        loop {
            if !still_wanted(c, &tag) {
                bridge::gemini_upload_cancel(&id).await;
                return;
            }
            let end = (offset + CHUNK).min(size);
            let last = end >= size;
            let bytes = match slice_bytes(&f, offset, end).await {
                Ok(b) => b,
                Err(e) => {
                    bridge::gemini_upload_cancel(&id).await;
                    return finish(c, &tag, Err(e));
                }
            };
            let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
            // Stop works at once, not only between two pieces.
            let sent = {
                let send = std::pin::pin!(bridge::gemini_upload_chunk(&id, offset as u64, &b64, last));
                let removed = std::pin::pin!(async {
                    while still_wanted(c, &tag) {
                        crate::mic::sleep(200).await;
                    }
                });
                match select(send, removed).await {
                    Either::Left((r, _)) => r,
                    Either::Right(_) => continue,
                }
            };
            match sent {
                Ok(Some(img)) => return finish(c, &tag, Ok(Attachment::Picture(name.clone(), img))),
                Ok(None) if !last => {
                    offset = end;
                    let pct = ((offset / size) * 100.0).min(99.0) as u8;
                    c.attachments.update(|a| {
                        if let Some(Attachment::Uploading(_, _, p)) = a.iter_mut().find(|x| matches!(x, Attachment::Uploading(t, _, _) if *t == tag)) {
                            *p = pct;
                        }
                    });
                }
                Ok(None) => return finish(c, &tag, Err("Gemini didn't keep the file. Try again.".into())),
                Err(e) => return finish(c, &tag, Err(e)),
            }
        }
    });
}

/// Puts the finished attachment where its placeholder was (or drops it with a message).
fn finish(c: Ctx, tag: &str, result: Result<Attachment, String>) {
    c.attachments.update(|a| {
        let at = a.iter().position(|x| match x {
            Attachment::Reading(t) | Attachment::Uploading(t, _, _) => t == tag,
            _ => false,
        });
        if let Some(i) = at {
            match result {
                Ok(att) => a[i] = att,
                Err(e) => {
                    a.remove(i);
                    c.notify(e);
                }
            }
        }
    });
}

/// Adds the chosen files to the message being written.
pub fn add(c: Ctx, files: web_sys::FileList) {
    let mut list = Vec::new();
    for i in 0..files.length() {
        if let Some(f) = files.get(i) {
            list.push(f);
        }
    }
    // Pictures still being read count too, so quick batches can't pass the limit.
    let looks_like_picture = |tag: &str| {
        let name = tag.rsplit_once('#').map(|(n, _)| n).unwrap_or(tag).to_ascii_lowercase();
        [".jpg", ".jpeg", ".png", ".webp", ".gif", ".heic", ".heif", ".bmp"].iter().any(|e| name.ends_with(e))
    };
    let pictures = c.attachments.with_untracked(|a| {
        a.iter()
            .filter(|x| match x {
                Attachment::Picture(..) => true,
                Attachment::Reading(tag) => looks_like_picture(tag),
                _ => false,
            })
            .count()
    });
    let mut room = 6usize.saturating_sub(pictures);
    for f in list {
        let name = f.name();
        let is_picture = f.type_().starts_with("image/") && !f.type_().contains("svg");
        // Sound, video and PDF go to Gemini as they are (big ones through its Files API).
        let mime = f.type_();
        let lower = name.to_ascii_lowercase();
        let media_mime = if mime.starts_with("audio/") || mime.starts_with("video/") || mime == "application/pdf" {
            Some(mime.clone())
        } else {
            [(".mp3", "audio/mpeg"), (".m4a", "audio/mp4"), (".wav", "audio/wav"), (".ogg", "audio/ogg"), (".opus", "audio/ogg"),
             (".flac", "audio/flac"), (".aac", "audio/aac"), (".mp4", "video/mp4"), (".mov", "video/quicktime"), (".webm", "video/webm"),
             (".mkv", "video/x-matroska"), (".3gp", "video/3gpp"), (".pdf", "application/pdf")]
                .iter()
                .find(|(e, _)| lower.ends_with(e))
                .map(|(_, m)| m.to_string())
        };
        let gemini = c.gemini_provider();
        if let Some(mm) = media_mime.clone() {
            let pdf = mm == "application/pdf";
            match gemini.clone() {
                None if !pdf => {
                    c.notify(format!("{name}: sound and video files work with Gemini models. Pick a Gemini model first."));
                    continue;
                }
                None => {} // a PDF for another AI: its text is read below
                Some(provider) => {
                    if f.size() > MAX_GEMINI_FILE {
                        c.notify(format!("{name} is too big (Gemini takes files up to 2 GB)."));
                        continue;
                    }
                    send_to_gemini(c, f.clone(), name.clone(), mm, provider);
                    // A PDF's text too, for other AIs (Gemini reads the PDF itself).
                    if pdf && f.size() <= 40.0 * 1024.0 * 1024.0 {
                        let (f, name) = (f.clone(), name.clone());
                        spawn_local(async move {
                            if let Ok(b) = bytes_of(&f).await {
                                let b64 = base64::engine::general_purpose::STANDARD.encode(b);
                                if let Ok(mut t) = bridge::extract(&name, &b64).await {
                                    t.native = true;
                                    c.attachments.update(|a| a.push(Attachment::File(t)));
                                }
                            }
                        });
                    }
                    continue;
                }
            }
        }
        if f.size() > 40.0 * 1024.0 * 1024.0 {
            c.notify(format!("{name} is too big (over 40 MB)."));
            continue;
        }
        if is_picture {
            if room == 0 {
                c.notify("Up to 6 pictures per message.");
                continue;
            }
            room -= 1;
        }
        let tag = format!("{name}#{}", js_sys::Math::random());
        c.attachments.update(|a| a.push(Attachment::Reading(tag.clone())));
        spawn_local(async move {
            let result: Result<Attachment, String> = if is_picture {
                picture(&f).await.map(|(n, img)| Attachment::Picture(n, img))
            } else {
                match bytes_of(&f).await {
                    Ok(b) => {
                        let b64 = base64::engine::general_purpose::STANDARD.encode(b);
                        bridge::extract(&name, &b64).await.map(Attachment::File)
                    }
                    Err(e) => Err(e),
                }
            };
            c.attachments.update(|a| {
                if let Some(i) = a.iter().position(|x| matches!(x, Attachment::Reading(t) if *t == tag)) {
                    match result {
                        Ok(att) => a[i] = att,
                        Err(e) => {
                            a.remove(i);
                            c.notify(e);
                        }
                    }
                }
            });
        });
    }
}
