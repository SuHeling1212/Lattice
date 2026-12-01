use lattice::Document;
use serde_json::{json, Value};

fn send(doc: &mut Document, sheet: u32, action: Value) -> Value {
    let mut request =
        json!({"sheet_id":sheet,"selected":[1,1],"origin":[1,1],"width":2,"height":2});
    request
        .as_object_mut()
        .unwrap()
        .extend(action.as_object().unwrap().clone());
    doc.dispatch_gui(&serde_json::to_vec(&request).unwrap())
}

#[test]
fn worksheet_names_round_trip_verbatim_even_when_they_match_the_old_default() {
    let mut doc = Document::default();
    let start = send(
        &mut doc,
        1,
        json!({"action":"initialize","sheet_name":"工作表 1"}),
    );
    assert_eq!(start["sheets"][0]["name"], "工作表 1");
    let renamed = send(
        &mut doc,
        1,
        json!({"action":"rename_sheet","name":"Sheet 1"}),
    );
    assert_eq!(renamed["sheets"][0]["name"], "Sheet 1");
    assert_eq!(renamed["sheets"][0]["id"], 1);
    let exported = send(&mut doc, 1, json!({"action":"export_workbook"}));
    let reopened = send(
        &mut doc,
        1,
        json!({"action":"import_workbook","contents":exported["contents"]}),
    );
    assert_eq!(reopened["sheets"][0]["name"], "Sheet 1");
}

#[test]
fn font_sizes_apply_atomically_to_a_range_and_preserve_colors() {
    let mut doc = Document::default();
    send(
        &mut doc,
        1,
        json!({"action":"new_workbook","name":"Inputs"}),
    );
    send(
        &mut doc,
        1,
        json!({"action":"set_colors","colors":{"background":"#123456"}}),
    );

    let batch = send(
        &mut doc,
        1,
        json!({"action":"set_font_size","size":48,"areas":[[2,1,1,1]]}),
    );
    assert!(batch["error"].is_null(), "{batch}");
    assert_eq!(batch["row_font_sizes"]["1"], 48);
    assert_eq!(batch["selected"]["colors"]["background"], "#123456");
    assert_eq!(batch["cells"][1]["colors"]["font_size"], 48);

    let invalid = send(
        &mut doc,
        1,
        json!({"action":"set_font_size","size":73,"areas":[[1,1,2,1]]}),
    );
    assert!(!invalid["error"].is_null());
    assert_eq!(invalid["selected"]["colors"]["font_size"], 48);
    let undo = send(&mut doc, 1, json!({"action":"undo"}));
    assert!(undo["row_font_sizes"]["1"].is_null());
    assert_eq!(undo["selected"]["colors"]["background"], "#123456");
    let redo = send(&mut doc, 1, json!({"action":"redo"}));
    assert_eq!(redo["row_font_sizes"]["1"], 48);

    let reset = send(
        &mut doc,
        1,
        json!({"action":"set_font_size","size":null,"areas":[[1,1,2,1]]}),
    );
    assert!(reset["row_font_sizes"]["1"].is_null());
    assert_eq!(reset["selected"]["colors"]["background"], "#123456");
    assert_eq!(reset["cells"].as_array().unwrap().len(), 1);
}

#[test]
fn undo_and_redo_restore_a_batch_and_its_cross_sheet_result() {
    let mut doc = Document::default();
    send(
        &mut doc,
        1,
        json!({"action":"new_workbook","name":"Inputs"}),
    );
    send(
        &mut doc,
        1,
        json!({"action":"set","kind":"number","text":"10"}),
    );
    send(
        &mut doc,
        1,
        json!({"action":"create_sheet","name":"Results"}),
    );
    let program = "return grid.cell(1,1,1).get() + grid.cell(2,1,1).get()";
    send(
        &mut doc,
        1,
        json!({"action":"set","kind":"number","text":"20","selected":[2,1]}),
    );
    assert!(send(&mut doc, 2, json!({"action":"create","source":program}))["error"].is_null());
    let initial = send(&mut doc, 2, json!({"action":"set_mode","reactive":true}));
    assert_eq!(initial["selected"]["value"], "30");

    let edit = send(
        &mut doc,
        1,
        json!({"action":"set_many","edits":[
            {"cell":[1,1],"kind":"number","text":"25"},
            {"cell":[2,1],"kind":"number","text":"35"}
        ]}),
    );
    assert_eq!(edit["can_undo"], true);
    assert_eq!(
        send(&mut doc, 2, json!({"action":"inspect"}))["selected"]["value"],
        "60"
    );

    let undo = send(&mut doc, 2, json!({"action":"undo"}));
    assert_eq!(undo["sheet_id"], 1);
    assert_eq!(undo["selected"]["value"], "10");
    assert!(undo["revision"].as_u64().unwrap() > edit["revision"].as_u64().unwrap());
    assert_eq!(
        send(&mut doc, 2, json!({"action":"inspect"}))["selected"]["value"],
        "30"
    );
    assert!(!send(
        &mut doc,
        1,
        json!({"action":"set","kind":"number","text":"invalid"})
    )["error"]
        .is_null());
    assert_eq!(
        send(
            &mut doc,
            1,
            json!({"action":"set","kind":"number","text":"10"})
        )["can_redo"],
        true
    );

    let redo = send(&mut doc, 1, json!({"action":"redo"}));
    assert_eq!(redo["selected"]["value"], "25");
    assert_eq!(redo["can_redo"], false);
    assert_eq!(
        send(&mut doc, 2, json!({"action":"inspect"}))["selected"]["value"],
        "60"
    );
    send(&mut doc, 1, json!({"action":"undo"}));
    let edit = send(
        &mut doc,
        1,
        json!({"action":"set","kind":"number","text":"30"}),
    );
    assert_eq!(edit["can_redo"], false);
    assert_eq!(
        send(&mut doc, 2, json!({"action":"inspect"}))["selected"]["value"],
        "50"
    );
}

#[test]
fn history_restores_deleted_sheet_and_keeps_sheet_ids_unique() {
    let mut doc = Document::default();
    let initial = send(
        &mut doc,
        1,
        json!({"action":"new_workbook","name":"Inputs"}),
    );
    assert_eq!(initial["can_undo"], false);
    send(&mut doc, 1, json!({"action":"create_sheet","name":"Notes"}));
    send(
        &mut doc,
        2,
        json!({"action":"set","kind":"text","text":"keep"}),
    );
    send(
        &mut doc,
        2,
        json!({"action":"set_colors","colors":{"background":"#abcdef","font_size":20}}),
    );
    let deleted = send(&mut doc, 2, json!({"action":"delete_sheet"}));
    assert_eq!(deleted["sheet_id"], 1);
    let undo = send(&mut doc, 1, json!({"action":"undo"}));
    assert_eq!(undo["sheet_id"], 2);
    assert_eq!(undo["selected"]["value"], "keep");
    assert_eq!(undo["selected"]["colors"]["font_size"], 20);
    let redo = send(&mut doc, 2, json!({"action":"redo"}));
    assert_eq!(redo["sheet_id"], 1);
    assert_eq!(redo["sheets"].as_array().unwrap().len(), 1);
    let next = send(&mut doc, 1, json!({"action":"create_sheet","name":"New"}));
    assert_eq!(next["sheet_id"], 3);
    assert_eq!(next["can_redo"], false);
}

#[test]
fn bridge_uses_stable_sheets_and_round_trips_a_live_graph() {
    let mut doc = Document::default();
    let fresh = send(
        &mut doc,
        1,
        json!({"action":"new_workbook","name":"Inputs"}),
    );
    assert!(fresh["error"].is_null(), "{fresh}");
    let revision = fresh["revision"].as_u64().unwrap();
    let created = send(
        &mut doc,
        1,
        json!({"action":"create_sheet","name":"Results"}),
    );
    assert!(created["revision"].as_u64().unwrap() > revision);
    assert_eq!(created["sheet_id"], 2);
    for (sheet, action) in [
        (1, json!({"action":"set","kind":"number","text":"20"})),
        (
            2,
            json!({"action":"create","source":"return 2 * grid.cell(1,1,1).get()"}),
        ),
        (2, json!({"action":"set_mode","reactive":true})),
    ] {
        let result = send(&mut doc, sheet, action);
        assert!(result["error"].is_null(), "{result}");
    }
    let exported = send(&mut doc, 2, json!({"action":"export_workbook"}));
    let export = exported["contents"].as_str().unwrap();
    let new = send(
        &mut doc,
        2,
        json!({"action":"import_workbook","contents":export}),
    );
    assert!(new["error"].is_null(), "{new}");
    let prior = send(&mut doc, 2, json!({"action":"inspect"}));
    assert_eq!(prior["selected"]["value"], "40");
    assert_eq!(prior["selected"]["dependencies"]["sheet_ids"], json!([1]));
    let updated = send(
        &mut doc,
        1,
        json!({"action":"set","kind":"number","text":"32"}),
    );
    assert_eq!(updated["events"].as_array().unwrap().len(), 1);
    let later = send(&mut doc, 2, json!({"action":"inspect"}));
    assert_eq!(later["selected"]["value"], "64");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn native_subscriber_receives_changes_and_can_fetch_latest_revision() {
    use lattice::{host::Host, Workbook};
    let host = Host::new(Workbook::default());
    let stream = host.subscribe();
    assert_eq!(stream.try_recv().unwrap(), 0);
    let body = br#"{"action":"set","selected":[1,1],"origin":[1,1],"width":1,"height":1,"kind":"text","text":"one"}"#;
    let updated = host.dispatch_gui(body);
    assert_eq!(updated["selected"]["value"], "one");
    assert_eq!(updated["revision"], stream.try_recv().unwrap());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn desktop_host_opens_saves_and_saves_as_with_distinct_paths() {
    use lattice::{host::Host, Workbook};
    let dir = std::env::temp_dir().join(format!("lattice-host-file-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let first = dir.join("first.lattice");
    let second = dir.join("second.lattice");
    let host = Host::new(Workbook::default());
    let send = |action: Value| {
        let mut request =
            json!({"sheet_id":1,"selected":[1,1],"origin":[1,1],"width":1,"height":1});
        request
            .as_object_mut()
            .unwrap()
            .extend(action.as_object().unwrap().clone());
        host.dispatch_gui(&serde_json::to_vec(&request).unwrap())
    };
    assert!(!host.save_file(None).unwrap());
    assert!(send(json!({"action":"set","kind":"number","text":"17"}))["error"].is_null());
    assert!(host.save_file(Some(&first)).unwrap());
    assert!(send(json!({"action":"set","kind":"number","text":"21"}))["error"].is_null());
    assert!(host.save_file(Some(&second)).unwrap());
    let undo = send(json!({"action":"undo"}));
    assert_eq!(undo["selected"]["value"], "17");
    assert_eq!(undo["saved"], false);
    assert!(host.save_file(None).unwrap());
    let mut saved_undo = lattice::persistence::load(&second).unwrap();
    assert_eq!(
        crate::send(&mut saved_undo, 1, json!({"action":"inspect"}))["selected"]["value"],
        "17"
    );
    let redo = send(json!({"action":"redo"}));
    assert_eq!(redo["selected"]["value"], "21");
    assert!(host.save_file(None).unwrap());
    assert_eq!(host.open_file(&first).unwrap(), 1);
    let original = send(json!({"action":"inspect"}));
    assert_eq!(original["selected"]["value"], "17");
    assert_eq!(original["saved"], true);
    assert_eq!(original["can_undo"], false);
    assert_eq!(host.open_file(&second).unwrap(), 1);
    assert_eq!(send(json!({"action":"inspect"}))["selected"]["value"], "21");
    std::fs::remove_dir_all(dir).unwrap();
}
