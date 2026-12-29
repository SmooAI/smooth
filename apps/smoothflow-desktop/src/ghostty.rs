//! libghostty-vt, wrapped safely (th-872ea8). The only module in the crate
//! with `unsafe`.
//!
//! Rust never touches libghostty-vt's structs: `csrc/smoothflow_vt.c` (the
//! same shape as the Android app's JNI bridge) owns the terminal, the render
//! state and the reply buffer, and hands back plain words and bytes. This
//! module declares those few C functions and wraps them in [`Vt`], which owns
//! one handle, frees it on drop, and checks every pointer and length the C
//! side returns. Nothing here can unwind into C: the C side calls no Rust.

use std::ptr::NonNull;

#[repr(C)]
struct SfVt {
    _private: [u8; 0],
}

extern "C" {
    fn sf_vt_new(cols: u16, rows: u16, scrollback: usize, fg: u32, bg: u32, cursor: u32, palette: *const u32) -> *mut SfVt;
    fn sf_vt_set_theme(t: *mut SfVt, fg: u32, bg: u32, cursor: u32, palette: *const u32);
    fn sf_vt_free(t: *mut SfVt);
    fn sf_vt_write(t: *mut SfVt, data: *const u8, len: usize);
    fn sf_vt_resize(t: *mut SfVt, cols: u16, rows: u16, cell_w: u32, cell_h: u32) -> i32;
    fn sf_vt_reply(t: *const SfVt, len: *mut usize) -> *const u8;
    fn sf_vt_reply_clear(t: *mut SfVt);
    fn sf_vt_snapshot(t: *mut SfVt, len: *mut usize) -> *const u32;
    fn sf_vt_scroll(t: *mut SfVt, kind: i32, delta: isize);
    fn sf_vt_scrollbar(t: *mut SfVt, out: *mut u64) -> i32;
    fn sf_vt_input_modes(t: *mut SfVt) -> u32;
    fn sf_vt_mouse(t: *mut SfVt, action: i32, button: i32, mods: u16, held: i32, col: u16, row: u16, out: *mut u8, cap: usize) -> usize;
    fn sf_vt_key(
        t: *mut SfVt,
        name: *const u8,
        name_len: usize,
        repeat: i32,
        mods: u16,
        consumed: u16,
        text: *const u8,
        text_len: usize,
        plain: u32,
        out: *mut u8,
        cap: usize,
    ) -> usize;
    fn sf_vt_paste(t: *mut SfVt, data: *mut u8, len: usize, out: *mut u8, cap: usize) -> usize;
    fn sf_vt_select(t: *mut SfVt, kind: i32, x: f64, y: f64, rectangle: i32, now_ns: u64) -> i32;
    fn sf_vt_select_all(t: *mut SfVt, all: i32);
    fn sf_vt_selected(t: *mut SfVt, len: *mut usize) -> *const u8;
    fn sf_vt_link(t: *mut SfVt, col: u16, row: u16, len: *mut usize) -> *const u8;
    fn sf_vt_folder(t: *mut SfVt, len: *mut usize) -> *const u8;
    fn sf_vt_rows(t: *mut SfVt, first: u32, count: u32, stride: *mut usize, len: *mut usize) -> *const u32;
}

// Snapshot layout — mirrors csrc/smoothflow_vt.c; change both together.
const HEADER: usize = 8;
const STRIDE: usize = 4;
const COLOR_SET: u32 = 0x0100_0000;

/// Cell flag bits (csrc/smoothflow_vt.c `SF_*`).
pub mod flag {
    pub const BOLD: u32 = 1 << 0;
    pub const ITALIC: u32 = 1 << 1;
    pub const FAINT: u32 = 1 << 2;
    pub const INVERSE: u32 = 1 << 3;
    pub const INVISIBLE: u32 = 1 << 4;
    pub const STRIKE: u32 = 1 << 5;
    pub const UNDERLINE: u32 = 1 << 6;
    pub const WIDE: u32 = 1 << 7;
    pub const SPACER: u32 = 1 << 8;
    pub const SELECTED: u32 = 1 << 9;
    pub const EXTRA_SHIFT: u32 = 16;
}

/// `Vt::input_modes` bits (csrc/smoothflow_vt.c `SF_MODE_*`).
pub mod mode {
    /// The program asked for mouse reports (1000/1002/1003, X10).
    pub const MOUSE: u32 = 1 << 0;
    /// The alternate screen is up (it has no scrollback).
    pub const ALT_SCREEN: u32 = 1 << 1;
    /// Alternate scroll (1007): on the alternate screen a wheel is arrow keys.
    pub const ALT_SCROLL: u32 = 1 << 2;
    /// Application cursor keys (DECCKM): arrows are `ESC O A`, not `ESC [ A`.
    pub const CURSOR_KEYS: u32 = 1 << 3;
    /// Pasted text comes between brackets (2004).
    pub const BRACKETED_PASTE: u32 = 1 << 4;
}

/// Modifier bits (`GhosttyMods`).
pub mod mods {
    pub const SHIFT: u16 = 1 << 0;
    pub const CTRL: u16 = 1 << 1;
    pub const ALT: u16 = 1 << 2;
}

/// What the mouse did (`GhosttyMouseAction`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAction {
    Press = 0,
    Release = 1,
    Move = 2,
}

/// With which button (`GhosttyMouseButton`). The wheel counts as two.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    None = 0,
    Left = 1,
    Right = 2,
    Middle = 3,
    WheelUp = 4,
    WheelDown = 5,
}

/// The mouse over a cell of the viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mouse {
    pub action: MouseAction,
    pub button: MouseButton,
    /// [`mods`] bits.
    pub mods: u16,
    /// Whether any button is down.
    pub is_held: bool,
    pub col: u16,
    pub row: u16,
}

/// A key that went down.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyPress<'a> {
    /// The key's name without modifiers: `a`, `enter`, `f5`.
    pub name: &'a str,
    pub is_repeat: bool,
    /// [`mods`] bits.
    pub mods: u16,
    /// Those of them that went into `text`.
    pub consumed: u16,
    /// What it types, if anything.
    pub text: &'a str,
}

/// A step of selecting with the mouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Select {
    Press = 0,
    Drag = 1,
    Release = 2,
    /// The pointer is still held above or below: scroll on.
    Tick = 3,
}

/// The characters of some rows, see [`Vt::rows`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rows {
    pub cols: usize,
    /// Whether each row goes on in the next one.
    pub wraps: Vec<bool>,
    /// `cols` for each row; `None` is the second half of a wide character, an
    /// empty cell is a blank.
    pub chars: Vec<Option<char>>,
}

/// Where the viewport sits in the history, in rows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Scrollbar {
    /// Scrollback plus the screen.
    pub total: u64,
    /// The viewport's first row, counted from the oldest kept line.
    pub offset: u64,
    /// The viewport's height.
    pub len: u64,
}

impl Scrollbar {
    /// Rows of newer output below the viewport: 0 when it follows the screen.
    #[must_use]
    pub const fn below(&self) -> u64 {
        self.total.saturating_sub(self.offset.saturating_add(self.len))
    }
}

/// How to move the viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scroll {
    /// By rows; up (into history) is negative.
    Delta(isize),
    Top,
    Bottom,
}

/// The theme a terminal starts with: default colours and the 256 palette.
pub struct Theme<'a> {
    pub foreground: u32,
    pub background: u32,
    pub cursor: u32,
    pub palette: &'a [u32; 256],
}

/// One cell of a [`Snapshot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    /// The base codepoint; `0` for an empty cell.
    pub codepoint: u32,
    /// `0xRRGGBB`, or `None` for the terminal's default.
    pub fg: Option<u32>,
    pub bg: Option<u32>,
    pub flags: u32,
}

/// The viewport as libghostty-vt rendered it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub cols: usize,
    pub rows: usize,
    /// `(row, col)` when the cursor is visible and in the viewport; on a wide
    /// char it is the char's first cell.
    pub cursor: Option<(usize, usize)>,
    /// The same while the program hides it.
    pub writes_at: (usize, usize),
    /// `rows * cols` cells, row-major.
    pub cells: Vec<Cell>,
    /// Each cell's grapheme codepoints after its base one (combining marks,
    /// ZWJ sequences), aligned with `cells`; most are empty.
    pub extras: Vec<Vec<char>>,
}

impl Snapshot {
    #[must_use]
    pub fn cell(&self, row: usize, col: usize) -> Option<&Cell> {
        (row < self.rows && col < self.cols).then(|| &self.cells[row * self.cols + col])
    }
}

/// One libghostty-vt terminal.
pub struct Vt {
    ptr: NonNull<SfVt>,
}

// SAFETY: the handle is plain heap state with no thread affinity (no
// thread-locals, no callbacks into Rust); `&mut self` on every mutating call
// serializes access, and `Vt` is not `Sync`.
unsafe impl Send for Vt {}

impl Vt {
    /// A `cols` x `rows` terminal (both at least 1) with `scrollback` bytes of
    /// history, which is what libghostty-vt counts whatever its header says.
    /// `None` when libghostty-vt cannot allocate one.
    #[must_use]
    pub fn new(cols: u16, rows: u16, scrollback: usize, theme: &Theme<'_>) -> Option<Self> {
        // SAFETY: plain values and a pointer to 256 u32s that outlives the
        // call; the C side copies the palette.
        let ptr = unsafe {
            sf_vt_new(
                cols.max(1),
                rows.max(1),
                scrollback,
                theme.foreground,
                theme.background,
                theme.cursor,
                theme.palette.as_ptr(),
            )
        };
        NonNull::new(ptr).map(|ptr| Self { ptr })
    }

    /// Other colours, from now on and for what is on screen already.
    pub fn set_theme(&mut self, theme: &Theme<'_>) {
        // SAFETY: `ptr` is live; the palette's 256 u32s outlive the call and
        // the C side copies them.
        unsafe {
            sf_vt_set_theme(self.ptr.as_ptr(), theme.foreground, theme.background, theme.cursor, theme.palette.as_ptr());
        }
    }

    /// Feed pty output.
    pub fn write(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        // SAFETY: `ptr` is live (owned by self); the slice is valid for its length.
        unsafe { sf_vt_write(self.ptr.as_ptr(), bytes.as_ptr(), bytes.len()) }
    }

    /// Resize; `false` when libghostty-vt refused.
    pub fn resize(&mut self, cols: u16, rows: u16) -> bool {
        // SAFETY: `ptr` is live; plain values.
        unsafe { sf_vt_resize(self.ptr.as_ptr(), cols.max(1), rows.max(1), 1, 1) == 0 }
    }

    /// Take the bytes the terminal wants written back to the pty (DA/DSR
    /// answers, size reports): `flow.input` for the session.
    pub fn take_replies(&mut self) -> Vec<u8> {
        let mut len = 0usize;
        // SAFETY: `ptr` is live; `len` is a valid out-pointer. The returned
        // buffer is owned by the handle and stays valid until the next call
        // on it, so it is copied before `sf_vt_reply_clear`.
        unsafe {
            let data = sf_vt_reply(self.ptr.as_ptr(), &raw mut len);
            if data.is_null() || len == 0 {
                return Vec::new();
            }
            let out = std::slice::from_raw_parts(data, len).to_vec();
            sf_vt_reply_clear(self.ptr.as_ptr());
            out
        }
    }

    /// Render the viewport.
    pub fn snapshot(&mut self) -> Snapshot {
        let mut len = 0usize;
        // SAFETY: `ptr` is live; `len` is a valid out-pointer. The words are
        // owned by the handle and valid until the next call on it; they are
        // copied out before this borrow of `self` ends.
        let words = unsafe {
            let data = sf_vt_snapshot(self.ptr.as_ptr(), &raw mut len);
            if data.is_null() || len < HEADER {
                return Snapshot::default();
            }
            std::slice::from_raw_parts(data, len)
        };
        decode(words)
    }

    /// Move the viewport over the scrollback. New output never moves it; the
    /// alternate screen has no scrollback, so there it stays put.
    pub fn scroll(&mut self, to: Scroll) {
        let (kind, delta) = match to {
            Scroll::Delta(d) => (0, d),
            Scroll::Top => (1, 0),
            Scroll::Bottom => (2, 0),
        };
        // SAFETY: `ptr` is live; plain values.
        unsafe { sf_vt_scroll(self.ptr.as_ptr(), kind, delta) }
    }

    /// Where the viewport is.
    pub fn scrollbar(&mut self) -> Scrollbar {
        let mut out = [0u64; 3];
        // SAFETY: `ptr` is live; `out` holds the three words the C side writes.
        let ok = unsafe { sf_vt_scrollbar(self.ptr.as_ptr(), out.as_mut_ptr()) } == 0;
        if ok {
            Scrollbar {
                total: out[0],
                offset: out[1],
                len: out[2],
            }
        } else {
            Scrollbar::default()
        }
    }

    /// The [`mode`] bits now in force.
    pub fn input_modes(&mut self) -> u32 {
        // SAFETY: `ptr` is live.
        unsafe { sf_vt_input_modes(self.ptr.as_ptr()) }
    }

    /// The mouse, as the report the program asked for; empty when it wants
    /// none of it.
    pub fn mouse(&mut self, m: Mouse) -> Vec<u8> {
        let mut buf = [0u8; 64];
        // SAFETY: `ptr` is live; `buf` is writable for its length and the C
        // side writes at most `cap` bytes, returning how many. The two enums
        // are numbered as libghostty-vt's.
        let n = unsafe {
            sf_vt_mouse(
                self.ptr.as_ptr(),
                m.action as i32,
                m.button as i32,
                m.mods,
                i32::from(m.is_held),
                m.col,
                m.row,
                buf.as_mut_ptr(),
                buf.len(),
            )
        };
        buf[..n.min(buf.len())].to_vec()
    }

    /// The bytes for a key, by the modes the program set; empty when it sends
    /// none.
    pub fn key(&mut self, k: KeyPress<'_>) -> Vec<u8> {
        let mut one = k.name.chars();
        let plain = match (one.next(), one.next()) {
            (Some(c), None) => u32::from(c),
            _ if k.name == "space" => u32::from(' '),
            _ => 0,
        };
        let mut buf = vec![0u8; 128 + k.text.len() * 4];
        // SAFETY: `ptr` is live; both strings are valid for their lengths and
        // outlive the call (the C side lets go of `text` before it returns);
        // at most `cap` bytes are written to `buf`.
        let n = unsafe {
            sf_vt_key(
                self.ptr.as_ptr(),
                k.name.as_ptr(),
                k.name.len(),
                i32::from(k.is_repeat),
                k.mods,
                k.consumed,
                k.text.as_ptr(),
                k.text.len(),
                plain,
                buf.as_mut_ptr(),
                buf.len(),
            )
        };
        buf.truncate(n);
        buf
    }

    /// Pasted text as the program gets it: without what could act as a key
    /// press, between brackets if it asked for them.
    pub fn paste(&mut self, text: &str) -> Vec<u8> {
        let mut data = text.as_bytes().to_vec();
        let mut out = vec![0u8; data.len() + 32];
        // SAFETY: `ptr` is live; `data` and `out` are writable for their
        // lengths, which is all the C side touches.
        let n = unsafe { sf_vt_paste(self.ptr.as_ptr(), data.as_mut_ptr(), data.len(), out.as_mut_ptr(), out.len()) };
        if n > out.len() {
            return Vec::new();
        }
        out.truncate(n);
        out
    }

    /// Select with the mouse at (`x`, `y`), in cells from the viewport's top
    /// left. Returns which way to go on scrolling with [`Select::Tick`]: -1
    /// up, 1 down, 0 not.
    pub fn select(&mut self, what: Select, x: f64, y: f64, is_rectangle: bool, now_ns: u64) -> i32 {
        // SAFETY: `ptr` is live; plain values, checked by the C side.
        unsafe { sf_vt_select(self.ptr.as_ptr(), what as i32, x, y, i32::from(is_rectangle), now_ns) }
    }

    /// Select everything, or nothing.
    pub fn select_all(&mut self, is_all: bool) {
        // SAFETY: `ptr` is live.
        unsafe { sf_vt_select_all(self.ptr.as_ptr(), i32::from(is_all)) }
    }

    /// The selected text.
    pub fn selected(&mut self) -> Option<String> {
        self.text(|t, len| {
            // SAFETY: see `text`.
            unsafe { sf_vt_selected(t, len) }
        })
    }

    /// The address the program gave the text at a cell of the viewport (OSC 8).
    pub fn link(&mut self, col: u16, row: u16) -> Option<String> {
        self.text(|t, len| {
            // SAFETY: see `text`.
            unsafe { sf_vt_link(t, col, row, len) }
        })
    }

    /// The folder the shell says it is in, as it said it (OSC 7).
    pub fn folder(&mut self) -> Option<String> {
        self.text(|t, len| {
            // SAFETY: see `text`.
            unsafe { sf_vt_folder(t, len) }
        })
    }

    /// Text the handle owns, copied out. `ask` gets the live handle and a valid
    /// out-pointer for the length.
    fn text(&mut self, ask: impl FnOnce(*mut SfVt, *mut usize) -> *const u8) -> Option<String> {
        let mut len = 0usize;
        let data = ask(self.ptr.as_ptr(), &raw mut len);
        if data.is_null() || len == 0 {
            return None;
        }
        // SAFETY: the C side returned `len` bytes that stay valid until the
        // next call on the handle, which can't happen before this borrow ends.
        let bytes = unsafe { std::slice::from_raw_parts(data, len) };
        Some(String::from_utf8_lossy(bytes).into_owned())
    }

    /// The characters of `count` rows from row `first`, counted from the oldest
    /// line kept (as [`Scrollbar::offset`] is).
    pub fn rows(&mut self, first: u32, count: u32) -> Rows {
        let (mut stride, mut len) = (0usize, 0usize);
        // SAFETY: `ptr` is live; both out-pointers are valid. The words stay
        // valid until the next call on the handle; `rows_of` copies them.
        let words = unsafe {
            let data = sf_vt_rows(self.ptr.as_ptr(), first, count, &raw mut stride, &raw mut len);
            if data.is_null() || len == 0 {
                return Rows::default();
            }
            std::slice::from_raw_parts(data, len)
        };
        rows_of(words, stride)
    }
}

/// Read what `sf_vt_rows` wrote: `stride` words for each row.
fn rows_of(words: &[u32], stride: usize) -> Rows {
    if stride < 2 {
        return Rows::default();
    }
    let mut rows = Rows {
        cols: stride - 1,
        ..Rows::default()
    };
    for row in words.chunks_exact(stride) {
        rows.wraps.push(row[0] != 0);
        rows.chars.extend(row[1..].iter().map(|w| match *w {
            u32::MAX => None,
            0 => Some(' '),
            cp => Some(char::from_u32(cp).unwrap_or(' ')),
        }));
    }
    rows
}

impl Drop for Vt {
    fn drop(&mut self) {
        // SAFETY: `ptr` came from `sf_vt_new` and is freed exactly once.
        unsafe { sf_vt_free(self.ptr.as_ptr()) }
    }
}

/// Parse the snapshot words (bounds-checked: a short buffer yields what fits).
fn decode(words: &[u32]) -> Snapshot {
    if words.len() < HEADER {
        return Snapshot::default();
    }
    let cols = words[0] as usize;
    let rows = words[1] as usize;
    let n = cols * rows;
    let Some(cell_words) = words.get(HEADER..HEADER + n * STRIDE) else {
        return Snapshot::default();
    };
    let extra_count = words[5] as usize;
    let extra_words = words.get(HEADER + n * STRIDE..HEADER + n * STRIDE + extra_count).unwrap_or(&[]);
    let color = |w: u32| (w & COLOR_SET != 0).then_some(w & 0x00ff_ffff);
    let mut cells = Vec::with_capacity(n);
    let mut extras = Vec::with_capacity(n);
    let mut next_extra = 0usize;
    for c in cell_words.as_chunks::<STRIDE>().0 {
        let flags = c[3];
        let count = ((flags >> flag::EXTRA_SHIFT) & 0xff) as usize;
        let mine = extra_words.get(next_extra..next_extra + count).unwrap_or(&[]);
        next_extra += count;
        extras.push(mine.iter().filter_map(|cp| char::from_u32(*cp)).collect());
        cells.push(Cell {
            codepoint: c[0],
            fg: color(c[1]),
            bg: color(c[2]),
            flags,
        });
    }
    let cursor = (words[2] != 0)
        .then(|| (words[4] as usize, words[3] as usize))
        .filter(|(r, c)| *r < rows && *c < cols);
    Snapshot {
        cols,
        rows,
        cursor,
        writes_at: (words[4] as usize, words[3] as usize),
        cells,
        extras,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_survives_a_short_buffer() {
        assert_eq!(decode(&[3, 2, 0, 0, 0, 0, 0, 0, 1]), Snapshot::default());
        let mut words = vec![1, 1, 1, 0, 0, 1, 0, 0, u32::from('e'), COLOR_SET | 0x00ff_0000, 0, 1 << flag::EXTRA_SHIFT];
        words.push(0x301);
        let s = decode(&words);
        assert_eq!(s.cursor, Some((0, 0)));
        assert_eq!(s.cells[0].fg, Some(0xff0000));
        assert_eq!(s.cells[0].bg, None);
        assert_eq!(s.extras[0], vec!['\u{301}']);
    }
}
