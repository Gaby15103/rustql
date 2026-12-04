pub fn is_keyword(word: &str) -> bool {
    matches!(word.to_ascii_uppercase().as_str(), "SELECT" | "FROM" | "WHERE" | "AND" | "OR" | "NOT" | "INSERT" | "INTO" | "VALUES" | "UPDATE" | "SET" | "DELETE" | "CREATE" | "TABLE" | "DROP" | "JOIN" | "LEFT" | "ON" | "ORDER" | "BY" | "ASC" | "DESC" | "LIMIT" | "NULL" | "TRUE" | "FALSE" | "BEGIN" | "COMMIT" | "ROLLBACK")
}
