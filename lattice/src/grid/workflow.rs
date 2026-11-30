use super::{
    Cell, CellEdit, Execution, PendingContent, ProgramStatus, Workbook, WorkflowEffects,
    MAX_SELECTION,
};
use crate::{clock::Deadline, language, Error, ErrorKind, Result, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgramMode {
    #[default]
    Manual,
    Reactive,
}

impl ProgramMode {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Reactive => "reactive",
        }
    }
}

#[derive(Default)]
struct WorkflowChanges {
    values: Vec<Cell>,
    initialize_reactive: Vec<Cell>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunEvent {
    pub program: Cell,
    pub triggers: Vec<Cell>,
    pub changed: bool,
    pub error: Option<Error>,
    pub cancelled: bool,
}

pub(super) const MAX_WAVE_RUNS: usize = 256;
const WAVE_TARGET_MS: u64 = 50;
const MAX_DRAIN_WAVES: usize = 512;

#[derive(Clone, Default)]
pub struct CancellationToken(Arc<AtomicBool>);

impl CancellationToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScheduleState {
    Drained,
    BudgetExhausted,
    Paused,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScheduleWave {
    pub state: ScheduleState,
    pub attempts: usize,
    pub remaining: usize,
}

#[derive(Clone, Default)]
pub(super) struct Schedule {
    pending: BTreeMap<Cell, Queued>,
    paused: bool,
}

impl Schedule {
    pub(super) fn remove_sheet(&mut self, sheet: u32) {
        self.pending.retain(|cell, _| cell.sheet() != sheet);
    }

    pub(super) fn is_queued(&self, cell: Cell) -> bool {
        self.pending.contains_key(&cell)
    }
}

#[derive(Clone, Default)]
struct Queued {
    causes: BTreeSet<Cell>,
    waiting_on: BTreeSet<Cell>,
}

pub(crate) struct RunAttempt {
    result: Result<Value>,
    edits: BTreeMap<Cell, CellEdit>,
    reads: BTreeSet<Cell>,
    selection: super::Selection,
}

impl Workbook {
    pub fn program_mode(&self, cell: Cell) -> Result<ProgramMode> {
        Ok(self.program(cell)?.mode)
    }

    pub fn program_dependencies(&self, cell: Cell) -> Result<impl Iterator<Item = Cell> + '_> {
        Ok(self.program(cell)?.reads.iter().copied())
    }

    pub fn program_dependents(&self, cell: Cell) -> Result<impl Iterator<Item = Cell> + '_> {
        self.check_cell(cell)?;
        Ok(self.watchers.get(&cell).into_iter().flatten().copied())
    }

    pub fn program_error(&self, cell: Cell) -> Result<Option<&Error>> {
        Ok(self.program(cell)?.error.as_ref())
    }

    pub fn program_triggers(&self, cell: Cell) -> Result<&[Cell]> {
        Ok(&self.program(cell)?.triggers)
    }

    pub(crate) fn clear_run_events(&mut self) {
        self.events.clear();
    }

    pub fn run_events(&self) -> &[RunEvent] {
        &self.events
    }

    pub fn set_program_mode(&mut self, cell: Cell, mode: ProgramMode) -> Result<()> {
        let program = self.program(cell)?;
        program.check_inactive()?;
        let previous = program.mode;
        self.events.clear();
        if previous == mode {
            return Ok(());
        }
        self.schedule.pending.remove(&cell);
        self.mark_dirty(cell);
        self.unwatch(cell);
        let program = self.programs.get_mut(&cell).expect("validated Program");
        program.change_mode(mode);
        if mode == ProgramMode::Reactive {
            if self.schedule.paused {
                self.schedule.pending.entry(cell).or_default();
                program.status = ProgramStatus::Queued;
            } else {
                self.run(cell)?;
            }
        } else {
            if program.status == ProgramStatus::Queued {
                program.status = ProgramStatus::Pending;
            }
            self.watch(cell);
        }
        Ok(())
    }

    pub fn run(&mut self, cell: Cell) -> Result<Value> {
        let program = self.program(cell)?;
        program.check_inactive()?;
        if program.mode == ProgramMode::Reactive
            && self.queued_upstream(&program.reads, cell).is_some()
        {
            return Err(Error::new(
                ErrorKind::InvalidProgramState,
                "Program is waiting for queued dependencies",
            ));
        }
        let reactive = program.mode == ProgramMode::Reactive;
        self.events.clear();
        let mut queued = self.schedule.pending.remove(&cell).unwrap_or_default();
        let attempt = self.evaluate_program(cell, None)?;
        if reactive {
            if let Some(upstream) = self.queued_upstream(&attempt.reads, cell) {
                queued.waiting_on.insert(upstream);
                self.schedule.pending.insert(cell, queued);
                self.programs.get_mut(&cell).expect("queued Program").status =
                    ProgramStatus::Queued;
                return Err(Error::new(
                    ErrorKind::InvalidProgramState,
                    "Program is waiting for queued dependencies",
                ));
            }
        }
        let (output, changed) =
            self.finish_run(cell, queued.causes.into_iter().collect(), attempt)?;
        self.schedule_wave(changed);
        Ok(output)
    }

    pub(crate) fn evaluate_program(
        &self,
        cell: Cell,
        effects: Option<&dyn WorkflowEffects>,
    ) -> Result<RunAttempt> {
        self.evaluate_with_cancellation(cell, effects, None)
    }

    pub(crate) fn evaluate_with_cancellation(
        &self,
        cell: Cell,
        effects: Option<&dyn WorkflowEffects>,
        cancellation: Option<&CancellationToken>,
    ) -> Result<RunAttempt> {
        let program = self.program(cell)?;
        let reactive = program.mode == ProgramMode::Reactive;
        let mut execution = Execution {
            workbook: self,
            owner: cell,
            edits: BTreeMap::new(),
            reads: BTreeSet::new(),
            selection: program.selection.clone(),
            reactive,
            effects: if reactive { None } else { effects },
            cancellation,
        };
        let result = language::execute(&program.code, &mut execution);
        Ok(RunAttempt {
            result,
            edits: execution.edits,
            reads: execution.reads,
            selection: execution.selection,
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn mark_host_run(&mut self, cell: Cell, status: ProgramStatus) {
        if let Some(program) = self.programs.get_mut(&cell) {
            program.status = status;
            program.error = None;
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn commit_host_run(
        &mut self,
        cell: Cell,
        snapshot: &Self,
        mut attempt: RunAttempt,
    ) -> Result<Value> {
        if attempt.result.is_ok() {
            let value_changed = |target: &Cell| {
                self.get_ref(*target) != snapshot.get_ref(*target)
                    || self.programs.contains_key(target) != snapshot.programs.contains_key(target)
            };
            let conflicts = attempt.reads.iter().any(value_changed)
                || attempt.edits.iter().any(|(target, edit)| {
                    let color_changed = edit.colors.is_some()
                        && self.cell_colors(*target) != snapshot.cell_colors(*target);
                    let content_changed = edit.content.is_some()
                        && (value_changed(target)
                            || self
                                .programs
                                .get(target)
                                .zip(snapshot.programs.get(target))
                                .is_some_and(|(current, old)| !current.unchanged_from(old)));
                    color_changed || content_changed
                });
            if conflicts {
                attempt.result = Err(Error::new(
                    ErrorKind::WorkflowConflict,
                    "a cell read or written by this run changed while it was executing",
                ));
            }
        }
        self.events.clear();
        let (output, changed) = self.finish_run(cell, Vec::new(), attempt)?;
        self.schedule_wave(changed);
        Ok(output)
    }

    fn finish_run(
        &mut self,
        cell: Cell,
        triggers: Vec<Cell>,
        attempt: RunAttempt,
    ) -> Result<(Value, WorkflowChanges)> {
        let RunAttempt {
            result,
            edits,
            mut reads,
            selection,
        } = attempt;
        let reactive = self.program(cell)?.mode == ProgramMode::Reactive;
        let result = result.and_then(|value| {
            if reactive {
                if let Some(route) = self.cycle_from(cell, &reads) {
                    return Err(Error::new(
                        ErrorKind::DependencyCycle,
                        format!("reactive dependency cycle: {}", coordinate_path(route)),
                    ));
                }
            }
            Ok(value)
        });
        self.unwatch(cell);
        self.mark_dirty(cell);
        match result {
            Ok(value) => {
                let mut changed = WorkflowChanges::default();
                for (target, edit) in edits {
                    if let Some(colors) = edit.colors {
                        self.store_cell_colors(target, colors);
                    }
                    match edit.content {
                        Some(PendingContent::Value(entry)) => {
                            if self.get_ref(target) != &entry || self.programs.contains_key(&target)
                            {
                                changed.values.push(target);
                            }
                            if self.programs.contains_key(&target) {
                                self.unwatch(target);
                                self.schedule.pending.remove(&target);
                                self.programs.remove(&target);
                            }
                            self.insert(target, entry);
                        }
                        Some(PendingContent::Program(mut program)) => {
                            self.mark_dirty(target);
                            let existed = self.programs.contains_key(&target);
                            if !existed || self.get_ref(target) != &program.result {
                                changed.values.push(target);
                            }
                            if existed {
                                self.unwatch(target);
                            }
                            if edit.initialize_reactive {
                                changed.initialize_reactive.push(target);
                            } else if program.mode == ProgramMode::Manual {
                                self.schedule.pending.remove(&target);
                            }
                            if self.schedule.pending.contains_key(&target) {
                                program.status = ProgramStatus::Queued;
                            } else if program.status == ProgramStatus::Queued {
                                program.status = ProgramStatus::Pending;
                            }
                            self.values.remove(&target);
                            self.programs.insert(target, *program);
                            self.watch(target);
                        }
                        None => {}
                    }
                }
                let program = self.programs.get_mut(&cell).expect("validated Program");
                let output_changed = program.result != value;
                program.result = value.clone();
                program.has_result = true;
                program.selection = selection;
                program.status = ProgramStatus::Idle;
                program.error = None;
                program.triggers.clone_from(&triggers);
                program.reads = reads;
                program.retry_reads.clear();
                if output_changed {
                    changed.values.push(cell);
                }
                self.watch(cell);
                self.events.push(RunEvent {
                    program: cell,
                    triggers,
                    changed: output_changed,
                    error: None,
                    cancelled: false,
                });
                Ok((value, changed))
            }
            Err(error) => {
                reads.remove(&cell);
                let program = self.programs.get_mut(&cell).expect("validated Program");
                program.status = ProgramStatus::Failed;
                program.error = Some(error.clone());
                program.triggers.clone_from(&triggers);
                program.retry_reads = reads;
                self.watch(cell);
                self.events.push(RunEvent {
                    program: cell,
                    triggers,
                    changed: false,
                    error: Some(error.clone()),
                    cancelled: false,
                });
                Err(error)
            }
        }
    }

    pub(super) fn cycle_from(&self, cell: Cell, reads: &BTreeSet<Cell>) -> Option<Vec<Cell>> {
        let mut stack = reads
            .iter()
            .copied()
            .map(|input| (input, cell))
            .collect::<Vec<_>>();
        let mut parents = BTreeMap::new();
        while let Some((input, parent)) = stack.pop() {
            if input == cell {
                let mut route = vec![cell, parent];
                while *route.last()? != cell {
                    route.push(*parents.get(route.last()?)?);
                }
                route.reverse();
                return Some(route);
            }
            if parents.contains_key(&input) {
                continue;
            }
            parents.insert(input, parent);
            if let Some(program) = self
                .programs
                .get(&input)
                .filter(|p| p.mode == ProgramMode::Reactive)
            {
                stack.extend(program.reads.iter().copied().map(|next| (next, input)));
            }
        }
        None
    }

    /// Removes the program and its subscriptions, keeping the cell's formatting.
    pub fn clear_program(&mut self, cell: Cell) -> Result<()> {
        self.program(cell)?;
        self.replace_with_value(cell, Value::Null)
    }

    pub(crate) fn replace_with_value(&mut self, cell: Cell, value: Value) -> Result<()> {
        self.check_cell(cell)?;
        if let Some(program) = self.programs.get(&cell) {
            program.check_inactive()?;
            self.events.clear();
            self.unwatch(cell);
            self.schedule.pending.remove(&cell);
            self.programs.remove(&cell);
            self.insert(cell, value);
            self.schedule(vec![cell]);
            Ok(())
        } else {
            self.set(cell, value)
        }
    }

    pub(super) fn unwatch(&mut self, cell: Cell) {
        let program = &self.programs[&cell];
        for dependency in program.reads.union(&program.retry_reads) {
            if let Some(watchers) = self.watchers.get_mut(dependency) {
                watchers.remove(&cell);
                if watchers.is_empty() {
                    self.watchers.remove(dependency);
                }
            }
        }
    }

    pub(super) fn watch(&mut self, cell: Cell) {
        let program = &self.programs[&cell];
        for dependency in program.reads.union(&program.retry_reads) {
            if *dependency != cell {
                self.watchers.entry(*dependency).or_default().insert(cell);
            }
        }
    }

    pub(super) fn enqueue(&mut self, changed: Vec<Cell>) {
        for source in changed {
            for &target in self.watchers.get(&source).into_iter().flatten() {
                let program = self.programs.get_mut(&target).expect("indexed Program");
                if program.mode == ProgramMode::Reactive {
                    self.schedule
                        .pending
                        .entry(target)
                        .or_default()
                        .causes
                        .insert(source);
                    program.status = ProgramStatus::Queued;
                } else if !matches!(
                    program.status,
                    ProgramStatus::Running | ProgramStatus::Waiting
                ) {
                    program.status = ProgramStatus::Pending;
                    if let Some(dirty) = &self.dirty {
                        dirty.borrow_mut().insert(target);
                    }
                }
            }
        }
    }

    pub(super) fn schedule(&mut self, changed: Vec<Cell>) {
        self.schedule_wave(WorkflowChanges {
            values: changed,
            ..WorkflowChanges::default()
        });
    }

    pub(super) fn initialize_copies(&mut self, programs: Vec<(Cell, super::Program)>) {
        let mut changes = WorkflowChanges::default();
        for (cell, program) in programs {
            if program.mode == ProgramMode::Reactive {
                changes.initialize_reactive.push(cell);
            }
            self.programs.insert(cell, program);
            self.mark_dirty(cell);
        }
        self.schedule_wave(changes);
    }

    fn enqueue_changes(&mut self, changes: WorkflowChanges) {
        for cell in changes.initialize_reactive {
            self.schedule.pending.entry(cell).or_default();
            self.programs
                .get_mut(&cell)
                .expect("initialized Program")
                .status = ProgramStatus::Queued;
        }
        self.enqueue(changes.values);
    }

    fn schedule_wave(&mut self, changes: WorkflowChanges) {
        self.enqueue_changes(changes);
        self.advance_schedule(MAX_WAVE_RUNS, None);
    }

    pub fn queued_programs(&self) -> usize {
        self.schedule.pending.len()
    }

    pub fn schedule_paused(&self) -> bool {
        self.schedule.paused
    }

    pub fn pause_schedule(&mut self) {
        self.schedule.paused = true;
    }

    pub fn resume_schedule(&mut self) {
        self.schedule.paused = false;
    }

    /// Discard one queued run. Its result and dependency subscriptions remain available.
    pub fn cancel_queued(&mut self, cell: Cell) -> Result<bool> {
        self.check_cell(cell)?;
        self.events.clear();
        if let Some(task) = self.schedule.pending.remove(&cell) {
            self.record_cancelled(cell, task);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn run_schedule_wave(
        &mut self,
        max_attempts: usize,
        cancellation: &CancellationToken,
    ) -> ScheduleWave {
        self.events.clear();
        self.advance_schedule(max_attempts, Some(cancellation))
    }

    /// Drain up to 512 waves. An exhausted drain leaves its queue intact.
    pub fn drain_schedule(&mut self, cancellation: &CancellationToken) -> ScheduleWave {
        let mut attempts: usize = 0;
        for _ in 0..MAX_DRAIN_WAVES {
            let wave = self.run_schedule_wave(MAX_WAVE_RUNS, cancellation);
            attempts = attempts.saturating_add(wave.attempts);
            if wave.state != ScheduleState::BudgetExhausted {
                return ScheduleWave { attempts, ..wave };
            }
        }
        ScheduleWave {
            state: ScheduleState::BudgetExhausted,
            attempts,
            remaining: self.queued_programs(),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn cancel_active_run(&mut self, cell: Cell) {
        self.events.clear();
        self.record_cancelled(cell, Queued::default());
    }

    fn record_cancelled(&mut self, cell: Cell, task: Queued) {
        self.mark_dirty(cell);
        let program = self.programs.get_mut(&cell).expect("cancelled Program");
        program.status = ProgramStatus::Cancelled;
        program.error = None;
        let triggers: Vec<_> = task.causes.into_iter().collect();
        program.triggers.clone_from(&triggers);
        self.events.push(RunEvent {
            program: cell,
            triggers,
            changed: false,
            error: None,
            cancelled: true,
        });
    }

    pub(super) fn advance_schedule(
        &mut self,
        max_attempts: usize,
        cancellation: Option<&CancellationToken>,
    ) -> ScheduleWave {
        let deadline = Deadline::after_ms(WAVE_TARGET_MS);
        let mut attempts = 0;
        let cancelled = || cancellation.is_some_and(CancellationToken::is_cancelled);
        let state = loop {
            if self.schedule.pending.is_empty() {
                break ScheduleState::Drained;
            }
            if cancelled() {
                break ScheduleState::Cancelled;
            }
            if self.schedule.paused {
                break ScheduleState::Paused;
            }
            if attempts >= max_attempts.min(MAX_WAVE_RUNS) || (attempts != 0 && deadline.expired())
            {
                break ScheduleState::BudgetExhausted;
            }
            let mut first_ready = None;
            let candidate = self.schedule.pending.iter().find_map(|(&cell, task)| {
                if self
                    .queued_upstream(&self.programs[&cell].reads, cell)
                    .is_some()
                {
                    return None;
                }
                first_ready.get_or_insert(cell);
                task.waiting_on
                    .iter()
                    .all(|dependency| !self.schedule.pending.contains_key(dependency))
                    .then_some(cell)
            });
            let next = candidate
                .or(first_ready)
                .expect("committed automatic graph is acyclic");
            let mut task = self
                .schedule
                .pending
                .remove(&next)
                .expect("selected scheduled Program");
            self.programs
                .get_mut(&next)
                .expect("scheduled Program")
                .status = ProgramStatus::Running;
            attempts += 1;
            let attempt = self
                .evaluate_with_cancellation(next, None, cancellation)
                .expect("scheduled Program");
            if cancelled()
                || attempt
                    .result
                    .as_ref()
                    .is_err_and(|e| e.kind == ErrorKind::Cancelled)
            {
                self.record_cancelled(next, task);
                break ScheduleState::Cancelled;
            }
            // A newly read source may still be dirty even though the old graph
            // said this Program was ready. Retry after that queued source settles.
            // If speculative waits form a cycle, one committed-ready task is
            // allowed to complete under the normal graph cycle check.
            if candidate.is_some() {
                if let Some(upstream) = self.queued_upstream(&attempt.reads, next) {
                    task.waiting_on.insert(upstream);
                    self.schedule.pending.insert(next, task);
                    self.programs
                        .get_mut(&next)
                        .expect("deferred Program")
                        .status = ProgramStatus::Queued;
                    continue;
                }
            }
            if let Ok((_, changes)) =
                self.finish_run(next, task.causes.into_iter().collect(), attempt)
            {
                self.enqueue_changes(changes);
            }
        };
        ScheduleWave {
            state,
            attempts,
            remaining: self.queued_programs(),
        }
    }

    fn queued_upstream(&self, reads: &BTreeSet<Cell>, owner: Cell) -> Option<Cell> {
        let mut stack: Vec<_> = reads.iter().copied().collect();
        let mut visited = BTreeSet::from([owner]);
        while let Some(cell) = stack.pop() {
            if !visited.insert(cell) {
                continue;
            }
            if self.schedule.pending.contains_key(&cell) {
                return Some(cell);
            }
            if let Some(program) = self
                .programs
                .get(&cell)
                .filter(|p| p.mode == ProgramMode::Reactive)
            {
                stack.extend(program.reads.iter().copied());
            }
        }
        None
    }
}

pub(super) fn record_read(reads: &mut BTreeSet<Cell>, cell: Cell) -> Result<()> {
    if reads.len() >= MAX_SELECTION && !reads.contains(&cell) {
        return Err(Error::new(
            ErrorKind::ResourceLimit,
            "too many distinct cell reads in one Program run",
        ));
    }
    reads.insert(cell);
    Ok(())
}

fn coordinate_path(route: Vec<Cell>) -> String {
    route
        .into_iter()
        .map(|c| format!("sheet {} ({}, {})", c.sheet(), c.x(), c.y()))
        .collect::<Vec<_>>()
        .join(" → ")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct CancelOnInput(CancellationToken);

    impl WorkflowEffects for CancelOnInput {
        fn input(&self) -> Value {
            self.0.cancel();
            Value::Null
        }

        fn wait(&self, _: Cell) -> Result<Value> {
            unreachable!("test does not wait")
        }

        fn http(&self, _: &str, _: Option<&str>) -> Result<Value> {
            unreachable!("test does not call HTTP")
        }
    }

    #[test]
    fn evaluator_cancels_in_flight_without_committing_staged_edits() {
        let mut book = Workbook::default();
        let owner = book.cell(1, 1).unwrap();
        let target = book.cell(2, 1).unwrap();
        book.create_program(
            owner,
            "grid.cell(2,1).set(99); try { workflow.input(); return 1 } catch(e) { return 2 }",
        )
        .unwrap();
        let token = CancellationToken::default();
        let effects = CancelOnInput(token.clone());
        let attempt = book
            .evaluate_with_cancellation(owner, Some(&effects), Some(&token))
            .unwrap();
        assert_eq!(attempt.result.unwrap_err().kind, ErrorKind::Cancelled);
        assert!(attempt.edits.contains_key(&target));
        assert_eq!(book.get(target).unwrap(), Value::Null);
    }
}
