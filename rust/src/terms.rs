//! Allcords terms of use: shown once, before anything else, the first time the app
//! starts (and again whenever `VERSION` changes). This page is the only place that
//! credits the projects the extension engine comes from.

use std::{cell::Cell, path::Path, rc::Rc, time::{Duration, Instant}};

use anyhow::{Context, Result};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    platform::{run_return::EventLoopExtRunReturn, windows::IconExtWindows},
    window::{Icon, Theme, WindowBuilder},
};
use wry::{WebContext, WebViewBuilder};

/// Raise this when the text changes: everyone is asked to accept again.
pub const VERSION: &str = "1";
const FILE: &str = "terms-accepted.txt";
const PAGE: &str = include_str!("terms.html");
const LOGO: &[u8] = include_bytes!("../../tools/allcords-logo-64.png");

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Answer {
    Pending,
    Accepted,
    Declined,
}

pub fn accepted(directory: &Path) -> bool {
    std::fs::read_to_string(directory.join(FILE))
        .map(|text| text.lines().next().map(str::trim) == Some(VERSION))
        .unwrap_or(false)
}

fn page() -> String {
    PAGE.replace("{{VERSION}}", VERSION).replace(
        "{{LOGO}}",
        &format!("data:image/png;base64,{}", crate::background::base64(LOGO)),
    )
}

/// Returns true once the terms are accepted (now or before); false if the user
/// declined or closed the window, in which case Allcords must not start.
pub fn ensure<T: 'static>(event_loop: &mut EventLoop<T>, directory: &Path) -> Result<bool> {
    if accepted(directory) {
        return Ok(true);
    }
    std::fs::create_dir_all(directory)?;
    let window = WindowBuilder::new()
        .with_title("Allcords — Conditions d’utilisation")
        .with_window_icon(Icon::from_resource(1, None).ok())
        .with_theme(Some(Theme::Dark))
        .with_inner_size(LogicalSize::new(640.0, 720.0))
        .with_min_inner_size(LogicalSize::new(480.0, 480.0))
        .with_visible(false)
        .build(event_loop)?;
    crate::dark_title_bar(&window);

    let answer = Rc::new(Cell::new(Answer::Pending));
    let reply = answer.clone();
    // Its own small data folder, apart from the accounts' WebView2 folder.
    let mut context = WebContext::new(Some(directory.join("terms-view")));
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_html(page())
        .with_devtools(false)
        .with_background_color((16, 16, 16, 255))
        .with_ipc_handler(move |request| match request.body().as_str() {
            "accept" => reply.set(Answer::Accepted),
            "decline" => reply.set(Answer::Declined),
            _ => {}
        })
        .build(&window)
        .context("Impossible d’afficher les conditions d’utilisation.")?;
    window.set_visible(true);

    event_loop.run_return(|event, _, control_flow| {
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event {
            answer.set(Answer::Declined);
        }
        *control_flow = if answer.get() == Answer::Pending {
            ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(100))
        } else {
            ControlFlow::Exit
        };
    });
    drop(view);
    drop(window);

    if answer.get() != Answer::Accepted {
        return Ok(false);
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|t| t.as_secs())
        .unwrap_or_default();
    std::fs::write(directory.join(FILE), format!("{VERSION}\naccepted {stamp}\n"))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credits_only_here_and_page_is_complete() {
        let page = page();
        for name in ["Nightcord", "Equicord", "Vencord", "GPL v3.0", "Discord Inc."] {
            assert!(page.contains(name), "{name}");
        }
        assert!(!page.contains("{{"));
        assert!(page.contains("window.ipc.postMessage(\"accept\")"));
    }

    #[test]
    fn acceptance_is_tied_to_the_version() {
        let dir = std::env::temp_dir().join(format!("allcords-terms-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!accepted(&dir));
        std::fs::write(dir.join(FILE), "0\n").unwrap();
        assert!(!accepted(&dir));
        std::fs::write(dir.join(FILE), format!("{VERSION}\naccepted 1\n")).unwrap();
        assert!(accepted(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
