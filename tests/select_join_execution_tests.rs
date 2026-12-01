mod common;
use common::TestDb;
use rustql::storage::{Database, Value};
use rustql::vm::StatementResult;

#[test]
fn order_by_qualified_join_column() {
    let mut db = TestDb::new("select_where_order_limit");

    db.db().execute(
        "CREATE TABLE teams (
            id INT PRIMARY KEY,
            name TEXT
        )",
    )
        .unwrap();

    db.db().execute(
        "CREATE TABLE users (
            id INT PRIMARY KEY,
            team_id INT,
            name TEXT
        )",
    )
        .unwrap();

    db.db().execute(
        "INSERT INTO teams VALUES
            (1, 'Blue'),
            (2, 'Red')",
    )
        .unwrap();

    db.db().execute(
        "INSERT INTO users VALUES
            (1, 1, 'Ada'),
            (2, 2, 'Grace')",
    )
        .unwrap();

    let results = db.db()
        .execute(
            "SELECT users.name
             FROM users
             JOIN teams ON users.team_id = teams.id
             ORDER BY id ASC
             LIMIT 1",
        )
        .unwrap();

    let StatementResult::Query(query) = &results[0] else {
        panic!("expected query result");
    };

    assert_eq!(
        query.rows[0].values,
        vec![Value::Text("Ada".into())]
    );
}