//! Tauri desktop shell for Overtone.
//!
//! Keep library, audio analysis, tagging, and DJ sync logic in `crates/`;
//! this crate exposes thin Tauri commands and window management.

// Tauri passes command arguments such as `State` by value.
#![allow(clippy::needless_pass_by_value)]

mod commands;
mod error;
pub mod ipc;
#[cfg(target_os = "linux")]
mod linux_desktop;
mod media;
#[cfg(target_os = "macos")]
mod menu;
mod stage;
mod state;

use tauri::Manager;

#[cfg(desktop)]
use commands::history;
#[cfg(desktop)]
use commands::mirror;
use commands::{
    apple, backups, blocks, check, collection, companion, double, energy, files, identify, library,
    metadata, player, quality, set_plans, sets, stage as native, sync, tags, update, vibes,
};
pub use error::CommandError;
pub use state::AppState;

/// A builder with every command registered. Each command also needs an
/// entry in `build.rs` and a grant in `capabilities/default.json`.
fn builder<R: tauri::Runtime>() -> tauri::Builder<R> {
    let builder = tauri::Builder::<R>::new().manage(collection::CollectionSession::default());
    #[cfg(target_os = "macos")]
    let builder = builder.manage(menu::MenuState::default());
    builder.invoke_handler(tauri::generate_handler![
        library::app_status,
        #[cfg(target_os = "macos")]
        menu::menu_state,
        apple::apple_features,
        apple::track_music_map,
        apple::music_summaries,
        apple::map_music,
        library::list_tracks,
        library::get_track,
        library::library_health,
        backups::library_backup_status,
        backups::create_library_backup,
        backups::set_library_backup_policy,
        backups::verify_library_backup,
        backups::preview_library_recovery,
        backups::recover_library_organization,
        backups::library_organization_history,
        backups::export_library_archive,
        backups::import_library_archive,
        library::review_library_health,
        library::find_duplicates,
        library::list_roots,
        library::add_root,
        library::remove_root,
        library::scan_library,
        library::import_key_bpm,
        library::import_paths,
        collection::discover_collection,
        collection::preview_collection,
        collection::collection_stats,
        collection::import_collection,
        quality::audit_tracks,
        quality::cancel_audit,
        quality::set_review,
        quality::track_waveform,
        quality::render_spectrogram,
        quality::track_forensics,
        check::check_paths,
        check::cancel_check,
        check::clear_check,
        check::check_render_spectrogram,
        check::check_forensics,
        check::check_waveform,
        check::check_play,
        sets::set_catalog,
        sets::set_add_folder,
        sets::set_remove_folder,
        sets::set_play,
        sets::set_artwork,
        sets::set_analysis,
        sets::set_waveform_preview,
        sets::set_open_link,
        sets::open_credit,
        identify::identify_provider,
        identify::set_identify_provider,
        identify::identify_set_song,
        check::check_reveal_file,
        vibes::list_vibes,
        vibes::create_vibe,
        vibes::rename_vibe,
        vibes::move_vibe,
        vibes::delete_vibe,
        vibes::assign_vibe,
        vibes::unassign_vibe,
        blocks::list_blocks,
        blocks::create_block,
        blocks::rename_block,
        blocks::set_block_notes,
        blocks::set_block_tracks,
        blocks::delete_block,
        blocks::list_transitions,
        blocks::save_transition,
        blocks::annotate_transition,
        blocks::note_transition,
        blocks::delete_transition,
        set_plans::list_set_plans,
        set_plans::create_set_plan,
        set_plans::rename_set_plan,
        set_plans::update_set_plan_notes,
        set_plans::update_set_plan_blocks,
        set_plans::delete_set_plan,
        energy::list_track_energy,
        energy::set_track_energy,
        energy::track_sections,
        sync::dj_apps_running,
        sync::plan_serato_sync,
        sync::take_serato_order,
        sync::apply_serato_sync,
        sync::plan_rekordbox_export,
        sync::export_rekordbox_xml,
        sync::plan_rekordbox_tags,
        sync::apply_rekordbox_tags,
        sync::plan_traktor_sync,
        sync::apply_traktor_sync,
        sync::sync_history,
        sync::sync_backups,
        sync::recover_syncs,
        sync::keep_interrupted_sync,
        sync::plan_sync_restore,
        sync::apply_sync_restore,
        tags::plan_tag_mirror,
        tags::apply_tag_mirror,
        tags::restore_comments,
        metadata::track_details,
        metadata::set_track_field,
        metadata::reset_track_field,
        metadata::list_suggestions,
        metadata::accept_suggestion,
        metadata::reject_suggestion,
        metadata::lookup_settings,
        metadata::set_lookup_settings,
        metadata::lookup_tracks,
        files::check_integrity,
        files::export_tracks,
        files::plan_conversion,
        files::convert_tracks,
        files::discard_conversion,
        metadata::plan_tag_writes,
        metadata::write_tags,
        metadata::restore_original_tags,
        files::damaged_tracks,
        files::player_profiles,
        files::plan_player_export,
        files::export_for_players,
        files::usb_profiles,
        files::save_usb_profile,
        files::delete_usb_profile,
        files::preview_usb_export,
        files::run_usb_export,
        files::import_problem_tracks,
        files::sync_preflight,
        files::show_info_frame_caution,
        files::set_show_info_frame_caution,
        files::plan_repair,
        files::repair_tracks,
        player::player_load,
        player::player_play,
        player::player_pause,
        player::player_seek,
        player::player_set_volume,
        player::player_state,
        player::analyze_track_beats,
        player::media_subscribe,
        player::set_keep_display_awake,
        player::audio_output_devices,
        player::set_audio_output_device,
        double::double_prepare,
        double::double_set_controls,
        double::double_play,
        double::double_pause,
        double::double_seek,
        double::double_stop,
        double::double_state,
        native::native_visualizers,
        native::show_native_visualizer,
        native::prepare_native_visualizer,
        native::move_native_visualizer,
        native::hide_native_visualizer,
        native::next_native_look,
        native::set_native_beats,
        native::set_native_track,
        native::set_native_hdr,
        native::set_native_cover_tint,
        companion::companion_server_status,
        companion::companion_start_server,
        companion::companion_stop_server,
        companion::companion_create_pairing,
        companion::companion_dismiss_rejected_op,
        companion::companion_set_sheets,
        companion::companion_revoke_device,
        companion::companion_status,
        companion::companion_pair,
        companion::companion_unpair,
        companion::companion_set_address,
        companion::companion_prepare_track,
        companion::companion_sync,
        companion::companion_set_prefs,
        companion::companion_pin_vibe,
        companion::companion_download_pinned,
        companion::companion_changed_music_maps,
        #[cfg(desktop)]
        mirror::mirror_status,
        #[cfg(desktop)]
        mirror::mirror_pair,
        #[cfg(desktop)]
        mirror::mirror_set_scope,
        #[cfg(desktop)]
        mirror::mirror_preview,
        #[cfg(desktop)]
        mirror::mirror_run,
        #[cfg(desktop)]
        mirror::mirror_cancel,
        #[cfg(desktop)]
        mirror::mirror_unlink,
        #[cfg(desktop)]
        mirror::mirror_reconnect,
        #[cfg(desktop)]
        history::import_play_history,
        #[cfg(desktop)]
        history::play_history_report,
        #[cfg(desktop)]
        history::play_history_reconciliation,
        #[cfg(desktop)]
        history::decide_play_history_match,
        #[cfg(desktop)]
        history::play_history_track,
        #[cfg(desktop)]
        history::play_history_set,
        #[cfg(desktop)]
        history::play_history_log,
        #[cfg(desktop)]
        history::compare_play_history,
        #[cfg(desktop)]
        history::label_play_history_set,
        #[cfg(desktop)]
        history::export_play_history,
        #[cfg(desktop)]
        history::play_history_definitions,
        #[cfg(desktop)]
        history::play_history_covers,
        update::android_update_check,
        update::android_update_download,
    ])
}

/// The generated app context. Expanded once, because on macOS it embeds the
/// app's `Info.plist` as a symbol.
fn context<R: tauri::Runtime>() -> tauri::Context<R> {
    tauri::generate_context!()
}

/// Logs to `~/Library/Logs/com.jacksonferguson.overtone/Overtone.log`
/// (and stderr), which a bundled app otherwise has nowhere to write. Keeps
/// the current file and four older ones of up to 2 MB each.
fn logging() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    use tauri_plugin_log::{RotationStrategy, Target, TargetKind};
    tauri_plugin_log::Builder::new()
        .clear_targets()
        .target(Target::new(TargetKind::LogDir { file_name: None }))
        .target(Target::new(TargetKind::Stderr))
        .level(log::LevelFilter::Info)
        .max_file_size(2_000_000)
        .rotation_strategy(RotationStrategy::KeepSome(4))
        .build()
}

/// Logs what a bug report needs first: the app version and the machine.
/// Nothing that identifies the user (no host name or paths).
fn log_environment(version: &str) {
    use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};
    let os = System::long_os_version().unwrap_or_else(|_| "an unknown OS".into());
    let mut line = format!("Overtone {version} on {os}, {}", System::cpu_arch());
    let refresh = RefreshKind::nothing()
        .with_cpu(CpuRefreshKind::nothing())
        .with_memory(MemoryRefreshKind::nothing().with_ram());
    if let Ok(system) = System::new_with_specifics(refresh) {
        if let Some(cpu) = system.cpus().first() {
            line.push_str(&format!(", {}", cpu.brand()));
        }
        line.push_str(&format!(", {} GB memory", system.total_memory() >> 30));
    }
    log::info!("{line}");
}

/// Writes panics to the log as well as stderr, so a crash in a bundled app
/// leaves a trace.
fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("{info}");
        default(info);
    }));
}

/// Starts the Tauri application.
///
/// # Panics
///
/// Panics if Tauri fails to build or run the application.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Release builds ship their own ffmpeg (tauri.sidecars.conf.json and
    // tauri.linux-bundle.conf.json).
    #[cfg(all(any(target_os = "macos", target_os = "linux"), not(debug_assertions)))]
    overtone_core::ffmpeg::require_bundled();

    let app_builder = builder::<tauri::Wry>()
        // First, so everything after it is logged.
        .plugin(logging())
        .plugin(tauri_plugin_dialog::init());
    #[cfg(not(target_os = "linux"))]
    let app_builder = app_builder.plugin(tauri_plugin_opener::init());
    #[cfg(target_os = "android")]
    let app_builder = app_builder.plugin(media::android::plugin());
    #[cfg(desktop)]
    let app_builder = app_builder.plugin(tauri_plugin_updater::Builder::new().build());
    #[cfg(target_os = "macos")]
    let app_builder = app_builder
        .menu(menu::build)
        .on_menu_event(|app, event| menu::on_event(app, &event))
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Resized(_)) {
                menu::on_resize(window);
            }
        })
        .on_page_load(|webview, payload| {
            // A page that is loading can't answer yet.
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                menu::clear(webview.app_handle());
            }
        });
    app_builder
        .setup(|app| {
            log_environment(&app.package_info().version.to_string());
            log_panics();
            let cache = app
                .path()
                .app_cache_dir()
                .map_err(|err| err.to_string())?
                .join("spectrograms");
            #[cfg(target_os = "android")]
            let library_path = Some(
                app.path()
                    .app_data_dir()
                    .map_err(|err| err.to_string())?
                    .join("library.sqlite"),
            );
            #[cfg(not(target_os = "android"))]
            let library_path: Option<std::path::PathBuf> = None;
            let state = AppState::open(library_path.as_deref(), cache);
            library::allow_startup_directories(app.handle(), &state);
            player::restore_output_device(&state);
            check::clean_up_at_start(&state);
            #[cfg(target_os = "linux")]
            state.media().attach(media::background_dispatcher());
            #[cfg(target_os = "android")]
            state
                .media()
                .attach_android(app.state::<media::android::Platform>().inner().clone());
            #[cfg(not(any(target_os = "linux", target_os = "android")))]
            {
                let handle = app.handle().clone();
                state.media().attach(Box::new(move |f| {
                    // Fails only while the app is shutting down.
                    let _ = handle.run_on_main_thread(f);
                }));
            }
            #[cfg(desktop)]
            backups::start_periodic_backups(state.library_path().to_path_buf());
            app.manage(state);
            #[cfg(desktop)]
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    companion::resume_host(&handle.state::<AppState>()).await;
                });
            }
            Ok(())
        })
        .build(context())
        .expect("error while running Overtone")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit)
                && let Some(state) = app.try_state::<AppState>()
            {
                check::clean_up_at_exit(&state);
            }
        });
}

#[cfg(test)]
mod tests {
    use tauri::WebviewWindowBuilder;
    use tauri::test::{MockRuntime, get_ipc_response};
    use tauri::webview::InvokeRequest;

    use super::*;

    fn request(key: &str, cmd: &str, body: serde_json::Value) -> InvokeRequest {
        InvokeRequest {
            cmd: cmd.into(),
            callback: tauri::ipc::CallbackFn(0),
            error: tauri::ipc::CallbackFn(1),
            // The origin Tauri treats as local differs on Windows.
            url: if cfg!(windows) {
                "http://tauri.localhost"
            } else {
                "tauri://localhost"
            }
            .parse()
            .expect("url"),
            body: tauri::ipc::InvokeBody::Json(body),
            headers: tauri::http::HeaderMap::default(),
            invoke_key: key.to_string(),
        }
    }

    /// Commands go through Tauri's IPC and ACL as the webview calls them,
    /// so a command missing from `build.rs` or the capability is caught.
    #[test]
    fn commands_are_reachable_through_ipc_and_the_acl() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let state = AppState::open(
            Some(&dir.path().join("lib.sqlite")),
            dir.path().join("cache"),
        );
        // The real context, so the ACL comes from `capabilities/`.
        let context = context::<MockRuntime>();
        let app = builder::<MockRuntime>()
            // The menu needs the main thread, which a test doesn't have.
            .enable_macos_default_menu(false)
            .manage(state)
            .build(context)
            .expect("app");
        let key = app.invoke_key().to_string();
        let window = WebviewWindowBuilder::new(&app, "main", tauri::WebviewUrl::default())
            .build()
            .expect("window");

        for (cmd, body) in [
            ("app_status", serde_json::json!({})),
            ("list_tracks", serde_json::json!({})),
            ("library_health", serde_json::json!({ "refresh": false })),
            ("library_backup_status", serde_json::json!({})),
            ("create_library_backup", serde_json::json!({})),
            ("library_organization_history", serde_json::json!({})),
            (
                "review_library_health",
                serde_json::json!({ "ids": [], "dismissed": true }),
            ),
            (
                "find_duplicates",
                serde_json::json!({ "exactOnly": false, "onProgress": "__CHANNEL__:0" }),
            ),
            ("list_vibes", serde_json::json!({})),
            ("list_roots", serde_json::json!({})),
            ("set_catalog", serde_json::json!({})),
            ("identify_provider", serde_json::json!({})),
            (
                "set_identify_provider",
                serde_json::json!({ "provider": "shazam" }),
            ),
            ("create_vibe", serde_json::json!({ "path": "Dubs/Deep" })),
            ("sync_history", serde_json::json!({ "limit": 5 })),
            ("sync_backups", serde_json::json!({ "limit": 5 })),
            ("dj_apps_running", serde_json::json!({})),
            ("apple_features", serde_json::json!({})),
            ("lookup_settings", serde_json::json!({})),
            ("list_suggestions", serde_json::json!({})),
            ("plan_conversion", serde_json::json!({ "trackIds": [] })),
            ("plan_tag_writes", serde_json::json!({ "trackIds": [] })),
            ("damaged_tracks", serde_json::json!({})),
            ("import_problem_tracks", serde_json::json!({})),
            ("sync_preflight", serde_json::json!({})),
            ("show_info_frame_caution", serde_json::json!({})),
            (
                "set_show_info_frame_caution",
                serde_json::json!({ "show": true }),
            ),
            ("plan_repair", serde_json::json!({ "trackIds": [] })),
            ("player_profiles", serde_json::json!({})),
            ("usb_profiles", serde_json::json!({})),
            (
                "save_usb_profile",
                serde_json::json!({
                    "profile": {
                        "name": "Booth", "folder": "/tmp/overtone-usb", "players": ["cdj-3000"],
                        "layout": "flat", "recursive": false, "playlist": false
                    }
                }),
            ),
            ("delete_usb_profile", serde_json::json!({ "name": "Booth" })),
            ("audio_output_devices", serde_json::json!({})),
            ("double_state", serde_json::json!({})),
            ("list_blocks", serde_json::json!({})),
            ("list_transitions", serde_json::json!({})),
            ("list_set_plans", serde_json::json!({})),
            ("list_track_energy", serde_json::json!({})),
            ("track_sections", serde_json::json!({ "trackIds": [] })),
            ("double_stop", serde_json::json!({})),
            ("play_history_report", serde_json::json!({ "query": {} })),
            ("play_history_log", serde_json::json!({ "query": {} })),
            (
                "play_history_reconciliation",
                serde_json::json!({ "query": {} }),
            ),
            (
                "play_history_track",
                serde_json::json!({ "query": {}, "key": "track:1" }),
            ),
            (
                "play_history_set",
                serde_json::json!({ "query": {}, "id": 1 }),
            ),
            (
                "compare_play_history",
                serde_json::json!({ "a": {}, "b": { "sets": "gig" } }),
            ),
            ("play_history_definitions", serde_json::json!({})),
            ("native_visualizers", serde_json::json!({})),
            ("hide_native_visualizer", serde_json::json!({})),
            ("set_native_beats", serde_json::json!({ "beats": null })),
            ("set_native_hdr", serde_json::json!({ "enabled": false })),
            (
                "set_native_cover_tint",
                serde_json::json!({ "enabled": false }),
            ),
            (
                "set_native_track",
                serde_json::json!({ "trackId": null, "reload": false }),
            ),
            (
                "set_keep_display_awake",
                serde_json::json!({ "awake": false }),
            ),
            (
                "plan_player_export",
                serde_json::json!({ "trackIds": [], "folder": "/tmp/overtone-usb", "players": ["cdj-3000"] }),
            ),
        ] {
            let response = get_ipc_response(&window, request(&key, cmd, body));
            assert!(response.is_ok(), "{cmd} failed: {:?}", response.err());
        }
        let vibes = get_ipc_response(&window, request(&key, "list_vibes", serde_json::json!({})))
            .expect("vibes")
            .deserialize::<Vec<serde_json::Value>>()
            .expect("json");
        assert_eq!(vibes.len(), 2, "parent and child vibe");
        let moved = get_ipc_response(
            &window,
            request(
                &key,
                "move_vibe",
                serde_json::json!({ "vibeId": vibes[1]["id"], "parentId": null }),
            ),
        )
        .expect("move through IPC")
        .deserialize::<serde_json::Value>()
        .expect("json");
        assert_eq!(moved["id"], vibes[1]["id"]);
        assert_eq!(moved["path"], "Deep");

        let source = dir.path().join("collection");
        std::fs::create_dir(&source).expect("scratch collection");
        let review = get_ipc_response(
            &window,
            request(
                &key,
                "preview_collection",
                serde_json::json!({ "sources": [{ "kind": "folder", "path": source, "rules": null }], "combineFolders": [], "rescan": false }),
            ),
        )
        .expect("plan collection IPC")
        .deserialize::<serde_json::Value>()
        .expect("json");
        assert_eq!(review["preview"]["new_tracks"], 0);
        let result = get_ipc_response(
            &window,
            request(
                &key,
                "import_collection",
                serde_json::json!({ "revision": review["revision"] }),
            ),
        )
        .expect("apply collection IPC")
        .deserialize::<serde_json::Value>()
        .expect("json");
        assert_eq!(result["saved_rules"], true);

        // A chosen output device is remembered even while it isn't connected.
        let chosen = serde_json::json!({ "id": "coreaudio:gone", "name": "DJ controller" });
        let outputs = get_ipc_response(
            &window,
            request(
                &key,
                "set_audio_output_device",
                serde_json::json!({ "device": chosen }),
            ),
        )
        .expect("set output")
        .deserialize::<serde_json::Value>()
        .expect("json");
        assert_eq!(outputs["selected"], chosen);
        let outputs = get_ipc_response(
            &window,
            request(
                &key,
                "set_audio_output_device",
                serde_json::json!({ "device": null }),
            ),
        )
        .expect("reset output")
        .deserialize::<serde_json::Value>()
        .expect("json");
        assert_eq!(outputs["selected"], serde_json::Value::Null);

        let unknown = get_ipc_response(
            &window,
            request(&key, "not_a_command", serde_json::json!({})),
        );
        assert!(unknown.is_err());
    }

    /// Every command listed in `build.rs` is granted to the main window.
    #[test]
    fn every_command_is_granted_in_the_capability() {
        let build = include_str!("../build.rs");
        let list = build
            .split_once("COMMANDS: &[&str] = &[")
            .and_then(|(_, rest)| rest.split_once("];"))
            .expect("COMMANDS list")
            .0;
        let capability: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/default.json")).expect("json");
        let granted: Vec<&str> = capability["permissions"]
            .as_array()
            .expect("permissions")
            .iter()
            .map(|permission| {
                permission
                    .as_str()
                    .or_else(|| permission["identifier"].as_str())
                    .expect("permission name or scoped permission")
            })
            .collect();
        let commands: Vec<&str> = list
            .split(',')
            .map(|item| item.trim().trim_matches('"'))
            .filter(|item| !item.is_empty())
            .collect();
        assert!(commands.len() > 20, "parsed {commands:?}");
        for command in commands {
            let permission = format!("allow-{}", command.replace('_', "-"));
            assert!(
                granted.contains(&permission.as_str()),
                "{permission} is missing from capabilities/default.json"
            );
        }
    }
}
