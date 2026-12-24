//! Previews drawn to picture files without a window, to look at while working on them:
//! `OSKL_SHOTS="file|picture.png|width|height|page"` (one per line), then run this test.

use super::PreviewView;
use gpui::{AppContext, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, point, px, size};

#[test]
fn draw_previews_to_pictures() {
    let Ok(list) = std::env::var("OSKL_SHOTS") else { return };
    // Away from the real settings.
    let home = std::env::temp_dir().join(format!("oskl-shots-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    unsafe { std::env::set_var("HOME", &home) };
    let text = crate::pages::platform_text();
    let mut cx = gpui::HeadlessAppContext::with_platform(text, std::sync::Arc::new(crate::assets::Assets), gpui_platform::current_headless_renderer);
    cx.allow_parking();
    cx.update(|cx| {
        crate::keybindings::init_kit(cx);
        crate::theme::init_fonts(cx.text_system().all_font_names());
        super::bind_keys();
        crate::workspace::bind_keys();
        crate::keybindings::apply(cx);
    });
    for line in list.lines().filter(|l| !l.trim().is_empty()) {
        let part: Vec<&str> = line.split('|').collect();
        let number = |i: usize, or: f32| part.get(i).and_then(|v| v.parse::<f32>().ok()).unwrap_or(or);
        let (path, out) = (std::path::PathBuf::from(part[0]), part[1]);
        if let Some(rest) = part[0].strip_prefix("app:") {
            // The whole window, after some commands: `app:folder:command:command`.
            let mut words = rest.split(':');
            let folder = std::path::PathBuf::from(words.next().unwrap());
            let commands: Vec<String> = words.map(String::from).collect();
            let window = cx.open_window(size(px(number(2, 1200.)), px(number(3, 800.))), |window, cx| cx.new(|cx| crate::workspace::Workspace::new(folder, window, cx))).unwrap();
            cx.update_window(window.into(), |_, window, _| window.activate_window()).unwrap();
            for step in 0..commands.len() + 12 {
                // `wait=3`: that many seconds, on the clock of the app too. `shot=file.png`: a
                // picture of now.
                if let Some(secs) = commands.get(step).and_then(|c| c.strip_prefix("wait=")).and_then(|s| s.parse::<f32>().ok()) {
                    for _ in 0..(secs * 10.) as usize {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        cx.advance_clock(std::time::Duration::from_millis(100));
                        cx.run_until_parked();
                        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
                    }
                    continue;
                }
                if let Some(to) = commands.get(step).and_then(|c| c.strip_prefix("shot=")) {
                    cx.capture_screenshot(window.into()).unwrap().save(to).unwrap();
                    continue;
                }
                cx.run_until_parked();
                std::thread::sleep(std::time::Duration::from_millis(60));
                cx.update_window(window.into(), |view, window, cx| {
                    if let Some(note) = commands.get(step).and_then(|c| c.strip_prefix("note=")) {
                        // A page to show, from a Markdown file.
                        let ws = view.clone().downcast::<crate::workspace::Workspace>().unwrap();
                        let home = crate::notes::of_project(&crate::workspace::Workspace::root_of(&ws, cx));
                        let to = home.join(std::path::Path::new(note).file_name().unwrap());
                        crate::notes::write(&home.join("Design/Colors.md"), "Blue\n").unwrap();
                        crate::notes::write(&home.join("Design/Shelf sizes.md"), "- [x] a\n- [ ] b\n").unwrap();
                        crate::notes::write(&crate::notes::day(&home, crate::notes::today()), "- [x] a\n- [ ] b\n- [ ] c\n").unwrap();
                        crate::notes::write(&to, &std::fs::read_to_string(note).unwrap()).unwrap();
                        ws.update(cx, |ws, cx| ws.show_note(to, window, cx));
                    } else if let Some(d) = commands.get(step).and_then(|c| c.strip_prefix("drag=")) {
                        // `drag=x,y,x,y`, or `drag=x,y` for a click.
                        let n: Vec<f32> = d.split(',').filter_map(|v| v.parse().ok()).collect();
                        let (from, to) = (point(px(n[0]), px(n[1])), point(px(n[n.len() - 2]), px(n[n.len() - 1])));
                        let button = MouseButton::Left;
                        let go = |to, pressed| PlatformInput::MouseMove(MouseMoveEvent { position: to, pressed_button: pressed, modifiers: Default::default() });
                        let down = PlatformInput::MouseDown(MouseDownEvent { button, position: from, modifiers: Default::default(), click_count: 1, first_mouse: false });
                        let up = PlatformInput::MouseUp(MouseUpEvent { button, position: to, modifiers: Default::default(), click_count: 1 });
                        for e in [go(from, None), down, go(from + (to - from) * 0.5, Some(button)), go(to, Some(button)), up] {
                            window.dispatch_event(e, cx);
                            window.draw(cx).clear(cx);
                        }
                    } else if let Some(t) = commands.get(step).and_then(|c| c.strip_prefix("theme=")) {
                        crate::theme::set(crate::theme::Theme::from_id(t));
                    } else if let Some(l) = commands.get(step).and_then(|c| c.strip_prefix("layout=")) {
                        // `layout=top,right,outer`
                        let ws = view.downcast::<crate::workspace::Workspace>().unwrap();
                        ws.update(cx, |ws, _| ws.lay_out(l.contains("top"), l.contains("right"), crate::settings::SpacesAt::from_id(l.rsplit(',').next().unwrap_or(""))));
                    } else if let Some(c) = commands.get(step) {
                        let ws = view.downcast::<crate::workspace::Workspace>().unwrap();
                        ws.update(cx, |ws, cx| ws.command(c, window, cx));
                    }
                    window.refresh();
                    window.draw(cx).clear(cx);
                })
                .unwrap();
            }
            cx.capture_screenshot(window.into()).unwrap().save(out).unwrap();
            continue;
        }
        let window = cx.open_window(size(px(number(2, 1000.)), px(number(3, 1200.))), |window, cx| cx.new(|cx| PreviewView::new(path, None, window, cx))).unwrap();
        let start = std::time::Instant::now();
        // Until it has been read and has settled.
        let mut settled = 0;
        while settled < 8 && start.elapsed().as_secs() < 20 {
            cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(40));
            let ready = cx
                .update_window(window.into(), |view, window, cx| {
                    let view = view.downcast::<PreviewView>().unwrap();
                    let ready = view.read(cx).is_loaded();
                    if ready && settled == 2 {
                        view.update(cx, |v, cx| v.go_to(number(4, 0.) as usize, cx));
                    }
                    window.refresh();
                    window.draw(cx).clear(cx);
                    ready
                })
                .unwrap();
            settled += ready as usize;
        }
        cx.capture_screenshot(window.into()).unwrap().save(out).unwrap();
        eprintln!("{out}: {:?}", start.elapsed());
    }
    std::fs::remove_dir_all(home).ok();
}
