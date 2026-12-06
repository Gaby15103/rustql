use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use crate::StatementError;
use crate::StorageError;
use crate::RustqlError;
use crate::btree::{
    set_node_root, InternalNode, LeafNode, NodeType, NODE_TYPE_OFFSET,
    LEAF_NODE_HEADER_SIZE, LEAF_NODE_KEY_SIZE, LEAF_NODE_MAX_CELLS,
};
use crate::storage::{
    decode_catalog_versioned, encode_catalog, Catalog, Pager, TableEntry,
    TableSchema, FORMAT_VERSION, PAGE_SIZE, ROW_SIZE, ROW_SIZE_V1,
};
use crate::storage::journal::CommitOutcome;
use crate::storage::catalog_format::{
    AUTO_INCREMENT_FORMAT_VERSION, LEGACY_FORMAT_VERSION, PREVIOUS_FORMAT_VERSION,
};

const LEGACY_LEAF_CELL_SIZE: usize = LEAF_NODE_KEY_SIZE + ROW_SIZE_V1;
const LEGACY_LEAF_MAX_CELLS: usize =
    (PAGE_SIZE - LEAF_NODE_HEADER_SIZE) / LEGACY_LEAF_CELL_SIZE;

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

        let (format_version, catalog) = if pager.file_length == 0 {
            (FORMAT_VERSION, Catalog::new())
        }else{
            let page = *pager.get_page(0)?.as_ref();

            decode_catalog_versioned(&page).map_err(|error| {
                StorageError::InvalidCatalog(error.message)
            })?
        };

        if pager.num_pages == 0 {
            pager.get_page(0)?;
        }

        pager.dirty_pages.clear();

        let mut database = Self {
            pager,
            catalog,
            transaction: None,
            database_path,
            journal_path,
            recovery_required: false,
        };

        if format_version == LEGACY_FORMAT_VERSION {
            database.migrate_legacy_row_layout()?;
        } else if format_version == PREVIOUS_FORMAT_VERSION
            || format_version == AUTO_INCREMENT_FORMAT_VERSION
        {
            database.migrate_catalog_format()?;
        }

        Ok(database)
    }

    fn migrate_legacy_row_layout(&mut self) -> Result<(), RustqlError> {
        if LEGACY_LEAF_MAX_CELLS > LEAF_NODE_MAX_CELLS {
            return Err(StorageError::InvalidCatalog(
                "new row layout cannot fit the legacy maximum leaf cells".to_owned(),
            )
            .into());
        }

        let tables = self.catalog.names();
        self.begin()?;

        let migration = (|| {
            for table in tables {
                let root_page_num = self
                    .catalog
                    .get(&table)
                    .ok_or_else(|| {
                        StorageError::InvalidCatalog(format!(
                            "missing catalog entry for table '{table}'"
                        ))
                    })?
                    .root_page_num;
                self.repack_legacy_table_leaves(root_page_num)?;
            }

            self.commit()
        })();

        if let Err(error) = migration {
            if self.transaction.is_some() {
                self.rollback()?;
            }
            return Err(error);
        }

        Ok(())
    }

    fn migrate_catalog_format(&mut self) -> Result<(), RustqlError> {
        self.begin()?;
        if let Err(error) = self.commit() {
            if self.transaction.is_some() {
                self.rollback()?;
            }
            return Err(error);
        }
        Ok(())
    }

    fn repack_legacy_table_leaves(
        &mut self,
        root_page_num: usize,
    ) -> Result<(), RustqlError> {
        let mut page_num = root_page_num;
        let mut visited = HashSet::new();
        loop {
            if page_num >= self.pager.num_pages || !visited.insert(page_num) {
                return Err(StorageError::InvalidCatalog(
                    "legacy B-tree internal path is invalid".to_owned(),
                )
                .into());
            }

            let next_page_num = {
                let page = self.pager.get_page(page_num)?;
                match Self::migration_node_type(page.as_ref())? {
                    NodeType::Leaf => break,
                    NodeType::Internal => {
                        InternalNode::new(page.as_mut()).child(0) as usize
                    }
                }
            };
            page_num = next_page_num;
        }

        visited.clear();
        while page_num != 0 {
            if page_num >= self.pager.num_pages || !visited.insert(page_num) {
                return Err(StorageError::InvalidCatalog(
                    "legacy B-tree leaf chain is invalid".to_owned(),
                )
                .into());
            }

            let (next_leaf, cells) = {
                let page = self.pager.get_page(page_num)?;
                if Self::migration_node_type(page.as_ref())? != NodeType::Leaf {
                    return Err(StorageError::InvalidCatalog(
                        "legacy B-tree leaf chain references a non-leaf page".to_owned(),
                    )
                    .into());
                }

                let leaf = LeafNode::new(page.as_mut());
                let cell_count = leaf.num_cells() as usize;
                if cell_count > LEGACY_LEAF_MAX_CELLS {
                    return Err(StorageError::InvalidCatalog(
                        "legacy B-tree leaf contains too many cells".to_owned(),
                    )
                    .into());
                }
                let next_leaf = leaf.next_leaf() as usize;
                let cells = (0..cell_count)
                    .map(|index| {
                        let start =
                            LEAF_NODE_HEADER_SIZE + index * LEGACY_LEAF_CELL_SIZE;
                        page[start..start + LEGACY_LEAF_CELL_SIZE].to_vec()
                    })
                    .collect::<Vec<_>>();
                (next_leaf, cells)
            };

            let page = self.pager.get_page(page_num)?;
            let header = page[..LEAF_NODE_HEADER_SIZE].to_vec();
            page.fill(0);
            page[..LEAF_NODE_HEADER_SIZE].copy_from_slice(&header);

            for (index, cell) in cells.iter().enumerate() {
                let start =
                    LEAF_NODE_HEADER_SIZE + index * (LEAF_NODE_KEY_SIZE + ROW_SIZE);
                page[start..start + LEAF_NODE_KEY_SIZE]
                    .copy_from_slice(&cell[..LEAF_NODE_KEY_SIZE]);
                page[start + LEAF_NODE_KEY_SIZE
                    ..start + LEAF_NODE_KEY_SIZE + ROW_SIZE_V1]
                    .copy_from_slice(&cell[LEAF_NODE_KEY_SIZE..]);
            }

            page_num = next_leaf;
        }

        Ok(())
    }

    fn migration_node_type(page: &[u8]) -> Result<NodeType, RustqlError> {
        match page[NODE_TYPE_OFFSET] {
            value if value == NodeType::Leaf as u8 => Ok(NodeType::Leaf),
            value if value == NodeType::Internal as u8 => Ok(NodeType::Internal),
            _ => Err(StorageError::InvalidCatalog(
                "legacy B-tree contains an invalid node type".to_owned(),
            )
            .into()),
        }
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
