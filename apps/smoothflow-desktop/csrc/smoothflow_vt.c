// The C side of SmoothFlow Desktop's libghostty-vt bridge (th-872ea8).
//
// libghostty-vt owns the VT state (parser, screens, scrollback, modes); this
// file moves bytes in and a grid snapshot out, the same shape as the Android
// JNI bridge (smooai apps/smoothflow-mobile/android/app/src/main/cpp/
// ghostty_vt_jni.c). Keeping the libghostty structs (sized structs, unions,
// enums) on the C side means Rust only ever sees ints and byte pointers, so
// there is no struct layout to get wrong. src/ghostty.rs is the only Rust that
// calls in, and serializes every call for one handle (it owns it).
//
// The snapshot is ONE uint32_t array, owned by the handle and valid until the
// next call on it:
//
//   header (SF_HEADER words)
//     [0] cols  [1] rows
//     [2] cursor shown (visible AND inside the viewport)  [3] cursor x  [4] cursor y
//     (also while it is hidden: an input method composes there)
//     [5] extra-codepoint count (E)  [6] [7] reserved
//   cells (rows * cols * SF_STRIDE words): codepoint, fg, bg, flags
//     fg/bg: SF_COLOR_SET | 0xRRGGBB, or 0 for "the default colour"
//   extras (E words): the grapheme codepoints after each cell's base one, in
//     cell order; flags bits 16..23 say how many belong to that cell.
//
// The flag bits are mirrored in src/ghostty.rs — change both together.

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include <ghostty/vt.h>

#define SF_HEADER 8
#define SF_STRIDE 4
#define SF_MAX_EXTRA 15
#define SF_COLOR_SET 0x01000000u

#define SF_BOLD (1u << 0)
#define SF_ITALIC (1u << 1)
#define SF_FAINT (1u << 2)
#define SF_INVERSE (1u << 3)
#define SF_INVISIBLE (1u << 4)
#define SF_STRIKE (1u << 5)
#define SF_UNDERLINE (1u << 6)
#define SF_WIDE (1u << 7)
#define SF_SPACER (1u << 8)
#define SF_SELECTED (1u << 9)
#define SF_EXTRA_SHIFT 16

// sf_vt_input_modes bits, mirrored in src/ghostty.rs.
#define SF_MODE_MOUSE (1u << 0)
#define SF_MODE_ALT_SCREEN (1u << 1)
#define SF_MODE_ALT_SCROLL (1u << 2)
#define SF_MODE_CURSOR_KEYS (1u << 3)
#define SF_MODE_BRACKETED_PASTE (1u << 4)

// One cell is this many "pixels" wide and high for a selection: the caller
// tells positions in cells, so no font size is needed here.
#define SF_UNIT 100

typedef struct SfVt {
    GhosttyTerminal terminal;
    GhosttyRenderState render;
    GhosttyRenderStateRowIterator rows;
    GhosttyRenderStateRowCells cells;
    // Bytes the terminal wants written back to the pty (DA/DSR answers, size
    // reports) since the last sf_vt_reply_clear. Sent upstream as flow.input.
    uint8_t *reply;
    size_t reply_len;
    size_t reply_cap;
    // The last snapshot; grows to the largest one seen and is reused.
    uint32_t *snap;
    size_t snap_cap;
    uint32_t *extras;
    size_t extras_cap;
    // Reports for programs that track the mouse; made on first use.
    GhosttyMouseEncoder mouse;
    GhosttyMouseEvent mouse_event;
    // Keys, by the modes the program set; made on first use.
    GhosttyKeyEncoder keys;
    GhosttyKeyEvent key_event;
    // Clicks and drags that select, by Ghostty's own rules (word on the
    // second click, line on the third).
    GhosttySelectionGesture gesture;
    // The last text handed out (a link, a folder, rows); reused.
    uint8_t *text;
    size_t text_cap;
    uint32_t *dump;
    size_t dump_cap;
} SfVt;

static GhosttyColorRgb rgb(uint32_t v) {
    GhosttyColorRgb c = {(uint8_t)(v >> 16), (uint8_t)(v >> 8), (uint8_t)v};
    return c;
}

static uint32_t pack(GhosttyColorRgb c) { return SF_COLOR_SET | ((uint32_t)c.r << 16) | ((uint32_t)c.g << 8) | c.b; }

static void on_write_pty(GhosttyTerminal terminal, void *userdata, const uint8_t *data, size_t len) {
    (void)terminal;
    SfVt *t = (SfVt *)userdata;
    if (!t || !data || len == 0) return;
    if (t->reply_len + len > t->reply_cap) {
        size_t cap = t->reply_cap ? t->reply_cap : 256;
        while (cap < t->reply_len + len) cap *= 2;
        uint8_t *next = realloc(t->reply, cap);
        if (!next) return;
        t->reply = next;
        t->reply_cap = cap;
    }
    memcpy(t->reply + t->reply_len, data, len);
    t->reply_len += len;
}

// DA1/DA2/DA3: answer as Ghostty does (VT220 with ANSI colour). Without a
// callback libghostty-vt ignores the query and a program that waits for the
// answer (vim, some shells' prompt probes) stalls until its timeout.
static bool on_device_attributes(GhosttyTerminal terminal, void *userdata, GhosttyDeviceAttributes *out) {
    (void)terminal;
    (void)userdata;
    if (!out) return false;
    memset(out, 0, sizeof(*out));
    out->primary.conformance_level = 62;
    out->primary.features[0] = 22;
    out->primary.num_features = 1;
    out->secondary.device_type = 1;
    out->secondary.firmware_version = 10;
    out->secondary.rom_cartridge = 0;
    out->tertiary.unit_id = 0;
    return true;
}

void sf_vt_free(SfVt *t) {
    if (!t) return;
    if (t->gesture) ghostty_selection_gesture_free(t->gesture, t->terminal);
    if (t->key_event) ghostty_key_event_free(t->key_event);
    if (t->keys) ghostty_key_encoder_free(t->keys);
    if (t->mouse_event) ghostty_mouse_event_free(t->mouse_event);
    if (t->mouse) ghostty_mouse_encoder_free(t->mouse);
    if (t->cells) ghostty_render_state_row_cells_free(t->cells);
    if (t->rows) ghostty_render_state_row_iterator_free(t->rows);
    if (t->render) ghostty_render_state_free(t->render);
    if (t->terminal) ghostty_terminal_free(t->terminal);
    free(t->reply);
    free(t->snap);
    free(t->extras);
    free(t->text);
    free(t->dump);
    free(t);
}

/// Other default colours, also for what is on screen already.
void sf_vt_set_theme(SfVt *t, uint32_t fg, uint32_t bg, uint32_t cursor, const uint32_t *palette) {
    if (!t) return;
    GhosttyColorRgb cfg = rgb(fg), cbg = rgb(bg), ccursor = rgb(cursor);
    ghostty_terminal_set(t->terminal, GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND, &cfg);
    ghostty_terminal_set(t->terminal, GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND, &cbg);
    ghostty_terminal_set(t->terminal, GHOSTTY_TERMINAL_OPT_COLOR_CURSOR, &ccursor);
    if (palette) {
        GhosttyColorRgb p[256];
        for (int i = 0; i < 256; i++) p[i] = rgb(palette[i]);
        ghostty_terminal_set(t->terminal, GHOSTTY_TERMINAL_OPT_COLOR_PALETTE, p);
    }
}

/// A terminal of `cols` x `rows` with `scrollback` lines of history, on the
/// given theme (`palette` is 256 0xRRGGBB entries). NULL on failure.
SfVt *sf_vt_new(uint16_t cols, uint16_t rows, size_t scrollback, uint32_t fg, uint32_t bg, uint32_t cursor, const uint32_t *palette) {
    if (cols == 0 || rows == 0) return NULL;
    SfVt *t = calloc(1, sizeof(SfVt));
    if (!t) return NULL;
    GhosttyTerminalOptions opts;
    memset(&opts, 0, sizeof(opts));
    opts.cols = cols;
    opts.rows = rows;
    opts.max_scrollback = scrollback;
    if (ghostty_terminal_new(NULL, &t->terminal, opts) != GHOSTTY_SUCCESS || ghostty_render_state_new(NULL, &t->render) != GHOSTTY_SUCCESS ||
        ghostty_render_state_row_iterator_new(NULL, &t->rows) != GHOSTTY_SUCCESS || ghostty_render_state_row_cells_new(NULL, &t->cells) != GHOSTTY_SUCCESS) {
        sf_vt_free(t);
        return NULL;
    }
    ghostty_terminal_set(t->terminal, GHOSTTY_TERMINAL_OPT_USERDATA, t);
    ghostty_terminal_set(t->terminal, GHOSTTY_TERMINAL_OPT_WRITE_PTY, (const void *)on_write_pty);
    ghostty_terminal_set(t->terminal, GHOSTTY_TERMINAL_OPT_DEVICE_ATTRIBUTES, (const void *)on_device_attributes);
    sf_vt_set_theme(t, fg, bg, cursor, palette);
    return t;
}

void sf_vt_write(SfVt *t, const uint8_t *data, size_t len) {
    if (!t || !data || len == 0) return;
    ghostty_terminal_vt_write(t->terminal, data, len);
}

/// 0 on success.
int sf_vt_resize(SfVt *t, uint16_t cols, uint16_t rows, uint32_t cell_w, uint32_t cell_h) {
    if (!t || cols == 0 || rows == 0) return -1;
    return ghostty_terminal_resize(t->terminal, cols, rows, cell_w ? cell_w : 1, cell_h ? cell_h : 1) == GHOSTTY_SUCCESS ? 0 : -1;
}

/// The pending reply bytes; valid until the next call on `t`.
const uint8_t *sf_vt_reply(const SfVt *t, size_t *len) {
    if (!t || !len) return NULL;
    *len = t->reply_len;
    return t->reply;
}

void sf_vt_reply_clear(SfVt *t) {
    if (t) t->reply_len = 0;
}

static int push_extra(SfVt *t, size_t *count, uint32_t cp) {
    if (*count >= t->extras_cap) {
        size_t cap = t->extras_cap ? t->extras_cap * 2 : 64;
        uint32_t *next = realloc(t->extras, cap * sizeof(uint32_t));
        if (!next) return 0;
        t->extras = next;
        t->extras_cap = cap;
    }
    t->extras[(*count)++] = cp;
    return 1;
}

/// Snapshot the viewport (format at the top of this file). Returns the words
/// and their count, valid until the next call on `t`; NULL on failure.
const uint32_t *sf_vt_snapshot(SfVt *t, size_t *len) {
    if (!t || !len) return NULL;
    *len = 0;
    if (ghostty_render_state_update(t->render, t->terminal) != GHOSTTY_SUCCESS) return NULL;

    uint16_t cols = 0, rows = 0;
    ghostty_render_state_get(t->render, GHOSTTY_RENDER_STATE_DATA_COLS, &cols);
    ghostty_render_state_get(t->render, GHOSTTY_RENDER_STATE_DATA_ROWS, &rows);
    if (cols == 0 || rows == 0) return NULL;

    size_t cell_words = (size_t)cols * rows * SF_STRIDE;
    if (SF_HEADER + cell_words > t->snap_cap) {
        uint32_t *next = realloc(t->snap, (SF_HEADER + cell_words) * sizeof(uint32_t));
        if (!next) return NULL;
        t->snap = next;
        t->snap_cap = SF_HEADER + cell_words;
    }
    uint32_t *buf = t->snap;
    memset(buf, 0, (SF_HEADER + cell_words) * sizeof(uint32_t));

    bool visible = false, in_view = false, wide_tail = false;
    uint16_t cx = 0, cy = 0;
    ghostty_render_state_get(t->render, GHOSTTY_RENDER_STATE_DATA_CURSOR_VISIBLE, &visible);
    ghostty_render_state_get(t->render, GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_HAS_VALUE, &in_view);
    if (in_view) {
        ghostty_render_state_get(t->render, GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_X, &cx);
        ghostty_render_state_get(t->render, GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_Y, &cy);
        ghostty_render_state_get(t->render, GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_WIDE_TAIL, &wide_tail);
        // On the tail of a wide char the cursor covers the whole char.
        if (wide_tail && cx > 0) cx--;
    }
    buf[0] = cols;
    buf[1] = rows;
    buf[2] = (visible && in_view) ? 1 : 0;
    buf[3] = cx;
    buf[4] = cy;

    size_t extra_count = 0;
    if (ghostty_render_state_get(t->render, GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR, &t->rows) == GHOSTTY_SUCCESS) {
        uint16_t y = 0;
        while (y < rows && ghostty_render_state_row_iterator_next(t->rows)) {
            if (ghostty_render_state_row_get(t->rows, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS, &t->cells) != GHOSTTY_SUCCESS) {
                y++;
                continue;
            }
            GhosttyRenderStateRowSelection chosen = GHOSTTY_INIT_SIZED(GhosttyRenderStateRowSelection);
            bool has_chosen = ghostty_render_state_row_get(t->rows, GHOSTTY_RENDER_STATE_ROW_DATA_SELECTION, &chosen) == GHOSTTY_SUCCESS;
            uint16_t x = 0;
            while (x < cols && ghostty_render_state_row_cells_next(t->cells)) {
                uint32_t *c = buf + SF_HEADER + ((size_t)y * cols + x) * SF_STRIDE;
                uint32_t flags = has_chosen && x >= chosen.start_x && x <= chosen.end_x ? SF_SELECTED : 0;

                GhosttyCell raw = 0;
                if (ghostty_render_state_row_cells_get(t->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_RAW, &raw) == GHOSTTY_SUCCESS) {
                    GhosttyCellWide wide = GHOSTTY_CELL_WIDE_NARROW;
                    ghostty_cell_get(raw, GHOSTTY_CELL_DATA_WIDE, &wide);
                    if (wide == GHOSTTY_CELL_WIDE_WIDE) flags |= SF_WIDE;
                    if (wide == GHOSTTY_CELL_WIDE_SPACER_TAIL || wide == GHOSTTY_CELL_WIDE_SPACER_HEAD) flags |= SF_SPACER;
                }

                uint32_t glen = 0;
                ghostty_render_state_row_cells_get(t->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_LEN, &glen);
                if (glen > 0) {
                    uint32_t cps[SF_MAX_EXTRA + 1];
                    if (glen <= SF_MAX_EXTRA + 1) {
                        ghostty_render_state_row_cells_get(t->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF, cps);
                        c[0] = cps[0];
                        uint32_t extra = 0;
                        for (uint32_t i = 1; i < glen; i++)
                            if (push_extra(t, &extra_count, cps[i])) extra++;
                        flags |= extra << SF_EXTRA_SHIFT;
                    } else {
                        // A grapheme longer than we keep: draw its base codepoint only.
                        uint32_t *heap = malloc(glen * sizeof(uint32_t));
                        if (heap) {
                            ghostty_render_state_row_cells_get(t->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF, heap);
                            c[0] = heap[0];
                            free(heap);
                        }
                    }
                }

                bool has_style = false;
                ghostty_render_state_row_cells_get(t->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_HAS_STYLING, &has_style);
                if (has_style) {
                    GhosttyStyle st = GHOSTTY_INIT_SIZED(GhosttyStyle);
                    if (ghostty_render_state_row_cells_get(t->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE, &st) == GHOSTTY_SUCCESS) {
                        if (st.bold) flags |= SF_BOLD;
                        if (st.italic) flags |= SF_ITALIC;
                        if (st.faint) flags |= SF_FAINT;
                        if (st.inverse) flags |= SF_INVERSE;
                        if (st.invisible) flags |= SF_INVISIBLE;
                        if (st.strikethrough) flags |= SF_STRIKE;
                        if (st.underline != 0) flags |= SF_UNDERLINE;
                    }
                }
                GhosttyColorRgb fg, bg;
                if (ghostty_render_state_row_cells_get(t->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_FG_COLOR, &fg) == GHOSTTY_SUCCESS) c[1] = pack(fg);
                if (ghostty_render_state_row_cells_get(t->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR, &bg) == GHOSTTY_SUCCESS) c[2] = pack(bg);
                c[3] = flags;
                x++;
            }
            bool clean = false;
            ghostty_render_state_row_set(t->rows, GHOSTTY_RENDER_STATE_ROW_OPTION_DIRTY, &clean);
            y++;
        }
    }
    GhosttyRenderStateDirty clean_state = GHOSTTY_RENDER_STATE_DIRTY_FALSE;
    ghostty_render_state_set(t->render, GHOSTTY_RENDER_STATE_OPTION_DIRTY, &clean_state);

    buf[5] = (uint32_t)extra_count;
    // Extras go after the cells, in the same buffer, so Rust reads one slice.
    size_t total = SF_HEADER + cell_words + extra_count;
    if (total > t->snap_cap) {
        uint32_t *next = realloc(t->snap, total * sizeof(uint32_t));
        if (!next) {
            buf[5] = 0;
            *len = SF_HEADER + cell_words;
            return t->snap;
        }
        t->snap = next;
        t->snap_cap = total;
    }
    if (extra_count) memcpy(t->snap + SF_HEADER + cell_words, t->extras, extra_count * sizeof(uint32_t));
    *len = total;
    return t->snap;
}

/// Move the viewport over the scrollback: `kind` 0 by `delta` rows (up is
/// negative), 1 to the top, 2 back to the bottom (the active area).
void sf_vt_scroll(SfVt *t, int kind, intptr_t delta) {
    if (!t) return;
    GhosttyTerminalScrollViewport s;
    memset(&s, 0, sizeof(s));
    switch (kind) {
    case 1: s.tag = GHOSTTY_SCROLL_VIEWPORT_TOP; break;
    case 2: s.tag = GHOSTTY_SCROLL_VIEWPORT_BOTTOM; break;
    default:
        s.tag = GHOSTTY_SCROLL_VIEWPORT_DELTA;
        s.value.delta = delta;
        break;
    }
    ghostty_terminal_scroll_viewport(t->terminal, s);
}

/// Where the viewport sits: out[0] rows in all (scrollback + screen),
/// out[1] the viewport's first row among them, out[2] the viewport's rows.
/// 0 on success.
int sf_vt_scrollbar(SfVt *t, uint64_t *out) {
    if (!t || !out) return -1;
    GhosttyTerminalScrollbar sb;
    memset(&sb, 0, sizeof(sb));
    if (ghostty_terminal_get(t->terminal, GHOSTTY_TERMINAL_DATA_SCROLLBAR, &sb) != GHOSTTY_SUCCESS) return -1;
    out[0] = sb.total;
    out[1] = sb.offset;
    out[2] = sb.len;
    return 0;
}

/// What a wheel and the arrow keys should do (SF_MODE_* bits): the program
/// tracks the mouse, the alternate screen is up, alternate scroll (1007) is
/// on, application cursor keys (DECCKM) are on.
uint32_t sf_vt_input_modes(SfVt *t) {
    if (!t) return 0;
    uint32_t bits = 0;
    bool on = false;
    if (ghostty_terminal_get(t->terminal, GHOSTTY_TERMINAL_DATA_MOUSE_TRACKING, &on) == GHOSTTY_SUCCESS && on) bits |= SF_MODE_MOUSE;
    GhosttyTerminalScreen screen = GHOSTTY_TERMINAL_SCREEN_PRIMARY;
    if (ghostty_terminal_get(t->terminal, GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN, &screen) == GHOSTTY_SUCCESS && screen == GHOSTTY_TERMINAL_SCREEN_ALTERNATE)
        bits |= SF_MODE_ALT_SCREEN;
    on = false;
    if (ghostty_terminal_mode_get(t->terminal, GHOSTTY_MODE_ALT_SCROLL, &on) == GHOSTTY_SUCCESS && on) bits |= SF_MODE_ALT_SCROLL;
    on = false;
    if (ghostty_terminal_mode_get(t->terminal, GHOSTTY_MODE_DECCKM, &on) == GHOSTTY_SUCCESS && on) bits |= SF_MODE_CURSOR_KEYS;
    on = false;
    if (ghostty_terminal_mode_get(t->terminal, GHOSTTY_MODE_BRACKETED_PASTE, &on) == GHOSTTY_SUCCESS && on) bits |= SF_MODE_BRACKETED_PASTE;
    return bits;
}

/// The mouse at cell (`col`, `row`), encoded the way the program asked for
/// (format and tracking mode come from the terminal). `action` and `button`
/// are GhosttyMouseAction and GhosttyMouseButton (0: no button), `mods`
/// GhosttyMods, `held` whether any button is down. Returns the bytes written to
/// `out`, 0 when the program wants none of it (or `cap` is too small).
size_t sf_vt_mouse(SfVt *t, int action, int button, uint16_t mods, int held, uint16_t col, uint16_t row, uint8_t *out, size_t cap) {
    if (!t || !out || cap == 0) return 0;
    if (!t->mouse && ghostty_mouse_encoder_new(NULL, &t->mouse) != GHOSTTY_SUCCESS) return 0;
    if (!t->mouse_event && ghostty_mouse_event_new(NULL, &t->mouse_event) != GHOSTTY_SUCCESS) return 0;
    uint16_t cols = 0, rows = 0;
    ghostty_terminal_get(t->terminal, GHOSTTY_TERMINAL_DATA_COLS, &cols);
    ghostty_terminal_get(t->terminal, GHOSTTY_TERMINAL_DATA_ROWS, &rows);
    if (cols == 0 || rows == 0) return 0;
    if (col >= cols) col = cols - 1;
    if (row >= rows) row = rows - 1;
    ghostty_mouse_encoder_setopt_from_terminal(t->mouse, t->terminal);
    // Positions in cells: one "pixel" per cell, no padding.
    GhosttyMouseEncoderSize size;
    memset(&size, 0, sizeof(size));
    size.size = sizeof(size);
    size.screen_width = cols;
    size.screen_height = rows;
    size.cell_width = 1;
    size.cell_height = 1;
    ghostty_mouse_encoder_setopt(t->mouse, GHOSTTY_MOUSE_ENCODER_OPT_SIZE, &size);
    bool any = held != 0;
    ghostty_mouse_encoder_setopt(t->mouse, GHOSTTY_MOUSE_ENCODER_OPT_ANY_BUTTON_PRESSED, &any);
    ghostty_mouse_event_set_action(t->mouse_event, (GhosttyMouseAction)action);
    if (button)
        ghostty_mouse_event_set_button(t->mouse_event, (GhosttyMouseButton)button);
    else
        ghostty_mouse_event_clear_button(t->mouse_event);
    ghostty_mouse_event_set_mods(t->mouse_event, mods);
    GhosttyMousePosition pos = {(float)col + 0.5f, (float)row + 0.5f};
    ghostty_mouse_event_set_position(t->mouse_event, pos);
    size_t len = 0;
    if (ghostty_mouse_encoder_encode(t->mouse, t->mouse_event, (char *)out, cap, &len) != GHOSTTY_SUCCESS) return 0;
    return len;
}

typedef struct SfKeyName {
    const char *name;
    GhosttyKey key;
} SfKeyName;

static GhosttyKey key_named(const char *name, size_t len) {
    static const SfKeyName names[] = {
        {"enter", GHOSTTY_KEY_ENTER},         {"backspace", GHOSTTY_KEY_BACKSPACE},
        {"tab", GHOSTTY_KEY_TAB},             {"escape", GHOSTTY_KEY_ESCAPE},
        {"space", GHOSTTY_KEY_SPACE},         {" ", GHOSTTY_KEY_SPACE},
        {"up", GHOSTTY_KEY_ARROW_UP},         {"down", GHOSTTY_KEY_ARROW_DOWN},
        {"left", GHOSTTY_KEY_ARROW_LEFT},     {"right", GHOSTTY_KEY_ARROW_RIGHT},
        {"home", GHOSTTY_KEY_HOME},           {"end", GHOSTTY_KEY_END},
        {"pageup", GHOSTTY_KEY_PAGE_UP},      {"pagedown", GHOSTTY_KEY_PAGE_DOWN},
        {"insert", GHOSTTY_KEY_INSERT},       {"delete", GHOSTTY_KEY_DELETE},
        {"`", GHOSTTY_KEY_BACKQUOTE},         {"\\", GHOSTTY_KEY_BACKSLASH},
        {"[", GHOSTTY_KEY_BRACKET_LEFT},      {"]", GHOSTTY_KEY_BRACKET_RIGHT},
        {",", GHOSTTY_KEY_COMMA},             {"=", GHOSTTY_KEY_EQUAL},
        {"-", GHOSTTY_KEY_MINUS},             {".", GHOSTTY_KEY_PERIOD},
        {"'", GHOSTTY_KEY_QUOTE},             {";", GHOSTTY_KEY_SEMICOLON},
        {"/", GHOSTTY_KEY_SLASH},
    };
    if (len == 1 && name[0] >= 'a' && name[0] <= 'z') return (GhosttyKey)(GHOSTTY_KEY_A + (name[0] - 'a'));
    if (len == 1 && name[0] >= '0' && name[0] <= '9') return (GhosttyKey)(GHOSTTY_KEY_DIGIT_0 + (name[0] - '0'));
    if ((len == 2 || len == 3) && name[0] == 'f' && name[1] >= '1' && name[1] <= '9') {
        int n = name[1] - '0';
        if (len == 3) n = name[2] >= '0' && name[2] <= '9' ? n * 10 + (name[2] - '0') : 0;
        if (n >= 1 && n <= 25) return (GhosttyKey)(GHOSTTY_KEY_F1 + (n - 1));
    }
    for (size_t i = 0; i < sizeof(names) / sizeof(names[0]); i++)
        if (strlen(names[i].name) == len && memcmp(names[i].name, name, len) == 0) return names[i].key;
    return GHOSTTY_KEY_UNIDENTIFIED;
}

/// A key that went down, as the program wants it told (cursor key mode, the
/// Kitty keyboard protocol, modifyOtherKeys: all from the terminal). `name` is
/// the key's name without modifiers, `text` what it types if anything, `plain`
/// the codepoint it types without modifiers (0: none), `mods` GhosttyMods.
/// Returns the bytes written to `out`, 0 when the key sends nothing.
size_t sf_vt_key(SfVt *t, const char *name, size_t name_len, int repeat, uint16_t mods, uint16_t consumed, const char *text, size_t text_len,
                 uint32_t plain, uint8_t *out, size_t cap) {
    if (!t || !name || !out || cap == 0) return 0;
    if (!t->keys && ghostty_key_encoder_new(NULL, &t->keys) != GHOSTTY_SUCCESS) return 0;
    if (!t->key_event && ghostty_key_event_new(NULL, &t->key_event) != GHOSTTY_SUCCESS) return 0;
    ghostty_key_encoder_setopt_from_terminal(t->keys, t->terminal);
    GhosttyOptionAsAlt alt = GHOSTTY_OPTION_AS_ALT_TRUE;
    ghostty_key_encoder_setopt(t->keys, GHOSTTY_KEY_ENCODER_OPT_MACOS_OPTION_AS_ALT, &alt);
    ghostty_key_event_set_action(t->key_event, repeat ? GHOSTTY_KEY_ACTION_REPEAT : GHOSTTY_KEY_ACTION_PRESS);
    ghostty_key_event_set_key(t->key_event, key_named(name, name_len));
    ghostty_key_event_set_mods(t->key_event, mods);
    ghostty_key_event_set_consumed_mods(t->key_event, consumed);
    ghostty_key_event_set_composing(t->key_event, false);
    ghostty_key_event_set_utf8(t->key_event, text_len ? text : NULL, text_len);
    ghostty_key_event_set_unshifted_codepoint(t->key_event, plain);
    size_t len = 0;
    GhosttyResult done = ghostty_key_encoder_encode(t->keys, t->key_event, (char *)out, cap, &len);
    // The event keeps the pointer, not the text.
    ghostty_key_event_set_utf8(t->key_event, NULL, 0);
    if (done != GHOSTTY_SUCCESS) return 0;
    // Ctrl+[, Ctrl+I and Ctrl+M are Escape, Tab and Return to a program that
    // never asked to tell them apart (vim's users press Ctrl+[ all day).
    uint8_t kitty = 0;
    ghostty_terminal_get(t->terminal, GHOSTTY_TERMINAL_DATA_KITTY_KEYBOARD_FLAGS, &kitty);
    if (kitty == 0 && mods == GHOSTTY_MODS_CTRL && len > 4 && memcmp(out + len - 3, ";5u", 3) == 0 && (plain == '[' || plain == 'i' || plain == 'm')) {
        out[0] = plain & 0x1f;
        return 1;
    }
    return len;
}

/// Text on its way into the program: what could act as a key press taken out,
/// between brackets if the program asked for that. `data` is changed. Returns
/// how many bytes it takes; written to `out` only if they fit in `cap`.
size_t sf_vt_paste(SfVt *t, char *data, size_t len, char *out, size_t cap) {
    if (!t || !data || !out) return 0;
    bool bracketed = false;
    ghostty_terminal_mode_get(t->terminal, GHOSTTY_MODE_BRACKETED_PASTE, &bracketed);
    size_t written = 0;
    ghostty_paste_encode(data, len, bracketed, out, cap, &written);
    return written;
}

static bool ref_at(SfVt *t, GhosttyPointTag tag, uint16_t x, uint32_t y, GhosttyGridRef *out) {
    GhosttyPoint p;
    memset(&p, 0, sizeof(p));
    p.tag = tag;
    p.value.coordinate.x = x;
    p.value.coordinate.y = y;
    memset(out, 0, sizeof(*out));
    out->size = sizeof(*out);
    return ghostty_terminal_grid_ref(t->terminal, p, out) == GHOSTTY_SUCCESS;
}

static void install(SfVt *t, GhosttyResult found, const GhosttySelection *sel) {
    ghostty_terminal_set(t->terminal, GHOSTTY_TERMINAL_OPT_SELECTION, found == GHOSTTY_SUCCESS ? sel : NULL);
}

/// A selecting click or drag at (`x`, `y`), in cells from the viewport's top
/// left (may lie outside it while dragging). `kind`: 0 press, 1 drag, 2 release,
/// 3 a tick of scrolling because the pointer is held above or below. `now_ns` is
/// a clock that only goes forward (clicks in quick succession select a word,
/// then a line). Returns which way to keep scrolling: -1 up, 1 down, 0 not.
int sf_vt_select(SfVt *t, int kind, double x, double y, int rectangle, uint64_t now_ns) {
    if (!t) return 0;
    if (!t->gesture && ghostty_selection_gesture_new(NULL, &t->gesture) != GHOSTTY_SUCCESS) return 0;
    uint16_t cols = 0, rows = 0;
    ghostty_terminal_get(t->terminal, GHOSTTY_TERMINAL_DATA_COLS, &cols);
    ghostty_terminal_get(t->terminal, GHOSTTY_TERMINAL_DATA_ROWS, &rows);
    if (cols == 0 || rows == 0) return 0;
    static const GhosttySelectionGestureEventType types[] = {
        GHOSTTY_SELECTION_GESTURE_EVENT_TYPE_PRESS,
        GHOSTTY_SELECTION_GESTURE_EVENT_TYPE_DRAG,
        GHOSTTY_SELECTION_GESTURE_EVENT_TYPE_RELEASE,
        GHOSTTY_SELECTION_GESTURE_EVENT_TYPE_AUTOSCROLL_TICK,
    };
    if (kind < 0 || kind > 3) return 0;
    GhosttySelectionGestureEvent ev = NULL;
    if (ghostty_selection_gesture_event_new(NULL, &ev, types[kind]) != GHOSTTY_SUCCESS) return 0;

    uint16_t cx = x <= 0 ? 0 : x >= cols ? (uint16_t)(cols - 1) : (uint16_t)x;
    uint16_t cy = y <= 0 ? 0 : y >= rows ? (uint16_t)(rows - 1) : (uint16_t)y;
    GhosttyGridRef ref;
    GhosttySurfacePosition pos = {x * SF_UNIT, y * SF_UNIT};
    if (kind != 3 && ref_at(t, GHOSTTY_POINT_TAG_VIEWPORT, cx, cy, &ref)) ghostty_selection_gesture_event_set(ev, GHOSTTY_SELECTION_GESTURE_EVENT_OPT_REF, &ref);
    if (kind != 2) ghostty_selection_gesture_event_set(ev, GHOSTTY_SELECTION_GESTURE_EVENT_OPT_POSITION, &pos);
    if (kind == 0) {
        double near = SF_UNIT;
        uint64_t soon = 500000000ull;
        ghostty_selection_gesture_event_set(ev, GHOSTTY_SELECTION_GESTURE_EVENT_OPT_REPEAT_DISTANCE, &near);
        ghostty_selection_gesture_event_set(ev, GHOSTTY_SELECTION_GESTURE_EVENT_OPT_TIME_NS, &now_ns);
        ghostty_selection_gesture_event_set(ev, GHOSTTY_SELECTION_GESTURE_EVENT_OPT_REPEAT_INTERVAL_NS, &soon);
    }
    if (kind == 1 || kind == 3) {
        bool rect = rectangle != 0;
        GhosttySelectionGestureGeometry geometry = {cols, SF_UNIT, 0, (uint32_t)rows * SF_UNIT};
        ghostty_selection_gesture_event_set(ev, GHOSTTY_SELECTION_GESTURE_EVENT_OPT_RECTANGLE, &rect);
        ghostty_selection_gesture_event_set(ev, GHOSTTY_SELECTION_GESTURE_EVENT_OPT_GEOMETRY, &geometry);
    }
    if (kind == 3) {
        GhosttyPointCoordinate at = {cx, cy};
        ghostty_selection_gesture_event_set(ev, GHOSTTY_SELECTION_GESTURE_EVENT_OPT_VIEWPORT, &at);
    }
    GhosttySelection sel = GHOSTTY_INIT_SIZED(GhosttySelection);
    GhosttyResult found = ghostty_selection_gesture_event(t->gesture, t->terminal, ev, &sel);
    ghostty_selection_gesture_event_free(ev);
    if (kind != 2) install(t, found, &sel);
    GhosttySelectionGestureAutoscroll way = GHOSTTY_SELECTION_GESTURE_AUTOSCROLL_NONE;
    if (kind == 2 || ghostty_selection_gesture_get(t->gesture, t->terminal, GHOSTTY_SELECTION_GESTURE_DATA_AUTOSCROLL, &way) != GHOSTTY_SUCCESS) return 0;
    return way == GHOSTTY_SELECTION_GESTURE_AUTOSCROLL_UP ? -1 : way == GHOSTTY_SELECTION_GESTURE_AUTOSCROLL_DOWN ? 1 : 0;
}

/// Select everything there is, or (`all` 0) nothing.
void sf_vt_select_all(SfVt *t, int all) {
    if (!t) return;
    GhosttySelection sel = GHOSTTY_INIT_SIZED(GhosttySelection);
    install(t, all ? ghostty_terminal_select_all(t->terminal, &sel) : GHOSTTY_NO_VALUE, &sel);
}

/// Room for `len` bytes of text.
static uint8_t *text_room(SfVt *t, size_t len) {
    if (len > t->text_cap) {
        uint8_t *next = realloc(t->text, len);
        if (!next) return NULL;
        t->text = next;
        t->text_cap = len;
    }
    return t->text;
}

/// The selected text, wrapped lines joined and blanks at their ends dropped.
/// Valid until the next call on `t`; NULL when nothing is selected.
const uint8_t *sf_vt_selected(SfVt *t, size_t *len) {
    if (!t || !len) return NULL;
    *len = 0;
    GhosttyTerminalSelectionFormatOptions how = GHOSTTY_INIT_SIZED(GhosttyTerminalSelectionFormatOptions);
    how.emit = GHOSTTY_FORMATTER_FORMAT_PLAIN;
    how.unwrap = true;
    how.trim = true;
    uint8_t *found = NULL;
    size_t n = 0;
    if (ghostty_terminal_selection_format_alloc(t->terminal, NULL, how, &found, &n) != GHOSTTY_SUCCESS || !found) return NULL;
    uint8_t *mine = n ? text_room(t, n) : NULL;
    if (mine) {
        memcpy(mine, found, n);
        *len = n;
    }
    ghostty_free(NULL, found, n);
    return mine;
}

/// The address the program gave the text at a cell of the viewport (OSC 8).
/// Valid until the next call on `t`; NULL without one.
const uint8_t *sf_vt_link(SfVt *t, uint16_t col, uint16_t row, size_t *len) {
    if (!t || !len) return NULL;
    *len = 0;
    GhosttyGridRef ref;
    if (!ref_at(t, GHOSTTY_POINT_TAG_VIEWPORT, col, row, &ref)) return NULL;
    size_t n = 0;
    ghostty_grid_ref_hyperlink_uri(&ref, NULL, 0, &n);
    uint8_t *mine = n ? text_room(t, n) : NULL;
    if (!mine || ghostty_grid_ref_hyperlink_uri(&ref, mine, n, &n) != GHOSTTY_SUCCESS) return NULL;
    *len = n;
    return mine;
}

/// The folder the shell says it is in, as it said it (OSC 7: a file:// URL;
/// others a bare path). Valid until the next call on `t`.
const uint8_t *sf_vt_folder(SfVt *t, size_t *len) {
    if (!t || !len) return NULL;
    *len = 0;
    GhosttyString s;
    memset(&s, 0, sizeof(s));
    if (ghostty_terminal_get(t->terminal, GHOSTTY_TERMINAL_DATA_PWD, &s) != GHOSTTY_SUCCESS || !s.ptr || s.len == 0) return NULL;
    uint8_t *mine = text_room(t, s.len);
    if (!mine) return NULL;
    memcpy(mine, s.ptr, s.len);
    *len = s.len;
    return mine;
}

/// The characters of `count` rows from row `first`, counted from the oldest line
/// kept (as in sf_vt_scrollbar). For each row one word that says whether it goes
/// on in the next one, then one per column: the base codepoint, 0 for an empty
/// cell, UINT32_MAX for the second half of a wide character. Returns the words,
/// how many a row has (`stride`) and their count, valid until the next call on
/// `t`; NULL when there are none.
const uint32_t *sf_vt_rows(SfVt *t, uint32_t first, uint32_t count, size_t *stride, size_t *len) {
    if (!t || !stride || !len) return NULL;
    *len = 0;
    *stride = 0;
    uint16_t cols = 0;
    ghostty_terminal_get(t->terminal, GHOSTTY_TERMINAL_DATA_COLS, &cols);
    if (cols == 0 || count == 0) return NULL;
    size_t need = (size_t)count * ((size_t)cols + 1);
    if (need > t->dump_cap) {
        uint32_t *next = realloc(t->dump, need * sizeof(uint32_t));
        if (!next) return NULL;
        t->dump = next;
        t->dump_cap = need;
    }
    memset(t->dump, 0, need * sizeof(uint32_t));
    uint32_t y = 0;
    for (; y < count; y++) {
        GhosttyGridRef ref;
        if (!ref_at(t, GHOSTTY_POINT_TAG_SCREEN, 0, first + y, &ref)) break;
        uint32_t *line = t->dump + (size_t)y * ((size_t)cols + 1);
        GhosttyRow row = 0;
        bool wraps = false;
        if (ghostty_grid_ref_row(&ref, &row) == GHOSTTY_SUCCESS) ghostty_row_get(row, GHOSTTY_ROW_DATA_WRAP, &wraps);
        line[0] = wraps ? 1 : 0;
        for (uint16_t x = 0; x < cols; x++) {
            // The cells of a row are on one page, so only the column moves.
            ref.x = x;
            GhosttyCell cell = 0;
            if (ghostty_grid_ref_cell(&ref, &cell) != GHOSTTY_SUCCESS) continue;
            GhosttyCellWide wide = GHOSTTY_CELL_WIDE_NARROW;
            ghostty_cell_get(cell, GHOSTTY_CELL_DATA_WIDE, &wide);
            uint32_t cp = 0;
            ghostty_cell_get(cell, GHOSTTY_CELL_DATA_CODEPOINT, &cp);
            line[1 + x] = wide == GHOSTTY_CELL_WIDE_SPACER_TAIL || wide == GHOSTTY_CELL_WIDE_SPACER_HEAD ? UINT32_MAX : cp;
        }
    }
    *stride = (size_t)cols + 1;
    *len = (size_t)y * *stride;
    return y ? t->dump : NULL;
}
