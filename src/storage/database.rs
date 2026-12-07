use crate::RustqlError;
use crate::StatementError;
use crate::StorageError;
use crate::btree::{
    InternalNode, LEAF_NODE_HEADER_SIZE, LEAF_NODE_KEY_SIZE, LEAF_NODE_MAX_CELLS, LeafNode,
    NODE_TYPE_OFFSET, NodeType, set_node_root,
};
use crate::storage::catalog_format::{FORMAT_VERSION};
use crate::storage::journal::CommitOutcome;
use crate::storage::pager::FREE_LIST_OFFSET;
use crate::storage::{
    Catalog, PAGE_SIZE, Pager, ROW_SIZE, ROW_SIZE_V1, TableEntry, TableSchema,
    decode_catalog_versioned, encode_catalog,
};
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{self, Seek, SeekFrom};
use std::path::{Path, PathBuf};


fn append_path_suffix(path: &std::path::Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

fn copy_to_new_file(source: &mut File, destination: &Path) -> Result<(), RustqlError> {
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    let copy_result = (|| {
        source.seek(SeekFrom::Start(0))?;
        io::copy(source, &mut output)?;
        output.sync_all()?;
        Ok::<(), io::Error>(())
    })();

    if let Err(error) = copy_result {
        drop(output);
        match std::fs::remove_file(destination) {
            Ok(()) => return Err(error.into()),
            Err(cleanup_error) => {
                return Err(io::Error::new(
                    cleanup_error.kind(),
                    format!("copy failed: {error}; partial file cleanup failed: {cleanup_error}"),
                )
                .into());
            }
        }
    }

    Ok(())
}

#[derive(Clone)]
pub(crate) struct TransactionSnapshot {
    catalog: Catalog,
    num_pages: usize,
    file_length: usize,
    pages: HashMap<usize, Box<[u8; PAGE_SIZE]>>,
    dirty_pages: HashSet<usize>,
    free_page_head: u32,
}

pub struct Database {
    /// The file-backed page manager.
    pub pager: Pager,
    /// The database catalog and table schemas.
    pub catalog: Catalog,

    pub(crate) transaction: Option<TransactionSnapshot>,
    pub(crate) journal_path: PathBuf,
    pub(crate) recovery_required: bool,
}

impl Database {
    /// Opens a database and recovers any committed journal before use.
    ///
    /// RustQL acquires an exclusive lock on the database file for the
    /// lifetime of this handle. A second process opening the same file fails
    /// with [`StorageError::DatabaseLocked`]. The lock is advisory: tools that
    /// ignore it must not modify the files.
    pub fn open(file_path: &str) -> Result<Self, RustqlError> {
        let mut pager = Pager::open(file_path)?;
        pager.file.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => StorageError::DatabaseLocked {
                path: file_path.to_owned(),
            },
            std::fs::TryLockError::Error(error) => StorageError::Io(error),
        })?;
        let database_path = std::fs::canonicalize(file_path)?;
        let journal_path = append_path_suffix(&database_path, ".journal");
        crate::storage::journal::recover(&journal_path, &mut pager.file)?;
        pager.refresh_file_metadata()?;
        let (format_version, catalog) = if pager.file_length == 0 {
            (FORMAT_VERSION, Catalog::new())
        } else {
            let page = *pager.get_page(0)?.as_ref();

            decode_catalog_versioned(&page)
                .map_err(|error| StorageError::InvalidCatalog(error.message))?
        };

        if pager.num_pages == 0 {
            pager.get_page(0)?;
        }

        pager.free_page_head = if pager.file_length == 0 {
            0
        } else {
            u32::from_le_bytes(
                pager.get_page(0)?[FREE_LIST_OFFSET..PAGE_SIZE]
                .try_into()
                .map_err(|_| {
                    StorageError::InvalidCatalog("free-page metadata is truncated".to_owned())
                })?,
            )
        };
        pager.dirty_pages.clear();

        let mut database = Self {
            pager,
            catalog,
            transaction: None,
            journal_path,
            recovery_required: false,
        };

        Ok(database)
    }
    
    pub fn is_transaction_active(&self) -> bool {
        self.transaction.is_some()
    }

    pub(crate) fn ensure_recovered(&mut self) -> Result<bool, RustqlError> {
        if !self.recovery_required {
            return Ok(false);
        }

        match crate::storage::journal::recover(&self.journal_path, &mut self.pager.file) {
            Ok(true) => {
                self.transaction = None;
                self.recovery_required = false;
                self.pager.refresh_file_metadata()?;
                let free_page_head = {
                    let page = self.pager.get_page(0)?;
                    u32::from_le_bytes(page[FREE_LIST_OFFSET..PAGE_SIZE].try_into().map_err(
                        |_| {
                            StorageError::InvalidCatalog(
                                "free-page metadata is truncated".to_owned(),
                            )
                        },
                    )?)
                };
                self.pager.free_page_head = free_page_head;
                Ok(true)
            }
            Ok(false) => {
                if let Some(snapshot) = self.transaction.take() {
                    self.restore_snapshot(snapshot);
                }
                self.recovery_required = false;
                Ok(false)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Parses and executes one or more RustQL statements.
    ///
    /// Standalone write statements are committed atomically. Use `BEGIN`,
    /// `COMMIT`, and `ROLLBACK` to group multiple statements into one
    /// transaction.
    pub fn execute(
        &mut self,
        sql: &str,
    ) -> Result<Vec<crate::vm::StatementResult>, crate::RustqlError> {
        crate::execute_sql(self, sql)
    }

    pub fn execute_with_params(
        &mut self,
        sql: &str,
        parameters: &[crate::storage::Value],
    ) -> Result<Vec<crate::vm::StatementResult>, crate::RustqlError> {
        crate::execute_sql_with_params(self, sql, parameters)
    }

    /// Rolls back an active transaction and synchronizes the database file.
    pub fn close(&mut self) -> Result<(), RustqlError> {
        self.ensure_recovered()?;

        if self.transaction.is_some() {
            self.rollback()?;
        }

        self.pager.file.sync_all()?;
        Ok(())
    }

    /// Copies the committed database to a new file.
    ///
    /// The destination must not already exist. Backups cannot be taken while
    /// an explicit transaction is active.
    pub fn backup_to(&mut self, backup_path: &str) -> Result<(), RustqlError> {
        self.ensure_recovered()?;
        if self.transaction.is_some() {
            return Err(StatementError::TransactionAlreadyActive.into());
        }

        let destination = Path::new(backup_path);
        if append_path_suffix(destination, ".journal").exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "backup destination journal already exists",
            )
            .into());
        }

        self.pager.file.sync_all()?;
        copy_to_new_file(&mut self.pager.file, destination)?;
        Ok(())
    }

    /// Restores a database from a backup into a new file.
    ///
    /// The destination database and its journal must not already exist.
    pub fn restore_from(backup_path: &str, database_path: &str) -> Result<(), RustqlError> {
        let destination = Path::new(database_path);
        if append_path_suffix(destination, ".journal").exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "destination database journal already exists",
            )
            .into());
        }

        let mut backup = File::open(backup_path)?;
        copy_to_new_file(&mut backup, destination)?;
        Ok(())
    }

    fn snapshot(&self) -> TransactionSnapshot {
        TransactionSnapshot {
            catalog: self.catalog.clone(),
            num_pages: self.pager.num_pages,
            file_length: self.pager.file_length,
            pages: self.pager.pages.clone(),
            dirty_pages: self.pager.dirty_pages.clone(),
            free_page_head: self.pager.free_page_head,
        }
    }

    fn restore_snapshot(&mut self, snapshot: TransactionSnapshot) {
        self.catalog = snapshot.catalog;
        self.pager.num_pages = snapshot.num_pages;
        self.pager.file_length = snapshot.file_length;
        self.pager.pages = snapshot.pages;
        self.pager.dirty_pages = snapshot.dirty_pages;
        self.pager.free_page_head = snapshot.free_page_head;
    }

    pub(crate) fn transaction_savepoint(&self) -> TransactionSnapshot {
        self.snapshot()
    }

    pub(crate) fn restore_savepoint(&mut self, snapshot: TransactionSnapshot) {
        self.restore_snapshot(snapshot);
    }

    /// Starts an explicit transaction.
    ///
    /// Nested transactions are not supported. If the handle is dropped
    /// without committing, its uncommitted in-memory changes are discarded.
    pub fn begin(&mut self) -> Result<(), RustqlError> {
        self.ensure_recovered()?;
        if self.transaction.is_some() {
            return Err(StatementError::TransactionAlreadyActive.into());
        }

        self.transaction = Some(self.snapshot());
        Ok(())
    }

    /// Commits the active transaction through the recovery journal.
    ///
    /// If the journal reports an uncertain outcome, this returns
    /// [`crate::error::TransactionError::CommitOutcomeUnknown`]. The next
    /// database operation attempts recovery; callers should not blindly retry
    /// a non-idempotent write after an uncertain result.
    pub fn commit(&mut self) -> Result<(), RustqlError> {
        if self.transaction.is_none() {
            return Err(StatementError::NoActiveTransaction.into());
        }

        if self.ensure_recovered()? {
            return Ok(());
        }
        if self.transaction.is_none() {
            return Err(crate::error::TransactionError::CommitFailed.into());
        }

        let catalog_page = encode_catalog(&self.catalog)
            .map_err(|error| StorageError::InvalidCatalog(error.message))?;

        self.pager.get_page(0)?.copy_from_slice(&catalog_page);
        let free_page_head = self.pager.free_page_head;
        self.pager.get_page(0)?[FREE_LIST_OFFSET..PAGE_SIZE]
            .copy_from_slice(&free_page_head.to_le_bytes());

        let num_pages = self.pager.num_pages;

        match crate::storage::journal::write_commit(
            &self.journal_path,
            &mut self.pager.file,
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
                Err(crate::error::TransactionError::CommitOutcomeUnknown.into())
            }
            Err(error) => {
                self.recovery_required = true;
                Err(error.into())
            }
        }
    }

    /// Restores the state captured by [`Database::begin`].
    pub fn rollback(&mut self) -> Result<(), RustqlError> {
        self.ensure_recovered()?;
        let snapshot = self
            .transaction
            .take()
            .ok_or(StatementError::NoActiveTransaction)?;

        self.restore_snapshot(snapshot);
        Ok(())
    }

    pub fn transaction<T>(
        &mut self,
        operation: impl FnOnce(&mut Self) -> Result<T, RustqlError>,
    ) -> Result<T, RustqlError> {
        self.begin()?;
        match operation(self) {
            Ok(value) => {
                self.commit()?;
                Ok(value)
            }
            Err(error) => {
                if self.is_transaction_active() && !self.recovery_required {
                    self.rollback()?;
                }
                Err(error)
            }
        }
    }

    /// Returns the names of all catalog tables.
    pub fn table_names(&self) -> Vec<String> {
        self.catalog.names()
    }

    /// Returns a table's catalog entry, matching the name case-insensitively.
    pub fn table(&self, name: &str) -> Option<&TableEntry> {
        self.catalog.get(&name.to_ascii_lowercase())
    }

    pub fn drop_table(&mut self, name: &str) -> bool {
        self.catalog.remove(name).is_some()
    }

    /// Creates a table from a schema.
    ///
    /// This low-level catalog operation does not start or commit a transaction.
    /// Call it inside an active transaction when durable atomicity is needed.
    pub fn create_table(&mut self, schema: TableSchema) -> Result<(), RustqlError> {
        let name = schema.name.to_ascii_lowercase();

        if self.catalog.get(&name).is_some() {
            return Err(StatementError::TableAlreadyExists.into());
        }

        let record_size = schema.record_size().map_err(StorageError::Row)?;

        let max_record_size = crate::storage::ROW_SIZE;
        if record_size > max_record_size {
            return Err(StorageError::RecordTooLarge {
                actual: record_size,
                max: max_record_size,
            }
            .into());
        }

        let root_page_num = self.pager.allocate_page()?;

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
