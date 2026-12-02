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
