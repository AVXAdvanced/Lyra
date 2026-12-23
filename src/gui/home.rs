//! Home: the staged files, the form that says how to lock or open them, and
//! the jobs that do it.
//!
//! What's staged decides the form: packages are decrypted, everything else is
//! encrypted. With both staged, the user picks which to work on.

use super::*;

/// How many files a message lists before "and N more".
const FILES_SHOWN: usize = 200;

/// Which field of the form a problem belongs to; matches `Problem` in
/// `ui/workspace.slint`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Field {
    General = 0,
    Name = 1,
    Password = 2,
    Confirm = 3,
    Keys = 4,
}

pub(super) struct Entry {
    id: i32,
    path: PathBuf,
    is_dir: bool,
    /// Set for a `.lyra` file, which is decrypted and never encrypted again.
    package: Option<PackageStatus>,
    /// The id of the group it's encrypted with; unused for packages.
    group: u32,
    selected: bool,
    /// `None` while a folder's size is still being computed.
    size: Option<u64>,
}

/// Whether a staged package can be opened.
enum PackageStatus {
    /// Needs a password.
    Locked,
    /// A password the user entered opens it.
    Unlocked(SecretString),
    /// Locked with keys, not checked yet: tried when decrypting.
    KeyUnchecked,
    /// One of the user's keys opens it.
    MyKey,
    /// None of the user's keys opens it, or they can't be read. Checked again
    /// when the keys change.
    NoKey(String),
    /// Can't be opened, and why.
    Bad(String),
}

impl PackageStatus {
    fn ready(&self) -> bool {
        matches!(self, Self::Unlocked(_) | Self::KeyUnchecked | Self::MyKey)
    }

    /// The text beside the package in the list, and its state there.
    fn label(&self, alone: bool) -> (String, i32) {
        match self {
            Self::Locked => (tr!("Password required"), 0),
            Self::Unlocked(_) => (tr!("Unlocked"), 1),
            Self::MyKey => (tr!("Opens with your key"), 1),
            // a single package is only checked when decrypting
            Self::KeyUnchecked if alone => (tr!("Locked with a key"), 0),
            Self::KeyUnchecked => (tr!("Checking…"), 3),
            Self::NoKey(_) => (tr!("No matching key"), 2),
            Self::Bad(_) => (tr!("Cannot be opened"), 2),
        }
    }
}

/// Files encrypted together into one package. There's always one while
/// anything is staged to encrypt; more once files are moved apart.
struct Group {
    id: u32,
    /// The package's name, without `.lyra`. Only used with several groups:
    /// a single one is named in the form.
    name: String,
    /// The name was typed in, so it no longer follows the files.
    named: bool,
}

/// Everything Home remembers between callbacks.
#[derive(Default)]
pub(super) struct Home {
    entries: Vec<Entry>,
    next_id: i32,
    /// What's staged to encrypt, in the order shown.
    groups: Vec<Group>,
    next_group: u32,
    /// Where the items being dragged would go if let go now.
    drop_target: groups::Drop,
    /// Files dropped in the current drag, collected before staging as a batch.
    pending_drop: Vec<PathBuf>,
    /// The form is for decrypting the staged packages.
    decrypt: bool,
    /// Where the result goes, and whether the user picked it themselves.
    target_dir: PathBuf,
    dir_chosen: bool,
    /// The package name was typed in, so it no longer follows the files.
    name_typed: bool,
    /// Who can open the package being encrypted, in the order shown.
    lock_targets: Vec<LockTarget>,
    /// A password is being tried on the packages.
    checking: bool,
    /// The entry Shift-clicking and the arrow keys go from.
    anchor: Option<i32>,
    /// What the last job made, for "Show in Finder".
    result: Option<PathBuf>,
}

impl Home {
    /// Each group's items and the staged packages, as indexes into the
    /// entries, in the order shown.
    fn members(&self) -> (Vec<Vec<usize>>, Vec<usize>) {
        let of = |id: u32| {
            (0..self.entries.len())
                .filter(|&i| self.entries[i].package.is_none() && self.entries[i].group == id)
                .collect()
        };
        let packages = (0..self.entries.len()).filter(|&i| self.entries[i].package.is_some()).collect();
        (self.groups.iter().map(|g| of(g.id)).collect(), packages)
    }

    /// The entries as indexes, from the top of the list to the bottom.
    fn shown_order(&self) -> Vec<usize> {
        let (groups, packages) = self.members();
        groups.into_iter().flatten().chain(packages).collect()
    }

    /// A new, empty group at `at` among the groups; gives its id. The group
    /// there was until now takes the name typed in the form with it.
    fn new_group(&mut self, at: usize, form_name: &str) -> u32 {
        if let ([only], true) = (self.groups.as_mut_slice(), self.name_typed) {
            only.name = form_name.trim().trim_end_matches(".lyra").trim().to_string();
            only.named = !only.name.is_empty();
        }
        let id = self.next_group;
        self.next_group += 1;
        let at = at.min(self.groups.len());
        self.groups.insert(at, Group { id, name: String::new(), named: false });
        id
    }

    /// Drops empty groups. Back to one, the form names the package again.
    fn tidy_groups(&mut self) {
        let entries = &self.entries;
        self.groups.retain(|g| entries.iter().any(|e| e.package.is_none() && e.group == g.id));
        if let [only] = self.groups.as_mut_slice() {
            only.named = false;
        }
    }

    /// Names the groups that weren't named by hand after their files.
    fn name_groups(&mut self) {
        let (members, _) = self.members();
        let mut taken: Vec<String> = self.groups.iter().filter(|g| g.named).map(|g| g.name.clone()).collect();
        for (g, members) in members.iter().enumerate() {
            if !self.groups[g].named {
                let files: Vec<&Entry> = members.iter().map(|&i| &self.entries[i]).collect();
                let name = free_package_name(&self.target_dir, &default_package_name(&files), &taken);
                taken.push(name.clone());
                self.groups[g].name = name;
            }
        }
    }

    /// The items that move when `index` is dragged: all the selected ones if
    /// it's one of them. Packages stay where they are.
    fn dragged(&self, index: usize) -> Vec<usize> {
        let movable = |&i: &usize| self.entries[i].package.is_none();
        match self.entries.get(index) {
            Some(e) if e.selected => (0..self.entries.len()).filter(|&i| self.entries[i].selected).filter(movable).collect(),
            Some(_) => vec![index].into_iter().filter(movable).collect(),
            None => Vec::new(),
        }
    }

    /// The group all of `items` are in, if it's just one, and whether they
    /// are everything in it.
    fn group_of(&self, items: &[usize]) -> (Option<usize>, bool) {
        let (members, _) = self.members();
        let from = members.iter().position(|m| items.iter().all(|i| m.contains(i)));
        (from, from.is_some_and(|g| members[g].len() == items.len()))
    }
}

struct LockTarget {
    name: String,
    public: PublicKey,
    mine: bool,
    checked: bool,
}

/// How many packages a password is tried on at once. Each try derives a key
/// with scrypt, which takes about 256 MiB of memory.
const PASSWORD_TRIES_AT_ONCE: usize = 2;

/// Why the form can't go ahead, and the field to say it beside.
type Refusal = (Field, String);

pub(super) fn connect(ui: &AppWindow) {
    ui.on_browse(browse);
    ui.on_select(|i, toggle, extend| with_app(|app| app.select(i as usize, toggle, extend)));
    ui.on_select_step(|d| with_app(|app| app.select_step(d)));
    ui.on_deselect(|| with_app(|app| app.deselect()));
    ui.on_remove_item(|i| with_app(|app| app.remove(i as usize)));
    ui.on_remove_selected(|| with_app(|app| app.remove_selected()));
    ui.on_clear_all(|| with_app(|app| app.clear()));
    ui.on_mode_changed(|decrypt| with_app(|app| app.set_mode(decrypt)));
    ui.on_name_edited(|name| {
        with_app(|app| {
            app.state.borrow_mut().home.name_typed = !name.trim().is_empty();
            app.clear_error();
        })
    });
    ui.on_form_edited(|| with_app(|app| app.clear_error()));
    ui.on_lock_toggled(|i| with_app(|app| app.lock_toggled(i as usize)));
    ui.on_lock_mode_changed(|| with_app(|app| app.clear_error()));
    ui.on_choose_folder(|| with_app(|app| app.choose_folder()));
    ui.on_submit(|| with_app(|app| app.submit(None)));
    ui.on_encrypt_group(|g| with_app(|app| app.submit(Some(g as usize))));
    ui.on_rename_group(|g, name| with_app(|app| app.rename_group(g as usize, &name)));
    ui.on_group_selected(|| with_app(|app| app.group_selected()));
    ui.on_split_all(|| with_app(|app| app.split_all()));
    ui.on_merge_all(|| with_app(|app| app.merge_all()));
    ui.on_drag_items(|i, y| with_app(|app| app.drag_items(i as usize, y)));
    ui.on_drop_items(|i| with_app(|app| app.drop_items(i as usize)));
    ui.on_reveal_result(|| {
        with_app(|app| {
            if let Some(path) = &app.state.borrow().home.result {
                reveal_in_file_manager(path);
            }
        })
    });
}

fn browse(folders: bool) {
    let dialog = rfd::FileDialog::new().set_title(tr!("Choose files to stage"));
    #[cfg(target_os = "macos")]
    let picked = if folders { dialog.pick_folders() } else { dialog.pick_files_or_folders() };
    #[cfg(not(target_os = "macos"))]
    let picked = if folders { dialog.pick_folders() } else { dialog.pick_files() };
    if let Some(paths) = picked {
        with_app(|app| app.stage(paths));
    }
}

impl App {
    fn accepting_files(&self) -> bool {
        let ui = self.ui();
        !ui.get_kd_open() && !ui.get_install_open() && ui.get_phase() != Phase::Working
    }

    pub(super) fn set_drag_over(&self, over: bool) {
        let ui = self.ui();
        let over = over && self.accepting_files();
        // Files dragged over any page land on Home, so show it.
        if over {
            ui.set_tab(0);
        }
        ui.set_drag_over(over);
    }

    /// winit delivers one `DroppedFile` per file; batch them so a drop of
    /// twenty files is staged as one gesture.
    pub(super) fn queue_drop(&self, path: PathBuf) {
        let mut st = self.state.borrow_mut();
        st.home.pending_drop.push(path);
        if st.home.pending_drop.len() == 1 {
            slint::Timer::single_shot(Duration::from_millis(40), || {
                with_app(|app| {
                    let paths = std::mem::take(&mut app.state.borrow_mut().home.pending_drop);
                    app.ui().set_drag_over(false);
                    app.stage(paths);
                    // dropping doesn't bring a window forward, and the
                    // password is typed next
                    app.ui().window().with_winit_window(|w| w.focus_window());
                })
            });
        }
    }

    pub(super) fn stage(&self, paths: Vec<PathBuf>) {
        if !self.accepting_files() {
            return;
        }
        let ui = self.ui();
        ui.set_tab(0);
        let mut folders = Vec::new();
        let mut added = 0;
        let form_name = ui.get_pkg_name();
        {
            let mut st = self.state.borrow_mut();
            let home = &mut st.home;
            // Files to encrypt join the group there is. Once there are
            // several, what's added together becomes a group of its own.
            let mut group = None;
            for path in paths {
                let path = fs::canonicalize(&path).unwrap_or(path);
                if home.entries.iter().any(|e| e.path == path) {
                    continue;
                }
                let Ok(meta) = fs::metadata(&path) else { continue };
                let id = home.next_id;
                home.next_id += 1;
                let is_dir = meta.is_dir();
                let package = is_package(&path, is_dir);
                let group = if package {
                    0
                } else {
                    *group.get_or_insert_with(|| match home.groups.as_slice() {
                        [only] => only.id,
                        many => home.new_group(many.len(), &form_name),
                    })
                };
                if is_dir {
                    folders.push((id, path.clone()));
                }
                home.entries.push(Entry {
                    id,
                    is_dir,
                    group,
                    package: package.then(|| match lyra::package_kind(&path) {
                        Ok(PackageKind::Password) => PackageStatus::Locked,
                        Ok(PackageKind::Keys) => PackageStatus::KeyUnchecked,
                        Err(e) => PackageStatus::Bad(error_text(&e)),
                    }),
                    path,
                    selected: false,
                    size: (!is_dir).then_some(meta.len()),
                });
                added += 1;
            }
        }
        for (id, path) in folders {
            spawn_folder_size(id, path);
        }
        if added > 0 {
            self.clear_result();
        }
        self.refresh();
        if added > 0 {
            ui.invoke_pluck(0.5 + 0.05 * added.min(10) as f32);
            self.check_keys();
            ui.invoke_focus_form();
        }
    }

    // ---- the list ----

    fn select(&self, index: usize, toggle: bool, extend: bool) {
        let mut st = self.state.borrow_mut();
        let home = &mut st.home;
        let Some(id) = home.entries.get(index).map(|e| e.id) else { return };
        if extend {
            // everything shown between the two, whatever groups it's in
            let order = home.shown_order();
            let at = |id: i32| order.iter().position(|&i| home.entries[i].id == id);
            let to = at(id).unwrap_or(0);
            let from = home.anchor.and_then(at).unwrap_or(to);
            let range = from.min(to)..=from.max(to);
            for (k, i) in order.into_iter().enumerate() {
                home.entries[i].selected = range.contains(&k);
            }
        } else {
            for e in &mut home.entries {
                e.selected = if toggle { e.selected != (e.id == id) } else { e.id == id };
            }
            home.anchor = Some(id);
        }
        drop(st);
        self.show_items();
    }

    /// The arrow keys: from the selected item to the next or previous one.
    fn select_step(&self, step: i32) {
        let st = self.state.borrow();
        let home = &st.home;
        let order = home.shown_order();
        if order.is_empty() {
            return;
        }
        let last = order.len() as i32 - 1;
        let current = order.iter().position(|&i| home.entries[i].selected && Some(home.entries[i].id) == home.anchor);
        let at = match current {
            Some(k) => (k as i32 + step).clamp(0, last),
            None if step > 0 => 0,
            None => last,
        };
        let index = order[at as usize];
        let (groups, packages) = home.members();
        let layout = groups::list_layout(&groups, &packages);
        let row = layout.rows.iter().find(|r| r.kind == groups::RowKind::Item && r.item == index);
        let place = row.map(|r| (r.y, r.h));
        drop(st);
        self.select(index, false, false);
        if let Some((y, h)) = place {
            self.ui().invoke_scroll_to(y, h);
        }
    }

    fn deselect(&self) {
        for e in &mut self.state.borrow_mut().home.entries {
            e.selected = false;
        }
        self.show_items();
    }

    fn remove(&self, index: usize) {
        let mut st = self.state.borrow_mut();
        if index < st.home.entries.len() {
            st.home.entries.remove(index);
        }
        drop(st);
        self.clear_error();
        self.refresh();
    }

    fn remove_selected(&self) {
        self.state.borrow_mut().home.entries.retain(|e| !e.selected);
        self.clear_error();
        self.refresh();
    }

    pub(super) fn clear(&self) {
        self.state.borrow_mut().home.entries.clear();
        self.clear_result();
        self.refresh();
    }

    // ---- groups ----

    /// Items are being dragged; `y` is the pointer's height in the list.
    pub(super) fn drag_items(&self, index: usize, y: f32) {
        let mut st = self.state.borrow_mut();
        let home = &mut st.home;
        let items = home.dragged(index);
        if items.is_empty() {
            return;
        }
        let (from, whole) = home.group_of(&items);
        let (groups, packages) = home.members();
        let (target, marker) = groups::list_layout(&groups, &packages).drop_at(y, from, whole);
        home.drop_target = target;
        drop(st);
        let ui = self.ui();
        ui.set_drag_count(items.len() as i32);
        ui.set_drop_group(match target {
            groups::Drop::Stay => -1,
            groups::Drop::Join(g) => g as i32,
            groups::Drop::New(_) => -2,
        });
        ui.set_drop_line_y(marker);
    }

    /// The dragged items were let go.
    pub(super) fn drop_items(&self, index: usize) {
        self.ui().set_drop_group(-1);
        let mut st = self.state.borrow_mut();
        let items = st.home.dragged(index);
        let target = std::mem::take(&mut st.home.drop_target);
        drop(st);
        self.move_items(&items, target);
    }

    fn move_items(&self, items: &[usize], target: groups::Drop) {
        let form_name = self.ui().get_pkg_name();
        let mut st = self.state.borrow_mut();
        let home = &mut st.home;
        let id = match target {
            groups::Drop::Join(g) => home.groups.get(g).map(|g| g.id),
            groups::Drop::New(at) if !items.is_empty() => Some(home.new_group(at, &form_name)),
            _ => None,
        };
        let Some(id) = id else { return };
        for &i in items {
            home.entries[i].group = id;
        }
        drop(st);
        self.clear_error();
        self.refresh();
    }

    /// The selected files become a group of their own.
    pub(super) fn group_selected(&self) {
        let st = self.state.borrow();
        let home = &st.home;
        let items: Vec<usize> =
            (0..home.entries.len()).filter(|&i| home.entries[i].selected && home.entries[i].package.is_none()).collect();
        let at = home.groups.len();
        let whole = home.group_of(&items).1;
        drop(st);
        if !whole {
            self.move_items(&items, groups::Drop::New(at));
        }
    }

    /// Every file becomes a package of its own.
    pub(super) fn split_all(&self) {
        let form_name = self.ui().get_pkg_name();
        let mut st = self.state.borrow_mut();
        let home = &mut st.home;
        for i in home.members().0.into_iter().flatten().skip(1) {
            let id = home.new_group(usize::MAX, &form_name);
            home.entries[i].group = id;
        }
        drop(st);
        self.clear_error();
        self.refresh();
    }

    /// Everything goes back into one package.
    pub(super) fn merge_all(&self) {
        let mut st = self.state.borrow_mut();
        let home = &mut st.home;
        let Some(id) = home.groups.first().map(|g| g.id) else { return };
        for e in &mut home.entries {
            e.group = id;
        }
        drop(st);
        self.clear_error();
        self.refresh();
    }

    /// A group's name was typed in. An empty one goes back to following the
    /// files.
    fn rename_group(&self, index: usize, name: &str) {
        let mut st = self.state.borrow_mut();
        let Some(group) = st.home.groups.get_mut(index) else { return };
        group.name = name.trim().trim_end_matches(".lyra").trim().to_string();
        group.named = !group.name.is_empty();
        st.home.name_groups();
        drop(st);
        self.clear_error();
        self.show_items();
    }

    pub(super) fn folder_sized(&self, id: i32, bytes: u64) {
        if let Some(e) = self.state.borrow_mut().home.entries.iter_mut().find(|e| e.id == id) {
            e.size = Some(bytes);
        }
        self.show_items();
    }

    /// Brings everything on Home in line with the staged entries.
    pub(super) fn refresh(&self) {
        let ui = self.ui();
        let mut st = self.state.borrow_mut();
        let home = &mut st.home;
        home.tidy_groups();
        let n = home.entries.len();
        let packages = home.entries.iter().filter(|e| e.package.is_some()).count();
        // with both kinds staged it stays as it was
        if packages == 0 || packages == n {
            let decrypt = packages > 0;
            if home.decrypt != decrypt {
                home.decrypt = decrypt;
                home.dir_chosen = false;
            }
        }
        if n == 0 {
            // the next files start from a fresh form
            home.dir_chosen = false;
            home.name_typed = false;
        }
        drop(st);
        if n == 0 {
            ui.set_password(SharedString::new());
            ui.set_confirm(SharedString::new());
            self.load_lock_targets(false);
        }
        if ui.get_phase() != Phase::Working {
            ui.set_phase(if n == 0 { Phase::Idle } else { Phase::Staged });
        }
        // the form settles where packages go, which their names depend on
        self.show_form();
        self.show_items();
    }

    fn show_items(&self) {
        let ui = self.ui();
        let st = self.state.borrow();
        let entries = &st.home.entries;
        let packages = entries.iter().filter(|e| e.package.is_some()).count();
        let items = entries
            .iter()
            .map(|e| {
                let (status, state) = e.package.as_ref().map(|p| p.label(packages == 1)).unwrap_or_default();
                StagedItem {
                    id: e.id,
                    name: file_name(&e.path).into(),
                    tag: type_tag(&e.path, e.is_dir).into(),
                    is_dir: e.is_dir,
                    size: e.size.map_or_else(|| "…".to_string(), human_bytes).into(),
                    package: e.package.is_some(),
                    selected: e.selected,
                    active: e.package.is_some() == st.home.decrypt,
                    status: status.into(),
                    state,
                }
            })
            .collect();
        sync_model(&self.model, items);
        ui.set_any_selected(entries.iter().any(|e| e.selected));

        let (members, staged_packages) = st.home.members();
        let layout = groups::list_layout(&members, &staged_packages);
        let rows = layout
            .rows
            .iter()
            .map(|r| {
                let (name, detail) = match r.kind {
                    groups::RowKind::Card => {
                        let sizes: Option<u64> = members[r.group].iter().map(|&i| entries[i].size).sum();
                        let size = sizes.map_or_else(|| tr!("measuring…"), human_bytes);
                        let detail = trn!("{n} item, {}", "{n} items, {}", members[r.group].len(), size);
                        (st.home.groups[r.group].name.clone(), detail)
                    }
                    _ => Default::default(),
                };
                ListRow {
                    kind: r.kind as i32,
                    y: r.y,
                    h: r.h,
                    item: r.item as i32,
                    group: r.group as i32,
                    inset: r.inset,
                    name: name.into(),
                    detail: detail.into(),
                }
            })
            .collect();
        sync_model(&self.list_rows, rows);
        ui.set_rows_height(layout.height);
        ui.set_group_count(members.len() as i32);
        ui.set_can_split(members.len() == 1 && members[0].len() > 1);
        let selected: Vec<usize> =
            (0..entries.len()).filter(|&i| entries[i].selected && entries[i].package.is_none()).collect();
        ui.set_can_group(!selected.is_empty() && !st.home.group_of(&selected).1);

        let total: Option<u64> = entries.iter().map(|e| e.size).sum();
        let size = total.map_or_else(|| tr!("measuring…"), human_bytes);
        ui.set_summary(trn!("{n} item, {}", "{n} items, {}", entries.len(), size).into());
    }

    // ---- the form ----

    fn set_mode(&self, decrypt: bool) {
        let ui = self.ui();
        let mut st = self.state.borrow_mut();
        st.home.decrypt = decrypt;
        st.home.dir_chosen = false;
        drop(st);
        ui.set_password(SharedString::new());
        ui.set_confirm(SharedString::new());
        self.clear_error();
        self.refresh();
        ui.invoke_focus_form();
    }

    /// Fills in the form from what's staged, leaving what the user typed.
    fn show_form(&self) {
        let ui = self.ui();
        let mut guard = self.state.borrow_mut();
        let State { home, settings, .. } = &mut *guard;
        let decrypt = home.decrypt;
        let chosen: Vec<&Entry> = home.entries.iter().filter(|e| e.package.is_some() == decrypt).collect();
        let others = home.entries.len() - chosen.len();
        let Some(first) = chosen.first() else { return };

        if !home.dir_chosen {
            let on_desktop = if decrypt { settings.extract_on_desktop } else { settings.save_on_desktop };
            home.target_dir =
                on_desktop.then(dirs::desktop_dir).flatten().unwrap_or_else(|| parent_of(&first.path));
        }
        ui.set_folder(short_path(&home.target_dir).into());
        ui.set_decrypting(decrypt);
        ui.set_mixed(others > 0);
        let (files, packages) = if decrypt { (others, chosen.len()) } else { (chosen.len(), others) };
        let encrypt_label = match home.groups.len() {
            g if g > 1 => trn!("Encrypt {n} group", "Encrypt {n} groups", g),
            _ => trn!("Encrypt {n} item", "Encrypt {n} items", files),
        };
        ui.set_encrypt_label(encrypt_label.clone().into());
        ui.set_decrypt_label(trn!("Decrypt {n} package", "Decrypt {n} packages", packages).into());
        ui.set_checking(home.checking);

        if !decrypt {
            if !home.name_typed {
                ui.set_pkg_name(free_package_name(&home.target_dir, &default_package_name(&chosen), &[]).into());
            }
            ui.set_form_action(encrypt_label.into());
            home.name_groups();
            return;
        }

        let statuses: Vec<&PackageStatus> = chosen.iter().filter_map(|e| e.package.as_ref()).collect();
        let locked = statuses.iter().filter(|s| matches!(s, PackageStatus::Locked)).count();
        ui.set_needs_password(locked > 0);
        let note = match statuses.as_slice() {
            [PackageStatus::Locked] => tr!("The contents are extracted into a new folder. Existing files are not overwritten."),
            [PackageStatus::Bad(why)] => tr!("This package cannot be opened: {}", why),
            [PackageStatus::NoKey(why)] => why.clone(),
            [_] => tr!("This package is locked with a key. Lyra uses the matching key on this computer, and no password is required."),
            _ if locked > 0 => {
                tr!("The password is tried on every locked package. Each package is extracted into a new folder.")
            }
            _ => tr!("The contents are extracted into a new folder. Existing files are not overwritten."),
        };
        ui.set_pkg_status(note.into());
        let ready = statuses.iter().filter(|s| s.ready()).count();
        let action = if ready == 0 || ready == statuses.len() || locked == 0 {
            tr!("Decrypt")
        } else {
            tr!("Decrypt {0} of {1}", ready, statuses.len())
        };
        ui.set_form_action(action.into());
    }

    fn choose_folder(&self) {
        let start = self.state.borrow().home.target_dir.clone();
        if let Some(dir) = rfd::FileDialog::new().set_directory(&start).pick_folder() {
            let mut st = self.state.borrow_mut();
            st.home.target_dir = dir;
            st.home.dir_chosen = true;
            drop(st);
            self.clear_error();
            self.refresh();
            self.ui().invoke_focus_form();
        }
    }

    fn refuse(&self, (field, message): Refusal) {
        let ui = self.ui();
        ui.set_error_field(field as i32);
        ui.set_form_error(message.into());
    }

    fn clear_error(&self) {
        let ui = self.ui();
        ui.set_form_error(SharedString::new());
        if ui.get_failed() {
            ui.set_failed(false);
            ui.set_result(SharedString::new());
        }
    }

    /// Back to the plain status line, before anything new.
    fn clear_result(&self) {
        self.clear_error();
        self.state.borrow_mut().home.result = None;
        let ui = self.ui();
        ui.set_result(SharedString::new());
        ui.set_can_reveal(false);
    }

    // ---- keys ----

    /// The user's keys or contacts changed: what can lock a package, and
    /// which packages can be opened.
    pub(super) fn keys_changed(&self) {
        self.load_lock_targets(true);
        for e in &mut self.state.borrow_mut().home.entries {
            if let Some(status @ PackageStatus::NoKey(_)) = &mut e.package {
                *status = PackageStatus::KeyUnchecked;
            }
        }
        self.show_items();
        self.show_form();
        self.check_keys();
    }

    /// Lists the keys a package can be locked with. `keep` leaves the ones
    /// that are ticked; otherwise only the default key is, so a contact
    /// chosen for one package is never silently added to the next.
    fn load_lock_targets(&self, keep: bool) {
        let mut guard = self.state.borrow_mut();
        let State { home, keys, .. } = &mut *guard;
        let before = if keep { std::mem::take(&mut home.lock_targets) } else { Vec::new() };
        let ticked = |public: &PublicKey| {
            before.iter().find(|t| t.public.to_string() == public.to_string()).map(|t| t.checked)
        };
        let any_ticked = before.iter().any(|t| t.checked);
        home.lock_targets = match keys {
            Ok(ring) => ring
                .keys
                .iter()
                .map(|k| (k.name.clone(), &k.public, true, ring.default.as_deref() == Some(&k.id)))
                .chain(ring.contacts.iter().map(|c| (c.name.clone(), &c.public, false, false)))
                .filter_map(|(name, public, mine, default)| {
                    let public: PublicKey = public.parse().ok()?;
                    let checked = ticked(&public).unwrap_or(default && !any_ticked);
                    Some(LockTarget { name, public, mine, checked })
                })
                .collect(),
            Err(_) => Vec::new(),
        };
        drop(guard);
        self.show_lock_choices();
    }

    fn lock_toggled(&self, index: usize) {
        if let Some(t) = self.state.borrow_mut().home.lock_targets.get_mut(index) {
            t.checked = !t.checked;
        }
        self.clear_error();
        self.show_lock_choices();
    }

    pub(super) fn show_lock_choices(&self) {
        let st = self.state.borrow();
        let targets = &st.home.lock_targets;
        let rows = targets
            .iter()
            .map(|t| LockChoice {
                name: t.name.clone().into(),
                fingerprint: t.public.fingerprint().into(),
                mine: t.mine,
                checked: t.checked,
            })
            .collect();
        let mine = targets.iter().filter(|t| t.checked && t.mine).count();
        let others = targets.iter().filter(|t| t.checked && !t.mine).count();
        let note = match (mine, others) {
            (_, 0) => String::new(),
            (0, 1) => tr!("Only this person can open the package. You will not be able to open the package yourself."),
            (0, n) => trn!(
                "Only this {n} person can open the package. You will not be able to open the package yourself.",
                "Only these {n} people can open the package. You will not be able to open the package yourself.",
                n
            ),
            (_, n) => trn!("You and {n} other person can open the package.", "You and {n} other people can open the package.", n),
        };
        drop(st);
        sync_model(&self.lock_model, rows);
        self.ui().set_lock_note(note.into());
    }

    /// With several packages staged, finds out in the background which of the
    /// key-locked ones the user's own keys open. A single one is just tried.
    fn check_keys(&self) {
        let mut guard = self.state.borrow_mut();
        let State { home, keys, .. } = &mut *guard;
        if home.entries.iter().filter(|e| e.package.is_some()).count() < 2 {
            return;
        }
        let packages: Vec<(i32, PathBuf)> = home
            .entries
            .iter()
            .filter(|e| matches!(e.package, Some(PackageStatus::KeyUnchecked)))
            .map(|e| (e.id, e.path.clone()))
            .collect();
        if packages.is_empty() {
            return;
        }
        let (secrets, ids) = match keys {
            Ok(ring) => (ring.secrets.clone(), ring.key_ids()),
            Err(e) => {
                let e = e.clone();
                drop(guard);
                return self.keys_checked(packages.into_iter().map(|(id, _)| id).collect(), Err(e));
            }
        };
        drop(guard);
        thread::spawn(move || {
            let asked = packages.iter().map(|(id, _)| *id).collect();
            let results = secrets.get_all(&ids).map(|keys| {
                let unlock = Unlock::Keys(keys);
                packages.into_iter().map(|(id, p)| (id, lyra::check_unlock(&p, &unlock))).collect::<Vec<_>>()
            });
            let _ = slint::invoke_from_event_loop(move || with_app(|app| app.keys_checked(asked, results)));
        });
    }

    fn keys_checked(&self, asked: Vec<i32>, results: Result<Vec<(i32, lyra::Result<()>)>, String>) {
        let statuses: Vec<(i32, PackageStatus)> = match results {
            Ok(results) => results
                .into_iter()
                .map(|(id, r)| {
                    let status = match r {
                        Ok(()) => PackageStatus::MyKey,
                        Err(LyraError::NoMatchingKey) => PackageStatus::NoKey(no_key_text()),
                        Err(e) => PackageStatus::Bad(error_text(&e)),
                    };
                    (id, status)
                })
                .collect(),
            Err(e) => {
                let why = tr!("Your keys are currently unavailable. {}", e);
                asked.into_iter().map(|id| (id, PackageStatus::NoKey(why.clone()))).collect()
            }
        };
        self.set_statuses(statuses);
        self.show_items();
        self.show_form();
    }

    /// Ids of packages taken off the list in the meantime are passed over.
    fn set_statuses(&self, statuses: Vec<(i32, PackageStatus)>) {
        let mut st = self.state.borrow_mut();
        for (id, status) in statuses {
            if let Some(e) = st.home.entries.iter_mut().find(|e| e.id == id) {
                e.package = Some(status);
            }
        }
    }

    // ---- going ahead ----

    /// Encrypts or decrypts, as the form says; only that group when `group`
    /// is given.
    pub(super) fn submit(&self, group: Option<usize>) {
        let ui = self.ui();
        if ui.get_phase() != Phase::Staged || self.state.borrow().home.checking {
            return;
        }
        self.clear_error();
        let decrypt = self.state.borrow().home.decrypt;
        let started = if decrypt { self.submit_decrypt() } else { self.submit_encrypt(group) };
        if let Err(refusal) = started {
            self.refuse(refusal);
        }
    }

    fn submit_encrypt(&self, group: Option<usize>) -> Result<(), Refusal> {
        let ui = self.ui();
        let with_keys = ui.get_lock_mode() == 1;
        let guard = self.state.borrow();
        let home = &guard.home;
        let (members, _) = home.members();
        if members.is_empty() {
            return Ok(());
        }
        let entries = |items: &[usize]| items.iter().map(|&i| &home.entries[i]).collect::<Vec<&Entry>>();

        let mut packs = Vec::new();
        if members.len() > 1 {
            let mut taken: Vec<String> = Vec::new();
            for (g, items) in members.iter().enumerate().filter(|(g, _)| group.is_none_or(|only| only == *g)) {
                let name = &home.groups[g].name;
                check_name(name).map_err(|e| (Field::General, format!("{name}: {e}")))?;
                let name = free_package_name(&home.target_dir, name, &taken);
                packs.push(Pack::new(&home.target_dir, &name, &entries(items)));
                taken.push(name);
            }
        } else {
            let raw = ui.get_pkg_name();
            let name = raw.trim().trim_end_matches(".lyra").trim();
            check_name(name).map_err(|e| (Field::Name, e))?;
            let pack = Pack::new(&home.target_dir, name, &entries(&members[0]));
            if pack.output.exists() {
                return Err((Field::Name, tr!("{} already exists in that folder.", file_name(&pack.output))));
            }
            packs.push(pack);
        }

        let lock = if with_keys {
            if home.lock_targets.is_empty() {
                return Err((Field::Keys, tr!("Create a key in Keys first, or lock the package with a password.")));
            }
            let keys: Vec<PublicKey> =
                home.lock_targets.iter().filter(|t| t.checked).map(|t| t.public.clone()).collect();
            if keys.is_empty() {
                return Err((Field::Keys, tr!("Select at least one key.")));
            }
            Lock::Keys(keys)
        } else {
            let password = ui.get_password();
            if password.is_empty() {
                return Err((Field::Password, tr!("Enter a password.")));
            }
            let min = guard.settings.min_password.max(0) as usize;
            if password.chars().count() < min {
                return Err((
                    Field::Password,
                    trn!(
                        "Use at least {n} character. The minimum length can be changed in Settings under General.",
                        "Use at least {n} characters. The minimum length can be changed in Settings under General.",
                        min
                    ),
                ));
            }
            if password != ui.get_confirm() {
                return Err((Field::Confirm, tr!("The passwords do not match.")));
            }
            Lock::Password(SecretString::from(password.to_string()))
        };
        drop(guard);

        let caption = match packs.as_slice() {
            [one] => tr!("Encrypting {}", describe_counts(&one.inputs)),
            many => trn!("Creating {n} package", "Creating {n} packages", many.len()),
        };
        let prep = if with_keys { tr!("Locking with your keys") } else { tr!("Deriving key from password") };
        self.start(Job::Encrypt { packs, lock }, caption, prep);
        Ok(())
    }

    fn submit_decrypt(&self) -> Result<(), Refusal> {
        let password = self.ui().get_password();
        let guard = self.state.borrow();
        let locked: Vec<(i32, PathBuf)> = guard
            .home
            .entries
            .iter()
            .filter(|e| matches!(e.package, Some(PackageStatus::Locked)))
            .map(|e| (e.id, e.path.clone()))
            .collect();
        let packages = guard.home.entries.iter().filter(|e| e.package.is_some()).count();
        drop(guard);
        if password.is_empty() || locked.is_empty() {
            return self.decrypt_ready(None);
        }
        let secret = SecretString::from(password.to_string());
        if packages == 1 {
            // decrypting finds out whether it's right, so don't check first
            return self.decrypt_ready(Some(secret));
        }
        self.try_password(secret, locked);
        Ok(())
    }

    /// Tries a password on every package that still needs one, a couple at a
    /// time.
    fn try_password(&self, secret: SecretString, targets: Vec<(i32, PathBuf)>) {
        self.state.borrow_mut().home.checking = true;
        let ui = self.ui();
        ui.set_password(SharedString::new());
        ui.set_checking(true);
        thread::spawn(move || {
            let next = std::sync::atomic::AtomicUsize::new(0);
            let results = std::sync::Mutex::new(Vec::new());
            thread::scope(|scope| {
                for _ in 0..PASSWORD_TRIES_AT_ONCE.min(targets.len()) {
                    scope.spawn(|| {
                        let unlock = Unlock::Password(secret.clone());
                        loop {
                            let k = next.fetch_add(1, Ordering::Relaxed);
                            let Some((id, path)) = targets.get(k) else { break };
                            let r = lyra::check_unlock(path, &unlock);
                            results.lock().unwrap_or_else(|e| e.into_inner()).push((*id, r));
                        }
                    });
                }
            });
            let results = results.into_inner().unwrap_or_else(|e| e.into_inner());
            let _ = slint::invoke_from_event_loop(move || with_app(|app| app.password_tried(secret, results)));
        });
    }

    fn password_tried(&self, secret: SecretString, results: Vec<(i32, lyra::Result<()>)>) {
        let mut opened = 0;
        let mut statuses = Vec::new();
        for (id, r) in results {
            match r {
                Ok(()) => {
                    opened += 1;
                    statuses.push((id, PackageStatus::Unlocked(secret.clone())));
                }
                Err(LyraError::WrongPassphrase) => {}
                Err(e) => statuses.push((id, PackageStatus::Bad(error_text(&e)))),
            }
        }
        self.set_statuses(statuses);
        let mut st = self.state.borrow_mut();
        st.home.checking = false;
        let packages = || st.home.entries.iter().filter_map(|e| e.package.as_ref());
        let locked = packages().filter(|s| matches!(s, PackageStatus::Locked)).count();
        let decrypt = st.home.decrypt;
        drop(st);
        self.show_items();
        self.show_form();
        if locked == 0 && opened > 0 && decrypt {
            // that was the last one: go ahead
            if let Err(refusal) = self.decrypt_ready(None) {
                self.refuse(refusal);
            }
            return;
        }
        if locked > 0 {
            self.refuse((
                Field::Password,
                if opened == 0 {
                    tr!("Incorrect password.")
                } else {
                    trn!(
                        "{n} package still requires a password.",
                        "{n} packages still require a password.",
                        locked
                    )
                },
            ));
        }
        self.ui().invoke_focus_form();
    }

    /// Decrypts every package that can be opened; `password` is for the only
    /// one staged.
    fn decrypt_ready(&self, password: Option<SecretString>) -> Result<(), Refusal> {
        let guard = self.state.borrow();
        let home = &guard.home;
        let mut taken = Vec::new();
        let mut packages = Vec::new();
        let mut locked = 0;
        for e in &home.entries {
            let unlock = match (&e.package, &password) {
                (Some(PackageStatus::Locked), Some(p)) | (Some(PackageStatus::Unlocked(p)), _) => {
                    Unlocker::Password(p.clone())
                }
                (Some(PackageStatus::Locked), None) => {
                    locked += 1;
                    continue;
                }
                (Some(PackageStatus::KeyUnchecked | PackageStatus::MyKey), _) => match &guard.keys {
                    Ok(ring) => Unlocker::MyKeys(ring.secrets.clone(), ring.key_ids()),
                    Err(e) => return Err((Field::Keys, tr!("Your keys are currently unavailable. {}", e))),
                },
                _ => continue,
            };
            let stem = e.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let name = free_folder_name(&home.target_dir, &stem, &taken);
            packages.push(Opening { id: e.id, package: e.path.clone(), dest: home.target_dir.join(&name), unlock });
            taken.push(name);
        }
        drop(guard);
        if packages.is_empty() {
            return Err(if locked > 0 {
                (Field::Password, tr!("Enter a password."))
            } else {
                (Field::General, tr!("None of these packages can be opened."))
            });
        }
        let caption = match packages.as_slice() {
            [one] => tr!("Decrypting {}", file_name(&one.package)),
            many => trn!("Decrypting {n} package", "Decrypting {n} packages", many.len()),
        };
        let with_keys = packages.iter().all(|p| matches!(p.unlock, Unlocker::MyKeys(..)));
        let prep = if with_keys { tr!("Reading your keys") } else { tr!("Deriving key from password") };
        self.start(Job::Decrypt { packages }, caption, prep);
        Ok(())
    }

    fn start(&self, job: Job, caption: String, prep: String) {
        self.clear_result();
        let ui = self.ui();
        // Don't leave the password sitting in UI properties.
        ui.set_password(SharedString::new());
        ui.set_confirm(SharedString::new());
        ui.set_work_caption(caption.into());
        ui.set_work_prep(prep.into());
        ui.set_progress(0.0);
        ui.set_phase(Phase::Working);

        let weak = self.ui.clone();
        thread::spawn(move || {
            let mut last = Instant::now() - Duration::from_secs(1);
            let mut on_progress = move |done: u64, total: u64| {
                let now = Instant::now();
                if now.duration_since(last) < Duration::from_millis(30) && done < total {
                    return;
                }
                last = now;
                let p = if total == 0 { 1.0 } else { done as f32 / total as f32 };
                let _ = weak.upgrade_in_event_loop(move |ui| ui.set_progress(p.min(1.0)));
            };
            let outcome = job.run(&mut on_progress, &mut ask_unmarked);
            let _ = slint::invoke_from_event_loop(move || with_app(|app| app.finish(outcome)));
        });
    }

    /// The user chose whether to keep the files the warning is about.
    pub(super) fn unmarked_answered(&self, keep: bool) {
        self.ui().set_unmarked_open(false);
        if let Some(answer) = self.state.borrow_mut().unmarked_answer.take() {
            let _ = answer.send(keep);
        }
    }

    /// Says how a job went in the status line, and what went wrong in the
    /// form. What was done leaves the list; what wasn't stays for a retry.
    fn finish(&self, outcome: Outcome) {
        let ui = self.ui();
        let decrypted = matches!(outcome, Outcome::Opened { .. });
        let mut problem = None;
        let (done, failed, result) = match outcome {
            Outcome::Sealed { done, failed } => {
                let folder = done.first().map(|d| display_path(&parent_of(&d.output))).unwrap_or_default();
                let text = match done.as_slice() {
                    [] => tr!("Encryption failed"),
                    [one] => tr!("Saved {0} in {1}", file_name(&one.output), folder),
                    many => trn!("Saved {n} package in {}", "Saved {n} packages in {}", many.len(), folder),
                };
                for d in &done {
                    self.record_package(d);
                }
                let skipped: Vec<PathBuf> =
                    done.iter().flat_map(|d| &d.skipped).map(|p| display_path(p).into()).collect();
                if !skipped.is_empty() {
                    ui.set_skipped_files(file_list(&skipped).into());
                    ui.set_skipped_open(true);
                }
                let output = done.first().map(|d| d.output.clone());
                (done.into_iter().flat_map(|d| d.ids).collect::<Vec<_>>(), failed, (text, output))
            }
            Outcome::Opened { done, failed } => {
                let text = match done.as_slice() {
                    [] => tr!("Decryption failed"),
                    [(_, dest, files)] => {
                        trn!("Extracted {n} file to {}", "Extracted {n} files to {}", *files, display_path(dest))
                    }
                    many => trn!(
                        "Extracted {n} package into {}",
                        "Extracted {n} packages into {}",
                        many.len(),
                        display_path(&parent_of(&many[0].1))
                    ),
                };
                let output = done.first().map(|(_, dest, _)| dest.clone());
                (done.into_iter().map(|(id, _, _)| id).collect(), failed, (text, output))
            }
            Outcome::Problem(detail) => {
                problem = Some((Field::Keys, detail));
                (Vec::new(), Vec::new(), (tr!("Keys unavailable"), None))
            }
        };

        problem = problem.or(match failed.as_slice() {
            [] => None,
            [(_, LyraError::WrongPassphrase)] if done.is_empty() => Some((Field::Password, tr!("Incorrect password."))),
            [(_, LyraError::NoMatchingKey)] if done.is_empty() => Some((Field::Keys, no_key_text())),
            [(_, e)] if done.is_empty() => Some((Field::General, error_text(e))),
            many => {
                let lines: Vec<String> =
                    many.iter().map(|(p, e)| format!("{}: {}", file_name(p), error_text(e))).collect();
                let lines = lines.join("\n");
                let text = if decrypted {
                    trn!("{n} could not be opened:\n{}", "{n} could not be opened:\n{}", many.len(), lines)
                } else {
                    trn!("{n} could not be created:\n{}", "{n} could not be created:\n{}", many.len(), lines)
                };
                Some((Field::General, text))
            }
        });

        let mut st = self.state.borrow_mut();
        let settings = st.settings.clone();
        if !done.is_empty() {
            if settings.clear_after {
                st.home.entries.retain(|e| !done.contains(&e.id));
            }
            // the name just used is taken now
            st.home.name_typed = false;
        }
        let (text, output) = result;
        st.home.result = output.clone();
        drop(st);

        ui.set_phase(Phase::Staged);
        self.refresh();
        ui.set_result(text.into());
        ui.set_can_reveal(output.is_some());
        ui.set_failed(done.is_empty());
        if let Some(output) = output {
            ui.invoke_pluck(1.0);
            if settings.reveal_after && !tour_active() {
                reveal_in_file_manager(&output);
            }
        }
        if let Some(problem) = problem {
            self.refuse(problem);
        }
        if ui.get_phase() == Phase::Staged && ui.get_tab() == 0 {
            ui.invoke_focus_form();
        }
    }

    fn record_package(&self, made: &SealedPack) {
        let st = self.state.borrow();
        let packed: Vec<&Entry> = st.home.entries.iter().filter(|e| made.ids.contains(&e.id)).collect();
        let items = if st.settings.history_names {
            packed.iter().map(|e| history::Item { name: file_name(&e.path), is_dir: e.is_dir, size: e.size }).collect()
        } else {
            Vec::new()
        };
        let item_count = made.ids.len();
        let days = st.settings.history_days();
        drop(st);

        let package = made.output.clone();
        let (files, bytes) = (made.files, made.bytes);
        let size = fs::metadata(&package).map(|m| m.len()).unwrap_or(0);
        let now = Local::now().timestamp();
        self.edit_history(|s| {
            let id = s.next_id();
            s.add(Record { id, package, created: now, size, item_count, files, bytes, items });
            s.prune(days, now);
            true
        });
    }

    /// Stages a package from the history on its own, ready for its password.
    pub(super) fn history_decrypt(&self, id: u64) {
        let Some(package) = self.history_package(id) else { return };
        if !package.is_file() {
            return self.refresh_history();
        }
        if self.accepting_files() {
            self.clear();
            self.stage(vec![package]);
        }
    }
}

/// Asks whether to keep extracted files that couldn't be marked as downloaded.
/// Runs on the worker thread and waits for the answer.
pub(super) fn ask_unmarked(package: &Path, files: &[PathBuf]) -> bool {
    let message = tr!("{} was downloaded, but the following files could not be marked as coming from the internet. Your system may open these files without the usual warning. Keep these files only if you trust the creator of the package.", file_name(package));
    let list = file_list(files);
    let (answer, answered) = mpsc::channel();
    let _ = slint::invoke_from_event_loop(move || {
        with_app(|app| {
            app.state.borrow_mut().unmarked_answer = Some(answer);
            let ui = app.ui();
            ui.set_unmarked_message(message.into());
            ui.set_unmarked_files(list.into());
            ui.set_unmarked_open(true);
        })
    });
    answered.recv().unwrap_or(false)
}

/// One file per line. The names can come from whoever made the package.
fn file_list(files: &[PathBuf]) -> String {
    let mut lines: Vec<String> = files
        .iter()
        .take(FILES_SHOWN)
        .map(|f| f.display().to_string().chars().filter(|&c| lyra::is_safe_name_char(c)).collect())
        .collect();
    if files.len() > FILES_SHOWN {
        lines.push(trn!("and {n} more", "and {n} more", files.len() - FILES_SHOWN));
    }
    lines.join("\n")
}

fn no_key_text() -> String {
    tr!("No key on this computer can open this package. If the package was locked with a key from another computer, import that key on the Transfer page in Keys.")
}

// ---- jobs ----

enum Job {
    /// One package after another, all locked the same way.
    Encrypt { packs: Vec<Pack>, lock: Lock },
    /// One after another, into a new folder each.
    Decrypt { packages: Vec<Opening> },
}

/// What failed (package, why) is told apart from what was done, since some
/// of several packages can fail.
enum Outcome {
    Sealed { done: Vec<SealedPack>, failed: Vec<(PathBuf, LyraError)> },
    /// Packages decrypted: id, where to, files.
    Opened { done: Vec<(i32, PathBuf, u64)>, failed: Vec<(PathBuf, LyraError)> },
    /// The user's keys couldn't be read.
    Problem(String),
}

struct Pack {
    /// The entries in it.
    ids: Vec<i32>,
    inputs: Vec<PathBuf>,
    output: PathBuf,
}

impl Pack {
    fn new(dir: &Path, name: &str, entries: &[&Entry]) -> Self {
        Self {
            ids: entries.iter().map(|e| e.id).collect(),
            inputs: entries.iter().map(|e| e.path.clone()).collect(),
            output: dir.join(format!("{name}.{EXTENSION}")),
        }
    }
}

struct SealedPack {
    ids: Vec<i32>,
    output: PathBuf,
    files: u64,
    bytes: u64,
    /// Links and special files in the folders, which were left out.
    skipped: Vec<PathBuf>,
}

struct Opening {
    id: i32,
    package: PathBuf,
    dest: PathBuf,
    unlock: Unlocker,
}

/// How a package will be opened. Keys are only read from the keychain on the
/// worker thread, since that can make the system ask for permission.
enum Unlocker {
    Password(SecretString),
    MyKeys(Secrets, Vec<String>),
}

impl Job {
    /// `keep_unmarked` is asked about files that couldn't be marked as
    /// downloaded: which package they're from, and which they are.
    fn run(
        self,
        progress: &mut dyn FnMut(u64, u64),
        keep_unmarked: &mut dyn FnMut(&Path, &[PathBuf]) -> bool,
    ) -> Outcome {
        match self {
            Job::Encrypt { packs, lock } => {
                let n = packs.len() as u64;
                let (mut done, mut failed) = (Vec::new(), Vec::new());
                for (k, pack) in packs.into_iter().enumerate() {
                    // each package is an equal share of the progress
                    let mut each = |d: u64, t: u64| {
                        let part = d.saturating_mul(1000).checked_div(t).unwrap_or(1000);
                        progress(k as u64 * 1000 + part, n * 1000);
                    };
                    let options = EncryptOptions::default();
                    match lyra::encrypt_paths_with(&pack.inputs, &pack.output, copy_lock(&lock), &options, &mut each) {
                        Ok(r) => {
                            done.push(SealedPack {
                                ids: pack.ids,
                                output: pack.output,
                                files: r.files,
                                bytes: r.bytes,
                                skipped: r.skipped,
                            })
                        }
                        Err(e) => failed.push((pack.output, e)),
                    }
                }
                Outcome::Sealed { done, failed }
            }
            Job::Decrypt { packages } => {
                let sizes: Vec<u64> =
                    packages.iter().map(|o| fs::metadata(&o.package).map(|m| m.len()).unwrap_or(0)).collect();
                let total: u64 = sizes.iter().sum();
                // the keychain is read once, for every package that needs it
                let mut my_keys: Option<Vec<lyra::SecretKey>> = None;
                let (mut done, mut failed) = (Vec::new(), Vec::new());
                let mut before = 0;
                // passwords first, so keys that can't be read don't hold them up
                let mut packages: Vec<(Opening, u64)> = packages.into_iter().zip(sizes).collect();
                packages.sort_by_key(|(o, _)| matches!(o.unlock, Unlocker::MyKeys(..)));
                for (o, size) in packages {
                    let unlock = match o.unlock {
                        Unlocker::Password(p) => Unlock::Password(p),
                        Unlocker::MyKeys(secrets, ids) => {
                            if my_keys.is_none() {
                                match secrets.get_all(&ids) {
                                    Ok(keys) => my_keys = Some(keys),
                                    Err(detail) if done.is_empty() && failed.is_empty() => {
                                        return Outcome::Problem(detail);
                                    }
                                    Err(detail) => {
                                        failed.push((o.package, LyraError::Io(std::io::Error::other(detail))));
                                        continue;
                                    }
                                }
                            }
                            Unlock::Keys(my_keys.clone().unwrap_or_default())
                        }
                    };
                    let mut each = |d: u64, _: u64| progress(before + d, total);
                    let mut keep = |files: &[PathBuf]| keep_unmarked(&o.package, files);
                    match lyra::decrypt_package_asking(&o.package, &o.dest, unlock, &mut each, &mut keep) {
                        Ok(r) => done.push((o.id, o.dest, r.files)),
                        Err(e) => failed.push((o.package, e)),
                    }
                    before += size;
                }
                Outcome::Opened { done, failed }
            }
        }
    }
}

fn copy_lock(lock: &Lock) -> Lock {
    match lock {
        Lock::Password(p) => Lock::Password(p.clone()),
        Lock::Keys(keys) => Lock::Keys(keys.clone()),
    }
}

// ---- names ----

/// `.lyra` files are decrypted; everything else is encrypted.
fn is_package(path: &Path, is_dir: bool) -> bool {
    !is_dir && path.extension().is_some_and(|x| x.eq_ignore_ascii_case(EXTENSION))
}

fn describe_counts(paths: &[PathBuf]) -> String {
    let dirs = paths.iter().filter(|p| p.is_dir()).count();
    match (paths.len() - dirs, dirs) {
        (f, 0) => trn!("{n} file", "{n} files", f),
        (0, d) => trn!("{n} folder", "{n} folders", d),
        (f, d) => trc!(
            "files and folders",
            "{0} and {1}",
            trn!("{n} file", "{n} files", f),
            trn!("{n} folder", "{n} folders", d)
        ),
    }
}

fn default_package_name(entries: &[&Entry]) -> String {
    let name = match entries {
        [one] if one.is_dir => file_name(&one.path),
        [one] => one.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        many => {
            let parent = parent_of(&many[0].path);
            let shared = many.iter().all(|e| parent_of(&e.path) == parent);
            parent.file_name().filter(|_| shared).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
        }
    };
    // a package's own name can't start with a dot, as in ".env"
    let name = name.trim_start_matches('.');
    if name.is_empty() { tr!("package") } else { name.to_string() }
}

/// A folder for a narrow column. A long path keeps its end, which is the part
/// that tells folders apart.
fn short_path(path: &Path) -> String {
    const LONGEST: usize = 24;
    let full = display_path(path);
    if full.chars().count() <= LONGEST {
        return full;
    }
    let parts: Vec<String> = path.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    let end = |n: usize| format!("…/{}", parts[parts.len().saturating_sub(n)..].join("/"));
    if end(2).chars().count() <= LONGEST { end(2) } else { end(1) }
}

/// Why a package name can't be used, if it can't.
fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err(tr!("Enter a package name."));
    }
    if name.contains(['/', '\\']) || name.starts_with('.') {
        return Err(tr!("Names cannot contain slashes or start with a period."));
    }
    Ok(())
}

/// A name for a new package in `dir`, without `.lyra`. A file or folder that's
/// only called `name` isn't in the way: usually it's what is being packed.
fn free_package_name(dir: &Path, name: &str, taken: &[String]) -> String {
    free_name(name, taken, |n| dir.join(format!("{n}.{EXTENSION}")).exists())
}

/// A name for a new folder in `dir` to extract into. The package itself, which
/// is usually beside it, isn't in the way.
fn free_folder_name(dir: &Path, name: &str, taken: &[String]) -> String {
    free_name(name, taken, |n| dir.join(n).exists())
}

/// `name`, or `name 2`, `name 3`... whichever doesn't exist yet and wasn't
/// already chosen in `taken`. Capitals don't tell names apart there: most
/// disks on macOS and Windows don't.
fn free_name(name: &str, taken: &[String], exists: impl Fn(&str) -> bool) -> String {
    let free = |n: &str| !taken.iter().any(|t| t.to_lowercase() == n.to_lowercase()) && !exists(n);
    if free(name) {
        return name.to_string();
    }
    (2..).map(|i| format!("{name} {i}")).find(|n| free(n)).expect("unbounded")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> Entry {
        Entry { id: 0, path: path.into(), is_dir: false, package: None, group: 0, selected: false, size: None }
    }

    /// Entries 0 to n - 1 in one group.
    fn staged(n: i32) -> Home {
        let mut home = Home::default();
        let group = home.new_group(0, "");
        home.entries = (0..n).map(|id| Entry { id, group, ..file(&format!("/x/trip/{id}.txt")) }).collect();
        home
    }

    #[test]
    fn a_typed_name_stays_with_the_first_group() {
        let mut home = staged(3);
        home.name_typed = true;
        let id = home.new_group(1, " Taxes.lyra ");
        home.entries[2].group = id;
        home.tidy_groups();
        home.name_groups();
        assert_eq!(home.members().0, [vec![0, 1], vec![2]]);
        let names: Vec<&str> = home.groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["Taxes", "2"]);
    }

    #[test]
    fn empty_groups_go_away() {
        let mut home = staged(2);
        let id = home.new_group(1, "");
        for e in &mut home.entries {
            e.group = id;
        }
        home.tidy_groups();
        assert_eq!(home.groups.len(), 1);
        assert_eq!(home.members().0, [vec![0, 1]]);
    }

    #[test]
    fn dragging_a_selected_file_takes_the_others_along() {
        let mut home = staged(4);
        home.entries[1].selected = true;
        home.entries[3].selected = true;
        assert_eq!(home.dragged(3), [1, 3]);
        assert_eq!(home.dragged(0), [0]);
        // a package is never moved into a group
        home.entries[1].package = Some(PackageStatus::Locked);
        assert_eq!(home.dragged(3), [3]);
        assert_eq!(home.group_of(&[0, 2, 3]), (Some(0), true));
    }

    #[test]
    fn packages_are_named_after_their_files() {
        let (a, b, c) = (file("/x/trip/a.txt"), file("/x/trip/b.txt"), file("/x/c.txt"));
        assert_eq!(default_package_name(&[&a]), "a");
        assert_eq!(default_package_name(&[&a, &b]), "trip");
        assert_eq!(default_package_name(&[&a, &c]), "package");
    }

    #[test]
    fn a_suggested_name_is_always_usable() {
        for path in ["/x/.env", "/x/...", "/x/.config.toml"] {
            assert_eq!(check_name(&default_package_name(&[&file(path)])), Ok(()), "{path}");
        }
    }

    #[test]
    fn separate_packages_never_share_a_name() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("notes.lyra"), b"").unwrap();
        let mut taken = Vec::new();
        // differing only in capitals, on disks that tell those apart too
        for name in ["notes", "report", "Report"] {
            taken.push(free_package_name(dir.path(), name, &taken));
        }
        assert_eq!(taken, ["notes 2", "report", "Report 2"]);
    }

    #[cfg(unix)]
    #[test]
    fn links_left_out_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("real.txt"), "text").unwrap();
        std::os::unix::fs::symlink("real.txt", folder.join("link.txt")).unwrap();
        let pack = Pack { ids: vec![1], inputs: vec![folder], output: dir.path().join("out.lyra") };
        let job = Job::Encrypt { packs: vec![pack], lock: Lock::Password("a long password".to_string().into()) };
        let Outcome::Sealed { done, failed } = job.run(&mut |_, _| {}, &mut |_, _| false) else { panic!() };
        assert!(failed.is_empty());
        assert_eq!(done[0].files, 1);
        assert_eq!(done[0].skipped.len(), 1);
        assert!(done[0].skipped[0].ends_with("folder/link.txt"));
    }

    #[test]
    fn unmarked_files_are_listed_safely() {
        let odd = PathBuf::from("a/good\u{202e}gpj\nb.app");
        assert_eq!(file_list(&[odd, "c".into()]), "a/goodgpjb.app\nc");
        let many = vec![PathBuf::from("x"); FILES_SHOWN + 3];
        assert_eq!(file_list(&many).lines().count(), FILES_SHOWN + 1);
    }

    /// Packing `photos/` beside itself, then opening `photos.lyra` elsewhere
    /// or after the folder is gone, gives `photos` both times.
    #[test]
    fn what_is_packed_or_opened_does_not_take_the_name() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, package) = (dir.path().join("photos"), dir.path().join("photos.lyra"));
        fs::create_dir(&folder).unwrap();
        assert_eq!(free_package_name(dir.path(), "photos", &[]), "photos");
        assert_eq!(free_folder_name(dir.path(), "photos", &[]), "photos 2");

        fs::remove_dir(&folder).unwrap();
        fs::write(&package, b"").unwrap();
        assert_eq!(free_folder_name(dir.path(), "photos", &[]), "photos");
        assert_eq!(free_package_name(dir.path(), "photos", &[]), "photos 2");
    }

    #[test]
    fn long_folders_keep_their_end() {
        assert_eq!(short_path(Path::new("/x/photos")), "/x/photos");
        assert_eq!(short_path(Path::new("/volumes/backup drive/work/2026/taxes")), "…/2026/taxes");
        assert_eq!(short_path(Path::new("/volumes/a rather long folder/another long one")), "…/another long one");
    }

    #[test]
    fn only_lyra_files_are_packages() {
        assert!(is_package(Path::new("/x/a.lyra"), false));
        assert!(is_package(Path::new("/x/a.LYRA"), false));
        assert!(!is_package(Path::new("/x/a.lyra"), true));
        assert!(!is_package(Path::new("/x/a.txt"), false));
    }
}
