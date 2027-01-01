//! All virtual desktops in a row, and below it the windows of the one that is looked at. The pictures of the windows are live
//! and lie above everything that is drawn here, so nothing may be drawn on them.
use crate::state::*;
use crate::ui::*;
use smooth_compose::{Align, Painter};
use smooth_core::color::{Color, Palette};
use smooth_core::i18n::tr;
use smooth_core::overview::{label, on_picture, order, row, same_desk, windows, Row, LABEL};
use smooth_core::{rect, Rect};

/// How far apart the windows of two desktops are while they slide past.
const BETWEEN: f32 = 60.0;
const ICON: f32 = 16.0;
/// What the pointer lights up reaches so far around a window.
const HALO: f32 = 8.0;
/// The button that closes a desktop, and that of a window, which is the round end of its name.
const SHUT: f32 = 22.0;
const END: f32 = LABEL;
/// A name that is shorter has no room for one.
const ROOMY: f32 = 96.0;
/// The row comes from so far above.
pub const DROP: f32 = 60.0;

/// The name on the pill below a window.
#[derive(Clone, PartialEq)]
pub struct Label {
    pub app: Box<Drawn>,
    pub title: String,
    /// The pointer is on the button that closes it.
    pub lit: bool,
}

/// A desktop in the row, without its windows. All places count from its corner.
#[derive(Clone, PartialEq)]
pub struct Tile {
    /// The wallpaper, if it is known.
    pub back: Option<Box<Drawn>>,
    pub picture: Rect,
    /// It is the one that is looked at.
    pub on: bool,
    pub name: (String, Rect),
    pub app: Option<(Box<Drawn>, Rect)>,
    /// Where the button is that closes it.
    pub shut: Option<Rect>,
}

/// A desktop that belongs to an app is called like that, without a number.
fn name(st: &State, n: usize) -> String {
    match st.desks.all.get(n) {
        Some(d) if !d.name.is_empty() => d.name.clone(),
        _ => crate::views::bar::desk_name(st, n),
    }
}
/// The windows on a desktop, from left to right, and the places for their pictures. Those that are on all of them count to the
/// one that is shown.
pub fn spread<'a>(st: &'a State, n: usize, ctx: Ctx, row: &Row) -> Vec<(&'a Spread, Rect)> {
    let Some(o) = &st.overview else { return vec![] };
    let mut all: Vec<(isize, Rect)> = o.on(st, n).map(|w| (w.hwnd, w.place)).collect();
    order(&mut all);
    let sizes: Vec<(f32, f32)> = all.iter().map(|w| (w.1.w, w.1.h)).collect();
    let places = windows(&sizes, (ctx.w, ctx.h), row.plate.bottom());
    all.iter().zip(places).filter_map(|((h, _), r)| Some((o.windows.iter().find(|w| w.hwnd == *h)?, r))).collect()
}

fn size(w: &Spread) -> Option<(f32, f32)> {
    (!w.minimized).then_some((w.place.w, w.place.h))
}

/// What lies behind all of it: dense enough to hide what Windows does there.
pub fn behind(p: &Painter, st: &State, monitor: isize) {
    let (c, all) = (&st.pal, p.area());
    p.fill(all, 0.0, c.solid.alpha(1.0));
    if let Some(b) = st.blurred.get(&monitor).filter(|_| c.edge.is_none() && st.look.transparency) {
        p.image(b, all, 0.0, 1.0);
        p.fill(all, 0.0, if c.dark { Color::BLACK.alpha(0.5) } else { Color::WHITE.alpha(0.45) });
    }
}

fn icon(st: &State, app: &str) -> Drawn {
    st.app_icon(app).map_or_else(|| Drawn::Letter(st.app_name(app)), |b| Drawn::Icon(b, 1.0))
}
fn weight(on: bool) -> u16 {
    if on {
        600
    } else {
        400
    }
}
/// A desktop keeps its picture, whichever place it has.
pub fn tile_of(desk: &str) -> String {
    format!("tile{desk}")
}

pub fn draw(ui: &mut Ui) {
    let (st, c, ctx) = (ui.st, ui.c, ui.ctx);
    let Some(o) = &st.overview else { return };

    let count = st.desks.all.len();
    let row = row(count, (ctx.w, ctx.h));
    let viewed = o.look.viewed();
    // What is carried would go there.
    let over = o.carried.and_then(|c| c.1);
    let lit = |ui: &mut Ui, r: Rect| {
        ui.p.fill(r, 20.0, c.accent.alpha(0.28));
        ui.p.stroke(r.inset(1.0, 1.0), 19.0, 2.0, c.accent);
    };
    ui.p.fill(row.plate, 28.0, c.solid.alpha(if c.edge.is_some() { 1.0 } else { 0.72 }));
    ui.p.stroke(row.plate.inset(0.5, 0.5), 27.5, 1.0, c.edge.unwrap_or(c.text.alpha(0.14)));
    let mut closers = vec![];
    for (n, button) in row.desks.iter().enumerate() {
        let (on, pic) = (n == viewed, row.picture(*button));
        if over == Some(Over::Desk(n)) {
            lit(ui, *button);
        }
        // The one in front comes last, on top of the others.
        let small: Vec<_> = o.on(st, n).filter(|w| !w.minimized).filter_map(|w| Some((w, on_picture(w.place, (ctx.w, ctx.h), pic)?))).collect();
        for (w, r) in small.into_iter().rev() {
            // One that fills the screen has the corners of the picture.
            let round = if r.w > pic.w * 0.95 && r.h > pic.h * 0.85 { 11.0 } else { 3.0 };
            let r = ui.fixed(r, pic);
            ui.out.stage.push(Staged { hwnd: w.hwnd, r, radius: round, from: Some(Origin::Above(DROP)), size: size(w) });
        }
        let title = name(st, n);
        let q = row.name(*button);
        let app = o.apps.iter().find(|a| st.desks.all.get(n).is_some_and(|d| same_desk(&d.id, &a.0)));
        let sign = if app.is_some() && q.w > 60.0 { 21.0 } else { 0.0 };
        // The last one cannot be closed.
        let shut = (count > 1 && q.w >= ROOMY).then(|| rect(q.right() - SHUT + 4.0, q.cy() - SHUT / 2.0, SHUT, SHUT));
        let end = shut.map_or(q.right(), |r| r.x - 2.0);
        let wide = (ui.p.measure(&title, 14.0, weight(on)).ceil() + 1.0).min(end - q.x - sign);
        let mut line = q.center(wide + sign, q.h);
        line.x = line.x.min(end - line.w);
        let (x, y) = (-button.x, -button.y);
        let app = app.filter(|_| sign > 0.0).map(|(_, id)| (Box::new(icon(st, id)), line.cut_left(sign).center(14.0, 14.0).offset(x - 3.5, y)));
        let back = st.desktops.get(&ctx.monitor).map(|b| Box::new(Drawn::Icon(b.clone(), 1.0)));
        let tile = Tile { back, picture: pic.offset(x, y), on, name: (title.clone(), line.offset(x, y)), app, shut: shut.map(|r| r.offset(x, y)) };
        // It can be carried to another place, and the others glide out of its way.
        if let Some(d) = st.desks.all.get(n) {
            ui.out.sprites.push(Sprite { key: tile_of(&d.id), r: *button, draw: Drawn::Tile(tile), badge: None, magnify: false });
        }
        let s = ui.spot(*button, &title, 20.0, Act::Desktop(n));
        s.role = Role::Radio(on);
        s.tip = (wide + sign >= end - q.x).then(|| title.clone());
        if let Some(r) = shut {
            closers.push((r, title, n));
        }
    }
    // Behind the desktops, which keep their numbers.
    for (r, title, n) in closers {
        let s = ui.spot(r, &format!("{} {title}", tr("Close")), SHUT / 2.0, Act::CloseDesk(n));
        s.tip = Some("Close desktop, its apps stay open".into());
    }
    if over == Some(Over::New) {
        lit(ui, row.add);
    }
    ui.p.icon(g::ADD, row.add, 20.0, c.text.alpha(0.8));
    ui.spot(row.add, "New desktop", 20.0, Act::NewDesktop);

    for n in 0..count {
        // While they change places, those beside would cross the one that is looked at.
        if o.sorted.is_some() && n != viewed {
            continue;
        }
        let away = (n as f32 - viewed as f32) * (ctx.w + BETWEEN);
        let there = spread(st, n, ctx, &row);
        if n == viewed && there.is_empty() && (o.known || o.look.at_home()) {
            let middle = (row.plate.bottom() + ctx.h) / 2.0 - 25.0;
            ui.center("No windows here yet", rect(0.0, middle - 20.0, ctx.w, 40.0), 20.0, 400, c.text.alpha(0.76));
        }
        // The one in front comes last here too: they cross on their way.
        for w in o.on(st, n).collect::<Vec<_>>().into_iter().rev() {
            let Some((_, r)) = there.iter().find(|t| t.0.hwnd == w.hwnd) else { continue };
            let seen = n == viewed && o.look.at_home() && !w.minimized;
            ui.out.stage.push(Staged { hwnd: w.hwnd, r: r.offset(away, 0.0), radius: 14.0, from: seen.then_some(Origin::Window(w.place)), size: size(w) });
        }
        for (w, r) in there {
            // On the pointer it has no name, and nothing else is to be done with it.
            if o.carried.is_some_and(|c| c.0 == w.hwnd) {
                continue;
            }
            let wide = ui.p.measure(&w.title, 15.0, 400).ceil() + 2.0 + ICON + 8.0 + 14.0 + END;
            let pill = label(r, wide);
            let label = Label { app: Box::new(icon(st, &w.app)), title: w.title.clone(), lit: st.pointed == Some(w.hwnd) };
            ui.out.sprites.push(Sprite { key: format!("name{}", w.hwnd), r: pill.offset(away, 0.0), draw: Drawn::Label(label), badge: None, magnify: false });
            if n != viewed {
                continue;
            }
            let on = o.look.chosen == Some(w.hwnd);
            if on {
                ui.out.ring = Some((r.inset(-5.0, -5.0), 18.0));
            }
            let both = rect(r.x.min(pill.x), r.y, r.w.max(pill.w), pill.bottom() - r.y);
            let s = ui.spot(both.inset(-HALO, -HALO), &w.title, 22.0, Act::Window(w.hwnd));
            s.role = Role::Radio(on);
            if pill.w >= ROOMY {
                let close = format!("{} {}", tr("Close"), w.title);
                ui.spot(pill.clone().cut_right(END), &close, END / 2.0, Act::CloseWindow(w.hwnd)).glow = None;
            }
        }
    }
    ui.out.roams = true;
}

pub fn draw_tile(p: &Painter, c: &Palette, t: &Tile, r: Rect) {
    let pic = t.picture.offset(r.x, r.y);
    match t.back.as_deref() {
        Some(Drawn::Icon(b, _)) => p.image(b, pic, 12.0, 1.0),
        _ => p.fill(pic, 12.0, c.track),
    }
    if t.on {
        p.stroke(pic.inset(-1.5, -1.5), 13.5, 3.0, c.accent);
    } else {
        p.stroke(pic.inset(-0.5, -0.5), 12.5, 1.0, c.edge.unwrap_or(c.text.alpha(0.14)));
    }
    if let Some((app, at)) = &t.app {
        draw_sprite(p, c, app, at.offset(r.x, r.y));
    }
    let ink = if t.on { c.text } else { c.text.alpha(0.76) };
    p.text(&t.name.0, t.name.1.offset(r.x, r.y), Ui::style(14.0, weight(t.on), ink, Align::Left));
    if let Some(at) = t.shut {
        p.icon(g::CLOSE, at.offset(r.x, r.y), 11.0, c.text.alpha(if t.on { 0.76 } else { 0.5 }));
    }
}

pub fn draw_label(p: &Painter, c: &Palette, l: &Label, r: Rect) {
    let radius = LABEL / 2.0;
    p.fill(r, radius, c.solid.alpha(if c.edge.is_some() { 1.0 } else { 0.78 }));
    if let Some(e) = c.edge {
        p.stroke(r.inset(0.5, 0.5), radius - 0.5, 1.0, e);
    }
    let mut a = r.inset(14.0, 0.0);
    if r.w < 60.0 {
        return draw_sprite(p, c, &l.app, r.center(ICON, ICON));
    }
    draw_sprite(p, c, &l.app, a.cut_left(ICON).center(ICON, ICON));
    a.cut_left(8.0);
    if r.w >= ROOMY {
        let end = r.clone().cut_right(END);
        if l.lit {
            p.fill(end.center(24.0, 24.0), 12.0, c.text.alpha(0.16));
        }
        p.icon(g::CLOSE, end, 11.0, c.text.alpha(if l.lit { 1.0 } else { 0.6 }));
        a = rect(a.x, a.y, end.x - a.x, a.h);
    }
    p.text(&l.title, a, Ui::style(15.0, 400, c.text, Align::Left));
}

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_core::overview::{Home, Overview};
    use smooth_platform::desks::{Desk, Desks};

    const CTX: Ctx = Ctx { apps: 0, monitor: 0, w: 1440.0, h: 900.0 };
    fn state(viewed: usize) -> State {
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        st.desks = Desks { all: [("{A}", ""), ("{B}", "Notes"), ("{C}", "")].map(|(id, name)| Desk { id: id.into(), name: name.into() }).into(), shown: 0 };
        let mut look = Overview::new(st.desks.all.iter().map(|d| d.id.clone()).collect(), 0);
        look.view(viewed);
        let win = |hwnd, desk: Option<&str>, x, minimized| Spread {
            hwnd,
            title: format!("Window {hwnd}"),
            app: "a".into(),
            minimized,
            desk: desk.map_or(Home::Everywhere, |d| Home::On(d.into())),
            place: rect(x, 50.0, 700.0, 500.0),
        };
        let windows = vec![win(1, Some("{A}"), 600.0, false), win(2, Some("{A}"), 0.0, false), win(3, Some("{A}"), 300.0, true), win(4, Some("{B}"), 0.0, false), win(5, None, 700.0, false)];
        st.overview = Some(Spaces { look, windows, apps: vec![("b".into(), "a".into())], known: true, ..Default::default() });
        st
    }
    fn out(st: &State) -> Out {
        use windows::Win32::System::WinRT::*;
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let gfx = smooth_compose::Gfx::new().unwrap();
        let mut out = Out::default();
        gfx.offscreen(1440, 900, 1.0, |p| {
            let mut ui = Ui::new(p, st, CTX);
            draw(&mut ui);
            out = ui.done();
        })
        .unwrap();
        out
    }
    fn on_screen(o: &Out) -> Vec<isize> {
        o.stage.iter().filter(|s| s.r.y > 190.0 && s.r.x >= 0.0 && s.r.right() <= CTX.w).map(|s| s.hwnd).collect()
    }

    #[test]
    fn the_windows_of_one_desktop_are_there_and_the_others_beside() {
        let o = out(&state(0));
        assert_eq!(on_screen(&o), [5, 3, 2, 1], "the one in front on top, with the one that is on every desktop");
        let small: Vec<_> = o.stage.iter().filter(|s| s.r.y < 190.0).map(|s| s.hwnd).collect();
        assert_eq!(small, [5, 2, 1, 4], "the one in front on top, and none that is minimised");
        assert!(o.stage.iter().any(|s| s.hwnd == 4 && s.r.x > CTX.w), "ready to slide in");
        let acts: Vec<_> = o.spots.iter().filter_map(|s| if let Act::Window(h) = s.act { Some(h) } else { None }).collect();
        assert_eq!(acts, [2, 3, 1, 5], "from left to right, and only what can be seen");
    }
    #[test]
    fn pictures_come_out_of_the_windows_that_can_be_seen() {
        let from = |st: &State| {
            let o = out(st);
            let mut v: Vec<_> = o.stage.iter().filter(|s| matches!(s.from, Some(Origin::Window(r)) if r.w == 700.0)).map(|s| s.hwnd).collect();
            v.sort();
            v
        };
        assert_eq!(from(&state(0)), [1, 2, 5], "not the one that is minimised, nor one from elsewhere");
        assert!(from(&state(1)).is_empty(), "nor any while another desktop is looked at");
        let mut st = state(0);
        st.overview.as_mut().unwrap().windows[0].desk = Home::Unknown;
        assert!(!out(&st).stage.iter().any(|s| s.hwnd == 1), "one that is nobody knows where is nowhere");
    }
    #[test]
    fn everything_moves_by_the_same_way() {
        let (a, b) = (out(&state(0)), out(&state(1)));
        assert_eq!(on_screen(&b), [4]);
        let way = |h: isize| {
            let at = |o: &Out| o.stage.iter().filter(|s| s.hwnd == h).map(|s| s.r).find(|r| r.y > 190.0).unwrap();
            let name = |o: &Out| o.sprites.iter().find(|s| s.key == format!("name{h}")).unwrap().r;
            assert_eq!((at(&a).w, at(&a).h), (at(&b).w, at(&b).h), "or its picture would start again");
            (at(&b).x - at(&a).x, name(&b).x - name(&a).x)
        };
        for h in 1..=5 {
            let (window, name) = way(h);
            assert!((window + CTX.w + BETWEEN).abs() < 0.1 && (name - window).abs() < 0.1, "{h}: {window} {name}");
        }
    }
    #[test]
    fn every_desktop_can_be_clicked_and_one_more_made() {
        let o = out(&state(2));
        let names: Vec<_> = o.spots.iter().map(|s| (s.label.as_str(), s.role)).collect();
        let desks = [("Desktop 1", false), ("Notes", false), ("Desktop 3", true)].map(|(n, on)| (n, Role::Radio(on)));
        let shut = ["Close Desktop 1", "Close Notes", "Close Desktop 3", "New desktop"].map(|n| (n, Role::Button));
        assert_eq!(names, [&desks[..], &shut].concat());
        assert!(on_screen(&o).is_empty());
    }
    #[test]
    fn each_window_and_each_desktop_has_a_button_that_closes_it() {
        let mut st = state(0);
        let o = out(&st);
        let over = |x: f32, y: f32| o.spots.iter().rfind(|s| s.r.contains(x, y)).map(|s| s.act.clone());
        let shut: Vec<_> = o.spots.iter().filter(|s| matches!(s.act, Act::CloseWindow(_) | Act::CloseDesk(_))).collect();
        assert_eq!(shut.len(), 4 + 3, "only for the windows that can be seen");
        for s in shut {
            let (x, y) = (s.r.cx(), s.r.cy());
            match (over(x, y), &s.act) {
                (Some(Act::CloseWindow(a)), Act::CloseWindow(b)) => {
                    assert_eq!(a, *b, "it lies on top");
                    assert!(matches!(over(s.r.x - 4.0, y), Some(Act::Window(h)) if h == a), "and right beside it is the window");
                    let picture = o.stage.iter().find(|p| p.hwnd == a && p.r.y > 190.0).unwrap().r;
                    assert!(s.r.y > picture.bottom(), "a picture would hide it");
                }
                (Some(Act::CloseDesk(a)), Act::CloseDesk(b)) => {
                    assert_eq!(a, *b);
                    assert!(matches!(over(s.r.x - 4.0, y), Some(Act::Desktop(n)) if n == a));
                }
                _ => panic!("{} is covered", s.label),
            }
        }
        let lit = |st: &State| out(st).sprites.iter().filter(|s| matches!(&s.draw, Drawn::Label(l) if l.lit)).count();
        assert_eq!(lit(&st), 0);
        st.pointed = Some(2);
        assert_eq!(lit(&st), 1);
        st.desks.all.truncate(1);
        assert!(!out(&st).spots.iter().any(|s| matches!(s.act, Act::CloseDesk(_))), "the last desktop stays");
    }
    #[test]
    fn the_chosen_window_has_a_frame_around_it() {
        let mut st = state(0);
        assert!(out(&st).ring.is_none());
        st.overview.as_mut().unwrap().look.chosen = Some(1);
        let o = out(&st);
        let r = o.stage.iter().find(|s| s.hwnd == 1 && s.r.y > 190.0).unwrap().r;
        assert!(o.ring.unwrap().0.x < r.x - 2.0, "beside the picture, which would hide it");
    }

    #[test]
    fn a_carried_window_has_no_name_and_the_others_stay() {
        let mut st = state(0);
        let before = out(&st);
        st.overview.as_mut().unwrap().carried = Some((2, Some(Over::Desk(1))));
        let o = out(&st);
        assert_eq!(o.stage, before.stage, "its place waits for it");
        let names = |o: &Out| o.sprites.iter().map(|s| s.key.clone()).collect::<Vec<_>>();
        assert!(names(&before).contains(&"name2".into()) && !names(&o).contains(&"name2".into()));
        assert!(!o.spots.iter().any(|s| matches!(s.act, Act::Window(2) | Act::CloseWindow(2))));
        assert_eq!(before.spots.len() - o.spots.len(), 2, "all else can be pointed at as before");
    }

    #[test]
    fn a_desktop_keeps_its_picture_at_another_place() {
        let mut st = state(0);
        let at = |o: &Out, id: &str| o.sprites.iter().find(|s| s.key == tile_of(id)).map(|s| (s.r, s.draw.clone())).unwrap();
        let before = out(&st);
        st.overview.as_mut().unwrap().sorted = Some("{B}".into());
        assert!(st.desks.put("{B}", 2));
        let o = out(&st);
        assert!(at(&o, "{B}").0 == at(&before, "{C}").0 && at(&o, "{C}").0 == at(&before, "{B}").0 && at(&o, "{A}").0 == at(&before, "{A}").0);
        assert!(at(&o, "{B}").1 == at(&before, "{B}").1, "nothing is drawn anew for that");
        assert_eq!(on_screen(&o), on_screen(&before));
        assert!(!o.stage.iter().any(|s| s.r.x > CTX.w), "the others do not cross the screen");
        assert!(out(&state(0)).stage.iter().any(|s| s.r.x > CTX.w));
    }
}
