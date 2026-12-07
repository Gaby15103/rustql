mod common;

use rustql::storage::Database;
use rustql::vm::StatementResult;

fn query_rows(database: &mut Database, sql: &str) -> Vec<rustql::storage::Row> {
    for result in database.execute(sql).unwrap() {
        if let StatementResult::Query(query) = result {
            return query.rows;
        }
    }

    Vec::new()
}

fn test_path(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let path = std::env::temp_dir().join(format!(
        "rustql_{name}_{}_{}.db",
        std::process::id(),
        std::thread::current().name().unwrap_or("test")
    ));
    let journal = std::path::PathBuf::from(format!("{}.journal", path.display()));

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&journal);

    (path, journal)
}

#[test]
fn rollback_restores_insert() {
    let (path, journal) = test_path("rollback_insert");

    {
        let mut db = Database::open(path.to_str().unwrap()).unwrap();
        db.execute("CREATE TABLE items (id INT PRIMARY KEY, name TEXT)")
            .unwrap();
        db.execute("BEGIN").unwrap();
        db.execute("INSERT INTO items VALUES (1, 'temporary')")
            .unwrap();
        db.execute("ROLLBACK").unwrap();
        db.close().unwrap();
    }

    {
        let mut db = Database::open(path.to_str().unwrap()).unwrap();
        assert!(query_rows(&mut db, "SELECT id, name FROM items").is_empty());
        db.close().unwrap();
    }

    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(journal);
}

#[test]
fn commit_survives_reopen() {
    let (path, journal) = test_path("commit_reopen");

    {
        let mut db = Database::open(path.to_str().unwrap()).unwrap();
        db.execute("CREATE TABLE items (id INT PRIMARY KEY, name TEXT)")
            .unwrap();
        db.execute("BEGIN").unwrap();
        db.execute("INSERT INTO items VALUES (1, 'committed')")
            .unwrap();
        db.execute("COMMIT").unwrap();
        db.close().unwrap();
    }

    {
        let mut db = Database::open(path.to_str().unwrap()).unwrap();
        let rows = query_rows(&mut db, "SELECT id, name FROM items");
        assert_eq!(rows.len(), 1);
        db.close().unwrap();
    }

    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(journal);
}

#[test]
fn failed_statement_is_atomic() {
    let (path, journal) = test_path("failed_statement");

    {
        let mut db = Database::open(path.to_str().unwrap()).unwrap();
        db.execute("CREATE TABLE items (id INT PRIMARY KEY, name TEXT)")
            .unwrap();
        db.execute("INSERT INTO items VALUES (1, 'Ada')")
            .unwrap();

        assert!(db
            .execute("INSERT INTO items VALUES (1, 'duplicate')")
            .is_err());

        assert_eq!(
            query_rows(&mut db, "SELECT id, name FROM items").len(),
            1
        );

        db.close().unwrap();
    }

    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(journal);
}

#[test]
fn incomplete_journal_is_ignored() {
    let (path, journal) = test_path("incomplete_journal");

    std::fs::write(&journal, b"incomplete commit").unwrap();

    {
        let mut db = Database::open(path.to_str().unwrap()).unwrap();
        db.execute("CREATE TABLE items (id INT PRIMARY KEY)")
            .unwrap();
        db.close().unwrap();
    }

    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(journal);
}

#[test]
fn standalone_insert_is_committed_after_execute() {
    let (path, journal) = test_path("standalone_insert");

    {
        let mut db = Database::open(path.to_str().unwrap()).unwrap();
        db.execute("CREATE TABLE items (id INT PRIMARY KEY, name TEXT)")
            .unwrap();
        db.execute("INSERT INTO items VALUES (1, 'committed')")
            .unwrap();
        db.close().unwrap();
    }

    {
        let mut db = Database::open(path.to_str().unwrap()).unwrap();
        assert_eq!(
            query_rows(&mut db, "SELECT id, name FROM items").len(),
            1
        );
    }
}
#[test]
fn close_discards_open_explicit_transaction() {
    let (path, journal) = test_path("close_active_transaction");

    {
        let mut db = Database::open(path.to_str().unwrap()).unwrap();
        db.execute("CREATE TABLE items (id INT PRIMARY KEY)")
            .unwrap();
        db.execute("BEGIN").unwrap();
        db.execute("INSERT INTO items VALUES (1)").unwrap();
        db.close().unwrap();
    }

    {
        let mut db = Database::open(path.to_str().unwrap()).unwrap();
        assert!(query_rows(&mut db, "SELECT id FROM items").is_empty());
    }
}
#[test]
fn committed_journal_replays_to_database() {
    let (path, journal) = test_path("journal_recovery");

    {
        let mut db = Database::open(path.to_str().unwrap()).unwrap();
        db.execute("CREATE TABLE items (id INT PRIMARY KEY)")
            .unwrap();
        db.execute("BEGIN").unwrap();
        db.execute("INSERT INTO items VALUES (1)").unwrap();
        db.execute("COMMIT").unwrap();
        drop(db);
    }

    {
        let mut recovered = Database::open(path.to_str().unwrap()).unwrap();
        assert_eq!(
            query_rows(&mut recovered, "SELECT id FROM items").len(),
            1
        );
    }

    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(journal);
}

#[test]
fn failed_statement_can_be_rolled_back_with_its_explicit_transaction() {
    let (path, journal) = test_path("explicit_transaction_error_rollback");

    {
        let mut db = Database::open(path.to_str().unwrap()).unwrap();
        db.execute("CREATE TABLE items (id INT PRIMARY KEY)")
            .unwrap();
        db.execute("INSERT INTO items VALUES (1)").unwrap();
        db.execute("BEGIN").unwrap();
        db.execute("INSERT INTO items VALUES (2)").unwrap();
        assert!(db.execute("INSERT INTO items VALUES (1)").is_err());
        assert!(db.is_transaction_active());
        db.execute("ROLLBACK").unwrap();
        assert_eq!(query_rows(&mut db, "SELECT id FROM items").len(), 1);
        db.close().unwrap();
    }

    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(journal);
}