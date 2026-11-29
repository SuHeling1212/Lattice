use lattice::{ErrorKind, ProgramMode, Value, Workbook};

fn evaluate(source: &str) -> lattice::Result<Value> {
    let mut book = Workbook::default();
    let program = book.cell(30, 30)?;
    book.create_program(program, source)?;
    book.run(program)
}

#[test]
fn sort_and_font_size_match_cell_metadata() {
    assert_eq!(evaluate("return math.sort([3, 1, 2])[0] == 1 and math.sort([3, 1, 2])[2] == 3").unwrap(), Value::Bool(true));
    assert_eq!(evaluate("return math.sort([\"b\", \"a\"])[0]").unwrap(), Value::Text("a".into()));
    assert_eq!(evaluate("return math.sort([1, \"a\"])").unwrap_err().kind, ErrorKind::TypeError);
    assert_eq!(evaluate("c = grid.cell(1, 1); c.setFontSize(18); return c.fontSize()").unwrap(), 18.into());
    assert_eq!(evaluate("grid.cell(1,1).setFontSize(73)").unwrap_err().kind, ErrorKind::TypeError);
}

#[test]
fn all_math_builtins_and_loop_controls_are_exact() {
    let result = evaluate(
        r#"
i = 0
product = 1
while i < 10 {
    i++
    if i == 3 { continue }
    if i == 6 { break }
    product = product * i
}
return product == 40 and math.product([1, 2, null, 3]) == 6 and
    math.average([1, "备注", null, false, 2/3]) == 5/6 and
    math.sum([]) == 0 and math.product([]) == 1 and math.abs(-1/3) == 1/3 and
    math.min(1/3, 1/2) == 1/3 and math.max(1/3, 1/2) == 1/2 and
    math.pow(2, -3) == 1/8 and math.factorial(0) == 1 and math.factorial(6) == 720 and
    -7 % 3 == -1 and not false and !""
"#,
    );
    assert_eq!(result.unwrap(), Value::Bool(true));
    for (script, kind) in [
        ("return math.pow(0,-1)", ErrorKind::DivisionByZero),
        (
            "return math.average([null, true])",
            ErrorKind::DivisionByZero,
        ),
        ("return math.factorial(-1)", ErrorKind::TypeError),
        ("return math.sum([1,true])", ErrorKind::TypeError),
    ] {
        assert_eq!(evaluate(script).unwrap_err().kind, kind);
    }
}

#[test]
fn cells_and_selections_cover_identity_boundaries_and_batch_methods() {
    let result = evaluate(
        r#"
a = grid.cell(1, 1)
b = a
b.set(3)
if a.get() != 3 or a.type() != "number" { return false }
r = grid.range(3, 2, 2, 1)
r.fill(6)
if r.width() != 2 or r.height() != 2 or r.matrix()[1][1] != 6 { return false }
q = r.offset(0, 1)
if not q.contains(a.offset(1, 1)) or r.difference(q).size() != 2 { return false }
__selector__.select(1, 1)
snap = __selector__.selection()
__selector__.add(2, 1, 3, 1)
if __current__ != null or __selector__.current() != null { return false }
__selector__.remove(2, 1, 3, 1)
__selector__.move(1, 0)
if __current__.x() != 2 or __current__.y() != 1 or snap.cells()[0] != a { return false }
if __selection__.bounds().width() != 1 { return false }
__selector__.clear()
if not __selection__.empty() or __selection__.bounds() != null { return false }
r.clear()
a.clear()
return a.empty() and r.values()[2] == null and __self__.type() == "program"
"#,
    );
    assert_eq!(result.unwrap(), Value::Bool(true));
    for (script, kind) in [
        ("return grid.cell(0,1)", ErrorKind::InvalidCoordinate),
        (
            "return grid.cell(1,1).offset(9223372036854775807,0)",
            ErrorKind::InvalidCoordinate,
        ),
        ("return grid.range(1,1,100001,1)", ErrorKind::ResourceLimit),
        ("grid.range(1,1,2,1).setMatrix([[1]])", ErrorKind::TypeError),
    ] {
        assert_eq!(evaluate(script).unwrap_err().kind, kind);
    }
}

#[test]
fn objects_use_value_copies_while_stored_cell_handles_share_identity() {
    let mut book = Workbook::default();
    let producer = book.cell(30, 30).unwrap();
    let reader = book.cell(31, 30).unwrap();
    book.create_program(
        producer,
        r#"
class Counter {
  private count = 0
  public target = null
  init(cell) { this.target = cell }
  func tick() { this.count++; this.target.set(this.count) }
  func value() { return this.count }
}
return new Counter(grid.cell(1, 1))
"#,
    )
    .unwrap();
    book.run(producer).unwrap();
    book.create_program(
        reader,
        r#"
saved = grid.cell(30, 30).get()
copy = saved
copy.tick()
return copy.value() == 1 and saved.value() == 0 and
    grid.cell(30, 30).get().value() == 0 and saved.target.get() == 1
"#,
    )
    .unwrap();
    assert_eq!(book.run(reader).unwrap(), Value::Bool(true));
}

#[test]
fn a_same_named_class_cannot_read_private_members_in_another_program() {
    let mut book = Workbook::default();
    let producer = book.cell(30, 30).unwrap();
    let reader = book.cell(31, 30).unwrap();
    book.create_program(
        producer,
        "class Counter { private count = 42 }\nreturn new Counter()",
    )
    .unwrap();
    book.run(producer).unwrap();
    book.create_program(
        reader,
        r#"
class Counter { func read(other) { return other.count } }
reader = new Counter()
return reader.read(grid.cell(30, 30).get())
"#,
    )
    .unwrap();
    assert_eq!(book.run(reader).unwrap_err().kind, ErrorKind::PrivateMember);
}

#[test]
fn a_field_initializer_keeps_mutations_made_by_its_methods() {
    assert_eq!(
        evaluate(
            r#"
class Counter {
    private count = 0
    public first = this.advance()
    func advance() { return this.count++ }
    func read() { return this.count }
}
counter = new Counter()
return counter.first == 1 and counter.read() == 1
"#
        )
        .unwrap(),
        Value::Bool(true)
    );
}

#[test]
fn equivalent_rectangular_selection_values_support_the_same_operations() {
    let mut book = Workbook::default();
    for x in 1..=2 {
        book.set(book.cell(x, 1).unwrap(), i64::from(x).into())
            .unwrap();
    }
    let mode = book.cell(3, 1).unwrap();
    let shape = book.cell(4, 1).unwrap();
    let sum = book.cell(5, 1).unwrap();
    book.set(mode, 0.into()).unwrap();
    book.create_program(
        shape,
        r#"
r = grid.range(1,1,2,1)
if grid.cell(3,1).get() == 0 { return r }
return r.union(grid.range(1,1,1,1))
"#,
    )
    .unwrap();
    book.set_program_mode(shape, ProgramMode::Reactive).unwrap();
    book.create_program(sum, "return math.sum(grid.cell(4,1).get().matrix()[0])")
        .unwrap();
    book.set_program_mode(sum, ProgramMode::Reactive).unwrap();
    book.set(mode, 1.into()).unwrap();
    assert_eq!(book.run_events().len(), 1);
    assert_eq!(book.run(sum).unwrap(), 3.into());
}

#[test]
fn short_grid_selection_api_shares_state_with_existing_program_bindings() {
    assert_eq!(
        evaluate(
            r#"
r = grid.select(1, 1, 2, 2)
if r.size() != 4 or r != __selection__ or grid.current() != null { return false }
grid.selector().remove(1, 1, 2, 2)
single = grid.select(3, 4)
return r.size() == 4 and single == grid.selection() and
    grid.current() == __current__ and grid.current().x() == 3 and grid.self() == __self__
"#
        )
        .unwrap(),
        Value::Bool(true)
    );
}

#[test]
fn object_selectors_preserve_rectangles_and_expand_distinct_cells() {
    assert_eq!(
        evaluate(
            r#"
corner = [2, 2]
rectangle = {corner, [1, 1]}
targets = grid.select(rectangle, [1, 3], [1, 1])
objects = targets.objects()
if #objects != 3 or objects[0] != rectangle or objects[1] != grid.cell(1, 3) { return false }
if targets.size() != 5 or targets.values() != [null, null, null, null, null] { return false }
if rectangle.width() != 2 or targets.cells()[1] != grid.cell(2, 1) { return false }
grid.selector().move(1, 1)
if grid.selection().objects()[0] != {[2, 2], [3, 3]} { return false }
grid.selector().add([4, 4])
grid.selector().remove([4, 4])
if grid.selection().size() != 5 { return false }
try { grid.select([7, 3], [0, 1]) } catch (error) {
    if error.type != "InvalidCoordinate" { return false }
}
if grid.selection().size() != 5 { return false }
return grid.select([1, 1], [2, 2]).size() == 2 and grid.select(1, 1, 2, 2).size() == 4
"#
        )
        .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        evaluate("return {[1, 1]}").unwrap_err().kind,
        ErrorKind::Syntax
    );
    assert_eq!(
        evaluate("return grid.select({[1, 1], [1, 100001]})")
            .unwrap_err()
            .kind,
        ErrorKind::ResourceLimit,
    );
}

#[test]
fn reactive_programs_observe_changes_in_target_groups_with_same_coverage() {
    let mut book = Workbook::default();
    let input = book.cell(1, 1).unwrap();
    let producer = book.cell(3, 1).unwrap();
    let reader = book.cell(4, 1).unwrap();
    book.set(input, Value::Bool(false)).unwrap();
    book.create_program(
        producer,
        r#"
if grid.cell(1, 1).get() { return grid.select([8, 1], [9, 1]) }
return grid.select({[8, 1], [9, 1]})
"#,
    )
    .unwrap();
    book.set_program_mode(producer, ProgramMode::Reactive)
        .unwrap();
    book.create_program(reader, "return #grid.cell(3, 1).get().objects()")
        .unwrap();
    book.set_program_mode(reader, ProgramMode::Reactive)
        .unwrap();
    assert_eq!(book.get(reader).unwrap(), 1.into());
    book.set(input, Value::Bool(true)).unwrap();
    assert_eq!(book.get(reader).unwrap(), 2.into());
}
