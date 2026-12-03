use std::fs;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::collections::{HashMap, HashSet};
use crate::storage::pager::Page;

use crate::StorageError;

use super::{PAGE_SIZE, TABLE_MAX_PAGES};

const MAGIC: &[u8; 8] = b"RUSTWAL1";
const VERSION: u32 = 1;
const COMMIT_MARKER: &[u8; 8] = b"COMMIT01";
const HEADER_SIZE: usize = 8 + 4 + 8 + 8;
const TRAILER_SIZE: usize = 4 + 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommitOutcome {
    Committed,
    RecoveryRequired,
}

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

fn temporary_journal_path(journal_path: &Path) -> std::path::PathBuf {
    let mut temporary = journal_path.as_os_str().to_os_string();
    temporary.push(".tmp");
    std::path::PathBuf::from(temporary)
}


pub(crate) fn write_commit(
    journal_path: &Path,
    database_path: &Path,
    database_num_pages: usize,
    pages: &HashMap<usize, Page>,
    dirty_pages: &HashSet<usize>,
) -> Result<CommitOutcome, StorageError> {
    recover(journal_path, database_path)?;

    if database_num_pages == 0 || database_num_pages > TABLE_MAX_PAGES {
        return Err(invalid_journal("invalid database page count"));
    }

    let mut page_numbers: Vec<usize> = dirty_pages.iter().copied().collect();
    page_numbers.sort_unstable();

    if page_numbers
        .iter()
        .any(|page_num| *page_num >= database_num_pages)
    {
        return Err(invalid_journal(
            "dirty page is outside database page range",
        ));
    }

    let entry_count = page_numbers.len();

    let body_capacity = HEADER_SIZE
        .checked_add(
            entry_count
            .checked_mul(8 + PAGE_SIZE)
            .ok_or_else(|| invalid_journal("journal size overflow"))?,
        )
        .ok_or_else(|| invalid_journal("journal size overflow"))?;
    
    let mut body = Vec::with_capacity(body_capacity);
    body.extend_from_slice(MAGIC);
    body.extend_from_slice(&VERSION.to_le_bytes());
    body.extend_from_slice(&(database_num_pages as u64).to_le_bytes());
    body.extend_from_slice(&(entry_count as u64).to_le_bytes());

    for page_num in page_numbers {
        let page = pages
            .get(&page_num)
            .ok_or_else(|| invalid_journal("dirty page is not loaded"))?;

        body.extend_from_slice(&(page_num as u64).to_le_bytes());
        body.extend_from_slice(page.as_ref());
    }

    let body_checksum = checksum(&body);
    let temporary = temporary_journal_path(journal_path);

    let mut temp_file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .read(true)
        .write(true)
        .open(&temporary)?;

    temp_file.write_all(&body)?;
    temp_file.write_all(&body_checksum.to_le_bytes())?;
    temp_file.sync_all()?;
    drop(temp_file);

    match fs::remove_file(journal_path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }

    fs::rename(&temporary, journal_path)?;
    sync_parent_directory(journal_path)?;

    let mut journal = OpenOptions::new()
        .append(true)
        .open(journal_path)?;

    let marker_result = journal
        .write_all(COMMIT_MARKER)
        .and_then(|()| journal.sync_all());

    if let Err(marker_error) = marker_result {
        drop(journal);

        return match recover(journal_path, database_path) {
            Ok(true) => Ok(CommitOutcome::Committed),
            Ok(false) => Err(marker_error.into()),
            Err(StorageError::Io(error))
                if error.kind() == std::io::ErrorKind::InvalidData =>
                {
                    Err(StorageError::Io(error))
                }
            Err(_) => Ok(CommitOutcome::RecoveryRequired),
        };
    }

    drop(journal);

    match recover(journal_path, database_path) {
        Ok(true) => Ok(CommitOutcome::Committed),
        Ok(false) => Err(invalid_journal(
            "commit marker missing after successful sync",
        )),
        Err(StorageError::Io(error))
            if error.kind() == std::io::ErrorKind::InvalidData =>
            {
                Err(StorageError::Io(error))
            }
        Err(_) => Ok(CommitOutcome::RecoveryRequired),
    }
}

pub(crate) fn recover(
    journal_path: &Path,
    database_path: &Path,
) -> Result<bool, StorageError> {
    let mut journal = match File::open(journal_path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };

    if journal.metadata()?.len() == 0 {
        return Ok(false);
    }

    let mut bytes = Vec::new();
    journal.read_to_end(&mut bytes)?;

    if bytes.len() < COMMIT_MARKER.len()
        || !bytes.ends_with(COMMIT_MARKER)
    {
        clear_journal(journal_path)?;
        return Ok(false);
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
    let _ = clear_journal(journal_path);
    Ok(true)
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

    let entry_count_u64 = u64::from_le_bytes(
        body[20..28]
        .try_into()
        .map_err(|_| invalid_journal("invalid journal entry count"))?,
    );
    let entry_count = usize::try_from(entry_count_u64)
        .map_err(|_| invalid_journal("journal entry count is too large"))?;

    if entry_count > num_pages {
        return Err(invalid_journal(
            "journal entry count exceeds database page count",
        ));
    }

    let expected_len = HEADER_SIZE
        .checked_add(
            entry_count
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
    let mut previous_page_num = None;

    for _ in 0..entry_count {
        let page_num_u64 = u64::from_le_bytes(
            body[offset..offset + 8]
            .try_into()
            .map_err(|_| invalid_journal("invalid page number in journal"))?,
        );
        offset += 8;

        let page_num = usize::try_from(page_num_u64)
            .map_err(|_| invalid_journal("journal page number is too large"))?;

        if page_num >= num_pages {
            return Err(invalid_journal(
                "journal page is outside database page range",
            ));
        }

        if previous_page_num.is_some_and(|previous| page_num <= previous) {
            return Err(invalid_journal("journal pages are not in order"));
        }
        previous_page_num = Some(page_num);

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

#[cfg(unix)]
fn sync_parent_directory(path: &Path) -> Result<(), StorageError> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    File::open(parent)?.sync_all()?;
    Ok(())
}
#[cfg(windows)]
fn sync_parent_directory(_path: &Path) -> Result<(), StorageError> {
    // std::fs::File does not provide portable directory syncing on Windows.
    // The journal file itself is synced; directory-entry durability across
    // power loss is therefore not guaranteed on this platform by this helper.
    Ok(())
}
