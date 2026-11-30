use lattice::{Document, ErrorKind, ProgramMode, ProgramStatus};

#[test]
fn inputs_calculations_results_recalculate_and_track_ids_through_edits() {
    let mut document = Document::default();
    let input_id = document.create_sheet("Inputs").unwrap();
    let calc_id = document.create_sheet("Calculations").unwrap();
    let result_id = document.create_sheet("Results").unwrap();
    let grid = document.grid_mut();
    let input = grid.cell_on(input_id, 1, 1).unwrap();
    let calc = grid.cell_on(calc_id, 1, 1).unwrap();
    let result = grid.cell_on(result_id, 1, 1).unwrap();
    grid.set(input, 10.into()).unwrap();
    grid.create_program(calc, "return grid.cell(1, 1, 1).get() * 2")
        .unwrap();
    grid.create_program(
        result,
        "return grid.cell(1, 1, 1).get() + grid.cell(1, 1, 2).get()",
    )
    .unwrap();
    for cell in [calc, result] {
        grid.set_program_mode(cell, ProgramMode::Reactive).unwrap();
    }
    assert_eq!(grid.get(result).unwrap(), 30.into());
    document.rename_sheet(input_id, "New Inputs").unwrap();
    document.move_sheet(result_id, 0).unwrap();
    let grid = document.grid_mut();
    grid.set(input, 20.into()).unwrap();
    assert_eq!(grid.get(result).unwrap(), 60.into());
    assert_eq!(
        grid.run_events()
            .iter()
            .map(|e| e.program)
            .collect::<Vec<_>>(),
        [calc, result]
    );
    assert_eq!(
        grid.program_dependencies(result)
            .unwrap()
            .collect::<Vec<_>>(),
        [input, calc]
    );

    grid.replace_program_source(calc, "return grid.cell(1, 1, 3).get()")
        .unwrap();
    assert_eq!(grid.run(calc).unwrap_err().kind, ErrorKind::DependencyCycle);
    document.delete_sheet(input_id).unwrap();
    assert!(document.grid().get(input).is_err());
    assert_eq!(
        document.grid().program_status(result).unwrap(),
        ProgramStatus::Failed
    );
    assert_eq!(document.grid().get(result).unwrap(), 60.into());
    assert!(document.create_sheet("Replacement").unwrap() > result_id);
}

#[test]
fn copy_rebinds_local_coordinates_and_move_validates_program_targets() {
    let mut document = Document::default();
    let origin = document.create_sheet("Source").unwrap();
    let grid = document.grid_mut();
    let input = grid.cell_on(origin, 1, 1).unwrap();
    let output = grid.cell_on(origin, 2, 1).unwrap();
    grid.set(input, 10.into()).unwrap();
    grid.create_program(output, "return grid.select([1,1]).values()[0]")
        .unwrap();
    grid.set_program_mode(output, ProgramMode::Reactive)
        .unwrap();
    let copied = document.copy_sheet(origin, "Copy").unwrap();
    let new_input = document.grid().cell_on(copied, 1, 1).unwrap();
    let new_output = document.grid().cell_on(copied, 2, 1).unwrap();
    document.grid_mut().set(new_input, 20.into()).unwrap();
    assert_eq!(document.grid().get(new_output).unwrap(), 20.into());
    assert_eq!(document.grid().get(output).unwrap(), 10.into());
    let area = document.grid().range_on(copied, 1, 1, 1, 1).unwrap();
    assert!(document.move_values(area, output).is_err());
    assert_eq!(document.grid().get(new_input).unwrap(), 20.into());
    let dest = document.grid().cell_on(origin, 3, 1).unwrap();
    document.move_values(area, dest).unwrap();
    assert_eq!(
        document.grid().get(new_input).unwrap(),
        lattice::Value::Null
    );
    assert_eq!(document.grid().get(dest).unwrap(), 20.into());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn snapshot_reopens_cross_sheet_reads_without_executing() {
    let path = std::env::temp_dir().join(format!("lattice-cross-{}.lattice", std::process::id()));
    let mut document = Document::default();
    let first = document.create_sheet("Inputs").unwrap();
    let second = document.create_sheet("Results").unwrap();
    document.move_sheet(second, 0).unwrap();
    let grid = document.grid_mut();
    let input = grid.cell_on(first, 1, 1).unwrap();
    let result = grid.cell_on(second, 1, 1).unwrap();
    grid.set(input, 10.into()).unwrap();
    grid.create_program(result, "return grid.cell(1,1,1).get()")
        .unwrap();
    grid.set_program_mode(result, ProgramMode::Reactive)
        .unwrap();
    lattice::persistence::save(&path, &document).unwrap();
    let mut reopened = lattice::persistence::load(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(reopened.sheets().next().unwrap().0, second);
    let grid = reopened.grid_mut();
    let input = grid.cell_on(first, 1, 1).unwrap();
    let result = grid.cell_on(second, 1, 1).unwrap();
    assert!(grid.run_events().is_empty());
    assert_eq!(grid.get(result).unwrap(), 10.into());
    grid.set(input, 20.into()).unwrap();
    assert_eq!(grid.get(result).unwrap(), 20.into());
}
