#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use lattice::host::{ApiServer, Host};
use serde_json::Value;

#[tauri::command]
async fn dispatch_gui(request: Value, host: tauri::State<'_, Host>) -> Result<Value, String> {
    let bytes = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
    Ok(host.dispatch_gui(&bytes))
}

fn main() {
    let host = Host::demo().expect("failed to initialize the workbook");
    let _server = std::env::var("LATTICE_API_TOKEN").ok().map(|token| {
        let address = std::env::var("LATTICE_LISTEN")
            .unwrap_or_else(|_| "127.0.0.1:8787".to_owned())
            .parse()
            .expect("invalid LATTICE_LISTEN address");
        ApiServer::bind(host.clone(), address, token, None).expect("failed to start Lattice API")
    });
    tauri::Builder::default()
        .manage(host)
        .invoke_handler(tauri::generate_handler![dispatch_gui])
        .run(tauri::generate_context!())
        .expect("failed to start the Lattice desktop window");
}
