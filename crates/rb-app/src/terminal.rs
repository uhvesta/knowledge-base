//! The terminal on the right: a shell rb web runs in the review's folder,
//! what it writes turned into a screen of cells by `vt100`, and keys turned
//! into what a terminal sends.

use std::num::NonZeroU16;

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

/// To the shell.
#[derive(Clone, Debug, PartialEq)]
pub enum ToShell {
    Bytes(Vec<u8>),
    Resize { cols: u16, rows: u16 },
}

/// From the shell.
#[derive(Clone, Debug, PartialEq)]
pub enum FromShell {
    Bytes(Vec<u8>),
    /// It ended, or couldn't be reached, and why when known.
    Ended(Option<String>),
}

pub struct Connection {
    pub to: UnboundedSender<ToShell>,
    pub from: UnboundedReceiver<FromShell>,
}

/// Opens shells: rb web's WebSocket in the browser, a fake in tests.
pub trait Shell: Send + Sync + 'static {
    fn open(&self, review: &str, cols: u16, rows: u16) -> Connection;
}

/// The colours of VS Code's dark terminal.
pub const FOREGROUND: u32 = 0xCCCCCC;
pub const BACKGROUND: u32 = 0x181818;
const ANSI: [u32; 16] = [
    0x000000, 0xCD3131, 0x0DBC79, 0xE5E510, 0x2472C8, 0xBC3FBC, 0x11A8CD, 0xE5E5E5, 0x666666, 0xF14C4C, 0x23D18B,
    0xF5F543, 0x3B8EEA, 0xD670D6, 0x29B8DB, 0xE5E5E5,
];

/// The 256 colours a terminal knows, by number.
pub fn palette(i: u8) -> u32 {
    match i {
        0..=15 => ANSI[i as usize],
        16..=231 => {
            let i = i - 16;
            let level = |n: u8| if n == 0 { 0 } else { 55 + n as u32 * 40 };
            (level(i / 36) << 16) | (level((i / 6) % 6) << 8) | level(i % 6)
        }
        _ => {
            let g = 8 + (i as u32 - 232) * 10;
            (g << 16) | (g << 8) | g
        }
    }
}

fn rgb(color: vt100::Color) -> Option<u32> {
    match color {
        vt100::Color::Default => None,
        vt100::Color::Idx(i) => Some(palette(i)),
        vt100::Color::Rgb(r, g, b) => Some(((r as u32) << 16) | ((g as u32) << 8) | b as u32),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub fg: u32,
    /// None where the terminal's own background shows.
    pub bg: Option<u32>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

/// `len` bytes of a line in one style.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub len: usize,
    pub style: Style,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    pub runs: Vec<Run>,
}

fn nonzero(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n.max(1)).expect("at least one")
}

/// The terminal's screen and the lines that scrolled off it.
pub struct Screen {
    parser: vt100::Parser,
}

impl Screen {
    pub fn new(cols: u16, rows: u16) -> Screen {
        Screen {
            parser: vt100::Parser::new(nonzero(rows), nonzero(cols), 5000),
        }
    }

    pub fn write(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
    }

    /// Columns and rows.
    pub fn size(&self) -> (u16, u16) {
        let (rows, cols) = self.parser.screen().size();
        (cols.get(), rows.get())
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.parser.set_size(nonzero(rows), nonzero(cols));
    }

    /// Scrolls back through what's gone off the top, by lines; negative
    /// comes back down.
    pub fn scroll(&mut self, lines: isize) {
        let now = self.parser.screen().scrollback() as isize;
        let to = (now + lines).max(0) as usize;
        self.parser.screen_mut().set_scrollback(to);
    }

    pub fn scrolled(&self) -> usize {
        self.parser.screen().scrollback()
    }

    /// Arrow keys send `ESC O A` rather than `ESC [ A`, as full-screen
    /// programs ask.
    pub fn app_cursor(&self) -> bool {
        self.parser.screen().application_cursor()
    }

    pub fn bracketed_paste(&self) -> bool {
        self.parser.screen().bracketed_paste()
    }

    /// The screen's text, for tests.
    pub fn text(&self) -> String {
        self.parser.screen().contents()
    }

    /// Each row as text in styled runs, with the cursor drawn where it is
    /// when `cursor`.
    pub fn lines(&self, cursor: bool) -> Vec<Line> {
        let screen = self.parser.screen();
        let (cols, rows) = self.size();
        let at = (cursor && !screen.hide_cursor() && screen.scrollback() == 0).then(|| screen.cursor_position());
        (0..rows)
            .map(|row| {
                let mut line = Line {
                    text: String::new(),
                    runs: Vec::new(),
                };
                for col in 0..cols {
                    let Some(cell) = screen.cell(row, col) else { break };
                    if cell.is_wide_continuation() {
                        continue;
                    }
                    let text = if cell.has_contents() { cell.contents() } else { " " };
                    let mut fg = rgb(cell.fgcolor()).unwrap_or(FOREGROUND);
                    let mut bg = rgb(cell.bgcolor());
                    if cell.inverse() ^ (at == Some((row, col))) {
                        let was = fg;
                        fg = bg.unwrap_or(BACKGROUND);
                        bg = Some(was);
                    }
                    let style = Style {
                        fg,
                        bg,
                        bold: cell.bold(),
                        italic: cell.italic(),
                        underline: cell.underline(),
                    };
                    line.text.push_str(text);
                    match line.runs.last_mut() {
                        Some(run) if run.style == style => run.len += text.len(),
                        _ => line.runs.push(Run { len: text.len(), style }),
                    }
                }
                line
            })
            .collect()
    }
}

/// The modifier keys held with a key.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mods {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    /// ⌘, or the Windows key: left to the editor.
    pub platform: bool,
}

/// What a terminal sends for a key: `key` as GPUI names it ("a", "enter",
/// "up"), and `typed` the character it makes, if any.
pub fn keys(key: &str, typed: Option<&str>, mods: Mods, app_cursor: bool) -> Option<Vec<u8>> {
    if mods.platform {
        return None;
    }
    let esc = |s: &str| {
        let mut out = vec![0x1b];
        out.extend(s.as_bytes());
        out
    };
    // xterm's modifier number: 1 + shift + 2 alt + 4 control.
    let modifier = 1 + mods.shift as u8 + 2 * mods.alt as u8 + 4 * mods.control as u8;
    let cursor = |letter: char| {
        if modifier > 1 {
            esc(&format!("[1;{modifier}{letter}"))
        } else if app_cursor {
            esc(&format!("O{letter}"))
        } else {
            esc(&format!("[{letter}"))
        }
    };
    let tilde = |n: u8| {
        if modifier > 1 {
            esc(&format!("[{n};{modifier}~"))
        } else {
            esc(&format!("[{n}~"))
        }
    };
    let alt = |bytes: Vec<u8>| {
        if mods.alt {
            let mut out = vec![0x1b];
            out.extend(bytes);
            out
        } else {
            bytes
        }
    };
    Some(match key {
        "enter" => alt(b"\r".to_vec()),
        "backspace" if mods.control => alt(vec![0x08]),
        "backspace" => alt(vec![0x7f]),
        "tab" if mods.shift => esc("[Z"),
        "tab" => b"\t".to_vec(),
        "escape" => vec![0x1b],
        "up" => cursor('A'),
        "down" => cursor('B'),
        "right" => cursor('C'),
        "left" => cursor('D'),
        "home" => cursor('H'),
        "end" => cursor('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => esc("OP"),
        "f2" => esc("OQ"),
        "f3" => esc("OR"),
        "f4" => esc("OS"),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        "space" if mods.control => vec![0],
        "space" => alt(b" ".to_vec()),
        _ if mods.control => {
            let mut chars = key.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                return None;
            };
            let code = match c.to_ascii_lowercase() {
                c @ 'a'..='z' => c as u8 - b'a' + 1,
                '@' | '2' => 0,
                '[' | '3' => 0x1b,
                '\\' | '4' => 0x1c,
                ']' | '5' => 0x1d,
                '^' | '6' => 0x1e,
                '_' | '-' | '/' | '7' => 0x1f,
                '8' => 0x7f,
                _ => return None,
            };
            alt(vec![code])
        }
        _ => {
            let typed = typed.filter(|t| !t.is_empty())?;
            // ⌥ with a letter is Meta, as it is with ESC first; a ⌥ that
            // made a character of its own (⌥e on a Mac) sends that.
            if mods.alt && typed == key {
                alt(typed.as_bytes().to_vec())
            } else {
                typed.as_bytes().to_vec()
            }
        }
    })
}

/// Pasted text, wrapped so a shell takes it as one paste when it asked.
pub fn paste(text: &str, bracketed: bool) -> Vec<u8> {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if bracketed {
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> Mods {
        Mods::default()
    }

    #[test]
    fn keys_send_what_a_terminal_sends() {
        let ctrl = Mods {
            control: true,
            ..none()
        };
        let alt = Mods { alt: true, ..none() };
        assert_eq!(keys("a", Some("a"), none(), false), Some(b"a".to_vec()));
        assert_eq!(keys("c", None, ctrl, false), Some(vec![3]));
        assert_eq!(keys("r", None, ctrl, false), Some(vec![0x12]));
        assert_eq!(keys("[", None, ctrl, false), Some(vec![0x1b]));
        assert_eq!(keys("enter", None, none(), false), Some(b"\r".to_vec()));
        assert_eq!(keys("backspace", None, none(), false), Some(vec![0x7f]));
        assert_eq!(keys("up", None, none(), false), Some(b"\x1b[A".to_vec()));
        assert_eq!(keys("up", None, none(), true), Some(b"\x1bOA".to_vec()));
        assert_eq!(keys("right", None, ctrl, false), Some(b"\x1b[1;5C".to_vec()));
        assert_eq!(keys("delete", None, none(), false), Some(b"\x1b[3~".to_vec()));
        assert_eq!(keys("b", Some("b"), alt, false), Some(b"\x1bb".to_vec()));
        assert_eq!(keys("e", Some("´"), alt, false), Some("´".as_bytes().to_vec()));
        assert_eq!(
            keys("tab", None, Mods { shift: true, ..none() }, false),
            Some(b"\x1b[Z".to_vec())
        );
        assert_eq!(
            keys(
                "v",
                Some("v"),
                Mods {
                    platform: true,
                    ..none()
                },
                false
            ),
            None
        );
        assert_eq!(keys("shift", None, none(), false), None);
    }

    #[test]
    fn draws_colours_and_the_cursor() {
        let mut screen = Screen::new(20, 3);
        screen.write(b"\x1b[32mok\x1b[0m done\r\n$ ");
        let lines = screen.lines(true);
        assert_eq!(lines[0].text.trim_end(), "ok done");
        assert_eq!(lines[0].runs[0].len, 2);
        assert_eq!(lines[0].runs[0].style.fg, palette(2));
        assert_eq!(lines[0].runs[1].style.fg, FOREGROUND);
        // The cursor, after "$ ", drawn as a block.
        let cursor = lines[1]
            .runs
            .iter()
            .scan(0, |at, run| {
                let start = *at;
                *at += run.len;
                Some((start, run))
            })
            .find(|(_, run)| run.style.bg == Some(FOREGROUND))
            .map(|(start, _)| start);
        assert_eq!(cursor, Some(2));
    }

    #[test]
    fn scrolls_back() {
        let mut screen = Screen::new(10, 2);
        screen.write(b"1\r\n2\r\n3\r\n4");
        assert_eq!(screen.lines(false)[0].text.trim_end(), "3");
        screen.scroll(2);
        assert_eq!(screen.scrolled(), 2);
        assert_eq!(screen.lines(false)[0].text.trim_end(), "1");
        screen.scroll(-10);
        assert_eq!(screen.scrolled(), 0);
    }

    #[test]
    fn pastes_as_one() {
        assert_eq!(paste("a\nb", true), b"\x1b[200~a\rb\x1b[201~".to_vec());
        assert_eq!(paste("a\r\nb", false), b"a\rb".to_vec());
    }

    #[test]
    fn colour_cube() {
        assert_eq!(palette(16), 0x000000);
        assert_eq!(palette(231), 0xFFFFFF);
        assert_eq!(palette(232), 0x080808);
    }
}
