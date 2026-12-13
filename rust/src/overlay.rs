use anyhow::{Result, ensure};
use serde::Deserialize;
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{
        CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, GDI_REGION_TYPE, HGDIOBJ,
        HRGN, RGN_DIFF, SetWindowRgn,
    },
    UI::WindowsAndMessaging::GetClientRect,
};
use wry::{WebView, WebViewExtWindows};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
pub struct Cutout {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    radius: i32,
}

impl Cutout {
    pub fn from_bounds(left: i32, top: i32, right: i32, bottom: i32, radius: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
            radius,
        }
    }

    pub fn relative_to(self, x: i32, y: i32) -> Self {
        Self {
            left: self.left.saturating_sub(x),
            top: self.top.saturating_sub(y),
            right: self.right.saturating_sub(x),
            bottom: self.bottom.saturating_sub(y),
            radius: self.radius,
        }
    }

    fn clip(self, width: i32, height: i32) -> Result<Option<Region>> {
        if self.left >= width
            || self.right <= 0
            || self.top >= height
            || self.bottom <= 0
            || self.left >= self.right
            || self.top >= self.bottom
        {
            return Ok(None);
        }
        let visible = Region::new(unsafe { CreateRectRgn(0, 0, width, height) })?;
        let corner = self.radius.clamp(1, 100) * 2;
        let hole = Region::new(unsafe {
            CreateRoundRectRgn(self.left, self.top, self.right, self.bottom, corner, corner)
        })?;
        let result =
            unsafe { CombineRgn(Some(visible.0), Some(visible.0), Some(hole.0), RGN_DIFF) };
        ensure!(
            result != GDI_REGION_TYPE(0),
            "Impossible de découper la vue Discord."
        );
        Ok(Some(visible))
    }
}

struct Region(HRGN);

impl Region {
    fn new(handle: HRGN) -> Result<Self> {
        ensure!(
            !handle.is_invalid(),
            "Impossible de créer une zone d’affichage."
        );
        Ok(Self(handle))
    }
}

impl Drop for Region {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(self.0.0));
        }
    }
}

pub fn apply(web: &WebView, cutout: Option<Cutout>) -> Result<()> {
    let mut host = HWND::default();
    unsafe {
        web.controller().ParentWindow(&mut host)?;
    }
    let visible = if let Some(cutout) = cutout {
        let mut size = RECT::default();
        unsafe {
            GetClientRect(host, &mut size)?;
        }
        cutout.clip(size.right, size.bottom)?
    } else {
        None
    };
    let region = visible.as_ref().map(|region| region.0);
    ensure!(
        unsafe { SetWindowRgn(host, region, true) } != 0,
        "Impossible de mettre à jour l’affichage du menu."
    );
    // Windows owns the region after SetWindowRgn succeeds.
    if let Some(visible) = visible {
        std::mem::forget(visible);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Gdi::PtInRegion;

    #[test]
    fn discord_is_visible_around_the_popup_at_its_original_size() -> Result<()> {
        let popup = Cutout {
            left: 464,
            top: 153,
            right: 664,
            bottom: 353,
            radius: 16,
        };
        let region = popup.relative_to(64, 53).clip(1000, 700)?.unwrap();
        unsafe {
            assert!(PtInRegion(region.0, 180, 170).as_bool());
            assert!(PtInRegion(region.0, 640, 170).as_bool());
            assert!(PtInRegion(region.0, 400, 100).as_bool());
            assert!(!PtInRegion(region.0, 450, 160).as_bool());
        }
        assert!(popup.clip(200, 200)?.is_none());
        Ok(())
    }
}
