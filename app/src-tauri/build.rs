//! Writes the window icon, then lets Tauri read `tauri.conf.json`.
//! The icon bytes live here so the crate stays text. A checkout does not need a binary PNG.

use std::path::Path;

const ICON_PNG: &[u8] = b"\x89PNG\x0d\x0a\x1a\x0a\x00\x00\x00\x0dIHDR\x00\x00\x00 \x00\x00\x00 \x08\x06\x00\x00\x00szz\xf4\x00\x00\x000IDATx\xda\xed\xce!\x01\x00\x00\x08\x030\xd2a\xe9\x1f\x80\x1c\x10\xe3fb~5\xbd\x97T\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\xe9\xc0\x03\x9e3\xe4\x88\xe1 }$\x00\x00\x00\x00IEND\xaeB`\x82";

fn main() {
    let icons = Path::new("icons");
    std::fs::create_dir_all(icons).expect("create icons directory");
    std::fs::write(icons.join("icon.png"), ICON_PNG).expect("write icon");

    let attributes =
        tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(&[
            "secret_get",
            "secret_set",
            "secret_remove",
            "http_request",
            "http_cancel",
            "ws_open",
            "ws_send",
            "ws_close",
            "tray_set_badge",
            "tray_set_voice",
        ]));
    tauri_build::try_build(attributes).expect("failed to run tauri-build");
}
