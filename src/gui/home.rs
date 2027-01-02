//! Home: the staged files and the form that says how to lock or open them.
//! Going ahead is in `submit`, the work itself in `jobs`.
//!
//! What's staged decides the form: packages are decrypted, everything else is
//! encrypted. With both staged, the user picks which to work on.

mod jobs;
mod names;
mod submit;

use std::collections::{HashMap, HashSet};

use super::*;
use jobs::Share;
use names::*;
use submit::Ended;
#[cfg(debug_assertions)] // for the debug tour
pub(super) use submit::ask_unmarked;

/// Which field of the form a problem belongs to; matches `Problem` in
/// `ui/form.slint`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Field {
    General = 0,
    Name = 1,
    Password = 2,
    Confirm = 3,
    Keys = 4,
    /// None: the keys can't be read, which a pop-up says.
    KeyStore = 5,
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
    /// A pop-up has said that it can't be opened.
    told: bool,
    /// Its place among those added or moved with it, which land on their
    /// strings one after another.
    turn: i32,
}

/// Something the form can't put right, said in a pop-up so it isn't missed.
pub(super) struct Popup {
    heading: String,
    message: String,
    /// The files it's about, one per line, when there are several.
    details: String,
    /// Another key would help: offers to open Keys.
    by_keys: bool,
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
    /// Nothing the form asks for opens it.
    fn blocked(&self) -> bool {
        matches!(self, Self::NoKey(_) | Self::Bad(_))
    }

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
    /// The entry last selected or let go of: where the arrow keys are.
    cursor: Option<i32>,
    /// What the last job made, for "Show in Finder".
    result: Option<PathBuf>,
    /// While a job runs, the part of it each entry is, by id.
    shares: HashMap<i32, Share>,
    /// The entries the last job failed with, until something is changed.
    at_fault: HashSet<i32>,
    /// How a job went that the strings are still bringing to an end, and what
    /// times that.
    ending: Option<Ended>,
    ending_timer: slint::Timer,
    /// Pop-ups still to be shown, one after another.
    popups: std::collections::VecDeque<Popup>,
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

/// Why the form can't go ahead, and the field to say it beside.
type Refusal = (Field, String);

pub(super) fn connect(ui: &AppWindow) {
    ui.on_browse(browse);
    ui.on_select(|i, toggle, extend| with_app(|app| app.select(i as usize, toggle, extend)));
    ui.on_select_step(|d, extend| with_app(|app| app.select_step(d, extend)));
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
    let dialog = rfd::FileDialog::new().set_title(tr!("Choose files"));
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
        if over {
            self.settle_now();
        }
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
        self.settle_now();
        if !self.accepting_files() {
            return;
        }
        let ui = self.ui();
        ui.set_tab(0);
        let mut folders = Vec::new();
        let mut added = 0;
        let first_new = self.state.borrow().home.next_id;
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
                    told: false,
                    turn: added,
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
            self.show_added(first_new);
            ui.invoke_pluck(0.5 + 0.05 * added.min(10) as f32);
            self.check_keys();
            ui.invoke_focus_form();
            self.tell_blocked();
        }
    }

    // ---- the list ----

    /// Scrolls to where the items with this id and later ones landed: down to
    /// the last of them, but not past the first.
    fn show_added(&self, first: i32) {
        let landed: Vec<f32> = self.list_rows.iter().filter(|r| r.kind == 0 && r.id >= first).map(|r| r.y).collect();
        if let [top, .., bottom] = landed.as_slice() {
            self.ui().invoke_scroll_to(*bottom);
            self.ui().invoke_scroll_to(*top);
        } else if let [only] = landed.as_slice() {
            self.ui().invoke_scroll_to(*only);
        }
    }

    fn select(&self, index: usize, toggle: bool, extend: bool) {
        let mut st = self.state.borrow_mut();
        let home = &mut st.home;
        let Some(id) = home.entries.get(index).map(|e| e.id) else { return };
        home.cursor = Some(id);
        if extend {
            // everything shown between the two, whatever groups it's in
            let order = home.shown_order();
            let at = |id: i32| order.iter().position(|&i| home.entries[i].id == id);
            let to = at(id).unwrap_or(0);
            let from = home.anchor.and_then(at).unwrap_or(to);
            home.anchor = Some(home.entries[order[from]].id);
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

    /// The arrow keys: from the item they're at to the next or previous one.
    /// With Shift (`extend`), that one is added to the selection.
    fn select_step(&self, step: i32, extend: bool) {
        let st = self.state.borrow();
        let home = &st.home;
        let order = home.shown_order();
        if order.is_empty() {
            return;
        }
        let last = order.len() as i32 - 1;
        let current = order.iter().position(|&i| Some(home.entries[i].id) == home.cursor);
        let at = match current {
            Some(k) => (k as i32 + step).clamp(0, last),
            None if step > 0 => 0,
            None => last,
        };
        let index = order[at as usize];
        let (groups, packages) = home.members();
        let layout = groups::list_layout(&groups, &packages);
        let row = layout.rows.iter().find(|r| r.kind == groups::RowKind::Item && r.item == index);
        let y = row.map(|r| r.y);
        drop(st);
        self.select(index, false, extend);
        if let Some(y) = y {
            self.ui().invoke_scroll_to(y);
        }
    }

    fn deselect(&self) {
        let mut st = self.state.borrow_mut();
        for e in &mut st.home.entries {
            e.selected = false;
        }
        st.home.cursor = None;
        drop(st);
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
        for (turn, &i) in items.iter().enumerate() {
            home.entries[i].group = id;
            home.entries[i].turn = turn as i32;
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
        // each entry's place in the list, counting only files
        let mut places = vec![-1; entries.len()];
        for (k, i) in st.home.shown_order().into_iter().enumerate() {
            places[i] = k as i32;
        }
        let cursor = entries.iter().position(|e| Some(e.id) == st.home.cursor);
        ui.set_list_cursor(cursor.map_or(-1, |i| places[i]));
        ui.set_list_cursor_item(cursor.map_or(-1, |i| i as i32));
        let rows = layout
            .rows
            .iter()
            .map(|r| {
                // a group's name stands for everything in the group
                let about: &[usize] = match r.kind {
                    groups::RowKind::Item => std::slice::from_ref(&r.item),
                    groups::RowKind::Name => &members[r.group],
                    _ => &[],
                };
                let shares = about.iter().filter_map(|&i| st.home.shares.get(&entries[i].id).cloned());
                let share = shares.reduce(|a, b| a.start.min(b.start)..a.end.max(b.end)).unwrap_or_default();
                let id = match r.kind {
                    groups::RowKind::Item => entries[r.item].id,
                    groups::RowKind::Name | groups::RowKind::Gap => st.home.groups[r.group].id as i32,
                    groups::RowKind::Caption => 0,
                };
                let (name, detail) = match r.kind {
                    groups::RowKind::Name => {
                        let sizes: Option<u64> = members[r.group].iter().map(|&i| entries[i].size).sum();
                        let size = sizes.map_or_else(|| tr!("measuring…"), human_bytes);
                        let detail = trn!("{n} item, {}", "{n} items, {}", members[r.group].len(), size);
                        (st.home.groups[r.group].name.clone(), detail)
                    }
                    _ => Default::default(),
                };
                ListRow {
                    id,
                    kind: r.kind as i32,
                    y: r.y,
                    item: r.item as i32,
                    group: r.group as i32,
                    place: if r.kind == groups::RowKind::Item { places[r.item] } else { -1 },
                    turn: about.first().map_or(0, |&i| entries[i].turn),
                    name: name.into(),
                    detail: detail.into(),
                    from: share.start,
                    to: share.end,
                    at_fault: about.iter().any(|&i| st.home.at_fault.contains(&entries[i].id)),
                }
            })
            .collect();
        sync_rows(&self.list_rows, rows, |r| (r.kind, r.id));
        ui.set_rows_height(layout.height());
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
        ui.set_blocked(SharedString::new());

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
        if statuses.iter().all(|s| s.blocked()) {
            let by_keys = statuses.iter().all(|s| matches!(s, PackageStatus::NoKey(_)));
            ui.set_blocked(if by_keys { tr!("No matching key") } else { tr!("Cannot be opened") }.into());
            ui.set_pkg_status(SharedString::new());
            ui.set_form_action(tr!("Decrypt").into());
            return;
        }
        let note = match statuses.as_slice() {
            [PackageStatus::Locked | PackageStatus::Unlocked(_)] => {
                tr!("The contents go into a new folder, so nothing is overwritten.")
            }
            [_] => tr!("This package is locked with a key, so no password is needed."),
            _ if locked > 0 => {
                tr!("The password is tried on every locked package. Each one gets its own folder.")
            }
            _ => tr!("The contents go into a new folder, so nothing is overwritten."),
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

    /// Shows a pop-up, once no other dialog is open: one never takes the
    /// place of another that's about to be clicked.
    fn pop_up(&self, popup: Popup) {
        self.state.borrow_mut().home.popups.push_back(popup);
        self.next_popup();
    }

    fn next_popup(&self) {
        let ui = self.ui();
        if self.state.borrow().home.popups.is_empty() {
            return;
        }
        if ui.get_dialog_open() {
            return slint::Timer::single_shot(Duration::from_millis(250), || with_app(|app| app.next_popup()));
        }
        let Some(popup) = self.state.borrow_mut().home.popups.pop_front() else { return };
        ui.set_notice_heading(popup.heading.into());
        ui.set_notice_message(popup.message.into());
        ui.set_notice_details(popup.details.into());
        ui.set_notice_by_keys(popup.by_keys);
        ui.set_confirm_kind(16);
        ui.set_confirm_open(true);
    }

    /// Says which packages can't be opened, each only once, when it's known
    /// for all of them.
    fn tell_blocked(&self) {
        let mut st = self.state.borrow_mut();
        let packages = st.home.entries.iter().filter(|e| e.package.is_some()).count();
        let checking = |e: &Entry| matches!(e.package, Some(PackageStatus::KeyUnchecked));
        if packages > 1 && st.home.entries.iter().any(checking) {
            return;
        }
        let mut found = Vec::new();
        for e in &mut st.home.entries {
            if let Some(status) = e.package.as_ref().filter(|s| s.blocked() && !e.told) {
                found.push((file_name(&e.path), status));
                e.told = true;
            }
        }
        if found.is_empty() {
            return;
        }
        let popup = blocked_popup(&found, packages == 1);
        drop(st);
        self.pop_up(popup);
    }

    fn refuse(&self, (field, message): Refusal) {
        let ui = self.ui();
        if field == Field::KeyStore {
            ui.invoke_refused();
            return self.pop_up(Popup {
                heading: tr!("Keys unavailable"),
                message,
                details: String::new(),
                by_keys: true,
            });
        }
        ui.set_error_field(field as i32);
        ui.set_form_error(message.into());
        ui.invoke_refused();
    }

    fn clear_error(&self) {
        let ui = self.ui();
        ui.set_form_error(SharedString::new());
        if ui.get_failed() {
            ui.set_failed(false);
            ui.set_result(SharedString::new());
        }
        let at_fault = std::mem::take(&mut self.state.borrow_mut().home.at_fault);
        if !at_fault.is_empty() {
            self.show_items();
        }
    }

    /// Forgets how the last job went, before anything new.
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
        let mut key_locked = false;
        for e in &mut self.state.borrow_mut().home.entries {
            if let Some(status @ (PackageStatus::NoKey(_) | PackageStatus::KeyUnchecked)) = &mut e.package {
                *status = PackageStatus::KeyUnchecked;
                e.told = false;
                key_locked = true;
            }
        }
        // what was wrong with the keys may not be any more
        let ui = self.ui();
        if ui.get_error_field() == Field::Keys as i32 || (ui.get_failed() && key_locked) {
            self.clear_error();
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
            (0, _) => tr!("You will not be able to open this package yourself."),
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
            Err(e) => asked.into_iter().map(|id| (id, PackageStatus::NoKey(e.clone()))).collect(),
        };
        self.set_statuses(statuses);
        self.show_items();
        self.show_form();
        self.tell_blocked();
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

    /// Stages a package from the history on its own, ready for its password.
    pub(super) fn history_decrypt(&self, id: u64) {
        let Some(package) = self.history_package(id) else { return };
        if !package.is_file() {
            return self.refresh_history();
        }
        self.settle_now();
        if self.accepting_files() {
            self.clear();
            self.stage(vec![package]);
        }
    }
}

/// Like `sync_model`, for rows that come and go, which `key` tells apart. The
/// ones that stay keep their elements, so only new ones make an entrance. When
/// some change places, as few as possible count as new.
fn sync_rows<T, K>(model: &VecModel<T>, rows: Vec<T>, key: impl Fn(&T) -> K)
where
    T: Clone + PartialEq + 'static,
    K: Eq + std::hash::Hash,
{
    let places: HashMap<K, usize> = rows.iter().enumerate().map(|(i, r)| (key(r), i)).collect();
    let now: Vec<Option<usize>> = model.iter().map(|r| places.get(&key(&r)).copied()).collect();
    // The longest run of rows that are still in order, by patience sorting:
    // `ends[n]` is the row that a run of n + 1 of them best ends with, and
    // `before` the one ahead of each in its run.
    let mut ends: Vec<usize> = Vec::new();
    let mut before = vec![None; now.len()];
    for (i, place) in now.iter().enumerate().filter(|(_, place)| place.is_some()) {
        let n = ends.partition_point(|&end| now[end] < *place);
        before[i] = n.checked_sub(1).map(|n| ends[n]);
        match ends.get_mut(n) {
            Some(end) => *end = i,
            None => ends.push(i),
        }
    }
    let mut stays = vec![false; now.len()];
    let mut last = ends.last().copied();
    while let Some(i) = last {
        stays[i] = true;
        last = before[i];
    }
    for i in (0..now.len()).rev().filter(|&i| !stays[i]) {
        model.remove(i);
    }
    for (i, row) in rows.into_iter().enumerate() {
        match model.row_data(i) {
            Some(now) if key(&now) == key(&row) => {
                if now != row {
                    model.set_row_data(i, row);
                }
            }
            _ => model.insert(i, row),
        }
    }
}

/// What to say about packages that can't be opened. `alone` when it's the only
/// package there is, which needn't be named.
fn blocked_popup(packages: &[(String, &PackageStatus)], alone: bool) -> Popup {
    let by_keys = packages.iter().all(|(_, s)| matches!(s, PackageStatus::NoKey(_)));
    // the same for all of them when the keys can't be read
    let unavailable = packages.iter().find_map(|(_, s)| match s {
        PackageStatus::NoKey(why) if by_keys && *why != no_key_text() => Some(why.clone()),
        _ => None,
    });
    if let Some(message) = unavailable {
        return Popup { heading: tr!("Keys unavailable"), message, details: String::new(), by_keys };
    }
    let heading = if by_keys { tr!("No matching key") } else { tr!("Cannot be opened") };
    if let ([(_, PackageStatus::NoKey(why) | PackageStatus::Bad(why))], true) = (packages, alone) {
        return Popup { heading, message: why.clone(), details: String::new(), by_keys };
    }
    let lines: Vec<String> = packages
        .iter()
        .map(|(name, s)| match s {
            PackageStatus::Bad(why) => format!("{name}: {why}"),
            _ => format!("{name}: {}", s.label(false).0),
        })
        .collect();
    let text =
        trn!("{n} could not be opened:\n{}", "{n} could not be opened:\n{}", packages.len(), lines.join("\n"));
    Popup::with_list(heading, &text, by_keys)
}

impl Popup {
    /// From a text whose first line introduces a list.
    fn with_list(heading: String, text: &str, by_keys: bool) -> Self {
        let (message, details) = text.split_once('\n').unwrap_or((text, ""));
        Self { heading, message: message.into(), details: details.into(), by_keys }
    }
}

fn no_key_text() -> String {
    tr!("None of your keys can open this package. If it was locked with a key from another computer, import that key under Keys › Transfer.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_why_packages_cannot_be_opened() {
        let text = |statuses: &[PackageStatus], alone| {
            let named: Vec<_> = statuses.iter().enumerate().map(|(i, s)| (format!("{i}.lyra"), s)).collect();
            let p = blocked_popup(&named, alone);
            (p.heading, p.message, p.details, p.by_keys)
        };
        let (no_key, bad) = (|| PackageStatus::NoKey(no_key_text()), || PackageStatus::Bad("damaged".into()));
        let unavailable = || PackageStatus::NoKey("denied".into());
        let expect = |a: &str, b: &str, c: &str, d| (a.to_string(), b.to_string(), c.to_string(), d);
        assert_eq!(text(&[bad()], true), expect("Cannot be opened", "damaged", "", false));
        assert_eq!(text(&[no_key()], true), expect("No matching key", &no_key_text(), "", true));
        assert_eq!(text(&[unavailable(), unavailable()], false), expect("Keys unavailable", "denied", "", true));
        // named when there are others
        assert_eq!(
            text(&[bad()], false),
            expect("Cannot be opened", "1 could not be opened:", "0.lyra: damaged", false)
        );
        // no key would open them all
        assert_eq!(
            text(&[bad(), no_key()], false),
            expect("Cannot be opened", "2 could not be opened:", "0.lyra: damaged\n1.lyra: No matching key", false)
        );
    }

    pub(super) fn file(path: &str) -> Entry {
        Entry { id: 0, path: path.into(), is_dir: false, package: None, group: 0, selected: false, size: None, told: false, turn: 0 }
    }

    /// Entries 0 to n - 1 in one group.
    fn staged(n: i32) -> Home {
        let mut home = Home::default();
        let group = home.new_group(0, "");
        home.entries = (0..n).map(|id| Entry { id, group, ..file(&format!("/x/trip/{id}.txt")) }).collect();
        home
    }

    /// What becomes of `before` when the list should be `after`. The rows that
    /// were left alone are in upper case.
    fn synced(before: &str, after: &str) -> String {
        #[derive(Clone)]
        struct Row(char, bool);
        impl PartialEq for Row {
            fn eq(&self, other: &Self) -> bool {
                self.0 == other.0
            }
        }
        let model = VecModel::from(before.chars().map(|c| Row(c, true)).collect::<Vec<_>>());
        sync_rows(&model, after.chars().map(|c| Row(c, false)).collect(), |r| r.0);
        model.iter().map(|Row(c, old)| if old { c.to_ascii_uppercase() } else { c }).collect()
    }

    #[test]
    fn rows_that_stay_are_left_alone() {
        assert_eq!(synced("", "ab"), "ab");
        assert_eq!(synced("abc", "abc"), "ABC");
        // added at the end, in front and in between
        assert_eq!(synced("abc", "xabycz"), "xAByCz");
        // removed
        assert_eq!(synced("abcd", "bd"), "BD");
        assert_eq!(synced("abc", ""), "");
        // moved to another place: only that one is new there
        assert_eq!(synced("abcd", "acbd"), "ACbD");
        assert_eq!(synced("abcd", "dabc"), "dABC");
        assert_eq!(synced("abcd", "bcda"), "BCDa");
        // everything at once
        assert_eq!(synced("abcde", "xebcy"), "xeBCy");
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
}
