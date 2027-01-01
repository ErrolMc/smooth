//! What Windows lets nobody else do with its virtual desktops: make, move and remove them, and put the windows of other programs
//! on them. Explorer does it for its own Task View through interfaces that have no documentation and change with Windows. A call
//! through one that has changed breaks the memory of this program, so nothing here is called on a build that nobody has looked at.
use crate::cover::Cover;
use crate::util::hwnd;
use crate::{util, wins, Post};
use smooth_core::layout::move_item;
use smooth_core::spaces::{shifted, Fate, Rest, Seen, Space};
use smooth_core::store;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Sender};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::{CO_E_OBJNOTCONNECTED, E_NOTIMPL, E_POINTER, E_UNEXPECTED, HWND, RPC_E_DISCONNECTED, TYPE_E_ELEMENTNOTFOUND};
use windows::Win32::System::Com::{CoCreateInstance, IServiceProvider, CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER};
use windows::Win32::UI::Shell::Common::IObjectArray;
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};

/// The builds on which the interfaces below were compared with others who use them, and tried out without harm.
/// 26320 runs the shell of 26100.10270, whose own symbols name every method below in this order. MScholtes/VirtualDesktop,
/// Slion/VirtualDesktop and Ciantic/VirtualDesktopAccessor agree. 26300 runs the shell of 26100.10248, where the same code is in
/// the same places behind the same ids. Before another one is added, `there_and_back` and `one_after_the_other` have to go well
/// there.
const BUILDS: [u32; 2] = [26300, 26320];

/// Whether anything here may be called on this build of Windows.
pub fn known(build: u32) -> bool {
    BUILDS.contains(&build)
}

const SHELL: GUID = GUID::from_u128(0xc2f03a33_21f5_47fa_b4bb_156362a2f239);
const MANAGER: GUID = GUID::from_u128(0xc5e0cdca_7b6e_41b2_9fc4_d93975cc467b);

// Methods that are not called are only here for their place, without what they take.
#[interface("3f07f4be-b107-441a-af0f-39d82529072c")]
unsafe trait IVirtualDesktop: IUnknown {
    fn is_view_visible(&self) -> HRESULT;
    fn id(&self, id: *mut GUID) -> HRESULT;
}
#[interface("53f5ca0b-158f-4124-900c-057158060b27")]
unsafe trait IVirtualDesktopManagerInternal: IUnknown {
    fn count(&self, n: *mut u32) -> HRESULT;
    fn move_view(&self, view: *mut c_void, to: *mut c_void) -> HRESULT;
    fn can_move_view(&self, view: *mut c_void, can: *mut i32) -> HRESULT;
    fn current(&self, desk: *mut Option<IVirtualDesktop>) -> HRESULT;
    fn all(&self, desks: *mut Option<IObjectArray>) -> HRESULT;
    fn adjacent(&self) -> HRESULT;
    fn switch(&self) -> HRESULT;
    fn switch_with_front(&self) -> HRESULT;
    fn create(&self, desk: *mut Option<IVirtualDesktop>) -> HRESULT;
    fn move_desktop(&self, desk: *mut c_void, to: u32) -> HRESULT;
    fn remove(&self, desk: *mut c_void, fallback: *mut c_void) -> HRESULT;
    fn find(&self, id: *const GUID, desk: *mut Option<IVirtualDesktop>) -> HRESULT;
    fn views_of_switch(&self) -> HRESULT;
    /// Takes an `HSTRING`, which stays with the caller.
    fn set_name(&self, desk: *mut c_void, name: *mut c_void) -> HRESULT;
    fn set_wallpaper(&self) -> HRESULT;
    fn update_wallpapers(&self) -> HRESULT;
    fn copy_state(&self) -> HRESULT;
    fn create_remote(&self) -> HRESULT;
    fn switch_remote(&self) -> HRESULT;
    fn slide_to(&self, desk: *mut c_void) -> HRESULT;
}
#[interface("1841c6d7-4f9d-42c0-af41-8747538f10e5")]
unsafe trait IApplicationViewCollection: IUnknown {
    fn views(&self) -> HRESULT;
    fn by_z_order(&self) -> HRESULT;
    fn by_app(&self) -> HRESULT;
    /// The view is only handed on, so nobody has to know what it can do.
    fn of_window(&self, window: HWND, view: *mut Option<IUnknown>) -> HRESULT;
}

/// What a call has put in its place, which may be nothing even if it says that all went well.
fn given<T>(ask: impl FnOnce(*mut Option<T>) -> HRESULT) -> Result<T> {
    let mut t = None;
    ask(&mut t).ok()?;
    t.ok_or_else(|| E_POINTER.into())
}

/// The way to Explorer, as long as that one runs.
struct Link {
    manager: IVirtualDesktopManagerInternal,
    views: IApplicationViewCollection,
}
impl Link {
    fn new() -> Result<Link> {
        let link = unsafe {
            let shell: IServiceProvider = CoCreateInstance(&SHELL, None, CLSCTX_LOCAL_SERVER)?;
            // These fail if the ids are not those of this Windows.
            Link { manager: shell.QueryService(&MANAGER)?, views: shell.QueryService(&IApplicationViewCollection::IID)? }
        };
        // Before anything is changed: does what only looks make sense?
        let mut n = 0;
        unsafe { link.manager.count(&mut n) }.ok()?;
        let (all, _) = link.all()?;
        if all.len() != n as usize {
            return Err(E_UNEXPECTED.into());
        }
        Ok(link)
    }
    fn all(&self) -> Result<(Vec<GUID>, usize)> {
        let id = |d: IVirtualDesktop| {
            let mut id = GUID::zeroed();
            unsafe { d.id(&mut id) }.ok().map(|_| id)
        };
        let desks = given(|d| unsafe { self.manager.all(d) })?;
        let all = (0..unsafe { desks.GetCount()? }).map(|i| id(unsafe { desks.GetAt(i)? })).collect::<Result<Vec<_>>>()?;
        let now = id(given(|d| unsafe { self.manager.current(d) })?)?;
        let shown = all.iter().position(|d| *d == now).ok_or(Error::from(TYPE_E_ELEMENTNOTFOUND))?;
        Ok((all, shown))
    }
    fn desk(&self, id: GUID) -> Result<IVirtualDesktop> {
        given(|d| unsafe { self.manager.find(&id, d) })
    }
}

/// `RPC_S_SERVER_UNAVAILABLE` and `RPC_S_CALL_FAILED`.
const NOBODY_THERE: HRESULT = HRESULT(0x8007_06BA_u32 as i32);
const BROKE_OFF: HRESULT = HRESULT(0x8007_06BE_u32 as i32);

/// Whoever we talked to is gone, and has not done what was asked.
fn never_arrived(e: HRESULT) -> bool {
    [RPC_E_DISCONNECTED, CO_E_OBJNOTCONNECTED, NOBODY_THERE].contains(&e)
}

/// How long Explorer is left alone before a desktop gets another place. It locks its list for everything but that: whoever still
/// reads the list because of the change before may find a hole in it, and Explorer is gone. Seen in 26100.10270, when a desktop
/// was made and moved three times in a row. Nobody tells when they are done reading, so this can only make it unlikely.
const QUIET: Duration = Duration::from_millis(500);

/// How much of that is left, so long after the last change.
fn rest(since: Option<Duration>) -> Duration {
    since.map_or(Duration::ZERO, |s| QUIET.saturating_sub(s))
}

/// The desktops of Explorer. Every call waits for it, so this belongs on a thread of its own.
pub struct Spaces {
    link: Option<Link>,
    /// When something was changed last.
    changed: Option<Instant>,
    /// All of them, when one was last put somewhere else.
    known: Vec<GUID>,
}
impl Spaces {
    /// Nothing on a build that is not known.
    pub fn new() -> Option<Spaces> {
        Self::on(util::build())
    }
    fn on(build: u32) -> Option<Spaces> {
        known(build).then_some(Spaces { link: None, changed: None, known: vec![] })
    }
    fn ask<T>(&mut self, f: impl Fn(&Link) -> Result<T>) -> Result<T> {
        let old = self.link.is_some();
        let mut done = self.once(&f);
        // Explorer was started anew since the last time.
        if old && done.as_ref().is_err_and(|e| never_arrived(e.code())) {
            done = self.once(&f);
        }
        done
    }
    fn once<T>(&mut self, f: impl Fn(&Link) -> Result<T>) -> Result<T> {
        let link = match self.link.take() {
            Some(l) => l,
            None => Link::new()?,
        };
        let done = f(&link);
        // Not kept if it broke in the middle. Whether that call did something is unknown, so it is not made again.
        if !done.as_ref().is_err_and(|e| never_arrived(e.code()) || e.code() == BROKE_OFF) {
            self.link = Some(link);
        }
        done
    }
    fn change<T>(&mut self, f: impl Fn(&Link) -> Result<T>) -> Result<T> {
        let done = self.ask(f);
        self.changed = Some(Instant::now());
        done
    }
    /// All desktops from left to right, and which of them is shown.
    pub fn all(&mut self) -> Result<(Vec<GUID>, usize)> {
        self.ask(Link::all)
    }
    /// Make one at the right end.
    pub fn add(&mut self) -> Result<GUID> {
        self.change(|l| {
            let mut id = GUID::zeroed();
            unsafe { given(|d| l.manager.create(d))?.id(&mut id) }.ok().map(|_| id)
        })
    }
    /// Its windows go to the other one, and so does whoever is looking at it.
    pub fn remove(&mut self, desk: GUID, fallback: GUID) -> Result<()> {
        self.change(|l| unsafe { l.manager.remove(l.desk(desk)?.as_raw(), l.desk(fallback)?.as_raw()) }.ok())
    }
    /// Give a desktop its place, counted from 0. May take a moment, see `QUIET`.
    pub fn place(&mut self, desk: GUID, at: usize) -> Result<()> {
        let mut all = self.all()?.0;
        let at = at.min(all.len().saturating_sub(1));
        let from = all.iter().position(|d| *d == desk).ok_or(Error::from(TYPE_E_ELEMENTNOTFOUND))?;
        if from == at {
            return Ok(());
        }
        // Somebody else has made one or taken one away, maybe just now.
        if !self.known.is_empty() && self.known != all {
            self.changed = Some(Instant::now());
        }
        self.settle();
        self.change(|l| unsafe { l.manager.move_desktop(l.desk(desk)?.as_raw(), at as u32) }.ok())?;
        move_item(&mut all, from, at);
        self.known = all;
        Ok(())
    }
    /// What Windows shows instead of its number. Nothing gives it the number back.
    pub fn call(&mut self, desk: GUID, name: &str) -> Result<()> {
        let name = HSTRING::from(name);
        self.change(|l| unsafe { l.manager.set_name(l.desk(desk)?.as_raw(), std::mem::transmute_copy(&name)) }.ok())
    }
    /// Wait until a desktop may get another place.
    fn settle(&self) {
        std::thread::sleep(rest(self.changed.map(|c| c.elapsed())));
    }
    /// The same for the one that is shown, so many steps to the right or the left.
    pub fn shift(&mut self, steps: &[isize]) -> Result<()> {
        let (all, shown) = self.all()?;
        let desk = *all.get(shown).ok_or(Error::from(TYPE_E_ELEMENTNOTFOUND))?;
        self.place(desk, shifted(shown, all.len(), steps))
    }
    /// Put a window on a desktop, whoever it belongs to.
    pub fn take(&mut self, window: isize, to: GUID) -> Result<()> {
        self.change(|l| unsafe {
            let view = given(|v| l.views.of_window(hwnd(window), v))?;
            let mut can = 0;
            l.manager.can_move_view(view.as_raw(), &mut can).ok()?;
            if can == 0 {
                return Err(E_NOTIMPL.into());
            }
            l.manager.move_view(view.as_raw(), l.desk(to)?.as_raw()).ok()
        })
    }
    /// Go to a desktop, the way Windows does it.
    pub fn show(&mut self, desk: GUID) -> Result<()> {
        self.change(|l| unsafe { l.manager.slide_to(l.desk(desk)?.as_raw()) }.ok())
    }
}

#[derive(Clone, Debug)]
pub enum Cmd {
    /// Give this window a desktop of its own. `zoomed`: also if it is only maximised.
    Enter {
        window: isize,
        pid: u32,
        zoomed: bool,
        /// What to call it.
        name: String,
    },
    Leave(Space),
    /// Put the desktop that is shown so many places further to the right, or to the left if it is less than 0.
    Shift(isize),
    /// Give a desktop its place, by its name in the registry.
    Place(String, usize),
    /// Go to a desktop, and there to this window, if it is not 0.
    Show(String, isize),
    /// Make one at the right end.
    Add,
    /// Close the first one. Its windows go to the second one.
    Close(String, String),
    /// Put a window on this desktop, or on a new one at the right end.
    Bring {
        window: isize,
        pid: u32,
        to: Option<String>,
    },
    /// Windows or desktops have changed: is there a desktop that nobody needs any more?
    Sweep,
    /// On which desktops are these windows?
    Where(Vec<isize>),
}
#[derive(Clone, Debug)]
pub enum Said {
    /// Those of the last time that still have one.
    Found(Vec<Space>),
    Entered(Space),
    /// It has none. `true`: only because the moment was wrong.
    Stayed(isize, u32, bool),
    /// `true`: it is back on the desktop that is shown now.
    Left(isize, bool),
    /// Whether a desktop could be put somewhere else.
    Placed(bool),
    /// Whether it is shown now, or about to be, and the window to go to.
    Shown(bool, isize),
    Added(bool),
    /// Which one was to be closed, whether it was, and the window it was made for, with its process.
    Closed(String, bool, Option<(isize, u32)>),
    /// A window that was to be put on another desktop, its process, and whether it is there.
    Brought(isize, u32, bool),
    /// These windows were put on another desktop by hand, and theirs is not theirs any more.
    Moved(Vec<(isize, u32)>),
    /// As the registry has it. One that is on all desktops gets the name of none of them.
    Where(Vec<(isize, String)>),
}

/// How long the picture slides from one desktop to the next. The one that was left is not taken away under it.
const SLIDE: Duration = Duration::from_millis(600);

/// How long Explorer needs to see that another window has the keyboard, and how long it may take to go to a desktop because of
/// that. 10 and 20 ms were enough whenever it was measured.
const NOTICED: Duration = Duration::from_millis(30);
const ARRIVED: Duration = Duration::from_millis(60);

/// Does what it is told, one after the other, as long as somebody can tell it something. `file` is where it writes down what has
/// to be put right if this program ends in between. Nothing on a build that is not known.
pub fn start(file: PathBuf, post: Post<Said>) -> Option<Sender<Cmd>> {
    if !known(util::build()) {
        return None;
    }
    let (tx, rx) = channel();
    util::thread("spaces", move || {
        let Some(spaces) = Spaces::new() else { return };
        let mut k = Keeper { spaces, kept: store::load(&file), file };
        k.tidy();
        post(Said::Found(k.kept.iter().filter(|s| s.taken()).cloned().collect()));
        let mut next: Option<Cmd> = None;
        while let Some(cmd) = next.take().or_else(|| rx.recv().ok()) {
            post(match cmd {
                Cmd::Shift(by) => {
                    // What is pressed until it may move is one move together.
                    k.spaces.settle();
                    let mut steps = vec![by];
                    while let Ok(c) = rx.try_recv() {
                        match c {
                            Cmd::Shift(by) => steps.push(by),
                            c => {
                                next = Some(c);
                                break;
                            }
                        }
                    }
                    Said::Placed(k.spaces.shift(&steps).is_ok())
                }
                Cmd::Place(id, at) => Said::Placed(k.spaces.place(guid(&id), at).is_ok()),
                Cmd::Show(id, window) => Said::Shown(k.spaces.show(guid(&id)).is_ok(), window),
                Cmd::Add => Said::Added(k.spaces.add().is_ok()),
                Cmd::Close(id, to) => {
                    let done = k.close(guid(&id), guid(&to));
                    Said::Closed(id, done.is_ok(), done.ok().flatten().filter(Space::taken).map(|s| (s.window, s.pid)))
                }
                Cmd::Bring { window, pid, to } => Said::Brought(window, pid, k.bring(window, pid, to.map(|d| guid(&d))).is_ok()),
                Cmd::Sweep => Said::Moved(k.sweep()),
                Cmd::Where(all) => Said::Where(desks_of(&all)),
                Cmd::Enter { window, pid, zoomed, name } => k.enter(window, pid, zoomed, &name).map_or_else(|again| Said::Stayed(window, pid, again), Said::Entered),
                Cmd::Leave(s) => Said::Left(s.window, k.leave(&s)),
            });
        }
    });
    Some(tx)
}

fn desks_of(all: &[isize]) -> Vec<(isize, String)> {
    let Ok(m) = (unsafe { CoCreateInstance::<_, IVirtualDesktopManager>(&VirtualDesktopManager, None, CLSCTX_INPROC_SERVER) }) else { return vec![] };
    all.iter().filter_map(|h| Some((*h, format!("{{{:?}}}", unsafe { m.GetWindowDesktopId(hwnd(*h)) }.ok()?)))).collect()
}
fn hex(id: GUID) -> String {
    format!("{:032x}", id.to_u128())
}
/// Also as the registry has it, in braces. What cannot be read is on no list of desktops.
fn guid(s: &str) -> GUID {
    GUID::from_u128(u128::from_str_radix(&s.replace(['{', '-', '}'], ""), 16).unwrap_or(0))
}

struct Keeper {
    spaces: Spaces,
    /// Also those whose window is gone, as long as their desktop is there.
    kept: Vec<Space>,
    file: PathBuf,
}
impl Keeper {
    /// Without a file there is nothing to put right.
    fn save(&self) {
        if self.kept.is_empty() {
            let _ = std::fs::remove_file(&self.file);
        } else {
            let _ = store::save(&self.file, &self.kept);
        }
    }
    fn forget(&mut self, s: &Space) {
        self.kept.retain(|k| k != s);
        self.save();
    }
    /// The desktop a window is on. This much has a documentation.
    fn desk_of(window: isize) -> Option<GUID> {
        unsafe { CoCreateInstance::<_, IVirtualDesktopManager>(&VirtualDesktopManager, None, CLSCTX_INPROC_SERVER).and_then(|m| m.GetWindowDesktopId(hwnd(window))) }.ok()
    }
    /// Is there a window on it that somebody would miss?
    fn in_use(desk: GUID) -> bool {
        wins::all().into_iter().map(|h| h.0 as isize).any(|h| wins::stays_anywhere(h) && Self::desk_of(h) == Some(desk))
    }
    fn alive(s: &Space) -> bool {
        wins::exists(s.window) && wins::pid(hwnd(s.window)) == s.pid
    }

    fn called(desk: GUID) -> String {
        crate::desks::called(&format!("{{{desk:?}}}"))
    }
    /// The desktops that belong to a window.
    fn own(&self) -> Vec<GUID> {
        self.kept.iter().filter(|k| k.taken()).map(|k| guid(&k.made)).collect()
    }
    /// Call the desktop of a window like its app. It works as well without.
    fn name(&mut self, s: &mut Space, name: &str) {
        let made = guid(&s.made);
        if !name.is_empty() && Self::called(made).is_empty() && self.spaces.call(made, name).is_ok() {
            s.name = name.into();
        }
    }

    /// If not, whether it is worth another try.
    fn enter(&mut self, window: isize, pid: u32, zoomed: bool, name: &str) -> std::result::Result<Space, bool> {
        // This may have waited for Explorer for a while.
        let still = || wins::foreground() == window && wins::seen_as(window, pid, zoomed) == Seen::Large;
        if !still() {
            return Err(true);
        }
        if wins::elevated(pid) {
            return Err(false);
        }
        // Explorer may not be there right now.
        let (all, shown) = self.spaces.all().map_err(|_| true)?;
        let home = *all.get(shown).ok_or(true)?;
        // One that is on all of them stays there.
        if Self::desk_of(window) != Some(home) {
            return Err(false);
        }
        let made = self.spaces.add().map_err(|_| false)?;
        let mut space = Space { window, pid, home: hex(home), made: hex(made), name: String::new() };
        self.name(&mut space, name);
        self.kept.push(space.clone());
        self.save();
        let placed = self.spaces.place(made, shown + 1).is_ok();
        let again = placed && !still();
        if placed && !again && self.go_along(window, made).is_ok() {
            return Ok(space);
        }
        self.leave(&space);
        Err(again)
    }
    /// Put a window on a desktop and go there with it.
    fn go_along(&mut self, window: isize, to: GUID) -> Result<()> {
        // A maximised one has just come up and looks the same there, so a slide would only bring it a second time. Windows goes
        // to another desktop at once for a window that gets the keyboard, but not for one that has it already. What is full
        // screen may leave that if the keyboard is taken from it, so that one slides.
        if wins::fullscreen(window).is_none() {
            let _cover = Cover::behind(window);
            for _ in 0..2 {
                wins::front(wins::desktop());
                std::thread::sleep(NOTICED);
                self.spaces.take(window, to)?;
                wins::front(window);
                let since = Instant::now();
                while since.elapsed() < ARRIVED {
                    if self.spaces.all().is_ok_and(|(all, shown)| all.get(shown) == Some(&to)) {
                        return Ok(());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
        self.spaces.take(window, to)?;
        self.spaces.show(to)
    }
    /// Take a window back to where it came from, and its desktop away as soon as nothing else is on it. Whether the window can be
    /// seen now.
    fn leave(&mut self, s: &Space) -> bool {
        // While Explorer is away nothing can be done, and the next start has to know of it.
        let Ok((all, shown)) = self.spaces.all() else { return false };
        let back = self.back(s, &all, shown).unwrap_or(false);
        // The desktop may have to stay a while: something else is on it, or Explorer is not ready for this.
        self.kept.retain(|k| k.made != s.made);
        self.kept.push(s.empty());
        self.settle();
        back
    }
    /// Take away what is there for nobody, as far as that can be done now. The others wait for the next time.
    fn settle(&mut self) {
        if let Ok((mut all, shown)) = self.spaces.all() {
            let shown = all.get(shown).copied();
            for s in self.kept.clone().iter().filter(|s| !s.taken()) {
                let (made, own) = (guid(&s.made), self.own());
                let (there, name) = (all.contains(&made), Self::called(made));
                let rest = Rest {
                    there,
                    written: there || crate::desks::written(&format!("{{{made:?}}}")),
                    renamed: !name.is_empty() && name != s.name,
                    used: there && Self::in_use(made),
                    shown: shown == Some(made),
                    spare: all.iter().any(|d| *d != made && !own.contains(d)),
                };
                let to = || smooth_core::spaces::way_back(&all, all.iter().position(|d| *d == made)?, &guid(&s.home), &own).and_then(|n| all.get(n).copied());
                let done = match rest.fate() {
                    Fate::Forget => true,
                    Fate::Remove => to().is_some_and(|to| self.spaces.remove(made, to).is_ok()),
                    Fate::Wait => false,
                };
                if done {
                    all.retain(|d| *d != made);
                    self.kept.retain(|k| k != s);
                } else if there && !s.name.is_empty() && self.spaces.call(made, "").is_ok() {
                    // It is one like the others until then.
                    self.kept.iter_mut().filter(|k| *k == s).for_each(|k| k.name.clear());
                }
            }
        }
        self.save();
    }
    /// The windows that somebody has taken from their desktop by hand. What is left of it goes, and so does what had to wait.
    fn sweep(&mut self) -> Vec<(isize, u32)> {
        let mut moved = vec![];
        for s in self.kept.iter_mut().filter(|s| s.taken()) {
            let made = guid(&s.made);
            // Nobody tells where it is while Explorer is away. One that is gone is brought to an end by whoever watches it.
            if Self::alive(s) && Self::desk_of(s.window).is_some_and(|d| d != made && d != GUID::zeroed()) {
                moved.push((s.window, s.pid));
                *s = s.empty();
            }
        }
        if self.kept.iter().any(|s| !s.taken()) {
            self.settle();
        }
        moved
    }
    fn back(&mut self, s: &Space, all: &[GUID], shown: usize) -> Option<bool> {
        let (home, made) = (guid(&s.home), guid(&s.made));
        // Somebody has closed it already, and Windows has taken care of the window.
        let at = all.iter().position(|d| *d == made)?;
        // It may have been put somewhere else by hand, and then it stays there.
        let ours = Self::alive(s) && Self::desk_of(s.window) == Some(made);
        let own = self.own();
        let to = match smooth_core::spaces::way_back(all, at, &home, &own) {
            Some(n) => *all.get(n)?,
            // Every other one belongs to another window: then this one is an ordinary desktop from now on.
            None if ours => return Some(shown == at),
            None => *all.get(at.checked_sub(1).unwrap_or(at + 1))?,
        };
        if ours {
            self.spaces.take(s.window, to).ok()?;
        }
        let used = Self::in_use(made);
        let looking = shown == at && (ours || !used);
        if looking && self.spaces.show(to).is_ok() {
            std::thread::sleep(SLIDE);
        }
        Some(ours && looking)
    }
    /// Somebody puts a window on another desktop. If it had one of its own, that is not needed any more.
    fn bring(&mut self, window: isize, pid: u32, to: Option<GUID>) -> Result<()> {
        if !wins::exists(window) || wins::pid(hwnd(window)) != pid {
            return Err(TYPE_E_ELEMENTNOTFOUND.into());
        }
        let desk = to.map_or_else(|| self.spaces.add(), Ok)?;
        if let Err(e) = self.spaces.take(window, desk) {
            if let (None, Ok((all, shown))) = (to, self.spaces.all()) {
                if let Some(back) = all.get(shown) {
                    let _ = self.spaces.remove(desk, *back);
                }
            }
            return Err(e);
        }
        // Explorer may need a moment until it says so itself.
        let since = Instant::now();
        while Self::desk_of(window) != Some(desk) && since.elapsed() < QUIET {
            std::thread::sleep(Duration::from_millis(10));
        }
        for s in self.kept.iter_mut().filter(|s| s.window == window && guid(&s.made) != desk) {
            *s = s.empty();
        }
        if self.kept.iter().any(|s| !s.taken()) {
            self.settle();
        }
        Ok(())
    }
    /// Somebody wants a desktop gone, whatever is on it. Which window it was made for, if it was.
    fn close(&mut self, desk: GUID, to: GUID) -> Result<Option<Space>> {
        // With itself to go to it might take its windows along.
        if desk == to {
            return Err(E_UNEXPECTED.into());
        }
        self.spaces.remove(desk, to)?;
        let own = self.kept.iter().find(|k| guid(&k.made) == desk).cloned();
        if let Some(s) = &own {
            self.forget(s);
        }
        Ok(own)
    }
    /// This program was not there for a while.
    fn tidy(&mut self) {
        let Ok((all, _)) = self.spaces.all() else { return };
        for s in self.kept.clone().iter().filter(|s| s.taken()) {
            if !all.contains(&guid(&s.made)) || !Self::alive(s) || Self::desk_of(s.window) != Some(guid(&s.made)) {
                self.leave(s);
            }
        }
        // Those from before there were names. The bar does not know these windows yet, but their programs say what they are.
        let mut kept = std::mem::take(&mut self.kept);
        for s in kept.iter_mut().filter(|s| s.taken() && s.name.is_empty()) {
            // This one only has the windows of others.
            let exe = util::process_path(s.pid).filter(|e| !e.to_lowercase().ends_with(r"\applicationframehost.exe"));
            if let Some(exe) = exe {
                self.name(s, wins::describe(&exe).trim());
            }
        }
        self.kept = kept;
        self.settle();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetShellWindow, GetWindowThreadProcessId, IsWindowVisible};

    #[test]
    fn nothing_on_a_windows_nobody_has_looked_at() {
        for build in [0, 19045, 22631, 26100, 26200, 26319, 26321, u32::MAX] {
            assert!(Spaces::on(build).is_none(), "{build}");
        }
        assert!(Spaces::on(26320).is_some_and(|s| s.link.is_none()), "nothing is called before somebody asks");
    }
    #[test]
    fn only_what_never_arrived_is_asked_again() {
        assert!([RPC_E_DISCONNECTED, CO_E_OBJNOTCONNECTED, NOBODY_THERE].into_iter().all(never_arrived));
        assert!(![BROKE_OFF, E_POINTER, HRESULT(0)].into_iter().any(never_arrived));
    }

    #[test]
    fn a_desktop_can_be_written_down() {
        let id = GUID::from_u128(0x05188328_7993_4343_8722_ec43daa9d372);
        assert_eq!((hex(id).as_str(), guid(&hex(id))), ("05188328799343438722ec43daa9d372", id));
        assert_eq!(guid("{05188328-7993-4343-8722-EC43DAA9D372}"), id);
        assert_eq!([guid(""), guid("no"), guid(&"f".repeat(40))], [GUID::zeroed(); 3]);
    }
    #[test]
    fn explorer_gets_its_rest() {
        assert_eq!(rest(None), Duration::ZERO, "nothing was changed yet");
        assert_eq!(rest(Some(Duration::ZERO)), QUIET);
        assert_eq!(rest(Some(QUIET / 5)), QUIET / 5 * 4);
        assert_eq!(rest(Some(QUIET * 3)), Duration::ZERO);
    }

    fn until(what: &str, f: impl Fn() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed() < Duration::from_secs(5), "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    /// Leaves everything as it was, also after a failure.
    struct Tidy(std::process::Child, Vec<GUID>, GUID);
    impl Drop for Tidy {
        fn drop(&mut self) {
            let _ = self.0.kill();
            for made in &self.1 {
                let _ = anyway().remove(*made, self.2);
                std::thread::sleep(QUIET);
            }
        }
    }
    /// A small window of a program of its own, on the desktop that is shown.
    fn window(home: GUID) -> (Tidy, isize) {
        let tidy = Tidy(std::process::Command::new("charmap.exe").spawn().unwrap(), vec![], home);
        let pid = tidy.0.id();
        let find = || {
            let mut last = None;
            while let Ok(h) = unsafe { FindWindowExW(None, last, w!("#32770"), None) } {
                let mut p = 0;
                unsafe { GetWindowThreadProcessId(h, Some(&mut p)) };
                if p == pid && unsafe { IsWindowVisible(h) }.as_bool() {
                    return Some(h.0 as isize);
                }
                last = Some(h);
            }
            None
        };
        until("the window opens", || find().is_some());
        let h = find().unwrap();
        until("it is on this desktop", || Keeper::desk_of(h) == Some(home));
        (tidy, h)
    }
    /// Past the list on purpose: this is how a build gets onto it.
    fn anyway() -> Spaces {
        Spaces { link: None, changed: None, known: vec![] }
    }
    fn start() -> Spaces {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        anyway()
    }

    #[test]
    #[ignore = "asks the real Explorer, but changes nothing"]
    fn looks_at_the_real_desktops() {
        let mut s = start();
        let (all, shown) = s.all().unwrap();
        println!("{all:?}, {shown} is shown");
        assert!(shown < all.len());
        assert!(s.take(0, all[shown]).is_err(), "no such window");
        assert!(s.show(GUID::from_u128(1)).is_err(), "no such desktop");
        assert_eq!(s.all().unwrap(), (all, shown));
    }
    #[test]
    #[ignore = "changes the real desktops, which can end Explorer if something is wrong"]
    fn there_and_back() {
        let mut s = start();
        let (before, from) = s.all().unwrap();
        let home = before[from];
        let (mut tidy, h) = window(home);
        let on = || Keeper::desk_of(h).unwrap_or_default();

        let made = s.add().unwrap();
        tidy.1.push(made);
        assert_eq!(s.all().unwrap(), ([&before[..], &[made]].concat(), from), "at the end, and nobody has moved");
        s.place(made, from + 1).unwrap();
        assert_eq!(s.all().unwrap().0[from + 1], made);
        s.take(h, made).unwrap();
        until("the documented interface sees it there too", || on() == made);
        s.show(made).unwrap();
        assert_eq!(s.all().unwrap().1, from + 1);
        std::thread::sleep(Duration::from_millis(1200));
        s.take(h, home).unwrap();
        until("it came back", || on() == home);
        s.show(home).unwrap();
        std::thread::sleep(Duration::from_millis(600));
        s.remove(made, home).unwrap();
        tidy.1.clear();
        assert_eq!(s.all().unwrap(), (before, from), "all as before");
    }
    #[test]
    #[ignore = "makes a desktop and takes it away again"]
    fn a_desktop_is_called_like_its_app() {
        let mut s = start();
        let (before, from) = s.all().unwrap();
        let home = before[from];
        let (mut tidy, h) = window(home);
        let made = s.add().unwrap();
        tidy.1.push(made);
        // The window it was made for is gone.
        let one = Space { window: 0, pid: tidy.0.id(), home: hex(home), made: hex(made), name: String::new() };
        let mut k = Keeper { spaces: anyway(), kept: vec![], file: std::env::temp_dir().join("smooth-no-spaces.json") };
        let mut call = |name: &str| {
            let mut s = one.clone();
            k.name(&mut s, name);
            (s, Keeper::called(made))
        };
        assert_eq!(call(""), (one.clone(), String::new()));
        let (named, is) = call("Zażółć & Co");
        assert_eq!((named.name.as_str(), is.as_str()), ("Zażółć & Co", "Zażółć & Co"));
        assert_eq!(call("Other"), (one.clone(), named.name.clone()), "it has one, whoever gave it that");
        // Something else is on it, so it stays, and is not called like the first one any more.
        s.take(h, made).unwrap();
        until("it is there", || Keeper::desk_of(h) == Some(made));
        k.leave(&named);
        assert_eq!((s.all().unwrap().0.contains(&made), Keeper::called(made)), (true, String::new()));
        // But what somebody has called it stays.
        s.call(made, "Mine").unwrap();
        k.leave(&named);
        assert_eq!(Keeper::called(made), "Mine");
        // One from before there were names gets it from its program.
        s.call(made, "").unwrap();
        s.take(h, home).unwrap();
        until("it is back", || Keeper::desk_of(h) == Some(home));
        let old = Space { window: h, ..one.clone() };
        s.take(h, made).unwrap();
        until("it is there again", || Keeper::desk_of(h) == Some(made));
        k.kept = vec![old];
        k.tidy();
        println!("called {:?}", k.kept[0].name);
        assert!(!k.kept[0].name.is_empty() && k.kept[0].name == Keeper::called(made));
        let last = k.kept[0].clone();
        k.leave(&last);
        tidy.1.clear();
        assert_eq!((s.all().unwrap(), Keeper::desk_of(h)), ((before, from), Some(home)), "all as before");
        assert!(!k.file.exists());
    }
    #[test]
    #[ignore = "changes the real desktops, which can end Explorer if something is wrong"]
    fn a_closed_desktop_hands_its_windows_on() {
        let mut s = start();
        let (before, from) = s.all().unwrap();
        let home = before[from];
        let (mut tidy, h) = window(home);
        let mut k = Keeper { spaces: anyway(), kept: vec![], file: std::env::temp_dir().join("smooth-no-spaces.json") };
        // Once from afar and once while it is shown, and the second one was made for the window.
        for here in [false, true] {
            let made = s.add().unwrap();
            tidy.1.push(made);
            s.take(h, made).unwrap();
            until("it is there", || Keeper::desk_of(h) == Some(made));
            let space = Space { window: h, pid: tidy.0.id(), home: hex(home), made: hex(made), name: String::new() };
            if here {
                k.kept.push(space.clone());
                s.show(made).unwrap();
                std::thread::sleep(SLIDE * 2);
            }
            assert!(k.close(made, made).is_err() && s.all().unwrap().0.contains(&made), "it cannot be its own heir");
            assert_eq!(k.close(made, home).unwrap(), here.then_some(space));
            until("the window is back", || Keeper::desk_of(h) == Some(home));
            assert_eq!(s.all().unwrap(), (before.clone(), from), "all as before");
            tidy.1.clear();
            assert!(wins::exists(h) && k.kept.is_empty() && !k.file.exists());
            assert!(k.close(made, home).is_err(), "it is gone already");
            std::thread::sleep(SLIDE);
        }
    }
    /// What has to stay because of another window goes when that one does, and so does what somebody took a window from.
    #[test]
    #[ignore = "changes the real desktops, which can end Explorer if something is wrong"]
    fn no_empty_desktop_is_left_behind() {
        let mut s = start();
        let (before, from) = s.all().unwrap();
        let home = before[from];
        let (mut tidy, h) = window(home);
        let pid = tidy.0.id();
        let mut k = Keeper { spaces: anyway(), kept: vec![], file: std::env::temp_dir().join("smooth-no-spaces.json") };
        let mut own = |window, pid| {
            let made = s.add().unwrap();
            tidy.1.push(made);
            s.take(h, made).unwrap();
            until("it is there", || Keeper::desk_of(h) == Some(made));
            (made, Space { window, pid, home: hex(home), made: hex(made), name: String::new() })
        };
        // The one it was made for is gone, but this one is on it.
        let (made, space) = own(1, 1);
        k.kept = vec![space.clone()];
        k.leave(&space);
        assert_eq!((k.spaces.all().unwrap().0.contains(&made), &k.kept), (true, &vec![space.empty()]));
        assert!(k.file.exists(), "the next start has to know of it");
        assert!(k.sweep().is_empty() && k.kept.len() == 1, "nothing has changed");
        k.spaces.take(h, home).unwrap();
        until("it is back", || Keeper::desk_of(h) == Some(home));
        assert!(k.sweep().is_empty() && k.kept.is_empty() && !k.file.exists());
        assert_eq!(k.spaces.all().unwrap(), (before.clone(), from), "all as before");
        std::thread::sleep(QUIET);
        // It is taken to another one by hand.
        let (_, space) = own(h, pid);
        k.kept = vec![space];
        assert!(k.sweep().is_empty() && k.kept.len() == 1, "it is where it belongs");
        k.spaces.take(h, home).unwrap();
        until("it is somewhere else", || Keeper::desk_of(h) == Some(home));
        assert_eq!(k.sweep(), [(h, pid)]);
        assert!(k.kept.is_empty() && !k.file.exists());
        tidy.1.clear();
        assert_eq!(k.spaces.all().unwrap(), (before, from), "all as before");
    }
    #[test]
    #[ignore = "changes the real desktops, which can end Explorer if something is wrong"]
    fn a_window_is_brought_to_another_desktop() {
        let mut s = start();
        let (before, from) = s.all().unwrap();
        let home = before[from];
        let (mut tidy, h) = window(home);
        let pid = tidy.0.id();
        let mut k = Keeper { spaces: anyway(), kept: vec![], file: std::env::temp_dir().join("smooth-no-spaces.json") };
        assert!(k.bring(h, pid + 1, None).is_err() && k.bring(0, pid, None).is_err(), "not that window");
        assert!(k.bring(h, pid, Some(GUID::from_u128(1))).is_err(), "no such desktop");
        assert_eq!(k.spaces.all().unwrap(), (before.clone(), from), "nothing has happened yet");
        // To a new one, without anybody going there.
        k.bring(h, pid, None).unwrap();
        let (all, shown) = k.spaces.all().unwrap();
        let new = *all.last().unwrap();
        tidy.1.push(new);
        assert_eq!((all.len(), shown, Keeper::desk_of(h)), (before.len() + 1, from, Some(new)));
        // That one was made for it. It stays as long as the window does.
        k.kept = vec![Space { window: h, pid, home: hex(home), made: hex(new), name: String::new() }];
        k.bring(h, pid, Some(new)).unwrap();
        assert!(k.kept.len() == 1 && k.kept[0].taken());
        k.bring(h, pid, Some(home)).unwrap();
        tidy.1.clear();
        assert_eq!((Keeper::desk_of(h), k.spaces.all().unwrap()), (Some(home), (before, from)), "all as before");
        assert!(k.kept.is_empty() && !k.file.exists());
    }
    #[test]
    #[ignore = "moves a window between real desktops and looks at the screen"]
    fn a_window_does_not_blink_on_its_way() {
        use windows::Win32::Graphics::Dwm::DwmFlush;
        use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
        use windows::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let mut s = start();
        let (before, from) = s.all().unwrap();
        let home = before[from];
        let (mut tidy, h) = window(home);
        let mut k = Keeper { spaces: anyway(), kept: vec![], file: std::env::temp_dir().join("smooth-no-spaces.json") };
        let new = k.spaces.add().unwrap();
        tidy.1.push(new);
        std::thread::sleep(QUIET * 2);
        let (l, t, r, b) = wins::place(h).unwrap();
        // Along its lower edge, where nothing changes with the keyboard.
        let row = move || unsafe {
            let dc = GetDC(None);
            // Every look takes a frame, so only one.
            let c = GetPixel(dc, (l + r) / 2, b - (b - t) / 40).0;
            ReleaseDC(None, dc);
            c
        };
        let rest = row();
        let (mut frames, mut gone) = (0, 0);
        for to in [new, home].into_iter().cycle().take(12) {
            let (stop, stopped) = channel::<()>();

            let eye = std::thread::spawn(move || {
                let mut seen = (0, 0);
                while stopped.try_recv().is_err() {
                    let _ = unsafe { DwmFlush() };
                    seen = (seen.0 + 1, seen.1 + usize::from(row() != rest));
                }
                seen
            });
            std::thread::sleep(QUIET);
            k.go_along(h, to).unwrap();
            std::thread::sleep(QUIET);
            stop.send(()).unwrap();
            let (n, blank) = eye.join().unwrap();
            (frames, gone) = (frames + n, gone + blank);
            assert_eq!((Keeper::desk_of(h), k.spaces.all().ok().map(|(all, n)| all[n])), (Some(to), Some(to)));
        }
        println!("{gone} of {frames} frames without it");
        assert!(frames > 12 * 20 && gone == 0);
    }
    /// The desktop it came from is gone, and the one beside it was made for another window.
    #[test]
    #[ignore = "changes the real desktops, which can end Explorer if something is wrong"]
    fn goes_back_past_the_desktop_of_another() {
        let mut s = start();
        let (before, from) = s.all().unwrap();
        let home = before[from];
        let (mut tidy, h) = window(home);
        let (pid, gone) = (tidy.0.id(), hex(GUID::from_u128(1)));
        let [theirs, ours] = [1, 2].map(|n| {
            let made = s.add().unwrap();
            tidy.1.push(made);
            s.place(made, from + n).unwrap();
            made
        });
        s.take(h, ours).unwrap();
        s.show(ours).unwrap();
        std::thread::sleep(SLIDE * 2);
        let space = |window, made| Space { window, pid, home: gone.clone(), made: hex(made), name: String::new() };
        // That one is there all the time, whoever it belongs to.
        let desktop = wins::desktop();
        let (a, b) = (Space { pid: wins::pid(hwnd(desktop)), ..space(desktop, theirs) }, space(h, ours));
        // Not the file of the real one.
        let mut k = Keeper { spaces: anyway(), kept: vec![a.clone(), b.clone()], file: std::env::temp_dir().join("smooth-no-spaces.json") };
        assert!(k.leave(&b), "it can be seen");
        assert_eq!((Keeper::desk_of(h), &k.kept), (Some(home), &vec![a.clone()]));
        assert_eq!(s.all().unwrap(), ([&before[..=from], &[theirs], &before[from + 1..]].concat(), from));
        // And the other one, whose window is gone.
        k.leave(&a);
        tidy.1.clear();
        assert_eq!(s.all().unwrap(), (before, from), "all as before");
        assert!(k.kept.is_empty() && !k.file.exists());
    }
    #[test]
    #[ignore = "changes the real desktops, which can end Explorer if something is wrong"]
    fn one_after_the_other() {
        let mut s = start();
        let (before, from) = s.all().unwrap();
        let made = s.add().unwrap();
        let last = before.len();
        let went = [0, last, 0, last].map(|at| s.place(made, at).and_then(|_| Ok(s.all()?.0.iter().position(|d| *d == made))).map(|is| is == Some(at)));
        s.remove(made, before[from]).unwrap();
        assert!(went.iter().all(|w| w.as_ref().is_ok_and(|w| *w)), "{went:?}");
        assert_eq!(s.all().unwrap(), (before, from), "all as before");
    }
    /// The whole way, from the keys to Explorer. All desktops have their old places in the end.
    #[test]
    #[ignore = "presses keys and moves the desktop that is shown"]
    fn the_shortcut_moves_the_desktop() {
        use crate::keys::{self, Key};
        use std::sync::Arc;
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        let mut s = start();
        let (before, shown) = s.all().unwrap();
        assert!(before.len() > 2 && shown + 2 < before.len(), "needs two more to the right");
        let (tx, said) = channel();
        let to = super::start(std::env::temp_dir().join("smooth-no-spaces.json"), Arc::new(move |x| drop(tx.send(x)))).unwrap();
        assert!(matches!(said.recv_timeout(Duration::from_secs(5)), Ok(Said::Found(k)) if k.is_empty()));
        keys::DESKS.store(true, std::sync::atomic::Ordering::Relaxed);
        let (tx, pressed) = channel();
        keys::start(Arc::new(move |k| {
            if let Key::MoveDesk(right) = k {
                let _ = to.send(Cmd::Shift(if right { 1 } else { -1 }));
            }
            let _ = tx.send(k);
        }));
        let press = |arrows: &[VIRTUAL_KEY]| {
            let with = [VK_LCONTROL, VK_LWIN, VK_LSHIFT];
            let down = with.iter().map(|k| (*k, false));
            let all: Vec<_> = down.chain(arrows.iter().flat_map(|k| [(*k, false), (*k, true)])).chain(with.iter().rev().map(|k| (*k, true))).collect();
            for (k, up) in all {
                let mut flags = if up { KEYEVENTF_KEYUP } else { Default::default() };
                if matches!(k, VK_LEFT | VK_RIGHT | VK_LWIN) {
                    flags |= KEYEVENTF_EXTENDEDKEY;
                }
                let i = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: k, dwFlags: flags, ..Default::default() } } };
                assert_eq!(unsafe { SendInput(&[i], size_of::<INPUT>() as i32) }, 1);
                std::thread::sleep(Duration::from_millis(15));
            }
        };
        let front = wins::foreground();
        let at = |s: &mut Spaces, by: usize| {
            assert!(matches!(said.recv_timeout(Duration::from_secs(5)), Ok(Said::Placed(true))));
            // Whatever else is said belongs to the same presses.
            std::thread::sleep(Duration::from_millis(700));
            while let Ok(x) = said.try_recv() {
                assert!(matches!(x, Said::Placed(true)), "{x:?}");
            }
            let mut want = before.clone();
            smooth_core::layout::move_item(&mut want, shown, shown + by);
            assert_eq!(s.all().unwrap(), (want, shown + by));
        };
        press(&[VK_RIGHT]);
        at(&mut s, 1);
        press(&[VK_LEFT]);
        at(&mut s, 0);
        // Four at once, and as many places further as they come to.
        press(&[VK_RIGHT, VK_RIGHT, VK_LEFT, VK_RIGHT]);
        at(&mut s, 2);
        press(&[VK_LEFT, VK_LEFT]);
        at(&mut s, 0);
        keys::stop();
        let keys: Vec<_> = pressed.try_iter().collect();
        assert!(keys.len() == 8 && keys.iter().all(|k| matches!(k, Key::MoveDesk(_))), "{keys:?}");
        assert_eq!(wins::foreground(), front, "no Start menu, and the same window in front");
    }
    #[test]
    #[ignore = "ends Explorer, with all windows of folders"]
    /// Windows does not always start it again. Do that by hand then, and not from here: whatever it starts later would inherit what
    /// this shell has in its environment.
    fn finds_explorer_again() {
        let shell = || {
            let mut p = 0;
            unsafe { GetWindowThreadProcessId(GetShellWindow(), Some(&mut p)) };
            p
        };
        let mut s = start();
        let (before, was) = (s.all().unwrap().0, shell());
        assert!(was != 0);
        assert!(std::process::Command::new("taskkill").args(["/f", "/pid", &was.to_string()]).status().unwrap().success());
        // Asked all the time while there is nobody, as the bar would.
        let (t, mut errors) = (Instant::now(), Vec::new());
        let after = loop {
            match s.all() {
                Ok(a) => break a,
                Err(e) if t.elapsed() < Duration::from_secs(30) => {
                    if errors.last() != Some(&e.code()) {
                        errors.push(e.code());
                    }
                }
                Err(e) => panic!("still nobody there: {e}"),
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        println!("back after {:?}, meanwhile {errors:x?}", t.elapsed());
        assert!(shell() != was && !errors.is_empty(), "it was gone");
        assert_eq!(after.0, before);
    }
}
