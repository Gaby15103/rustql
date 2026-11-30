use rustql::{
    execute_sql,
    storage::Database,
    vm::StatementResult,
};

#[test]
fn app_code() -> Result<(), Box<dyn std::error::Error>> {
    let path = "rustql_api_test.db";
    let _ = std::fs::remove_file(path);
    let mut db = Database::open(path)?;

    execute_sql(
        &mut db,
        "CREATE TABLE users (id INT PRIMARY KEY, name TEXT NOT NULL)",
    )?;
    execute_sql(&mut db, "INSERT INTO users VALUES (1, 'Ada')")?;

    let results = execute_sql(&mut db, "SELECT id, name FROM users")?;

    for result in results {
        if let StatementResult::Query(query) = result {
            for row in query.rows {
                println!("{row:?}");
            }
        }
    }

    db.close()?;
    drop(db);
    std::fs::remove_file(path)?;
    Ok(())
}