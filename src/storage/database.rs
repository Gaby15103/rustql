use crate::StatementError;
use crate::StorageError;
use crate::RustqlError;
use crate::btree::{LeafNode, set_node_root};
use crate::storage::{decode_catalog, Catalog, Pager, TableEntry, TableSchema, PAGE_SIZE, encode_catalog};

const CATALOG_MAGIC: &[u8; 8] = b"RUSTQL01";
const CATALOG_VERSION: u16 = 1;

pub struct Database {
    pub pager: Pager,
    pub catalog: Catalog,
}

impl Database {
    pub fn open(file_path: &str) -> Result<Self, RustqlError>{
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
            catalog
        })
    }
    pub fn execute(
        &mut self,
        sql: &str,
    ) -> Result<Vec<crate::vm::StatementResult>, crate::RustqlError> {
        crate::execute_sql(self, sql)
    }
    pub fn close(&mut self) -> Result<(), RustqlError> {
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
