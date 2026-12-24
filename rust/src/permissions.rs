//! Explicit, profile-scoped microphone and camera permission decisions.
use crate::{Event, browser};
use anyhow::Result;
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use tao::event_loop::EventLoopProxy;
use webview2_com::{
    Microsoft::Web::WebView2::Win32::*, PermissionRequestedEventHandler, take_pwstr,
};
use windows::core::{Interface, PWSTR};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Microphone,
    Camera,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub profile: String,
    pub generation: u64,
    pub request: String,
    pub kind: Kind,
}

struct Pending {
    args: ICoreWebView2PermissionRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
    finished: bool,
}
impl Pending {
    fn finish(&mut self, allow: bool, remember: bool) {
        if self.finished {
            return;
        }
        self.finished = true;
        unsafe {
            if let Ok(args) = self
                .args
                .cast::<ICoreWebView2PermissionRequestedEventArgs3>()
            {
                let _ = args.SetSavesInProfile(remember);
            }
            let _ = self.args.SetState(if allow {
                COREWEBVIEW2_PERMISSION_STATE_ALLOW
            } else {
                COREWEBVIEW2_PERMISSION_STATE_DENY
            });
            let _ = self.deferral.Complete();
        }
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.finish(false, false);
    }
}

#[derive(Clone, Default)]
pub struct Store(Rc<RefCell<HashMap<String, Pending>>>);
impl Store {
    pub fn resolve(&self, key: &Key, allow: bool, remember: bool) {
        let pending = self.0.borrow_mut().remove(&key.request);
        if let Some(mut pending) = pending {
            pending.finish(allow, remember);
        }
    }
    pub fn clear(&self) {
        let pending: Vec<_> = self
            .0
            .borrow_mut()
            .drain()
            .map(|(_, pending)| pending)
            .collect();
        drop(pending);
    }
    pub fn register(
        &self,
        core: &ICoreWebView2,
        profile: String,
        generation: u64,
        proxy: EventLoopProxy<Event>,
    ) -> Result<()> {
        let store = self.clone();
        let mut token = 0;
        unsafe {
            core.add_PermissionRequested(
                &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else {
                        return Ok(());
                    };
                    let mut uri = PWSTR::null();
                    args.Uri(&mut uri)?;
                    let uri = take_pwstr(uri);
                    let mut raw = COREWEBVIEW2_PERMISSION_KIND::default();
                    args.PermissionKind(&mut raw)?;
                    let kind = match raw {
                        COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => Kind::Microphone,
                        COREWEBVIEW2_PERMISSION_KIND_CAMERA => Kind::Camera,
                        _ => return Ok(()),
                    };
                    if browser::discord_url(&uri).is_none() {
                        args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                        return Ok(());
                    }
                    let deferral = args.GetDeferral()?;
                    if let Ok(args2) = args.cast::<ICoreWebView2PermissionRequestedEventArgs2>() {
                        let _ = args2.SetHandled(true);
                    }
                    let key = Key {
                        profile: profile.clone(),
                        generation,
                        request: uuid::Uuid::new_v4().to_string(),
                        kind,
                    };
                    store.0.borrow_mut().insert(
                        key.request.clone(),
                        Pending {
                            args,
                            deferral,
                            finished: false,
                        },
                    );
                    if proxy
                        .send_event(Event::PermissionRequested(key.clone()))
                        .is_err()
                    {
                        store.resolve(&key, false, false);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(())
    }
}
