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
