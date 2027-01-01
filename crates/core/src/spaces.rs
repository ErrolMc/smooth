//! Which windows get a virtual desktop of their own, and when they go back to where they came from.
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// A window that has a desktop of its own. This is also what is written down, for the next start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Space {
    pub window: isize,
    /// Windows gives the number of a window that is gone to another one.
    pub pid: u32,
    /// The desktops it came from and that was made for it, as 32 hexadecimal digits.
    pub home: String,
    pub made: String,
    /// What we have called that desktop, or nothing.
    #[serde(default)]
    pub name: String,
}
impl Space {
    /// Its window needs it no more: that one is gone, or somewhere else. The desktop may still be there.
    pub fn empty(&self) -> Space {
        Space { window: 0, pid: 0, ..self.clone() }
    }
    /// Is it still one for a window?
    pub fn taken(&self) -> bool {
        self.window != 0
    }
}

/// What there is to know of a desktop that was made for a window which needs it no more.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rest {
    /// Whether Explorer knows it, and whether the registry does.
    pub there: bool,
    pub written: bool,
    /// Somebody has given it a name.
    pub renamed: bool,
    /// There are windows on it.
    pub used: bool,
    /// Somebody is looking at it.
    pub shown: bool,
    /// There is another one that was not made for a window.
    pub spare: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// Nobody needs it. Away with it.
    Remove,
    /// Not now, maybe later.
    Wait,
    /// It is gone, or it belongs to somebody else now.
    Forget,
}
impl Rest {
    pub fn fate(self) -> Fate {
        match self {
            // Right after signing in Explorer does not know yet what it will have read from the registry a moment later.
            Rest { there: false, written, .. } => {
                if written {
                    Fate::Wait
                } else {
                    Fate::Forget
                }
            }
            Rest { renamed: true, .. } => Fate::Forget,
            Rest { used: false, shown: false, spare: true, .. } => Fate::Remove,
            _ => Fate::Wait,
        }
    }
}

/// What there is to see of a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    /// It fills its screen.
    Large,
    Small,
    /// On a desktop that is not shown, where nobody can tell, or hidden for a look at what is behind all windows.
    Away,
    Gone,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Do {
    Enter(isize, u32),
    Leave(Space),
}

/// How long a window has to stay as it is. A video may flicker on its way into full screen and out of it.
pub const DWELL: Duration = Duration::from_millis(600);

#[derive(Debug, Default)]
pub struct Watch {
    /// Those of the last time are known. Before that, nobody can say what is new.
    ready: bool,
    kept: Vec<Space>,
    /// Somebody is at work on these.
    busy: Vec<isize>,
    /// These could not be moved. Not tried again before they have been small.
    refused: Vec<(isize, u32)>,
    /// Since when a window waits to go one way or the other.
    since: Vec<(isize, Instant)>,
}
impl Watch {
    /// The windows that have one.
    pub fn kept(&self) -> &[Space] {
        &self.kept
    }
    /// Nothing is left to be brought back.
    pub fn done(&self) -> bool {
        self.ready && self.kept.is_empty() && self.busy.is_empty()
    }
    /// What to do now, and when to look again if nothing else happens. `front` is the window in front if it is large and may have
    /// a desktop of its own. Once this is switched off, all go home.
    pub fn look(&mut self, now: Instant, on: bool, front: Option<(isize, u32)>, seen: impl Fn(isize, u32) -> Seen) -> (Vec<Do>, Option<Duration>) {
        if !self.ready {
            return (vec![], None);
        }
        let mut out = vec![];
        let mut wait: Vec<(isize, Instant)> = vec![];
        let waited = |h: isize| self.since.iter().find(|s| s.0 == h).map_or(now, |s| s.1);
        self.refused.retain(|&(h, pid)| matches!(seen(h, pid), Seen::Large | Seen::Away));
        for k in self.kept.iter().filter(|k| !self.busy.contains(&k.window)) {
            let at = match seen(k.window, k.pid) {
                _ if !on => None,
                Seen::Gone => None,
                Seen::Small => Some(waited(k.window)),
                Seen::Large | Seen::Away => continue,
            };
            match at {
                Some(at) if now.saturating_duration_since(at) < DWELL => wait.push((k.window, at)),
                _ => out.push(Do::Leave(k.clone())),
            }
        }
        if let Some((h, pid)) = front.filter(|f| on && !self.busy.contains(&f.0) && !self.refused.contains(f) && !self.kept.iter().any(|k| k.window == f.0)) {
            let at = waited(h);
            if now.saturating_duration_since(at) < DWELL {
                wait.push((h, at));
            } else {
                out.push(Do::Enter(h, pid));
            }
        }
        self.busy.extend(out.iter().map(|d| match d {
            Do::Enter(h, _) => *h,
            Do::Leave(s) => s.window,
        }));
        self.since = wait;
        let next = self.since.iter().map(|s| DWELL.saturating_sub(now.saturating_duration_since(s.1))).min();
        (out, next)
    }
    /// Those that already had a desktop when we came.
    pub fn found(&mut self, kept: Vec<Space>) {
        (self.ready, self.kept) = (true, kept);
    }
    pub fn entered(&mut self, s: Space) {
        self.busy.retain(|h| *h != s.window);
        self.kept.push(s);
    }
    /// `again`: only the moment was wrong.
    pub fn stayed(&mut self, window: isize, pid: u32, again: bool) {
        self.busy.retain(|h| *h != window);
        if !again {
            self.refused.push((window, pid));
        }
    }
    /// Somebody has closed the desktop of this window. It gets no other one before it has been small.
    pub fn parted(&mut self, window: isize, pid: u32) {
        self.left(window);
        self.refused.push((window, pid));
    }
    pub fn left(&mut self, window: isize) {
        self.busy.retain(|h| *h != window);
        self.kept.retain(|k| k.window != window);
    }
}

/// Where a desktop ends up after these steps to the right, or to the left if less than 0. It stops at both ends.
pub fn shifted(from: usize, count: usize, steps: &[isize]) -> usize {
    steps.iter().fold(from, |at, by| at.saturating_add_signed(*by).min(count.saturating_sub(1)))
}

/// Where a window goes that leaves its own desktop, the one at `at`: to where it came from, or else to the nearest one that was
/// not made for another window, first to the left, where it once came from. Nothing if there is none.
pub fn way_back<T: PartialEq>(all: &[T], at: usize, home: &T, own: &[T]) -> Option<usize> {
    let ordinary = |n: &usize| *n != at && all.get(*n).is_some_and(|d| !own.contains(d));
    all.iter().position(|d| d == home).or_else(|| (0..at).rev().find(ordinary)).or_else(|| (at..all.len()).find(ordinary))
}

/// Where the windows go when the desktop at `at` is closed: if it was made for a window, to where that one came from, or else to
/// the nearest one that was not made for another window, and only if there is none, to one that was. Nothing if it is the last.
pub fn heir<T: PartialEq>(all: &[T], at: usize, home: Option<&T>, own: &[T]) -> Option<usize> {
    let desk = all.get(at)?;
    let ordinary = |n: &usize| *n != at && !own.contains(&all[*n]);
    let came_from = home.filter(|h| *h != desk).and_then(|h| all.iter().position(|d| d == h));
    let beside = || at.checked_sub(1).or(Some(at + 1)).filter(|n| *n < all.len());
    came_from.or_else(|| (0..at).rev().find(ordinary)).or_else(|| (at + 1..all.len()).find(ordinary)).or_else(beside)
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: (isize, u32) = (10, 1);
    const B: (isize, u32) = (20, 2);
    fn space((window, pid): (isize, u32)) -> Space {
        Space { window, pid, home: "1".into(), made: "2".into(), name: "App".into() }
    }
    fn ready() -> Watch {
        let mut w = Watch::default();
        w.found(vec![]);
        w
    }
    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }
    /// With this one inside already.
    fn inside() -> Watch {
        let mut w = ready();
        w.found(vec![space(A)]);
        w
    }

    #[test]
    fn a_desktop_stops_at_both_ends() {
        assert_eq!(shifted(1, 4, &[1]), 2);
        assert_eq!(shifted(1, 4, &[1, 1, -1]), 2);
        // Pressed too often at the end, one back is one back.
        assert_eq!(shifted(2, 4, &[1, 1, 1, 1, -1]), 2);
        assert_eq!(shifted(1, 4, &[-1, -1, -1, 1]), 1);
        assert_eq!([shifted(0, 1, &[1]), shifted(0, 0, &[1, -1])], [0, 0]);
    }
    #[test]
    fn those_from_before_there_were_names_are_still_read() {
        let old: Vec<Space> = serde_json::from_str(r#"[{"window":10,"pid":1,"home":"1","made":"2"}]"#).unwrap();
        assert_eq!(old, [Space { name: String::new(), ..space(A) }]);
        assert_eq!(serde_json::from_str::<Space>(&serde_json::to_string(&space(A)).unwrap()).unwrap(), space(A));
    }
    #[test]
    fn goes_back_to_an_ordinary_desktop() {
        // The numbers are desktops, and those from 10 on were made for a window each.
        let back = |all: &[u8], at: usize, home: u8| way_back(all, at, &home, &[10, 11, 12]).map(|n| all[n]);
        assert_eq!(back(&[1, 2, 10, 3], 2, 2), Some(2));
        assert_eq!(back(&[2, 1, 10, 3], 2, 2), Some(2), "wherever it is now");
        assert_eq!(back(&[1, 11, 10, 3], 2, 11), Some(11), "it did come from there");
        // From here on the one it came from is gone.
        assert_eq!(back(&[1, 2, 11, 10, 3], 3, 9), Some(2), "past the one of another window");
        assert_eq!(back(&[11, 10, 12, 3], 1, 9), Some(3), "nothing to the left");
        assert_eq!(back(&[11, 10, 12], 1, 9), None);
        assert_eq!(back(&[10], 0, 9), None);
        assert_eq!(back(&[], 0, 9), None);
    }
    #[test]
    fn a_closed_desktop_leaves_its_windows_to_an_ordinary_one() {
        // Those from 10 on were made for a window.
        let to = |all: &[i32], at: usize, home: Option<i32>| heir(all, at, home.as_ref(), &[10, 11, 12]).map(|n| all[n]);
        assert_eq!(to(&[1, 2, 3], 1, None), Some(1), "to the left, as Windows does it");
        assert_eq!(to(&[1, 2, 3], 0, None), Some(2));
        assert_eq!(to(&[1, 10, 2], 2, None), Some(1), "past the one of a window");
        assert_eq!(to(&[1, 2, 10, 3], 2, Some(3)), Some(3), "where it came from");
        assert_eq!(to(&[1, 2, 10, 3], 2, Some(9)), Some(2), "that one is gone");
        assert_eq!(to(&[10, 2, 11], 1, None), Some(10), "there is no other one");
        assert_eq!(to(&[2, 11], 0, None), Some(11));
        assert_eq!((to(&[1], 0, None), to(&[1], 5, None), to(&[], 0, None)), (None, None, None));
    }
    #[test]
    fn a_window_whose_desktop_was_closed_gets_no_other_one_at_once() {
        let (mut w, t) = (inside(), Instant::now());
        w.parted(10, 1);
        assert!(w.done());
        for n in 0..4 {
            assert_eq!(w.look(t + DWELL * 2 * n, true, Some(A), |_, _| Seen::Large), (vec![], None));
        }
        w.look(t + ms(9000), true, None, |_, _| Seen::Small);
        assert_eq!(w.look(t + ms(9100), true, Some(A), |_, _| Seen::Large).1, Some(DWELL), "but once it has been small");
    }
    #[test]
    fn enters_once_it_has_stayed_large() {
        let (mut w, t) = (ready(), Instant::now());
        assert_eq!(w.look(t, true, Some(A), |_, _| Seen::Large), (vec![], Some(DWELL)));
        assert_eq!(w.look(t + ms(400), true, Some(A), |_, _| Seen::Large), (vec![], Some(ms(200))));
        assert_eq!(w.look(t + ms(600), true, Some(A), |_, _| Seen::Large), (vec![Do::Enter(10, 1)], None));
        // Not a second time while it is on its way, nor once it is there.
        assert_eq!(w.look(t + ms(5000), true, Some(A), |_, _| Seen::Large), (vec![], None));
        w.entered(space(A));
        assert_eq!(w.look(t + ms(9000), true, Some(A), |_, _| Seen::Large), (vec![], None));
        assert!(!w.done());
    }
    #[test]
    fn a_flicker_moves_nothing() {
        let (mut w, t) = (ready(), Instant::now());
        for n in 0..20 {
            let front = (n % 2 == 0).then_some(A);
            assert_eq!(w.look(t + ms(n * 500), true, front, |_, _| Seen::Large).0, []);
        }
        // Another window in between starts anew as well.
        let (mut w, t) = (ready(), Instant::now());
        w.look(t, true, Some(A), |_, _| Seen::Large);
        w.look(t + ms(500), true, Some(B), |_, _| Seen::Large);
        assert_eq!(w.look(t + ms(700), true, Some(A), |_, _| Seen::Large), (vec![], Some(DWELL)));
    }
    #[test]
    fn goes_home_once_it_has_stayed_small_or_at_once_when_closed() {
        let (mut w, t) = (inside(), Instant::now());
        assert_eq!(w.look(t, true, None, |_, _| Seen::Small), (vec![], Some(DWELL)));
        assert_eq!(w.look(t + ms(300), true, None, |_, _| Seen::Large), (vec![], None));
        assert_eq!(w.look(t + ms(700), true, None, |_, _| Seen::Small), (vec![], Some(DWELL)));
        assert_eq!(w.look(t + ms(1300), true, None, |_, _| Seen::Small).0, [Do::Leave(space(A))]);
        w.left(10);
        assert!(w.done());
        assert_eq!(inside().look(t, true, None, |_, _| Seen::Gone).0, [Do::Leave(space(A))]);
    }
    #[test]
    fn stays_while_another_desktop_is_shown() {
        let (mut w, t) = (inside(), Instant::now());
        for n in 0..5 {
            assert_eq!(w.look(t + ms(n * 1000), true, None, |_, _| Seen::Away), (vec![], None));
        }
    }
    #[test]
    fn what_cannot_be_moved_is_left_alone_until_it_was_small() {
        let (mut w, t) = (ready(), Instant::now());
        w.look(t, true, Some(A), |_, _| Seen::Large);
        assert_eq!(w.look(t + DWELL, true, Some(A), |_, _| Seen::Large).0.len(), 1);
        w.stayed(10, 1, false);
        for n in 1..5 {
            assert_eq!(w.look(t + DWELL * 2 * n, true, Some(A), |_, _| Seen::Large), (vec![], None));
        }
        w.look(t + ms(9000), true, None, |_, _| Seen::Small);
        assert_eq!(w.look(t + ms(9100), true, Some(A), |_, _| Seen::Large).1, Some(DWELL));
        assert!(w.done(), "nothing to bring back");
    }
    #[test]
    fn after_a_wrong_moment_it_waits_anew() {
        let (mut w, t) = (ready(), Instant::now());
        w.look(t, true, Some(A), |_, _| Seen::Large);
        w.look(t + DWELL, true, Some(A), |_, _| Seen::Large);
        w.stayed(10, 1, true);
        assert_eq!(w.look(t + DWELL * 2, true, Some(A), |_, _| Seen::Large), (vec![], Some(DWELL)));
        assert_eq!(w.look(t + DWELL * 3, true, Some(A), |_, _| Seen::Large).0, [Do::Enter(10, 1)]);
    }
    #[test]
    fn switched_off_all_go_home() {
        let (mut w, t) = (inside(), Instant::now());
        assert_eq!(w.look(t, false, Some(B), |_, _| Seen::Large).0, [Do::Leave(space(A))]);
        // One that was still on its way comes back as soon as it is there.
        let mut w = ready();
        w.look(t, true, Some(A), |_, _| Seen::Large);
        w.look(t + DWELL, true, Some(A), |_, _| Seen::Large);
        assert_eq!(w.look(t + ms(700), false, Some(A), |_, _| Seen::Large).0, []);
        assert!(!w.done());
        w.entered(space(A));
        assert_eq!(w.look(t + ms(800), false, Some(A), |_, _| Seen::Large).0, [Do::Leave(space(A))]);
    }
    #[test]
    fn nothing_before_those_of_the_last_time_are_known() {
        let (mut w, t) = (Watch::default(), Instant::now());
        for n in 0..3 {
            assert_eq!(w.look(t + DWELL * n, true, Some(A), |_, _| Seen::Large), (vec![], None));
        }
        w.found(vec![space(A)]);
        assert_eq!(w.look(t + DWELL * 9, true, Some(A), |_, _| Seen::Large), (vec![], None), "it already has one");
    }
    #[test]
    fn a_number_that_was_given_away_is_another_window() {
        let mut w = inside();
        let seen = |_, pid| if pid == 1 { Seen::Gone } else { Seen::Large };
        assert_eq!(w.look(Instant::now(), true, Some((10, 7)), seen).0, [Do::Leave(space(A))]);
    }

    #[test]
    fn a_desktop_nobody_needs_goes_as_soon_as_it_can() {
        let empty = Rest { there: true, written: true, spare: true, ..Default::default() };
        assert_eq!(empty.fate(), Fate::Remove);
        assert_eq!(Rest { used: true, ..empty }.fate(), Fate::Wait, "another window was left on it");
        assert_eq!(Rest { shown: true, ..empty }.fate(), Fate::Wait, "nobody is sent away from where they are");
        assert_eq!(Rest { spare: false, ..empty }.fate(), Fate::Wait, "one has to be there for all the others");
        assert_eq!(Rest { renamed: true, ..empty }.fate(), Fate::Forget, "somebody has made it their own");
        // After signing in the registry knows more than Explorer. Whoever believed that one left all of them behind for good.
        assert_eq!(Rest { there: false, ..empty }.fate(), Fate::Wait);
        assert_eq!(Rest { there: false, written: false, ..empty }.fate(), Fate::Forget);
    }
}
