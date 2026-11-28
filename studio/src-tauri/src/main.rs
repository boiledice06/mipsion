#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::Serialize;
use tauri::ipc::Channel;

const FIXTURE_ID: &str = "9007199254740993";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProbeStatus {
    technical_fixture: bool,
    nop_bytes: Vec<u8>,
    os: &'static str,
    architecture: &'static str,
    tauri_version: &'static str,
    webview_version: String,
    production_assets: bool,
}

#[tauri::command]
fn probe_status() -> Result<ProbeStatus, String> {
    let assembly =
        mipsion::assembler::assemble("nop", 0x0040_0000).map_err(|error| error.to_string())?;
    Ok(ProbeStatus {
        technical_fixture: true,
        nop_bytes: assembly.bytes,
        os: std::env::consts::OS,
        architecture: std::env::consts::ARCH,
        tauri_version: tauri::VERSION,
        webview_version: tauri::webview_version().map_err(|error| error.to_string())?,
        production_assets: cfg!(feature = "custom-protocol") && !cfg!(debug_assertions),
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FixtureMessage {
    sequence: u8,
    fixture_id: &'static str,
}

#[tauri::command]
fn probe_channel(channel: Channel<FixtureMessage>) -> Result<(), String> {
    for sequence in 0..3 {
        channel
            .send(FixtureMessage {
                sequence,
                fixture_id: FIXTURE_ID,
            })
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![probe_status, probe_channel])
        .run(tauri::generate_context!())
        .expect("launch the Batch 79 technical probe");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_fixture_preserves_the_large_id_as_a_json_string() {
        let fixture = FixtureMessage {
            sequence: 2,
            fixture_id: FIXTURE_ID,
        };
        let json = serde_json::to_value(fixture).expect("serialize the fixture");
        assert_eq!(json["sequence"], 2);
        assert_eq!(json["fixtureId"], "9007199254740993");
    }
}
