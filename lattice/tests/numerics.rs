use lattice::{parse_number, Value, Workbook};
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
};

#[test]
fn exact_arithmetic_handles_thousand_digit_numbers_and_negative_exponents() {
    let mut grid = Workbook::default();
    let program = grid.cell(1, 1).unwrap();
    let huge = format!("1{}", "0".repeat(999));
    let input = format!(
        "n = {huge}; return (n + 18446744073709551616 - n) == 18446744073709551616 and \
        (n * n) / n == n and 1 / 3 == 2 / 6 and math.pow(-2,-3) == -1 / 8 and n > 0"
    );
    grid.create_program(program, &input).unwrap();
    assert_eq!(grid.run(program).unwrap(), Value::Bool(true));
}

#[test]
fn exact_decimals_normalize_and_hash_consistently() {
    let one = parse_number("1.000").unwrap();
    assert_eq!(one, parse_number("1").unwrap());
    let tiny = parse_number(&format!("-0.{}1", "0".repeat(999))).unwrap();
    assert!(tiny < parse_number("0").unwrap());
    assert_eq!(tiny.denom().to_string(), format!("1{}", "0".repeat(1000)));
    let hash = |value: &num_rational::BigRational| {
        let mut hasher = DefaultHasher::new();
        value.hash(&mut hasher);
        hasher.finish()
    };
    assert_eq!(
        hash(&parse_number("0.10000").unwrap()),
        hash(&parse_number("0.1").unwrap())
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn thousands_of_decimal_places_survive_sqlite_round_trip() {
    use lattice::{persistence, Document};
    let file =
        std::env::temp_dir().join(format!("lattice-numerics-{}.lattice", std::process::id()));
    let mut document = Document::default();
    let sheet = document.create_sheet("Exact").unwrap();
    let value = Value::Number(
        parse_number(&format!("{}.{}7", "9".repeat(1000), "0".repeat(1000)))
            .unwrap()
            .into(),
    );
    let cell = document.grid().cell_on(sheet, 1, 1).unwrap();
    document.grid_mut().set(cell, value.clone()).unwrap();
    persistence::save(&file, &document).unwrap();
    let reopened = persistence::load(&file).unwrap();
    std::fs::remove_file(file).unwrap();
    let cell = reopened.grid().cell_on(sheet, 1, 1).unwrap();
    assert_eq!(reopened.grid().get(cell).unwrap(), value);
}
