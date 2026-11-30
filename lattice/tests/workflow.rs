use lattice::{ErrorKind, ProgramMode, ProgramStatus, Value, Workbook};

#[test]
fn language_subroutines_classes_links_and_catch_work_in_one_program() {
    let mut book = Workbook::default();
    let program = book.cell(1, 1).unwrap();
    book.create_program(
        program,
        r#"
global = 3
func factorial(n) {
    if n <= 1 { return 1 }
    return n * factorial(n - 1)
}
func readGlobal() { return global }
class Counter {
    private count = 0
    init(start) { this.count = start }
    func next() { return this.count++ }
    func value() { return this.count }
}
class Stepper extends Counter {
    init(start) { super(start) }
    func next() { return super.next() + super.next() }
}
a = new Stepper(factorial(4))
b = a
alias link b
computed = alias.next()
err = ""
try {
    a.count
} catch(e) {
    err = e.type
}
try {
    1 / 0
} catch(e) {
    return computed == 51 and b.value() == 26 and a.value() == 24 and
        err == "PrivateMember" and e.type == "DivisionByZero" and readGlobal() == 3
}
return false
"#,
    )
    .unwrap();
    assert_eq!(book.run(program).unwrap(), Value::Bool(true));
}

#[test]
fn link_follows_rebinding_and_rejects_cycles_without_modification() {
    let mut book = Workbook::default();
    let program = book.cell(1, 1).unwrap();
    book.create_program(
        program,
        r#"
source = 1
alias link source
second link alias
try { alias link second } catch(e) {
    if e.type != "LinkCycle" { return false }
}
source = 4
second = 9
values = [1, 2]
copy = values
copy[0] = second
return source == 9 and alias == 9 and values[0] == 1 and copy[0] == 9
"#,
    )
    .unwrap();
    assert_eq!(book.run(program).unwrap(), Value::Bool(true));
}

#[test]
fn a_diamond_waits_for_upstream_and_retains_last_good_values_on_failure() {
    let mut book = Workbook::default();
    let x = book.cell(1, 1).unwrap();
    let a = book.cell(4, 1).unwrap();
    let b = book.cell(3, 1).unwrap();
    let output = book.cell(2, 1).unwrap();
    book.set(x, 2.into()).unwrap();
    for (cell, source) in [
        (a, "return 12 / grid.cell(1, 1).get()"),
        (b, "return grid.cell(1, 1).get() * 2"),
        (
            output,
            "return grid.cell(4, 1).get() + grid.cell(3, 1).get() + grid.cell(1, 1).get()",
        ),
    ] {
        book.create_program(cell, source).unwrap();
        book.set_program_mode(cell, ProgramMode::Reactive).unwrap();
    }
    assert_eq!(book.get(output).unwrap(), 12.into());
    book.set(x, 3.into()).unwrap();
    assert_eq!(book.get(output).unwrap(), 13.into());
    let events = book.run_events();
    assert_eq!(events.len(), 3);
    assert_eq!(events[2].program, output);
    assert_eq!(events[2].triggers, [x, b, a]);

    book.set(x, 0.into()).unwrap();
    assert_eq!(book.program_status(a).unwrap(), ProgramStatus::Failed);
    assert_eq!(
        book.program_error(a).unwrap().unwrap().kind,
        ErrorKind::DivisionByZero
    );
    assert_eq!(book.get(a).unwrap(), 4.into());
    assert_eq!(book.get(output).unwrap(), 4.into());
    book.set(x, 4.into()).unwrap();
    assert_eq!(book.get(output).unwrap(), 15.into());
}

#[test]
fn reactive_dependency_switch_and_cycle_rollback() {
    let mut book = Workbook::default();
    let flag = book.cell(1, 1).unwrap();
    let left = book.cell(2, 1).unwrap();
    let right = book.cell(3, 1).unwrap();
    let first = book.cell(4, 1).unwrap();
    let second = book.cell(5, 1).unwrap();
    for (cell, value) in [(flag, 0), (left, 12), (right, 22)] {
        book.set(cell, value.into()).unwrap();
    }
    book.create_program(
        first,
        r#"
if grid.cell(1, 1).get() == 0 { return grid.cell(2, 1).get() }
if grid.cell(1, 1).get() == 1 { return grid.cell(3, 1).get() }
return grid.cell(5, 1).get()
"#,
    )
    .unwrap();
    book.create_program(second, "return grid.cell(4, 1).get() * 2")
        .unwrap();
    for cell in [first, second] {
        book.set_program_mode(cell, ProgramMode::Reactive).unwrap();
    }
    book.set(flag, 1.into()).unwrap();
    assert_eq!(book.get(second).unwrap(), 44.into());
    assert_eq!(
        book.program_dependencies(first)
            .unwrap()
            .collect::<Vec<_>>(),
        [flag, right]
    );
    book.set(left, 100.into()).unwrap();
    assert!(book.run_events().is_empty());

    book.set(flag, 2.into()).unwrap();
    assert_eq!(book.run_events().len(), 1);
    assert_eq!(
        book.program_error(first).unwrap().unwrap().kind,
        ErrorKind::DependencyCycle
    );
    assert_eq!(book.get(first).unwrap(), 22.into());
    assert_eq!(book.get(second).unwrap(), 44.into());
    assert_eq!(
        book.program_dependencies(first)
            .unwrap()
            .collect::<Vec<_>>(),
        [flag, right]
    );

    book.set(flag, 0.into()).unwrap();
    assert_eq!(book.get(second).unwrap(), 200.into());
    book.set_program_mode(first, ProgramMode::Manual).unwrap();
    book.set(left, 101.into()).unwrap();
    assert!(book.run_events().is_empty());
    assert_eq!(book.get(second).unwrap(), 200.into());
}

#[test]
fn reactive_programs_commit_through_return_and_manual_batch_writes_trigger_them() {
    let mut book = Workbook::default();
    let target = book.cell(1, 1).unwrap();
    let reactive = book.cell(2, 1).unwrap();
    let manual = book.cell(3, 1).unwrap();
    book.create_program(reactive, "return grid.cell(1, 1).get()")
        .unwrap();
    book.set_program_mode(reactive, ProgramMode::Reactive)
        .unwrap();
    book.create_program(manual, "grid.cell(1, 1).set(8)")
        .unwrap();
    assert_eq!(book.run(manual).unwrap(), Value::Null);
    assert_eq!(book.get(reactive).unwrap(), 8.into());
    book.replace_program_source(reactive, "grid.cell(1, 1).set(7)\nreturn 7")
        .unwrap();
    assert_eq!(
        book.run(reactive).unwrap_err().kind,
        ErrorKind::ReactiveWrite
    );
    assert_eq!(book.get(target).unwrap(), 8.into());
    assert_eq!(book.get(reactive).unwrap(), 8.into());
}

#[test]
fn removing_a_program_releases_its_cell_and_refreshes_dependents() {
    let mut book = Workbook::default();
    let input = book.cell(1, 1).unwrap();
    let removed = book.cell(2, 1).unwrap();
    let downstream = book.cell(3, 1).unwrap();
    book.set(input, Value::from(4)).unwrap();
    book.create_program(removed, "return grid.cell(1, 1).get()")
        .unwrap();
    book.set_program_mode(removed, ProgramMode::Reactive)
        .unwrap();
    book.create_program(downstream, "return grid.cell(2, 1).get()")
        .unwrap();
    book.set_program_mode(downstream, ProgramMode::Reactive)
        .unwrap();
    assert_eq!(book.get(downstream).unwrap(), Value::from(4));

    book.clear_program(removed).unwrap();
    assert_eq!(book.program_dependents(input).unwrap().count(), 0);
    assert_eq!(book.get(removed).unwrap(), Value::Null);
    assert_eq!(book.get(downstream).unwrap(), Value::Null);
    book.set(removed, Value::from(9)).unwrap();
    assert_eq!(book.get(downstream).unwrap(), Value::from(9));
}

#[test]
fn manual_programs_edit_cell_properties_and_commit_together() {
    let mut book = Workbook::default();
    let input = book.cell(1, 1).unwrap();
    let target = book.cell(2, 1).unwrap();
    let editor = book.cell(3, 1).unwrap();
    book.set(input, 5.into()).unwrap();
    let edit = r##"
        target = grid.cell(2, 1)
        target.setType("program")
        target.setFillColor("#FFD966")
        target.setTextColor("#203040")
        target.setSource("return grid.cell(1, 1).get() * 2")
        target.setMode("reactive")
        colors = target.fillColor() == "#FFD966" and target.textColor() == "#203040"
        program = target.type() == "program" and target.status() == "pending"
        return colors and program and target.mode() == "reactive" and target.source() != null
    "##;
    book.create_program(editor, edit).unwrap();
    assert_eq!(book.run(editor).unwrap(), Value::Bool(true));
    assert_eq!(book.get(target).unwrap(), 10.into());
    book.set(input, 6.into()).unwrap();
    assert_eq!(book.get(target).unwrap(), 12.into());

    book.replace_program_source(
        editor,
        r##"
        target = grid.cell(2, 1)
        target.setTextColor(null)
        target.setMode("manual")
        target.setType("number")
        target.set(99)
        return 1 / 0
    "##,
    )
    .unwrap();
    assert_eq!(
        book.run(editor).unwrap_err().kind,
        ErrorKind::DivisionByZero
    );
    assert_eq!(book.program_mode(target).unwrap(), ProgramMode::Reactive);
    book.set(input, 7.into()).unwrap();
    assert_eq!(book.get(target).unwrap(), 14.into());

    book.replace_program_source(
        editor,
        r##"
        target = grid.cell(2, 1)
        color = target.textColor()
        target.setTextColor(null)
        target.setType("string")
        return color == "#203040" and target.source() == null and target.get() == "14"
    "##,
    )
    .unwrap();
    assert_eq!(book.run(editor).unwrap(), Value::Bool(true));
    assert_eq!(book.get(target).unwrap(), Value::Text("14".into()));
    assert!(book.program_source(target).is_err());
    assert_eq!(book.program_dependents(input).unwrap().count(), 0);
}

#[test]
fn reactive_programs_cannot_write_cell_properties() {
    let mut book = Workbook::default();
    let program = book.cell(1, 1).unwrap();
    book.create_program(program, r##"grid.self().setFillColor("#000000")"##)
        .unwrap();
    assert_eq!(
        book.set_program_mode(program, ProgramMode::Reactive)
            .unwrap_err()
            .kind,
        ErrorKind::ReactiveWrite
    );
}

#[test]
fn batch_writes_recalculate_once_and_mark_manual_dependents_pending() {
    let mut book = Workbook::default();
    let x = book.cell(1, 1).unwrap();
    let y = book.cell(2, 1).unwrap();
    let auto = book.cell(3, 1).unwrap();
    let manual = book.cell(4, 1).unwrap();
    book.set_many([(x, 10.into()), (y, 20.into())]).unwrap();
    book.create_program(auto, "return grid.cell(1,1).get() + grid.cell(2,1).get()")
        .unwrap();
    book.set_program_mode(auto, ProgramMode::Reactive).unwrap();
    book.create_program(manual, "return grid.cell(3,1).get() * 2")
        .unwrap();
    assert_eq!(book.run(manual).unwrap(), 60.into());
    assert_eq!(
        book.set_many([(x, 0.into()), (auto, 0.into())])
            .unwrap_err()
            .kind,
        ErrorKind::ProtectedProgram
    );
    assert_eq!(book.get(x).unwrap(), 10.into());
    book.set_many([(x, 30.into()), (y, 21.into())]).unwrap();
    assert_eq!(book.run_events().len(), 1);
    assert_eq!(book.run_events()[0].triggers, [x, y]);
    assert_eq!(book.program_status(manual).unwrap(), ProgramStatus::Pending);
    assert_eq!(book.get(manual).unwrap(), 60.into());
    assert_eq!(book.run(manual).unwrap(), 102.into());
}

#[test]
fn a_manual_failure_becomes_pending_when_the_failed_read_changes() {
    let mut book = Workbook::default();
    let input = book.cell(1, 1).unwrap();
    let output = book.cell(2, 1).unwrap();
    book.set(input, 0.into()).unwrap();
    book.create_program(output, "return 12 / grid.cell(1,1).get()")
        .unwrap();
    assert_eq!(
        book.run(output).unwrap_err().kind,
        ErrorKind::DivisionByZero
    );
    book.set(input, 3.into()).unwrap();
    assert_eq!(book.program_status(output).unwrap(), ProgramStatus::Pending);
    assert!(book.run_events().is_empty());
    assert_eq!(book.get(output).unwrap(), Value::Null);
    assert_eq!(book.run(output).unwrap(), 4.into());
}

#[test]
fn wave_budget_keeps_300_and_10000_programs_queued_until_resumed() {
    use lattice::{CancellationToken, ScheduleState};
    for count in [300, 10_000] {
        let mut book = Workbook::default();
        let input = book.cell(1, 1).unwrap();
        book.set(input, 0.into()).unwrap();
        for x in 2..=count + 1 {
            let program = book.cell(x, 1).unwrap();
            book.create_program(program, "return grid.cell(1,1).get() + 1")
                .unwrap();
            book.set_program_mode(program, ProgramMode::Reactive)
                .unwrap();
        }
        let token = CancellationToken::default();
        book.pause_schedule();
        book.set(input, 1.into()).unwrap();
        book.set_many_deferred([(input, 2.into())]).unwrap();
        assert_eq!(book.queued_programs(), count as usize);
        assert_eq!(
            book.run_schedule_wave(256, &token).state,
            ScheduleState::Paused
        );
        assert!(book.run_events().is_empty());

        book.resume_schedule();
        let last = book.cell(count + 1, 1).unwrap();
        let wave = book.run_schedule_wave(64, &token);
        assert_eq!(wave.state, ScheduleState::BudgetExhausted);
        assert!((1..=64).contains(&wave.attempts));
        assert_eq!(wave.remaining + wave.attempts, count as usize);
        assert_eq!(book.program_status(last).unwrap(), ProgramStatus::Queued);
        assert!(book.program_error(last).unwrap().is_none());
        assert_eq!(book.get(last).unwrap(), 1.into());
        let first_attempts = wave.attempts;
        let mut visited = book
            .run_events()
            .iter()
            .map(|event| event.program.x())
            .collect::<Vec<_>>();
        while book.queued_programs() != 0 {
            let wave = book.run_schedule_wave(256, &token);
            assert!((1..=256).contains(&wave.attempts));
            visited.extend(book.run_events().iter().map(|event| {
                assert!(event.error.is_none());
                event.program.x()
            }));
        }
        assert!(first_attempts > 0);
        assert_eq!(visited, (2..=count + 1).collect::<Vec<_>>());
        assert_eq!(book.get(last).unwrap(), 3.into());
    }
}

#[test]
fn cancellation_preserves_result_and_other_work_can_resume() {
    use lattice::{CancellationToken, ScheduleState};
    let mut book = Workbook::default();
    let a = book.cell(1, 1).unwrap();
    let b = book.cell(2, 1).unwrap();
    let c = book.cell(3, 1).unwrap();
    book.set(a, 1.into()).unwrap();
    for cell in [b, c] {
        book.create_program(cell, "return grid.cell(1,1).get()")
            .unwrap();
        book.set_program_mode(cell, ProgramMode::Reactive).unwrap();
    }
    book.set_many_deferred([(a, 2.into())]).unwrap();
    let interrupted = CancellationToken::default();
    interrupted.cancel();
    assert_eq!(
        book.run_schedule_wave(256, &interrupted).state,
        ScheduleState::Cancelled
    );
    assert_eq!(book.queued_programs(), 2);
    assert!(book.cancel_queued(b).unwrap());
    assert_eq!(book.program_status(b).unwrap(), ProgramStatus::Cancelled);
    assert!(book.run_events()[0].cancelled);
    assert!(book.program_error(b).unwrap().is_none());
    assert_eq!(book.get(b).unwrap(), 1.into());
    assert_eq!(
        book.drain_schedule(&CancellationToken::default()).state,
        ScheduleState::Drained
    );
    assert_eq!(book.get(c).unwrap(), 2.into());
    book.set(a, 3.into()).unwrap();
    assert_eq!(book.get(b).unwrap(), 3.into());
}

#[test]
fn branching_program_waits_for_new_upstream_before_publishing() {
    use lattice::{CancellationToken, ScheduleState};
    let mut book = Workbook::default();
    let flag = book.cell(1, 1).unwrap();
    let branch = book.cell(2, 1).unwrap();
    let upstream = book.cell(3, 1).unwrap();
    let unrelated = book.cell(4, 1).unwrap();
    book.set(flag, 0.into()).unwrap();
    for (cell, source) in [
        (
            branch,
            "if grid.cell(1,1).get() == 0 { return 100 }; return 12 / grid.cell(3,1).get()",
        ),
        (upstream, "return grid.cell(1,1).get() * 3"),
        (unrelated, "return 1 / (1 - grid.cell(1,1).get())"),
    ] {
        book.create_program(cell, source).unwrap();
        book.set_program_mode(cell, ProgramMode::Reactive).unwrap();
    }
    book.set_many_deferred([(flag, 1.into())]).unwrap();
    let token = CancellationToken::default();
    let wave = book.run_schedule_wave(1, &token);
    assert_eq!(wave.state, ScheduleState::BudgetExhausted);
    assert!(book.run_events().is_empty());
    assert_eq!(book.get(branch).unwrap(), 100.into());
    assert_eq!(
        book.run_schedule_wave(1, &token).state,
        ScheduleState::BudgetExhausted
    );
    assert_eq!(book.run_events()[0].program, upstream);
    assert_eq!(book.drain_schedule(&token).state, ScheduleState::Drained);
    assert_eq!(book.get(branch).unwrap(), 4.into());
    assert_eq!(
        book.program_status(unrelated).unwrap(),
        ProgramStatus::Failed
    );
    assert_eq!(book.get(unrelated).unwrap(), 1.into());
}

#[test]
fn removing_or_switching_queued_program_does_not_leave_a_stale_task() {
    use lattice::{CancellationToken, ScheduleState};
    let mut book = Workbook::default();
    let input = book.cell(1, 1).unwrap();
    let removed = book.cell(2, 1).unwrap();
    let manual = book.cell(3, 1).unwrap();
    for cell in [removed, manual] {
        book.create_program(cell, "return grid.cell(1,1).get()")
            .unwrap();
        book.set_program_mode(cell, ProgramMode::Reactive).unwrap();
    }
    book.pause_schedule();
    book.set(input, 3.into()).unwrap();
    book.clear_program(removed).unwrap();
    book.set_program_mode(manual, ProgramMode::Manual).unwrap();
    assert_eq!(book.queued_programs(), 0);
    assert_eq!(book.program_status(manual).unwrap(), ProgramStatus::Pending);
    book.resume_schedule();
    assert_eq!(
        book.drain_schedule(&CancellationToken::default()).state,
        ScheduleState::Drained
    );
    assert_eq!(book.run(manual).unwrap(), 3.into());
}

#[test]
fn switching_to_auto_while_paused_queues_initial_execution() {
    use lattice::{CancellationToken, ScheduleState};
    let mut book = Workbook::default();
    let cell = book.cell(1, 1).unwrap();
    book.create_program(cell, "return 42").unwrap();
    book.pause_schedule();
    book.set_program_mode(cell, ProgramMode::Reactive).unwrap();
    assert_eq!(book.program_status(cell).unwrap(), ProgramStatus::Queued);
    assert_eq!(book.get(cell).unwrap(), Value::Null);
    book.resume_schedule();
    assert_eq!(
        book.drain_schedule(&CancellationToken::default()).state,
        ScheduleState::Drained
    );
    assert_eq!(book.get(cell).unwrap(), 42.into());
}
