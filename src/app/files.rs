//! Files page: browse and manage device files (PRD §4-§6, §9-§12).
//!
//! All listings/mutations run on background threads through RemoteFs and
//! arrive as `AppEvent`s; the UI thread only renders state, so no operation
//! can freeze the page (PRD §40). File transfers enqueue on the shared
//! TransferManager — the page never spawns its own push/pull.

use super::AdbCollectorApp;
use crate::{
    models::AppEvent,
    remote_fs::{RemoteEntry, RemoteEntryKind, RemoteFs, RemotePath},
    transfer::{TransferState, TransferTask},
};
use eframe::egui::{self, Align, Color32, RichText};
use std::{collections::HashSet, thread};

/// Header cells (checkbox, sort buttons, kind label) share one exact height
/// so they sit on a common center line (trial bug 17); plain `ui.horizontal`
/// top-aligns children, which only lines up when every child is the same
/// height.
const HEADER_ROW_HEIGHT: f32 = 24.0;

/// Quick locations offered on the Files page (PRD §6.1).
pub(crate) const QUICK_PATHS: &[&str] = &[
    "/sdcard",
    "/sdcard/Download",
    "/sdcard/DCIM",
    "/sdcard/Pictures",
    "/sdcard/Documents",
    "/data/local/tmp",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FilesSortField {
    Name,
    Size,
    Modified,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct FilesSort {
    pub field: FilesSortField,
    pub ascending: bool,
}

impl Default for FilesSort {
    fn default() -> Self {
        Self {
            field: FilesSortField::Name,
            ascending: true,
        }
    }
}

/// Sort entries for display: directories first, then by the chosen field,
/// ties broken by name ascending (PRD §6.1). Unknown mtimes always sort
/// last, regardless of direction.
pub(crate) fn sort_entries(entries: &mut [RemoteEntry], sort: FilesSort) {
    entries.sort_by(|a, b| {
        let dir_rank = |entry: &RemoteEntry| !matches!(entry.kind, RemoteEntryKind::Directory);
        match dir_rank(a).cmp(&dir_rank(b)) {
            std::cmp::Ordering::Equal => {}
            other => return other,
        }
        let order = match sort.field {
            FilesSortField::Name => {
                let by_name = a.name.to_lowercase().cmp(&b.name.to_lowercase());
                if sort.ascending {
                    by_name
                } else {
                    by_name.reverse()
                }
            }
            FilesSortField::Size => {
                let by_size = a.size.cmp(&b.size);
                if sort.ascending {
                    by_size
                } else {
                    by_size.reverse()
                }
            }
            FilesSortField::Modified => match (a.modified_unix_secs, b.modified_unix_secs) {
                (Some(x), Some(y)) => {
                    if sort.ascending {
                        x.cmp(&y)
                    } else {
                        y.cmp(&x)
                    }
                }
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            },
        };
        match order {
            std::cmp::Ordering::Equal => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            other => other,
        }
    });
}

// Key-up can arrive in the same frame as mouse-up. Keyboard and accessibility
// activation have no mouse event, so keep the current modifiers for them.
fn files_click_modifiers(input: &egui::InputState) -> egui::Modifiers {
    input
        .events
        .iter()
        .rev()
        .find_map(|event| match event {
            egui::Event::PointerButton {
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers,
                ..
            } => Some(*modifiers),
            _ => None,
        })
        .unwrap_or(input.modifiers)
}

#[derive(Default)]
pub(super) struct FilesSelection {
    names: HashSet<String>,
    // A name survives sorting. Row indices include the parent shortcut and
    // the visible slice changes as the user scrolls.
    anchor: Option<String>,
}

impl FilesSelection {
    fn replace_with<'a>(&mut self, entries: impl IntoIterator<Item = &'a RemoteEntry>) {
        self.anchor = None;
        self.names = entries
            .into_iter()
            .map(|entry| entry.name.clone())
            .collect();
    }

    fn click(&mut self, sorted: &[RemoteEntry], index: usize, modifiers: egui::Modifiers) {
        if modifiers.shift
            && let Some(anchor) = &self.anchor
            && let Some(start) = sorted.iter().position(|entry| entry.name == *anchor)
        {
            if !modifiers.command {
                self.names.clear();
            }
            let range = &sorted[start.min(index)..=start.max(index)];
            self.names
                .extend(range.iter().map(|entry| entry.name.clone()));
            return;
        }

        // Plain clicks already support picking non-adjacent items.
        let name = &sorted[index].name;
        if !self.names.remove(name) {
            self.names.insert(name.clone());
        }
        self.anchor = (!self.names.is_empty()).then(|| name.clone());
    }
}

impl AdbCollectorApp {
    /// First entry to the Files page: pick a device and open /sdcard.
    /// Runs its auto-navigation exactly ONCE per page entry — a failed
    /// listing must surface its error instead of re-requesting every frame
    /// (the field-trial log showed ~8 retries/second hammering on errors).
    pub(crate) fn files_enter_page(&mut self) {
        if self.files_serial.is_none() {
            let serial = self
                .selected_serial
                .clone()
                .or_else(|| self.ready_device_ids().first().cloned())
                .and_then(|id| self.device_primary_transport_serial(&id));
            self.files_serial = serial;
        }
        if self.files_page_opened {
            return;
        }
        // The auto-navigation may run before the first device poll lands
        // (serial still None): defer marking the page opened so a later
        // frame retries once a device is known.
        if self.files_serial.is_none() {
            return;
        }
        self.files_page_opened = true;
        // /sdcard rather than /: several devices restrict `cd /`, and the
        // PRD's normal-user paths all live under /sdcard anyway.
        let start = if self.files_cwd.as_str() == "/" {
            RemotePath::new("/sdcard").unwrap_or_else(|_| RemotePath::root())
        } else {
            self.files_cwd.clone()
        };
        self.files_navigate(start);
    }

    pub(crate) fn files_navigate(&mut self, path: RemotePath) {
        if path != self.files_cwd {
            log::info!(
                "Files: navigating {} -> {} (device {})",
                self.files_cwd,
                path,
                self.files_serial.as_deref().unwrap_or("-")
            );
            self.files_history.push(self.files_cwd.clone());
            if self.files_history.len() > 64 {
                self.files_history.remove(0);
            }
            self.files_cwd = path;
        }
        // Keep the path box in sync with the directory it navigated to.
        // This is the ONLY refill point: an every-frame "empty → cwd" refill
        // used to resurrect the text right after a select-all cut emptied
        // the box, making the cut look like a no-op (field-trial bug 26,
        // files-page half).
        self.files_path_input = self.files_cwd.as_str().to_owned();
        self.files_request_listing();
    }

    pub(crate) fn files_refresh(&mut self) {
        self.files_request_listing();
    }

    pub(crate) fn files_navigate_back(&mut self) {
        if let Some(previous) = self.files_history.pop() {
            self.files_cwd = previous;
            self.files_path_input = self.files_cwd.as_str().to_owned();
            self.files_request_listing();
        }
    }

    fn files_request_listing(&mut self) {
        let Some(serial) = self.files_serial.clone() else {
            return;
        };
        self.files_list_generation += 1;
        let generation = self.files_list_generation;
        self.files_list_loading = true;
        self.files_error = None;
        // Even an identical path can belong to a new device or run-as
        // package. Never leave actions targeting the previous listing live.
        self.files_entries.clear();
        self.files_selection = FilesSelection::default();
        self.files_delete_pending = None;
        self.files_rename_target = None;
        self.files_move_mode = false;
        let tx = self.tx.clone();
        let adb_path = self.config.adb_path.clone();
        let path = self.files_cwd.clone();
        let run_as = self.files_run_as_package.clone();
        thread::spawn(move || {
            let remote = match &run_as {
                Some(package) => RemoteFs::new_run_as(&adb_path, &serial, package),
                None => RemoteFs::new(&adb_path, &serial),
            };
            let result = remote.list(&path).map_err(|err| err.to_string());
            let _ = tx.send(AppEvent::FilesListed { generation, result });
        });
    }

    /// Fire a short mutation (mkdir/rename/delete/move) and refresh after.
    pub(crate) fn files_spawn_op(
        &mut self,
        op: impl FnOnce(RemoteFs) -> Result<(), String> + Send + 'static,
    ) {
        let Some(serial) = self.files_serial.clone() else {
            return;
        };
        self.files_op_generation += 1;
        let generation = self.files_op_generation;
        let tx = self.tx.clone();
        let adb_path = self.config.adb_path.clone();
        let run_as = self.files_run_as_package.clone();
        thread::spawn(move || {
            let remote = match &run_as {
                Some(package) => RemoteFs::new_run_as(&adb_path, &serial, package),
                None => RemoteFs::new(&adb_path, &serial),
            };
            let result = op(remote).map_err(|err| err.to_string());
            let _ = tx.send(AppEvent::FilesOpFinished { generation, result });
        });
    }

    /// Probe a symlink's effective kind after a double-click. The loop-free
    /// listing protocol is lstat-based (`stat %F`), so a symlink pointing
    /// at a directory lists as a link; the single-path stat probe's
    /// `[ -d ]` test follows the link and tells navigate from download.
    fn files_probe_symlink(&mut self, path: RemotePath) {
        let Some(serial) = self.files_serial.clone() else {
            return;
        };
        let tx = self.tx.clone();
        let adb_path = self.config.adb_path.clone();
        let run_as = self.files_run_as_package.clone();
        let cwd = self.files_cwd.clone();
        thread::spawn(move || {
            let remote = match &run_as {
                Some(package) => RemoteFs::new_run_as(&adb_path, &serial, package),
                None => RemoteFs::new(&adb_path, &serial),
            };
            let result = remote.stat(&path).map_err(|err| err.to_string());
            let _ = tx.send(AppEvent::FilesEntryProbed { cwd, path, result });
        });
    }

    /// Act on the symlink probe: a directory target navigates, anything
    /// else downloads (adb pull follows links, so a symlink to a file
    /// transfers its content). The action is dropped when the user has
    /// navigated away meanwhile — answering the old double-click now
    /// would yank the view (or a folder picker) out from under them.
    pub(crate) fn files_handle_entry_probed(
        &mut self,
        cwd: RemotePath,
        path: RemotePath,
        result: Result<RemoteEntryKind, String>,
    ) {
        if cwd != self.files_cwd {
            return;
        }
        match result {
            Ok(RemoteEntryKind::Directory) => self.files_navigate(path),
            Ok(_) => self.files_pick_download_for(vec![path]),
            Err(err) => self.files_error = Some(err),
        }
    }

    pub(crate) fn files_handle_listed(
        &mut self,
        generation: u64,
        result: Result<Vec<RemoteEntry>, String>,
    ) {
        if generation != self.files_list_generation {
            return; // stale listing (PRD §18 discipline)
        }
        self.files_list_loading = false;
        match result {
            Ok(entries) => {
                let directories = entries
                    .iter()
                    .filter(|entry| matches!(entry.kind, RemoteEntryKind::Directory))
                    .count();
                log::info!(
                    "Files: listed {} ({} entries, {} directories)",
                    self.files_cwd,
                    entries.len(),
                    directories
                );
                self.files_error = None;
                self.files_entries = entries;
            }
            Err(err) => {
                log::warn!("Files: listing {} failed: {err}", self.files_cwd);
                self.files_entries.clear();
                self.files_error = Some(err);
            }
        }
    }

    pub(crate) fn files_handle_op_finished(&mut self, generation: u64, result: Result<(), String>) {
        if generation != self.files_op_generation {
            return;
        }
        match result {
            Ok(()) => self.files_refresh(),
            Err(err) => {
                self.set_error(err);
                self.files_refresh();
            }
        }
    }

    fn files_selected_paths(&self) -> Vec<RemotePath> {
        self.files_entries
            .iter()
            .filter(|entry| self.files_selection.names.contains(&entry.name))
            .filter_map(|entry| self.files_cwd.join(&entry.name).ok())
            .collect()
    }

    fn files_transfer_source_label(task: &TransferTask) -> String {
        let path = match &task.operation {
            crate::transfer::TransferOperation::Push { source, .. } => source.clone(),
            crate::transfer::TransferOperation::Pull { source, .. } => {
                std::path::PathBuf::from(source)
            }
        };
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string())
    }

    pub(crate) fn ui_files_page(&mut self, ui: &mut egui::Ui) {
        self.files_enter_page();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.ui_files_header(ui);
                ui.add_space(8.0);
                self.ui_files_toolbar(ui);
                ui.add_space(8.0);
                self.ui_files_quick_paths(ui);
                ui.add_space(10.0);
                self.ui_files_listing(ui);
                ui.add_space(12.0);
                self.ui_files_transfers(ui);
            });
        self.ui_files_dialogs(ui.ctx());
    }

    fn ui_files_header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(RichText::new(self.tr("files.title")).size(20.0).strong());
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                egui::ComboBox::from_id_salt("files_device")
                    .selected_text(self.files_device_label())
                    .width(ui.available_width().min(240.0))
                    .show_ui(ui, |ui| {
                        let ids = self.ready_device_ids();
                        for id in ids {
                            let label = self.device_identity_label(&id);
                            let transport = self.device_primary_transport_serial(&id);
                            let selected = transport
                                .as_ref()
                                .is_some_and(|serial| Some(serial) == self.files_serial.as_ref());
                            if ui.selectable_label(selected, label).clicked()
                                && let Some(serial) = transport
                            {
                                self.files_serial = Some(serial);
                                self.files_run_as_package = None;
                                let cwd = RemotePath::new("/sdcard")
                                    .unwrap_or_else(|_| RemotePath::root());
                                self.files_navigate(cwd);
                            }
                        }
                    });
            });
        });
    }

    fn files_device_label(&self) -> String {
        let Some(serial) = &self.files_serial else {
            return self.tr("files.no_device");
        };
        let label = self
            .devices
            .iter()
            .find(|device| device.transport_serials.iter().any(|t| t == serial))
            .map(|device| self.device_identity_label(&device.info.identity_key))
            .unwrap_or_else(|| serial.clone());
        if self.files_run_as_package.is_some() {
            format!("{label} · {}", self.tr("files.run_as_suffix"))
        } else {
            label
        }
    }

    /// Map a transport serial back to the merged device identity.
    pub(crate) fn device_id_for_transport(&self, transport: &str) -> Option<String> {
        self.devices
            .iter()
            .find(|device| device.transport_serials.iter().any(|t| t == transport))
            .map(|device| device.info.identity_key.clone())
    }

    fn ui_files_toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let back = egui::Button::new("←").min_size(egui::vec2(30.0, 26.0));
            if ui
                .add_enabled(self.files_history.last().is_some(), back)
                .on_hover_text(self.tr("files.back"))
                .clicked()
            {
                self.files_navigate_back();
            }
            let up = egui::Button::new("↑").min_size(egui::vec2(30.0, 26.0));
            if ui
                .add_enabled(self.files_cwd.parent().is_some(), up)
                .on_hover_text(self.tr("files.parent"))
                .clicked()
                && let Some(parent) = self.files_cwd.parent()
            {
                let parent = parent.clone();
                self.files_navigate(parent);
            }
            if ui
                .add(egui::Button::new("⟳").min_size(egui::vec2(30.0, 26.0)))
                .on_hover_text(self.tr("files.refresh"))
                .clicked()
            {
                self.files_refresh();
            }

            // Breadcrumb: every component is a jump target (PRD §6.1).
            ui.separator();
            let components = self.files_cwd.components();
            let mut jump = RemotePath::root();
            if ui
                .selectable_label(self.files_cwd.as_str() == "/", "/")
                .clicked()
            {
                let root = RemotePath::root();
                self.files_navigate(root);
            }
            for component in components {
                if let Ok(next) = jump.join(&component) {
                    jump = next;
                }
                let target = jump.clone();
                if ui
                    .selectable_label(self.files_cwd == target, component)
                    .clicked()
                {
                    self.files_navigate(target);
                }
                ui.label("/");
            }

            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let favorited = self.files_cwd_favorite().is_some();
                let star = if favorited { "★" } else { "☆" };
                if ui
                    .button(star)
                    .on_hover_text(self.tr("files.favorite_toggle"))
                    .clicked()
                {
                    if favorited {
                        self.files_remove_favorite();
                    } else {
                        self.files_add_favorite();
                    }
                }
            });
        });

        ui.horizontal(|ui| {
            ui.label(self.tr("files.path_label"));
            let mut go = false;
            let response = egui::TextEdit::singleline(&mut self.files_path_input)
                .desired_width(ui.available_width() - 80.0)
                .show(ui)
                .response;
            super::text_menu::text_edit_menu(&response, &mut self.files_path_input, &self.i18n);
            if response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                go = true;
            }
            if ui.button(self.tr("files.go")).clicked() {
                go = true;
            }
            if go {
                match RemotePath::new(self.files_path_input.trim()) {
                    Ok(path) => {
                        let path = path.clone();
                        self.files_navigate(path);
                    }
                    Err(err) => self.set_error(err.to_string()),
                }
            }
        });
    }

    fn files_cwd_favorite(&self) -> Option<usize> {
        let serial = self.files_serial.as_deref()?;
        self.config.file_favorites.iter().position(|favorite| {
            favorite.path == self.files_cwd.as_str() && favorite.device.as_deref() == Some(serial)
        })
    }

    fn files_add_favorite(&mut self) {
        let Some(serial) = self.files_serial.clone() else {
            return;
        };
        let favorite = crate::config::FileFavorite {
            path: self.files_cwd.as_str().to_owned(),
            name: self
                .files_cwd
                .file_name()
                .map(str::to_owned)
                .unwrap_or_else(|| self.files_cwd.as_str().to_owned()),
            device: Some(serial),
        };
        self.config.file_favorites.push(favorite);
        if let Err(err) = self.persist_config() {
            self.set_error(err);
        }
    }

    fn files_remove_favorite(&mut self) {
        if let Some(index) = self.files_cwd_favorite() {
            self.config.file_favorites.remove(index);
            if let Err(err) = self.persist_config() {
                self.set_error(err);
            }
        }
    }

    fn ui_files_quick_paths(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(self.tr("files.quick_paths")).small().weak());
            for path in QUICK_PATHS {
                if ui
                    .add(
                        egui::Button::new(RichText::new(*path).small())
                            .small()
                            .fill(Color32::from_rgb(244, 246, 251)),
                    )
                    .clicked()
                    && let Ok(target) = RemotePath::new(path)
                {
                    self.files_run_as_package = None;
                    let target = target.clone();
                    self.files_navigate(target);
                }
            }
        });

        // run-as gets its own row: sharing it with quick paths cramped both
        // controls (field-trial bug 9).
        ui.horizontal(|ui| {
            ui.label(RichText::new(self.tr("files.run_as_label")).small().weak());
            let run_as_response = egui::TextEdit::singleline(&mut self.files_run_as_input)
                .hint_text(super::text_menu::hint("com.example.app"))
                .desired_width(200.0)
                .show(ui)
                .response;
            super::text_menu::text_edit_menu(
                &run_as_response,
                &mut self.files_run_as_input,
                &self.i18n,
            );
            let open_run_as = ui.button(self.tr("files.run_as_open")).clicked()
                || (run_as_response.lost_focus()
                    && ui.input(|input| input.key_pressed(egui::Key::Enter)));
            if open_run_as {
                let package = self.files_run_as_input.trim().to_owned();
                if package.is_empty() {
                    self.set_error(self.tr("files.run_as_empty"));
                } else {
                    self.files_run_as_package = Some(package);
                    if let Ok(target) = RemotePath::new("/data/data") {
                        let target = target.clone();
                        self.files_navigate(target);
                    }
                }
            }
        });

        // Favorites chips (persisted; PRD §6.2).
        if !self.config.file_favorites.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(self.tr("files.favorites")).small().weak());
                let favorites = self.config.file_favorites.clone();
                for (index, favorite) in favorites.iter().enumerate() {
                    let chip = format!("★ {}", favorite.name);
                    let chip_response =
                        ui.add(egui::Button::new(RichText::new(chip).small()).small());
                    if chip_response.clicked()
                        && let Ok(target) = RemotePath::new(&favorite.path)
                    {
                        // Only switch devices together with a valid navigation,
                        // which also invalidates the previous selection.
                        if let Some(serial) = &favorite.device {
                            self.files_serial = Some(serial.clone());
                        }
                        self.files_navigate(target);
                    }
                    if chip_response
                        .on_hover_text(format!(
                            "{} [{}]",
                            favorite.path,
                            favorite.device.as_deref().unwrap_or("-")
                        ))
                        .secondary_clicked()
                        && self.config.file_favorites.len() > index
                    {
                        self.config.file_favorites.remove(index);
                        if let Err(err) = self.persist_config() {
                            self.set_error(err);
                        }
                    }
                }
            });
        }
    }

    fn ui_files_listing(&mut self, ui: &mut egui::Ui) {
        if self.files_serial.is_none() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                ui.label(self.tr("files.no_device_hint"));
            });
            return;
        }
        if let Some(error) = &self.files_error {
            ui.colored_label(Color32::from_rgb(190, 60, 60), format!("⚠ {error}"));
            if ui.button(self.tr("files.retry")).clicked() {
                self.files_refresh();
            }
            ui.add_space(6.0);
        }
        if self.files_list_loading {
            ui.label(RichText::new(self.tr("files.loading")).weak());
        }

        // Text edits handle their own Ctrl+A without consuming the key event.
        // Floating dialogs are drawn after this page, so check their layers too.
        if !self.files_entries.is_empty()
            && ui.input(|input| {
                input.events.iter().any(|event| {
                    matches!(event, egui::Event::Key {
                        key: egui::Key::A, pressed: true, modifiers, ..
                    } if modifiers.command_only())
                })
            })
            // Tab and accessibility can focus a row or button. Only text edits
            // need Ctrl+A for their own selection on this page.
            && ui
                .memory(|memory| memory.focused())
                .is_none_or(|id| egui::TextEdit::load_state(ui.ctx(), id).is_none())
            && !ui.memory(|memory| {
                memory.any_popup_open()
                    || memory.layer_ids().any(|layer| {
                        layer.order == egui::Order::Middle && memory.areas().is_visible(&layer)
                    })
            })
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::A))
        {
            self.files_selection.replace_with(&self.files_entries);
        }

        // Operation bar (PRD §5/§6.6).
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(format!("⬆ {}", self.tr("files.upload")))
                .clicked()
            {
                self.files_pick_upload();
            }
            let selection_count = self.files_selection.names.len();
            if ui
                .add_enabled(
                    selection_count > 0,
                    egui::Button::new(format!("⬇ {}", self.tr("files.download"))),
                )
                .clicked()
            {
                self.files_pick_download();
            }
            if ui
                .button(format!("＋ {}", self.tr("files.mkdir")))
                .clicked()
            {
                self.files_mkdir_input.clear();
                self.files_show_mkdir = true;
            }
            let rename_target = self.files_single_selected_name();
            if ui
                .add_enabled(
                    rename_target.is_some(),
                    egui::Button::new(self.tr("files.rename")),
                )
                .clicked()
                && let Some(name) = rename_target.clone()
            {
                self.files_rename_input = name.clone();
                self.files_rename_target = Some(name);
            }
            if ui
                .add_enabled(
                    rename_target.is_some(),
                    egui::Button::new(self.tr("files.move")),
                )
                .clicked()
                && let Some(name) = rename_target
            {
                self.files_rename_input = self.files_cwd.as_str().to_owned();
                self.files_rename_target = Some(name);
                self.files_move_mode = true;
            }
            if ui
                .add_enabled(
                    selection_count > 0,
                    egui::Button::new(format!("🗑 {}", self.tr("files.delete"))),
                )
                .clicked()
            {
                self.files_delete_pending = Some(crate::models::FilesDeletePending {
                    names: self.files_selection.names.iter().cloned().collect(),
                    contains_directory: self.files_selected_contains_directory(),
                });
            }
            let is_file = |entry: &RemoteEntry| matches!(entry.kind, RemoteEntryKind::File);
            if ui
                .add_enabled(
                    self.files_entries.iter().any(is_file),
                    egui::Button::new(self.tr("files.select_files")),
                )
                .clicked()
            {
                self.files_selection
                    .replace_with(self.files_entries.iter().filter(|entry| is_file(entry)));
            }
            // Reserve the same toolbar space before the first click so wrapping
            // cannot move the listing under the pointer during a double-click.
            if ui
                .add_enabled(
                    !self.files_selection.names.is_empty(),
                    egui::Button::new(self.tr("files.clear_selection")),
                )
                .clicked()
            {
                self.files_selection = FilesSelection::default();
            }
            let count = self.files_selection.names.len();
            ui.add_sized(
                [94.0, ui.spacing().interact_size.y],
                egui::Label::new(
                    RichText::new(
                        self.tr_args("files.selected_count", &[("count", count.to_string())]),
                    )
                    .small()
                    .weak(),
                )
                .truncate(),
            );
        });

        ui.add_space(4.0);
        let mut sorted = self.files_entries.clone();
        sort_entries(&mut sorted, self.files_sort);

        // Fixed info-column widths shared by header and rows so the columns
        // line up one-to-one (field-trial bug 4): name is flexible, then
        // size / modified / kind in the same order everywhere.
        const COL_SIZE: f32 = 84.0;
        const COL_MODIFIED: f32 = 122.0;
        const COL_KIND: f32 = 46.0;
        // Fixed cell height: sized widgets must never adopt the remaining
        // panel height, or the header swallows the whole listing (trial
        // bug 11).
        const CELL_HEIGHT: f32 = 18.0;

        egui::Frame::new()
            .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(233, 236, 242)))
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                // Plain horizontal: inside this page-level scroll area a
                // `horizontal_centered` row adopts the whole remaining
                // height (its children end up mid-panel and everything
                // below is pushed off-screen) — trial bug 11.
                ui.horizontal(|ui| {
                    ui.spacing_mut().interact_size.y = HEADER_ROW_HEIGHT;
                    let count = self.files_selection.names.len();
                    let mut all_selected = !sorted.is_empty() && count == sorted.len();
                    let partial = count > 0 && !all_selected;
                    let response = super::with_check_mark_colors(ui, |ui| {
                        ui.add_enabled(
                            !sorted.is_empty(),
                            egui::Checkbox::new(&mut all_selected, self.tr("menu.select_all"))
                                .indeterminate(partial),
                        )
                    });
                    if response
                        .on_hover_text(self.tr("files.selection_hint"))
                        .changed()
                    {
                        if all_selected {
                            self.files_selection.replace_with(&sorted);
                        } else {
                            self.files_selection = FilesSelection::default();
                        }
                    }
                    self.files_sort_button(ui, FilesSortField::Name, self.tr("files.col_name"));
                    // Flexible spacer pushes the info columns to the right.
                    let remaining = (ui.available_width()
                        - COL_SIZE
                        - COL_MODIFIED
                        - COL_KIND
                        - 3.0 * ui.spacing().item_spacing.x)
                        .max(0.0);
                    ui.add_space(remaining);
                    self.files_sort_button(ui, FilesSortField::Size, self.tr("files.col_size"));
                    self.files_sort_button_sized(
                        ui,
                        FilesSortField::Modified,
                        self.tr("files.col_modified"),
                        Some(COL_MODIFIED),
                    );
                    ui.add_sized(
                        [COL_KIND, HEADER_ROW_HEIGHT],
                        egui::Label::new(RichText::new(self.tr("files.col_kind")).small().strong())
                            .selectable(false),
                    );
                });
                ui.separator();

                if self.files_list_loading {
                    // Loading state instead of stale rows: entering a
                    // directory shows one centered spinner until the new
                    // listing lands (field-trial bug 5).
                    ui.add_space(12.0);
                    ui.vertical_centered(|ui| {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new(self.tr("files.loading")).weak());
                        });
                    });
                    ui.add_space(12.0);
                    return;
                }

                // The "../" parent shortcut always leads the list (never at
                // the root), is not selectable, and is the only row in an
                // empty directory (field-trial bug 16) — with an explicit
                // empty-dir hint below it so the state reads as intentional
                // rather than a failed listing.
                let parent_row = self.files_cwd.parent();
                let total_rows = sorted.len() + usize::from(parent_row.is_some());
                if total_rows == 0 {
                    ui.add_space(12.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(self.tr("files.empty_dir")).weak());
                    });
                    return;
                }
                egui::ScrollArea::vertical()
                    .max_height(ui.available_height() - 8.0)
                    .auto_shrink([false, true])
                    // The row height must match the actual per-row widget
                    // height (CELL_HEIGHT + item spacing): `show_rows`
                    // reserves `rows * (height + spacing) - spacing` of
                    // scrollable content, so an inflated hint leaves a
                    // blank tail that the scrollbar still covers (trial
                    // bug 19).
                    .show_rows(ui, CELL_HEIGHT, total_rows, |ui, range| {
                        for index in range {
                            let is_parent_entry = parent_row.is_some() && index == 0;
                            // Unpack the row data up front: the parent
                            // shortcut has no backing RemoteEntry.
                            let (name, kind, size, mtime) = if is_parent_entry {
                                ("..".to_owned(), RemoteEntryKind::Directory, 0, None)
                            } else {
                                let entry = &sorted[index - usize::from(parent_row.is_some())];
                                (
                                    entry.name.clone(),
                                    entry.kind.clone(),
                                    entry.size,
                                    entry.modified_unix_secs,
                                )
                            };
                            let is_dir = matches!(kind, RemoteEntryKind::Directory);
                            let mut selected =
                                !is_parent_entry && self.files_selection.names.contains(&name);
                            let mut select = false;
                            let mut open = false;
                            let mut download_file = false;
                            let mut probe_link = false;
                            // Plain horizontal (not centered): see the header
                            // comment above — centered rows adopt the full
                            // remaining height inside this scroll context.
                            ui.horizontal(|ui| {
                                if is_parent_entry {
                                    // Occupies the checkbox column.
                                    ui.add_space(18.0);
                                } else {
                                    select = super::styled_checkbox_sized(
                                        ui,
                                        egui::vec2(18.0, CELL_HEIGHT),
                                        &mut selected,
                                        "",
                                    )
                                    .changed();
                                }
                                let icon = match kind {
                                    RemoteEntryKind::Directory => "📁",
                                    RemoteEntryKind::File => "📄",
                                    RemoteEntryKind::Symlink => "🔗",
                                    RemoteEntryKind::Other(_) => "❔",
                                };
                                ui.add_sized(
                                    [22.0, CELL_HEIGHT],
                                    egui::Label::new(RichText::new(icon)).selectable(false),
                                );
                                // The name fills the flexible slot between
                                // the icon and the fixed info columns.
                                // Truncation keeps the row one line tall no
                                // matter how long the name is, so every cell
                                // shares the same center line (trial bug 12);
                                // the fixed slot also keeps the info columns
                                // pinned for every row (trial bug 4). The
                                // slot is left-anchored — `add_sized` would
                                // center short names in the wide slot
                                // (trial bug 18). Truncated labels show the
                                // full name on hover automatically.
                                let name_width = (ui.available_width()
                                    - COL_SIZE
                                    - COL_MODIFIED
                                    - COL_KIND
                                    - 3.0 * ui.spacing().item_spacing.x)
                                    .max(0.0);
                                let name_response = ui
                                    .allocate_ui_with_layout(
                                        egui::vec2(name_width, CELL_HEIGHT),
                                        egui::Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.set_min_width(name_width);
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(name.clone())
                                                        .strong()
                                                        .color(Color32::from_rgb(45, 52, 66)),
                                                )
                                                .truncate()
                                                .selectable(false)
                                                .sense(egui::Sense::click()),
                                            )
                                        },
                                    )
                                    .inner;
                                if is_parent_entry {
                                    // Any click on ".." goes up.
                                    if name_response.clicked() || name_response.double_clicked() {
                                        open = true;
                                    }
                                } else if name_response.clicked() {
                                    select = true;
                                }
                                if !is_parent_entry
                                    && name_response.double_clicked()
                                    && ui.input(files_click_modifiers).is_none()
                                {
                                    if is_dir {
                                        open = true;
                                    } else if matches!(kind, RemoteEntryKind::Symlink) {
                                        // The listing is lstat-based, so a
                                        // symlink to a directory shows as a
                                        // link: probe the target first, then
                                        // navigate or download from the
                                        // answer (files_handle_entry_probed).
                                        probe_link = true;
                                    } else {
                                        // Double-clicking a file downloads it
                                        // while leaving the current
                                        // multi-selection untouched
                                        // (field-trial bugs 8/13).
                                        download_file = true;
                                    }
                                }
                                // Right-click on a name copies it (or its
                                // full remote path). Labels and the path are
                                // prepared up front so the menu closure never
                                // borrows `self` (the row closure already
                                // holds it mutably).
                                if !is_parent_entry {
                                    let copy_name_label = self.tr("files.copy_name");
                                    let copy_path_label = self.tr("files.copy_full_path");
                                    let full_path = self
                                        .files_cwd
                                        .join(&name)
                                        .ok()
                                        .map(|path| path.as_str().to_owned());
                                    name_response.context_menu(|ui| {
                                        if ui.button(&copy_name_label).clicked() {
                                            ui.ctx().copy_text(name.clone());
                                            ui.close_menu();
                                        }
                                        if let Some(path) = &full_path
                                            && ui.button(&copy_path_label).clicked()
                                        {
                                            ui.ctx().copy_text(path.clone());
                                            ui.close_menu();
                                        }
                                    });
                                }
                                let show_meta = !is_parent_entry;
                                ui.add_sized(
                                    [COL_SIZE, CELL_HEIGHT],
                                    egui::Label::new(
                                        RichText::new(if !show_meta || is_dir {
                                            "—".to_owned()
                                        } else {
                                            desktop_fs::format_bytes(size)
                                        })
                                        .small()
                                        .weak(),
                                    )
                                    .selectable(false),
                                );
                                ui.add_sized(
                                    [COL_MODIFIED, CELL_HEIGHT],
                                    egui::Label::new(
                                        RichText::new(if show_meta {
                                            Self::files_modified_label(mtime)
                                        } else {
                                            "—".to_owned()
                                        })
                                        .small()
                                        .weak(),
                                    )
                                    .selectable(false),
                                );
                                ui.add_sized(
                                    [COL_KIND, CELL_HEIGHT],
                                    egui::Label::new(
                                        RichText::new(if show_meta {
                                            Self::files_kind_label(&kind)
                                        } else {
                                            "-".to_owned()
                                        })
                                        .small()
                                        .weak(),
                                    )
                                    .selectable(false),
                                );
                            });
                            if select {
                                self.files_selection.click(
                                    &sorted,
                                    index - usize::from(parent_row.is_some()),
                                    ui.input(files_click_modifiers),
                                );
                            }
                            if open {
                                if is_parent_entry {
                                    if let Some(parent) = parent_row.clone() {
                                        self.files_navigate(parent);
                                    }
                                } else if let Ok(target) = self.files_cwd.join(&name) {
                                    let target = target.clone();
                                    self.files_navigate(target);
                                }
                            }
                            if download_file && let Ok(path) = self.files_cwd.join(&name) {
                                // Download just this file; the selection stays
                                // exactly as the user left it (bug 13).
                                self.files_pick_download_for(vec![path]);
                            }
                            if probe_link && let Ok(path) = self.files_cwd.join(&name) {
                                self.files_probe_symlink(path);
                            }
                        }
                    });
                // Empty directories still carry the "../" row above; add a
                // clear "nothing here" hint under it.
                if sorted.is_empty() {
                    ui.add_space(10.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(self.tr("files.empty_dir")).weak());
                    });
                }
            });
    }

    /// Sort header: first click selects the field ascending, clicking the
    /// active field toggles direction (PRD §6.1 sorting).
    fn files_sort_button(&mut self, ui: &mut egui::Ui, field: FilesSortField, label: String) {
        self.files_sort_button_sized(ui, field, label, None)
    }

    fn files_sort_button_sized(
        &mut self,
        ui: &mut egui::Ui,
        field: FilesSortField,
        label: String,
        width: Option<f32>,
    ) {
        let marker = if self.files_sort.field == field {
            if self.files_sort.ascending {
                " ▲"
            } else {
                " ▼"
            }
        } else {
            ""
        };
        let button = egui::Button::new(RichText::new(format!("{label}{marker}")).small().strong())
            // Exact header cell height keeps every header element on one
            // center line (trial bug 17); width stays natural when unset.
            .min_size(egui::vec2(width.unwrap_or(0.0), HEADER_ROW_HEIGHT));
        let response = ui.add(button);
        if response.clicked() {
            if self.files_sort.field == field {
                self.files_sort.ascending = !self.files_sort.ascending;
            } else {
                self.files_sort = FilesSort {
                    field,
                    ascending: true,
                };
            }
        }
    }

    fn files_kind_label(kind: &RemoteEntryKind) -> String {
        match kind {
            RemoteEntryKind::Directory => "DIR".to_owned(),
            RemoteEntryKind::File => "FILE".to_owned(),
            RemoteEntryKind::Symlink => "LINK".to_owned(),
            RemoteEntryKind::Other(raw) => {
                if raw.is_empty() {
                    "?".to_owned()
                } else {
                    raw.to_uppercase()
                }
            }
        }
    }

    fn files_modified_label(secs: Option<u64>) -> String {
        secs.map(|secs| {
            use chrono::TimeZone;
            chrono::Local
                .timestamp_opt(secs as i64, 0)
                .single()
                .map(|time| time.format("%Y-%m-%d %H:%M").to_string())
                .unwrap_or_else(|| "-".to_owned())
        })
        .unwrap_or_else(|| "-".to_owned())
    }

    fn files_single_selected_name(&self) -> Option<String> {
        if self.files_selection.names.len() != 1 {
            return None;
        }
        self.files_selection.names.iter().next().cloned()
    }

    fn files_selected_contains_directory(&self) -> bool {
        self.files_entries.iter().any(|entry| {
            self.files_selection.names.contains(&entry.name)
                && matches!(entry.kind, RemoteEntryKind::Directory)
        })
    }

    fn files_pick_upload(&mut self) {
        if self.files_serial.is_none() {
            return;
        }
        if let Some(paths) = rfd::FileDialog::new()
            .set_title(self.tr("files.upload_dialog_title"))
            .pick_files()
        {
            for path in paths {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "file".to_owned());
                if let Ok(destination) = self.files_cwd.join(&name) {
                    let serial = self.files_serial.clone().unwrap_or_default();
                    self.transfers
                        .enqueue_push(serial, path, destination.as_str().to_owned());
                }
            }
        }
    }

    fn files_pick_download(&mut self) {
        self.files_pick_download_for(self.files_selected_paths());
    }

    /// Download specific remote paths; the current selection is left exactly
    /// as-is (field-trial bug 13: double-click downloads one file without
    /// clearing multi-selection).
    fn files_pick_download_for(&mut self, paths: Vec<RemotePath>) {
        let Some(serial) = self.files_serial.clone() else {
            return;
        };
        let Some(folder) = rfd::FileDialog::new()
            .set_title(self.tr("files.download_dialog_title"))
            .pick_folder()
        else {
            return;
        };
        for path in paths {
            let name = path
                .file_name()
                .map(|name| name.to_owned())
                .unwrap_or_else(|| "download".to_owned());
            self.transfers.enqueue_pull(
                serial.clone(),
                path.as_str().to_owned(),
                folder.join(name),
            );
        }
    }

    fn ui_files_transfers(&mut self, ui: &mut egui::Ui) {
        let tasks = self.transfers.snapshot();
        if tasks.is_empty() {
            return;
        }
        let active = tasks.iter().any(|task| task.state.is_active());
        let failed = tasks.iter().any(|task| task.state == TransferState::Failed);
        let finished = tasks.iter().any(|task| task.state.is_terminal());

        ui.separator();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(self.tr("files.transfers"))
                    .size(14.0)
                    .strong(),
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if finished && ui.button(self.tr("files.transfers_clear")).clicked() {
                    self.transfers.clear_finished();
                }
                if failed && ui.button(self.tr("files.transfers_retry_failed")).clicked() {
                    self.transfers.retry_failed();
                }
                if active && ui.button(self.tr("files.transfers_cancel_all")).clicked() {
                    self.transfers.cancel_all();
                }
            });
        });
        for task in &tasks {
            ui.horizontal(|ui| {
                let direction = match task.operation {
                    crate::transfer::TransferOperation::Push { .. } => "↑",
                    crate::transfer::TransferOperation::Pull { .. } => "↓",
                };
                ui.label(direction);
                ui.label(Self::files_transfer_source_label(task));
                // Running rows show live progress without a speed estimate
                // (unreliable for adb pulls — field-trial bug 22); terminal
                // rows show start → end stamps instead.
                let stamp = |started: &Option<String>, finished: &Option<String>| -> String {
                    match (started, finished) {
                        (Some(s), Some(f)) => format!("{s} → {f}"),
                        (None, Some(f)) => f.clone(),
                        (Some(s), None) => format!("{s} → …"),
                        (None, None) => String::new(),
                    }
                };
                match task.state {
                    TransferState::Queued => {
                        let _ = ui.label(
                            RichText::new(self.tr("files.transfer_queued"))
                                .small()
                                .weak(),
                        );
                    }
                    TransferState::Preparing => {
                        let _ = ui.label(
                            RichText::new(self.tr("files.transfer_preparing"))
                                .small()
                                .weak(),
                        );
                    }
                    TransferState::Running => {
                        let fraction = task.progress_fraction();
                        let bytes = desktop_fs::format_bytes(task.bytes_transferred);
                        match fraction {
                            Some(fraction) => {
                                let total = task
                                    .bytes_total
                                    .map(desktop_fs::format_bytes)
                                    .unwrap_or_else(|| "?".to_owned());
                                let progress = egui::ProgressBar::new(fraction as f32)
                                    .desired_width(ui.available_width() * 0.4)
                                    .text(format!("{bytes} / {total}"));
                                ui.add(progress);
                            }
                            None => {
                                let _ = ui.label(
                                    RichText::new(self.tr("files.transfer_indeterminate"))
                                        .small()
                                        .weak(),
                                );
                                let _ = ui.label(RichText::new(bytes).small().weak());
                            }
                        }
                    }
                    TransferState::Completed => {
                        let _ = ui.label(
                            RichText::new(self.tr("files.transfer_completed"))
                                .small()
                                .color(Color32::from_rgb(46, 125, 50)),
                        );
                        let text = stamp(&task.started_at, &task.finished_at);
                        if !text.is_empty() {
                            let _ = ui.label(RichText::new(text).small().weak());
                        }
                    }
                    TransferState::Failed => {
                        let _ = ui.label(
                            RichText::new(format!(
                                "{} {}",
                                self.tr("files.transfer_failed"),
                                task.error.as_deref().unwrap_or("")
                            ))
                            .small()
                            .color(Color32::from_rgb(190, 60, 60)),
                        );
                        let text = stamp(&task.started_at, &task.finished_at);
                        if !text.is_empty() {
                            let _ = ui.label(RichText::new(text).small().weak());
                        }
                    }
                    TransferState::Cancelled => {
                        let _ = ui.label(
                            RichText::new(self.tr("files.transfer_cancelled"))
                                .small()
                                .weak(),
                        );
                        let text = stamp(&task.started_at, &task.finished_at);
                        if !text.is_empty() {
                            let _ = ui.label(RichText::new(text).small().weak());
                        }
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if task.state.is_active()
                        && ui.button(self.tr("files.transfer_cancel")).clicked()
                    {
                        self.transfers.cancel(task.id);
                    }
                    if task.state == TransferState::Failed
                        && ui.button(self.tr("files.transfer_retry")).clicked()
                    {
                        self.transfers.retry(task.id);
                    }
                    // Completed-transfer shortcuts (field-trial bug 10):
                    // pulled files open on the PC, pushed files jump back to
                    // their destination directory in the Files page. Local
                    // targets are existence-checked first; missing ones raise
                    // a modal alert instead of invoking Explorer (bug 14).
                    // The three shortcut buttons get extra padding so their
                    // labels are not flush against the borders (bug 15).
                    if task.state == TransferState::Completed {
                        let saved_padding = ui.spacing().button_padding;
                        ui.spacing_mut().button_padding = egui::vec2(8.0, 4.0);
                        match &task.operation {
                            crate::transfer::TransferOperation::Pull { destination, .. } => {
                                if ui.button(self.tr("files.open_folder")).clicked() {
                                    match destination.parent().filter(|p| p.is_dir()) {
                                        Some(parent) => {
                                            if let Err(err) = crate::fs_utils::open_path(parent) {
                                                self.set_error(err);
                                            }
                                        }
                                        None => {
                                            self.files_alert = Some(self.tr_args(
                                                "files.open_missing",
                                                &[("path", destination.display().to_string())],
                                            ))
                                        }
                                    }
                                }
                                if ui.button(self.tr("files.open_file")).clicked() {
                                    if destination.is_file() {
                                        if let Err(err) = crate::fs_utils::open_path(destination) {
                                            self.set_error(err);
                                        }
                                    } else {
                                        self.files_alert = Some(self.tr_args(
                                            "files.open_missing",
                                            &[("path", destination.display().to_string())],
                                        ));
                                    }
                                }
                            }
                            crate::transfer::TransferOperation::Push { destination, .. } => {
                                if ui.button(self.tr("files.jump_to_destination")).clicked() {
                                    let device = task.device.clone();
                                    self.jump_files_to_remote_destination(&device, destination);
                                }
                            }
                        }
                        ui.spacing_mut().button_padding = saved_padding;
                    }
                });
            });
        }
    }

    /// Switch the Files page to `device` and open the directory containing
    /// the remote `destination` path (field-trial bug 10).
    fn jump_files_to_remote_destination(&mut self, device: &str, destination: &str) {
        self.files_serial = Some(device.to_owned());
        self.files_run_as_package = None;
        match crate::remote_fs::RemotePath::new(destination)
            .ok()
            .and_then(|path| path.parent())
        {
            Some(parent) => {
                let parent = parent.clone();
                self.files_navigate(parent);
            }
            None => {
                let root = RemotePath::root();
                self.files_navigate(root);
            }
        }
    }

    fn ui_files_dialogs(&mut self, ctx: &egui::Context) {
        // Modal alert for missing local transfer targets (bug 14): requires
        // an explicit OK, unlike the passive status line.
        if let Some(message) = self.files_alert.clone() {
            let mut open = true;
            egui::Window::new(self.tr("files.alert_title"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(message);
                    ui.add_space(8.0);
                    ui.vertical_centered(|ui| {
                        if ui.button(self.tr("files.alert_ok")).clicked() {
                            self.files_alert = None;
                        }
                    });
                });
            if !open {
                self.files_alert = None;
            }
        }

        if self.files_show_mkdir {
            let mut open = true;
            egui::Window::new(self.tr("files.mkdir"))
                .open(&mut open)
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.label(self.tr("files.mkdir_hint"));
                    let response = ui.text_edit_singleline(&mut self.files_mkdir_input);
                    super::text_menu::text_edit_menu(
                        &response,
                        &mut self.files_mkdir_input,
                        &self.i18n,
                    );
                    ui.horizontal(|ui| {
                        if ui.button(self.tr("files.create")).clicked() {
                            let name = self.files_mkdir_input.trim().to_owned();
                            if name.is_empty() {
                                self.set_error(self.tr("files.mkdir_empty"));
                            } else if let Ok(target) = self.files_cwd.join(&name) {
                                self.files_show_mkdir = false;
                                self.files_spawn_op(move |fs| {
                                    fs.mkdir(&target).map_err(|err| err.to_string())
                                });
                            }
                        }
                        if ui.button(self.tr("files.cancel")).clicked() {
                            self.files_show_mkdir = false;
                        }
                    });
                });
            if !open {
                self.files_show_mkdir = false;
            }
        }

        if let Some(target_name) = self.files_rename_target.clone() {
            let mut open = true;
            let title = if self.files_move_mode {
                self.tr("files.move")
            } else {
                self.tr("files.rename")
            };
            egui::Window::new(title)
                .open(&mut open)
                .collapsible(false)
                .show(ctx, |ui| {
                    if self.files_move_mode {
                        ui.label(self.tr_args("files.move_hint", &[("name", target_name.clone())]));
                    } else {
                        ui.label(
                            self.tr_args("files.rename_hint", &[("name", target_name.clone())]),
                        );
                    }
                    let response = ui.text_edit_singleline(&mut self.files_rename_input);
                    super::text_menu::text_edit_menu(
                        &response,
                        &mut self.files_rename_input,
                        &self.i18n,
                    );
                    ui.horizontal(|ui| {
                        if ui.button(self.tr("files.apply")).clicked() {
                            let input = self.files_rename_input.trim().to_owned();
                            let result = if self.files_move_mode {
                                RemotePath::new(&input).and_then(|dir| dir.join(&target_name))
                            } else {
                                self.files_cwd.join(&input)
                            };
                            match result {
                                Ok(destination) => {
                                    if let Ok(source) = self.files_cwd.join(&target_name) {
                                        self.files_spawn_op(move |fs| {
                                            fs.rename(&source, &destination)
                                                .map_err(|err| err.to_string())
                                        });
                                    }
                                    self.files_rename_target = None;
                                    self.files_move_mode = false;
                                }
                                Err(err) => self.set_error(err.to_string()),
                            }
                        }
                        if ui.button(self.tr("files.cancel")).clicked() {
                            self.files_rename_target = None;
                            self.files_move_mode = false;
                        }
                    });
                });
            if !open {
                self.files_rename_target = None;
                self.files_move_mode = false;
            }
        }

        if let Some(pending) = &self.files_delete_pending {
            let mut open = true;
            let mut confirm = false;
            let mut cancel = false;
            egui::Window::new(self.tr("files.delete"))
                .open(&mut open)
                .collapsible(false)
                .show(ctx, |ui| {
                    // One confirmation for the whole batch, stating the count
                    // (PRD §6.6).
                    ui.label(self.tr_args(
                        "files.delete_confirm",
                        &[("count", pending.names.len().to_string())],
                    ));
                    if pending.contains_directory {
                        ui.label(self.tr("files.delete_confirm_dirs"));
                    }
                    let preview = pending.names[..pending.names.len().min(8)].join(", ");
                    ui.label(RichText::new(preview).small().weak());
                    ui.horizontal(|ui| {
                        confirm = ui.button(self.tr("files.delete_confirm_button")).clicked();
                        cancel = ui.button(self.tr("files.cancel")).clicked();
                    });
                });
            if !open || cancel {
                self.files_delete_pending = None;
            } else if confirm {
                // The background list is still interactive. Use the selection
                // captured when confirmation opened, even if it changed since.
                let targets: Vec<_> = pending
                    .names
                    .iter()
                    .filter_map(|name| self.files_cwd.join(name).ok())
                    .collect();
                self.files_delete_pending = None;
                self.files_spawn_op(move |fs| {
                    for target in targets {
                        fs.delete(&target).map_err(|err| err.to_string())?;
                    }
                    Ok(())
                });
            }
        }

        // APK drop onto the Files page: install, upload here, or cancel
        // (PRD §6.5). The transfer/install both ride shared infrastructure.
        if let Some(paths) = self.files_pending_apk_drop.clone() {
            if paths.is_empty() {
                self.files_pending_apk_drop = None;
                return;
            }
            let mut open = true;
            egui::Window::new(self.tr("files.apk_drop_title"))
                .open(&mut open)
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.label(
                        self.tr_args("files.apk_drop_hint", &[("count", paths.len().to_string())]),
                    );
                    ui.horizontal(|ui| {
                        if ui.button(self.tr("files.apk_drop_install")).clicked() {
                            let device_id = self
                                .files_serial
                                .as_deref()
                                .and_then(|serial| self.device_id_for_transport(serial));
                            let Some(device_id) = device_id else {
                                self.files_pending_apk_drop = None;
                                return;
                            };
                            let payload = crate::app::DroppedPayload {
                                apk_paths: paths.clone(),
                                install_apks: true,
                                ..Default::default()
                            };
                            self.files_pending_apk_drop = None;
                            self.start_drop_task(device_id, payload);
                        }
                        if ui.button(self.tr("files.apk_drop_upload")).clicked() {
                            for path in &paths {
                                let name = path
                                    .file_name()
                                    .map(|name| name.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| "app.apk".to_owned());
                                if let (Some(serial), Ok(destination)) =
                                    (self.files_serial.clone(), self.files_cwd.join(&name))
                                {
                                    self.transfers.enqueue_push(
                                        serial,
                                        path.clone(),
                                        destination.as_str().to_owned(),
                                    );
                                }
                            }
                            self.files_pending_apk_drop = None;
                        }
                        if ui.button(self.tr("files.cancel")).clicked() {
                            self.files_pending_apk_drop = None;
                        }
                    });
                });
            if !open {
                self.files_pending_apk_drop = None;
            }
        }
    }
}

#[cfg(test)]
mod selection_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote_fs::RemoteEntry;

    pub(super) fn entry(name: &str, dir: bool, size: u64, mtime: Option<u64>) -> RemoteEntry {
        RemoteEntry {
            name: name.to_owned(),
            kind: if dir {
                RemoteEntryKind::Directory
            } else {
                RemoteEntryKind::File
            },
            size,
            modified_unix_secs: mtime,
        }
    }

    #[test]
    fn sorting_puts_directories_first_then_field() {
        let mut entries = vec![
            entry("b.txt", false, 30, Some(300)),
            entry("z-dir", true, 0, None),
            entry("a.txt", false, 10, Some(100)),
        ];
        sort_entries(
            &mut entries,
            FilesSort {
                field: FilesSortField::Name,
                ascending: true,
            },
        );
        assert_eq!(entries[0].name, "z-dir"); // directories first
        assert_eq!(entries[1].name, "a.txt");
        assert_eq!(entries[2].name, "b.txt");
    }

    /// Empirical reproduction of the Files-page double-click with synthetic
    /// pointer input (no window needed). Mirrors the exact widget structure
    /// of a listing row: `ScrollArea::show_rows` + `ui.horizontal` + a
    /// click-sensing truncated `Label` name cell, with the app's widened
    /// double-click window.
    #[test]
    fn directory_name_double_click_registers_in_ui_harness() {
        use egui::{CentralPanel, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
        use std::sync::atomic::Ordering;

        let ctx = egui::Context::default();
        // Same option the app sets at startup (AdbCollectorApp::new).
        ctx.options_mut(|options| options.input_options.max_double_click_delay = 0.5);

        let label_rect = std::sync::Arc::new(std::sync::Mutex::new(Rect::NOTHING));
        let singles = std::sync::Arc::new(std::sync::Mutex::new(0u32));
        let double_fired = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));

        let run_frame = |time: f64, events: Vec<egui::Event>| {
            let rect_cell = label_rect.clone();
            let singles = singles.clone();
            let double_fired = double_fired.clone();
            let input = RawInput {
                time: Some(time),
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, true])
                        .show_rows(ui, 26.0, 1, |ui, range| {
                            for _index in range {
                                ui.horizontal(|ui| {
                                    let mut checked = false;
                                    ui.checkbox(&mut checked, "");
                                    ui.label("📁");
                                    let response = ui.selectable_label(
                                        false,
                                        egui::RichText::new("Directory Name").strong(),
                                    );
                                    *rect_cell.lock().unwrap() = response.rect;
                                    if response.clicked() {
                                        *singles.lock().unwrap() += 1;
                                    }
                                    if response.double_clicked() {
                                        double_fired.store(true, Ordering::SeqCst);
                                    }
                                });
                            }
                        });
                });
            });
        };

        // Frame 0: discover the label position (no input).
        run_frame(0.0, Vec::new());
        let pos = label_rect.lock().unwrap().center();
        assert!(label_rect.lock().unwrap().is_positive(), "label rendered");

        let press = || egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::default(),
        };
        let release = || egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::default(),
        };
        let moved = |pos: Pos2| egui::Event::PointerMoved(pos);

        // First click: press at t=0.05, release at t=0.10.
        run_frame(0.05, vec![moved(pos), press()]);
        run_frame(0.10, vec![release()]);
        assert_eq!(*singles.lock().unwrap(), 1, "single click registers");
        assert!(!double_fired.load(Ordering::SeqCst));

        // Second click 250ms later — within the 0.5s window.
        run_frame(0.35, vec![press()]);
        run_frame(0.40, vec![release()]);

        assert_eq!(*singles.lock().unwrap(), 2, "second click registers");
        assert!(
            double_fired.load(Ordering::SeqCst),
            "double click must fire with the widened window"
        );
    }

    #[test]
    fn sorting_by_size_desc_and_modified() {
        let mut entries = vec![
            entry("small", false, 10, Some(1)),
            entry("big", false, 900, Some(2)),
        ];
        sort_entries(
            &mut entries,
            FilesSort {
                field: FilesSortField::Size,
                ascending: false,
            },
        );
        assert_eq!(entries[0].name, "big");

        sort_entries(
            &mut entries,
            FilesSort {
                field: FilesSortField::Modified,
                ascending: true,
            },
        );
        assert_eq!(entries[0].name, "small");

        // Unknown mtime always sorts last.
        let mut entries = vec![
            entry("known", false, 1, Some(5)),
            entry("unknown", false, 1, None),
        ];
        sort_entries(
            &mut entries,
            FilesSort {
                field: FilesSortField::Modified,
                ascending: false,
            },
        );
        assert_eq!(entries[0].name, "known");
    }
}
