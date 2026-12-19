use crate::{
    wire::{self, Digest, Direction, HandshakeId, Packet, SessionId},
    MAX_BODY,
};
use aigis_native::{
    self as native, AeadKey, Crypto, KemSecret, Plaintext, SharedSecret, SigningSecret, SIG_PUBLIC,
};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
    time::{Duration, Instant},
};

#[cfg(feature = "persistence")]
mod persistence;
#[cfg(test)]
mod tests;

pub type IdentityId = Digest;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Wire(wire::Error),
    Verification,
    Unavailable,
    Random,
    Unknown,
    Conflict,
    WrongState,
    InvalidBody,
    Output,
    Storage,
    Cancelled,
}

impl From<wire::Error> for Error {
    fn from(error: wire::Error) -> Self {
        Self::Wire(error)
    }
}
impl From<native::Error> for Error {
    fn from(error: native::Error) -> Self {
        match error {
            native::Error::Verification => Self::Verification,
            native::Error::Random => Self::Random,
            _ => Self::Unavailable,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    WaitResp,
    CheckA,
    CheckB,
    ReadyA,
    WaitFirstB,
    WaitReplyA,
    ActiveA,
    ActiveB,
}

impl State {
    pub const fn name(self) -> &'static str {
        match self {
            Self::WaitResp => "WAIT_RESP",
            Self::CheckA => "CHECK_A",
            Self::CheckB => "CHECK_B",
            Self::ReadyA => "READY_A",
            Self::WaitFirstB => "WAIT_FIRST_B",
            Self::WaitReplyA => "WAIT_REPLY_A",
            Self::ActiveA => "ACTIVE_A",
            Self::ActiveB => "ACTIVE_B",
        }
    }

    fn sends(self) -> bool {
        matches!(
            self,
            Self::ReadyA | Self::WaitReplyA | Self::ActiveA | Self::ActiveB
        )
    }

    fn receives(self) -> bool {
        matches!(
            self,
            Self::WaitFirstB | Self::WaitReplyA | Self::ActiveA | Self::ActiveB
        )
    }
}

#[derive(Clone, Copy)]
pub enum Pairing {
    New {
        expected: Option<IdentityId>,
    },
    Replace {
        previous: SessionId,
        expected: Option<IdentityId>,
    },
}

impl Pairing {
    fn previous(self) -> Option<SessionId> {
        match self {
            Self::New { .. } => None,
            Self::Replace { previous, .. } => Some(previous),
        }
    }
    fn expected(self) -> Option<IdentityId> {
        match self {
            Self::New { expected } | Self::Replace { expected, .. } => expected,
        }
    }
}

pub struct InvitePreview {
    pub h: HandshakeId,
    pub identity: IdentityId,
    pub file_hash: Digest,
}

#[derive(Clone, Copy)]
pub struct PairingView {
    pub h: HandshakeId,
    pub sid: SessionId,
    pub identity: IdentityId,
    pub check: Digest,
    pub state: State,
}

impl PairingView {
    pub fn safety_code(&self) -> String {
        let mut out = String::with_capacity(39);
        for (i, part) in self.check[..16].as_chunks::<2>().0.iter().enumerate() {
            if i > 0 {
                out.push(' ');
            }
            write!(out, "{:02X}{:02X}", part[0], part[1]).expect("write to String");
        }
        out
    }
}

struct Keys {
    dm_ab: AeadKey,
    dm_ba: AeadKey,
    // Prepared for G1. P1 exposes neither key nor group operations.
    _wrap_ab: AeadKey,
    _wrap_ba: AeadKey,
}

impl Keys {
    fn direct(&self, direction: Direction) -> &AeadKey {
        match direction {
            Direction::AToB => &self.dm_ab,
            Direction::BToA => &self.dm_ba,
        }
    }
}

struct Session {
    h: HandshakeId,
    sid: SessionId,
    identity: IdentityId,
    public_key: [u8; SIG_PUBLIC],
    direction: Direction,
    keys: Keys,
    outbound: HashSet<Digest>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SessionInfo {
    pub sid: SessionId,
    pub identity: IdentityId,
    pub direction: Direction,
}

impl Session {
    fn info(&self) -> SessionInfo {
        SessionInfo {
            sid: self.sid,
            identity: self.identity,
            direction: self.direction,
        }
    }
}

pub struct Activation<'a> {
    session: &'a Session,
    pub previous: Option<SessionInfo>,
}

impl Activation<'_> {
    pub fn handshake(&self) -> HandshakeId {
        self.session.h
    }

    pub fn session(&self) -> SessionInfo {
        self.session.info()
    }

    pub fn outbound(&self) -> impl Iterator<Item = OutboundRecord> + '_ {
        let SessionInfo { sid, direction, .. } = self.session();
        self.session
            .outbound
            .iter()
            .map(move |digest| OutboundRecord {
                sid,
                direction,
                digest: *digest,
            })
    }
}

#[derive(Clone, Copy)]
pub struct OutboundRecord {
    pub sid: SessionId,
    pub direction: Direction,
    pub digest: Digest,
}

struct Negotiated {
    session: Session,
    response: Vec<u8>,
    check: Digest,
    state: State,
}

impl Negotiated {
    fn view(&self) -> PairingView {
        PairingView {
            h: self.session.h,
            sid: self.session.sid,
            identity: self.session.identity,
            check: self.check,
            state: self.state,
        }
    }
}

enum Phase {
    Awaiting(KemSecret),
    Negotiated(Box<Negotiated>),
}

struct Pending {
    deadline: Instant,
    intent: Pairing,
    invite: Vec<u8>,
    phase: Phase,
}

impl Pending {
    fn known_peer(&self) -> Option<IdentityId> {
        match &self.phase {
            Phase::Awaiting(_) => self.intent.expected(),
            Phase::Negotiated(negotiated) => Some(negotiated.session.identity),
        }
    }
}

pub struct PreparedMessage {
    sid: SessionId,
    body: Vec<u8>,
    digest: Digest,
}

pub struct Viewed {
    plaintext: Plaintext,
    pub own: bool,
    pub identity: IdentityId,
}

impl Viewed {
    pub fn text(&self) -> &str {
        std::str::from_utf8(self.plaintext.as_bytes()).expect("UTF-8 validated before returning")
    }
}

pub struct Peer {
    crypto: Crypto,
    signing: SigningSecret,
    public: [u8; SIG_PUBLIC],
    id: IdentityId,
    pending: HashMap<HandshakeId, Pending>,
    active: HashMap<SessionId, Session>,
    revoked: HashSet<SessionId>,
}

const PAIRING_WINDOW: Duration = Duration::from_secs(24 * 60 * 60);

fn domain(label: &str, values: &[&[u8]]) -> Vec<u8> {
    let label = format!("AigisType/2/{label}");
    let mut result = Vec::new();
    wire::push_field(&mut result, label.as_bytes());
    for value in values {
        wire::push_field(&mut result, value);
    }
    result
}

fn identity_id(crypto: Crypto, public: &[u8; SIG_PUBLIC]) -> Result<IdentityId, Error> {
    Ok(crypto.sha256(&domain("id", &[public]))?)
}

fn derive(
    crypto: Crypto,
    initiator: &IdentityId,
    responder: &IdentityId,
    m1: &[u8],
    m2: &[u8],
    shared: SharedSecret,
) -> Result<(SessionId, Digest, Keys), Error> {
    let transcript = crypto.sha256(&domain("transcript", &[m1, m2]))?;
    let sid_full = crypto.sha256(&domain("sid", &[&transcript]))?;
    let sid = sid_full[..16].try_into().expect("16-byte SID");
    let check = crypto.sha256(&domain("check", &[&transcript]))?;
    let prk = crypto.extract(&transcript, &shared)?;
    drop(shared);
    let expand = |label| crypto.expand(&prk, &domain(label, &[&transcript, initiator, responder]));
    let keys = Keys {
        dm_ab: expand("dm/A>B")?,
        dm_ba: expand("dm/B>A")?,
        _wrap_ab: expand("wrap/A>B")?,
        _wrap_ba: expand("wrap/B>A")?,
    };
    Ok((sid, check, keys))
}

fn sign_packet(sk: &SigningSecret, label: &str, mut packet: Vec<u8>) -> Result<Vec<u8>, Error> {
    let sig = native::sign(sk, &domain(label, &[&packet]))?;
    wire::push_field(&mut packet, &sig);
    Ok(packet)
}

impl Peer {
    pub fn new() -> Result<Self, Error> {
        let (public, signing) = native::signing_keypair()?;
        let crypto = Crypto::new()?;
        let id = identity_id(crypto, &public)?;
        Ok(Self {
            crypto,
            signing,
            public,
            id,
            pending: HashMap::new(),
            active: HashMap::new(),
            revoked: HashSet::new(),
        })
    }

    pub fn identity(&self) -> IdentityId {
        self.id
    }

    /// A host should schedule a wake-up for this deadline, even when no packets arrive.
    pub fn next_expiry(&self) -> Option<Instant> {
        self.pending.values().map(|entry| entry.deadline).min()
    }

    pub fn expire(&mut self, now: Instant) {
        self.pending.retain(|_, entry| now < entry.deadline);
    }

    pub fn cancel(&mut self, h: HandshakeId) -> Result<(), Error> {
        self.expire(Instant::now());
        self.pending.remove(&h).map(|_| ()).ok_or(Error::Unknown)
    }

    pub fn cancel_all_pairings(&mut self) {
        self.pending.clear();
    }

    pub fn revoke(&mut self, sid: SessionId) -> Result<(), Error> {
        self.revoke_with_commit(sid, |_| Ok(()))
    }

    pub fn revoke_with_commit(
        &mut self,
        sid: SessionId,
        persist: impl FnOnce(SessionInfo) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let session = self.active.get(&sid).ok_or(Error::Unknown)?;
        self.revoked
            .try_reserve(1)
            .map_err(|_| Error::Unavailable)?;
        persist(session.info())?;
        self.drop_session(sid);
        Ok(())
    }

    fn drop_session(&mut self, sid: SessionId) {
        self.active.remove(&sid);
        self.revoked.insert(sid);
        self.pending
            .retain(|_, entry| entry.intent.previous() != Some(sid));
    }

    fn check_intent(&self, intent: Pairing) -> Result<(), Error> {
        if intent.expected() == Some(self.id) {
            return Err(Error::Verification);
        }
        if intent
            .previous()
            .is_some_and(|sid| !self.active.contains_key(&sid))
        {
            return Err(Error::Unknown);
        }
        Ok(())
    }

    fn check_remote(
        &self,
        h: HandshakeId,
        intent: Pairing,
        id: IdentityId,
        key: &[u8; SIG_PUBLIC],
    ) -> Result<(), Error> {
        self.check_intent(intent)?;
        if id == self.id || intent.expected().is_some_and(|expected| expected != id) {
            return Err(Error::Verification);
        }
        if let Some(known) = self.active.values().find(|session| session.identity == id) {
            if known.public_key != *key {
                return Err(Error::Verification);
            }
            if intent.previous() != Some(known.sid) || known.h == h {
                return Err(Error::Conflict);
            }
        }
        if self.pending.iter().any(|(other_h, entry)| {
            *other_h != h
                && (entry.known_peer() == Some(id)
                    || intent
                        .previous()
                        .is_some_and(|previous| entry.intent.previous() == Some(previous)))
        }) {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    fn check_sid(&self, sid: SessionId) -> Result<(), Error> {
        if self.active.contains_key(&sid)
            || self.revoked.contains(&sid)
            || self.negotiated_by_sid(sid).is_some()
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    pub fn create_invite(&mut self, intent: Pairing) -> Result<(HandshakeId, Vec<u8>), Error> {
        let now = Instant::now();
        self.expire(now);
        self.check_intent(intent)?;
        if self.pending.values().any(|entry| {
            intent
                .expected()
                .is_some_and(|id| entry.known_peer() == Some(id))
                || intent
                    .previous()
                    .is_some_and(|sid| entry.intent.previous() == Some(sid))
        }) {
            return Err(Error::Conflict);
        }
        let h = native::random()?;
        if self.pending.contains_key(&h) || self.active.values().any(|entry| entry.h == h) {
            return Err(Error::Conflict);
        }
        let (public, secret) = native::kem_keypair()?;
        let mut packet = wire::prefix(1).to_vec();
        packet.extend(h);
        wire::push_field(&mut packet, &self.public);
        wire::push_field(&mut packet, &public);
        let packet = sign_packet(&self.signing, "init", packet)?;
        self.pending.insert(
            h,
            Pending {
                deadline: now + PAIRING_WINDOW,
                intent,
                invite: packet.clone(),
                phase: Phase::Awaiting(secret),
            },
        );
        Ok((h, packet))
    }

    pub fn preview_invite(&self, bytes: &[u8]) -> Result<InvitePreview, Error> {
        let Packet::Init(invite) = wire::parse(bytes)? else {
            return Err(Error::WrongState);
        };
        native::verify(
            invite.identity,
            &domain("init", &[invite.signed]),
            invite.signature,
        )?;
        let identity = identity_id(self.crypto, invite.identity)?;
        if identity == self.id {
            return Err(Error::Verification);
        }
        Ok(InvitePreview {
            h: invite.h,
            identity,
            file_hash: self.crypto.sha256(bytes)?,
        })
    }

    pub fn accept_invite(
        &mut self,
        bytes: &[u8],
        reviewed_file: Digest,
        intent: Pairing,
    ) -> Result<(PairingView, Vec<u8>), Error> {
        let now = Instant::now();
        self.expire(now);
        let preview = self.preview_invite(bytes)?;
        if preview.file_hash != reviewed_file {
            return Err(Error::Verification);
        }
        let Packet::Init(invite) = wire::parse(bytes)? else {
            return Err(Error::WrongState);
        };
        if let Some(entry) = self.pending.get(&invite.h) {
            if let Phase::Negotiated(stage) = &entry.phase {
                if stage.session.direction == Direction::BToA && entry.invite == bytes {
                    return Ok((stage.view(), stage.response.clone()));
                }
            }
            return Err(Error::Conflict);
        }
        self.check_remote(invite.h, intent, preview.identity, invite.identity)?;
        let (ciphertext, shared) = native::encapsulate(invite.ephemeral)?;
        let b: [u8; 16] = native::random()?;
        let mut response = wire::prefix(2).to_vec();
        response.extend(invite.h);
        response.extend(preview.file_hash);
        response.extend(b);
        wire::push_field(&mut response, &self.public);
        wire::push_field(&mut response, &ciphertext);
        let response = sign_packet(&self.signing, "resp", response)?;
        let (sid, check, keys) = derive(
            self.crypto,
            &preview.identity,
            &self.id,
            bytes,
            &response,
            shared,
        )?;
        self.check_sid(sid)?;
        let stage = Negotiated {
            session: Session {
                h: invite.h,
                sid,
                identity: preview.identity,
                public_key: *invite.identity,
                direction: Direction::BToA,
                keys,
                outbound: HashSet::new(),
            },
            response: response.clone(),
            check,
            state: State::CheckB,
        };
        let view = stage.view();
        self.pending.insert(
            invite.h,
            Pending {
                deadline: now + PAIRING_WINDOW,
                intent,
                invite: bytes.to_vec(),
                phase: Phase::Negotiated(Box::new(stage)),
            },
        );
        Ok((view, response))
    }

    pub fn accept_response(&mut self, bytes: &[u8]) -> Result<PairingView, Error> {
        self.expire(Instant::now());
        let Packet::Resp(response) = wire::parse(bytes)? else {
            return Err(Error::WrongState);
        };
        let entry = self.pending.get(&response.h).ok_or(Error::Unknown)?;
        if let Phase::Negotiated(stage) = &entry.phase {
            return if stage.session.direction == Direction::AToB && stage.response == bytes {
                Ok(stage.view())
            } else {
                Err(Error::Conflict)
            };
        }
        if self.crypto.sha256(&entry.invite)? != response.init_hash {
            return Err(Error::Verification);
        }
        native::verify(
            response.identity,
            &domain("resp", &[response.signed]),
            response.signature,
        )?;
        let id = identity_id(self.crypto, response.identity)?;
        self.check_remote(response.h, entry.intent, id, response.identity)?;

        // From here the one-time secret is consumed. Any subsequent error leaves no pending entry.
        let Pending {
            deadline,
            intent,
            invite,
            phase,
        } = self.pending.remove(&response.h).ok_or(Error::Unknown)?;
        let Phase::Awaiting(secret) = phase else {
            return Err(Error::WrongState);
        };
        let shared =
            native::decapsulate(secret, response.ciphertext).map_err(|_| Error::Verification)?;
        let (sid, check, keys) = derive(self.crypto, &self.id, &id, &invite, bytes, shared)?;
        self.check_sid(sid)?;
        let stage = Negotiated {
            session: Session {
                h: response.h,
                sid,
                identity: id,
                public_key: *response.identity,
                direction: Direction::AToB,
                keys,
                outbound: HashSet::new(),
            },
            response: bytes.to_vec(),
            check,
            state: State::CheckA,
        };
        let view = stage.view();
        self.pending.insert(
            response.h,
            Pending {
                deadline,
                intent,
                invite,
                phase: Phase::Negotiated(Box::new(stage)),
            },
        );
        Ok(view)
    }

    pub fn pending_status(&mut self, h: HandshakeId) -> Result<State, Error> {
        self.expire(Instant::now());
        match &self.pending.get(&h).ok_or(Error::Unknown)?.phase {
            Phase::Awaiting(_) => Ok(State::WaitResp),
            Phase::Negotiated(stage) => Ok(stage.state),
        }
    }

    pub fn saved_invite(&mut self, h: HandshakeId) -> Result<&[u8], Error> {
        self.expire(Instant::now());
        let entry = self.pending.get(&h).ok_or(Error::Unknown)?;
        match &entry.phase {
            Phase::Awaiting(_) => Ok(&entry.invite),
            Phase::Negotiated(stage) if stage.session.direction == Direction::AToB => {
                Ok(&entry.invite)
            }
            _ => Err(Error::WrongState),
        }
    }

    pub fn saved_response(&mut self, h: HandshakeId) -> Result<&[u8], Error> {
        self.expire(Instant::now());
        let stage = self.negotiated(h)?;
        if stage.session.direction != Direction::BToA {
            return Err(Error::WrongState);
        }
        Ok(&stage.response)
    }

    fn negotiated(&mut self, h: HandshakeId) -> Result<&mut Negotiated, Error> {
        match &mut self.pending.get_mut(&h).ok_or(Error::Unknown)?.phase {
            Phase::Negotiated(stage) => Ok(stage),
            Phase::Awaiting(_) => Err(Error::WrongState),
        }
    }

    /// The host calls this only for an explicit local decision after displaying the full code.
    pub fn confirm_identity(&mut self, h: HandshakeId, matches: bool) -> Result<State, Error> {
        self.expire(Instant::now());
        let stage = self.negotiated(h)?;
        if !matches {
            if !matches!(stage.state, State::CheckA | State::CheckB) {
                return Err(Error::WrongState);
            }
            self.cancel(h)?;
            return Err(Error::Verification);
        }
        stage.state = match stage.state {
            State::CheckA => State::ReadyA,
            State::CheckB => State::WaitFirstB,
            State::ReadyA | State::WaitReplyA | State::WaitFirstB => stage.state,
            _ => return Err(Error::WrongState),
        };
        Ok(stage.state)
    }

    fn negotiated_by_sid(&self, sid: SessionId) -> Option<&Negotiated> {
        self.pending.values().find_map(|entry| match &entry.phase {
            Phase::Negotiated(stage) if stage.session.sid == sid => Some(stage.as_ref()),
            _ => None,
        })
    }

    fn session(&self, sid: SessionId) -> Result<(&Session, State), Error> {
        if let Some(session) = self.active.get(&sid) {
            let state = match session.direction {
                Direction::AToB => State::ActiveA,
                Direction::BToA => State::ActiveB,
            };
            return Ok((session, state));
        }
        let stage = self.negotiated_by_sid(sid).ok_or(Error::Unknown)?;
        Ok((&stage.session, stage.state))
    }

    pub fn state(&mut self, sid: SessionId) -> Result<State, Error> {
        self.expire(Instant::now());
        Ok(self.session(sid)?.1)
    }

    pub fn active_session(&self, sid: SessionId) -> Option<SessionInfo> {
        self.active.get(&sid).map(Session::info)
    }

    pub fn prepare_direct(&mut self, sid: SessionId, text: &str) -> Result<PreparedMessage, Error> {
        self.expire(Instant::now());
        let (session, state) = self.session(sid)?;
        if !state.sends() {
            return Err(Error::WrongState);
        }
        if !(1..=MAX_BODY).contains(&text.len()) || text.starts_with('\u{feff}') {
            return Err(Error::InvalidBody);
        }
        let nonce: wire::Nonce = native::random()?;
        let mut body = wire::prefix(0x10).to_vec();
        body.extend(sid);
        body.push(session.direction.byte());
        body.extend(nonce);
        body.extend(self.crypto.seal(
            session.keys.direct(session.direction),
            &nonce,
            text.as_bytes(),
            &body,
        )?);
        let digest = self.crypto.sha256(&body)?;
        Ok(PreparedMessage { sid, body, digest })
    }

    /// The callback must return an error when saving/copying fails. The same preparation can be retried.
    pub fn export_direct(
        &mut self,
        prepared: &PreparedMessage,
        output: impl FnOnce(&[u8]) -> std::io::Result<()>,
    ) -> Result<(), Error> {
        self.export_with(prepared, |_| Ok(false), output)
    }

    /// An ACTIVE send records a new outbound digest before delivering any bytes.
    pub fn export_direct_with_commit(
        &mut self,
        prepared: &PreparedMessage,
        persist: impl FnOnce(OutboundRecord) -> Result<(), Error>,
        output: impl FnOnce(&[u8]) -> std::io::Result<()>,
    ) -> Result<(), Error> {
        self.export_with(
            prepared,
            |record| {
                persist(record)?;
                Ok(true)
            },
            output,
        )
    }

    fn export_with(
        &mut self,
        prepared: &PreparedMessage,
        persist: impl FnOnce(OutboundRecord) -> Result<bool, Error>,
        output: impl FnOnce(&[u8]) -> std::io::Result<()>,
    ) -> Result<(), Error> {
        self.expire(Instant::now());
        let (session, state) = self.session(prepared.sid)?;
        if !state.sends() {
            return Err(Error::WrongState);
        }
        // A preparation belongs to this local sender and exact session.
        let Packet::Direct(packet) = wire::parse(&prepared.body)? else {
            return Err(Error::WrongState);
        };
        if packet.direction != session.direction {
            return Err(Error::WrongState);
        }
        let h = session.h;
        let active = matches!(state, State::ActiveA | State::ActiveB);
        let session = if let Some(active) = self.active.get_mut(&prepared.sid) {
            active
        } else {
            &mut self.negotiated(h)?.session
        };
        let added = !session.outbound.contains(&prepared.digest);
        let mut durable = false;
        if added {
            session.outbound.try_reserve(1).map_err(|_| Error::Output)?;
            if active {
                durable = persist(OutboundRecord {
                    sid: prepared.sid,
                    direction: packet.direction,
                    digest: prepared.digest,
                })?;
            }
            session.outbound.insert(prepared.digest);
        }
        if output(&prepared.body).is_err() {
            if added && !durable {
                session.outbound.remove(&prepared.digest);
            }
            return Err(Error::Output);
        }
        // Borrow separately after a successful copy or export.
        if state == State::ReadyA {
            self.negotiated(h)?.state = State::WaitReplyA;
        }
        Ok(())
    }

    pub fn open_direct(
        &mut self,
        bytes: &[u8],
        still_requested: impl FnOnce() -> bool,
    ) -> Result<Viewed, Error> {
        self.open_direct_with_commit(bytes, still_requested, |_| Ok(()))
    }

    /// The host receives authenticated plaintext only after a first activation is committed.
    pub fn open_direct_with_commit(
        &mut self,
        bytes: &[u8],
        still_requested: impl FnOnce() -> bool,
        persist: impl FnOnce(Activation<'_>) -> Result<(), Error>,
    ) -> Result<Viewed, Error> {
        self.expire(Instant::now());
        let Packet::Direct(packet) = wire::parse(bytes)? else {
            return Err(Error::WrongState);
        };
        let (session, state) = self.session(packet.sid)?;
        let own = packet.direction == session.direction;
        if own {
            if !session.outbound.contains(&self.crypto.sha256(bytes)?) {
                return Err(Error::Verification);
            }
        } else if !state.receives() {
            return Err(Error::WrongState);
        }
        let plaintext = self.crypto.open(
            session.keys.direct(packet.direction),
            packet.nonce,
            packet.ciphertext,
            packet.header,
        )?;
        let text = std::str::from_utf8(plaintext.as_bytes()).map_err(|_| Error::Verification)?;
        if text.starts_with('\u{feff}') {
            return Err(Error::Verification);
        }
        let identity = if own { self.id } else { session.identity };
        let h = session.h;
        if !still_requested() {
            return Err(Error::Cancelled);
        }
        if !own && matches!(state, State::WaitFirstB | State::WaitReplyA) {
            self.activate(h, persist)?;
        }
        Ok(Viewed {
            plaintext,
            own,
            identity,
        })
    }

    fn activate(
        &mut self,
        h: HandshakeId,
        persist: impl FnOnce(Activation<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.expire(Instant::now());
        let pending = self.pending.get(&h).ok_or(Error::Unknown)?;
        let Phase::Negotiated(stage) = &pending.phase else {
            return Err(Error::WrongState);
        };
        self.check_remote(
            h,
            pending.intent,
            stage.session.identity,
            &stage.session.public_key,
        )?;
        self.active.try_reserve(1).map_err(|_| Error::Unavailable)?;
        if pending.intent.previous().is_some() {
            self.revoked
                .try_reserve(1)
                .map_err(|_| Error::Unavailable)?;
        }
        let previous = pending
            .intent
            .previous()
            .and_then(|sid| self.active.get(&sid))
            .map(Session::info);
        persist(Activation {
            session: &stage.session,
            previous,
        })?;
        let pending = self.pending.remove(&h).ok_or(Error::Unknown)?;
        let Phase::Negotiated(stage) = pending.phase else {
            return Err(Error::WrongState);
        };
        if let Some(previous) = pending.intent.previous() {
            self.drop_session(previous);
        }
        self.active.insert(stage.session.sid, stage.session);
        Ok(())
    }
}
