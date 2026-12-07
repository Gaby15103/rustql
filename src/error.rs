use std::{error::Error, fmt::{self, write}};

#[derive(Debug)]
pub enum RustqlError {
    Parse(ParseError),
    Statement(StatementError),
    Storage(StorageError),
    Transaction(TransactionError),
}

#[derive(Debug)]
pub enum ParseError {
    Lex(String),
    Syntax(String),
}

#[derive(Debug)]
pub enum StatementError {
    TableFull,
    DuplicateKey,
    InvalidRow,
    TableNotFound,
    ColumnNotFound,
    TableAlreadyExists,
    UnsupportedStatement,
    UnsupportedExpression,
    PrimaryKeyRequired,
    DuplicateColumn,
    NotNullViolation,
    PrimaryKeyMustBeInteger,
    UniqueViolation,
    ForeignKeyViolation(String),
    AmbiguousColumn(String),
    InvalidEmail,
    InvalidUuid,
    UnknownScalarFunction(String),
    ScalarFunctionError(String),
    ParameterCountMismatch { expected: usize, actual: usize },
    TransactionAlreadyActive,
    NoActiveTransaction,
    JournalCorrupted,
    JournalChecksumMismatch,
    CommitFailed,
}

#[derive(Debug)]
pub enum StorageError {
    Io(std::io::Error),
    InvalidFileLength { bytes: u64 },
    DatabaseLocked { path: String },
    PageLimitExceeded { requested: usize, max_pages: usize },
    InvalidCatalog(String),
    Catalog(CatalogError),
    Row(crate::storage::RowError),
    PageNotLoaded { page: usize },
    InvalidFlushSize { size: usize, page_size: usize },
    SamePagePair { page: usize },
    RecordTooLarge { actual: usize, max: usize },
    InvalidPage
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogError {
    TableAlreadyExists { name: String },
}

#[derive(Debug)]
pub enum TransactionError {
    TransactionAlreadyActive,
    NoActiveTransaction,
    JournalCorrupted,
    JournalChecksumMismatch,
    CommitFailed,
    CommitOutcomeUnknown,
}

impl From<ParseError> for RustqlError {
    fn from(error: ParseError) -> Self {
        Self::Parse(error)
    }
}

impl From<StatementError> for RustqlError {
    fn from(error: StatementError) -> Self {
        Self::Statement(error)
    }
}

impl From<StorageError> for RustqlError {
    fn from(error: StorageError) -> Self {
        Self::Storage(error)
    }
}

impl From<TransactionError> for RustqlError {
    fn from(error: TransactionError) -> Self {
        Self::Transaction(error)
    }
}

impl From<std::io::Error> for StorageError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<std::io::Error> for RustqlError {
    fn from(error: std::io::Error) -> Self {
        Self::Storage(StorageError::Io(error))
    }
}

impl From<crate::storage::RowError> for StorageError {
    fn from(error: crate::storage::RowError) -> Self {
        Self::Row(error)
    }
}

impl From<crate::storage::RowError> for RustqlError {
    fn from(error: crate::storage::RowError) -> Self {
        Self::Storage(StorageError::Row(error))
    }
}

impl fmt::Display for RustqlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(error) => write!(f, "parse error: {error}"),
            Self::Statement(error) => write!(f, "statement error: {error}"),
            Self::Storage(error) => write!(f, "storage error: {error}"),
            RustqlError::Transaction(error) => write!(f, "{error}"),
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Lex(message) => write!(f, "lexing failed: {message}"),
            Self::Syntax(message) => write!(f, "invalid SQL syntax: {message}"),
        }
    }
}

impl fmt::Display for StatementError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TableFull => write!(f, "table is full"),
            Self::DuplicateKey => write!(f, "duplicate primary key"),
            Self::InvalidRow => write!(f, "row does not match the table schema"),
            Self::TableNotFound => write!(f, "table not found"),
            Self::ColumnNotFound => write!(f, "column not found"),
            Self::TableAlreadyExists => write!(f, "table already exists"),
            Self::UnsupportedStatement => write!(f, "statement is not supported"),
            Self::UnsupportedExpression => write!(f, "expression is not supported"),
            Self::PrimaryKeyRequired => {
                write!(f, "table requires exactly one primary key")
            }
            Self::DuplicateColumn => write!(f, "duplicate column name"),
            Self::NotNullViolation => write!(f, "NOT NULL constraint failed"),
            Self::PrimaryKeyMustBeInteger => {
                write!(f, "the primary key must be an integer")
            }
            Self::UniqueViolation => write!(f, "UNIQUE constraint failed"),
            Self::ForeignKeyViolation(message) => write!(f, "{message}"),
            Self::AmbiguousColumn(name) => {
                write!(f, "ambiguous column name: {name}")
            }
            Self::InvalidEmail => write!(f, "invalid email address"),
            Self::InvalidUuid => write!(f, "invalid UUID"),
            Self::UnknownScalarFunction(name) => {
                write!(f, "unknown scalar function: {name}")
            }
            Self::ScalarFunctionError(message) => {
                write!(f, "scalar function failed: {message}")
            }
            Self::ParameterCountMismatch { expected, actual } => {
                write!(f, "expected {expected} bound parameter(s), got {actual}")
            }
            Self::TransactionAlreadyActive => write!(f, "transaction already active"),
            Self::NoActiveTransaction => write!(f, "no active transaction"),
            Self::JournalCorrupted => write!(f, ""),
            Self::JournalChecksumMismatch => write!(f, ""),
            Self::CommitFailed => write!(f, ""),
        }
    }
}
impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TableAlreadyExists { name } => {
                write!(f, "table '{name}' already exists")
            }
        }
    }
}
impl Error for CatalogError {}

impl From<CatalogError> for StorageError {
    fn from(error: CatalogError) -> Self {
        Self::Catalog(error)
    }
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "file I/O failed: {error}"),
            Self::InvalidFileLength { bytes } => {
                write!(
                    f,
                    "database file length {bytes} is not a whole number of pages"
                )
            }
            Self::DatabaseLocked { path } => {
                write!(
                    f,
                    "database file is already open by another RustQL instance: {path}"
                )
            }
            Self::PageLimitExceeded {
                requested,
                max_pages,
            } => {
                write!(f, "page {requested} exceeds the limit of {max_pages} pages")
            }
            Self::InvalidCatalog(message) => {
                write!(f, "invalid database catalog: {message}")
            }
            Self::Catalog(error) => write!(f, "catalog operation failed: {error}"),
            Self::Row(error) => write!(f, "invalid row: {error}"),
            Self::PageNotLoaded { page } => write!(f, "page {page} is not loaded"),
            Self::InvalidFlushSize { size, page_size } => {
                write!(f, "flush size {size} exceeds page size {page_size}")
            }
            Self::SamePagePair { page } => {
                write!(f, "cannot borrow page {page} twice")
            }
            Self::RecordTooLarge { actual, max } => {
                write!(
                    f,
                    "record is {actual} bytes; the maximum supported size is {max} bytes"
                )
            },
            Self::InvalidPage => write!(f, "invalid or out-of-bounds B-tree page layout")
        }
    }
}

impl std::fmt::Display for TransactionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TransactionAlreadyActive => {
                write!(f, "a transaction is already active")
            }
            Self::NoActiveTransaction => {
                write!(f, "no transaction is active")
            }
            Self::JournalCorrupted => {
                write!(f, "transaction journal is corrupted")
            }
            Self::JournalChecksumMismatch => {
                write!(f, "transaction journal checksum mismatch")
            }
            Self::CommitFailed => {
                write!(f, "transaction commit failed")
            }
            Self::CommitOutcomeUnknown => {
                write!(
                    f,
                    "transaction commit outcome is unknown; recovery is required"
                )
            }
        }
    }
}

impl std::error::Error for TransactionError {}

impl fmt::Display for crate::storage::RowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use crate::storage::RowError;

        match self {
            RowError::WrongColumnCount { expected, actual } => {
                write!(f, "expected {expected} values, got {actual}")
            }
            RowError::TypeMismatch { column } => {
                write!(f, "type mismatch in column '{column}'")
            }
            RowError::TextTooLong { column, max_length } => {
                write!(
                    f,
                    "text in column '{column}' exceeds the maximum length of {max_length}"
                )
            }
            RowError::InvalidEmail { column } => {
                write!(f, "invalid email value for column '{column}'")
            }
            RowError::InvalidUuid { column } => {
                write!(f, "invalid UUID value for column '{column}'")
            }
            RowError::UnsupportedNull { column } => {
                write!(f, "NULL is not supported for column '{column}'")
            }
            RowError::NotNullViolation { column } => {
                write!(f, "NOT NULL constraint failed for column '{column}'")
            }
            RowError::IntegerOutOfRange { column } => {
                write!(f, "integer value is out of range for column '{column}'")
            }
            RowError::TooManyColumns { max } => {
                write!(f, "table has more than the maximum of {max} columns")
            }
            RowError::InvalidRecordSize { expected, actual } => {
                write!(
                    f,
                    "invalid record size: expected {expected} bytes, got {actual}"
                )
            }
        }
    }
}

impl Error for RustqlError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Parse(error) => Some(error),
            Self::Statement(error) => Some(error),
            Self::Storage(error) => Some(error),
            Self::Transaction(error) => Some(error),
        }
    }
}

impl Error for ParseError {}
impl Error for StatementError {}

impl Error for StorageError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Row(error) => Some(error),

            Self::InvalidFileLength { .. }
            | Self::PageLimitExceeded { .. }
            | Self::InvalidCatalog(_)
            | Self::Catalog(_)
            | Self::DatabaseLocked { .. }
            | Self::PageNotLoaded { .. }
            | Self::InvalidFlushSize { .. }
            | Self::SamePagePair { .. }
            | Self::RecordTooLarge { .. } => None,
            | Self::InvalidPage{} => None,
        }
    }
}

impl Error for crate::storage::RowError {}
