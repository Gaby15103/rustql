use rustql::storage::{
    Column,
    Row,
    RowError,
    TableSchema,
    Value,
    ValueType,
};

fn schema() -> TableSchema {
    TableSchema {
        name: "items".into(),
        columns: vec![
            Column {
                name: "id".into(),
                value_type: ValueType::Integer,
                max_length: None,
                nullable: false,
                unique: true,
                auto_increment: false,
                foreign_key: None,
            },
            Column {
                name: "note".into(),
                value_type: ValueType::Text,
                max_length: Some(20),
                nullable: true,
                unique: false,
                auto_increment: false,
                foreign_key: None,
            },
        ],
        primary_key_index: Some(0),
        auto_increment_next: None,
    }
}

#[test]
fn nullable_value_round_trips_through_record_bytes() {
    let schema = schema();
    let row = schema
        .make_row(vec![Value::Integer(1), Value::Null])
        .unwrap();

    let bytes = row.to_bytes_var(&schema).unwrap();
    let decoded = Row::from_bytes_var(&bytes, &schema).unwrap();

    assert_eq!(decoded, row);
}

#[test]
fn integer_u32_bounds_are_enforced() {
    let schema = schema();

    assert!(
        schema
            .make_row(vec![
                Value::Integer(0),
                Value::Text("zero".into()),
            ])
            .is_ok()
    );

    assert!(
        schema
            .make_row(vec![
                Value::Integer(u32::MAX as i64),
                Value::Text("max".into()),
            ])
            .is_ok()
    );

    assert!(matches!(
        schema.make_row(vec![
            Value::Integer(-1),
            Value::Text("negative".into()),
        ]),
        Err(RowError::IntegerOutOfRange { column }) if column == "id"
    ));

    assert!(matches!(
        schema.make_row(vec![
            Value::Integer(u32::MAX as i64 + 1),
            Value::Text("too large".into()),
        ]),
        Err(RowError::IntegerOutOfRange { column }) if column == "id"
    ));
}

#[test]
fn null_is_rejected_for_not_null_columns() {
    let schema = schema();

    assert!(matches!(
        schema.make_row(vec![Value::Null, Value::Text("note".into())]),
        Err(RowError::NotNullViolation { column }) if column == "id"
    ));
}
