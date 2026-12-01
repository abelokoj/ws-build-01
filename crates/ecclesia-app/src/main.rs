//! Ecclesia Editor desktop binary (`cargo run -p ecclesia-app`).

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
use nsh_platform_linux as platform;
#[cfg(target_os = "macos")]
use nsh_platform_macos as platform;
#[cfg(target_os = "windows")]
use nsh_platform_windows as platform;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn main() -> impl std::process::Termination {
    env_logger::Builder::from_default_env()
        .format_timestamp_millis()
        .init();

    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    if let Ok(cmd) = ecclesia_cli::parse_args(&raw_args) {
        match cmd {
            ecclesia_cli::CliCommand::Help | ecclesia_cli::CliCommand::Version => {}
            other => {
                ecclesia_app::set_launch_config(ecclesia_app::launch_config_from_cli(&other));
            }
        }
    }

    platform::run_app(
        platform::AppSource::Rust(ecclesia_app::root()),
        platform::AppOptions {
            title: "Ecclesia Editor".to_owned(),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            app_id: ecclesia_app::APP_ID.to_owned(),
            size: (1360, 860),
            cache: platform::CacheOptions::off(),
            ..Default::default()
        },
    )
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
compile_error!("Ecclesia Editor desktop binary supports Windows, macOS, and Linux.");
