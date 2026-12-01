mod common;

use common::TestDb;
use rustql::storage::{Database, Value};
use rustql::vm::StatementResult;

fn values(
    database: &mut Database,
    sql: &str,
) -> (Vec<String>, Vec<Vec<Value>>) {
    let results = database.execute(sql).unwrap();

    for result in results {
        if let StatementResult::Query(query) = result {
            let rows = query
                .rows
                .into_iter()
                .map(|row| row.values)
                .collect();

            return (query.columns, rows);
        }
    }

    panic!("SELECT returned no query result")
}

#[test]
fn select_applies_where_order_by_and_limit() {
    let mut db = TestDb::new("select_applies_where_order_by_and_limit");

    db.db().execute(
        "CREATE TABLE items (
            id INT PRIMARY KEY,
            name TEXT,
            score INT
        )",
    )
        .unwrap();

    db.db().execute(
        "INSERT INTO items VALUES
            (1, 'alpha', 20),
            (2, 'bravo', 50),
            (3, 'charlie', 30),
            (4, 'delta', 40)",
    )
        .unwrap();

    let (columns, rows) = values(
        &mut db.db(),
        "SELECT name, score
         FROM items
         WHERE score >= 30
         ORDER BY score DESC
         LIMIT 2",
    );

    assert_eq!(columns, vec!["name", "score"]);
    assert_eq!(
        rows,
        vec![
            vec![Value::Text("bravo".into()), Value::Integer(50)],
            vec![Value::Text("delta".into()), Value::Integer(40)],
        ]
    );
}

#[test]
fn select_supports_aliases() {
    let mut db = TestDb::new("select_supports_aliases");

    db.db().execute(
        "CREATE TABLE items (
            id INT PRIMARY KEY,
            price INT
        )",
    )
        .unwrap();

    db.db().execute(
        "INSERT INTO items VALUES (1, 10), (2, 25)",
    )
        .unwrap();

    let (columns, rows) = values(
        &mut db.db(),
        "SELECT price + 5 AS adjusted
             FROM items
             ORDER BY id ASC",
    );

    assert_eq!(columns, vec!["adjusted"]);
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows,
        vec![
            vec![Value::Integer(15)],
            vec![Value::Integer(30)],
        ]
    );
}

#[test]
fn select_identifiers_are_case_insensitive() {
    let mut db = TestDb::new("select_identifiers_are_case_insensitive");

    db.db().execute(
        "CREATE TABLE Users (
            ID INT PRIMARY KEY,
            Name TEXT
        )",
    )
        .unwrap();

    db.db().execute(
        "INSERT INTO users (ID, NAME) VALUES (1, 'Ada')",
    )
        .unwrap();

    let (columns, rows) = values(
        &mut db.db(),
        "SELECT ID, NAME
         FROM USERS
         WHERE name = 'Ada'",
    );

    assert_eq!(columns, vec!["ID", "NAME"]);
    assert_eq!(
        rows,
        vec![vec![Value::Integer(1), Value::Text("Ada".into())]]
    );
}

#[test]
fn limit_zero_returns_no_rows() {
    let mut db = TestDb::new("limit_zero_returns_no_rows");

    db.db().execute(
        "CREATE TABLE items (
            id INT PRIMARY KEY
        )",
    )
        .unwrap();

    db.db().execute(
        "INSERT INTO items VALUES (1), (2)",
    )
        .unwrap();

    let (_, rows) = values(
        &mut db.db(),
        "SELECT id FROM items LIMIT 0",
    );

    assert!(rows.is_empty());
}

#[test]
fn unsupported_function_is_rejected() {
    let mut db = TestDb::new("unsupported_function_is_rejected");

    db.db().execute(
        "CREATE TABLE items (
            id INT PRIMARY KEY
        )",
    )
        .unwrap();

    db.db().execute("INSERT INTO items VALUES (1)").unwrap();

    let error = db.db().execute("SELECT ABS(id) FROM items").unwrap_err();

    assert!(
        matches!(
            error,
            rustql::RustqlError::Statement(
                rustql::StatementError::UnsupportedExpression
            )
        )
    );
}
#[test]
fn nullable_values_round_trip_and_null_comparisons_follow_contract() {
    let mut test_db = TestDb::new("nullable_value_round_trip");

    test_db
        .db()
        .execute(
            "CREATE TABLE items (
                id INT PRIMARY KEY,
                note TEXT NULL
            )",
        )
        .unwrap();

    test_db
        .db()
        .execute(
            "INSERT INTO items VALUES
                (1, NULL),
                (2, 'hello')",
        )
        .unwrap();

    let result = test_db.query(
        "SELECT note, note = NULL, note != NULL, note < 'z'
         FROM items
         ORDER BY id ASC",
    );

    assert_eq!(
        result.rows.into_iter().map(|row| row.values).collect::<Vec<_>>(),
        vec![
            vec![
                Value::Null,
                Value::Bool(false),
                Value::Bool(false),
                Value::Null,
            ],
            vec![
                Value::Text("hello".into()),
                Value::Bool(false),
                Value::Bool(false),
                Value::Bool(true),
            ],
        ]
    );

    test_db.finish();
}