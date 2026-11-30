use rustql::{storage::Database, storage::Value};

#[cfg(test)]
fn app_code() -> Result<(), Box<dyn std::error::Error>> {
    let mut db = Database::open("rustql.db")?;

    db.execute("CREATE TABLE users (id INT PRIMARY KEY, name TEXT NOT NULL)")?;
    db.execute("INSERT INTO users VALUES (1, 'Ada')")?;

    let result = db.query("SELECT id, name FROM users")?;

    for row in result.rows {
        println!("{row:?}");
    }

    Ok(())
}