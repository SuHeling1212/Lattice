#[cfg(not(target_arch = "wasm32"))]
#[path = "cli/workbook.rs"]
mod workbook_cli;

use lattice::{parse_number, Value, Workbook};
use std::{error::Error, fs, process::ExitCode};

const DEMO_SOURCE: &str = include_str!("../examples/sum.virel");
const USAGE: &str = "Usage: lattice demo | lattice run SOURCE X Y [X,Y=VALUE ...] | lattice serve [ADDRESS] [WORKBOOK_HTML]\
    \nDemo: lattice run examples/sum.virel 3 1 1,1=10.1 2,1=20 1,2=0.2 2,2=3";

fn main() -> ExitCode {
    if let Err(error) = run() {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mut workbook = Workbook::default();

    match args.as_slice() {
        #[cfg(not(target_arch = "wasm32"))]
        [command, options @ ..] if command == "workbook" => workbook_cli::run(options),
        #[cfg(not(target_arch = "wasm32"))]
        [command, options @ ..] if command == "serve" && options.len() <= 2 => serve(options),
        [command] if command == "demo" => demo(&mut workbook),
        [command, source, x, y, inputs @ ..] if command == "run" => {
            let cell = workbook.cell(x.parse()?, y.parse()?)?;
            for input in inputs {
                let (position, value) = input.split_once('=').ok_or("expected X,Y=VALUE")?;
                let (x, y) = position.split_once(',').ok_or("expected X,Y=VALUE")?;
                let cell = workbook.cell(x.parse()?, y.parse()?)?;
                workbook.set(cell, Value::Number(parse_number(value)?.into()))?;
            }
            workbook.create_program(cell, &fs::read_to_string(source)?)?;
            workbook.run(cell)?;
            println!("{}", workbook.get(cell)?);
            Ok(())
        }
        [] => {
            println!("{USAGE}");
            #[cfg(not(target_arch = "wasm32"))]
            println!("\n{}", workbook_cli::USAGE);
            Ok(())
        }
        [flag] if flag == "--help" || flag == "-h" => {
            println!("{USAGE}");
            #[cfg(not(target_arch = "wasm32"))]
            println!("\n{}", workbook_cli::USAGE);
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn demo(workbook: &mut Workbook) -> Result<(), Box<dyn Error>> {
    let output = workbook.cell(3, 1)?;
    let first_input = workbook.cell(1, 1)?;
    for (x, y, value) in [(1, 1, 10), (2, 1, 20), (1, 2, 2), (2, 2, 3)] {
        workbook.set(workbook.cell(x, y)?, value.into())?;
    }
    workbook.create_program(output, DEMO_SOURCE)?;
    workbook.run(output)?;
    println!("Input grid (1,1)–(2,2): [[10, 20], [2, 3]]");
    println!("Program cell (3,1): {}", workbook.get(output)?);

    workbook.replace_program_source(
        output,
        "\
__selector__.select(4, 1)\n\
grid.cell(1, 1).set(999)\n\
return 1 / 0\n",
    )?;
    let error = workbook
        .run(output)
        .expect_err("demo deliberately divides by zero");
    println!("Second run: {error}");
    println!(
        "After rollback: cell (1,1) = {}, Program (3,1) = {}, selected cells = {}",
        workbook.get(first_input)?,
        workbook.get(output)?,
        workbook.program_selection(output)?.size()
    );
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn serve(options: &[String]) -> Result<(), Box<dyn Error>> {
    use lattice::host::{ApiServer, Host};
    let address = options
        .first()
        .map_or("127.0.0.1:8787", String::as_str)
        .parse()?;
    let page_path = options.get(1).map_or("gui/dist/index.html", String::as_str);
    let page = fs::read_to_string(page_path)?;
    let token = std::env::var("LATTICE_API_TOKEN")
        .map_err(|_| "set LATTICE_API_TOKEN before starting the workbook server")?;
    let server = ApiServer::bind(Host::demo()?, address, token, Some(page))?;
    println!("Lattice workbook: http://{}", server.address());
    loop {
        std::thread::park();
    }
}
