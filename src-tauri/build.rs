// Every custom command is registered in the app manifest, which makes Tauri generate an
// `allow-<command>` permission for each. The capability file then grants them explicitly to the
// local main and companion windows only; nothing is reachable by default.
//
// Keep this list in sync with `collect_commands!` in src/lib.rs (a unit test enforces it).
const COMMANDS: &[&str] = &[
    "vector_upsert",
    "vector_search",
    "vector_delete",
    "vector_sync_status",
    "automation_state",
    "automation_windows",
    "automation_control",
    "automation_preview",
    "integration_state",
    "integration_action",
    "schedule_state",
    "schedule_action",
    "analysis_runtime_status",
    "install_analysis_runtime",
    "analysis_action",
    "artifact_page",
    "artifact_versions",
    "revise_artifact",
    "image_action",
    "image_gallery",
    "list_audio_devices",
    "list_voice_sessions",
    "start_voice",
    "voice_control",
    "get_context",
    "get_coding_workspace_state",
    "prepare_coding_workspace",
    "preview_coding_patch",
    "apply_coding_patch",
    "preview_memory_transfer",
    "edit_context",
    "create_temporary_chat",
    "close_temporary_chats",
    "open_external",
    "app_ready",
    "capture_screenshot",
    "research_action",
    "describe_attachment",
    "get_capability_profile",
    "test_capability_service",
    "save_capability_service",
    "remove_capability_key",
    "list_capability_jobs",
    "cancel_capability_job",
    "resolve_capability_save",
    "import_asset_bytes",
    "pick_asset",
    "read_asset",
    "read_asset_preview",
    "read_asset_context",
    "transcribe_attachment",
    "export_asset",
    "set_navigation_ready",
    "get_app_info",
    "get_settings",
    "get_sandbox_status",
    "update_settings",
    "set_shortcut",
    "set_presentation",
    "show_companion",
    "hide_companion",
    "show_main",
    "control_main",
    "set_overlay_open",
    "quit_app",
    "check_for_updates",
    "get_update_auth",
    "sign_in_for_updates",
    "sign_out_for_updates",
    "list_providers",
    "save_api_key",
    "remove_api_key",
    "test_provider",
    "list_models",
    "set_provider_endpoint",
    "list_conversations",
    "conversation_page",
    "archived_conversation_page",
    "set_conversation_archived",
    "set_conversation_pinned",
    "select_branch",
    "fork_conversation",
    "load_branch_page",
    "get_conversation",
    "export_conversation",
    "backup_data",
    "restore_data",
    "reset_data",
    "export_diagnostics",
    "create_conversation",
    "select_profile_conversation",
    "rename_conversation",
    "delete_conversation",
    "load_thread",
    "set_conversation_model",
    "pick_workspace",
    "clear_workspace",
    "list_tools",
    "start_run",
    "active_run_snapshot",
    "list_unsaved_runs",
    "retry_run_save",
    "discard_run_result",
    "cancel_run",
    "resolve_approval",
    "submit_frontend_tool_result",
    "start_harness_run",
    "harness_run_info",
    "harness_turn",
    "harness_tool",
    "harness_finish",
];

fn main() {
    // One manifest for the app and its test executables (see app.manifest). Tauri's own
    // manifest is disabled so the two cannot collide.
    #[cfg(windows)]
    {
        let manifest =
            std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo")).join("app.manifest");
        println!("cargo:rerun-if-changed=app.manifest");
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());
    }

    let windows = tauri_build::WindowsAttributes::new_without_app_manifest();
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .windows_attributes(windows)
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run the Tauri build script");
}
