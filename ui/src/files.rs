//! Attachments: pictures are made smaller on the device; documents are read by
//! the Rust side of the app (PDF, Word, text, code).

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
    Ok((file.name(), Image { mime: "image/jpeg".into(), data }))
}

async fn bytes_of(file: &web_sys::File) -> Result<Vec<u8>, String> {
    let buf = JsFuture::from(file.array_buffer()).await.map_err(|_| "The file couldn't be read.")?;
    Ok(js_sys::Uint8Array::new(&buf).to_vec())
}

/// Adds the chosen files to the message being written.
pub fn add(c: Ctx, files: web_sys::FileList) {
    let mut list = Vec::new();
    for i in 0..files.length() {
        if let Some(f) = files.get(i) {
            list.push(f);
        }
    }
    let pictures = c.attachments.with_untracked(|a| a.iter().filter(|x| matches!(x, Attachment::Picture(..))).count());
    let mut room = 6usize.saturating_sub(pictures);
    for f in list {
        let name = f.name();
        if f.size() > 40.0 * 1024.0 * 1024.0 {
            c.notify(format!("{name} is too big (over 40 MB)."));
            continue;
        }
        let is_picture = f.type_().starts_with("image/") && !f.type_().contains("svg");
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
