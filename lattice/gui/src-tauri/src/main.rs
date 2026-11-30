#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use lattice::host::{ApiServer, Host};
use serde_json::{json, Value};
use tauri::{Emitter, Manager};
use tauri_plugin_dialog::DialogExt;

#[tauri::command]
async fn dispatch_gui(request: Value, host: tauri::State<'_, Host>) -> Result<Value, String> {
    let bytes = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
    Ok(host.dispatch_gui(&bytes))
}

#[tauri::command]
async fn workbook_file(
    operation: String,
    app: tauri::AppHandle,
    host: tauri::State<'_, Host>,
) -> Result<Value, String> {
    if operation == "save" && host.save_file(None)? {
        return Ok(json!({"saved":true}));
    }
    let dialog = app.dialog().file().add_filter("Lattice", &["lattice"]);
    let chosen = match operation.as_str() {
        "open" => dialog.blocking_pick_file(),
        "save" | "save_as" => dialog
            .set_file_name("Workbook.lattice")
            .blocking_save_file(),
        _ => return Err("unknown workbook file operation".into()),
    };
    let Some(path) = chosen else {
        return Ok(json!({"cancelled":true}));
    };
    let mut path = path.into_path().map_err(|e| e.to_string())?;
    if operation == "open" {
        let id = host.open_file(&path)?;
        return Ok(json!({"sheet_id":id}));
    }
    if path.extension().is_none() {
        path.set_extension("lattice");
    }
    host.save_file(Some(&path))?;
    Ok(json!({"saved":true}))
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
        .plugin(tauri_plugin_dialog::init())
        .manage(host)
        .setup(|app| {
            let changes = app.state::<Host>().subscribe();
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                while let Ok(revision) = changes.recv() {
                    if handle.emit("lattice:changed", revision).is_err() {
                        break;
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![dispatch_gui, workbook_file])
        .run(tauri::generate_context!())
        .expect("failed to start the Lattice desktop window");
}
