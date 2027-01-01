//! The app's commands are listed here so Tauri enforces its ACL on them.
//! Each one also needs granting in `capabilities/`; a window with no grant
//! can't call it.

const COMMANDS: &[&str] = &[
    "app_status",
    "menu_state",
    "list_tracks",
    "get_track",
    "library_health",
    "library_backup_status",
    "create_library_backup",
    "set_library_backup_policy",
    "verify_library_backup",
    "preview_library_recovery",
    "recover_library_organization",
    "library_organization_history",
    "export_library_archive",
    "import_library_archive",
    "review_library_health",
    "find_duplicates",
    "list_vibes",
    "list_roots",
    "add_root",
    "remove_root",
    "scan_library",
    "import_key_bpm",
    "import_paths",
    "discover_collection",
    "preview_collection",
    "collection_stats",
    "import_collection",
    "audit_tracks",
    "cancel_audit",
    "set_review",
    "track_waveform",
    "render_spectrogram",
    "track_forensics",
    "check_paths",
    "cancel_check",
    "clear_check",
    "check_render_spectrogram",
    "check_forensics",
    "check_waveform",
    "check_play",
    "set_catalog",
    "set_add_folder",
    "set_remove_folder",
    "set_play",
    "set_artwork",
    "set_analysis",
    "set_waveform_preview",
    "set_open_link",
    "open_credit",
    "check_reveal_file",
    "create_vibe",
    "rename_vibe",
    "move_vibe",
    "delete_vibe",
    "assign_vibe",
    "unassign_vibe",
    "list_blocks",
    "create_block",
    "rename_block",
    "set_block_notes",
    "set_block_tracks",
    "delete_block",
    "list_transitions",
    "save_transition",
    "annotate_transition",
    "note_transition",
    "delete_transition",
    "list_set_plans",
    "create_set_plan",
    "rename_set_plan",
    "update_set_plan_notes",
    "update_set_plan_blocks",
    "delete_set_plan",
    "dj_apps_running",
    "plan_serato_sync",
    "apply_serato_sync",
    "plan_rekordbox_export",
    "export_rekordbox_xml",
    "plan_rekordbox_tags",
    "apply_rekordbox_tags",
    "plan_traktor_sync",
    "apply_traktor_sync",
    "plan_tag_mirror",
    "apply_tag_mirror",
    "restore_comments",
    "sync_history",
    "sync_backups",
    "recover_syncs",
    "keep_interrupted_sync",
    "plan_sync_restore",
    "apply_sync_restore",
    "track_details",
    "set_track_field",
    "reset_track_field",
    "list_suggestions",
    "accept_suggestion",
    "reject_suggestion",
    "lookup_settings",
    "set_lookup_settings",
    "lookup_tracks",
    "check_integrity",
    "export_tracks",
    "plan_conversion",
    "convert_tracks",
    "discard_conversion",
    "plan_tag_writes",
    "write_tags",
    "restore_original_tags",
    "damaged_tracks",
    "player_profiles",
    "plan_player_export",
    "export_for_players",
    "usb_profiles",
    "save_usb_profile",
    "delete_usb_profile",
    "preview_usb_export",
    "run_usb_export",
    "import_problem_tracks",
    "sync_preflight",
    "show_info_frame_caution",
    "set_show_info_frame_caution",
    "plan_repair",
    "repair_tracks",
    "player_load",
    "player_play",
    "player_pause",
    "player_seek",
    "player_set_volume",
    "player_state",
    "audio_output_devices",
    "set_audio_output_device",
    "double_prepare",
    "double_set_controls",
    "double_play",
    "double_pause",
    "double_seek",
    "double_stop",
    "double_state",
    "analyze_track_beats",
    "media_subscribe",
    "set_keep_display_awake",
    "native_visualizers",
    "show_native_visualizer",
    "prepare_native_visualizer",
    "move_native_visualizer",
    "hide_native_visualizer",
    "next_native_look",
    "set_native_beats",
    "set_native_track",
    "set_native_hdr",
    "set_native_cover_tint",
    "apple_features",
    "track_music_map",
    "music_summaries",
    "map_music",
    "companion_server_status",
    "companion_start_server",
    "companion_stop_server",
    "companion_create_pairing",
    "companion_dismiss_rejected_op",
    "mirror_status",
    "mirror_pair",
    "mirror_set_scope",
    "mirror_preview",
    "mirror_run",
    "mirror_cancel",
    "mirror_unlink",
    "mirror_reconnect",
    "import_play_history",
    "play_history_report",
    "play_history_reconciliation",
    "decide_play_history_match",
    "play_history_track",
    "play_history_set",
    "play_history_log",
    "compare_play_history",
    "label_play_history_set",
    "export_play_history",
    "play_history_definitions",
    "play_history_covers",
    "companion_revoke_device",
    "companion_status",
    "companion_pair",
    "companion_unpair",
    "companion_set_address",
    "companion_prepare_track",
    "companion_sync",
    "companion_set_prefs",
    "companion_pin_vibe",
    "companion_download_pinned",
    "companion_changed_music_maps",
    "android_update_check",
    "android_update_download",
];

/// Resolves the Android `versionCode` the same way `gen/android/app/build.gradle.kts`
/// does, so the in-app updater compares against the code the APK was really
/// built with: `ANDROID_VERSION_CODE`, then the `tauri.properties` the Tauri CLI
/// writes before Gradle runs, then 1.
fn android_version_code() -> u32 {
    for var in ["OVERTONE_ANDROID_VERSION_CODE", "ANDROID_VERSION_CODE"] {
        println!("cargo:rerun-if-env-changed={var}");
        if let Some(code) = std::env::var(var).ok().and_then(|v| v.trim().parse().ok()) {
            return code;
        }
    }
    let properties = std::path::Path::new("gen/android/app/tauri.properties");
    if properties.exists() {
        println!("cargo:rerun-if-changed={}", properties.display());
    }
    std::fs::read_to_string(properties)
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                line.trim()
                    .strip_prefix("tauri.android.versionCode=")
                    .and_then(|v| v.trim().parse().ok())
            })
        })
        .unwrap_or(1)
}

fn main() {
    println!("cargo:rerun-if-env-changed=OVERTONE_GIT_SHA");
    println!(
        "cargo:rustc-env=OVERTONE_RESOLVED_ANDROID_VERSION_CODE={}",
        android_version_code()
    );
    let attributes = tauri_build::Attributes::new()
        .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS));

    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "android") {
        // The static C++ library chosen in .cargo/config.toml leaves this out.
        println!("cargo:rustc-link-lib=static:-bundle=c++abi");
    }
    tauri_build::try_build(attributes).expect("failed to run the Tauri build script");
}
