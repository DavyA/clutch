//! Clutch GUI: a thin window over clutchd's socket. All logic lives in the daemon.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

/// Same place clutchd listens (see clutchd's ipc::sock_path).
fn sock_path() -> PathBuf {
    use std::os::unix::fs::MetadataExt;
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(|| {
        let uid = std::fs::metadata("/proc/self").map(|m| m.uid()).unwrap_or(0);
        PathBuf::from(format!("/tmp/clutch-{uid}"))
    });
    dir.join("clutch.sock")
}

/// Forward one request to clutchd. Runs off the main thread.
#[tauri::command(async)]
fn rpc(method: String, params: Value) -> Result<Value, String> {
    let mut s = UnixStream::connect(sock_path()).map_err(|e| format!("clutchd is not running ({e})"))?;
    s.set_read_timeout(Some(Duration::from_secs(10))).map_err(|e| e.to_string())?;
    writeln!(s, "{}", json!({"id": 1, "method": method, "params": params})).map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(&s).read_line(&mut line).map_err(|e| e.to_string())?;
    let mut v: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
    match v.get("error") {
        Some(e) => Err(e.as_str().unwrap_or("error").to_string()),
        None => Ok(v["result"].take()),
    }
}

/// GNOME appearance: accent colour name and dark preference (empty on other desktops).
#[tauri::command(async)]
fn desktop_theme() -> Value {
    let get = |key: &str| {
        std::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", key])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().trim_matches('\'').to_string())
            .unwrap_or_default()
    };
    json!({ "accent": get("accent-color"), "dark": get("color-scheme") == "prefer-dark" })
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![rpc, desktop_theme])
        .run(tauri::generate_context!())
        .expect("failed to start Clutch");
}
