//! The overview of the virtual desktops: a row of them on top, and below it the windows of the one that is looked at. Which
//! one that is has nothing to do with what Windows shows, or every look would move the real desktops.
use crate::{rect, Rect};

/// How far the row is from the top of the screen, and the room inside its edges.
const TOP: f32 = 20.0;
const PAD: f32 = 8.0;
const GAP: f32 = 6.0;
/// Between a small picture and its name, and how high that is.
const NAME_GAP: f32 = 8.0;
const NAME: f32 = 22.0;
const UNDER: f32 = 6.0;
/// The small picture of a desktop is this wide if there is room for all.
const SMALL: f32 = 176.0;
const ADD: f32 = 60.0;
/// What stays free at both sides of the row and of the windows.
const SIDE: f32 = 80.0;

/// Between two windows, between the row and the windows, and from there to the bottom.
const APART: f32 = 44.0;
const ABOVE: f32 = 40.0;
const BELOW: f32 = 90.0;
/// The name of a window is so far below it, and so high.
pub const LABEL_GAP: f32 = 12.0;
pub const LABEL: f32 = 32.0;
/// From the name of a window to the row below it.
const ROWS: f32 = 24.0;
/// No window gets larger than this part of itself, or it would look like the real one.
const MOST: f32 = 0.64;

/// The desktops side by side.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub plate: Rect,
    /// A button for each, with its picture and the name below that.
    pub desks: Vec<Rect>,
    pub add: Rect,
    /// The size of a picture.
    pub small: (f32, f32),
}
impl Row {
    pub fn picture(&self, button: Rect) -> Rect {
        rect(button.x + PAD, button.y + PAD, self.small.0, self.small.1)
    }
    pub fn name(&self, button: Rect) -> Rect {
        rect(button.x + PAD, button.bottom() - UNDER - NAME, self.small.0, NAME)
    }
}
/// The row for `n` desktops of a screen of this size.
pub fn row(n: usize, (w, h): (f32, f32)) -> Row {
    let count = n as f32;
    let around = 2.0 * PAD + ADD + GAP * count;
    let room = (w - SIDE - around).max(0.0) / count.max(1.0) - 2.0 * PAD;
    // An upright screen has upright pictures. They may take no more of its height than those of a wide one.
    let wide = room.clamp(8.0, SMALL).min(SMALL * 0.7 * w / h.max(1.0));
    let small = (wide.round(), (wide * h / w.max(1.0)).round());
    let button = (small.0 + 2.0 * PAD, PAD + small.1 + NAME_GAP + NAME + UNDER);
    let all = around + button.0 * count;
    let plate = rect(((w - all) / 2.0).round(), TOP, all, button.1 + 2.0 * PAD);
    let place = |i: usize, w| rect(plate.x + PAD + i as f32 * (button.0 + GAP), plate.y + PAD, w, button.1);
    Row { plate, desks: (0..n).map(|i| place(i, button.0)).collect(), add: place(n, ADD), small }
}

/// Where a window is on the small picture of its desktop. Nothing if none of it is on that screen.
pub fn on_picture(window: Rect, screen: (f32, f32), picture: Rect) -> Option<Rect> {
    let k = picture.w / screen.0.max(1.0);
    let (x, y) = (window.x.max(0.0), window.y.max(0.0));
    let seen = rect(x, y, window.right().min(screen.0) - x, window.bottom().min(screen.1) - y);
    (seen.w * k >= 2.0 && seen.h * k >= 2.0).then(|| seen.scale(k).offset(picture.x, picture.y))
}

/// Put `widths` into so many rows, in order, so that the longest one is as short as it can be. Says where each row begins.
fn split(widths: &[f32], rows: usize) -> Vec<usize> {
    let n = widths.len();
    let sum: Vec<f32> = std::iter::once(0.0).chain(widths.iter().scan(0.0, |s, w| Some(*s + *w).inspect(|t| *s = *t))).collect();
    let long = |from: usize, to: usize| sum[to] - sum[from] + APART * (to - from - 1) as f32;
    // The best for the first `i` of them in `r` rows, and where the last of these begins.
    let mut best: Vec<Vec<(f32, usize)>> = vec![(0..=n).map(|i| if i == 0 { (0.0, 0) } else { (long(0, i), 0) }).collect()];
    for r in 1..rows {
        let before = &best[r - 1];
        let next = (0..=n).map(|i| if i <= r { (f32::MAX, 0) } else { (r..i).map(|k| (before[k].0.max(long(k, i)), k)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or((f32::MAX, 0)) }).collect();
        best.push(next);
    }
    let (mut starts, mut end) = (vec![], n);
    for r in best.iter().rev() {
        end = r[end].1;
        starts.push(end);
    }
    starts.reverse();
    starts
}

/// The places for windows of these sizes, side by side and none over another, as large as they can be. `top`: where the row of
/// the desktops ends.
pub fn windows(sizes: &[(f32, f32)], (w, h): (f32, f32), top: f32) -> Vec<Rect> {
    let n = sizes.len();
    if n == 0 {
        return vec![];
    }
    let sizes: Vec<(f32, f32)> = sizes.iter().map(|s| (s.0.max(1.0), s.1.max(1.0))).collect();
    let room = rect(SIDE, top + ABOVE, (w - 2.0 * SIDE).max(1.0), (h - BELOW - top - ABOVE).max(1.0));
    let widths: Vec<f32> = sizes.iter().map(|s| s.0).collect();
    let tallest = |v: &[(f32, f32)]| v.iter().map(|s| s.1).fold(0.0, f32::max);
    let mut best: Option<(f32, Vec<usize>)> = None;
    for rows in 1..=n.min(12) {
        let starts = split(&widths, rows);
        let ends = starts.iter().skip(1).copied().chain([n]);
        let mut k = MOST;
        let mut high = 0.0;
        for (from, to) in starts.iter().copied().zip(ends) {
            let between = APART * (to - from - 1) as f32;
            k = k.min((room.w - between) / widths[from..to].iter().sum::<f32>());
            high += tallest(&sizes[from..to]);
        }
        let k = k.min((room.h - (LABEL_GAP + LABEL + ROWS) * (rows - 1) as f32) / high);
        // One row more has to be worth it.
        if best.as_ref().is_none_or(|b| k > b.0 * 1.02) {
            best = Some((k, starts));
        }
    }
    let Some((k, starts)) = best else { return vec![] };
    let k = k.max(0.01);
    let ends: Vec<usize> = starts.iter().skip(1).copied().chain([n]).collect();
    let rows: Vec<&[(f32, f32)]> = starts.iter().zip(&ends).map(|(from, to)| &sizes[*from..*to]).collect();
    let between = LABEL_GAP + LABEL + ROWS;
    let all = rows.iter().map(|r| tallest(r) * k).sum::<f32>() + between * (rows.len() - 1) as f32;
    let mut y = room.cy() - all / 2.0;
    let mut out = Vec::with_capacity(n);
    for r in rows {
        let high = tallest(r) * k;
        let wide = r.iter().map(|s| s.0 * k).sum::<f32>() + APART * (r.len() - 1) as f32;
        let mut x = room.cx() - wide / 2.0;
        for s in r {
            let (sw, sh) = (s.0 * k, s.1 * k);
            out.push(rect(x, y + (high - sh) / 2.0, sw, sh));
            x += sw + APART;
        }
        y += high + between;
    }
    out
}
/// The most room there is for the name of a window at this place.
pub fn label(window: Rect, wide: f32) -> Rect {
    let w = wide.min(window.w + APART - 10.0).max(LABEL);
    rect(window.cx() - w / 2.0, window.bottom() + LABEL_GAP, w, LABEL)
}
/// The place in the row for a desktop that is held with its middle at `x`: the nearest one, so the ends can be reached too.
pub fn nearest(middles: &[f32], x: f32) -> usize {
    let far = |i: &usize| (middles[*i] - x).abs();
    (0..middles.len()).min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(0)
}
/// Where the picture of a window is that hangs on the pointer. It gets smaller on its way up to the row, which ends at `top`, or
/// it would hide all of the desktops. `grip`: which part of it is held, from 0 to 1. `small`: how large it is up there, as a part
/// of what it was.
pub fn carried(picture: Rect, grip: (f32, f32), at: (f32, f32), top: f32, small: f32) -> Rect {
    let from = picture.y + grip.1 * picture.h;
    let way = if from > top { ((from - at.1) / (from - top)).clamp(0.0, 1.0) } else { 1.0 };
    let k = 1.0 + (small.min(1.0) - 1.0) * way;
    let (w, h) = (picture.w * k, picture.h * k);
    rect(at.0 - grip.0 * w, at.1 - grip.1 * h, w, h)
}
/// The order windows stand in: as on the desktop, from left to right. Those in the same place stay in the order they came to be.
pub fn order(windows: &mut [(isize, Rect)]) {
    windows.sort_by(|a, b| a.1.cx().total_cmp(&b.1.cx()).then(a.0.cmp(&b.0)));
}

/// What is looked at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overview {
    /// All desktops from left to right, and the one that Windows shows.
    desks: Vec<String>,
    shown: usize,
    viewed: usize,
    /// The window that Enter would go to.
    pub chosen: Option<isize>,
    /// One was ordered, and will be looked at when it is there.
    ordered: bool,
    /// Those that are being closed, and where their windows go.
    closing: Vec<(String, String)>,
}
/// What has become of the desktops.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Told {
    /// Windows shows another one than before.
    pub switched: bool,
    /// Another one is looked at.
    pub other: bool,
}
impl Overview {
    pub fn new(desks: Vec<String>, shown: usize) -> Overview {
        let shown = shown.min(desks.len().saturating_sub(1));
        Overview { desks, shown, viewed: shown, chosen: None, ordered: false, closing: vec![] }
    }
    pub fn viewed(&self) -> usize {
        self.viewed
    }
    /// The one that is looked at, as Windows calls it.
    pub fn desk(&self) -> Option<&String> {
        self.desks.get(self.viewed)
    }
    /// Is the one that is looked at the one that Windows shows?
    pub fn at_home(&self) -> bool {
        self.viewed == self.shown
    }
    /// Look at this one. Whether that is news.
    pub fn view(&mut self, n: usize) -> bool {
        if n >= self.desks.len() || n == self.viewed {
            return false;
        }
        (self.viewed, self.chosen, self.ordered) = (n, None, false);
        true
    }
    /// So many further to the right. It stops at both ends.
    pub fn step(&mut self, by: isize) -> bool {
        self.view(self.viewed.saturating_add_signed(by).min(self.desks.len().saturating_sub(1)))
    }
    /// Another desktop is on its way, or will not come after all.
    pub fn order(&mut self, on: bool) {
        self.ordered = on;
    }
    /// This one is being closed, and its windows go to the other one.
    pub fn close(&mut self, desk: String, to: String) {
        self.stays(&desk);
        self.closing.push((desk, to));
    }
    /// It could not be closed after all.
    pub fn stays(&mut self, desk: &str) {
        self.closing.retain(|c| c.0 != desk);
    }
    /// Where the windows of a desktop that is not there any more have gone.
    pub fn moved<'a>(&'a self, desk: &str, desks: &[String]) -> Option<&'a String> {
        let next = |d: &str| self.closing.iter().find(|c| c.0 == d).map(|c| &c.1);
        // That one may have been closed right after.
        std::iter::successors(next(desk), |d| next(d)).take(self.closing.len()).find(|d| desks.contains(d))
    }
    /// Windows says which desktops there are now.
    pub fn told(&mut self, desks: Vec<String>, shown: usize) -> Told {
        let shown = shown.min(desks.len().saturating_sub(1));
        let (was, looked) = (self.desks.get(self.shown).cloned(), self.desk().cloned());
        let switched = desks.get(shown) != was.as_ref();
        let new = desks.iter().rposition(|d| !self.desks.contains(d)).filter(|_| self.ordered);
        let before = self.viewed;
        // Windows had to go somewhere, and nobody has asked it to.
        let closed = was.as_ref().is_some_and(|w| !desks.contains(w) && self.closing.iter().any(|c| c.0 == *w));
        let at = |d: &String| desks.iter().position(|x| x == d);
        let heir = || looked.as_ref().and_then(|l| at(l).or_else(|| at(self.moved(l, &desks)?)));
        self.viewed = if let Some(n) = new {
            self.ordered = false;
            n
        } else if let Some(n) = closed.then(heir).flatten() {
            n
        } else if switched {
            // Whoever swipes looks where they go.
            shown
        } else {
            // The one that is gone gives its windows to its neighbour on the left.
            heir().unwrap_or(before.saturating_sub(1)).min(desks.len().saturating_sub(1))
        };
        self.closing.retain(|c| desks.contains(&c.0));
        (self.desks, self.shown) = (desks, shown);
        let other = self.desk() != looked.as_ref();
        if other {
            self.chosen = None;
        }
        Told { switched, other }
    }
    /// Choose the next window of these, or the one before; the first or the last one if none is chosen yet.
    pub fn choose(&mut self, by: isize, windows: &[isize]) {
        let n = windows.len() as isize;
        let at = self.chosen.and_then(|c| windows.iter().position(|w| *w == c)).map(|i| i as isize);
        let next = match at {
            Some(i) => (i + by).rem_euclid(n.max(1)),
            None if by < 0 => n - 1,
            None => 0,
        };
        self.chosen = windows.get(next.max(0) as usize).copied();
    }
    /// A window that is gone cannot stay chosen.
    pub fn keep(&mut self, windows: &[isize]) {
        self.chosen = self.chosen.filter(|c| windows.contains(c));
    }
}

/// Where a window is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Home {
    /// Nobody has said yet.
    #[default]
    Unknown,
    /// On all desktops.
    Everywhere,
    On(String),
}
/// `told`: the desktop that Windows has named, which is none of `desks` for a window that is on all of them. As long as it
/// has named none, all that is known is whether the window is on the one that is `shown`, or `elsewhere`.
pub fn home(told: Option<&str>, elsewhere: bool, desks: &[String], shown: usize) -> Home {
    match (told, desks.get(shown)) {
        (Some(t), _) if desks.iter().any(|d| d == t) => Home::On(t.into()),
        (_, _) if elsewhere => Home::Unknown,
        (Some(_), _) => Home::Everywhere,
        (None, Some(d)) => Home::On(d.clone()),
        (None, None) => Home::Unknown,
    }
}

/// The same desktop is written in two ways: `{05188328-7993-…}` by Windows, and only the digits by us.
pub fn same_desk(a: &str, b: &str) -> bool {
    let digits = |s: &str| s.bytes().filter(u8::is_ascii_hexdigit).map(|b| b.to_ascii_lowercase()).collect::<Vec<_>>();
    digits(a) == digits(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The one of the drawing, that of the user it was made for, a small one and an upright one.
    const SCREENS: [(f32, f32); 5] = [(1440.0, 900.0), (1706.7, 1066.7), (1366.0, 768.0), (3840.0, 1080.0), (1080.0, 1920.0)];

    fn apart(places: &[Rect]) -> bool {
        // With their names below them.
        let all: Vec<Rect> = places.iter().map(|r| rect(r.x, r.y, r.w, r.h + LABEL_GAP + LABEL)).collect();
        let over = |a: &Rect, b: &Rect| a.x < b.right() - 0.1 && b.x < a.right() - 0.1 && a.y < b.bottom() - 0.1 && b.y < a.bottom() - 0.1;
        all.iter().enumerate().all(|(i, a)| all[i + 1..].iter().all(|b| !over(a, b)))
    }
    fn inside(places: &[Rect], (w, h): (f32, f32), top: f32) -> bool {
        places.iter().all(|r| r.x >= 0.0 && r.right() <= w && r.y >= top && r.bottom() + LABEL_GAP + LABEL <= h)
    }
    fn names(all: &str) -> Vec<String> {
        all.chars().map(|c| c.to_string()).collect()
    }

    #[test]
    fn the_row_is_that_of_the_drawing() {
        let r = row(4, SCREENS[0]);
        assert_eq!((r.plate.y, r.plate.h, r.small), (20.0, 170.0, (176.0, 110.0)));
        assert_eq!(r.plate.cx(), 720.0);
        assert_eq!(r.picture(r.desks[0]), rect(r.plate.x + 16.0, 36.0, 176.0, 110.0));
        assert_eq!(r.name(r.desks[0]).y, 36.0 + 110.0 + 8.0);
        assert_eq!(r.add.right() + 8.0, r.plate.right());
    }
    #[test]
    fn any_number_of_desktops_fits_into_the_row() {
        for screen in SCREENS {
            for n in 0..30 {
                let r = row(n, screen);
                assert_eq!(r.desks.len(), n);
                assert!(r.plate.x >= 0.0 && r.plate.right() <= screen.0, "{n} on {screen:?}: {:?}", r.plate);
                assert!(r.plate.bottom() < screen.1 * 0.3, "{n} on {screen:?}: {:?}", r.plate);
                assert!(r.desks.windows(2).all(|d| d[0].right() < d[1].x) && r.desks.last().is_none_or(|d| d.right() < r.add.x));
            }
        }
    }
    #[test]
    fn a_window_stands_on_the_small_picture_where_it_really_is() {
        let picture = rect(100.0, 36.0, 144.0, 90.0);
        let at = |r| on_picture(r, SCREENS[0], picture);
        assert_eq!(at(rect(0.0, 0.0, 1440.0, 900.0)), Some(picture));
        assert_eq!(at(rect(720.0, 450.0, 200.0, 100.0)), Some(rect(172.0, 81.0, 20.0, 10.0)));
        assert_eq!(at(rect(-720.0, 0.0, 1440.0, 900.0)), Some(rect(100.0, 36.0, 72.0, 90.0)), "only what can be seen of it");
        assert_eq!(at(rect(1500.0, 0.0, 300.0, 300.0)), None);
        assert_eq!(at(rect(-32000.0, -32000.0, 160.0, 28.0)), None);
    }

    #[test]
    fn nothing_to_show() {
        assert!(windows(&[], SCREENS[0], 190.0).is_empty());
    }
    #[test]
    fn one_window_stands_in_the_middle() {
        let r = windows(&[(1000.0, 600.0)], SCREENS[0], 190.0)[0];
        assert_eq!((r.cx(), r.cy()), (720.0, 520.0), "as in the drawing");
        assert!((r.w - 640.0).abs() < 0.1 && (r.h - 384.0).abs() < 0.1, "never larger than that: {r:?}");
        // One that fills the screen has to fit between the row and its name.
        let r = windows(&[(1440.0, 900.0)], SCREENS[0], 190.0)[0];
        assert!((r.h - 576.0).abs() < 1.0 && r.y >= 190.0, "{r:?}");
    }
    #[test]
    fn a_few_stand_in_one_row() {
        let all = windows(&[(900.0, 600.0), (700.0, 500.0), (600.0, 700.0)], SCREENS[0], 190.0);
        assert!(all.iter().all(|r| (r.cy() - 520.0).abs() < 0.1), "{all:?}");
        assert!((all[1].x - all[0].right() - 44.0).abs() < 0.1);
        assert!((all[0].w / all[1].w - 9.0 / 7.0).abs() < 0.01, "all are made smaller by as much");
    }
    #[test]
    fn a_tall_window_fits_too() {
        for screen in SCREENS {
            let all = windows(&[(400.0, 2000.0), (900.0, 500.0)], screen, 190.0);
            assert!(inside(&all, screen, 190.0) && apart(&all), "{screen:?}: {all:?}");
            assert!((all[0].h / all[0].w - 5.0).abs() < 0.01, "and keeps its shape");
        }
    }
    #[test]
    fn twenty_windows_and_more() {
        for screen in SCREENS {
            let top = row(5, screen).plate.bottom();
            for n in 1..=60 {
                let sizes: Vec<_> = (0..n).map(|i| (500.0 + (i * 137 % 900) as f32, 350.0 + (i * 211 % 600) as f32)).collect();
                let all = windows(&sizes, screen, top);
                assert_eq!(all.len(), n);
                assert!(inside(&all, screen, top), "{n} on {screen:?}: {all:?}");
                assert!(apart(&all), "{n} on {screen:?}");
                assert!(all.iter().all(|r| r.w > 20.0 && r.h > 12.0), "{n} on {screen:?} can still be told apart: {all:?}");
            }
            let twenty = windows(&[(1500.0, 950.0); 20], screen, top);
            assert!(twenty[0].w > 130.0, "{screen:?}: {}", twenty[0].w);
        }
    }
    #[test]
    fn rows_are_as_even_as_they_can_be() {
        assert_eq!(split(&[100.0; 4], 2), [0, 2]);
        assert_eq!(split(&[100.0; 5], 2).len(), 2);
        assert_eq!(split(&[900.0, 100.0, 100.0, 100.0], 2), [0, 1]);
        assert_eq!(split(&[100.0; 3], 3), [0, 1, 2]);
        assert_eq!(split(&[100.0], 1), [0]);
    }
    #[test]
    fn a_name_stays_with_its_window() {
        let w = rect(100.0, 100.0, 300.0, 200.0);
        assert_eq!(label(w, 120.0), rect(190.0, 312.0, 120.0, 32.0));
        assert!(label(w, 900.0).w < 300.0 + APART, "and does not reach the next one");
    }
    #[test]
    fn windows_stand_as_on_the_desktop() {
        let mut all = [(3, rect(900.0, 0.0, 100.0, 100.0)), (2, rect(0.0, 0.0, 1440.0, 900.0)), (1, rect(0.0, 0.0, 1440.0, 900.0)), (4, rect(0.0, 0.0, 300.0, 100.0))];
        order(&mut all);
        assert_eq!(all.map(|w| w.0), [4, 1, 2, 3]);
    }

    #[test]
    fn looking_around_moves_nothing() {
        let mut o = Overview::new(names("abc"), 1);
        assert!(o.at_home() && o.viewed() == 1);
        assert!(o.step(1) && !o.step(1), "it stops at the end");
        assert_eq!((o.viewed(), o.at_home()), (2, false));
        assert!(o.step(-5) && o.viewed() == 0);
        assert!(!o.view(0) && !o.view(3));
        // Windows tells the same again, or only another name.
        assert_eq!(o.told(names("abc"), 1), Told::default());
        assert_eq!(o.viewed(), 0);
    }
    #[test]
    fn a_swipe_takes_the_view_along() {
        let mut o = Overview::new(names("abcd"), 1);
        assert_eq!(o.told(names("abcd"), 2), Told { switched: true, other: true });
        assert_eq!((o.viewed(), o.at_home()), (2, true));
        // From wherever one has looked.
        o.view(0);
        o.told(names("abcd"), 3);
        assert_eq!(o.viewed(), 3);
        // To the one that was looked at already.
        o.view(2);
        assert_eq!(o.told(names("abcd"), 2), Told { switched: true, other: false });
    }
    #[test]
    fn a_desktop_can_go_while_it_is_looked_at() {
        let mut o = Overview::new(names("abcd"), 0);
        o.view(2);
        o.chosen = Some(7);
        assert_eq!(o.told(names("abd"), 0), Told { switched: false, other: true });
        assert_eq!((o.viewed(), o.chosen), (1, None), "its windows are on that one now");
        // Another one goes: still the same is looked at.
        assert_eq!(o.told(names("bd"), 0), Told { switched: true, other: false });
        assert_eq!(o.desk().map(String::as_str), Some("b"));
        o.told(vec![], 0);
        assert!(!o.step(1) && o.viewed() == 0 && o.desk().is_none(), "nonsense does no harm");
        o.told(names("x"), 9);
        assert!(o.at_home() && o.viewed() == 0);
    }
    #[test]
    fn whoever_closes_a_desktop_goes_on_looking_where_its_windows_are() {
        let close = |shown: usize, viewed: usize, desk: &str, to: &str| {
            let mut o = Overview::new(names("abcd"), shown);
            o.view(viewed);
            o.close(desk.into(), to.into());
            o
        };
        let look = |o: &Overview| o.desk().cloned().unwrap_or_default();
        // The one that is looked at: not simply the next one, but the one with its windows.
        let mut o = close(0, 3, "d", "b");
        assert_eq!(o.moved("d", &names("abc")), Some(&"b".to_string()));
        assert_eq!((o.told(names("abc"), 0).switched, look(&o).as_str()), (false, "b"));
        assert_eq!(o.moved("d", &names("abc")), None, "that is over");
        // Another one, which Windows shows: it has to go elsewhere, but whoever looks does not.
        let mut o = close(0, 2, "a", "b");
        assert_eq!((o.told(names("bcd"), 0).switched, look(&o).as_str()), (true, "c"));
        assert!(!o.at_home());
        // The one that is both.
        let mut o = close(1, 1, "b", "a");
        assert_eq!((o.told(names("acd"), 0).switched, look(&o).as_str(), o.at_home()), (true, "a", true));
        // Two at once, one after the other.
        let mut o = close(0, 3, "d", "c");
        o.close("c".into(), "b".into());
        assert_eq!((o.told(names("ab"), 0).other, look(&o).as_str()), (true, "b"));
        // It did not work, and then somebody swipes.
        let mut o = close(0, 3, "a", "b");
        o.stays("a");
        o.told(names("abcd"), 1);
        assert_eq!(look(&o), "b");
        // Two that point at each other are no reason to look for ever.
        let mut o = close(0, 3, "d", "c");
        o.close("c".into(), "d".into());
        assert_eq!(o.moved("d", &names("ab")), None);
    }
    #[test]
    fn desktops_in_another_order() {
        let mut o = Overview::new(names("abc"), 0);
        o.view(2);
        assert_eq!(o.told(names("cab"), 1), Told::default());
        assert_eq!((o.viewed(), o.at_home()), (0, false));
    }
    #[test]
    fn a_new_desktop_is_looked_at_only_by_whoever_ordered_it() {
        let mut o = Overview::new(names("ab"), 0);
        o.told(names("abc"), 0);
        assert_eq!(o.viewed(), 0, "somebody else has made that one");
        o.order(true);
        assert_eq!(o.told(names("abcd"), 0), Told { switched: false, other: true });
        assert_eq!(o.viewed(), 3);
        o.told(names("abcde"), 0);
        assert_eq!(o.viewed(), 3, "once");
    }
    #[test]
    fn windows_are_chosen_one_after_the_other() {
        let mut o = Overview::new(names("ab"), 0);
        o.choose(1, &[]);
        assert_eq!(o.chosen, None);
        let go = |by, o: &mut Overview| {
            o.choose(by, &[10, 20, 30]);
            o.chosen
        };
        assert_eq!([1, 1, 1, 1].map(|b| go(b, &mut o)), [Some(10), Some(20), Some(30), Some(10)]);
        assert_eq!(go(-1, &mut o), Some(30));
        o.keep(&[10, 20]);
        assert_eq!(o.chosen, None);
        assert_eq!(go(-1, &mut o), Some(30), "from the end");
        o.view(1);
        assert_eq!(o.chosen, None, "each desktop begins anew");
    }
    #[test]
    fn a_window_is_where_windows_says() {
        let desks = names("abc");
        let at = |told, elsewhere| home(told, elsewhere, &desks, 1);
        assert_eq!(at(None, false), Home::On("b".into()), "it can be seen, so it is here");
        assert_eq!(at(None, true), Home::Unknown);
        assert_eq!(at(Some("c"), true), Home::On("c".into()));
        assert_eq!(at(Some("a"), false), Home::On("a".into()), "in the middle of a switch both can be seen");
        assert_eq!(at(Some("pinned"), false), Home::Everywhere);
        assert_eq!(at(Some("gone"), true), Home::Unknown, "its desktop was closed a moment ago");
        assert_eq!(home(None, false, &[], 0), Home::Unknown);
    }
    #[test]
    fn a_desktop_is_the_same_however_it_is_written() {
        assert!(same_desk("{05188328-7993-4343-8722-EC43DAA9D372}", "05188328799343438722ec43daa9d372"));
        assert!(!same_desk("{05188328-7993-4343-8722-EC43DAA9D372}", "05188328799343438722ec43daa9d373"));
    }

    #[test]
    fn a_carried_picture_shrinks_on_its_way_to_the_row() {
        let (r, grip) = (rect(200.0, 400.0, 600.0, 400.0), (0.25, 0.5));
        let at = |x, y| carried(r, grip, (x, y), 200.0, 0.2);
        assert_eq!(at(350.0, 600.0), r, "where it was taken it has not moved");
        assert_eq!(at(450.0, 700.0), r.offset(100.0, 100.0), "nor does it change on its way down");
        let half = at(350.0, 400.0);
        assert!((half.w - 360.0).abs() < 0.1 && (half.h - 240.0).abs() < 0.1);
        for (x, y) in [(350.0, 400.0), (700.0, 210.0), (100.0, 90.0)] {
            let r = at(x, y);
            assert!((r.x + 0.25 * r.w - x).abs() < 0.1 && (r.y + 0.5 * r.h - y).abs() < 0.1, "it stays on the pointer");
        }
        assert_eq!((at(0.0, 200.0).w.round(), at(0.0, 50.0).w.round()), (120.0, 120.0));
        assert_eq!(carried(r, grip, (0.0, 0.0), 200.0, 3.0).w, 600.0, "never larger than it was");
        assert!(carried(r, grip, (0.0, 0.0), 900.0, 0.5).w.is_finite());
    }

    #[test]
    fn a_desktop_goes_to_the_nearest_place() {
        let m = [100.0, 300.0, 500.0];
        assert_eq!([-50.0, 100.0, 190.0, 210.0, 390.0, 410.0, 500.0, 900.0].map(|x| nearest(&m, x)), [0, 0, 0, 1, 1, 2, 2, 2]);
        assert_eq!([500.0, 90.0].map(|x| nearest(&[500.0, 300.0, 100.0], x)), [0, 2], "from right to left as well");
        assert_eq!(nearest(&[], 5.0), 0);
    }
}
