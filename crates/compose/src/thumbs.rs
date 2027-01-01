//! Live pictures of other windows, drawn by the window manager on top of everything else in ours.
use smooth_motion::{Animated, Spring};
use smooth_shapes::{rect, Rect};
use std::ffi::c_void;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::LibraryLoader::*;

type Shared = unsafe extern "system" fn(HWND, HWND, u32, *const DWM_THUMBNAIL_PROPERTIES, *mut c_void, *mut *mut c_void, *mut isize) -> HRESULT;

/// Not in the documentation, but what the system's own window switcher is made of. Without it
/// the pictures still work, only their corners are square.
fn shared() -> Option<Shared> {
    unsafe {
        let f = GetProcAddress(GetModuleHandleW(w!("dwmapi.dll")).ok()?, PCSTR(147 as _))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, Shared>(f))
    }
}

struct Tree {
    dev: IDCompositionDesktopDevice,
    host: IDCompositionVisual2,
    _target: IDCompositionTarget,
}

impl Tree {
    fn new(win: HWND) -> Option<Tree> {
        unsafe {
            (|| -> Result<Tree> {
                let dev: IDCompositionDesktopDevice = DCompositionCreateDevice2(None)?;
                let _target = dev.CreateTargetForHwnd(win, true)?;
                let host = dev.CreateVisual()?;
                _target.SetRoot(&host)?;
                Ok(Tree { dev, host, _target })
            })()
            .ok()
        }
    }
    fn valid(&self) -> bool {
        unsafe {
            match self.dev.cast::<IDCompositionDevice>() {
                Ok(d) => d.CheckDeviceState().is_ok_and(|ok| ok.as_bool()),
                Err(_) => true,
            }
        }
    }
}

/// A picture that is wanted: of which window, and where, in pixels of ours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    pub source: isize,
    pub at: Rect,
    pub radius: f32,
    /// Where the window itself is, if its picture is to come from there.
    pub from: Option<Rect>,
    /// The size of the window as it stands, where that is known. To ask for it takes several frames.
    pub size: Option<(i32, i32)>,
}
impl Shot {
    pub fn new(source: isize, at: Rect, radius: f32) -> Shot {
        Shot { source, at, radius, from: None, size: None }
    }
}

pub struct Thumbs {
    win: HWND,
    tree: Option<Tree>,
    shown: Vec<Pic>,
    /// The last list applied on the current tree, including windows DWM refused to register.
    wanted: Vec<Shot>,
    /// Those that hang on the pointer, and their windows: no list moves them.
    carried: Vec<(isize, isize)>,
    /// Pictures that are off, to be let go of once that is committed: each may wait for a frame.
    gone: Vec<isize>,
}

struct Pic {
    source: isize,
    /// The place it was given, and the part of it that it fills.
    at: Rect,
    fills: Rect,
    id: isize,
    /// What told its size. It stays as long as the picture: to let go of it right away takes a frame.
    asked: Option<isize>,
    /// Only with rounded corners.
    page: Option<IDCompositionVisual2>,
    /// Its upper left corner, and how large it is, on their way.
    way: [Animated; 2],
    grown: [Animated; 2],
    from: Option<Rect>,
}

/// How long a picture takes to come out of nothing, or to go.
const FADE: Duration = Duration::from_millis(130);
/// Our glass sets out this much later than these pictures when both are told at the same moment. So the pictures wait, or a
/// window would run ahead of its name.
const WAIT: Duration = Duration::from_millis(24);

#[derive(Debug, PartialEq)]
enum Recovery {
    /// Committed cleanly, or nothing needed DirectComposition.
    Done,
    /// Device failed on first try: drop it, build a fresh one, and try rounded thumbnails again.
    Rebuild,
    /// Still failing after a rebuild: drop it and fall back to plain DWM thumbnails.
    Plain,
}

fn after_commit(ok: bool, rebuilt: bool) -> Recovery {
    if ok {
        Recovery::Done
    } else if !rebuilt {
        Recovery::Rebuild
    } else {
        Recovery::Plain
    }
}

fn settled(tree_valid: bool, wanted: &[Shot], list: &[Shot]) -> bool {
    tree_valid && wanted == list
}

impl Thumbs {
    pub fn new(win: isize) -> Thumbs {
        Thumbs { win: HWND(win as _), tree: None, shown: vec![], wanted: vec![], carried: vec![], gone: vec![] }
    }
    /// Whether the composition device, if created, is still valid.
    pub fn healthy(&self) -> bool {
        self.tree.as_ref().is_none_or(Tree::valid)
    }
    fn tree(&mut self) -> Option<&Tree> {
        if !self.healthy() {
            self.tree = None;
        }
        if self.tree.is_none() {
            self.tree = Tree::new(self.win);
        }
        self.tree.as_ref()
    }
    /// Whether this exact list has already been applied on a healthy device.
    pub fn shows(&self, list: &[Shot]) -> bool {
        settled(self.healthy(), &self.wanted, list)
    }
    /// Drop the composition device so the next preview builds a fresh one after a display or DWM reset.
    pub fn recover(&mut self) {
        self.clear();
        self.tree = None;
    }
    /// Show exactly these windows at these places. Each is fitted inside its place. With a spring they travel there, and new
    /// ones come out of their windows. The compositor does all of that by itself.
    pub fn show(&mut self, list: &[Shot], on: Option<Spring>) {
        if !self.healthy() {
            self.recover();
        }
        if self.wanted == list {
            return;
        }
        self.apply(list, on, true);
        let mut rebuilt = false;
        loop {
            let ok = self.tree.as_ref().is_none_or(|t| unsafe { t.dev.Commit() }.is_ok());
            match after_commit(ok, rebuilt) {
                Recovery::Done => break,
                Recovery::Rebuild => {
                    rebuilt = true;
                    self.recover();
                    self.apply(list, None, true);
                }
                Recovery::Plain => {
                    self.recover();
                    self.apply(list, None, false);
                    break;
                }
            }
        }
        self.let_go();
        self.wanted.clear();
        self.wanted.extend_from_slice(list);
    }
    fn let_go(&mut self) {
        for id in self.gone.drain(..) {
            let _ = unsafe { DwmUnregisterThumbnail(id) };
        }
    }
    fn apply(&mut self, list: &[Shot], on: Option<Spring>, rounded: bool) {
        let mut old = std::mem::take(&mut self.shown);
        let now = Instant::now();
        // Only what is there from the start comes out of its window.
        let opens = old.is_empty();
        for shot in list {
            // Starting over makes it blink, so one that has only moved is moved. Rounding to whole
            // pixels may have changed its size by one.
            let same = |p: &Pic| p.source == shot.source && (p.at.w - shot.at.w).abs() < 1.5 && (p.at.h - shot.at.h).abs() < 1.5;
            let pic = match old.iter().position(same) {
                Some(i) => {
                    let mut p = old.remove(i);
                    p.from = shot.from;
                    if self.carried.iter().any(|c| c.0 == p.id) {
                        p.seat(shot.at);
                        self.shown.push(p);
                        continue;
                    }
                    Some(p.moved(shot.at, self.tree.as_ref(), on, now))
                }
                None => self.add(shot, rounded).map(|p| p.entered(self.tree.as_ref(), on, now, opens)),
            };
            self.shown.extend(pic);
        }
        for p in old {
            self.drop_pic(p);
        }
    }
    /// Put the picture of each of these windows that has its place at `near` somewhere else, in any size, above all others. Nothing
    /// is drawn for that, so they can follow the pointer.
    pub fn carry(&mut self, all: &[(isize, Rect, Rect)]) {
        let near = |p: &Pic, r: &Rect| (p.at.x - r.x).abs() < 1.5 && (p.at.y - r.y).abs() < 1.5;
        for (source, at, to) in all {
            let held = self.carried.iter().find(|c| c.1 == *source).map(|c| c.0);
            let Some(p) = self.shown.iter_mut().find(|p| held.map_or_else(|| p.source == *source && near(p, at), |id| p.id == id)) else { continue };
            match &self.tree {
                Some(t) if p.page.is_some() => {
                    if let Some(v) = p.page.as_ref().filter(|_| held.is_none()) {
                        let _ = unsafe { t.host.RemoveVisual(v).and_then(|_| t.host.AddVisual(v, false, None)) };
                    }
                    p.fly(t, *to, None, Instant::now());
                }
                _ => p.fit(*to),
            }
            if held.is_none() {
                self.carried.push((p.id, *source));
            }
        }
        self.commit();
    }
    /// Back to their places with those that were carried.
    pub fn put_back(&mut self, on: Option<Spring>) {
        for (id, _) in std::mem::take(&mut self.carried) {
            let Some(p) = self.shown.iter_mut().find(|p| p.id == id) else { continue };
            match &self.tree {
                Some(t) if p.page.is_some() => p.fly(t, p.fills, on, Instant::now()),
                _ => p.put(),
            }
        }
        self.commit();
    }
    /// They are gone with the next list, wherever they are now, and come anew where that one wants them.
    pub fn let_fall(&mut self) {
        for (id, _) in std::mem::take(&mut self.carried) {
            let Some(i) = self.shown.iter().position(|p| p.id == id) else { continue };
            let p = self.shown.remove(i);
            self.drop_pic(p);
            self.wanted.clear();
        }
    }
    fn commit(&self) {
        if let Some(t) = &self.tree {
            let _ = unsafe { t.dev.Commit() };
        }
    }
    /// Let them go back to where they came from, and those that came from nowhere fade. Whoever asks for that clears them
    /// afterwards.
    pub fn send_back(&mut self, on: Option<Spring>) {
        self.wanted.clear();
        let Some(t) = self.tree.as_ref().filter(|_| on.is_some()) else { return self.clear() };
        let now = Instant::now();
        for p in &mut self.shown {
            match p.from {
                Some(to) => p.fly(t, to, on, now),
                None => p.fade(t, 1.0, 0.0),
            }
        }
        if unsafe { t.dev.Commit() }.is_err() {
            self.recover();
        }
    }
    /// Whether any of these windows is on show.
    pub fn any(&self, list: &[Shot]) -> bool {
        self.shown.iter().any(|p| list.iter().any(|l| l.source == p.source))
    }
    pub fn clear(&mut self) {
        self.wanted.clear();
        if self.shown.is_empty() {
            if !self.healthy() {
                self.tree = None;
            }
            return;
        }
        for p in std::mem::take(&mut self.shown) {
            self.drop_pic(p);
        }
        if let Some(t) = &self.tree {
            if !t.valid() || unsafe { t.dev.Commit() }.is_err() {
                self.tree = None;
            }
        }
        self.let_go();
    }
    fn drop_pic(&mut self, p: Pic) {
        self.carried.retain(|c| c.0 != p.id);
        self.gone.extend([Some(p.id), p.asked].into_iter().flatten());
        if let (Some(v), Some(t)) = (p.page, &self.tree) {
            let _ = unsafe { t.host.RemoveVisual(&v) };
        }
    }
    fn add(&mut self, shot: &Shot, rounded: bool) -> Option<Pic> {
        let (win, src, at) = (self.win, shot.source, shot.at);
        let source = HWND(src as _);
        unsafe {
            let mut plain = None;
            let (cx, cy) = match shot.size {
                Some(z) => z,
                None => {
                    let id = *plain.insert(DwmRegisterThumbnail(win, source).ok()?);
                    DwmQueryThumbnailSourceSize(id).map_or((0, 0), |z| (z.cx, z.cy))
                }
            };
            if cx <= 0 || cy <= 0 {
                self.gone.extend(plain);
                return None;
            }
            let (w, h) = (cx as f32, cy as f32);
            let k = (at.w / w).min(at.h / h).min(1.0);
            let q = at.center((w * k).round().max(1.0), (h * k).round().max(1.0));
            let q = rect(q.x.round(), q.y.round(), q.w, q.h);
            let new = |id, asked, page| Pic { source: src, at, fills: q, id, asked, page, way: [q.x, q.y].map(Animated::new), grown: [1.0; 2].map(Animated::new), from: shot.from };
            let whole = RECT { left: 0, top: 0, right: cx, bottom: cy };
            // One that was not asked for its size shows whatever it has.
            let part = if shot.size.is_none() { DWM_TNP_RECTSOURCE } else { 0 };
            if rounded {
                if let (Some(f), Some(t)) = (shared(), self.tree()) {
                    const ENABLE_3D: u32 = 0x400_0000;
                    // Windows makes it small. Shrunk by the compositor, text loses whole rows of pixels.
                    let p = DWM_THUMBNAIL_PROPERTIES {
                        dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION | part | DWM_TNP_OPACITY | ENABLE_3D,
                        rcDestination: RECT { left: 0, top: 0, right: q.w as i32, bottom: q.h as i32 },
                        rcSource: whole,
                        opacity: 255,
                        fVisible: true.into(),
                        ..Default::default()
                    };
                    let (mut v, mut id) = (std::ptr::null_mut(), 0isize);
                    if f(win, source, 2, &p, t.dev.as_raw(), &mut v, &mut id).is_ok() && !v.is_null() {
                        let v = IUnknown::from_raw(v);
                        if let Ok(page) = place(t, &v, q, shot.radius) {
                            return Some(new(id, plain, Some(page)));
                        }
                        self.gone.push(id);
                    }
                }
            }
            let id = match plain {
                Some(id) => id,
                None => DwmRegisterThumbnail(win, source).ok()?,
            };
            let p = new(id, None, None);
            p.put();
            Some(p)
        }
    }
}

impl Pic {
    /// Give it another place, without bringing it there.
    fn seat(&mut self, at: Rect) {
        let q = at.center(self.fills.w, self.fills.h);
        // Between two pixels it would be blurred.
        self.fills = rect(q.x.round(), q.y.round(), q.w, q.h);
        self.at = at;
    }
    fn moved(mut self, at: Rect, tree: Option<&Tree>, on: Option<Spring>, now: Instant) -> Pic {
        self.seat(at);
        let to = [self.fills.x, self.fills.y];
        if on.is_some() && [0, 1].iter().all(|i| self.way[*i].target() == to[*i]) {
            return self;
        }
        let ways = [0, 1].map(|i| self.way[i].go_after(now, WAIT, to[i], on));
        match tree {
            Some(t) => self.travel(t, &ways),
            None => self.put(),
        }
        self
    }
    /// It is new: out of its window, or out of nothing.
    fn entered(mut self, tree: Option<&Tree>, on: Option<Spring>, now: Instant, opens: bool) -> Pic {
        let Some(t) = tree.filter(|_| on.is_some() && self.page.is_some()) else { return self };
        match self.from.filter(|_| opens) {
            Some(r) => {
                let to = self.fills;
                self.way = [r.x, r.y].map(Animated::new);
                self.grown = [r.w / to.w.max(1.0), r.h / to.h.max(1.0)].map(Animated::new);
                self.fly(t, to, on, now);
            }
            None => self.fade(t, 0.0, 1.0),
        }
        self
    }
    fn fly(&mut self, t: &Tree, to: Rect, on: Option<Spring>, now: Instant) {
        let size = (self.fills.w.max(1.0), self.fills.h.max(1.0));
        let to = ([to.x, to.y], [to.w / size.0, to.h / size.1]);
        let ways = [0, 1].map(|i| self.way[i].go_after(now, WAIT, to.0[i], on));
        let grows = [0, 1].map(|i| self.grown[i].go_after(now, WAIT, to.1[i], on));
        self.travel(t, &ways);
        let Some(page) = &self.page else { return };
        let _ = unsafe {
            (|| -> Result<()> {
                let s = t.dev.CreateScaleTransform()?;
                match (curve(t, &grows[0], to.1[0])?, curve(t, &grows[1], to.1[1])?) {
                    (Some(x), Some(y)) => {
                        s.SetScaleX(&x)?;
                        s.SetScaleY(&y)?;
                    }
                    _ => {
                        s.SetScaleX2(to.1[0])?;
                        s.SetScaleY2(to.1[1])?;
                    }
                }
                page.SetTransform(&s)
            })()
        };
    }
    /// On to where it is heading.
    fn travel(&self, t: &Tree, ways: &[Way; 2]) {
        let Some(page) = &self.page else { return self.put() };
        let _ = unsafe {
            (|| -> Result<()> {
                match curve(t, &ways[0], self.way[0].target())? {
                    Some(x) => page.SetOffsetX(&x)?,
                    None => page.SetOffsetX2(self.way[0].target())?,
                }
                match curve(t, &ways[1], self.way[1].target())? {
                    Some(y) => page.SetOffsetY(&y),
                    None => page.SetOffsetY2(self.way[1].target()),
                }
            })()
        };
    }
    fn fade(&self, t: &Tree, from: f32, to: f32) {
        let Some(page) = &self.page else { return };
        let _ = unsafe {
            (|| -> Result<()> {
                let a = t.dev.CreateAnimation()?;
                let time = FADE.as_secs_f32();
                a.AddCubic(0.0, from, (to - from) / time, 0.0, 0.0)?;
                a.End(time as f64, to)?;
                let e = t.dev.CreateEffectGroup()?;
                e.SetOpacity(&a)?;
                page.SetEffect(&e)
            })()
        };
    }
    fn put(&self) {
        let q = self.fills;
        unsafe {
            let _ = match &self.page {
                Some(v) => v.SetOffsetX2(q.x).and_then(|_| v.SetOffsetY2(q.y)),
                None => return self.fit(q),
            };
        }
    }
    /// The same without the compositor, in any size.
    fn fit(&self, q: Rect) {
        let to = RECT { left: q.x as i32, top: q.y as i32, right: q.right() as i32, bottom: q.bottom() as i32 };
        let p = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION, rcDestination: to, fVisible: true.into(), ..Default::default() };
        let _ = unsafe { DwmUpdateThumbnailProperties(self.id, &p) };
    }
}

/// A way in pieces, as [`Animated::pieces`] has it.
type Way = (Vec<(f32, [f32; 4])>, f32);

/// What the compositor needs to move something by itself; nothing if it is there already.
fn curve(t: &Tree, (pieces, end): &Way, to: f32) -> Result<Option<IDCompositionAnimation>> {
    if pieces.is_empty() {
        return Ok(None);
    }
    unsafe {
        let x = t.dev.CreateAnimation()?;
        for (at, k) in pieces {
            x.AddCubic(*at as f64, k[0], k[1], k[2], k[3])?;
        }
        x.End(*end as f64, to)?;
        Ok(Some(x))
    }
}

fn place(t: &Tree, v: &IUnknown, at: Rect, radius: f32) -> Result<IDCompositionVisual2> {
    unsafe {
        let v: IDCompositionVisual2 = v.cast()?;
        let clip = t.dev.CreateRectangleClip()?;
        clip.SetLeft2(0.0)?;
        clip.SetTop2(0.0)?;
        clip.SetRight2(at.w)?;
        clip.SetBottom2(at.h)?;
        clip.SetTopLeftRadiusX2(radius)?;
        clip.SetTopLeftRadiusY2(radius)?;
        clip.SetTopRightRadiusX2(radius)?;
        clip.SetTopRightRadiusY2(radius)?;
        clip.SetBottomLeftRadiusX2(radius)?;
        clip.SetBottomLeftRadiusY2(radius)?;
        clip.SetBottomRightRadiusX2(radius)?;
        clip.SetBottomRightRadiusY2(radius)?;
        let page = t.dev.CreateVisual()?;
        page.SetOffsetX2(at.x)?;
        page.SetOffsetY2(at.y)?;
        page.SetClip(&clip)?;
        page.AddVisual(&v, false, None)?;
        t.host.AddVisual(&page, false, None)?;
        Ok(page)
    }
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_failure_rebuilds_once_then_falls_back_to_plain() {
        assert_eq!(after_commit(true, false), Recovery::Done);
        assert_eq!(after_commit(true, true), Recovery::Done);
        assert_eq!(after_commit(false, false), Recovery::Rebuild);
        assert_eq!(after_commit(false, true), Recovery::Plain);
    }

    #[test]
    fn settled_list_requires_a_healthy_device_and_matching_targets() {
        let a = [Shot::new(1, rect(0.0, 0.0, 100.0, 60.0), 9.0)];
        let b = [Shot::new(2, rect(0.0, 0.0, 100.0, 60.0), 9.0)];
        assert!(settled(true, &a, &a));
        assert!(!settled(false, &a, &a), "a lost device must rebuild even for the same list");
        assert!(!settled(true, &a, &b));
        assert!(!settled(true, &[], &a));
    }
}
