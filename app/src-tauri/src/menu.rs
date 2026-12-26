//! The macOS menu bar.
//!
//! `menu.json` lists every menu, item, and shortcut. The page reads the same
//! file, so its shortcuts and their help can't differ from the menu. Choosing
//! an item sends its id to the page, which runs what its own button runs; the
//! page also reports which items are available and checked. Nothing here acts
//! on the library.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::Deserialize;
use tauri::menu::{
    AboutMetadata, CheckMenuItem, HELP_SUBMENU_ID, IsMenuItem, Menu, MenuEvent, MenuItem,
    PredefinedMenuItem, Submenu, WINDOW_SUBMENU_ID,
};
use tauri::{AppHandle, Emitter, EventTarget, Manager, Runtime, State, Window};
use tauri_plugin_opener::OpenerExt;

const SPEC: &str = include_str!("../menu.json");
const MAIN: &str = "main";
/// The event the page gets with a chosen item's id. Also in
/// `app/src/menu/bridge.ts`.
const COMMAND: &str = "menu-command";

/// A menu, in the menu bar or inside another menu.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MenuSpec {
    title: String,
    /// Menus that macOS adds to: open windows, and the search field in Help.
    role: Option<Role>,
    items: Vec<Entry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Role {
    Window,
    Help,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Entry {
    // `Menu` and `Command` both have a title, so tell them apart by `items`.
    Menu(MenuSpec),
    Command(CommandSpec),
    System(SystemSpec),
    Separator {
        #[allow(dead_code)] // Only marks the entry.
        separator: bool,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct CommandSpec {
    id: String,
    title: String,
    key: Option<String>,
    /// Shows a checkmark while the page says it's on.
    #[serde(default)]
    check: bool,
    /// Runs without bringing a minimized window back, like the media keys.
    #[serde(default)]
    background: bool,
    /// Opens this page in the browser instead of asking the window.
    url: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SystemSpec {
    system: System,
}

/// Items macOS provides, with its own names, shortcuts, and behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum System {
    About,
    Services,
    Hide,
    HideOthers,
    ShowAll,
    Quit,
    CloseWindow,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Fullscreen,
    Minimize,
    Zoom,
    BringAllToFront,
}

/// The menus of `menu.json`.
///
/// # Panics
///
/// Panics when the file is wrong, which the tests rule out.
fn spec() -> Vec<MenuSpec> {
    serde_json::from_str(SPEC).expect("menu.json describes the menu bar")
}

/// What the page says about an item. Items it doesn't mention are off.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct ItemState {
    enabled: bool,
    #[serde(default)]
    checked: bool,
    /// Replaces the title in `menu.json`, as Pause does Play.
    title: Option<String>,
}

/// A command's item in the menu bar.
trait Item: Send {
    fn set_enabled(&self, enabled: bool);
    fn set_checked(&self, checked: bool);
    fn set_title(&self, title: &str);
}

impl<R: Runtime> Item for MenuItem<R> {
    fn set_enabled(&self, enabled: bool) {
        let _ = MenuItem::set_enabled(self, enabled);
    }
    fn set_checked(&self, _checked: bool) {}
    fn set_title(&self, title: &str) {
        let _ = self.set_text(title);
    }
}

impl<R: Runtime> Item for CheckMenuItem<R> {
    fn set_enabled(&self, enabled: bool) {
        let _ = CheckMenuItem::set_enabled(self, enabled);
    }
    fn set_checked(&self, checked: bool) {
        let _ = CheckMenuItem::set_checked(self, checked);
    }
    fn set_title(&self, title: &str) {
        let _ = self.set_text(title);
    }
}

impl<R: Runtime> Item for PredefinedMenuItem<R> {
    // macOS decides both for its own items.
    fn set_enabled(&self, _enabled: bool) {}
    fn set_checked(&self, _checked: bool) {}
    fn set_title(&self, title: &str) {
        let _ = self.set_text(title);
    }
}

struct Shown {
    command: CommandSpec,
    item: Box<dyn Item>,
    state: ItemState,
}

impl Shown {
    fn show(&mut self, state: ItemState) {
        if self.state.enabled != state.enabled {
            self.item.set_enabled(state.enabled);
        }
        if self.state.checked != state.checked {
            self.item.set_checked(state.checked);
        }
        if self.state.title != state.title {
            let title = state.title.as_ref().unwrap_or(&self.command.title);
            self.item.set_title(title);
        }
        self.state = state;
    }
}

/// The items that go to the page, and what it last said about them.
#[derive(Default)]
pub struct MenuState {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    items: HashMap<String, Shown>,
    /// Kept when the page reports before the menu is built.
    reported: HashMap<String, ItemState>,
    fullscreen: Option<Box<dyn Item>>,
    is_fullscreen: bool,
}

/// The title macOS gives the full screen item in other apps. It would change
/// it by itself, but not in Tauri's menus, which check their items themselves.
fn fullscreen_title(is_fullscreen: bool) -> &'static str {
    if is_fullscreen {
        "Exit Full Screen"
    } else {
        "Enter Full Screen"
    }
}

/// What choosing an item does.
#[derive(Debug, PartialEq, Eq)]
enum Action {
    Open(String),
    /// Asks the page, bringing its window forward first unless `background`.
    Run {
        background: bool,
    },
}

impl MenuState {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Inner {
    fn build(&mut self, items: Vec<(CommandSpec, Box<dyn Item>)>) {
        self.items = items
            .into_iter()
            .map(|(command, item)| {
                let state = ItemState::default();
                let id = command.id.clone();
                (
                    id,
                    Shown {
                        command,
                        item,
                        state,
                    },
                )
            })
            .collect();
        self.refresh();
    }

    fn report(&mut self, reported: HashMap<String, ItemState>) {
        self.reported = reported;
        self.refresh();
    }

    /// Updates the items whose state changed.
    fn refresh(&mut self) {
        for (id, shown) in &mut self.items {
            if shown.command.url.is_none() {
                shown.show(self.reported.get(id).cloned().unwrap_or_default());
            }
        }
    }

    fn show_fullscreen(&mut self, is_fullscreen: bool) {
        if self.is_fullscreen == is_fullscreen {
            return;
        }
        self.is_fullscreen = is_fullscreen;
        if let Some(item) = &self.fullscreen {
            item.set_title(fullscreen_title(is_fullscreen));
        }
    }

    /// What to do about a chosen item, if it's one of ours.
    fn choose(&self, id: &str) -> Option<Action> {
        let shown = self.items.get(id)?;
        if let Some(url) = &shown.command.url {
            return Some(Action::Open(url.clone()));
        }
        // macOS has already flipped the checkmark. Only the page knows whether
        // it should change, and it reports that if so.
        shown.item.set_checked(shown.state.checked);
        Some(Action::Run {
            background: shown.command.background,
        })
    }
}

/// The page's report of which items it can run now, and their checkmarks.
#[tauri::command]
pub fn menu_state(state: State<MenuState>, items: HashMap<String, ItemState>) {
    state.lock().report(items);
}

/// Turns the page's items off, because the page is gone or loading again.
pub fn clear<R: Runtime>(app: &AppHandle<R>) {
    app.state::<MenuState>().lock().report(HashMap::new());
}

/// Names the full screen item after the window. Entering and leaving full
/// screen both end in a resize.
pub fn on_resize<R: Runtime>(window: &Window<R>) {
    if window.label() == MAIN
        && let Ok(is_fullscreen) = window.is_fullscreen()
    {
        window
            .state::<MenuState>()
            .lock()
            .show_fullscreen(is_fullscreen);
    }
}

pub fn on_event<R: Runtime>(app: &AppHandle<R>, event: &MenuEvent) {
    let id = event.id().as_ref();
    let action = app.state::<MenuState>().lock().choose(id);
    match action {
        Some(Action::Open(url)) => {
            if let Err(error) = app.opener().open_url(url, None::<&str>) {
                log::warn!("couldn't open {id}: {error}");
            }
        }
        Some(Action::Run { background }) => {
            if !background && let Some(window) = app.get_webview_window(MAIN) {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
            let _ = app.emit_to(EventTarget::webview_window(MAIN), COMMAND, id);
        }
        None => {}
    }
}

/// Builds the menu bar. Its items stay off until the page reports.
pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let menu = Menu::new(app)?;
    let mut commands = Vec::new();
    for spec in spec() {
        menu.append(&submenu(app, &spec, &mut commands)?)?;
    }
    app.state::<MenuState>().lock().build(commands);
    Ok(menu)
}

type Commands = Vec<(CommandSpec, Box<dyn Item>)>;

/// A shortcut of `menu.json` as Tauri reads it. The number pad's key stands for
/// every key that types a +: macOS goes by the character, and Tauri has no
/// other name for it.
fn accelerator(key: &str) -> String {
    key.replace("Plus", "NumpadAdd")
}

fn submenu<R: Runtime>(
    app: &AppHandle<R>,
    spec: &MenuSpec,
    commands: &mut Commands,
) -> tauri::Result<Submenu<R>> {
    // Tauri gives the menus with these ids to macOS as Window and Help.
    let menu = match spec.role {
        Some(Role::Window) => Submenu::with_id(app, WINDOW_SUBMENU_ID, &spec.title, true)?,
        Some(Role::Help) => Submenu::with_id(app, HELP_SUBMENU_ID, &spec.title, true)?,
        None => Submenu::new(app, &spec.title, true)?,
    };
    for entry in &spec.items {
        let item: Box<dyn IsMenuItem<R>> = match entry {
            Entry::Menu(spec) => Box::new(submenu(app, spec, commands)?),
            Entry::Command(command) => {
                let key = command.key.as_deref().map(accelerator);
                let enabled = command.url.is_some();
                if command.check {
                    let item = CheckMenuItem::with_id(
                        app,
                        &command.id,
                        &command.title,
                        enabled,
                        false,
                        key,
                    )?;
                    commands.push((command.clone(), Box::new(item.clone())));
                    Box::new(item)
                } else {
                    let item = MenuItem::with_id(app, &command.id, &command.title, enabled, key)?;
                    commands.push((command.clone(), Box::new(item.clone())));
                    Box::new(item)
                }
            }
            Entry::System(spec) => {
                let item = system(app, spec.system)?;
                if spec.system == System::Fullscreen {
                    app.state::<MenuState>().lock().fullscreen = Some(Box::new(item.clone()));
                }
                Box::new(item)
            }
            Entry::Separator { .. } => Box::new(PredefinedMenuItem::separator(app)?),
        };
        menu.append(item.as_ref())?;
    }
    Ok(menu)
}

fn system<R: Runtime>(app: &AppHandle<R>, item: System) -> tauri::Result<PredefinedMenuItem<R>> {
    match item {
        System::About => {
            let package = app.package_info();
            let about = AboutMetadata {
                name: Some(package.name.clone()),
                version: Some(package.version.to_string()),
                copyright: app.config().bundle.copyright.clone(),
                ..Default::default()
            };
            PredefinedMenuItem::about(app, None, Some(about))
        }
        System::Services => PredefinedMenuItem::services(app, None),
        System::Hide => PredefinedMenuItem::hide(app, None),
        System::HideOthers => PredefinedMenuItem::hide_others(app, None),
        System::ShowAll => PredefinedMenuItem::show_all(app, None),
        System::Quit => PredefinedMenuItem::quit(app, None),
        System::CloseWindow => PredefinedMenuItem::close_window(app, Some("Close Window")),
        System::Undo => PredefinedMenuItem::undo(app, None),
        System::Redo => PredefinedMenuItem::redo(app, None),
        System::Cut => PredefinedMenuItem::cut(app, None),
        System::Copy => PredefinedMenuItem::copy(app, None),
        System::Paste => PredefinedMenuItem::paste(app, None),
        System::SelectAll => PredefinedMenuItem::select_all(app, None),
        System::Fullscreen => PredefinedMenuItem::fullscreen(app, Some(fullscreen_title(false))),
        System::Minimize => PredefinedMenuItem::minimize(app, None),
        System::Zoom => PredefinedMenuItem::maximize(app, None),
        System::BringAllToFront => PredefinedMenuItem::bring_all_to_front(app, None),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::System::*;
    use super::*;

    fn walk<'a>(entries: &'a [Entry], found: &mut Vec<&'a Entry>) {
        for entry in entries {
            found.push(entry);
            if let Entry::Menu(menu) = entry {
                walk(&menu.items, found);
            }
        }
    }

    fn commands(menus: &[MenuSpec]) -> Vec<&CommandSpec> {
        let mut entries = Vec::new();
        for menu in menus {
            walk(&menu.items, &mut entries);
        }
        entries
            .into_iter()
            .filter_map(|entry| match entry {
                Entry::Command(command) => Some(command),
                _ => None,
            })
            .collect()
    }

    fn systems(menus: &[MenuSpec], title: &str) -> Vec<System> {
        let menu = menus.iter().find(|m| m.title == title).expect(title);
        menu.items
            .iter()
            .filter_map(|entry| match entry {
                Entry::System(spec) => Some(spec.system),
                _ => None,
            })
            .collect()
    }

    /// Text editing, closing, and quitting come from these: without them the
    /// shortcuts stop working in the whole app.
    #[test]
    fn the_menu_bar_has_every_standard_item() {
        let menus = spec();
        let titles: Vec<_> = menus.iter().map(|m| m.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Overtone", "File", "Edit", "View", "Track", "Vibe", "Playback", "Library",
                "Window", "Help"
            ]
        );
        assert_eq!(
            systems(&menus, "Overtone"),
            [About, Services, Hide, HideOthers, ShowAll, Quit]
        );
        assert_eq!(systems(&menus, "File"), [CloseWindow]);
        assert_eq!(
            systems(&menus, "Edit"),
            [Undo, Redo, Cut, Copy, Paste, SelectAll]
        );
        assert_eq!(systems(&menus, "View"), [Fullscreen]);
        assert_eq!(systems(&menus, "Window"), [Minimize, Zoom, BringAllToFront]);
        let role = |title| menus.iter().find(|m| m.title == title).and_then(|m| m.role);
        assert_eq!(role("Window"), Some(Role::Window));
        assert_eq!(role("Help"), Some(Role::Help));
    }

    /// Tauri drops a shortcut it can't parse without an error, so allow only
    /// the forms known to work. A bare letter would also take typing away
    /// from text fields.
    #[test]
    fn shortcuts_are_unique_and_use_command() {
        let menus = spec();
        let mut ids = Vec::new();
        let mut keys = Vec::new();
        for command in commands(&menus) {
            ids.push(command.id.as_str());
            let Some(key) = command.key.as_deref() else {
                continue;
            };
            let last = key.strip_prefix("Cmd+").expect(key);
            let last = last.strip_prefix("Shift+").unwrap_or(last);
            assert!(
                last == "Plus"
                    || last.len() == 1
                        && last.chars().all(|c| {
                            c.is_ascii_uppercase() || c.is_ascii_digit() || ",-".contains(c)
                        }),
                "{key} isn't a form Tauri is known to accept"
            );
            assert!(
                ![
                    "Cmd+Q",
                    "Cmd+W",
                    "Cmd+H",
                    "Cmd+M",
                    "Cmd+Z",
                    "Cmd+Shift+Z",
                    "Cmd+X",
                    "Cmd+C",
                    "Cmd+V",
                    "Cmd+A"
                ]
                .contains(&key),
                "{key} belongs to a standard item"
            );
            keys.push(key);
        }
        for list in [&mut ids, &mut keys] {
            let count = list.len();
            list.sort_unstable();
            list.dedup();
            assert_eq!(list.len(), count, "used twice in {list:?}");
        }
    }

    #[test]
    fn the_plus_key_gets_the_name_tauri_knows() {
        assert_eq!(accelerator("Cmd+Plus"), "Cmd+NumpadAdd");
        assert_eq!(accelerator("Cmd+Shift+K"), "Cmd+Shift+K");
    }

    #[test]
    fn the_full_screen_item_follows_the_window() {
        let fake = Fake::default();
        let mut inner = Inner {
            fullscreen: Some(Box::new(fake.clone())),
            ..Inner::default()
        };
        // Dragging the window's edge resizes it many times.
        inner.show_fullscreen(false);
        assert!(fake.take().is_empty());
        inner.show_fullscreen(true);
        inner.show_fullscreen(true);
        assert_eq!(fake.take(), ["title Exit Full Screen"]);
        inner.show_fullscreen(false);
        assert_eq!(fake.take(), ["title Enter Full Screen"]);
    }

    /// What an item was told, in order.
    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<Vec<String>>>);

    impl Fake {
        fn take(&self) -> Vec<String> {
            std::mem::take(&mut self.0.lock().expect("lock"))
        }
        fn say(&self, what: String) {
            self.0.lock().expect("lock").push(what);
        }
    }

    impl Item for Fake {
        fn set_enabled(&self, enabled: bool) {
            self.say(format!("enabled {enabled}"));
        }
        fn set_checked(&self, checked: bool) {
            self.say(format!("checked {checked}"));
        }
        fn set_title(&self, title: &str) {
            self.say(format!("title {title}"));
        }
    }

    fn reported(items: &[(&str, bool, bool, Option<&str>)]) -> HashMap<String, ItemState> {
        items
            .iter()
            .map(|&(id, enabled, checked, title)| {
                (
                    id.to_owned(),
                    ItemState {
                        enabled,
                        checked,
                        title: title.map(str::to_owned),
                    },
                )
            })
            .collect()
    }

    fn built(id: &str) -> (Inner, Fake) {
        let menus = spec();
        let command = commands(&menus)
            .into_iter()
            .find(|c| c.id == id)
            .expect(id)
            .clone();
        let fake = Fake::default();
        let mut inner = Inner::default();
        inner.build(vec![(command, Box::new(fake.clone()))]);
        (inner, fake)
    }

    #[test]
    fn items_change_only_when_their_state_does() {
        let (mut inner, fake) = built("playback.toggle");
        assert!(fake.take().is_empty(), "it starts off");
        inner.report(reported(&[("playback.toggle", true, false, None)]));
        assert_eq!(fake.take(), ["enabled true"]);
        inner.report(reported(&[("playback.toggle", true, false, None)]));
        assert!(fake.take().is_empty());
        inner.report(reported(&[("playback.toggle", true, false, Some("Pause"))]));
        assert_eq!(fake.take(), ["title Pause"]);
        inner.report(HashMap::new());
        assert_eq!(fake.take(), ["enabled false", "title Play"]);
    }

    #[test]
    fn a_report_before_the_menu_is_built_is_kept() {
        let menus = spec();
        let command = commands(&menus)[0].clone();
        let fake = Fake::default();
        let mut inner = Inner::default();
        inner.report(reported(&[(command.id.as_str(), true, false, None)]));
        inner.build(vec![(command, Box::new(fake.clone()))]);
        assert_eq!(fake.take(), ["enabled true"]);
    }

    #[test]
    fn choosing_an_item_puts_its_checkmark_back() {
        let (mut inner, fake) = built("view.library");
        inner.report(reported(&[("view.library", true, true, None)]));
        fake.take();
        assert_eq!(
            inner.choose("view.library"),
            Some(Action::Run { background: false })
        );
        assert_eq!(fake.take(), ["checked true"]);
        assert_eq!(inner.choose("not.ours"), None);
    }

    #[test]
    fn links_open_without_the_page() {
        let (mut inner, fake) = built("help.guide");
        inner.report(HashMap::new());
        assert!(fake.take().is_empty(), "it stays available");
        assert!(matches!(
            inner.choose("help.guide"),
            Some(Action::Open(url)) if url.starts_with("https://github.com/")
        ));
    }
}
