use crate::{Cell, Error, ErrorKind, Range, Result, Workbook};
use std::collections::{BTreeMap, VecDeque};

pub type SheetId = u32;

#[derive(Clone)]
pub struct Sheet {
    name: String,
}

impl Sheet {
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// A workbook with stable sheet IDs and one graph for the entire document.
pub struct Document {
    pub(crate) grid: Workbook,
    sheets: BTreeMap<SheetId, Sheet>,
    order: Vec<SheetId>,
    pub(crate) high_water: SheetId,
    pub(crate) revision: u64,
    undo: VecDeque<Checkpoint>,
    redo: VecDeque<Checkpoint>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) saved: std::cell::RefCell<Option<crate::persistence::SavePoint>>,
}

impl Default for Document {
    fn default() -> Self {
        let mut grid = Workbook::default();
        grid.sheets.clear();
        grid.dirty = Some(Default::default());
        Self {
            grid,
            sheets: BTreeMap::new(),
            order: Vec::new(),
            high_water: 0,
            revision: 0,
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            #[cfg(not(target_arch = "wasm32"))]
            saved: Default::default(),
        }
    }
}

pub(crate) struct Checkpoint {
    grid: Workbook,
    sheets: BTreeMap<SheetId, Sheet>,
    order: Vec<SheetId>,
    sheet: SheetId,
    opposite_sheet: SheetId,
    weight: usize,
}

fn push_history(history: &mut VecDeque<Checkpoint>, checkpoint: Checkpoint) {
    const MAX_ENTRIES: usize = 32;
    const MAX_CELL_ENTRIES: usize = 250_000;
    let mut weight = checkpoint.weight + history.iter().map(|item| item.weight).sum::<usize>();
    while !history.is_empty() && (history.len() >= MAX_ENTRIES || weight > MAX_CELL_ENTRIES) {
        weight -= history.pop_front().expect("nonempty history").weight;
    }
    history.push_back(checkpoint);
}

impl Document {
    pub(crate) fn checkpoint(&self, sheet: SheetId) -> Checkpoint {
        Checkpoint {
            grid: self.grid.history_snapshot(),
            sheets: self.sheets.clone(),
            order: self.order.clone(),
            sheet,
            opposite_sheet: sheet,
            weight: self.grid.history_weight() + self.sheets.len(),
        }
    }

    pub(crate) fn remember(&mut self, mut checkpoint: Checkpoint, sheet: SheetId) {
        checkpoint.opposite_sheet = sheet;
        push_history(&mut self.undo, checkpoint);
        self.redo.clear();
    }

    pub(crate) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(crate) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub(crate) fn restore_history(&mut self, redo: bool) -> Option<SheetId> {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let checkpoint = from.pop_back()?;
        let current = Checkpoint {
            grid: self.grid.history_snapshot(),
            sheets: std::mem::replace(&mut self.sheets, checkpoint.sheets),
            order: std::mem::replace(&mut self.order, checkpoint.order),
            sheet: checkpoint.opposite_sheet,
            opposite_sheet: checkpoint.sheet,
            weight: self.grid.history_weight() + self.grid.sheets.len(),
        };
        self.grid.restore_history(checkpoint.grid);
        push_history(to, current);
        Some(checkpoint.sheet)
    }

    pub(crate) fn from_single(mut grid: Workbook, name: String) -> Self {
        grid.dirty = Some(Default::default());
        let id = grid.scope;
        Self {
            grid,
            sheets: BTreeMap::from([(id, Sheet { name })]),
            order: vec![id],
            high_water: id,
            ..Self::default()
        }
    }

    pub(crate) fn change_revision(&mut self) -> u64 {
        self.revision = self.revision.saturating_add(1);
        self.revision
    }

    pub fn create_sheet(&mut self, name: impl Into<String>) -> Result<SheetId> {
        let id = self
            .high_water
            .checked_add(1)
            .ok_or_else(|| Error::new(ErrorKind::ResourceLimit, "sheet IDs exhausted"))?;
        self.insert_sheet(id, name.into())?;
        Ok(id)
    }

    pub fn sheet(&self, id: SheetId) -> Option<&Sheet> {
        self.sheets.get(&id)
    }

    pub fn sheets(&self) -> impl Iterator<Item = (SheetId, &Sheet)> {
        self.order.iter().map(|id| (*id, &self.sheets[id]))
    }

    pub fn grid(&self) -> &Workbook {
        &self.grid
    }

    pub fn grid_mut(&mut self) -> &mut Workbook {
        &mut self.grid
    }

    pub fn rename_sheet(&mut self, id: SheetId, name: impl Into<String>) -> Result<()> {
        let name = name.into();
        Self::validate_name(&name)?;
        self.sheets.get_mut(&id).ok_or_else(Self::missing)?.name = name;
        Ok(())
    }

    pub fn move_sheet(&mut self, id: SheetId, index: usize) -> Result<()> {
        let old = self
            .order
            .iter()
            .position(|item| *item == id)
            .ok_or_else(Self::missing)?;
        if index >= self.order.len() {
            return Err(Error::new(
                ErrorKind::InvalidCoordinate,
                "sheet index is out of bounds",
            ));
        }
        self.order.remove(old);
        self.order.insert(index, id);
        Ok(())
    }

    pub fn delete_sheet(&mut self, id: SheetId) -> Result<()> {
        self.sheets.remove(&id).ok_or_else(Self::missing)?;
        self.order.retain(|item| *item != id);
        self.grid.remove_sheet(id);
        if self.grid.scope == id {
            self.grid.scope = self.order.first().copied().unwrap_or(1);
        }
        Ok(())
    }

    pub fn copy_sheet(&mut self, source: SheetId, name: impl Into<String>) -> Result<SheetId> {
        self.sheet(source).ok_or_else(Self::missing)?;
        let id = self.create_sheet(name)?;
        if let Err(error) = self.grid.copy_sheet(source, id) {
            self.delete_sheet(id)?;
            return Err(error);
        }
        Ok(id)
    }

    pub fn move_values(&mut self, range: Range, destination: Cell) -> Result<()> {
        self.grid.move_values(range, destination)
    }

    pub(crate) fn insert_sheet(&mut self, id: SheetId, name: String) -> Result<()> {
        Self::validate_name(&name)?;
        if id == 0 || self.sheets.contains_key(&id) {
            return Err(Error::new(
                ErrorKind::TypeError,
                "invalid or duplicate sheet ID",
            ));
        }
        if self.sheets.is_empty() {
            self.grid.scope = id;
        }
        self.sheets.insert(id, Sheet { name });
        self.grid.sheets.insert(id);
        self.order.push(id);
        self.high_water = self.high_water.max(id);
        Ok(())
    }

    pub(crate) fn validate_name(name: &str) -> Result<()> {
        if name.trim().is_empty() || name.len() > 256 {
            return Err(Error::new(ErrorKind::TypeError, "invalid worksheet name"));
        }
        Ok(())
    }

    fn missing() -> Error {
        Error::new(ErrorKind::InvalidCoordinate, "worksheet does not exist")
    }
}
