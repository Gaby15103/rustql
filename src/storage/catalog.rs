use crate::error::CatalogError;
use crate::storage::TableSchema;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalog {
    tables: HashMap<String, TableEntry>,
}

impl Catalog {
    pub fn new() -> Self {
        Self {
            tables: HashMap::new(),
        }
    }

    pub fn get(&self, name: &str) -> Option<&TableEntry> {
        self.tables.get(name)
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut TableEntry> {
        self.tables.get_mut(&name.to_ascii_lowercase())
    }

    pub fn insert(&mut self, name: String, mut entry: TableEntry) -> Result<(), CatalogError> {
        let key = name.to_ascii_lowercase();

        if self.tables.contains_key(&key) {
            return Err(CatalogError::TableAlreadyExists { name: key });
        }

        entry.schema.name = key.clone();
        self.tables.insert(key, entry);

        Ok(())
    }
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.tables.keys().cloned().collect();
        names.sort();
        names
    }

    pub fn remove(&mut self, name: &str) -> Option<TableEntry> {
        self.tables.remove(&name.to_ascii_lowercase())
    }

    pub fn entries(&self) -> impl Iterator<Item = (&String, &TableEntry)> {
        self.tables.iter()
    }
}

impl Default for Catalog {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableEntry {
    pub root_page_num: usize,
    pub schema: TableSchema,
}
