//! One line of editable text.
#[derive(Default, Clone, Debug)]
pub struct Field {
    pub text: String,
    pub cur: usize,
    pub sel: usize, // the other end of the selection
    pub scroll: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    Left,
    Right,
    Home,
    End,
    Back,
    Delete,
    Enter,
    Esc,
    Up,
    Down,
    Tab,
}

impl Field {
    pub fn set(&mut self, s: &str) {
        *self = Field { text: s.into(), cur: s.len(), sel: s.len(), scroll: 0.0 };
    }
    pub fn range(&self) -> (usize, usize) {
        (self.cur.min(self.sel), self.cur.max(self.sel))
    }
    pub fn selected(&self) -> &str {
        let (a, b) = self.range();
        &self.text[a..b]
    }
    pub fn insert(&mut self, s: &str) {
        let clean: String = s.chars().map(|c| if c == '\n' || c == '\t' { ' ' } else { c }).filter(|c| !c.is_control()).collect();
        let (a, b) = self.range();
        self.text.replace_range(a..b, &clean);
        self.cur = a + clean.len();
        self.sel = self.cur;
    }
    pub fn all(&mut self) {
        self.sel = 0;
        self.cur = self.text.len();
    }
    fn prev(&self, word: bool) -> usize {
        let head = &self.text[..self.cur];
        if word {
            let t = head.trim_end();
            return t.rfind(' ').map_or(0, |i| i + 1);
        }
        head.char_indices().next_back().map_or(0, |c| c.0)
    }
    fn next(&self, word: bool) -> usize {
        let tail = &self.text[self.cur..];
        if word {
            let Some(i) = tail.find(' ') else { return self.text.len() };
            return self.cur + i + tail[i..].len() - tail[i..].trim_start().len();
        }
        self.cur + tail.chars().next().map_or(0, char::len_utf8)
    }
    pub fn key(&mut self, k: Key, ctrl: bool, shift: bool) {
        let (a, b) = self.range();
        match k {
            Key::Left => self.cur = if a != b && !shift { a } else { self.prev(ctrl) },
            Key::Right => self.cur = if a != b && !shift { b } else { self.next(ctrl) },
            Key::Home => self.cur = 0,
            Key::End => self.cur = self.text.len(),
            Key::Back | Key::Delete => {
                if a == b {
                    self.sel = if k == Key::Back { self.prev(ctrl) } else { self.next(ctrl) };
                }
                return self.insert("");
            }
            _ => return,
        }
        if !shift {
            self.sel = self.cur;
        }
    }
}
