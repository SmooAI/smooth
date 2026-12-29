// JNI bridge from SmoothFlow Android to libghostty-vt (th-ce191b).
//
// libghostty-vt owns the VT state (parser, screen, scrollback, modes); this
// file only moves bytes in and a grid snapshot out. Kotlin serializes every
// call for one handle on a single thread (GhosttyTerminalModel's executor),
// so nothing here locks.
//
// The snapshot is ONE int[] so a frame costs one JNI crossing:
//
//   header (SF_HEADER ints)
//     [0] cols  [1] rows
//     [2] cursor shown (visible AND inside the viewport)  [3] cursor x  [4] cursor y
//     [5] cursor style (GhosttyRenderStateCursorVisualStyle)
//     [6] default fg 0xRRGGBB  [7] default bg 0xRRGGBB
//     [8] extra-codepoint count (E)  [9] reserved
//   cells (rows * cols * 4 ints): codepoint, fg (-1 = default), bg (-1 = default), flags
//   extras (E ints): the grapheme codepoints after each cell's base codepoint,
//     in cell order; flags bits 16..23 say how many belong to that cell.
//
// The flag bits are mirrored in GhosttyScreenDecoder.kt — change both together.

#include <jni.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <ghostty/vt.h>

#define SF_HEADER 10
#define SF_STRIDE 4
#define SF_MAX_EXTRA 15

#define SF_BOLD (1 << 0)
#define SF_ITALIC (1 << 1)
#define SF_FAINT (1 << 2)
#define SF_INVERSE (1 << 3)
#define SF_INVISIBLE (1 << 4)
#define SF_STRIKE (1 << 5)
#define SF_UNDERLINE (1 << 6)
#define SF_WIDE (1 << 7)
#define SF_SPACER (1 << 8)
#define SF_EXTRA_SHIFT 16

typedef struct {
    GhosttyTerminal terminal;
    GhosttyRenderState render;
    GhosttyRenderStateRowIterator rows;
    GhosttyRenderStateRowCells cells;
    // Bytes the terminal wants to write back to the pty (DA/DSR answers,
    // size reports) during the current call. Returned to Kotlin as flow.input.
    uint8_t *reply;
    size_t reply_len;
    size_t reply_cap;
    // Grows to the largest snapshot seen; reused every frame.
    uint32_t *extras;
    size_t extras_cap;
} SfTerm;

static GhosttyColorRgb rgb(uint32_t v) {
    GhosttyColorRgb c = {(uint8_t)(v >> 16), (uint8_t)(v >> 8), (uint8_t)v};
    return c;
}

static jint pack(GhosttyColorRgb c) { return (jint)(((uint32_t)c.r << 16) | ((uint32_t)c.g << 8) | c.b); }

static void on_write_pty(GhosttyTerminal terminal, void *userdata, const uint8_t *data, size_t len) {
    (void)terminal;
    SfTerm *t = (SfTerm *)userdata;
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

// Foreground, background, cursor, then the 16 named colours.
#define THEME_COLORS 19

static void apply_theme(GhosttyTerminal terminal, const jint colors[THEME_COLORS]) {
    GhosttyColorRgb fg = rgb((uint32_t)colors[0]), bg = rgb((uint32_t)colors[1]), cursor = rgb((uint32_t)colors[2]);
    ghostty_terminal_set(terminal, GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND, &fg);
    ghostty_terminal_set(terminal, GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND, &bg);
    ghostty_terminal_set(terminal, GHOSTTY_TERMINAL_OPT_COLOR_CURSOR, &cursor);
    // xterm's 256 palette with the 16 ANSI slots on the theme: a 6x6x6 cube, then 24 greys.
    GhosttyColorRgb palette[256];
    for (int i = 0; i < 16; i++) palette[i] = rgb((uint32_t)colors[3 + i]);
    for (int i = 16; i < 232; i++) {
        int n = i - 16;
        int r = n / 36, g = (n / 6) % 6, b = n % 6;
        palette[i].r = (uint8_t)(r ? 55 + r * 40 : 0);
        palette[i].g = (uint8_t)(g ? 55 + g * 40 : 0);
        palette[i].b = (uint8_t)(b ? 55 + b * 40 : 0);
    }
    for (int i = 232; i < 256; i++) {
        uint8_t v = (uint8_t)(8 + (i - 232) * 10);
        palette[i].r = palette[i].g = palette[i].b = v;
    }
    ghostty_terminal_set(terminal, GHOSTTY_TERMINAL_OPT_COLOR_PALETTE, palette);
}

static void free_term(SfTerm *t) {
    if (!t) return;
    if (t->cells) ghostty_render_state_row_cells_free(t->cells);
    if (t->rows) ghostty_render_state_row_iterator_free(t->rows);
    if (t->render) ghostty_render_state_free(t->render);
    if (t->terminal) ghostty_terminal_free(t->terminal);
    free(t->reply);
    free(t->extras);
    free(t);
}

/// The replies collected since the last drain, as a byte[] (null when none).
static jbyteArray drain_reply(JNIEnv *env, SfTerm *t) {
    if (t->reply_len == 0) return NULL;
    jbyteArray out = (*env)->NewByteArray(env, (jsize)t->reply_len);
    if (out) (*env)->SetByteArrayRegion(env, out, 0, (jsize)t->reply_len, (const jbyte *)t->reply);
    t->reply_len = 0;
    return out;
}

JNIEXPORT jlong JNICALL Java_ai_smoo_smoothflow_app_terminal_GhosttyVt_nativeNew(JNIEnv *env, jclass cls, jint cols, jint rows, jint scrollback) {
    (void)env;
    (void)cls;
    if (cols <= 0 || rows <= 0) return 0;
    SfTerm *t = calloc(1, sizeof(SfTerm));
    if (!t) return 0;
    GhosttyTerminalOptions opts = {.cols = (uint16_t)cols, .rows = (uint16_t)rows, .max_scrollback = (size_t)(scrollback > 0 ? scrollback : 0)};
    if (ghostty_terminal_new(NULL, &t->terminal, opts) != GHOSTTY_SUCCESS ||
        ghostty_render_state_new(NULL, &t->render) != GHOSTTY_SUCCESS ||
        ghostty_render_state_row_iterator_new(NULL, &t->rows) != GHOSTTY_SUCCESS ||
        ghostty_render_state_row_cells_new(NULL, &t->cells) != GHOSTTY_SUCCESS) {
        free_term(t);
        return 0;
    }
    ghostty_terminal_set(t->terminal, GHOSTTY_TERMINAL_OPT_USERDATA, t);
    ghostty_terminal_set(t->terminal, GHOSTTY_TERMINAL_OPT_WRITE_PTY, (const void *)on_write_pty);
    return (jlong)(intptr_t)t;
}

JNIEXPORT void JNICALL Java_ai_smoo_smoothflow_app_terminal_GhosttyVt_nativeTheme(JNIEnv *env, jclass cls, jlong handle, jintArray colors) {
    (void)cls;
    SfTerm *t = (SfTerm *)(intptr_t)handle;
    if (!t || !colors || (*env)->GetArrayLength(env, colors) != THEME_COLORS) return;
    jint values[THEME_COLORS];
    (*env)->GetIntArrayRegion(env, colors, 0, THEME_COLORS, values);
    apply_theme(t->terminal, values);
}

JNIEXPORT void JNICALL Java_ai_smoo_smoothflow_app_terminal_GhosttyVt_nativeFree(JNIEnv *env, jclass cls, jlong handle) {
    (void)env;
    (void)cls;
    free_term((SfTerm *)(intptr_t)handle);
}

JNIEXPORT jbyteArray JNICALL Java_ai_smoo_smoothflow_app_terminal_GhosttyVt_nativeWrite(JNIEnv *env, jclass cls, jlong handle, jbyteArray data, jint len) {
    (void)cls;
    SfTerm *t = (SfTerm *)(intptr_t)handle;
    if (!t || !data || len <= 0) return NULL;
    jbyte *bytes = (*env)->GetByteArrayElements(env, data, NULL);
    if (!bytes) return NULL;
    ghostty_terminal_vt_write(t->terminal, (const uint8_t *)bytes, (size_t)len);
    (*env)->ReleaseByteArrayElements(env, data, bytes, JNI_ABORT);
    return drain_reply(env, t);
}

JNIEXPORT jbyteArray JNICALL Java_ai_smoo_smoothflow_app_terminal_GhosttyVt_nativeResize(JNIEnv *env, jclass cls, jlong handle, jint cols, jint rows, jint cell_w, jint cell_h) {
    (void)cls;
    SfTerm *t = (SfTerm *)(intptr_t)handle;
    if (!t || cols <= 0 || rows <= 0) return NULL;
    ghostty_terminal_resize(t->terminal, (uint16_t)cols, (uint16_t)rows, (uint32_t)(cell_w > 0 ? cell_w : 1), (uint32_t)(cell_h > 0 ? cell_h : 1));
    return drain_reply(env, t);
}

JNIEXPORT void JNICALL Java_ai_smoo_smoothflow_app_terminal_GhosttyVt_nativeScroll(JNIEnv *env, jclass cls, jlong handle, jint delta) {
    (void)env;
    (void)cls;
    SfTerm *t = (SfTerm *)(intptr_t)handle;
    if (!t) return;
    GhosttyTerminalScrollViewport s;
    memset(&s, 0, sizeof(s));
    if (delta == 0) {
        s.tag = GHOSTTY_SCROLL_VIEWPORT_BOTTOM;
    } else {
        s.tag = GHOSTTY_SCROLL_VIEWPORT_DELTA;
        s.value.delta = (intptr_t)delta;
    }
    ghostty_terminal_scroll_viewport(t->terminal, s);
}

/// Paste text as the pty should receive it: unsafe controls neutralized, and
/// bracketed when the program turned on mode 2004 — libghostty's own rules, so
/// the phone pastes exactly as Ghostty on the Mac does.
JNIEXPORT jbyteArray JNICALL Java_ai_smoo_smoothflow_app_terminal_GhosttyVt_nativeEncodePaste(JNIEnv *env, jclass cls, jlong handle, jbyteArray data) {
    (void)cls;
    SfTerm *t = (SfTerm *)(intptr_t)handle;
    if (!t || !data) return NULL;
    jsize len = (*env)->GetArrayLength(env, data);
    if (len <= 0) return NULL;
    bool bracketed = false;
    ghostty_terminal_mode_get(t->terminal, GHOSTTY_MODE_BRACKETED_PASTE, &bracketed);
    char *in = malloc((size_t)len);
    size_t cap = (size_t)len + 32;
    char *out = malloc(cap);
    if (!in || !out) {
        free(in);
        free(out);
        return NULL;
    }
    (*env)->GetByteArrayRegion(env, data, 0, len, (jbyte *)in);
    size_t written = 0;
    jbyteArray result = NULL;
    if (ghostty_paste_encode(in, (size_t)len, bracketed, out, cap, &written) == GHOSTTY_SUCCESS && written > 0) {
        result = (*env)->NewByteArray(env, (jsize)written);
        if (result) (*env)->SetByteArrayRegion(env, result, 0, (jsize)written, (const jbyte *)out);
    }
    free(in);
    free(out);
    return result;
}

static int push_extra(SfTerm *t, size_t *count, uint32_t cp) {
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

JNIEXPORT jintArray JNICALL Java_ai_smoo_smoothflow_app_terminal_GhosttyVt_nativeSnapshot(JNIEnv *env, jclass cls, jlong handle) {
    (void)cls;
    SfTerm *t = (SfTerm *)(intptr_t)handle;
    if (!t) return NULL;
    if (ghostty_render_state_update(t->render, t->terminal) != GHOSTTY_SUCCESS) return NULL;

    uint16_t cols = 0, rows = 0;
    ghostty_render_state_get(t->render, GHOSTTY_RENDER_STATE_DATA_COLS, &cols);
    ghostty_render_state_get(t->render, GHOSTTY_RENDER_STATE_DATA_ROWS, &rows);
    if (cols == 0 || rows == 0) return NULL;

    GhosttyRenderStateColors colors = GHOSTTY_INIT_SIZED(GhosttyRenderStateColors);
    ghostty_render_state_colors_get(t->render, &colors);

    size_t cell_ints = (size_t)cols * rows * SF_STRIDE;
    jint *buf = calloc(SF_HEADER + cell_ints, sizeof(jint));
    if (!buf) return NULL;

    bool visible = false, in_view = false;
    uint16_t cx = 0, cy = 0;
    GhosttyRenderStateCursorVisualStyle style = GHOSTTY_RENDER_STATE_CURSOR_VISUAL_STYLE_BLOCK;
    ghostty_render_state_get(t->render, GHOSTTY_RENDER_STATE_DATA_CURSOR_VISIBLE, &visible);
    ghostty_render_state_get(t->render, GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_HAS_VALUE, &in_view);
    if (visible && in_view) {
        ghostty_render_state_get(t->render, GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_X, &cx);
        ghostty_render_state_get(t->render, GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_Y, &cy);
        ghostty_render_state_get(t->render, GHOSTTY_RENDER_STATE_DATA_CURSOR_VISUAL_STYLE, &style);
    }
    buf[0] = cols;
    buf[1] = rows;
    buf[2] = (visible && in_view) ? 1 : 0;
    buf[3] = cx;
    buf[4] = cy;
    buf[5] = (jint)style;
    buf[6] = pack(colors.foreground);
    buf[7] = pack(colors.background);

    size_t extra_count = 0;
    if (ghostty_render_state_get(t->render, GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR, &t->rows) == GHOSTTY_SUCCESS) {
        uint16_t y = 0;
        while (y < rows && ghostty_render_state_row_iterator_next(t->rows)) {
            if (ghostty_render_state_row_get(t->rows, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS, &t->cells) != GHOSTTY_SUCCESS) {
                y++;
                continue;
            }
            uint16_t x = 0;
            while (x < cols && ghostty_render_state_row_cells_next(t->cells)) {
                jint *c = buf + SF_HEADER + ((size_t)y * cols + x) * SF_STRIDE;
                c[1] = -1;
                c[2] = -1;
                int flags = 0;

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
                    uint32_t stack_len = glen <= SF_MAX_EXTRA + 1 ? glen : 0;
                    if (stack_len) {
                        ghostty_render_state_row_cells_get(t->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF, cps);
                        c[0] = (jint)cps[0];
                        int extra = 0;
                        for (uint32_t i = 1; i < stack_len; i++)
                            if (push_extra(t, &extra_count, cps[i])) extra++;
                        flags |= extra << SF_EXTRA_SHIFT;
                    } else {
                        // A grapheme longer than we keep: draw its base codepoint only.
                        uint32_t *heap = malloc(glen * sizeof(uint32_t));
                        if (heap) {
                            ghostty_render_state_row_cells_get(t->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF, heap);
                            c[0] = (jint)heap[0];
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

    buf[8] = (jint)extra_count;
    size_t total = SF_HEADER + cell_ints + extra_count;
    jintArray out = (*env)->NewIntArray(env, (jsize)total);
    if (out) {
        (*env)->SetIntArrayRegion(env, out, 0, (jsize)(SF_HEADER + cell_ints), buf);
        if (extra_count) (*env)->SetIntArrayRegion(env, out, (jsize)(SF_HEADER + cell_ints), (jsize)extra_count, (const jint *)t->extras);
    }
    free(buf);
    return out;
}
