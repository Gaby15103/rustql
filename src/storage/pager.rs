use crate::StorageError;
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

pub const PAGE_SIZE: usize = 4096;
pub const TABLE_MAX_PAGES: usize = 1_048_576;
pub(crate) const FREE_PAGE_MAGIC: &[u8; 4] = b"RQLF";
pub(crate) const OVERFLOW_PAGE_MAGIC: &[u8; 4] = b"RQLB";
pub(crate) const FREE_LIST_OFFSET: usize = PAGE_SIZE - 4;

pub type Page = Box<[u8; PAGE_SIZE]>;

pub struct Pager {
    pub file: File,
    pub file_length: usize,
    pub num_pages: usize,
    pub pages: HashMap<usize, Page>,
    pub(crate) dirty_pages: HashSet<usize>,
    pub(crate) free_page_head: u32,
}

impl Pager {
    pub fn open(file_path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .open(file_path)?;

        let file_length = file.metadata()?.len() as usize;

        if file_length % PAGE_SIZE != 0 {
            return Err(StorageError::InvalidFileLength {
                bytes: file_length as u64,
            });
        }

        let num_pages = file_length / PAGE_SIZE;

        if num_pages > TABLE_MAX_PAGES {
            return Err(StorageError::PageLimitExceeded {
                requested: num_pages - 1,
                max_pages: TABLE_MAX_PAGES,
            });
        }

        Ok(Self {
            file,
            file_length,
            num_pages,
            pages: HashMap::new(),
            dirty_pages: HashSet::new(),
            free_page_head: 0,
        })
    }

    pub(crate) fn refresh_file_metadata(&mut self) -> Result<(), StorageError> {
        self.file_length = self.file.metadata()?.len() as usize;
        if self.file_length % PAGE_SIZE != 0 {
            return Err(StorageError::InvalidFileLength {
                bytes: self.file_length as u64,
            });
        }

        self.num_pages = self.file_length / PAGE_SIZE;
        if self.num_pages > TABLE_MAX_PAGES {
            return Err(StorageError::PageLimitExceeded {
                requested: self.num_pages - 1,
                max_pages: TABLE_MAX_PAGES,
            });
        }

        self.pages.clear();
        self.dirty_pages.clear();
        self.free_page_head = 0;
        Ok(())
    }

    pub fn get_page(&mut self, page_num: usize) -> Result<&mut Page, StorageError> {
        if page_num >= TABLE_MAX_PAGES {
            return Err(StorageError::PageLimitExceeded {
                requested: page_num,
                max_pages: TABLE_MAX_PAGES,
            });
        }

        if !self.pages.contains_key(&page_num) {
            let mut page = Box::new([0u8; PAGE_SIZE]);
            let disk_pages = self.file_length / PAGE_SIZE;

            if page_num < disk_pages {
                let offset = (page_num * PAGE_SIZE) as u64;
                self.file.seek(SeekFrom::Start(offset))?;

                let mut bytes_read = 0;
                while bytes_read < PAGE_SIZE {
                    let count = self.file.read(&mut page[bytes_read..])?;

                    if count == 0 {
                        return Err(StorageError::Io(std::io::Error::new(
                            ErrorKind::UnexpectedEof,
                            format!("unexpected end of file while reading page {page_num}"),
                        )));
                    }

                    bytes_read += count;
                }
            }

            self.pages.insert(page_num, page);

            if page_num >= self.num_pages {
                self.num_pages = page_num + 1;
            }
        }

        self.dirty_pages.insert(page_num);

        self.pages
            .get_mut(&page_num)
            .ok_or(StorageError::PageNotLoaded { page: page_num })
    }

    pub fn flush(&mut self, page_num: usize, size: usize) -> Result<(), StorageError> {
        if page_num >= TABLE_MAX_PAGES {
            return Err(StorageError::PageLimitExceeded {
                requested: page_num,
                max_pages: TABLE_MAX_PAGES,
            });
        }

        if size > PAGE_SIZE {
            return Err(StorageError::InvalidFlushSize {
                size,
                page_size: PAGE_SIZE,
            });
        }

        let page = self
            .pages
            .get(&page_num)
            .ok_or(StorageError::PageNotLoaded { page: page_num })?;

        let offset = (page_num * PAGE_SIZE) as u64;
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.write_all(&page[..size])?;

        self.file_length = self.file_length.max(page_num * PAGE_SIZE + size);

        Ok(())
    }

    pub fn get_unused_page_num(&mut self) -> Result<usize, StorageError> {
        let page_num = if self.num_pages == 0 {
            1
        } else {
            self.num_pages
        };

        if page_num >= TABLE_MAX_PAGES {
            return Err(StorageError::PageLimitExceeded {
                requested: page_num,
                max_pages: TABLE_MAX_PAGES,
            });
        }

        self.num_pages = page_num + 1;
        Ok(page_num)
    }

    pub fn allocate_page(&mut self) -> Result<usize, StorageError> {
        if self.free_page_head == 0 {
            return self.get_unused_page_num();
        }

        let page_num = self.free_page_head as usize;
        let next_page = {
            let page = self.get_page(page_num)?;
            if &page[..4] != FREE_PAGE_MAGIC {
                return Err(StorageError::InvalidCatalog(
                    "free-page list points to a non-free page".to_owned(),
                ));
            }
            u32::from_le_bytes(page[4..8].try_into().map_err(|_| {
                StorageError::InvalidCatalog("free-page list entry is truncated".to_owned())
            })?)
        };
        self.free_page_head = next_page;
        self.get_page(page_num)?.fill(0);
        Ok(page_num)
    }

    pub fn free_page(&mut self, page_num: usize) -> Result<(), StorageError> {
        if page_num == 0 || page_num >= self.num_pages {
            return Err(StorageError::InvalidCatalog(
                "cannot free a page outside the allocated data-page range".to_owned(),
            ));
        }
        let current_head = self.free_page_head;
        let page = self.get_page(page_num)?;
        if &page[..4] == FREE_PAGE_MAGIC {
            return Err(StorageError::InvalidCatalog(
                "page is already in the free-page list".to_owned(),
            ));
        }
        page.fill(0);
        page[..4].copy_from_slice(FREE_PAGE_MAGIC);
        page[4..8].copy_from_slice(&current_head.to_le_bytes());
        self.free_page_head =
            u32::try_from(page_num).map_err(|_| StorageError::PageLimitExceeded {
                requested: page_num,
                max_pages: TABLE_MAX_PAGES,
            })?;
        Ok(())
    }

    pub fn get_two_pages_mut(
        &mut self,
        idx1: usize,
        idx2: usize,
    ) -> Result<(&mut Page, &mut Page), StorageError> {
        if idx1 == idx2 {
            return Err(StorageError::SamePagePair { page: idx1 });
        }

        if idx1 >= TABLE_MAX_PAGES {
            return Err(StorageError::PageLimitExceeded {
                requested: idx1,
                max_pages: TABLE_MAX_PAGES,
            });
        }

        if idx2 >= TABLE_MAX_PAGES {
            return Err(StorageError::PageLimitExceeded {
                requested: idx2,
                max_pages: TABLE_MAX_PAGES,
            });
        }

        let [first, second] = self.pages.get_disjoint_mut([&idx1, &idx2]);

        match (first, second) {
            (Some(first), Some(second)) => Ok((first, second)),
            (None, _) => Err(StorageError::PageNotLoaded { page: idx1 }),
            (_, None) => Err(StorageError::PageNotLoaded { page: idx2 }),
        }
    }
}
