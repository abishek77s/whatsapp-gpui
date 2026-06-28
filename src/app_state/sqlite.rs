use std::{
    ffi::{CStr, CString},
    os::raw::{c_char, c_int},
    path::Path,
    ptr,
};

use libsqlite3_sys as sqlite;

pub(super) struct SqliteConnection {
    raw: *mut sqlite::sqlite3,
}

impl SqliteConnection {
    pub(super) fn open(path: &Path) -> Result<Self, String> {
        let path = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| "SQLite path contains a NUL byte".to_string())?;
        let mut raw = ptr::null_mut();
        let flags = sqlite::SQLITE_OPEN_READWRITE
            | sqlite::SQLITE_OPEN_CREATE
            | sqlite::SQLITE_OPEN_FULLMUTEX;
        let result =
            unsafe { sqlite::sqlite3_open_v2(path.as_ptr(), &mut raw, flags, ptr::null()) };
        if result != sqlite::SQLITE_OK {
            let message = sqlite_error(raw);
            if !raw.is_null() {
                unsafe {
                    sqlite::sqlite3_close(raw);
                }
            }
            return Err(message);
        }
        Ok(Self { raw })
    }

    pub(super) fn ensure_cache_table(&self) -> Result<(), String> {
        self.execute(
            "CREATE TABLE IF NOT EXISTS app_cache (
                key TEXT PRIMARY KEY NOT NULL,
                value BLOB NOT NULL,
                updated_at INTEGER NOT NULL DEFAULT (unixepoch())
            )",
        )
    }

    pub(super) fn load_cache(&self, key: &str) -> Result<Option<Vec<u8>>, String> {
        let statement = self.prepare("SELECT value FROM app_cache WHERE key = ?1")?;
        statement.bind_text(1, key)?;

        match statement.step()? {
            sqlite::SQLITE_ROW => statement.column_blob(0).map(Some),
            sqlite::SQLITE_DONE => Ok(None),
            code => Err(format!("SQLite query failed with code {code}")),
        }
    }

    pub(super) fn save_cache(&self, key: &str, data: &[u8]) -> Result<(), String> {
        let statement = self.prepare(
            "INSERT INTO app_cache (key, value, updated_at)
             VALUES (?1, ?2, unixepoch())
             ON CONFLICT(key) DO UPDATE SET
                value = excluded.value,
                updated_at = excluded.updated_at",
        )?;
        statement.bind_text(1, key)?;
        statement.bind_blob(2, data)?;

        match statement.step()? {
            sqlite::SQLITE_DONE => Ok(()),
            code => Err(format!("SQLite write failed with code {code}")),
        }
    }

    fn execute(&self, sql: &str) -> Result<(), String> {
        let sql =
            CString::new(sql).map_err(|_| "SQLite statement contains a NUL byte".to_string())?;
        let mut error = ptr::null_mut();
        let result = unsafe {
            sqlite::sqlite3_exec(self.raw, sql.as_ptr(), None, ptr::null_mut(), &mut error)
        };
        if result == sqlite::SQLITE_OK {
            return Ok(());
        }

        let message = if error.is_null() {
            sqlite_error(self.raw)
        } else {
            let message = unsafe { CStr::from_ptr(error) }
                .to_string_lossy()
                .into_owned();
            unsafe {
                sqlite::sqlite3_free(error.cast());
            }
            message
        };
        Err(message)
    }

    fn prepare(&self, sql: &str) -> Result<SqliteStatement<'_>, String> {
        let sql =
            CString::new(sql).map_err(|_| "SQLite statement contains a NUL byte".to_string())?;
        let mut raw = ptr::null_mut();
        let result = unsafe {
            sqlite::sqlite3_prepare_v2(self.raw, sql.as_ptr(), -1, &mut raw, ptr::null_mut())
        };
        if result != sqlite::SQLITE_OK {
            return Err(sqlite_error(self.raw));
        }
        Ok(SqliteStatement {
            raw,
            connection: self,
        })
    }
}

impl Drop for SqliteConnection {
    fn drop(&mut self) {
        unsafe {
            sqlite::sqlite3_close(self.raw);
        }
    }
}

struct SqliteStatement<'db> {
    raw: *mut sqlite::sqlite3_stmt,
    connection: &'db SqliteConnection,
}

impl SqliteStatement<'_> {
    fn bind_text(&self, index: c_int, value: &str) -> Result<(), String> {
        let value =
            CString::new(value).map_err(|_| "SQLite text value contains a NUL byte".to_string())?;
        let result = unsafe {
            sqlite::sqlite3_bind_text(
                self.raw,
                index,
                value.as_ptr(),
                -1,
                sqlite::SQLITE_TRANSIENT(),
            )
        };
        self.check(result)
    }

    fn bind_blob(&self, index: c_int, value: &[u8]) -> Result<(), String> {
        let length: c_int = value
            .len()
            .try_into()
            .map_err(|_| "SQLite blob value is too large".to_string())?;
        let result = unsafe {
            sqlite::sqlite3_bind_blob(
                self.raw,
                index,
                value.as_ptr().cast(),
                length,
                sqlite::SQLITE_TRANSIENT(),
            )
        };
        self.check(result)
    }

    fn step(&self) -> Result<c_int, String> {
        let result = unsafe { sqlite::sqlite3_step(self.raw) };
        match result {
            sqlite::SQLITE_ROW | sqlite::SQLITE_DONE => Ok(result),
            code => Err(format!(
                "{} (code {code})",
                sqlite_error(self.connection.raw)
            )),
        }
    }

    fn column_blob(&self, index: c_int) -> Result<Vec<u8>, String> {
        let length = unsafe { sqlite::sqlite3_column_bytes(self.raw, index) };
        if length < 0 {
            return Err("SQLite returned a negative blob length".to_string());
        }
        let data = unsafe { sqlite::sqlite3_column_blob(self.raw, index) };
        if data.is_null() {
            return Ok(Vec::new());
        }
        let length: usize = length
            .try_into()
            .map_err(|_| "SQLite blob length is too large".to_string())?;
        let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), length) };
        Ok(bytes.to_vec())
    }

    fn check(&self, result: c_int) -> Result<(), String> {
        if result == sqlite::SQLITE_OK {
            Ok(())
        } else {
            Err(sqlite_error(self.connection.raw))
        }
    }
}

impl Drop for SqliteStatement<'_> {
    fn drop(&mut self) {
        unsafe {
            sqlite::sqlite3_finalize(self.raw);
        }
    }
}

fn sqlite_error(raw: *mut sqlite::sqlite3) -> String {
    if raw.is_null() {
        return "SQLite error".to_string();
    }
    let message = unsafe { sqlite::sqlite3_errmsg(raw) };
    if message.is_null() {
        "SQLite error".to_string()
    } else {
        unsafe { CStr::from_ptr(message.cast::<c_char>()) }
            .to_string_lossy()
            .into_owned()
    }
}
