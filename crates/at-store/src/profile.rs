use super::vault::{Address, Vault, CONTACT, IDENTITY, OUTBOUND, REVOKED, SESSION};
use aigis_native::{erase_bytes, SecretBytes};
use at_protocol::{
    wire::{Digest, Direction, HandshakeId, SessionId},
    Activation, IdentityId, InvitePreview, OutboundRecord, Pairing, PairingView, Peer,
    PreparedMessage, SessionInfo, State, Viewed,
};
use std::{
    collections::HashMap,
    fmt::Write as _,
    io,
    path::{Path, PathBuf},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Locked,
    Exists,
    Path,
    Protection,
    Format,
    Conflict,
    Unavailable,
    Sql(i32),
    InvalidContact,
    Protocol(at_protocol::Error),
}

impl From<at_protocol::Error> for Error {
    fn from(error: at_protocol::Error) -> Self {
        Self::Protocol(error)
    }
}
impl From<aigis_native::Error> for Error {
    fn from(error: aigis_native::Error) -> Self {
        Self::Protocol(error.into())
    }
}

#[derive(Clone, Default)]
pub struct ContactSettings {
    pub alias: String,
    pub pinned: bool,
    pub groups: Vec<String>,
}

impl ContactSettings {
    pub fn with_alias(alias: String) -> Self {
        Self {
            alias,
            pinned: false,
            groups: Vec::new(),
        }
    }

    fn validate(&self) -> Result<(), Error> {
        if self.alias.len() > 256
            || self.alias.chars().any(char::is_control)
            || self.groups.len() > 16
            || self.groups.iter().enumerate().any(|(i, group)| {
                group.is_empty()
                    || group.len() > 128
                    || group.chars().any(char::is_control)
                    || self.groups[..i].contains(group)
            })
        {
            return Err(Error::InvalidContact);
        }
        Ok(())
    }
}

impl Drop for ContactSettings {
    fn drop(&mut self) {
        erase_bytes(&mut std::mem::take(&mut self.alias).into_bytes());
        for group in self.groups.drain(..) {
            erase_bytes(&mut group.into_bytes());
        }
    }
}

struct Contact {
    id: IdentityId,
    sid: SessionId,
    revision: u64,
    verified_at: u64,
    last_used: u64,
    settings: ContactSettings,
}

pub struct ContactView {
    pub id: IdentityId,
    pub sid: SessionId,
    pub revision: u64,
    pub fingerprint_suffix: String,
    pub display_name: String,
    pub settings: ContactSettings,
    pub verified_at: u64,
    pub last_used: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Target {
    pub sid: SessionId,
    pub revision: u64,
}

pub struct Prepared {
    target: Target,
    packet: PreparedMessage,
}

pub struct Deletion {
    id: IdentityId,
    target: Target,
}

struct Unlocked {
    peer: Peer,
    vault: Vault,
    created: u64,
    contacts: HashMap<IdentityId, Contact>,
    pending_settings: HashMap<HandshakeId, ContactSettings>,
}

pub struct Profile {
    path: PathBuf,
    unlocked: Option<Unlocked>,
}

impl Profile {
    /// Explicit creation fails if the path already exists, even when it is corrupt.
    pub fn create(path: &Path) -> Result<Self, Error> {
        let path = std::path::absolute(path).map_err(|_| Error::Path)?;
        let peer = Peer::new()?;
        let created = now()?;
        let record = peer.identity_for_storage(created)?;
        let vault = Vault::create(&path, &record)?;
        Ok(Self {
            path,
            unlocked: Some(Unlocked {
                peer,
                vault,
                created,
                contacts: HashMap::new(),
                pending_settings: HashMap::new(),
            }),
        })
    }

    /// Select an existing profile without decrypting it. The caller must unlock explicitly.
    pub fn existing(path: &Path) -> Result<Self, Error> {
        Ok(Self {
            path: std::path::absolute(path).map_err(|_| Error::Path)?,
            unlocked: None,
        })
    }

    pub fn lock(&mut self) {
        self.unlocked = None;
    }

    pub fn unlock(&mut self) -> Result<(), Error> {
        if self.unlocked.is_some() {
            return self.state().map(|_| ());
        }
        self.unlocked = Some(Unlocked::load(&self.path)?);
        Ok(())
    }

    fn state(&self) -> Result<&Unlocked, Error> {
        let state = self.unlocked.as_ref().ok_or(Error::Locked)?;
        state.vault.current()?;
        Ok(state)
    }

    fn state_mut(&mut self) -> Result<&mut Unlocked, Error> {
        let state = self.unlocked.as_mut().ok_or(Error::Locked)?;
        state.vault.current()?;
        state.prune(Instant::now());
        Ok(state)
    }

    pub fn identity(&self) -> Result<(IdentityId, u64), Error> {
        let state = self.state()?;
        Ok((state.peer.identity(), state.created))
    }

    /// Make a coherent encrypted snapshot, including committed WAL frames. Authentication
    /// is checked against the current system account before publishing without replacement.
    pub fn backup_verified(&self, destination: &Path) -> Result<(), Error> {
        use std::fs;
        let original = self.identity()?;
        let parent = destination.parent().ok_or(Error::Path)?;
        let name = format!(".snapshot-{}", hex(&aigis_native::random::<16>()?));
        let scratch = parent.join(name);
        let mut options = fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        drop(options.open(&scratch).map_err(|_| Error::Path)?);
        let result = (|| {
            self.state()?.vault.snapshot_into(&scratch)?;
            // Only this invocation owns the closed, checkpointed scratch DB.
            // Reopen it without any sidecars to verify the exact standalone file.
            for file in sidecars(&scratch) {
                match fs::remove_file(file) {
                    Ok(()) => (),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    Err(_) => return Err(Error::Path),
                }
            }
            let mut copy = Profile::existing(&scratch)?;
            copy.unlock()?;
            if copy.identity()? != original {
                return Err(Error::Conflict);
            }
            copy.lock();
            self.state()?;
            if sidecars(destination).any(|p| p.symlink_metadata().is_ok()) {
                return Err(Error::Conflict);
            }
            fs::File::options()
                .write(true)
                .open(&scratch)
                .and_then(|f| f.sync_all())
                .map_err(|_| Error::Path)?;
            fs::hard_link(&scratch, destination).map_err(|e| match e.kind() {
                io::ErrorKind::AlreadyExists => Error::Exists,
                _ => Error::Path,
            })
        })();
        let _ = fs::remove_file(&scratch);
        for file in sidecars(&scratch) {
            let _ = fs::remove_file(file);
        }
        result
    }

    pub fn next_expiry(&self) -> Option<Instant> {
        self.unlocked
            .as_ref()
            .and_then(|state| state.peer.next_expiry())
    }

    pub fn expire(&mut self, now: Instant) {
        if let Some(state) = self.unlocked.as_mut() {
            state.prune(now);
        }
    }

    pub fn create_invite(&mut self, intent: Pairing) -> Result<(HandshakeId, Vec<u8>), Error> {
        Ok(self.state_mut()?.peer.create_invite(intent)?)
    }

    pub fn preview_invite(&self, raw: &[u8]) -> Result<InvitePreview, Error> {
        Ok(self.state()?.peer.preview_invite(raw)?)
    }

    pub fn accept_invite(
        &mut self,
        raw: &[u8],
        reviewed: Digest,
        intent: Pairing,
    ) -> Result<(PairingView, Vec<u8>), Error> {
        Ok(self
            .state_mut()?
            .peer
            .accept_invite(raw, reviewed, intent)?)
    }

    pub fn accept_response(&mut self, raw: &[u8]) -> Result<PairingView, Error> {
        Ok(self.state_mut()?.peer.accept_response(raw)?)
    }

    pub fn saved_invite(&mut self, h: HandshakeId) -> Result<&[u8], Error> {
        Ok(self.state_mut()?.peer.saved_invite(h)?)
    }

    pub fn saved_response(&mut self, h: HandshakeId) -> Result<&[u8], Error> {
        Ok(self.state_mut()?.peer.saved_response(h)?)
    }

    pub fn confirm(&mut self, h: HandshakeId, matches: bool) -> Result<State, Error> {
        let state = self.state_mut()?;
        let result = state.peer.confirm_identity(h, matches);
        state.prune(Instant::now());
        Ok(result?)
    }

    pub fn cancel(&mut self, h: HandshakeId) -> Result<(), Error> {
        let state = self.state_mut()?;
        state.peer.cancel(h)?;
        state.pending_settings.remove(&h);
        Ok(())
    }

    pub fn set_pending_contact(
        &mut self,
        h: HandshakeId,
        settings: ContactSettings,
    ) -> Result<(), Error> {
        settings.validate()?;
        let state = self.state_mut()?;
        state.peer.pending_status(h)?;
        state.pending_settings.insert(h, settings);
        Ok(())
    }

    pub fn session_state(&mut self, sid: SessionId) -> Result<State, Error> {
        Ok(self.state_mut()?.peer.state(sid)?)
    }

    pub fn target(&mut self, sid: SessionId) -> Result<Target, Error> {
        self.state_mut()?.target(sid)
    }

    pub fn prepare_direct(&mut self, target: Target, text: &str) -> Result<Prepared, Error> {
        let state = self.state_mut()?;
        if state.target(target.sid)? != target {
            return Err(Error::Conflict);
        }
        let packet = state.peer.prepare_direct(target.sid, text)?;
        Ok(Prepared { target, packet })
    }

    pub fn export_direct(
        &mut self,
        prepared: &Prepared,
        output: impl FnOnce(&[u8]) -> io::Result<()>,
    ) -> Result<(), Error> {
        let state = self.state_mut()?;
        if state.target(prepared.target.sid)? != prepared.target {
            return Err(Error::Conflict);
        }
        let info = state.peer.active_session(prepared.target.sid);
        let Unlocked {
            peer,
            vault,
            contacts,
            ..
        } = state;
        persist_result(|save_error| {
            peer.export_direct_with_commit(
                &prepared.packet,
                |record| {
                    note_storage(save_error, || {
                        let info = info.ok_or(Error::Format)?;
                        let contact = contacts.get_mut(&info.identity).ok_or(Error::Format)?;
                        let last_used = now()?;
                        let data = contact.encode(&contact.settings, last_used);
                        vault.edit(|vault, _| {
                            insert_outbound(vault, record)?;
                            vault
                                .update(vault.address(CONTACT, &contact.id, None)?, data.as_bytes())
                        })?;
                        contact.last_used = last_used;
                        Ok(())
                    })
                },
                output,
            )
        })
    }

    pub fn open_direct(
        &mut self,
        bytes: &[u8],
        still_requested: impl FnOnce() -> bool,
    ) -> Result<Viewed, Error> {
        let state = self.state_mut()?;
        let Unlocked {
            peer,
            vault,
            contacts,
            pending_settings,
            ..
        } = state;
        let viewed = persist_result(|save_error| {
            peer.open_direct_with_commit(bytes, still_requested, |activation| {
                note_storage(save_error, || {
                    let settings = pending_settings.get(&activation.handshake()).cloned();
                    let h = activation.handshake();
                    activate(vault, contacts, activation, settings)?;
                    pending_settings.remove(&h);
                    Ok(())
                })
            })
        })?;
        vault.current()?;
        Ok(viewed)
    }

    pub fn contacts(&self, query: &str, group: Option<&str>) -> Result<Vec<ContactView>, Error> {
        let state = self.state()?;
        let query = query.to_lowercase();
        let fingerprints: Vec<_> = state
            .contacts
            .values()
            .map(|contact| (contact, hex(&contact.id)))
            .collect();
        let mut result = Vec::new();
        for (contact, fingerprint) in &fingerprints {
            if group.is_some_and(|group| !contact.settings.groups.iter().any(|tag| tag == group)) {
                continue;
            }
            if !query.is_empty()
                && !contact.settings.alias.to_lowercase().contains(&query)
                && !fingerprint.contains(&query)
            {
                continue;
            }
            let suffix = fingerprint_suffix(
                fingerprint,
                fingerprints.iter().map(|(_, value)| value.as_str()),
            );
            let display_name = if contact.settings.alias.is_empty() {
                format!("联系人 · {}", suffix.to_uppercase())
            } else {
                contact.settings.alias.clone()
            };
            result.push(ContactView {
                id: contact.id,
                sid: contact.sid,
                revision: contact.revision,
                fingerprint_suffix: suffix.to_uppercase(),
                display_name,
                settings: contact.settings.clone(),
                verified_at: contact.verified_at,
                last_used: (contact.last_used != 0).then_some(contact.last_used),
            });
        }
        result.sort_by(|a, b| {
            b.settings
                .pinned
                .cmp(&a.settings.pinned)
                .then_with(|| b.last_used.cmp(&a.last_used))
                .then_with(|| a.display_name.cmp(&b.display_name))
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(result)
    }

    pub fn edit_contact(&mut self, id: IdentityId, settings: ContactSettings) -> Result<(), Error> {
        settings.validate()?;
        let state = self.state_mut()?;
        let contact = state.contacts.get_mut(&id).ok_or(Error::InvalidContact)?;
        let data = contact.encode(&settings, contact.last_used);
        state
            .vault
            .edit(|vault, _| vault.update(vault.address(CONTACT, &id, None)?, data.as_bytes()))?;
        contact.settings = settings;
        Ok(())
    }

    pub fn plan_delete(&self, id: IdentityId) -> Result<Deletion, Error> {
        let contact = self
            .state()?
            .contacts
            .get(&id)
            .ok_or(Error::InvalidContact)?;
        Ok(Deletion {
            id,
            target: Target {
                sid: contact.sid,
                revision: contact.revision,
            },
        })
    }

    /// The caller passes this token only after a separate explicit user confirmation.
    pub fn delete_confirmed(&mut self, deletion: Deletion) -> Result<(), Error> {
        let state = self.state_mut()?;
        let contact = state
            .contacts
            .get(&deletion.id)
            .ok_or(Error::InvalidContact)?;
        if contact.sid != deletion.target.sid || contact.revision != deletion.target.revision {
            return Err(Error::Conflict);
        }
        persist_result(|save_error| {
            state.peer.revoke_with_commit(deletion.target.sid, |info| {
                note_storage(save_error, || {
                    state.vault.edit(|vault, _| revoke(vault, info))
                })
            })
        })?;
        state.contacts.remove(&deletion.id);
        state.prune(Instant::now());
        state.vault.checkpoint_after_revocation();
        Ok(())
    }
}

impl Unlocked {
    fn load(path: &Path) -> Result<Self, Error> {
        let vault = Vault::open(path)?;
        let mut identity = None;
        let mut contacts = HashMap::new();
        let mut session_count = 0;
        vault.records(|address, raw| {
            if address.kind == IDENTITY {
                if identity.is_some() {
                    return Err(Error::Format);
                }
                same_address(address, vault.address(IDENTITY, b"identity", None)?)?;
                identity = Some(Peer::restore_identity(raw).map_err(|_| Error::Format)?);
                return Ok(());
            }
            let (peer, _) = identity.as_mut().ok_or(Error::Format)?;
            match address.kind {
                SESSION => {
                    let info = peer.restore_session(raw).map_err(|_| Error::Format)?;
                    same_address(address, vault.address(SESSION, &info.sid, Some(info.sid))?)?;
                    session_count += 1;
                }
                CONTACT => {
                    let contact = Contact::decode(raw)?;
                    same_address(address, vault.address(CONTACT, &contact.id, None)?)?;
                    let session = peer.active_session(contact.sid).ok_or(Error::Format)?;
                    if session.identity != contact.id
                        || contacts.insert(contact.id, contact).is_some()
                    {
                        return Err(Error::Format);
                    }
                }
                OUTBOUND => {
                    let record = decode_outbound(raw)?;
                    same_address(address, outbound_address(&vault, record)?)?;
                    peer.restore_outbound(record).map_err(|_| Error::Format)?;
                }
                REVOKED => {
                    if raw.len() != 48 {
                        return Err(Error::Format);
                    }
                    let sid: SessionId = raw[..16].try_into().expect("checked width");
                    same_address(address, vault.address(REVOKED, &sid, None)?)?;
                    peer.restore_revocation(sid).map_err(|_| Error::Format)?;
                }
                _ => return Err(Error::Format),
            }
            Ok(())
        })?;
        let (peer, created) = identity.ok_or(Error::Format)?;
        if session_count != contacts.len() {
            return Err(Error::Format);
        }
        Ok(Self {
            peer,
            vault,
            created,
            contacts,
            pending_settings: HashMap::new(),
        })
    }

    fn target(&mut self, sid: SessionId) -> Result<Target, Error> {
        self.peer.state(sid)?;
        let revision = match self.peer.active_session(sid) {
            Some(info) => {
                self.contacts
                    .get(&info.identity)
                    .ok_or(Error::Format)?
                    .revision
            }
            None => 0,
        };
        Ok(Target { sid, revision })
    }

    fn prune(&mut self, now: Instant) {
        self.peer.expire(now);
        self.pending_settings
            .retain(|h, _| self.peer.pending_status(*h).is_ok());
    }
}

impl Contact {
    fn encode(&self, settings: &ContactSettings, last_used: u64) -> SecretBytes {
        let len = 32
            + 16
            + 3 * 8
            + 1
            + 2
            + settings.alias.len()
            + 1
            + settings
                .groups
                .iter()
                .map(|group| 2 + group.len())
                .sum::<usize>();
        let mut bytes = SecretBytes::zeroed(len);
        let mut out = bytes.as_mut_bytes();
        fn put(out: &mut &mut [u8], bytes: &[u8]) {
            let (dest, rest) = std::mem::take(out).split_at_mut(bytes.len());
            dest.copy_from_slice(bytes);
            *out = rest;
        }
        put(&mut out, &self.id);
        put(&mut out, &self.sid);
        put(&mut out, &self.revision.to_be_bytes());
        put(&mut out, &self.verified_at.to_be_bytes());
        put(&mut out, &last_used.to_be_bytes());
        put(&mut out, &[u8::from(settings.pinned)]);
        put(&mut out, &(settings.alias.len() as u16).to_be_bytes());
        put(&mut out, settings.alias.as_bytes());
        put(&mut out, &[settings.groups.len() as u8]);
        for group in &settings.groups {
            put(&mut out, &(group.len() as u16).to_be_bytes());
            put(&mut out, group.as_bytes());
        }
        bytes
    }

    fn decode(mut raw: &[u8]) -> Result<Self, Error> {
        fn bytes<'a>(raw: &mut &'a [u8], count: usize) -> Result<&'a [u8], Error> {
            let (value, tail) = raw.split_at_checked(count).ok_or(Error::Format)?;
            *raw = tail;
            Ok(value)
        }
        fn array<const N: usize>(raw: &mut &[u8]) -> Result<[u8; N], Error> {
            bytes(raw, N)?.try_into().map_err(|_| Error::Format)
        }
        fn string(raw: &mut &[u8], max: usize) -> Result<String, Error> {
            let count = u16::from_be_bytes(array(raw)?) as usize;
            if count > max {
                return Err(Error::Format);
            }
            Ok(std::str::from_utf8(bytes(raw, count)?)
                .map_err(|_| Error::Format)?
                .to_owned())
        }

        let id = array(&mut raw)?;
        let sid = array(&mut raw)?;
        let revision = u64::from_be_bytes(array(&mut raw)?);
        let verified_at = u64::from_be_bytes(array(&mut raw)?);
        let last_used = u64::from_be_bytes(array(&mut raw)?);
        let pinned = match array(&mut raw)? {
            [0] => false,
            [1] => true,
            _ => return Err(Error::Format),
        };
        let mut settings = ContactSettings {
            alias: string(&mut raw, 256)?,
            pinned,
            groups: Vec::new(),
        };
        let [count] = array(&mut raw)?;
        if count > 16 {
            return Err(Error::Format);
        }
        for _ in 0..count {
            settings.groups.push(string(&mut raw, 128)?);
        }
        if !raw.is_empty() || revision == 0 || verified_at == 0 {
            return Err(Error::Format);
        }
        settings.validate().map_err(|_| Error::Format)?;
        Ok(Self {
            id,
            sid,
            revision,
            verified_at,
            last_used,
            settings,
        })
    }
}

fn activate(
    vault: &mut Vault,
    contacts: &mut HashMap<IdentityId, Contact>,
    activation: Activation<'_>,
    settings: Option<ContactSettings>,
) -> Result<(), Error> {
    let info = activation.session();
    let previous = activation.previous;
    let settings = settings
        .or_else(|| contacts.get(&info.identity).map(|old| old.settings.clone()))
        .unwrap_or_default();
    let now = now()?;
    let last_used = if activation.outbound().next().is_some() {
        now
    } else {
        0
    };
    let record = activation.session_for_storage()?;
    contacts.try_reserve(1).map_err(|_| Error::Unavailable)?;
    let contact = vault.edit(|vault, revision| {
        if let Some(previous) = previous {
            revoke(vault, previous)?;
        }
        let contact = Contact {
            id: info.identity,
            sid: info.sid,
            revision,
            verified_at: now,
            last_used,
            settings,
        };
        vault.insert(
            vault.address(SESSION, &info.sid, Some(info.sid))?,
            record.as_bytes(),
        )?;
        vault.insert(
            vault.address(CONTACT, &info.identity, None)?,
            contact.encode(&contact.settings, last_used).as_bytes(),
        )?;
        for record in activation.outbound() {
            insert_outbound(vault, record)?;
        }
        Ok(contact)
    })?;
    if let Some(previous) = previous {
        contacts.remove(&previous.identity);
        vault.checkpoint_after_revocation();
    }
    contacts.insert(contact.id, contact);
    Ok(())
}

fn revoke(vault: &Vault, old: SessionInfo) -> Result<(), Error> {
    vault.delete(vault.address(SESSION, &old.sid, Some(old.sid))?)?;
    vault.delete(vault.address(CONTACT, &old.identity, None)?)?;
    vault.delete_outbound(old.sid)?;
    let mut revoked = [0; 48];
    revoked[..16].copy_from_slice(&old.sid);
    revoked[16..].copy_from_slice(&old.identity);
    vault.insert(vault.address(REVOKED, &old.sid, None)?, &revoked)
}

fn outbound_address(vault: &Vault, record: OutboundRecord) -> Result<Address, Error> {
    let mut id = [0; 49];
    id[..32].copy_from_slice(&record.digest);
    id[32..48].copy_from_slice(&record.sid);
    id[48] = record.direction.byte();
    vault.address(OUTBOUND, &id, Some(record.sid))
}

fn insert_outbound(vault: &Vault, record: OutboundRecord) -> Result<(), Error> {
    let mut bytes = [0; 49];
    bytes[..16].copy_from_slice(&record.sid);
    bytes[16] = record.direction.byte();
    bytes[17..].copy_from_slice(&record.digest);
    vault.insert(outbound_address(vault, record)?, &bytes)
}

fn decode_outbound(raw: &[u8]) -> Result<OutboundRecord, Error> {
    if raw.len() != 49 {
        return Err(Error::Format);
    }
    let direction = match raw[16] {
        0 => Direction::AToB,
        1 => Direction::BToA,
        _ => return Err(Error::Format),
    };
    Ok(OutboundRecord {
        sid: raw[..16].try_into().expect("checked width"),
        direction,
        digest: raw[17..].try_into().expect("checked width"),
    })
}

fn same_address(observed: Address, expected: Address) -> Result<(), Error> {
    if observed == expected {
        Ok(())
    } else {
        Err(Error::Format)
    }
}

fn note_storage(
    slot: &mut Option<Error>,
    run: impl FnOnce() -> Result<(), Error>,
) -> Result<(), at_protocol::Error> {
    run().map_err(|error| {
        *slot = Some(error);
        at_protocol::Error::Storage
    })
}

fn persist_result<T>(
    run: impl FnOnce(&mut Option<Error>) -> Result<T, at_protocol::Error>,
) -> Result<T, Error> {
    let mut storage_error = None;
    run(&mut storage_error).map_err(|error| storage_error.unwrap_or_else(|| error.into()))
}

fn now() -> Result<u64, Error> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Unavailable)?
        .as_secs())
}

fn sidecars(path: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    ["-shm", "-wal", "-journal"].into_iter().map(|suffix| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    })
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(text, "{byte:02x}").expect("write to String");
    }
    text
}

fn fingerprint_suffix<'a>(
    fingerprint: &'a str,
    all: impl Iterator<Item = &'a str> + Clone,
) -> &'a str {
    for len in (8..64).step_by(4) {
        let suffix = &fingerprint[64 - len..];
        if !all
            .clone()
            .any(|other| fingerprint != other && other.ends_with(suffix))
        {
            return suffix;
        }
    }
    fingerprint
}

#[cfg(test)]
mod tests;
