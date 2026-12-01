use rustql::storage::Database;
use rustql::vm::{QueryResult, StatementResult};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_TEST_ID: AtomicUsize = AtomicUsize::new(0);

pub struct TestDb {
    db: Option<Database>,
    path: PathBuf,
}

impl TestDb {
    pub fn new(name: &str) -> Self {
        let id = NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rustql_{name}_{}_{}.db",
            std::process::id(),
            id,
        ));

        let _ = std::fs::remove_file(&path);
        let path_string = path.to_string_lossy();

        let db = Database::open(&path_string)
            .expect("failed to open temporary test database");

        Self {
            db: Some(db),
            path,
        }
    }

    pub fn db(&mut self) -> &mut Database {
        self.db
            .as_mut()
            .expect("test database already closed")
    }

    pub fn query(&mut self, sql: &str) -> QueryResult {
        let results = self
            .db()
            .execute(sql)
            .unwrap_or_else(|error| panic!("query failed: {error}"));

        results
            .into_iter()
            .find_map(|result| match result {
                StatementResult::Query(query) => Some(query),
                StatementResult::Command { .. } => None,
            })
            .unwrap_or_else(|| panic!("expected a query result for: {sql}"))
    }

    pub fn finish(mut self) {
        if let Some(mut db) = self.db.take() {
            db.close().expect("failed to close test database");
            drop(db);
        }

        std::fs::remove_file(&self.path)
            .expect("failed to remove temporary test database");
    }
}

impl Drop for TestDb {
    fn drop(&mut self) {
        if let Some(mut db) = self.db.take() {
            let _ = db.close();
            drop(db);
        }

        let _ = std::fs::remove_file(&self.path);
    }
}