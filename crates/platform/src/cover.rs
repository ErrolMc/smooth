//! A live picture of a window that lies right behind it, for the moment in which Windows shows it on neither of two virtual
//! desktops. Without that, whatever is below flashes up.
use crate::util::hwnd;
use crate::wins;
use windows::core::w;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// It is there until this is dropped. Nobody answers for its window in the meantime, so that must not be long.
pub struct Cover {
    window: HWND,
    picture: isize,
}
impl Cover {
    pub fn behind(window: isize) -> Option<Cover> {
        let (l, t, r, b) = wins::place(window)?;
        unsafe {
            // A window like this belongs to no desktop, so it is on all of them.
            let style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP;
            let h = CreateWindowExW(style, w!("Static"), None, WS_POPUP | WS_DISABLED, l, t, r - l, b - t, None, None, None, None).ok()?;
            let mut c = Cover { window: h, picture: 0 };
            c.picture = DwmRegisterThumbnail(h, hwnd(window)).ok()?;
            let z = DwmQueryThumbnailSourceSize(c.picture).ok()?;
            // One of another size would be seen as a jump.
            if (z.cx - (r - l)).abs() > 1 || (z.cy - (b - t)).abs() > 1 {
                return None;
            }
            let whole = RECT { left: 0, top: 0, right: z.cx, bottom: z.cy };
            let p = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY, rcDestination: whole, opacity: 255, fVisible: true.into(), ..Default::default() };
            DwmUpdateThumbnailProperties(c.picture, &p).ok()?;
            SetWindowPos(h, Some(hwnd(window)), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW).ok()?;
            drawn();
            Some(c)
        }
    }
}
impl Drop for Cover {
    fn drop(&mut self) {
        // The window itself has to be on the screen again first.
        drawn();
        unsafe {
            if self.picture != 0 {
                let _ = DwmUnregisterThumbnail(self.picture);
            }
            let _ = DestroyWindow(self.window);
        }
    }
}
/// Until what is asked for now can be seen.
fn drawn() {
    for _ in 0..2 {
        let _ = unsafe { DwmFlush() };
    }
}
