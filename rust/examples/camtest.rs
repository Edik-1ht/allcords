//! Diagnostic: opens the camera in a WebView2 set up like Allcords' and prints what happens.
//! cargo run --release --example camtest -- <data-dir>
use tao::{
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::WindowBuilder,
};
use webview2_com::{
    Microsoft::Web::WebView2::Win32::{COREWEBVIEW2_PERMISSION_STATE_ALLOW, ICoreWebView2PermissionRequestedEventArgs2},
    PermissionRequestedEventHandler,
};
use windows::core::Interface;
use wry::{WebContext, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

const PAGE: &str = r#"<!doctype html><video id=v autoplay muted playsinline width=320></video><script>
const say = m => window.ipc.postMessage(m);
(async () => {
  try { (await navigator.mediaDevices.getUserMedia({video: true})).getTracks().forEach(t => t.stop()); }
  catch (e) { say('default: ' + e.name + ': ' + e.message); }
  const cams = (await navigator.mediaDevices.enumerateDevices()).filter(d => d.kind === 'videoinput');
  for (const c of cams) {
    try {
      const s = await navigator.mediaDevices.getUserMedia({video: {deviceId: {exact: c.deviceId}}});
      const tr = s.getVideoTracks()[0];
      const v = document.getElementById('v'); v.srcObject = s;
      let frames = 0; const tick = () => { frames++; v.requestVideoFrameCallback(tick); };
      v.requestVideoFrameCallback(tick);
      await new Promise(r => setTimeout(r, 2500));
      say('OK   ' + c.label + ' -> ' + v.videoWidth + 'x' + v.videoHeight + ', ' + frames + ' images en 2,5 s');
      s.getTracks().forEach(t => t.stop());
    } catch (e) { say('FAIL ' + c.label + ' -> ' + e.name + ': ' + e.message); }
  }
  say('DONE');
})();
</script>"#;

fn main() {
    let dir = std::env::args().nth(1).expect("data dir");
    let event_loop = EventLoopBuilder::<()>::with_user_event().build();
    let window = WindowBuilder::new().with_title("camtest").build(&event_loop).unwrap();
    let mut context = WebContext::new(Some(dir.into()));
    let web = WebViewBuilder::new_with_web_context(&mut context)
        .with_additional_browser_args(
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,SpareRendererForSitePerProcess \
             --enable-features=MediaFoundationH264CbpEncoding",
        )
        .with_https_scheme(true)
        .with_custom_protocol("camtest".into(), |_, _| {
            wry::http::Response::builder()
                .header("Content-Type", "text/html")
                .body(PAGE.as_bytes().to_vec().into())
                .unwrap()
        })
        .with_ipc_handler(|msg| {
            let body = msg.body();
            println!("{body}");
            if body == "DONE" {
                std::process::exit(0);
            }
        })
        .with_url("https://camtest.localhost/")
        .build(&window)
        .unwrap();
    unsafe {
        let core = web.controller().CoreWebView2().unwrap();
        let mut token = 0;
        core.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    println!("permission requested -> allow");
                    if let Ok(a2) = args.cast::<ICoreWebView2PermissionRequestedEventArgs2>() {
                        let _ = a2.SetHandled(true);
                    }
                    args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW)?;
                }
                Ok(())
            })),
            &mut token,
        )
        .unwrap();
    }
    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        let _ = &web;
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event {
            *flow = ControlFlow::Exit;
        }
    });
}
