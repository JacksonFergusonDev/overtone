# macOS menu bar

Overtone builds its Mac menu bar with `tauri::menu`. The hard part isn't the menu but its overlap with the page, which already has buttons, keys, and state for everything in it. These rules keep the two from disagreeing.

## One list of items

[`app/src-tauri/menu.json`](../../app/src-tauri/menu.json) lists every menu, title, and shortcut. Rust embeds it to build the menu ([`menu.rs`](../../app/src-tauri/src/menu.rs)), and the page imports it for its shortcuts on other platforms, the `?` overlay, and the sidebar's tooltips ([`spec.ts`](../../app/src/menu/spec.ts)). To add an item, add it there and give its id a command in [`commands.ts`](../../app/src/menu/commands.ts). Tests fail if an item has no command, a command has no item, two items share a shortcut, or the overlay or [the user docs](../../docs/desktop-app.md#keyboard-shortcuts) miss one.

The file sits in `app/src-tauri/` because the Git hooks run the Rust checks only for changes there.

## The page acts, the menu asks

Choosing an item emits its id to the page. The page checks again that the command is available, then calls the function that the button calls. Rust runs only the standard items and the links in **Help**, which also work when the page can't answer. When a component held an action's logic, it moved to a store, so there is never a second copy.

Items that would write to files or a DJ app's library end in the same preview or confirmation as in the window. DJ syncs have only **Preview** items: applying needs the preview on screen.

A preview takes time to load, and the selection can move on meanwhile. So a question about one track names the track and its file. [`confirm.test.tsx`](../../app/src/menu/confirm.test.tsx) runs every item with its previews loaded and fails if one writes unasked.

Commands on state that one view keeps to itself, such as the spectrogram's zoom, are offered by that view while it shows (`useViewCommands`).

## Who owns a key

- **The menu owns every shortcut in `menu.json` in the Mac app.** WKWebView shows a key to the page first and passes it to the menu only if the page leaves it alone. So the page doesn't listen for these there, and a key can't run twice. On Linux and in a browser the page registers them itself, from the same file.
- **No item has a shortcut without `⌘`.** The web view also offers unhandled plain keys to the menu, so an item with `Space` or a letter could take typing from a text field. The page keeps those keys, and the menu shows no shortcut for **Play**.
- **`⌘ Z` belongs to the text field, or else to Overtone.** In a text field the page ignores it and the standard **Undo** runs. Anywhere else the page takes it and undoes the last tag or review. The menu has that as an item of its own without a shortcut, because one **Undo** that changes meaning with the focus can't show whether it's available.
- **`⌘ A` works the same way:** the track table takes it while it has the focus.
- **`⌘ +` zooms the spectrogram, and the page takes `⌘ =`.** macOS matches a menu's `+` by character. That covers `⇧⌘ =`, the number pad, and layouts with a `+` key of its own, but not `⌘ =` without Shift, which is how most people press it. An item has one shortcut, so the page listens for that one.
- **Text you're typing survives a `⌘` shortcut.** These shortcuts work in text fields, and many change the view, which removes the inspector or an open set. Turning them off while you type would surprise a Mac user, so [`drafts.ts`](../../app/src/store/drafts.ts) keeps the unsaved text instead. A new field that a view can remove needs the same.
- **In a browser on a Mac, `⌘ L` and `⌘ O` stay the browser's.** The rest of the file's shortcuts work there.
- **`⌘ K` is always available.** With nothing selected it says to select a track, like `T`.
- **`⌘ ,` opens Settings.** `⌘ 4` still does, as a key of the page.

## State

The page computes the state of all items when a store changes, at most every 20 ms, and sends it only if it differs from the last report. A playing track's clock is ignored. Rust touches only the items that changed, and never rebuilds the menu. Reports are sent one at a time, so an older one can't win.

An item is off until the page reports it: at launch, while the library opens, and after a reload. While a dialog, a system file dialog, or the full-screen tree of **Import Collection** is open, the page reports everything off, like the window, which can't be clicked then either. That tree is the only `<dialog>` opened with `showModal()`. Hidden, it would block the rest of the page, so it closes when its view does. File dialogs must go through [`fileDialog.ts`](../../app/src/lib/fileDialog.ts) for that.

macOS flips a checkmark on click by itself. `menu.rs` puts it back, and the page's next report changes it if the command did.

**Enter Full Screen** and **Exit Full Screen** come from `menu.rs`, after a resize. AppKit renames that item by itself only in menus that check their items automatically, and Tauri's don't.

## Left out on purpose

Settings with a value to type or a list to choose from (audio output, lookup keys, sharing with a phone, the home server) stay in **Settings**, and **History**'s filters stay on its page. Keys that need a pointer position or a number, such as `1` to `9`, have no item.
