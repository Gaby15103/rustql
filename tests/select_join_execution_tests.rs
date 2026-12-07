mod common;
use common::TestDb;
use rustql::storage::Value;
use rustql::vm::StatementResult;

#[test]
fn order_by_qualified_join_column() {
    let mut db = TestDb::new("select_where_order_limit");

    db.db()
        .execute(
            "CREATE TABLE teams (
            id INT PRIMARY KEY,
            name TEXT
        )",
        )
        .unwrap();

    db.db()
        .execute(
            "CREATE TABLE users (
            id INT PRIMARY KEY,
            team_id INT,
            name TEXT
        )",
        )
        .unwrap();

    db.db()
        .execute(
            "INSERT INTO teams VALUES
            (1, 'Blue'),
            (2, 'Red')",
        )
        .unwrap();

    db.db()
        .execute(
            "INSERT INTO users VALUES
            (1, 1, 'Ada'),
            (2, 2, 'Grace'),
            (3, 99, 'Lin')",
        )
        .unwrap();

    let results = db
        .db()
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

    assert_eq!(query.rows[0].values, vec![Value::Text("Ada".into())]);

    let joined = db.query(
        "SELECT *
             FROM users
             LEFT JOIN teams ON users.team_id = teams.id",
    );

    assert_eq!(
        joined.columns,
        vec![
            "users.id",
            "users.team_id",
            "users.name",
            "teams.id",
            "teams.name",
        ],
    );
    assert!(
        joined
            .rows
            .iter()
            .all(|row| row.values.len() == joined.columns.len())
    );
    let unmatched_user = joined
        .rows
        .iter()
        .find(|row| row.values[0] == Value::Integer(3))
        .expect("left join should preserve the unmatched user");
    assert_eq!(&unmatched_user.values[3..], &[Value::Null, Value::Null],);

    let limited_left_join = db.query(
        "SELECT users.id, teams.name
         FROM users
         LEFT JOIN teams ON users.team_id = teams.id
         LIMIT 10",
    );
    assert_eq!(limited_left_join.rows.len(), 3);
    assert!(
        limited_left_join
            .rows
            .iter()
            .any(|row| { row.values[0] == Value::Integer(3) && row.values[1] == Value::Null })
    );

    let aliased = db.query(
        "SELECT u.name, t.name
         FROM users AS u
         JOIN teams t ON u.team_id = t.id
         WHERE t.name LIKE 'B%'",
    );
    assert_eq!(
        aliased.rows[0].values,
        vec![Value::Text("Ada".into()), Value::Text("Blue".into())],
    );

    let ordered_by_joined_column = db.query(
        "SELECT users.name
         FROM users
         JOIN teams ON users.team_id = teams.id
         ORDER BY teams.name DESC",
    );
    assert_eq!(
        ordered_by_joined_column
            .rows
            .into_iter()
            .map(|row| row.values[0].clone())
            .collect::<Vec<_>>(),
        vec![Value::Text("Grace".into()), Value::Text("Ada".into())],
    );
}
