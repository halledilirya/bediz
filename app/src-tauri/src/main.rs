//! Starts Bediz unless it already runs, and builds the Tauri app with its plugins and commands.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod events;
mod gif_window;
mod i18n;
mod log;
mod question;
mod quit;
mod settings;
mod settings_window;
mod setup;
mod startup;
mod tray;
mod update;
mod updater;

fn main() {
    let Some(_first) = bediz_platform::first_instance() else {
        return;
    };
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            commands::language,
            commands::settings,
            commands::set_settings,
            commands::take_section,
            commands::version,
            commands::updates_offered,
            commands::update_status,
            commands::check_for_updates,
            commands::install_update,
            commands::open_logs,
            commands::open_source,
            commands::start_with_windows_problem,
            commands::start_turned_off_by_user,
            commands::notifications_turned_off,
            commands::text_languages,
            commands::hotkey_state,
            commands::gif_hotkey_state,
            commands::record_hotkey,
            commands::take_print_screen,
            commands::retry_hotkey,
            commands::save_folder,
            commands::open_save_folder,
            commands::choose_save_folder,
            commands::gif,
            commands::gif_preview,
            commands::copy_gif,
            commands::show_gif,
            commands::open_gif,
            commands::delete_gif,
        ])
        .setup(setup::setup)
        .build(tauri::generate_context!());
    match app {
        Ok(app) => app.run(setup::on_run_event),
        Err(error) => eprintln!("Bediz could not start: {error}"),
    }
}
