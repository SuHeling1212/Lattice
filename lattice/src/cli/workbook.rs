use lattice::{
    parse_number, persistence, CancellationToken, Document, ProgramMode, ScheduleState, Value,
};
use std::{error::Error, fs};

pub const USAGE: &str = "\
lattice workbook new FILE
lattice workbook sheet FILE NAME
lattice workbook set FILE SHEET X Y NUMBER
lattice workbook program FILE SHEET X Y manual|auto SOURCE
lattice workbook run FILE SHEET X Y
lattice workbook get FILE SHEET X Y";

pub fn run(args: &[String]) -> Result<(), Box<dyn Error>> {
    match args {
        [command, file] if command == "new" => {
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(file)?;
            persistence::save(file, &Document::default())?;
        }
        [command, file, name] if command == "sheet" => {
            let mut document = persistence::load(file)?;
            let id = document.create_sheet(name)?;
            persistence::save(file, &document)?;
            println!("{id}");
        }
        [command, file, sheet, x, y, extra @ ..] => {
            let mut document = persistence::load(file)?;
            let sheet = document
                .sheet_mut(sheet.parse()?)
                .ok_or("unknown sheet ID")?;
            let grid = &mut sheet.grid;
            let cell = grid.cell(x.parse()?, y.parse()?)?;
            let output = match (command.as_str(), extra) {
                ("get", []) => {
                    println!("{}", grid.get(cell)?);
                    return Ok(());
                }
                ("set", [number]) => {
                    grid.set(cell, Value::Number(parse_number(number)?.into()))?;
                    None
                }
                ("program", [mode, source]) => {
                    let mode = match mode.as_str() {
                        "manual" => ProgramMode::Manual,
                        "auto" => ProgramMode::Reactive,
                        _ => return Err("program mode must be manual or auto".into()),
                    };
                    grid.create_program(cell, &fs::read_to_string(source)?)?;
                    grid.set_program_mode(cell, mode)?;
                    None
                }
                ("run", []) => Some(grid.run(cell)?),
                _ => return Err(USAGE.into()),
            };
            let schedule = grid.drain_schedule(&CancellationToken::default());
            if schedule.state != ScheduleState::Drained {
                return Err("workbook calculation did not finish".into());
            }
            persistence::save(file, &document)?;
            if let Some(result) = output {
                println!("{result}");
            }
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
