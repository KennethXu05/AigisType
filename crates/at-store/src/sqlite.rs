use super::Error;
use std::{
    ffi::{c_char, c_int, c_void, CStr, CString},
    marker::PhantomData,
    path::Path,
    ptr::{null, null_mut, NonNull},
    slice,
    sync::OnceLock,
};

const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_DONE: c_int = 101;
const SQLITE_INTEGER: c_int = 1;
const SQLITE_TEXT: c_int = 3;
const SQLITE_BLOB: c_int = 4;
const SQLITE_OPEN_READWRITE: c_int = 2;
const SQLITE_OPEN_PRIVATECACHE: c_int = 0x0004_0000;
#[cfg(windows)]
const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(path: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> c_int;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
}

type Handle = *mut c_void;
type Destructor = Option<unsafe extern "C" fn(*mut c_void)>;

macro_rules! exports {
    ($($field:ident: $name:ident => unsafe extern "C" fn($($arg:ty),*) -> $ret:ty),+ $(,)?) => {
        struct Sqlite { $($field: unsafe extern "C" fn($($arg),*) -> $ret),+ }
        impl Sqlite {
            #[cfg(target_os = "macos")]
            fn load() -> Result<Self, Error> {
                #[link(name = "sqlite3")]
                unsafe extern "C" {
                    $(fn $name($(_: $arg),*) -> $ret;)+
                }
                Ok(Self { $($field: $name),+ })
            }
            #[cfg(windows)]
            fn resolve(module: Handle) -> Result<Self, Error> {
                Ok(Self {
                    $($field: {
                        let name = concat!(stringify!($name), "\0");
                        // SAFETY: module is loaded and the symbol name is terminated.
                        let symbol = unsafe { GetProcAddress(module, name.as_ptr().cast()) };
                        if symbol.is_null() {
                            return Err(Error::Unavailable);
                        }
                        // SAFETY: exported SQLite C ABI in the Windows system library.
                        unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($arg),*) -> $ret>(symbol) }
                    }),+
                })
            }
        }
    };
}

exports! {
    open: sqlite3_open_v2 => unsafe extern "C" fn(*const c_char, *mut Handle, c_int, *const c_char) -> c_int,
    backup_init: sqlite3_backup_init => unsafe extern "C" fn(Handle, *const c_char, Handle, *const c_char) -> Handle,
    backup_step: sqlite3_backup_step => unsafe extern "C" fn(Handle, c_int) -> c_int,
    backup_finish: sqlite3_backup_finish => unsafe extern "C" fn(Handle) -> c_int,
    close: sqlite3_close_v2 => unsafe extern "C" fn(Handle) -> c_int,
    prepare: sqlite3_prepare_v2 => unsafe extern "C" fn(Handle, *const c_char, c_int, *mut Handle, *mut *const c_char) -> c_int,
    finalize: sqlite3_finalize => unsafe extern "C" fn(Handle) -> c_int,
    step: sqlite3_step => unsafe extern "C" fn(Handle) -> c_int,
    bind_blob: sqlite3_bind_blob => unsafe extern "C" fn(Handle, c_int, *const c_void, c_int, Destructor) -> c_int,
    bind_int: sqlite3_bind_int64 => unsafe extern "C" fn(Handle, c_int, i64) -> c_int,
    column_type: sqlite3_column_type => unsafe extern "C" fn(Handle, c_int) -> c_int,
    column_int: sqlite3_column_int64 => unsafe extern "C" fn(Handle, c_int) -> i64,
    column_blob: sqlite3_column_blob => unsafe extern "C" fn(Handle, c_int) -> *const c_void,
    column_text: sqlite3_column_text => unsafe extern "C" fn(Handle, c_int) -> *const u8,
    column_len: sqlite3_column_bytes => unsafe extern "C" fn(Handle, c_int) -> c_int,
    timeout: sqlite3_busy_timeout => unsafe extern "C" fn(Handle, c_int) -> c_int,
    changes: sqlite3_changes => unsafe extern "C" fn(Handle) -> c_int,
    version: sqlite3_libversion => unsafe extern "C" fn() -> *const c_char,
}

#[cfg(windows)]
impl Sqlite {
    fn load() -> Result<Self, Error> {
        let name: Vec<u16> = "winsqlite3.dll".encode_utf16().chain([0]).collect();
        // SAFETY: terminated UTF-16 name and search restricted to System32.
        let module =
            unsafe { LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if module.is_null() {
            return Err(Error::Unavailable);
        }
        let resolved = Self::resolve(module);
        if resolved.is_err() {
            // SAFETY: this load's reference has not escaped.
            unsafe { FreeLibrary(module) };
        }
        // The successful module reference lives as long as the cached API.
        resolved
    }
}

fn api() -> Result<&'static Sqlite, Error> {
    static SQL: OnceLock<Result<Sqlite, Error>> = OnceLock::new();
    SQL.get_or_init(Sqlite::load)
        .as_ref()
        .map_err(|error| *error)
}

pub fn version() -> Result<&'static str, Error> {
    // SAFETY: SQLite owns a permanent, terminated version string.
    unsafe { CStr::from_ptr((api()?.version)()) }
        .to_str()
        .map_err(|_| Error::Unavailable)
}

fn check(code: c_int) -> Result<(), Error> {
    if code == SQLITE_OK {
        Ok(())
    } else {
        Err(Error::Sql(code))
    }
}

pub(crate) struct Db {
    handle: NonNull<c_void>,
    sqlite: &'static Sqlite,
}

impl Db {
    pub(crate) fn open(path: &Path) -> Result<Self, Error> {
        let sqlite = api()?;
        let file = CString::new(path.to_str().ok_or(Error::Path)?).map_err(|_| Error::Path)?;
        let mut handle = null_mut();
        // SAFETY: ordinary UTF-8 file name, no URI or CREATE flag, and a writable out pointer.
        let code = unsafe {
            (sqlite.open)(
                file.as_ptr(),
                &mut handle,
                SQLITE_OPEN_READWRITE | SQLITE_OPEN_PRIVATECACHE,
                null(),
            )
        };
        if code != SQLITE_OK {
            if !handle.is_null() {
                // SAFETY: open_v2 can allocate a handle even if it reports an error.
                unsafe { (sqlite.close)(handle) };
            }
            return Err(Error::Sql(code));
        }
        let db = Self {
            handle: NonNull::new(handle).ok_or(Error::Unavailable)?,
            sqlite,
        };
        // SAFETY: live handle dedicated to this owner.
        check(unsafe { (sqlite.timeout)(db.handle.as_ptr(), 1500) })?;
        Ok(db)
    }

    pub(crate) fn snapshot_into(&self, dst: &Db) -> Result<(), Error> {
        let main = c"main".as_ptr();
        // SAFETY: different, live connections. No statement uses dst before finish.
        unsafe {
            let copy =
                (self.sqlite.backup_init)(dst.handle.as_ptr(), main, self.handle.as_ptr(), main);
            if copy.is_null() {
                return Err(Error::Unavailable);
            }
            let result = (self.sqlite.backup_step)(copy, -1);
            check((self.sqlite.backup_finish)(copy))?;
            if result != SQLITE_DONE {
                return Err(Error::Sql(result));
            }
        }
        Ok(())
    }

    pub(crate) fn prepare<'a>(&'a self, sql: &CStr) -> Result<Stmt<'a>, Error> {
        let mut handle = null_mut();
        // SAFETY: SQL is terminated, SQLite compiles it during the call, and out is writable.
        check(unsafe {
            (self.sqlite.prepare)(
                self.handle.as_ptr(),
                sql.as_ptr(),
                -1,
                &mut handle,
                null_mut(),
            )
        })?;
        Ok(Stmt {
            handle: NonNull::new(handle).ok_or(Error::Unavailable)?,
            sqlite: self.sqlite,
            row: false,
            _borrow: PhantomData,
        })
    }

    pub(crate) fn run(&self, sql: &CStr) -> Result<(), Error> {
        self.prepare(sql)?.done()
    }

    pub(crate) fn changes(&self) -> c_int {
        // SAFETY: live connection; this wrapper does not share it between threads.
        unsafe { (self.sqlite.changes)(self.handle.as_ptr()) }
    }

    pub(crate) fn transaction<R>(
        &self,
        immediate: bool,
        run: impl FnOnce() -> Result<R, Error>,
    ) -> Result<R, Error> {
        self.run(if immediate {
            c"BEGIN IMMEDIATE"
        } else {
            c"BEGIN"
        })?;
        struct Rollback<'a>(&'a Db, bool);
        impl Drop for Rollback<'_> {
            fn drop(&mut self) {
                if self.1 {
                    let _ = self.0.run(c"ROLLBACK");
                }
            }
        }
        let mut txn = Rollback(self, true);
        let value = run()?;
        self.run(c"COMMIT")?;
        txn.1 = false;
        Ok(value)
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        // SAFETY: owned handle. Prepared statements borrow the connection.
        unsafe { (self.sqlite.close)(self.handle.as_ptr()) };
    }
}

pub(crate) struct Stmt<'a> {
    handle: NonNull<c_void>,
    sqlite: &'static Sqlite,
    row: bool,
    _borrow: PhantomData<&'a Db>,
}

impl<'a> Stmt<'a> {
    pub(crate) fn bind_blob(&mut self, index: c_int, bytes: &'a [u8]) -> Result<(), Error> {
        let len = c_int::try_from(bytes.len()).map_err(|_| Error::Format)?;
        // SAFETY: SQLITE_STATIC borrows bytes for the entire lifetime of this statement.
        check(unsafe {
            (self.sqlite.bind_blob)(
                self.handle.as_ptr(),
                index,
                bytes.as_ptr().cast(),
                len,
                None,
            )
        })
    }

    pub(crate) fn bind_int(&mut self, index: c_int, value: i64) -> Result<(), Error> {
        // SAFETY: live statement, integer passed by value.
        check(unsafe { (self.sqlite.bind_int)(self.handle.as_ptr(), index, value) })
    }

    pub(crate) fn next(&mut self) -> Result<bool, Error> {
        self.row = false;
        // SAFETY: live prepared statement and all bound SQLite-static slices are still borrowed.
        match unsafe { (self.sqlite.step)(self.handle.as_ptr()) } {
            SQLITE_ROW => {
                self.row = true;
                Ok(true)
            }
            SQLITE_DONE => Ok(false),
            code => Err(Error::Sql(code)),
        }
    }

    pub(crate) fn done(&mut self) -> Result<(), Error> {
        if self.next()? {
            Err(Error::Format)
        } else {
            Ok(())
        }
    }

    fn require_type(&self, index: c_int, kind: c_int) -> Result<(), Error> {
        // SAFETY: short-circuits unless the statement is positioned on a row.
        if self.row && unsafe { (self.sqlite.column_type)(self.handle.as_ptr(), index) } == kind {
            Ok(())
        } else {
            Err(Error::Format)
        }
    }

    pub(crate) fn integer(&self, index: c_int) -> Result<i64, Error> {
        self.require_type(index, SQLITE_INTEGER)?;
        // SAFETY: integer column of the current row.
        Ok(unsafe { (self.sqlite.column_int)(self.handle.as_ptr(), index) })
    }

    fn bytes(&self, index: c_int, kind: c_int, max: usize) -> Result<&[u8], Error> {
        self.require_type(index, kind)?;
        // SAFETY: the matching getter precedes the length call. The slice borrows
        // the statement, so no step/finalize or implicit type conversion can invalidate it.
        let (ptr, len) = unsafe {
            let ptr = if kind == SQLITE_BLOB {
                (self.sqlite.column_blob)(self.handle.as_ptr(), index).cast::<u8>()
            } else {
                (self.sqlite.column_text)(self.handle.as_ptr(), index)
            };
            (ptr, (self.sqlite.column_len)(self.handle.as_ptr(), index))
        };
        if ptr.is_null() || len <= 0 || len as usize > max {
            return Err(Error::Format);
        }
        Ok(unsafe { slice::from_raw_parts(ptr, len as usize) })
    }

    pub(crate) fn blob(&self, index: c_int, max: usize) -> Result<&[u8], Error> {
        self.bytes(index, SQLITE_BLOB, max)
    }

    pub(crate) fn text(&self, index: c_int, max: usize) -> Result<&str, Error> {
        std::str::from_utf8(self.bytes(index, SQLITE_TEXT, max)?).map_err(|_| Error::Format)
    }
}

impl Drop for Stmt<'_> {
    fn drop(&mut self) {
        // SAFETY: sole owner of this statement handle.
        unsafe { (self.sqlite.finalize)(self.handle.as_ptr()) };
    }
}
