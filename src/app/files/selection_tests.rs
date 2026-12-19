use super::{tests::entry, *};
use crate::{
    app::AppBootstrap,
    config::{AppConfig, AppPaths},
};
use egui::{Event, Modifiers};

const CTRL: Modifiers = Modifiers {
    ctrl: true,
    command: true,
    ..Modifiers::NONE
};

/// Run the actual Files page without starting discovery or contacting a device.
struct Browser {
    ctx: egui::Context,
    app: AdbCollectorApp,
    time: f64,
    width: f32,
    _dir: tempfile::TempDir,
}

impl Browser {
    fn new(entries: Vec<RemoteEntry>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let ctx = egui::Context::default();
        let mut app = AdbCollectorApp::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            AppBootstrap {
                app_paths: AppPaths {
                    exe_dir: root.to_owned(),
                    config_dir: root.to_owned(),
                    config_path: root.join("config.json"),
                    app_log_path: root.join("test.log"),
                    portable_mode: true,
                },
                config: AppConfig {
                    language: "en".into(),
                    auto_check_updates: false,
                    ..Default::default()
                },
                config_exists: false,
                startup_error: None,
                version: env!("CARGO_PKG_VERSION"),
            },
        );
        app.show_settings = false;
        app.files_serial = Some("test-device".into());
        app.files_page_opened = true;
        app.files_cwd = RemotePath::new("/test-folder").unwrap();
        app.files_path_input = app.files_cwd.as_str().to_owned();
        app.files_handle_listed(0, Ok(entries));
        Self {
            ctx,
            app,
            time: 0.0,
            width: 920.0,
            _dir: dir,
        }
    }

    fn frame(&mut self, modifiers: Modifiers, events: Vec<Event>) -> egui::FullOutput {
        self.time += 0.05;
        self.ctx.run(
            egui::RawInput {
                time: Some(self.time),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(self.width, 560.0),
                )),
                events,
                modifiers,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| self.app.ui_files_page(ui));
            },
        )
    }

    fn position(&mut self, label: &str) -> egui::Pos2 {
        let output = self.frame(Modifiers::NONE, vec![]);
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing label {label}"))
    }

    fn click(&mut self, label: &str, modifiers: Modifiers) {
        self.click_with_frame_modifiers(label, modifiers, modifiers);
    }

    fn click_with_frame_modifiers(&mut self, label: &str, modifiers: Modifiers, end: Modifiers) {
        self.time += 0.6; // Separate clicks, not a download or directory double-click.
        let pos = self.position(label);
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        };
        self.frame(modifiers, vec![Event::PointerMoved(pos), button(true)]);
        self.frame(end, vec![button(false)]);
    }

    fn ctrl_a(&mut self) {
        for pressed in [true, false] {
            self.frame(
                CTRL,
                vec![Event::Key {
                    key: egui::Key::A,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: CTRL,
                }],
            );
        }
    }

    fn assert_selected(&self, names: &[&str]) {
        assert_eq!(
            self.app.files_selection.names,
            names.iter().map(|name| name.to_string()).collect()
        );
    }
}

#[test]
fn first_selection_keeps_the_row_under_the_pointer_in_narrow_windows() {
    let mut b = Browser::new(vec![entry("folder", true, 0, None)]);
    for width in [540.0, 600.0, 660.0, 720.0] {
        b.width = width;
        let before = b.position("folder");
        b.click("folder", Modifiers::NONE);
        b.assert_selected(&["folder"]);
        assert_eq!(before, b.position("folder"), "width {width}");
        b.click("Clear selection", Modifiers::NONE);
    }
}

#[test]
fn header_toggles_entire_listing_including_offscreen_entries_but_never_parent() {
    let mut entries = vec![
        entry("folder", true, 0, None),
        RemoteEntry {
            kind: RemoteEntryKind::Symlink,
            ..entry("link", false, 0, None)
        },
    ];
    entries.extend((0..200).map(|i| entry(&format!("file{i}"), false, i, None)));
    let mut b = Browser::new(entries);
    b.click("Select all", Modifiers::NONE);
    assert_eq!(b.app.files_selection.names.len(), 202);
    assert!(!b.app.files_selection.names.contains(".."));
    assert_eq!(b.app.files_selected_paths().len(), 202);
    b.click("Select all", Modifiers::NONE);
    b.assert_selected(&[]);
    b.click("Select files only", Modifiers::NONE);
    assert_eq!(b.app.files_selection.names.len(), 200);
    assert!(!b.app.files_selected_contains_directory());
    assert!(!b.app.files_selection.names.contains("link"));
    b.click("Select all", Modifiers::NONE);
    assert_eq!(b.app.files_selection.names.len(), 202);
    b.click("Clear selection", Modifiers::NONE);
    b.assert_selected(&[]);
}

#[test]
fn shift_uses_current_sort_order_and_ctrl_shift_adds_a_range() {
    let mut b = Browser::new(vec![
        entry("d", false, 2, None),
        entry("a", false, 1, None),
        entry("c", false, 3, None),
        entry("b", false, 4, None),
        entry("folder", true, 0, None),
    ]);
    b.click("folder", Modifiers::NONE);
    b.click("d", CTRL);
    b.assert_selected(&["folder", "d"]);
    b.click("b", Modifiers::SHIFT);
    b.assert_selected(&["b", "c", "d"]);
    b.click("Size", Modifiers::NONE); // folder, a, d, c, b
    b.click("a", Modifiers::SHIFT);
    b.assert_selected(&["a", "d"]);
    b.click("b", Modifiers::NONE);
    b.click("c", CTRL | Modifiers::SHIFT);
    b.assert_selected(&["a", "d", "c", "b"]);
    b.click("Clear selection", Modifiers::NONE);
    b.click("b", Modifiers::SHIFT);
    b.assert_selected(&["b"]);
}

#[test]
fn quick_release_keeps_the_modifiers_from_the_click_event() {
    let mut b = Browser::new(
        ["a", "b", "c", "d", "e"]
            .map(|name| entry(name, false, 0, None))
            .into(),
    );
    b.click("a", Modifiers::NONE);
    b.click("c", CTRL);
    // Windows can deliver mouse-up and both key-ups before the next frame.
    b.click_with_frame_modifiers("e", CTRL | Modifiers::SHIFT, Modifiers::NONE);
    b.assert_selected(&["a", "c", "d", "e"]);
    b.click_with_frame_modifiers("a", Modifiers::SHIFT, Modifiers::NONE);
    b.assert_selected(&["a", "b", "c"]);
    b.frame(
        Modifiers::NONE,
        vec![Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: CTRL,
        }],
    );
    b.assert_selected(&["a", "b", "c", "d", "e"]);
}

#[test]
fn ctrl_a_works_after_tabbing_from_the_path_to_a_button() {
    let mut b = Browser::new(vec![entry("one", false, 1, None)]);
    b.click("/test-folder", Modifiers::NONE);
    let path = b.ctx.memory(|m| m.focused()).unwrap();
    b.frame(
        Modifiers::NONE,
        vec![Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    b.frame(Modifiers::NONE, vec![]);
    assert_ne!(b.ctx.memory(|m| m.focused()).unwrap(), path);
    b.ctrl_a();
    b.assert_selected(&["one"]);
}

#[test]
fn ctrl_a_respects_text_focus_and_delete_confirmation() {
    let mut b = Browser::new(vec![
        entry("one", false, 1, None),
        entry("two", false, 2, None),
    ]);
    b.click("/test-folder", Modifiers::NONE);
    b.ctrl_a();
    b.frame(Modifiers::NONE, vec![Event::Text("replacement".into())]);
    assert_eq!(b.app.files_path_input, "replacement");
    b.assert_selected(&[]);
    b.click("one", Modifiers::NONE);
    b.ctrl_a();
    b.ctrl_a();
    b.assert_selected(&["one", "two"]);
    b.click("two", Modifiers::NONE);
    b.click("🗑 Delete", Modifiers::NONE);
    b.ctrl_a();
    b.assert_selected(&["one"]);
    b.app.files_selection.replace_with(&b.app.files_entries);
    b.frame(Modifiers::NONE, vec![]);
    b.assert_selected(&["one", "two"]);
    assert_eq!(b.app.files_delete_pending.as_ref().unwrap().names, ["one"]);
}

#[test]
fn empty_directory_does_not_select_the_parent() {
    let mut b = Browser::new(vec![]);
    b.click("Select all", Modifiers::NONE);
    b.click("Select files only", Modifiers::NONE);
    b.ctrl_a();
    b.assert_selected(&[]);
    assert!(b.app.files_selection.anchor.is_none());
}
