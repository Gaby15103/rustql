mod common;

use common::TestDb;
use rustql::storage::{Database, Value};
use rustql::vm::StatementResult;

fn values(database: &mut Database, sql: &str) -> (Vec<String>, Vec<Vec<Value>>) {
    let results = database.execute(sql).unwrap();

    for result in results {
        if let StatementResult::Query(query) = result {
            let rows = query.rows.into_iter().map(|row| row.values).collect();

            return (query.columns, rows);
        }
    }

    panic!("SELECT returned no query result")
}

#[test]
fn select_applies_where_order_by_and_limit() {
    let mut db = TestDb::new("select_applies_where_order_by_and_limit");

    db.db()
        .execute(
            "CREATE TABLE items (
            id INT PRIMARY KEY,
            name TEXT,
            score INT
        )",
        )
        .unwrap();

    db.db()
        .execute(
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
fn simple_limited_select_applies_filter_before_limit() {
    let mut db = TestDb::new("simple_limited_select");
    db.db()
        .execute("CREATE TABLE items (id INT PRIMARY KEY)")
        .unwrap();
    db.db()
        .execute("INSERT INTO items VALUES (1), (2), (3)")
        .unwrap();

    let (_, rows) = values(&mut db.db(), "SELECT id FROM items WHERE id >= 2 LIMIT 1");

    assert_eq!(rows.len(), 1);
    assert!(matches!(rows[0][0], Value::Integer(value) if value >= 2));
}

#[test]
fn limited_primary_key_equality_reads_the_matching_row() {
    let mut db = TestDb::new("primary_key_equality_lookup");
    db.db()
        .execute("CREATE TABLE items (id INT PRIMARY KEY, label TEXT)")
        .unwrap();
    db.db()
        .execute("INSERT INTO items VALUES (1, 'one'), (2, 'two'), (3, 'three')")
        .unwrap();

    let (_, rows) = values(
        &mut db.db(),
        "SELECT label FROM items WHERE id = 2 AND label = 'two' LIMIT 1",
    );
    assert_eq!(rows, vec![vec![Value::Text("two".to_owned())]]);

    let (_, missing) = values(
        &mut db.db(),
        "SELECT label FROM items WHERE id = 99 LIMIT 1",
    );
    assert!(missing.is_empty());
}

#[test]
fn select_supports_aliases() {
    let mut db = TestDb::new("select_supports_aliases");

    db.db()
        .execute(
            "CREATE TABLE items (
            id INT PRIMARY KEY,
            price INT
        )",
        )
        .unwrap();

    db.db()
        .execute("INSERT INTO items VALUES (1, 10), (2, 25)")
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
        vec![vec![Value::Integer(15)], vec![Value::Integer(30)],]
    );
}

#[test]
fn select_identifiers_are_case_insensitive() {
    let mut db = TestDb::new("select_identifiers_are_case_insensitive");

    db.db()
        .execute(
            "CREATE TABLE Users (
            ID INT PRIMARY KEY,
            Name TEXT
        )",
        )
        .unwrap();

    db.db()
        .execute("INSERT INTO users (ID, NAME) VALUES (1, 'Ada')")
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

    db.db()
        .execute(
            "CREATE TABLE items (
            id INT PRIMARY KEY
        )",
        )
        .unwrap();

    db.db()
        .execute("INSERT INTO items VALUES (1), (2)")
        .unwrap();

    let (_, rows) = values(&mut db.db(), "SELECT id FROM items LIMIT 0");

    assert!(rows.is_empty());
}

#[test]
fn unsupported_function_is_rejected() {
    let mut db = TestDb::new("unsupported_function_is_rejected");

    db.db()
        .execute(
            "CREATE TABLE items (
            id INT PRIMARY KEY
        )",
        )
        .unwrap();

    db.db().execute("INSERT INTO items VALUES (1)").unwrap();

    let error = db.db().execute("SELECT ABS(id) FROM items").unwrap_err();

    assert!(matches!(
        error,
        rustql::RustqlError::Statement(
            rustql::StatementError::UnknownScalarFunction(name)
        ) if name == "ABS"
    ));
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
        result
            .rows
            .into_iter()
            .map(|row| row.values)
            .collect::<Vec<_>>(),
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

#[test]
fn aggregates_grouping_having_and_like_work_together() {
    let mut db = TestDb::new("aggregates_grouping_having_like");
    db.db()
        .execute(
            "CREATE TABLE scores (
                id INT PRIMARY KEY,
                team TEXT NOT NULL
            )",
        )
        .unwrap();
    db.db()
        .execute(
            "INSERT INTO scores VALUES
                (1, 'blue'),
                (2, 'blue'),
                (3, 'red')",
        )
        .unwrap();

    let query = db.query(
        "SELECT team, COUNT(*) AS members, SUM(id), AVG(id), MIN(id), MAX(id)
         FROM scores
         WHERE team LIKE 'bl%'
         GROUP BY team
         HAVING COUNT(*) > 1
         ORDER BY team",
    );
    assert_eq!(
        query
            .rows
            .into_iter()
            .map(|row| row.values)
            .collect::<Vec<_>>(),
        vec![vec![
            Value::Text("blue".into()),
            Value::Integer(2),
            Value::Integer(3),
            Value::Integer(1),
            Value::Integer(1),
            Value::Integer(2),
        ]]
    );

    let not_like = db.query(
        "SELECT id FROM scores
         WHERE team NOT LIKE 'bl%' AND id > 2",
    );
    assert_eq!(not_like.rows[0].values, vec![Value::Integer(3)],);
}

#[test]
fn count_star_returns_zero_for_empty_input() {
    let mut db = TestDb::new("count_star_empty_input");
    db.db()
        .execute("CREATE TABLE items (id INT PRIMARY KEY)")
        .unwrap();
    let query = db.query("SELECT COUNT(*) FROM items");
    assert_eq!(query.rows[0].values, vec![Value::Integer(0)]);
}

#[test]
fn auto_increment_primary_key_generates_persistent_non_reused_ids() {
    let mut db = TestDb::new("auto_increment_primary_key");
    db.db()
        .execute(
            "CREATE TABLE users (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                email VARCHAR NOT NULL
            )",
        )
        .unwrap();
    db.db()
        .execute("INSERT INTO users (email) VALUES ('a@example.test'), ('b@example.test')")
        .unwrap();
    db.db().execute("DELETE FROM users WHERE id = 2").unwrap();
    db.db()
        .execute("INSERT INTO users (email) VALUES ('c@example.test')")
        .unwrap();

    let query = db.query("SELECT id, email FROM users ORDER BY id");
    assert_eq!(
        query
            .rows
            .into_iter()
            .map(|row| row.values)
            .collect::<Vec<_>>(),
        vec![
            vec![Value::Integer(1), Value::Text("a@example.test".into())],
            vec![Value::Integer(3), Value::Text("c@example.test".into())],
        ]
    );
}

#[test]
fn email_uuid_types_validate_and_uuid_function_can_generate_values() {
    let mut db = TestDb::new("email_uuid_types");
    db.db()
        .execute(
            "CREATE TABLE accounts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                email EMAIL NOT NULL,
                token UUID NOT NULL
            )",
        )
        .unwrap();
    db.db()
        .execute(
            "INSERT INTO accounts (email, token)
             VALUES (UPPER('ada@example.com'), UUID())",
        )
        .unwrap();

    let query = db.query("SELECT id, email, token FROM accounts");
    assert_eq!(query.rows.len(), 1);
    assert_eq!(query.rows[0].values[0], Value::Integer(1));
    assert_eq!(
        query.rows[0].values[1],
        Value::Text("ADA@EXAMPLE.COM".into()),
    );
    let Value::Text(token) = &query.rows[0].values[2] else {
        panic!("UUID() should return text");
    };
    assert_eq!(token.len(), 36);
    assert!(
        token
            .chars()
            .all(|character| { character.is_ascii_hexdigit() || character == '-' })
    );

    let error = db
        .db()
        .execute(
            "INSERT INTO accounts (email, token)
             VALUES ('not-an-email', 'not-a-uuid')",
        )
        .unwrap_err();
    assert!(matches!(
        error,
        rustql::RustqlError::Statement(rustql::StatementError::InvalidEmail)
    ));
    let error = db
        .db()
        .execute(
            "INSERT INTO accounts (email, token)
             VALUES ('valid@example.com', 'not-a-uuid')",
        )
        .unwrap_err();
    assert!(matches!(
        error,
        rustql::RustqlError::Statement(rustql::StatementError::InvalidUuid)
    ));
}

#[test]
fn registered_scalar_functions_are_available_in_sql() {
    rustql::functions::register_scalar_function("TEST_ADD_SUFFIX", |arguments| match arguments {
        [Value::Text(value)] => Ok(Value::Text(format!("{value}-ok"))),
        _ => Err("TEST_ADD_SUFFIX expects one text argument".to_owned()),
    })
    .unwrap();

    let mut db = TestDb::new("registered_scalar_functions");
    db.db()
        .execute("CREATE TABLE items (id INT PRIMARY KEY, label TEXT)")
        .unwrap();
    db.db()
        .execute("INSERT INTO items VALUES (1, 'rustql')")
        .unwrap();
    let query = db.query("SELECT TEST_ADD_SUFFIX(label) FROM items WHERE LENGTH(label) = 6");
    assert_eq!(query.rows[0].values, vec![Value::Text("rustql-ok".into())],);
}
