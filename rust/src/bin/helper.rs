//! The native-messaging host Chrome launches. No daemon, no network, no
//! telemetry: it answers at most 128 frames on stdin and exits.
use network_guard::{build_info, frames, manifest, origin, wire};
use std::io::Write;
use std::process::ExitCode;

fn respond(payload: &[u8]) -> Vec<u8> {
    #[cfg(target_os = "linux")]
    use network_guard::platform::linux::{adapters::Live, lock};
    #[cfg(target_os = "macos")]
    use network_guard::platform::macos::{adapters::Live, lock};
    #[cfg(windows)]
    use network_guard::platform::windows::{adapters::Live, lock};
    use network_guard::router::Router;
    // Reject ambiguous requests before the router can select an operation.
    if !wire::has_unique_keys(payload) {
        let invalid = wire::failure(1, None, network_guard::error::HelperError::InvalidRequest);
        return serde_json::to_vec(&invalid).expect("invalid request envelope encodes");
    }
    let live = Live::new();
    Router { adapters: &live, legacy_control: &live, control_enabled: build_info::SUPPORTS_CONNECTION_CONTROL, lock: lock::connection }
        .respond(payload)
}

fn fail(message: &str, code: u8) -> ExitCode {
    let _ = std::io::stderr().write_all(message.as_bytes());
    ExitCode::from(code)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args == ["--print-host-manifest"] {
        let path = std::env::current_exe().and_then(|path| path.canonicalize());
        // canonicalize() on Windows returns a verbatim `\\?\C:\…` path; manifests use `C:\…`.
        let text = |path: std::path::PathBuf| path.to_str().map(|text| text.strip_prefix(r"\\?\").unwrap_or(text).to_string());
        return match path.ok().and_then(text).and_then(|path| manifest::host(&path).ok()) {
            Some(value) => {
                println!("{}", serde_json::to_string_pretty(&value).unwrap());
                ExitCode::SUCCESS
            }
            None => fail("Cannot prepare host manifest.\n", 64),
        };
    }
    if args == ["--inspect"] {
        // Read-only local check: one v1 status request through the real adapters.
        let request = br#"{"v":1,"id":"00000000-0000-4000-8000-000000000000","method":"status"}"#;
        let response = respond(request);
        println!("{}", String::from_utf8_lossy(&response));
        let ok = serde_json::from_slice::<serde_json::Value>(&response).is_ok_and(|value| value["ok"] == true);
        return if ok { ExitCode::SUCCESS } else { ExitCode::from(1) };
    }
    if args == ["--version"] {
        println!("{} ({}) {} {}/{}", build_info::VERSION, build_info::build(), build_info::CHANNEL, build_info::PLATFORM, build_info::ARCH);
        return ExitCode::SUCCESS;
    }
    if !origin::caller_origin(&args).is_some_and(|caller| origin::accepts(caller, &[build_info::EXTENSION_ID])) {
        return fail("Native caller is not enrolled. Read-only local check: --inspect\n", 64);
    }
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    for _ in 0..128 {
        let frame = match frames::read(&mut input) {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            // No raw frame or error contents on stderr or stdout.
            Err(_) => return fail("Native protocol ended.\n", 65),
        };
        let written = frames::encode(&respond(&frame)).ok().and_then(|reply| output.write_all(&reply).and_then(|_| output.flush()).ok());
        if written.is_none() {
            return fail("Native protocol ended.\n", 65);
        }
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::respond;
    use network_guard::error::HelperError;
    use network_guard::{status, wire};

    #[test]
    fn repeated_fields_never_select_an_action_or_claim_a_connection() {
        let id = "01234567-89ab-4def-8123-456789abcdef";
        for duplicate in [r#""v":4"#, r#""method":"capabilities""#, r#""\u006dethod":"capabilities""#, r#""id":"different""#] {
            let request = format!(r#"{{{duplicate},"v":1,"id":"{id}","method":"capabilities"}}"#);
            let response = respond(request.as_bytes());
            assert_eq!(response, br#"{"error":"invalidRequest","ok":false,"v":1}"#);
        }
        assert!(!wire::has_unique_keys(br#"{"provider":"one","provider":"two"}"#));
        assert_eq!(status::mullvad(br#"{"state":"disconnected","state":"connected"}"#), Err(HelperError::UnrecognizedStatus));
    }
}
