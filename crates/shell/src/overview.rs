//! The overview of the virtual desktops while it is open: what is in it, what is done with it, and who has the keyboard after
//! it. Looking at a desktop moves nothing. Windows goes to another one only when the overview is left for it, or by a swipe,
//! which takes the overview along.
use crate::app::{App, Tick};
use crate::input::Grab;
use crate::overlay::Slot;
use crate::state::*;
use crate::views::{overview::tile_of, topic};
use crate::win;
use smooth_core::config::Edge;
use smooth_core::i18n::tr;
use smooth_core::overview::{carried, home, nearest, order, row, same_desk, Home, Overview};
use smooth_core::rect;
use smooth_platform::spaces::Cmd;
use smooth_platform::{calm, spaces, util, wins};
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// So long after Windows went to another desktop it may still take the keyboard for a window there.
const SWITCH: Duration = Duration::from_millis(1500);
/// If it has not gone there by then, nobody waits for it any longer, in ms.
const PATIENCE: u64 = 1200;
/// A window that was told to close and has asked nothing by then will not ask, or does so in its own picture.
const ASKS: Duration = Duration::from_secs(4);
/// Windows may refuse the keyboard while keys are still on their way, as those of a swipe are: all in one moment. So look again
/// this much later, in ms, and ask again, up to so many times.
const KEYBOARD: (u64, u8) = (50, 4);

impl App {
    /// Is there an overview, on this Windows?
    pub fn overviews(&self) -> bool {
        self.st.cfg.spaces.overview && !self.run.hands_off && spaces::known(util::build())
    }
    fn desks(&self) -> (Vec<String>, usize) {
        (self.st.desks.all.iter().map(|d| d.id.clone()).collect(), self.st.desks.shown)
    }

    /// It opens, with what is known by now. The rest comes as soon as somebody says where the windows are.
    pub fn begin_overview(&mut self) {
        let (desks, shown) = self.desks();
        // What was true the last time is a good guess, as long as nothing speaks against it.
        let here = desks.get(shown).cloned();
        self.homes.retain(|h, d| wins::exists(*h) && (!desks.contains(d) || wins::elsewhere(*h) != (Some(&*d) == here.as_ref())));
        self.slid = None;
        self.st.overview = Some(Spaces { look: Overview::new(desks, shown), asks: KEYBOARD.1, ..Default::default() });
        self.later(Tick::Regain, KEYBOARD.0);
        if let Some(s) = self.screen(self.st.monitor) {
            s.slides_along(true);
        }
        // Windows would slide all of this, with a second one behind it. So it is to go there at once, and only what is in here slides.
        calm::pause();
        self.windows();
    }
    /// Take away what belongs to it, if it is not open any more.
    pub fn end_overview(&mut self) {
        if self.panel() != Some(&What::Overview) && self.st.overview.take().is_some() {
            calm::resume();
            self.cancel(Tick::Regain);
            self.cancel(Tick::Leave);
            self.cancel(Tick::Asked);
            self.after(Tick::Sweep, crate::app::SWEEP);
            self.st.pointed = None;
            for s in &self.screens {
                s.slides_along(false);
            }
        }
    }
    /// The windows of all desktops, front to back, and the apps they belong to.
    pub fn spread(&mut self, all: Vec<(wins::Win, String)>) {
        let (desks, shown) = self.desks();
        let Some(s) = self.screen(self.st.monitor) else { return };
        let (id, x, y, k) = (s.m.id, s.m.x, s.m.y, 1.0 / s.scale);
        let on_screen = |(w, app): (wins::Win, String)| {
            let (l, t, r, b) = wins::place(w.hwnd)?;
            let desk = home(self.homes.get(&w.hwnd).map(String::as_str), wins::elsewhere(w.hwnd), &desks, shown);
            Some(Spread { hwnd: w.hwnd, title: w.title, app, minimized: w.minimized, desk, place: rect((l - x) as f32, (t - y) as f32, (r - l) as f32, (b - t) as f32).scale(k) })
        };
        let windows: Vec<Spread> = all.into_iter().filter(|w| w.0.monitor == id).filter_map(on_screen).collect();
        let owner = |h: isize| windows.iter().find(|w| w.hwnd == h).map(|w| w.app.clone());
        let apps: Vec<_> = self.apart.kept().iter().filter_map(|k| Some((k.made.clone(), owner(k.window)?))).collect();
        self.at_spaces(Cmd::Where(windows.iter().map(|w| w.hwnd).collect()));
        let Some(o) = &mut self.st.overview else { return };
        if o.windows != windows || o.apps != apps {
            (o.windows, o.apps) = (windows, apps);
            self.keep_chosen();
            self.dirty |= topic::VIEW;
        }
    }
    /// Somebody has said where they are.
    pub fn homes_told(&mut self, all: Vec<(isize, String)>) {
        self.homes.extend(all);
        let (desks, shown) = self.desks();
        let Some(o) = &mut self.st.overview else { return };
        let mut news = !std::mem::replace(&mut o.known, true);
        for w in &mut o.windows {
            let desk = home(self.homes.get(&w.hwnd).map(String::as_str), wins::elsewhere(w.hwnd), &desks, shown);
            news |= w.desk != desk;
            w.desk = desk;
        }
        if news {
            self.keep_chosen();
            self.dirty |= topic::VIEW;
        }
    }
    /// Those of the desktop that is looked at, from left to right.
    fn in_view(&self) -> Vec<isize> {
        let Some(o) = &self.st.overview else { return vec![] };
        let mut all: Vec<_> = o.on(&self.st, o.look.viewed()).map(|w| (w.hwnd, w.place)).collect();
        order(&mut all);
        all.into_iter().map(|w| w.0).collect()
    }
    fn keep_chosen(&mut self) {
        let there = self.in_view();
        if let Some(o) = &mut self.st.overview {
            o.look.keep(&there);
        }
        self.keep_hold();
    }
    /// What hangs on the pointer may be gone, or its desktop is not the one that is looked at any more.
    fn keep_hold(&mut self) {
        let Some(o) = &self.st.overview else { return };
        let gone = o.sorted.as_ref().is_some_and(|id| !self.st.desks.all.iter().any(|d| d.id == *id));
        if gone || o.carried.is_some_and(|(window, _)| !self.in_view().contains(&window)) {
            win::capture(None);
            self.let_go();
        }
    }
    /// Take a window by its picture, at that point. Nothing if it cannot go to another desktop.
    pub fn take_window(&mut self, n: usize, window: isize, (x, y): (f32, f32)) -> Option<Grab> {
        let s = self.screens.get(n)?;
        let from = s.staged(window)?;
        let count = self.st.desks.all.len();
        let o = self.st.overview.as_mut().filter(|o| o.leaving.is_none())?;
        // One that is on all of them is there already.
        let w = o.windows.iter().find(|w| w.hwnd == window && matches!(w.desk, Home::On(_)))?;
        let grip = (((x - from.x) / from.w.max(1.0)).clamp(0.0, 1.0), ((y - from.y) / from.h.max(1.0)).clamp(0.0, 1.0));
        // As large as it is on the picture of a desktop, or a little less: that is to be seen around it.
        let small = 0.8 * w.place.w * row(count, (s.ctx.w, s.ctx.h)).small.0 / s.ctx.w.max(1.0) / from.w.max(1.0);
        o.carried = Some((window, None));
        self.dirty |= topic::VIEW;
        Some(Grab::Carry { window, from, grip, small })
    }
    /// It follows the pointer, and the desktop below that lights up.
    pub fn carry(&mut self, n: usize, x: f32, y: f32) {
        let Grab::Carry { window, from, grip, small } = self.grab else { return };
        let desks = self.desks().0;
        let Some(s) = self.screens.get_mut(n) else { return };
        let top = row(desks.len(), (s.ctx.w, s.ctx.h)).plate.bottom();
        s.carry_pictures(&[(window, from, carried(from, grip, (x, y), top, small))]);
        let on = s.hit(&self.st, x, y).and_then(|(slot, p)| s.spot(slot, p?).filter(|_| slot == Slot::Sheet)).map(|(s, _)| s.act.clone());
        let Some(o) = &mut self.st.overview else { return };
        let its = o.windows.iter().find(|w| w.hwnd == window).map(|w| w.desk.clone());
        let over = match on {
            Some(Act::Desktop(n) | Act::CloseDesk(n)) => desks.get(n).filter(|d| its != Some(Home::On((*d).clone()))).map(|_| Over::Desk(n)),
            Some(Act::NewDesktop) => Some(Over::New),
            _ => None,
        };
        if o.carried.replace((window, over)) != Some((window, over)) {
            self.dirty |= topic::VIEW;
        }
    }
    /// It is let go of. `goes`: to where the pointer is, if that is a desktop.
    pub fn drop_carried(&mut self, goes: bool) {
        self.dirty |= topic::VIEW;
        let held = self.st.overview.as_mut().and_then(|o| o.carried.take());
        let over = held.and_then(|c| c.1).filter(|_| goes);
        let motion = self.motion;
        for s in &mut self.screens {
            s.uncarry(motion, over.is_none());
        }
        let (Some((window, _)), Some(over)) = (held, over) else { return };
        let to = match over {
            Over::Desk(n) => self.st.desks.all.get(n).map(|d| d.id.clone()),
            Over::New => None,
        };
        let own = self.apart.kept().iter().find(|k| k.window == window).map(|k| k.made.clone());
        let Some(o) = &mut self.st.overview else { return };
        let Some(w) = o.windows.iter_mut().find(|w| w.hwnd == window) else { return };
        // As if it were there already. Windows says so a moment later.
        let was = std::mem::replace(&mut w.desk, to.clone().map_or(Home::Unknown, Home::On));
        match &to {
            Some(d) => _ = self.homes.insert(window, d.clone()),
            None => _ = self.homes.remove(&window),
        }
        // If its own desktop goes now, whoever looks at that goes where the window went.
        if let (Home::On(was), Some(to)) = (was, &to) {
            if own.is_some_and(|d| same_desk(&d, &was)) {
                o.look.close(was, to.clone());
            }
        }
        self.at_spaces(Cmd::Bring { window, pid: wins::pid(util::hwnd(window)), to });
    }
    /// The middles of the desktops in the row, in their order, which can be from right to left.
    fn middles(&self, n: usize) -> Vec<f32> {
        let Some(s) = self.screens.get(n) else { return vec![] };
        let all = row(self.st.desks.all.len(), (s.ctx.w, s.ctx.h)).desks;
        all.iter().map(|r| if self.st.rtl { r.mirror(s.ctx.w).cx() } else { r.cx() }).collect()
    }
    /// Take a desktop out of the row, at `x`. Nothing if they have to stay as they are.
    pub fn take_desk(&mut self, n: usize, at: usize, x: f32) -> Option<Grab> {
        let middle = *self.middles(n).get(at)?;
        let desk = self.st.desks.all.get(at).filter(|_| self.reorders() && self.st.desks.all.len() > 1)?.id.clone();
        let s = self.screens.get(n)?;
        let place = *row(self.st.desks.all.len(), (s.ctx.w, s.ctx.h)).desks.get(at)?;
        let small = s.small_ones(rect(middle - place.w / 2.0, place.y, place.w, place.h));
        let o = self.st.overview.as_mut().filter(|o| o.leaving.is_none())?;
        o.sorted = Some(desk.clone());
        self.dirty |= topic::VIEW;
        Some(Grab::Sort { desk, from: at, middle, grip: x - middle, small })
    }
    /// It follows the pointer along the row, and the others make room. Windows hears of it once, at the end.
    pub fn sort(&mut self, n: usize, x: f32) {
        let Grab::Sort { desk, middle, grip, small, .. } = &self.grab else { return };
        let all = self.middles(n);
        let (Some(first), Some(last)) = (all.first(), all.last()) else { return };
        let at = (x - grip).clamp(first.min(*last), first.max(*last));
        let to = nearest(&all, at);
        let pictures: Vec<_> = small.iter().map(|(h, r)| (*h, *r, r.offset(at - middle, 0.0))).collect();
        let (key, desk) = (tile_of(desk), desk.clone());
        let Some(s) = self.screens.get_mut(n) else { return };
        s.carry_pictures(&pictures);
        let k = s.scale;
        let _ = s.with(&self.st, self.motion, Slot::Sheet, |_, s| s.page.carry(Edge::Bottom, &key, at - s.rect.x, k));
        if self.st.desks.put(&desk, to) {
            self.sorted();
        }
    }
    /// It is let go of, or back where it came from.
    pub fn drop_sorted(&mut self, desk: String, from: usize, goes: bool) {
        if !goes {
            self.st.desks.put(&desk, from.min(self.st.desks.all.len().saturating_sub(1)));
        }
        if let Some(o) = &mut self.st.overview {
            o.sorted = None;
        }
        let motion = self.motion;
        for s in &mut self.screens {
            s.uncarry(motion, true);
            let _ = s.with(&self.st, motion, Slot::Sheet, |_, s| s.page.held = None);
        }
        self.sorted();
        if let Some(at) = self.st.desks.all.iter().position(|d| d.id == desk).filter(|at| goes && *at != from) {
            self.at_spaces(Cmd::Place(desk, at));
        }
    }
    /// The desktops stand in another order. What is looked at stays what it is.
    fn sorted(&mut self) {
        let (desks, shown) = self.desks();
        if let Some(o) = &mut self.st.overview {
            o.look.told(desks, shown);
        }
        self.dirty |= topic::VIEW | topic::APPS;
    }
    /// It is there, or Windows did not want that.
    pub fn moved_over(&mut self, window: isize, pid: u32, done: bool) {
        if done {
            // Somebody wants it there. However large it is, it does not get a desktop of its own right away.
            self.apart.parted(window, pid);
        } else {
            self.say(tr("Virtual desktops"), tr("That did not work"));
        }
        self.after(Tick::Windows, 20);
    }
    /// The desktops are not what they were.
    pub fn desks_told(&mut self) {
        let (desks, shown) = self.desks();
        let Some(o) = &mut self.st.overview else { return };
        // What was on one that was closed is on another one now. That is known before anybody says so.
        let moved = |d: &str| (!desks.iter().any(|x| x == d)).then(|| o.look.moved(d, &desks).cloned()).flatten();
        for d in self.homes.values_mut() {
            *d = moved(d).unwrap_or_else(|| std::mem::take(d));
        }
        for w in &mut o.windows {
            if let Home::On(d) = &mut w.desk {
                *d = moved(d).unwrap_or_else(|| std::mem::take(d));
            }
        }
        let told = o.look.told(desks, shown);
        if o.leaving.is_some() && o.look.at_home() {
            // One more look, now that its windows are where the pictures can go.
            self.later(Tick::Leave, 20);
        } else if told.switched {
            // If all of it is slid there by Windows, that is enough.
            o.still = !calm::quiet();
            self.slid = Some(Instant::now());
            self.later(Tick::Regain, 200);
        }
        self.dirty |= topic::VIEW;
        self.after(Tick::Windows, 40);
        self.keep_hold();
    }

    /// Something else has the keyboard now, or may have. After a switch of desktops that is only Windows being helpful;
    /// otherwise somebody has gone there, and the overview is in the way.
    pub fn regain(&mut self) {
        if self.panel() != Some(&What::Overview) {
            return;
        }
        let front = wins::foreground();
        let ours = self.screens.iter().any(|s| s.input == front);
        let Some(o) = &mut self.st.overview else { return };
        let asks = std::mem::take(&mut o.asks);
        if ours {
            return;
        }
        if asks > 0 {
            o.asks = asks - 1;
            if o.asks > 0 {
                self.later(Tick::Regain, KEYBOARD.0);
            }
            if let Some(h) = self.screen(self.st.monitor).map(|s| s.input) {
                win::focus(h);
            }
            return;
        }
        if front == 0 || self.slid.is_some_and(|t| t.elapsed() < SWITCH) {
            if let Some(h) = self.screen(self.st.monitor).map(|s| s.input) {
                win::focus(h);
            }
        } else {
            self.close(false);
        }
    }
    /// Who gets the keyboard on the desktop that is shown: whoever had it, or the window in front, or the desktop itself.
    pub fn front_here(&mut self) -> isize {
        let fits = |h: isize| h != 0 && wins::exists(h) && !wins::elsewhere(h) && !wins::minimized(h);
        if fits(self.before) {
            return self.before;
        }
        self.windows();
        self.st.wins.iter().map(|w| w.hwnd).find(|h| fits(*h)).unwrap_or_else(wins::desktop)
    }

    fn look_at(&mut self, f: impl FnOnce(&mut Overview) -> bool) {
        if self.st.overview.as_mut().is_some_and(|o| o.leaving.is_none() && f(&mut o.look)) {
            self.show_focus(None);
            self.dirty |= topic::VIEW;
            self.keep_hold();
        }
    }
    /// So many desktops to the right.
    pub fn look_further(&mut self, by: isize) {
        self.look_at(|o| o.step(by));
    }
    /// Leave it for the desktop that is looked at, and for that window there, if it is not 0.
    fn leave_for(&mut self, window: isize) {
        let Some(o) = &self.st.overview else { return };
        if o.look.at_home() {
            if window == 0 {
                return self.close(true);
            }
            self.close(false);
            return wins::activate(window);
        }
        let Some(desk) = o.look.desk().cloned() else { return self.close(false) };
        if calm::quiet() {
            // It stays until Windows is there, or the desktop from before would be seen once more.
            if let Some(o) = &mut self.st.overview {
                o.leaving = Some(window);
            }
            self.later(Tick::Leave, PATIENCE);
        } else {
            self.close(false);
        }
        self.at_spaces(Cmd::Show(desk, window));
    }
    /// Windows is there.
    pub fn left(&mut self) {
        let Some(window) = self.st.overview.as_ref().and_then(|o| o.leaving) else { return };
        self.close(false);
        self.arrive(window);
    }
    fn arrive(&mut self, window: isize) {
        let h = if window != 0 && wins::exists(window) { window } else { self.front_here() };
        wins::activate(h);
    }
    /// Windows goes there, or has refused to.
    pub fn went(&mut self, done: bool, window: isize) {
        if !done {
            self.say(smooth_core::i18n::tr("Virtual desktops"), smooth_core::i18n::tr("That did not work"));
        }
        if let Some(o) = self.st.overview.as_mut().filter(|o| o.leaving.is_some()) {
            // It goes as soon as the desktops have changed.
            if !done {
                o.leaving = None;
                self.cancel(Tick::Leave);
            }
            return;
        }
        let front = wins::foreground();
        if done && window != 0 || self.shown.panel.is_none() && (front == 0 || self.screens.iter().any(|s| s.input == front)) {
            self.arrive(window);
        }
    }

    /// Something in it was clicked. Whether that is all there is to do.
    pub fn act_in_overview(&mut self, a: &Act) -> bool {
        let Some(o) = &mut self.st.overview else { return false };
        match a {
            Act::Desktop(n) if *n == o.look.viewed() => self.leave_for(0),
            Act::Desktop(n) => self.look_at(|o| o.view(*n)),
            Act::Window(h) => self.leave_for(*h),
            Act::NewDesktop => {
                o.look.order(true);
                self.at_spaces(Cmd::Add);
            }
            Act::CloseWindow(h) => self.close_in_overview(*h),
            Act::CloseDesk(n) => self.close_desk(*n),
            _ => return false,
        }
        true
    }
    /// Close a window. Its picture stays until it is really gone: it may have a question first.
    fn close_in_overview(&mut self, h: isize) {
        wins::close(h);
        if let Some(o) = &mut self.st.overview {
            o.closing.retain(|c| c.0 != h);
            o.closing.push((h, Instant::now()));
        }
        self.after(Tick::Windows, 200);
        self.later(Tick::Asked, 300);
    }
    /// A question in a window of its own would be hidden behind the overview, so that is left for it.
    pub fn questions(&mut self) {
        let Some(o) = &mut self.st.overview else { return };
        o.closing.retain(|c| c.1.elapsed() < ASKS && wins::exists(c.0));
        let Some(h) = o.closing.iter().map(|c| c.0).find(|h| wins::asks(*h)) else {
            if !o.closing.is_empty() {
                self.later(Tick::Asked, 300);
            }
            return;
        };
        o.closing.clear();
        let on = (0..self.st.desks.all.len()).find(|n| self.st.overview.as_ref().is_some_and(|o| o.on(&self.st, *n).any(|w| w.hwnd == h)));
        if let Some(n) = on {
            self.look_at(|o| o.view(n));
            self.leave_for(h);
        }
    }
    /// Close a desktop. What is on it stays open and goes to another one.
    fn close_desk(&mut self, n: usize) {
        let desks = self.desks().0;
        let as_told = |d: &String| desks.iter().find(|x| same_desk(x, d)).cloned();
        let kept = self.apart.kept();
        let own: Vec<String> = kept.iter().filter_map(|k| as_told(&k.made)).collect();
        let home = kept.iter().find(|k| desks.get(n).is_some_and(|d| same_desk(d, &k.made))).and_then(|k| as_told(&k.home));
        let Some(to) = smooth_core::spaces::heir(&desks, n, home.as_ref(), &own) else { return };
        let (Some(o), Some(desk), Some(to)) = (&mut self.st.overview, desks.get(n), desks.get(to)) else { return };
        if o.leaving.is_none() {
            o.look.close(desk.clone(), to.clone());
            self.at_spaces(Cmd::Close(desk.clone(), to.clone()));
        }
    }
    /// It is gone, or Windows did not want that.
    pub fn closed(&mut self, desk: &str, done: bool) {
        if !done {
            if let Some(o) = &mut self.st.overview {
                o.look.stays(desk);
            }
            self.say(tr("Virtual desktops"), tr("That did not work"));
        }
        self.after(Tick::Windows, 40);
    }
    pub fn added(&mut self, done: bool) {
        if !done {
            if let Some(o) = &mut self.st.overview {
                o.look.order(false);
            }
            self.say(smooth_core::i18n::tr("Virtual desktops"), smooth_core::i18n::tr("That did not work"));
        }
    }
    /// A key in the overview. Whether it was one of its own.
    pub fn overview_key(&mut self, k: VIRTUAL_KEY, focused: bool) -> bool {
        let Some(o) = &self.st.overview else { return false };
        match k {
            VK_LEFT | VK_RIGHT => self.look_further(if (k == VK_RIGHT) != self.st.rtl { 1 } else { -1 }),
            VK_UP | VK_DOWN => {
                let there = self.in_view();
                self.look_at(|o| {
                    o.choose(if k == VK_DOWN { 1 } else { -1 }, &there);
                    true
                });
            }
            VK_DELETE => match o.look.chosen {
                Some(h) => self.close_in_overview(h),
                None => return false,
            },
            VK_RETURN if !focused => self.leave_for(o.look.chosen.unwrap_or(0)),
            _ => return false,
        }
        true
    }
    /// A click on nothing leaves it as Esc does.
    pub fn beside_overview(&self, n: usize, x: f32, y: f32) -> bool {
        let Some(s) = self.screens.get(n).filter(|_| self.panel() == Some(&What::Overview)) else { return false };
        // Between two desktops is not beside them.
        !row(self.st.desks.all.len(), (s.ctx.w, s.ctx.h)).plate.contains(x, y)
    }
}
