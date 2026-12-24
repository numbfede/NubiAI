//! Drives the interface with a pretend mouse and keyboard.
use nubi::config::Config;
use nubi::ui::{canvas::Canvas, field::{Field, Key}, glass::Backdrop, island::*, text::Text};

struct Rig { i: Island, c: Canvas, t: Text, out: Vec<Out> }
impl Rig {
    fn new() -> Rig { let mut r = Rig { i: Island::new(Config::default()), c: Canvas::new(W as usize, H as usize, 1.0), t: Text::new(), out: vec![] }; r.run(1.0); r }
    fn run(&mut self, s: f32) { for _ in 0..(s * 60.0) as usize { self.c.clear(); let o = self.i.frame(1.0 / 60.0, &Backdrop::default(), &mut self.c, &mut self.t); self.out.extend(o); } }
    fn click(&mut self, x: f32, y: f32) { self.i.input(In::Move(x, y)); self.run(0.05); self.i.input(In::Down); self.run(0.03); self.i.input(In::Up); self.run(0.05); }
    fn write(&mut self, s: &str) { for c in s.chars() { self.i.input(In::Char(c)); } }
    fn took(&mut self) -> Vec<Out> { std::mem::take(&mut self.out) }
}

#[test]
fn click_type_send() {
    let mut r = Rig::new();
    r.click(W / 2.0, EDGE);
    assert_eq!(r.i.view, View::Type);
    assert!(r.took().contains(&Out::Focus(true)));
    r.write("apri la posta");
    r.run(0.1);
    r.i.input(In::Key(Key::Enter, false, false));
    r.run(0.1);
    let o = r.took();
    assert!(o.contains(&Out::Submit("apri la posta".into())) && o.contains(&Out::Focus(false)), "{o:?}");
    assert!(matches!(r.i.view, View::Busy { .. }));
    r.i.show(View::Idle); r.i.input(In::Leave); r.run(1.0);
    r.click(W / 2.0, EDGE);
    r.i.input(In::Key(Key::Down, false, false)); r.i.input(In::Key(Key::Enter, false, false)); r.run(0.1);
    assert!(r.took().contains(&Out::Submit("apri la posta".into())), "the last request comes first");
}
#[test]
fn hover_opens_and_drops_work() {
    let mut r = Rig::new();
    let small = r.i.extent();
    r.i.input(In::Move(W / 2.0, EDGE)); r.run(1.0);
    assert!(r.i.extent().w > small.w + 150.0);
    let (right, y) = (r.i.extent().right() - 34.0, EDGE + 2.0);
    r.click(right - 23.0 - 58.0, y);
    assert_eq!(r.took(), [Out::Talk]);
    r.click(right - 23.0, y);
    assert_eq!(r.i.view, View::Settings);
    r.run(0.8); r.i.input(In::Key(Key::Esc, false, false)); r.run(0.1);
    assert!(r.i.view == View::Idle && r.took().contains(&Out::Changed(true)));
}
#[test]
fn yes_and_no_are_where_they_look() {
    for (dx, yes) in [(-70.0, true), (-200.0, false)] {
        let mut r = Rig::new();
        r.i.show(View::Confirm { text: "Posso cliccare «Invia»?".into() }); r.run(1.0);
        let e = r.i.extent();
        r.click(e.right() - 34.0 + dx, e.bottom() - 34.0 - 32.0);
        assert_eq!(r.took(), [Out::Answer(yes)]);
    }
}
#[test]
fn drag_moves_instead_of_clicking() {
    let mut r = Rig::new();
    r.i.input(In::Move(W / 2.0, EDGE)); r.i.input(In::Down); r.run(0.05);
    r.i.input(In::Move(W / 2.0 + 40.0, EDGE + 10.0)); r.i.input(In::Up); r.run(0.1);
    assert_eq!(r.took(), [Out::Drag(40.0, 10.0), Out::DragEnd]);
    assert_eq!(r.i.view, View::Idle);
}
#[test]
fn stays_on_screen_at_the_edges() {
    use nubi::ui::canvas::Rect;
    let mut r = Rig::new();
    r.i.visible = Rect::new(W / 2.0 - 40.0, 0.0, 900.0, 900.0); // the left border of the screen, close to NUBI
    for v in [View::Type, View::Settings, View::Note { text: "ciao ".repeat(60), ok: true }] { r.i.show(v); r.run(1.2); assert!(r.i.extent().x + 34.0 >= r.i.visible.x, "{:?}", r.i.view); }
}
#[test]
fn rests_when_nothing_happens() {
    let mut r = Rig::new();
    r.run(2.0);
    assert_eq!(r.i.pace(), Pace::Calm);
    r.run(50.0);
    assert_eq!(r.i.pace(), Pace::Slow);
    r.i.show_for(View::Note { text: "ok".into(), ok: true }, 2.0); r.run(3.0);
    assert_eq!(r.i.view, View::Idle);
}
#[test]
fn the_key_is_never_copied() {
    let mut r = Rig::new();
    r.i.show_brain_settings(); r.run(1.0); r.took();
    r.click(W / 2.0 - 60.0, EDGE - 25.0 + 92.0 + 42.0 + 54.0 + 34.0);
    r.i.input(In::Paste(" nvapi-secret \n".into())); r.i.input(In::SelectAll); r.i.input(In::Copy(true)); r.run(0.1);
    assert!(r.took().is_empty());
    r.i.input(In::Key(Key::Enter, false, false)); r.run(0.1);
    assert_eq!(r.took(), [Out::SaveKey("nvapi-secret".into())]);
}
#[test]
fn editing_text() {
    let mut f = Field::default();
    f.insert("però già\nfatto");
    assert_eq!(f.text, "però già fatto");
    f.key(Key::Left, true, true);
    assert_eq!(f.selected(), "fatto");
    f.key(Key::Back, false, false); f.key(Key::Back, false, false); f.key(Key::Back, false, false);
    assert_eq!(f.text, "però gi");
    f.key(Key::Home, false, false); f.key(Key::Right, true, false); f.insert("X");
    assert_eq!(f.text, "però Xgi");
}
