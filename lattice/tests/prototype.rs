use lattice::{ErrorKind, ProgramStatus, Value, Workbook};

#[test]
fn running_programs_commit_results_and_keep_independent_selections() {
    let mut book = Workbook::default();
    book.set(book.cell(1, 1).unwrap(), 10.into()).unwrap();
    book.set(book.cell(2, 1).unwrap(), 20.into()).unwrap();
    let sum = book.cell(3, 1).unwrap();
    let other = book.cell(4, 1).unwrap();
    book.create_program(
        sum,
        "__selector__.select(1,1,2,2)\nsnapshot = __selection__\n\
        __selector__.move(0,1)\nreturn math.sum(snapshot.values())",
    )
    .unwrap();
    book.create_program(other, "return grid.cell(3,1).get()")
        .unwrap();

    assert_eq!(book.get(sum).unwrap(), Value::Null);
    assert_eq!(book.run(sum).unwrap(), 30.into());
    assert_eq!(book.get(sum).unwrap(), 30.into());
    assert_eq!(book.run(other).unwrap(), 30.into());
    assert_eq!(
        book.program_selection(other)
            .unwrap()
            .cells()
            .collect::<Vec<_>>(),
        [other]
    );
    assert_eq!(
        book.program_selection(sum).unwrap().cells().next(),
        Some(book.cell(1, 2).unwrap())
    );
}

#[test]
fn runtime_failure_rolls_back_writes_and_selector_and_keeps_last_result() {
    let mut book = Workbook::default();
    let output = book.cell(3, 1).unwrap();
    let input = book.cell(1, 1).unwrap();
    book.set(input, 12.into()).unwrap();
    book.create_program(output, "return 42").unwrap();
    assert_eq!(book.run(output).unwrap(), 42.into());
    book.replace_program_source(
        output,
        "__selector__.select(1,1)\n\
        __current__.set(999)\nreturn 1/0",
    )
    .unwrap();
    let error = book.run(output).unwrap_err();
    assert_eq!(error.kind, ErrorKind::DivisionByZero);
    assert_eq!(error.location, Some((3, 9)));
    assert_eq!(book.get(input).unwrap(), 12.into());
    assert_eq!(book.get(output).unwrap(), 42.into());
    assert_eq!(book.program_status(output).unwrap(), ProgramStatus::Failed);
    assert_eq!(
        book.program_selection(output)
            .unwrap()
            .cells()
            .collect::<Vec<_>>(),
        [output]
    );
}

#[test]
fn matrix_writes_are_visible_during_execution_and_protect_program_cells() {
    let mut book = Workbook::default();
    let output = book.cell(3, 1).unwrap();
    let first = book.cell(1, 1).unwrap();
    book.create_program(
        output,
        "r = grid.range(1,1,2,2)\nr.setMatrix([[1,2],[3,4]])\n\
        return r.matrix()[1][0] + math.sum(r.values())",
    )
    .unwrap();
    assert_eq!(book.run(output).unwrap(), 13.into());
    assert_eq!(book.get(first).unwrap(), 1.into());
    book.replace_program_source(output, "grid.range(1,1,3,1).fill(0)")
        .unwrap();
    assert_eq!(
        book.run(output).unwrap_err().kind,
        ErrorKind::ProtectedProgram
    );
    assert_eq!(book.get(first).unwrap(), 1.into());
    assert_eq!(
        book.set(output, Value::Null).unwrap_err().kind,
        ErrorKind::ProtectedProgram
    );
}

#[test]
fn numeric_literals_and_arithmetic_are_exact_and_beyond_machine_size() {
    let mut book = Workbook::default();
    let cell = book.cell(1, 1).unwrap();
    book.create_program(
        cell,
        "return 0.1 + 0.2 == 0.3 and 1 / 3 * 3 == 1 and\n\
        math.pow(2, 100) == 1267650600228229401496703205376",
    )
    .unwrap();
    assert_eq!(book.run(cell).unwrap(), Value::Bool(true));
}

#[test]
fn overlapping_ranges_are_deduplicated_in_row_major_order() {
    let mut book = Workbook::default();
    let cell = book.cell(1, 1).unwrap();
    book.create_program(
        cell,
        "a = grid.range(1,1,3,3)\nb = grid.range(3,3,5,5)\n\
        return a.union(b).size() == 17 and a.intersection(b).size() == 1 and a.cells()[3].y() == 2",
    )
    .unwrap();
    assert_eq!(book.run(cell).unwrap(), Value::Bool(true));
}

#[test]
fn invalid_edit_preserves_source_and_infinite_loop_is_bounded() {
    let mut book = Workbook::default();
    let cell = book.cell(1, 1).unwrap();
    book.create_program(cell, "return true or 1 / 0").unwrap();
    assert_eq!(
        book.replace_program_source(cell, "return (")
            .unwrap_err()
            .kind,
        ErrorKind::Syntax
    );
    assert_eq!(book.program_source(cell).unwrap(), "return true or 1 / 0");
    assert_eq!(book.run(cell).unwrap(), Value::Bool(true));
    book.replace_program_source(cell, "while true {}").unwrap();
    assert_eq!(book.run(cell).unwrap_err().kind, ErrorKind::ResourceLimit);
    assert_eq!(book.get(cell).unwrap(), Value::Bool(true));
}

#[test]
fn long_expression_trees_fail_as_resource_limits() {
    let mut book = Workbook::default();
    let cell = book.cell(1, 1).unwrap();
    let expression = format!("return ({}){}", "1+".repeat(40) + "1", "+1".repeat(40));
    let error = book.create_program(cell, &expression).unwrap_err();
    assert_eq!(error.kind, ErrorKind::ResourceLimit);
    assert_eq!(book.get(cell).unwrap(), Value::Null);
}

#[test]
fn gui_initialization_and_requests_use_the_same_workbook() {
    use serde_json::json;

    let mut book = Workbook::default();
    let mut request = json!({
        "action": "initialize", "selected": [7, 3], "origin": [1, 1], "width": 10, "height": 12,
    });
    let initial = book.dispatch_gui(request.to_string().as_bytes());
    assert_eq!(initial["error"], serde_json::Value::Null);
    assert_eq!(initial["selected"]["value"], "410");
    assert_eq!(initial["selected"]["selection_size"], 4);
    request["selected"] = json!([3, 3]);
    request["action"] = json!("set");
    request["kind"] = json!("number");
    request["text"] = json!("120.1");
    let edited = book.dispatch_gui(request.to_string().as_bytes());
    assert_eq!(edited["selected"]["input"], "1201/10");
    request["selected"] = json!([7, 3]);
    request["action"] = json!("run");
    let result = book.dispatch_gui(request.to_string().as_bytes());
    assert_eq!(result["selected"]["value"], "4101/10");
}

#[test]
fn gui_displays_empty_source_and_string_results_consistently() {
    let mut book = Workbook::default();
    let program = book.cell(2, 2).unwrap();
    book.create_program(program, "return 0").unwrap();
    let inspect = br#"{"action":"inspect","selected":[2,2],"origin":[1,1],"width":4,"height":4}"#;
    let initial = book.dispatch_gui(inspect);
    assert_eq!(initial["selected"]["has_result"], false);
    assert_eq!(initial["cells"][0]["value"], "");

    for (source, displayed) in [
        ("", "null"),
        (r#"return """#, r#""""#),
        (r#"return "a""#, "a"),
    ] {
        book.replace_program_source(program, source).unwrap();
        book.run(program).unwrap();
        let snapshot = book.dispatch_gui(inspect);
        assert_eq!(snapshot["selected"]["kind"], "program");
        assert_eq!(snapshot["selected"]["source"], source);
        assert_eq!(snapshot["selected"]["value"], displayed);
        assert_eq!(snapshot["cells"][0]["value"], displayed);
    }
}

#[test]
fn gui_colors_are_independent_of_cell_contents() {
    use serde_json::json;
    let mut book = Workbook::default();
    let mut request = json!({
        "action": "set_colors", "selected": [2, 2], "origin": [1, 1],
        "width": 4, "height": 4, "colors": { "background": "#ffee00", "foreground": "#222244" }
    });
    let response = book.dispatch_gui(request.to_string().as_bytes());
    assert_eq!(response["selected"]["kind"], "empty");
    assert_eq!(response["cells"][0]["colors"], request["colors"]);
    let program = book.cell(2, 2).unwrap();
    book.create_program(program, "return 42").unwrap();
    book.run(program).unwrap();
    request["colors"]["background"] = json!("red");
    let rejected = book.dispatch_gui(request.to_string().as_bytes());
    assert_eq!(rejected["error"]["kind"], "TypeError");
    assert_eq!(rejected["selected"]["value"], "42");
    assert_eq!(rejected["selected"]["colors"]["background"], "#ffee00");
    request["action"] = json!("print_sheet");
    request["areas"] = json!([]);
    let export = book.dispatch_gui(request.to_string().as_bytes());
    assert_eq!(export["sheet"]["cells"][0][2], "42");
    assert_eq!(export["sheet"]["cells"][0][3]["foreground"], "#222244");
    request["action"] = json!("set_colors");
    request["colors"] = json!({ "foreground": "#222244", "background": null });
    let reset = book.dispatch_gui(request.to_string().as_bytes());
    assert_eq!(reset["selected"]["colors"], request["colors"]);
    request["colors"]["foreground"] = json!(null);
    let reset = book.dispatch_gui(request.to_string().as_bytes());
    assert!(reset["cells"][0]["colors"].is_null());
}

#[test]
fn changing_program_cell_type_preserves_a_convertible_result() {
    let mut book = Workbook::default();
    let cell = book.cell(2, 2).unwrap();
    book.create_program(cell, "return \"31/2\"").unwrap();
    book.run(cell).unwrap();
    let request = br#"{"action":"change_kind","kind":"bool","selected":[2,2],"origin":[1,1],"width":4,"height":4}"#;
    assert_eq!(book.dispatch_gui(request)["error"]["kind"], "TypeError");
    assert!(book.program_source(cell).is_ok());
    let request = br#"{"action":"change_kind","kind":"number","selected":[2,2],"origin":[1,1],"width":4,"height":4}"#;
    let result = book.dispatch_gui(request);
    assert_eq!(result["selected"]["kind"], "number");
    assert_eq!(result["selected"]["value"], "31/2");
    assert!(book.program_source(cell).is_err());
}

#[test]
fn cell_methods_read_colors_saved_source_and_run_status() {
    use serde_json::json;

    let mut book = Workbook::default();
    let target = book.cell(1, 1).unwrap();
    let reader = book.cell(2, 1).unwrap();
    let source = "return 60";
    let text = |value: &str| Value::Text(value.into());
    book.create_program(
        reader,
        "c = grid.cell(1, 1)\n         return [c.fillColor(), c.textColor(), c.source(), c.status(), grid.self().status()]",
    )
    .unwrap();
    assert_eq!(
        book.run(reader).unwrap(),
        Value::Array(
            [
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                text("running")
            ]
            .into()
        ),
    );

    let mut colors = json!({
        "action": "set_colors", "selected": [1, 1], "origin": [1, 1],
        "width": 2, "height": 1, "colors": {"background": "#FFD966", "foreground": "#203040"}
    });
    assert!(book.dispatch_gui(colors.to_string().as_bytes())["error"].is_null());
    book.create_program(target, source).unwrap();
    assert_eq!(
        book.run(reader).unwrap(),
        Value::Array(
            [
                text("#FFD966"),
                text("#203040"),
                text(source),
                text("idle"),
                text("running")
            ]
            .into()
        ),
    );
    assert_eq!(book.program_dependencies(reader).unwrap().count(), 0);

    colors["colors"]["background"] = serde_json::Value::Null;
    assert!(book.dispatch_gui(colors.to_string().as_bytes())["error"].is_null());
    let broken_source = "return 1 / 0";
    book.replace_program_source(target, broken_source).unwrap();
    assert_eq!(
        book.run(target).unwrap_err().kind,
        ErrorKind::DivisionByZero
    );
    assert_eq!(
        book.run(reader).unwrap(),
        Value::Array(
            [
                Value::Null,
                text("#203040"),
                text(broken_source),
                text("failed"),
                text("running")
            ]
            .into()
        ),
    );
}

#[test]
fn gui_batch_rejects_invalid_edits_without_mutating_the_grid() {
    let mut book = Workbook::default();
    let payload = |second: &str| {
        serde_json::json!({
            "action": "set_many", "selected": [1, 1], "origin": [1, 1], "width": 2, "height": 1,
            "edits": [
                { "cell": [1, 1], "kind": "number", "text": "10" },
                { "cell": [2, 1], "kind": "number", "text": second }
            ]
        }).to_string()
    };
    let response = book.dispatch_gui(payload("wrong").as_bytes());
    assert!(!response["error"].is_null());
    assert!(response["cells"].as_array().unwrap().is_empty());
    let response = book.dispatch_gui(payload("20").as_bytes());
    assert!(response["error"].is_null(), "{response}");
    assert_eq!(response["cells"][0]["value"], "10");
    assert_eq!(response["cells"][1]["value"], "20");
}
