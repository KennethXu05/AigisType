use super::{sqlite::Db, Error};
use aigis_native::{random, Crypto, LocalKeys, Plaintext, SecretBytes};
use at_platform::protection::{protect_current_user, unprotect_current_user};
use std::{ffi::CStr, fs::OpenOptions, io, path::Path};

pub(crate) const IDENTITY: i64 = 1;
pub(crate) const SESSION: i64 = 2;
pub(crate) const CONTACT: i64 = 3;
pub(crate) const OUTBOUND: i64 = 4;
pub(crate) const REVOKED: i64 = 5;
const NONCE: usize = 24;
const MAX_ENVELOPE: usize = 16_384;
const MAX_ROW: usize = 8192;
const GLOBAL: [u8; 32] = [0; 32];

const HEADER: &CStr = c"CREATE TABLE header(slot INTEGER PRIMARY KEY CHECK(slot=1), format INTEGER NOT NULL CHECK(format=1), generation INTEGER NOT NULL CHECK(generation>0), wrapped BLOB NOT NULL)";
const RECORDS: &CStr = c"CREATE TABLE records(kind INTEGER NOT NULL CHECK(kind BETWEEN 1 AND 5), token BLOB NOT NULL CHECK(length(token)=32), scope BLOB NOT NULL CHECK(length(scope)=32), box BLOB NOT NULL, PRIMARY KEY(kind,token)) WITHOUT ROWID";
const SCOPES: &CStr = c"CREATE INDEX record_scopes ON records(kind,scope)";

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct Address {
    pub kind: i64,
    token: [u8; 32],
    scope: [u8; 32],
}

impl Address {
    fn aad(self) -> Vec<u8> {
        let mut bytes = b"AigisType/local/1/records".to_vec();
        bytes.extend(self.kind.to_be_bytes());
        bytes.extend(self.token);
        bytes.extend(self.scope);
        bytes
    }
}

pub(crate) struct Vault {
    db: Db,
    keys: LocalKeys,
    generation: i64,
}

impl Vault {
    pub(crate) fn create(path: &Path, identity: &SecretBytes) -> Result<Self, Error> {
        match OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(file) => drop(file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                return Err(Error::Exists)
            }
            Err(_) => return Err(Error::Path),
        }
        let result = Self::initialize(path, identity);
        if result.is_err() {
            // Only the fresh file reserved by create_new is ours.
            let _ = std::fs::remove_file(path);
        }
        result
    }

    fn initialize(path: &Path, identity: &SecretBytes) -> Result<Self, Error> {
        let master = SecretBytes::random(32)?;
        let wrapped = protect_current_user(master.as_bytes()).map_err(|_| Error::Protection)?;
        let result = Self::commit_new(path, identity, &master, &wrapped);
        #[cfg(target_os = "macos")]
        if result.is_err() {
            at_platform::protection::discard_uncommitted(&wrapped)
                .map_err(|_| Error::Protection)?;
        }
        result
    }

    fn commit_new(
        path: &Path,
        identity: &SecretBytes,
        master: &SecretBytes,
        wrapped: &[u8],
    ) -> Result<Self, Error> {
        let keys = Crypto::new()?.local_keys(master)?;
        let db = Db::open(path)?;
        configure(&db)?;
        let mut mode = db.prepare(c"PRAGMA journal_mode=WAL")?;
        if !mode.next()? || mode.text(0, 8)? != "wal" || mode.next()? {
            return Err(Error::Format);
        }
        drop(mode);
        let vault = Self {
            db,
            keys,
            generation: 1,
        };
        vault.db.transaction(true, || {
            vault.db.run(HEADER)?;
            vault.db.run(RECORDS)?;
            vault.db.run(SCOPES)?;
            let mut insert = vault.db.prepare(c"INSERT INTO header VALUES (1,1,1,?1)")?;
            insert.bind_blob(1, wrapped)?;
            insert.done()?;
            vault.insert(
                vault.address(IDENTITY, b"identity", None)?,
                identity.as_bytes(),
            )
        })?;
        Ok(vault)
    }

    pub(crate) fn open(path: &Path) -> Result<Self, Error> {
        let db = Db::open(path)?;
        configure(&db)?;
        let (generation, wrapped) = db.transaction(false, || {
            expect_one_text(&db, c"PRAGMA journal_mode", "wal")?;
            expect_one_text(&db, c"PRAGMA quick_check(1)", "ok")?;
            let mut schema = db.prepare(c"SELECT sql FROM sqlite_schema ORDER BY name")?;
            for expected in [HEADER, SCOPES, RECORDS] {
                if !schema.next()? || schema.text(0, 2048)?.as_bytes() != expected.to_bytes() {
                    return Err(Error::Format);
                }
            }
            if schema.next()? {
                return Err(Error::Format);
            }
            let mut header = db.prepare(c"SELECT slot,format,generation,wrapped FROM header")?;
            if !header.next()? || header.integer(0)? != 1 || header.integer(1)? != 1 {
                return Err(Error::Format);
            }
            let generation = header.integer(2)?;
            let wrapped = header.blob(3, MAX_ENVELOPE)?.to_vec();
            if generation <= 0 || header.next()? {
                return Err(Error::Format);
            }
            Ok((generation, wrapped))
        })?;
        let mut master = SecretBytes::zeroed(32);
        unprotect_current_user(&wrapped, master.as_mut_bytes()).map_err(|_| Error::Protection)?;
        let keys = Crypto::new()?.local_keys(&master)?;
        Ok(Self {
            db,
            keys,
            generation,
        })
    }

    pub(crate) fn snapshot_into(&self, path: &Path) -> Result<(), Error> {
        let dst = Db::open(path)?;
        configure(&dst)?;
        self.db.transaction(false, || {
            self.current()?;
            self.db.snapshot_into(&dst)
        })?;
        expect_one_text(&dst, c"PRAGMA journal_mode=WAL", "wal")?;
        // The exported snapshot must stand alone even when the platform keeps
        // empty WAL and shared-memory files after closing the last connection.
        let mut checkpoint = dst.prepare(c"PRAGMA main.wal_checkpoint(TRUNCATE)")?;
        if !checkpoint.next()?
            || checkpoint.integer(0)? != 0
            || checkpoint.integer(1)? != 0
            || checkpoint.integer(2)? != 0
            || checkpoint.next()?
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    pub(crate) fn current(&self) -> Result<(), Error> {
        let mut header = self
            .db
            .prepare(c"SELECT generation FROM header WHERE slot=1 AND format=1")?;
        if !header.next()? || header.integer(0)? != self.generation || header.next()? {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    pub(crate) fn edit<R>(
        &mut self,
        edit: impl FnOnce(&Self, u64) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let next = self.generation.checked_add(1).ok_or(Error::Format)?;
        let result = self.db.transaction(true, || {
            self.current()?;
            let result = edit(self, next as u64)?;
            let mut revision = self
                .db
                .prepare(c"UPDATE header SET generation=?1 WHERE slot=1 AND generation=?2")?;
            revision.bind_int(1, next)?;
            revision.bind_int(2, self.generation)?;
            revision.done()?;
            if self.db.changes() != 1 {
                return Err(Error::Conflict);
            }
            Ok(result)
        })?;
        self.generation = next;
        Ok(result)
    }

    pub(crate) fn address(
        &self,
        kind: i64,
        id: &[u8],
        session: Option<[u8; 16]>,
    ) -> Result<Address, Error> {
        let mut key = b"AigisType/local/1/row".to_vec();
        key.extend(kind.to_be_bytes());
        key.extend(id);
        let token = self.keys.index(&key)?;
        Ok(Address {
            kind,
            token,
            scope: match session {
                Some(sid) => self.scope(sid)?,
                None => GLOBAL,
            },
        })
    }

    fn scope(&self, sid: [u8; 16]) -> Result<[u8; 32], Error> {
        let mut key = b"AigisType/local/1/session-scope".to_vec();
        key.extend(sid);
        Ok(self.keys.index(&key)?)
    }

    fn seal(&self, address: Address, value: &[u8]) -> Result<Vec<u8>, Error> {
        if value.is_empty() || value.len() > MAX_ROW {
            return Err(Error::Format);
        }
        let nonce = random::<NONCE>()?;
        let mut encrypted = Vec::from(nonce);
        encrypted.extend(self.keys.seal(&nonce, value, &address.aad())?);
        Ok(encrypted)
    }

    fn open_box(&self, address: Address, encrypted: &[u8]) -> Result<Plaintext, Error> {
        let (nonce, msg) = encrypted.split_at_checked(NONCE).ok_or(Error::Format)?;
        self.keys
            .open(nonce.try_into().expect("fixed nonce"), msg, &address.aad())
            .map_err(|_| Error::Format)
    }

    pub(crate) fn insert(&self, address: Address, value: &[u8]) -> Result<(), Error> {
        let encrypted = self.seal(address, value)?;
        let mut stmt = self
            .db
            .prepare(c"INSERT INTO records(kind,token,scope,box) VALUES (?1,?2,?3,?4)")?;
        stmt.bind_int(1, address.kind)?;
        stmt.bind_blob(2, &address.token)?;
        stmt.bind_blob(3, &address.scope)?;
        stmt.bind_blob(4, &encrypted)?;
        stmt.done()
    }

    pub(crate) fn update(&self, address: Address, value: &[u8]) -> Result<(), Error> {
        let encrypted = self.seal(address, value)?;
        let mut stmt = self
            .db
            .prepare(c"UPDATE records SET box=?4 WHERE kind=?1 AND token=?2 AND scope=?3")?;
        stmt.bind_int(1, address.kind)?;
        stmt.bind_blob(2, &address.token)?;
        stmt.bind_blob(3, &address.scope)?;
        stmt.bind_blob(4, &encrypted)?;
        stmt.done()?;
        if self.db.changes() != 1 {
            return Err(Error::Format);
        }
        Ok(())
    }

    pub(crate) fn delete(&self, address: Address) -> Result<(), Error> {
        let mut stmt = self
            .db
            .prepare(c"DELETE FROM records WHERE kind=?1 AND token=?2 AND scope=?3")?;
        stmt.bind_int(1, address.kind)?;
        stmt.bind_blob(2, &address.token)?;
        stmt.bind_blob(3, &address.scope)?;
        stmt.done()?;
        if self.db.changes() != 1 {
            return Err(Error::Format);
        }
        Ok(())
    }

    pub(crate) fn delete_outbound(&self, sid: [u8; 16]) -> Result<(), Error> {
        let scope = self.scope(sid)?;
        let mut stmt = self
            .db
            .prepare(c"DELETE FROM records WHERE kind=?1 AND scope=?2")?;
        stmt.bind_int(1, OUTBOUND)?;
        stmt.bind_blob(2, &scope)?;
        stmt.done()
    }

    pub(crate) fn checkpoint_after_revocation(&self) {
        // The revocation is already committed. A reader may prevent truncation;
        // the ordinary SQLite lifecycle can checkpoint those encrypted frames later.
        if let Ok(mut checkpoint) = self.db.prepare(c"PRAGMA wal_checkpoint(TRUNCATE)") {
            let _ = checkpoint.next();
        }
    }

    pub(crate) fn records(
        &self,
        mut read: impl FnMut(Address, &[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.db.transaction(false, || {
            self.current()?;
            let mut stmt = self
                .db
                .prepare(c"SELECT kind,token,scope,box FROM records ORDER BY kind,token")?;
            while stmt.next()? {
                let address = Address {
                    kind: stmt.integer(0)?,
                    token: stmt.blob(1, 32)?.try_into().map_err(|_| Error::Format)?,
                    scope: stmt.blob(2, 32)?.try_into().map_err(|_| Error::Format)?,
                };
                let plain = self.open_box(address, stmt.blob(3, MAX_ROW + NONCE + 16)?)?;
                read(address, plain.as_bytes())?;
            }
            Ok(())
        })
    }
}

fn expect_one_text(db: &Db, sql: &CStr, expected: &str) -> Result<(), Error> {
    let mut stmt = db.prepare(sql)?;
    if !stmt.next()? || stmt.text(0, 128)? != expected || stmt.next()? {
        return Err(Error::Format);
    }
    Ok(())
}

fn configure(db: &Db) -> Result<(), Error> {
    for sql in [
        c"PRAGMA trusted_schema=OFF",
        c"PRAGMA temp_store=MEMORY",
        c"PRAGMA synchronous=FULL",
    ] {
        db.run(sql)?;
    }
    let mut secure = db.prepare(c"PRAGMA secure_delete=ON")?;
    if !secure.next()? || secure.integer(0)? != 1 || secure.next()? {
        return Err(Error::Format);
    }
    Ok(())
}
