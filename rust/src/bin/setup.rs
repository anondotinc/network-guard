//! Setup runs from the extracted release folder. All versions are local.
//! No administrative access, background service, account or network access.
use network_guard::build_info;
use std::process::ExitCode;

const USAGE: &str = "Usage: anon-network-guard-setup install | update | repair | check | uninstall | --version";

#[cfg(any(target_os = "linux", windows))]
fn run(command: &str) -> Result<String, String> {
    use network_guard::setup::{update_available, Action, Installer, Payload, State, BROWSERS, HELPER};
    let names = |ids: &[&str]| -> String {
        ids.iter().filter_map(|id| BROWSERS.iter().find(|b| b.id == *id)).map(|b| b.name).collect::<Vec<_>>().join(", ")
    };
    let installer = Installer::for_current_user().map_err(|e| e.message().to_string())?;
    match command {
        "install" | "repair" | "update" => {
            let (action, verb) = match command {
                "repair" => (Action::Repair, "Repaired"),
                "update" => (Action::Update, "Updated"),
                _ => (Action::Install, "Installed"),
            };
            let folder = std::env::current_exe()
                .and_then(|path| path.canonicalize())
                .ok()
                .and_then(|path| path.parent().map(|p| p.to_path_buf()))
                .ok_or("Setup could not find its own folder.")?;
            let payload = Payload::load(&folder).map_err(|e| e.message().to_string())?;
            let browsers = installer.apply(action, &payload, &folder.join(HELPER)).map_err(|e| e.message().to_string())?;
            Ok(format!(
                "{verb} Network Guard {} for {}.\nOpen Network Guard in Anon extension settings to allow local access and verify the connection.\nSetup leaves your VPN and browser permissions unchanged.",
                payload.version,
                names(&browsers)
            ))
        }
        "check" => Ok(match installer.check().map_err(|e| e.message().to_string())? {
            State::NotInstalled => "Network Guard is not installed for this user.".into(),
            State::NeedsRepair => "Network Guard needs repair. Run repair from the installed release or update from a newer one.".into(),
            State::Installed { version, browsers } => {
                let mut message = format!("Network Guard {version} is installed for {}.", names(&browsers));
                if update_available(&version) {
                    message.push_str(&format!("\nRun update to use version {} from this folder.", build_info::VERSION));
                }
                message
            }
        }),
        "uninstall" => {
            installer.uninstall().map_err(|e| e.message().to_string())?;
            Ok("Network Guard was removed for this user. VPN apps and settings are unchanged.".into())
        }
        _ => Err(USAGE.to_string()),
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn run(_: &str) -> Result<String, String> {
    Err("This setup program is for Linux and Windows. macOS uses Anon Network Guard Setup.app.".into())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    println!(
        "Anon Network Guard {} ({}) · {} channel · {}/{}",
        build_info::VERSION,
        build_info::build(),
        build_info::CHANNEL,
        build_info::PLATFORM,
        build_info::ARCH
    );
    #[cfg(windows)]
    if args.is_empty() {
        return menu();
    }
    match args.as_slice() {
        [cmd] if cmd == "--version" => ExitCode::SUCCESS,
        [cmd] if matches!(cmd.as_str(), "install" | "repair" | "update" | "check" | "uninstall") => run_command(cmd),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

// Double-clicking only opens the menu. A closed window or empty stdin can
// never approve a write. No input, commands or paths are passed to a shell.
#[cfg(windows)]
fn menu() -> ExitCode {
    println!();
    // The check is informational. Keep repair available when it fails.
    let _ = run_command("check");
    println!("\n1  Install or update\n2  Repair this version\n3  Uninstall\nEnter  Close");
    let read = || {
        let mut choice = String::new();
        std::io::stdin().read_line(&mut choice).ok()?;
        Some(choice.trim().to_owned())
    };
    let command = match read().as_deref() {
        Some("1") => "install",
        Some("2") => "repair",
        Some("3") => {
            println!("Remove this channel from your browsers? Type REMOVE to confirm.");
            if read().as_deref() != Some("REMOVE") {
                return ExitCode::SUCCESS;
            }
            "uninstall"
        }
        _ => return ExitCode::SUCCESS,
    };
    let code = run_command(command);
    println!("\nPress Enter to close.");
    let _ = read();
    code
}

fn run_command(command: &str) -> ExitCode {
    match run(command) {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(1)
        }
    }
}
