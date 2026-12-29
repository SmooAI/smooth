//! Feature `drive`, for development only and never built into a release: plays
//! the lines somebody appends to the file `$SMOOTHFLOW_DRIVE` into the window
//! and draws the window to a picture. Neither the mouse, the keyboard nor the
//! right to record the screen is needed for it.
//!
//! ```text
//! click 100 200        dclick 100 200      rclick 100 200    move 100 200
//! drag 10 20 300 20    scroll 100 200 -5   key secondary-k   type some words
//! hold cmd           drop 100 200 /a/file  compose text   picture /a.tiff (to paste)
//! diff /a/payload.json (shown in the Diff tab)
//! size 1000 700       shot /tmp/a.png   say done
//! ```

use std::time::Duration;

use gpui_kit::*;

/// Follow the file, if there is one to follow.
pub fn follow(window: AnyWindowHandle, cx: &App) {
    let Some(from) = std::env::var_os("SMOOTHFLOW_DRIVE") else { return };
    cx.spawn(async move |cx| {
        let mut read = 0;
        loop {
            cx.background_executor().timer(Duration::from_millis(60)).await;
            let all = std::fs::read_to_string(&from).unwrap_or_default();
            // A line that is still being written waits for its end.
            for line in all.split_inclusive('\n').skip(read).filter(|l| l.ends_with('\n')) {
                read += 1;
                if window.update(cx, |_, window, cx| play(line.trim_end_matches('\n'), window, cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(40)).await;
            }
        }
    })
    .detach();
}

fn number(words: &[&str], i: usize) -> f32 {
    words.get(i).and_then(|w| w.parse().ok()).unwrap_or_default()
}

fn play(line: &str, window: &mut Window, cx: &mut App) {
    let (what, rest) = line.split_once(' ').unwrap_or((line, ""));
    let words: Vec<&str> = rest.split_whitespace().collect();
    let at = point(px(number(&words, 0)), px(number(&words, 1)));
    match what {
        "click" => press(at, MouseButton::Left, 1, window, cx),
        "rclick" => press(at, MouseButton::Right, 1, window, cx),
        "dclick" => {
            press(at, MouseButton::Left, 1, window, cx);
            press(at, MouseButton::Left, 2, window, cx);
        }
        "move" => go(at, None, window, cx),
        "drag" => {
            let to = point(px(number(&words, 2)), px(number(&words, 3)));
            go(at, None, window, cx);
            down(at, MouseButton::Left, 1, window, cx);
            go(point((at.x + to.x) / 2.0, (at.y + to.y) / 2.0), Some(MouseButton::Left), window, cx);
            go(to, Some(MouseButton::Left), window, cx);
            up(to, MouseButton::Left, 1, window, cx);
        }
        "scroll" => {
            go(at, None, window, cx);
            let wheel = ScrollWheelEvent {
                position: at,
                delta: ScrollDelta::Lines(point(0.0, number(&words, 2))),
                ..Default::default()
            };
            window.dispatch_event(PlatformInput::ScrollWheel(wheel), cx);
        }
        "key" => match Keystroke::parse(rest) {
            Ok(k) => {
                window.dispatch_keystroke(k, cx);
            }
            Err(e) => eprintln!("drive: {e}"),
        },
        "type" => {
            for c in rest.chars() {
                let k = Keystroke {
                    key: if c == ' ' { "space".into() } else { c.to_lowercase().to_string() },
                    key_char: Some(c.to_string()),
                    ..Default::default()
                };
                window.dispatch_keystroke(k, cx);
            }
        }
        "size" => window.resize(size(at.x, at.y)),
        "shot" => {
            window.draw(cx).clear(cx);
            match window.render_to_image().and_then(|i| Ok(i.save(rest)?)) {
                Ok(()) => println!("shot {rest}"),
                Err(e) => eprintln!("drive: {rest}: {e:#}"),
            }
        }
        "hold" => {
            let modifiers = Modifiers {
                platform: words.contains(&"cmd"),
                control: words.contains(&"ctrl"),
                shift: words.contains(&"shift"),
                ..Default::default()
            };
            window.dispatch_event(
                PlatformInput::ModifiersChanged(ModifiersChangedEvent {
                    modifiers,
                    ..Default::default()
                }),
                cx,
            );
        }
        "compose" => {
            let view = gpui_kit::component::Root::read(window, cx).view().clone();
            if let Ok(ws) = view.downcast::<crate::workspace::Workspace>() {
                ws.update(cx, |ws, cx| ws.replace_and_mark_text_in_range(None, rest, None, window, cx));
            }
        }
        "picture" => {
            if let Ok(bytes) = std::fs::read(rest) {
                let item = ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Tiff, bytes));
                crate::typing::clipboard::write(item, cx);
            }
        }
        "drop" => {
            let file = words.get(2).map(std::path::PathBuf::from).into_iter().collect();
            let paths = ExternalPaths(file);
            window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Entered { position: at, paths }), cx);
            window.draw(cx).clear(cx);
            // As `Submit` does it, without bringing the window to the front.
            up(at, MouseButton::Left, 1, window, cx);
        }
        "diff" => {
            let view = gpui_kit::component::Root::read(window, cx).view().clone();
            let read = std::fs::read_to_string(rest).ok().and_then(|s| serde_json::from_str(&s).ok());
            if let (Ok(ws), Some(payload)) = (view.downcast::<crate::workspace::Workspace>(), read) {
                ws.update(cx, |ws, cx| {
                    let (id, base) = (ws.diff.session.clone().unwrap_or_default(), ws.diff.base);
                    ws.diff.received(&id, base, None, payload);
                    ws.changed(cx);
                });
            }
        }
        "say" => println!("{rest}"),
        other => eprintln!("drive: {other}?"),
    }
}

fn go(to: Point<Pixels>, held: Option<MouseButton>, window: &mut Window, cx: &mut App) {
    let e = MouseMoveEvent {
        position: to,
        pressed_button: held,
        ..Default::default()
    };
    window.dispatch_event(PlatformInput::MouseMove(e), cx);
    // What is under the mouse is known once it is drawn.
    window.draw(cx).clear(cx);
}

fn down(at: Point<Pixels>, button: MouseButton, count: usize, window: &mut Window, cx: &mut App) {
    let e = MouseDownEvent {
        button,
        position: at,
        click_count: count,
        ..Default::default()
    };
    window.dispatch_event(PlatformInput::MouseDown(e), cx);
    window.draw(cx).clear(cx);
}

fn up(at: Point<Pixels>, button: MouseButton, count: usize, window: &mut Window, cx: &mut App) {
    let e = MouseUpEvent {
        button,
        position: at,
        click_count: count,
        ..Default::default()
    };
    window.dispatch_event(PlatformInput::MouseUp(e), cx);
}

fn press(at: Point<Pixels>, button: MouseButton, count: usize, window: &mut Window, cx: &mut App) {
    go(at, None, window, cx);
    down(at, button, count, window, cx);
    up(at, button, count, window, cx);
}
