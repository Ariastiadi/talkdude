//! The camera in voice chat: the AI also sees what you show it. A still
//! picture is taken each time you finish talking.

use std::cell::RefCell;

use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

use talkdude_core::Image;

thread_local! {
    static STREAM: RefCell<Option<web_sys::MediaStream>> = const { RefCell::new(None) };
}

/// Opens the camera into the video element. `front`: the selfie camera.
pub async fn start(video: &web_sys::HtmlVideoElement, front: bool) -> Result<(), String> {
    stop();
    let md = web_sys::window().ok_or("no window")?.navigator().media_devices().map_err(|_| "No camera here.")?;
    let c = web_sys::MediaStreamConstraints::new();
    let v = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&v, &"facingMode".into(), &(if front { "user" } else { "environment" }).into());
    let _ = js_sys::Reflect::set(&v, &"width".into(), &js_sys::JSON::parse(r#"{"ideal":1280}"#).unwrap_or_default());
    c.set_video(&v);
    let p = md.get_user_media_with_constraints(&c).map_err(|_| "The camera can't be opened.")?;
    let stream: web_sys::MediaStream = JsFuture::from(p)
        .await
        .map_err(|_| "Couldn't open the camera. Allow camera access for talkdude and try again.")?
        .dyn_into()
        .map_err(|_| "camera")?;
    video.set_src_object(Some(&stream));
    let _ = video.play();
    STREAM.with(|s| *s.borrow_mut() = Some(stream));
    Ok(())
}

pub fn stop() {
    STREAM.with(|s| {
        if let Some(st) = s.borrow_mut().take() {
            for t in st.get_tracks().iter() {
                if let Ok(t) = t.dyn_into::<web_sys::MediaStreamTrack>() {
                    t.stop();
                }
            }
        }
    });
}

pub fn on() -> bool {
    STREAM.with(|s| s.borrow().is_some())
}

/// A JPEG of what the camera sees now (at most 1024 px wide).
pub fn snapshot(video: &web_sys::HtmlVideoElement) -> Option<Image> {
    let (w, h) = (video.video_width() as f64, video.video_height() as f64);
    if w < 2.0 || h < 2.0 {
        return None;
    }
    let scale = (1024.0 / w).min(1.0);
    let doc = web_sys::window()?.document()?;
    let canvas: web_sys::HtmlCanvasElement = doc.create_element("canvas").ok()?.dyn_into().ok()?;
    canvas.set_width((w * scale) as u32);
    canvas.set_height((h * scale) as u32);
    let ctx: web_sys::CanvasRenderingContext2d = canvas.get_context("2d").ok()??.dyn_into().ok()?;
    ctx.draw_image_with_html_video_element_and_dw_and_dh(video, 0.0, 0.0, w * scale, h * scale).ok()?;
    let url = canvas.to_data_url_with_type_and_encoder_options("image/jpeg", &wasm_bindgen::JsValue::from_f64(0.8)).ok()?;
    let data = url.split_once(',')?.1.to_string();
    Some(Image { mime: "image/jpeg".into(), data, ..Default::default() })
}
