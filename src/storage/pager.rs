use std::io::ErrorKind;
use crate::StorageError;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};

pub const PAGE_SIZE: usize = 4096;
pub const TABLE_MAX_PAGES: usize = 400;

type Page = Box<[u8; PAGE_SIZE]>;

pub struct Pager {
    pub file: File,
    pub file_length: usize,
    pub num_pages: usize,
    pub pages: Vec<Option<Page>>,
}

impl Pager {
    pub fn open(file_path: &str) -> Result<Self, StorageError> {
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
            pages: vec![None; TABLE_MAX_PAGES],
        })
    }
    pub fn get_page(&mut self, page_num: usize) -> Result<&mut Page, StorageError> {
        if page_num >= TABLE_MAX_PAGES {
            return Err(StorageError::PageLimitExceeded {
                requested: page_num,
                max_pages: TABLE_MAX_PAGES,
            });
        }

        if self.pages[page_num].is_none() {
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

            self.pages[page_num] = Some(page);

            if page_num >= self.num_pages {
                self.num_pages = page_num + 1;
            }
        }

        self.pages[page_num]
            .as_mut()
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

        let page = self.pages[page_num]
            .as_ref()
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

    pub fn get_two_pages_mut(
        &mut self,
        idx1: usize,
        idx2: usize,
    ) -> Result<(&mut Page, &mut Page), StorageError> {
        if idx1 == idx2 {
            return Err(StorageError::SamePagePair { page: idx1 });
        }

        self.get_page(idx1)?;
        self.get_page(idx2)?;

        if idx1 < idx2 {
            let (left, right) = self.pages.split_at_mut(idx2);
            let first = left[idx1]
                .as_mut()
                .ok_or(StorageError::PageNotLoaded { page: idx1 })?;
            let second = right[0]
                .as_mut()
                .ok_or(StorageError::PageNotLoaded { page: idx2 })?;
            Ok((first, second))
        } else {
            let (left, right) = self.pages.split_at_mut(idx1);
            let first = right[0]
                .as_mut()
                .ok_or(StorageError::PageNotLoaded { page: idx1 })?;
            let second = left[idx2]
                .as_mut()
                .ok_or(StorageError::PageNotLoaded { page: idx2 })?;
            Ok((first, second))
        }
    }
}

