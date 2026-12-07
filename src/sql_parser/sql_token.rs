#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    /// Reserved Words (normalized to uppercase during lexing
    Keyword(Keyword),

    ///  User-Defined Names (table names, column names, aliases)
    Identifier(String),

    /// Literal Values Number
    Number(i64),
    /// Literal Values String
    StringLiteral(String),
    /// Positional bind parameter, numbered from zero in source order.
    Parameter(usize),

    /// Operators =
    Eq,
    /// Operators != or <>
    NotEq,
    /// Operators <
    Lt,
    /// Operators >
    Gt,
    /// Operators <=
    LtEq,
    /// Operators >=
    GtEq,
    /// Operators +
    Plus,
    /// Operators -
    Minus,
    /// Operators * for multiplication or SELECT *
    Star,

    /// Structural punctuation ,
    Comma,
    /// Structural punctuation ;
    Semicolon,
    /// Structural punctuation (
    LParen,
    /// Structural punctuation )
    RParen,
    Slash,

    Dot,

    /// End of file
    Eof,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keyword {
    Select,
    From,
    Where,
    Limit,
    Insert,
    Into,
    Values,
    Create,
    Alter,
    Add,
    Column,
    Rename,
    To,
    Table,
    If,
    Exists,
    Primary,
    Key,
    Int,
    Text,
    Bool,
    Update,
    Set,
    Delete,
    Drop,
    As,
    And,
    Or,
    Not,
    True,
    False,
    Null,
    Order,
    By,
    Group,
    Having,
    Like,
    Asc,
    Desc,
    Unique,
    AutoIncrement,
    References,
    Inner,
    Left,
    Join,
    On,
    Begin,
    Commit,
    Rollback,
    Transaction,
}

#[derive(Debug, PartialEq, Clone)]
pub enum Statement {
    Select(SelectStmt),
    Insert(InsertStmt),
    CreateTable(CreateTableStmt),
    AlterTable(AlterTableStmt),
    Update(UpdateStmt),
    Delete(DeleteStmt),
    DropTable(DropTableStmt),
    Begin,
    Commit,
    Rollback,
}

#[derive(Debug, PartialEq, Clone)]
pub struct JoinClause {
    pub join_type: JoinType,
    pub table: String,
    pub alias: Option<String>,
    pub on: Expr,
}

#[derive(Debug, PartialEq, Clone)]
pub enum JoinType {
    Inner,
    Left,
}

#[derive(Debug, PartialEq, Clone)]
pub struct SelectStmt {
    pub columns: Vec<SelectItem>,
    pub from: String,
    pub from_alias: Option<String>,
    pub joins: Vec<JoinClause>,
    pub where_clause: Option<Expr>,
    pub group_by: Vec<Expr>,
    pub having: Option<Expr>,
    pub limit: Option<usize>,
    pub order_by: Option<OrderBy>,
}

#[derive(Debug, PartialEq, Clone)]
pub enum SelectItem {
    Wildcard,
    Expr(Expr),
    AliasedExpr { expr: Expr, alias: String },
}

#[derive(Debug, PartialEq, Clone)]
pub struct InsertStmt {
    pub table: String,
    pub columns: Option<Vec<String>>,
    pub values: Vec<Vec<Expr>>,
}

#[derive(Debug, PartialEq, Clone)]
pub struct CreateTableStmt {
    pub table: String,
    pub if_not_exists: bool,
    pub columns: Vec<ColumnDef>,
}

#[derive(Debug, PartialEq, Clone)]
pub struct AlterTableStmt {
    pub table: String,
    pub action: AlterTableAction,
}

#[derive(Debug, PartialEq, Clone)]
pub enum AlterTableAction {
    /// ALTER TABLE t ADD [COLUMN] col_def
    AddColumn(ColumnDef),
    /// ALTER TABLE t DROP [COLUMN] col_name
    DropColumn(String),
    /// ALTER TABLE t RENAME [COLUMN] old_name TO new_name
    RenameColumn { old_name: String, new_name: String },
    /// ALTER TABLE t RENAME TO new_table_name
    RenameTable(String),
}

#[derive(Debug, PartialEq, Clone)]
pub struct ColumnDef {
    pub name: String,
    pub data_type: DataType,
    pub is_primary_key: bool,
    pub is_nullable: bool,
    pub is_unique: bool,
    pub auto_increment: bool,
    pub foreign_key: Option<ForeignKeyDef>,
}

#[derive(Debug, PartialEq, Clone)]
pub struct ForeignKeyDef {
    pub table: String,
    pub column: String,
}

#[derive(Debug, PartialEq, Clone)]
pub enum DataType {
    Int,
    Text,
    Bool,
    Email,
    Uuid,
}

#[derive(Debug, PartialEq, Clone)]
pub struct UpdateStmt {
    pub table: String,
    pub assignments: Vec<Assignment>,
    pub where_clause: Option<Expr>,
}

#[derive(Debug, PartialEq, Clone)]
pub struct Assignment {
    pub column: String,
    pub value: Expr,
}
#[derive(Debug, PartialEq, Clone)]
pub struct DeleteStmt {
    pub table: String,
    pub where_clause: Option<Expr>,
}

#[derive(Debug, PartialEq, Clone)]
pub struct DropTableStmt {
    pub table: String,
    pub if_exists: bool,
}

#[derive(Debug, PartialEq, Clone)]
pub enum Expr {
    Identifier(String), // e.g., column name `age`
    QualifiedIdentifier {
        table: String,
        column: String,
    },
    Literal(LiteralValue), // e.g., `42`, `'Alice'`, `true`

    // Recursive nodes (must use Box<Expr> for fixed stack size)
    UnaryOp {
        op: UnaryOperator, // e.g., `NOT active` or `-5`
        expr: Box<Expr>,
    },
    BinaryOp {
        left: Box<Expr>, // e.g., `age >= 18 AND active = true`
        op: BinaryOperator,
        right: Box<Expr>,
    },
    FunctionCall {
        name: String,    // e.g., `COUNT(*)` or `LOWER(name)`
        args: Vec<Expr>, // Vec already heap-allocates, so no Box needed!
    },
}

#[derive(Debug, PartialEq, Clone)]
pub enum LiteralValue {
    Integer(i64),
    String(String),
    Boolean(bool),
    Null,
}

#[derive(Debug, PartialEq, Clone)]
pub enum BinaryOperator {
    Eq,    // =
    NotEq, // != or <>
    Lt,    // <
    Gt,    // >
    LtEq,  // <=
    GtEq,  // >=
    Like,
    And,   // AND
    Or,    // OR
    Plus,  // +
    Minus, // -
    Star,  // *
    Slash, // /
}

#[derive(Debug, PartialEq, Clone)]
pub enum UnaryOperator {
    Not,   // NOT
    Minus, // -
}

#[derive(Debug, PartialEq, Clone)]
pub struct OrderBy {
    pub expression: Expr,
    pub descending: bool,
}
impl Statement {
    pub(crate) fn is_write(&self) -> bool {
        matches!(
            self,
            Statement::CreateTable(_)
                | Statement::AlterTable(_)
                | Statement::Insert(_)
                | Statement::Update(_)
                | Statement::Delete(_)
                | Statement::DropTable(_)
        )
    }

    pub(crate) fn is_transaction_control(&self) -> bool {
        matches!(
            self,
            Statement::Begin | Statement::Commit | Statement::Rollback
        )
    }
}
