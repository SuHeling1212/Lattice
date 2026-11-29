use crate::{Error, ErrorKind, Result, Workbook};
use std::collections::BTreeMap;

pub type SheetId = u32;

pub struct Sheet {
    name: String,
    pub grid: Workbook,
}

impl Sheet {
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// A file-level workbook. Each sheet owns an independent calculation graph.
#[derive(Default)]
pub struct Document {
    pub(crate) sheets: BTreeMap<SheetId, Sheet>,
}

impl Document {
    pub fn create_sheet(&mut self, name: impl Into<String>) -> Result<SheetId> {
        let id = self
            .sheets
            .last_key_value()
            .map_or(Some(1), |(id, _)| id.checked_add(1))
            .ok_or_else(|| Error::new(ErrorKind::ResourceLimit, "sheet IDs exhausted"))?;
        self.insert_sheet(id, name.into(), Workbook::default())?;
        Ok(id)
    }

    pub fn sheet(&self, id: SheetId) -> Option<&Sheet> {
        self.sheets.get(&id)
    }

    pub fn sheet_mut(&mut self, id: SheetId) -> Option<&mut Sheet> {
        self.sheets.get_mut(&id)
    }

    pub fn sheets(&self) -> impl Iterator<Item = (SheetId, &Sheet)> {
        self.sheets.iter().map(|(&id, sheet)| (id, sheet))
    }

    pub(crate) fn insert_sheet(&mut self, id: SheetId, name: String, grid: Workbook) -> Result<()> {
        if id == 0 || name.trim().is_empty() || name.len() > 256 || self.sheets.contains_key(&id) {
            return Err(Error::new(ErrorKind::TypeError, "invalid sheet ID or name"));
        }
        self.sheets.insert(id, Sheet { name, grid });
        Ok(())
    }
}
