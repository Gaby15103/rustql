use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::StorageError;

use super::{PAGE_SIZE, TABLE_MAX_PAGES};

const MAGIC: &[u8; 8] = b"RUSTWAL1";
const VERSION: u32 = 1;
const COMMIT_MARKER: &[u8; 8] = b"COMMIT01";
const HEADER_SIZE: usize = 8 + 4 + 8;
const TRAILER_SIZE: usize = 4 + 8;

fn invalid_journal(message: &str) -> StorageError {
    StorageError::Io(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        message,
    ))
}

fn checksum(bytes: &[u8]) -> u32 {
    let mut hash = 0x811c_9dc5u32;

    for byte in bytes {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }

    hash
}

/// Write and sync a committed page-image journal, apply it to the database,
/// then clear the journal. If applying fails, the journal remains for recovery.
pub(crate) fn write_commit(
    journal_path: &Path,
    database_path: &Path,
    num_pages: usize,
    pages: &[Option<Box<[u8; PAGE_SIZE]>>],
) -> Result<(), StorageError> {
    if num_pages == 0 || num_pages > TABLE_MAX_PAGES || num_pages > pages.len() {
        return Err(invalid_journal("invalid page count in commit"));
    }

    let mut body = Vec::with_capacity(
        HEADER_SIZE + num_pages * (8 + PAGE_SIZE),
    );
    body.extend_from_slice(MAGIC);
    body.extend_from_slice(&VERSION.to_le_bytes());
    body.extend_from_slice(&(num_pages as u64).to_le_bytes());

    for (page_num, page) in pages.iter().take(num_pages).enumerate() {
        let page = page
            .as_ref()
            .ok_or_else(|| invalid_journal("commit is missing a page image"))?;

        body.extend_from_slice(&(page_num as u64).to_le_bytes());
        body.extend_from_slice(page.as_ref());
    }

    let body_checksum = checksum(&body);

    let mut journal = OpenOptions::new()
        .create(true)
        .truncate(true)
        .read(true)
        .write(true)
        .open(journal_path)?;

    // The marker is deliberately written only after the body is synced.
    journal.write_all(&body)?;
    journal.write_all(&body_checksum.to_le_bytes())?;
    journal.sync_all()?;

    journal.write_all(COMMIT_MARKER)?;
    journal.sync_all()?;

    apply_committed_journal(journal_path, database_path)
}

/// Replay a complete committed journal if one exists.
pub(crate) fn recover(
    journal_path: &Path,
    database_path: &Path,
) -> Result<(), StorageError> {
    let mut journal = match File::open(journal_path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };

    if journal.metadata()?.len() == 0 {
        return Ok(());
    }

    let mut bytes = Vec::new();
    journal.read_to_end(&mut bytes)?;

    // No complete commit marker means commit did not reach its commit point.
    if bytes.len() < COMMIT_MARKER.len()
        || !bytes.ends_with(COMMIT_MARKER)
    {
        clear_journal(journal_path)?;
        return Ok(());
    }

    let marker_start = bytes.len() - COMMIT_MARKER.len();
    if marker_start < TRAILER_SIZE + HEADER_SIZE {
        return Err(invalid_journal("committed journal is too short"));
    }

    let checksum_start = marker_start - 4;
    let body = &bytes[..checksum_start];
    let stored_checksum = u32::from_le_bytes(
        bytes[checksum_start..marker_start]
            .try_into()
            .map_err(|_| invalid_journal("invalid journal checksum field"))?,
    );

    if checksum(body) != stored_checksum {
        return Err(invalid_journal("committed journal checksum mismatch"));
    }

    apply_body(body, database_path)?;
    clear_journal(journal_path)
}

fn apply_committed_journal(
    journal_path: &Path,
    database_path: &Path,
) -> Result<(), StorageError> {
    recover(journal_path, database_path)
}

fn apply_body(body: &[u8], database_path: &Path) -> Result<(), StorageError> {
    if body.len() < HEADER_SIZE || &body[..8] != MAGIC {
        return Err(invalid_journal("invalid committed journal header"));
    }

    let version = u32::from_le_bytes(
        body[8..12]
            .try_into()
            .map_err(|_| invalid_journal("invalid journal version"))?,
    );
    if version != VERSION {
        return Err(invalid_journal("unsupported journal version"));
    }

    let num_pages_u64 = u64::from_le_bytes(
        body[12..20]
            .try_into()
            .map_err(|_| invalid_journal("invalid journal page count"))?,
    );
    let num_pages = usize::try_from(num_pages_u64)
        .map_err(|_| invalid_journal("journal page count is too large"))?;

    if num_pages == 0 || num_pages > TABLE_MAX_PAGES {
        return Err(invalid_journal("journal page count is out of range"));
    }

    let expected_len = HEADER_SIZE
        .checked_add(
            num_pages
                .checked_mul(8 + PAGE_SIZE)
                .ok_or_else(|| invalid_journal("journal size overflow"))?,
        )
        .ok_or_else(|| invalid_journal("journal size overflow"))?;

    if body.len() != expected_len {
        return Err(invalid_journal("committed journal has an invalid length"));
    }

    let mut database = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(database_path)?;

    let mut offset = HEADER_SIZE;

    for expected_page_num in 0..num_pages {
        let page_num_u64 = u64::from_le_bytes(
            body[offset..offset + 8]
                .try_into()
                .map_err(|_| invalid_journal("invalid page number in journal"))?,
        );
        offset += 8;

        let page_num = usize::try_from(page_num_u64)
            .map_err(|_| invalid_journal("journal page number is too large"))?;

        if page_num != expected_page_num {
            return Err(invalid_journal("journal pages are not in order"));
        }

        let page_end = offset + PAGE_SIZE;
        database.seek(SeekFrom::Start((page_num * PAGE_SIZE) as u64))?;
        database.write_all(&body[offset..page_end])?;
        offset = page_end;
    }

    database.set_len((num_pages * PAGE_SIZE) as u64)?;
    database.sync_all()?;
    Ok(())
}

fn clear_journal(journal_path: &Path) -> Result<(), StorageError> {
    let journal = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(journal_path)?;
    journal.sync_all()?;
    Ok(())
}