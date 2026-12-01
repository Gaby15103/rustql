use std::path::{PathBuf, Path};
use crate::StatementError;
use crate::StorageError;
use crate::RustqlError;
use crate::btree::{LeafNode, set_node_root};
use crate::storage::{decode_catalog, Catalog, Pager, TableEntry, TableSchema, PAGE_SIZE, encode_catalog};

const CATALOG_MAGIC: &[u8; 8] = b"RUSTQL01";
const CATALOG_VERSION: u16 = 1;

#[derive(Clone)]
pub(crate) struct TransactionSnapshot {
    catalog: Catalog,
    num_pages: usize,
    file_length: usize,
    pages: Vec<Option<Box<[u8; PAGE_SIZE]>>>,
}

pub struct Database {
    pub pager: Pager,
    pub catalog: Catalog,

    transaction: Option<TransactionSnapshot>,
    database_path: PathBuf,
    journal_path: PathBuf,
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
            pager.get_page(0);
        }

        Ok(Self {
            pager,
            catalog,
            transaction: None,
            database_path: PathBuf::from(file_path),
            journal_path
        })
    }
    pub fn execute(
        &mut self,
        sql: &str,
    ) -> Result<Vec<crate::vm::StatementResult>, crate::RustqlError> {
        crate::execute_sql(self, sql)
    }

    pub fn close(&mut self) -> Result<(), RustqlError> {
        if self.transaction.is_some() {
            self.rollback()?;
        }

        let page = encode_catalog(&self.catalog)
            .map_err(|error| StorageError::InvalidCatalog(error.message))?;

        self.pager.get_page(0)?.copy_from_slice(&page);

        for page_num in 0..self.pager.num_pages {
            if self.pager.pages[page_num].is_some() {
                self.pager.flush(page_num, PAGE_SIZE)?;
            }
        }

        self.pager.file.sync_all()?;
        Ok(())
    }

    fn snapshot(&self) -> TransactionSnapshot {
        let mut pages = vec![None; crate::storage::TABLE_MAX_PAGES];

        for (page_num, page) in self.pager.pages.iter().enumerate() {
            pages[page_num] = page.clone();
        }

        TransactionSnapshot {
            catalog: self.catalog.clone(),
            num_pages: self.pager.num_pages,
            file_length: self.pager.file_length,
            pages,
        }
    }

    fn restore_snapshot(&mut self, snapshot: TransactionSnapshot) {
        self.catalog = snapshot.catalog;
        self.pager.num_pages = snapshot.num_pages;
        self.pager.file_length = snapshot.file_length;
        self.pager.pages = snapshot.pages;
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

        let catalog_page = encode_catalog(&self.catalog)
            .map_err(|error| StorageError::InvalidCatalog(error.message))?;

        self.pager.get_page(0)?.copy_from_slice(&catalog_page);

        let num_pages = self.pager.num_pages;

        for page_num in 0..num_pages {
            self.pager.get_page(page_num)?;
        }

        crate::storage::journal::write_commit(
            &self.journal_path,
            &self.database_path,
            num_pages,
            &self.pager.pages
        )?;

        self.transaction = None;
        Ok(())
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
