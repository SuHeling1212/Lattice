#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use lattice::{persistence, Document};
    let directory = std::env::temp_dir().join(format!("lattice-io-bench-{}", std::process::id()));
    std::fs::create_dir(&directory)?;
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        for count in [1_000, 50_000, 500_000] {
            let path = directory.join(format!("{count}.lattice"));
            let mut doc = Document::default();
            let sheets = (0..10)
                .map(|n| doc.create_sheet(format!("Sheet {n}")))
                .collect::<lattice::Result<Vec<_>>>()?;
            let mut all = Vec::new();
            for sheet in sheets {
                for x in 1..=count / 10 {
                    all.push(doc.grid().cell_on(sheet, x, 1)?);
                }
            }
            for chunk in all.chunks(100_000) {
                doc.grid_mut()
                    .set_many(chunk.iter().map(|&c| (c, 7.into())))?;
            }
            println!("{count} cells");
            measure("initial", || persistence::save(&path, &doc))?;
            for (label, size, value) in [
                ("one", 1, 9),
                ("1%", count as usize / 100, 10),
                ("all", count as usize, 11),
            ] {
                measure(label, || -> Result<(), Box<dyn std::error::Error>> {
                    for chunk in all[..size].chunks(100_000) {
                        doc.grid_mut()
                            .set_many(chunk.iter().map(|&c| (c, value.into())))?;
                    }
                    persistence::save(&path, &doc)
                })?;
            }
            let restored = measure("reopen", || persistence::load(&path))?;
            assert_eq!(
                restored
                    .grid()
                    .get(restored.grid().cell_on(10, count / 10, 1)?)?,
                11.into()
            );
            println!("bytes {}", std::fs::metadata(path)?.len());
        }
        Ok(())
    })();
    std::fs::remove_dir_all(directory)?;
    result
}

#[cfg(not(target_arch = "wasm32"))]
fn measure<T, E>(label: &str, f: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
    let start = std::time::Instant::now();
    let value = f();
    println!("{label}: {:.3} ms", start.elapsed().as_secs_f64() * 1000.0);
    value
}

#[cfg(target_arch = "wasm32")]
fn main() {}
