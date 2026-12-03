use std::collections::HashSet;
use std::path::PathBuf;
use crate::StatementError;
use crate::StorageError;
use crate::RustqlError;
use crate::btree::{LeafNode, set_node_root};
use crate::storage::{decode_catalog, Catalog, Pager, TableEntry, TableSchema, PAGE_SIZE, encode_catalog};
use crate::storage::journal::CommitOutcome;
use std::collections::HashMap;

const CATALOG_MAGIC: &[u8; 8] = b"RUSTQL01";
const CATALOG_VERSION: u16 = 1;

#[derive(Clone)]
pub(crate) struct TransactionSnapshot {
    catalog: Catalog,
    num_pages: usize,
    file_length: usize,
    pages: HashMap<usize, Box<[u8; PAGE_SIZE]>>,
    dirty_pages: HashSet<usize>
}

pub struct Database {
    pub pager: Pager,
    pub catalog: Catalog,

    pub(crate) transaction: Option<TransactionSnapshot>,
    pub(crate) database_path: PathBuf,
    pub(crate) journal_path: PathBuf,

    pub(crate) recovery_required: bool,
}

impl Database {
    pub fn open(file_path: &str) -> Result<Self, RustqlError>{

        let database_path = PathBuf::from(file_path);
        let journal_path = PathBuf::from(format!("{file_path}.journal"));

        crate::storage::journal::recover(&journal_path, &database_path)?;

        let mut pager = Pager::open(file_path)?;

        let catalog = if pager.file_length == 0 {
            Catalog::new()
        }else{
            let page = *pager.get_page(0)?.as_ref();

            decode_catalog(&page).map_err(|error| {
                StorageError::InvalidCatalog(error.message)
            })?
        };

        if pager.num_pages == 0 {
            pager.get_page(0)?;
        }

        pager.dirty_pages.clear();

        Ok(Self {
            pager,
            catalog,
            transaction: None,
            database_path,
            journal_path,
            recovery_required: false,
        })
    }

    pub fn is_transaction_active(&self) -> bool {
        self.transaction.is_some()
    }

    pub(crate) fn ensure_recovered(&mut self) -> Result<(), RustqlError> {
        if !self.recovery_required {
            return Ok(());
        }

        match crate::storage::journal::recover(
            &self.journal_path,
            &self.database_path,
        ) {
            Ok(true) => {
                self.transaction = None;
                self.recovery_required = false;
                Ok(())
            }
            Ok(false) => {
                if let Some(snapshot) = self.transaction.take() {
                    self.restore_snapshot(snapshot);
                }
                self.recovery_required = false;
                Ok(())
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn execute(
        &mut self,
        sql: &str,
    ) -> Result<Vec<crate::vm::StatementResult>, crate::RustqlError> {
        crate::execute_sql(self, sql)
    }

    pub fn close(&mut self) -> Result<(), RustqlError> {
        self.ensure_recovered()?;

        if self.transaction.is_some() {
            self.rollback()?;
        }

        self.pager.file.sync_all()?;
        Ok(())
    }

    fn snapshot(&self) -> TransactionSnapshot {
        TransactionSnapshot {
            catalog: self.catalog.clone(),
            num_pages: self.pager.num_pages,
            file_length: self.pager.file_length,
            pages: self.pager.pages.clone(),
            dirty_pages: self.pager.dirty_pages.clone(),
        }
    }

    fn restore_snapshot(&mut self, snapshot: TransactionSnapshot) {
        self.catalog = snapshot.catalog;
        self.pager.num_pages = snapshot.num_pages;
        self.pager.file_length = snapshot.file_length;
        self.pager.pages = snapshot.pages;
        self.pager.dirty_pages = snapshot.dirty_pages;
    }

    pub(crate) fn transaction_savepoint(&self) -> TransactionSnapshot {
        self.snapshot()
    }

    pub(crate) fn restore_savepoint(&mut self, snapshot: TransactionSnapshot) {
        self.restore_snapshot(snapshot);
    }

    pub fn begin(&mut self) -> Result<(), RustqlError> {
        if self.transaction.is_some() {
            return Err(StatementError::TransactionAlreadyActive.into());
        }

        self.transaction = Some(self.snapshot());
        Ok(())
    }

    pub fn commit(&mut self) -> Result<(), RustqlError> {
        if self.transaction.is_none() {
            return Err(StatementError::NoActiveTransaction.into());
        }

        self.ensure_recovered()?;

        let catalog_page = encode_catalog(&self.catalog)
            .map_err(|error| StorageError::InvalidCatalog(error.message))?;

        self.pager.get_page(0)?.copy_from_slice(&catalog_page);

        let num_pages = self.pager.num_pages;

        match crate::storage::journal::write_commit(
            &self.journal_path,
            &self.database_path,
            num_pages,
            &self.pager.pages,
            &self.pager.dirty_pages,
        ) {
            Ok(CommitOutcome::Committed) => {
                self.pager.dirty_pages.clear();
                self.recovery_required = false;
                self.transaction = None;
                Ok(())
            }
            Ok(CommitOutcome::RecoveryRequired) => {
                self.recovery_required = true;
                Ok(())
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn rollback(&mut self) -> Result<(), RustqlError> {
        let snapshot = self.transaction.take().ok_or(
            StatementError::NoActiveTransaction,
        )?;

        self.restore_snapshot(snapshot);
        Ok(())
    }

    pub fn table_names(&self) -> Vec<String> {
        self.catalog.names()
    }

    pub fn table(&self, name: &str) -> Option<&TableEntry> {
        self.catalog.get(&name.to_ascii_lowercase())
    }

    pub fn drop_table(&mut self, name: &str) -> bool {
        self.catalog.remove(name).is_some()
    }


    pub fn create_table(&mut self, schema: TableSchema) -> Result<(), RustqlError> {
        let name = schema.name.to_ascii_lowercase();

        if self.catalog.get(&name).is_some() {
            return Err(StatementError::TableAlreadyExists.into());
        }

        let record_size = schema
            .record_size()
            .map_err(StorageError::Row)?;

        let max_record_size = crate::storage::ROW_SIZE;
        if record_size > max_record_size {
            return Err(StorageError::RecordTooLarge {
                actual: record_size,
                max: max_record_size,
            }
                .into());
        }

        let root_page_num = self.pager.get_unused_page_num()?;

        {
            let page = self.pager.get_page(root_page_num)?;
            LeafNode::new(page.as_mut()).initialize();
            set_node_root(page.as_mut(), true);
        }

        let schema = TableSchema {
            name: name.clone(),
            ..schema
        };

        self.catalog
            .insert(
                name,
                TableEntry {
                    root_page_num,
                    schema,
                },
            )
            .map_err(StorageError::Catalog)?;

        Ok(())
    }
}
