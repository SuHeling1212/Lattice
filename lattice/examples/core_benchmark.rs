//! Run with cargo run --locked --release --example core_benchmark.
#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use lattice::{
        persistence, CancellationToken, Document, ProgramMode, ScheduleState, Value, Workbook,
    };
    use std::{hint::black_box, time::Instant};

    fn measure<T>(label: &str, f: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let value = f();
        println!("{label}: {:.3} ms", start.elapsed().as_secs_f64() * 1_000.0);
        value
    }

    let mut document = Document::default();
    let id = document.create_sheet("Benchmark data")?;
    let grid = &mut document.sheet_mut(id).unwrap().grid;
    measure("1,000,000 empty reads", || {
        for x in 1..=1_000_000 {
            assert_eq!(
                black_box(grid.get(grid.cell(x, 1).unwrap()).unwrap()),
                Value::Null
            );
        }
    });
    let inputs = (1..=50_000)
        .map(|x| (grid.cell(x, 1).unwrap(), i64::from(x).into()))
        .collect::<Vec<_>>();
    measure("50,000 populated cells in one batch", || {
        grid.set_many(inputs)
    })?;
    measure("50,000 populated reads", || {
        for x in 1..=50_000 {
            black_box(grid.get(grid.cell(x, 1).unwrap()).unwrap());
        }
    });

    let mut chain = Workbook::default();
    let input = chain.cell(1, 1)?;
    chain.set(input, 0.into())?;
    for x in 2..=201 {
        let cell = chain.cell(x, 1)?;
        chain.create_program(cell, &format!("return grid.cell({},1).get() + 1", x - 1))?;
        chain.set_program_mode(cell, ProgramMode::Reactive)?;
    }
    measure("200 Programs in one dependency chain", || {
        chain.set(input, 1.into())
    })?;
    assert_eq!(chain.get(chain.cell(201, 1)?)?, 201.into());
    assert_eq!(chain.run_events().len(), 200);

    let token = CancellationToken::default();
    for count in [300, 10_000] {
        let mut fan = Workbook::default();
        let input = fan.cell(1, 1)?;
        fan.set(input, 0.into())?;
        for x in 2..=count + 1 {
            let cell = fan.cell(x, 1)?;
            fan.create_program(cell, "return grid.cell(1,1).get() + 1")?;
            fan.set_program_mode(cell, ProgramMode::Reactive)?;
        }
        measure(
            &format!("{count} Programs: enqueue and first bounded wave"),
            || fan.set(input, 1.into()),
        )?;
        let remaining = fan.queued_programs();
        assert!(remaining > 0);
        assert!(fan.run_events().iter().all(|event| event.error.is_none()));
        println!("After first wave: {remaining} Programs remain queued");
        let resumed = measure(&format!("{count} Programs: finish remaining waves"), || {
            fan.drain_schedule(&token)
        });
        assert_eq!(resumed.state, ScheduleState::Drained);
        assert_eq!(resumed.attempts, remaining);
        assert_eq!(fan.get(fan.cell(count + 1, 1)?)?, 2.into());
    }

    let mut frequent = Workbook::default();
    let input = frequent.cell(1, 1)?;
    let result = frequent.cell(2, 1)?;
    frequent.set(input, 0.into())?;
    frequent.create_program(result, "return grid.cell(1,1).get() + 1")?;
    frequent.set_program_mode(result, ProgramMode::Reactive)?;
    measure("10,000 changes with one dependent", || {
        for i in 1..=10_000 {
            frequent.set(input, i.into()).unwrap();
        }
    });
    assert_eq!(frequent.get(result)?, 10_001.into());

    let dir = std::env::temp_dir().join(format!("lattice-benchmark-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let file = dir.join("data.lattice");
    let outcome = (|| -> Result<(), Box<dyn std::error::Error>> {
        measure("SQLite save of 50,000 cells", || {
            persistence::save(&file, &document)
        })?;
        let reopened = measure("SQLite load of 50,000 cells", || persistence::load(&file))?;
        let grid = &reopened.sheet(id).unwrap().grid;
        assert_eq!(grid.get(grid.cell(50_000, 1)?)?, 50_000.into());
        println!(
            "SQLite file size: {} bytes",
            std::fs::metadata(&file)?.len()
        );
        Ok(())
    })();
    std::fs::remove_dir_all(&dir)?;
    outcome
}

#[cfg(target_arch = "wasm32")]
fn main() {}
