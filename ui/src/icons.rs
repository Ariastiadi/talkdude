//! Small line icons (inline SVG, no icon font needed).

use leptos::prelude::*;

fn icon(path: &'static str) -> impl IntoView {
    view! {
        <svg class="ic" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor"
            stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
            <path d=path />
        </svg>
    }
}

pub fn menu() -> impl IntoView { icon("M4 6h16M4 12h16M4 18h16") }
pub fn plus() -> impl IntoView { icon("M12 5v14M5 12h14") }
pub fn send() -> impl IntoView { icon("M12 19V5M5 12l7-7 7 7") }
pub fn stop() -> impl IntoView { icon("M7 7h10v10H7z") }
pub fn gear() -> impl IntoView {
    icon("M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z")
}
pub fn trash() -> impl IntoView { icon("M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3") }
pub fn copy() -> impl IntoView { icon("M9 9h11v11H9zM5 15H4V4h11v1") }
pub fn redo() -> impl IntoView { icon("M20 12a8 8 0 1 1-2.3-5.7M20 4v5h-5") }
pub fn close() -> impl IntoView { icon("M6 6l12 12M18 6L6 18") }
pub fn key() -> impl IntoView { icon("M15 7a4 4 0 1 1-3.9 5H3v3h3v3h3v-3h2.1A4 4 0 0 1 15 7z") }
pub fn people() -> impl IntoView { icon("M9 11a4 4 0 1 0 0-8 4 4 0 0 0 0 8zM2 21v-1a6 6 0 0 1 6-6h2a6 6 0 0 1 6 6v1M16 3.5a4 4 0 0 1 0 7.5M22 21v-1a6 6 0 0 0-4-5.6") }
pub fn pin() -> impl IntoView { icon("M9 4h6l-1 6 4 4H6l4-4zM12 14v7") }
pub fn pencil() -> impl IntoView { icon("M4 20h4L19 9l-4-4L4 16zM14 6l4 4") }
pub fn doc() -> impl IntoView { icon("M6 3h8l4 4v14H6zM14 3v4h4M9 13h6M9 17h6") }
pub fn speaker() -> impl IntoView { icon("M4 9h4l5-4v14l-5-4H4zM16 9a4 4 0 0 1 0 6M18.5 6.5a8 8 0 0 1 0 11") }
pub fn clip() -> impl IntoView { icon("M21 11l-8.5 8.5a5 5 0 0 1-7-7L14 4a3.5 3.5 0 0 1 5 5l-8.5 8.5a2 2 0 0 1-3-3L15 7") }
pub fn globe() -> impl IntoView { icon("M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM3 12h18M12 3a14 14 0 0 1 0 18M12 3a14 14 0 0 0 0 18") }
pub fn bulb() -> impl IntoView { icon("M9 18h6M10 21h4M12 3a6 6 0 0 0-4 10.5c.8.7 1 1.5 1 2.5h6c0-1 .2-1.8 1-2.5A6 6 0 0 0 12 3z") }
pub fn chip() -> impl IntoView { icon("M7 7h10v10H7zM10 3v4M14 3v4M10 17v4M14 17v4M3 10h4M3 14h4M17 10h4M17 14h4") }
pub fn download() -> impl IntoView { icon("M12 4v11M7 10l5 5 5-5M5 20h14") }
pub fn mic() -> impl IntoView { icon("M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 0 14 0M12 18v3") }
pub fn wave() -> impl IntoView { icon("M3 12h2M7 8v8M11 5v14M15 8v8M19 10v4M21 12h0") }
pub fn export() -> impl IntoView { icon("M12 3v12M7 8l5-5 5 5M5 14v6h14v-6") }
pub fn upload() -> impl IntoView { icon("M12 21V9M7 14l5-5 5 5M5 4h14") }
pub fn check() -> impl IntoView { icon("M4 4h16v16H4zM8 12l3 3 5-6") }
pub fn tools() -> impl IntoView { icon("M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12M20 18h0M16 4v4M10 10v4M16 16v4") }
pub fn code() -> impl IntoView { icon("M8 8l-4 4 4 4M16 8l4 4-4 4M14 5l-4 14") }
pub fn camera() -> impl IntoView { icon("M4 8h3l2-3h6l2 3h3v11H4zM12 17a4 4 0 1 0 0-8 4 4 0 0 0 0 8z") }
pub fn archive() -> impl IntoView { icon("M3 4h18v4H3zM5 8v12h14V8M10 12h4") }
pub fn branch() -> impl IntoView { icon("M6 3v12M18 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM18 9a9 9 0 0 1-9 9") }
pub fn notebook() -> impl IntoView { icon("M7 3h12v18H7zM4 7h3M4 12h3M4 17h3M11 8h4M11 12h4") }
