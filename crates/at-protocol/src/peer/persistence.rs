use super::*;
use aigis_native::{SecretBytes, SIG_SECRET};

const ID_FORMAT: &[u8; 5] = b"AT2I\x01";
const SESSION_FORMAT: &[u8; 5] = b"AT2S\x01";
const ID_LEN: usize = 5 + 8 + 32 + SIG_PUBLIC + SIG_SECRET;
const SESSION_LEN: usize = 5 + 16 + 16 + 32 + 1 + SIG_PUBLIC + 4 * 32;

pub(super) fn stored_direction(byte: u8) -> Result<Direction, Error> {
    match byte {
        0 => Ok(Direction::AToB),
        1 => Ok(Direction::BToA),
        _ => Err(Error::Storage),
    }
}

impl Peer {
    /// Trusted local storage only. Encrypt the returned buffer before writing it anywhere.
    pub fn identity_for_storage(&self, created: u64) -> Result<SecretBytes, Error> {
        let mut record = SecretBytes::zeroed(ID_LEN);
        let out = record.as_mut_bytes();
        out[..5].copy_from_slice(ID_FORMAT);
        out[5..13].copy_from_slice(&created.to_be_bytes());
        out[13..45].copy_from_slice(&self.id);
        out[45..45 + SIG_PUBLIC].copy_from_slice(&self.public);
        self.signing.write_to(&mut out[45 + SIG_PUBLIC..])?;
        Ok(record)
    }

    /// Called only after authenticating the encrypted identity row.
    pub fn restore_identity(record: &[u8]) -> Result<(Self, u64), Error> {
        if record.len() != ID_LEN || &record[..5] != ID_FORMAT {
            return Err(Error::Storage);
        }
        let created = u64::from_be_bytes(record[5..13].try_into().expect("checked width"));
        let public = record[45..45 + SIG_PUBLIC]
            .try_into()
            .expect("checked width");
        let signing = SigningSecret::import(&record[45 + SIG_PUBLIC..])?;
        let crypto = Crypto::new()?;
        let id = identity_id(crypto, &public)?;
        if record[13..45] != id {
            return Err(Error::Storage);
        }
        let challenge = domain("local/identity-check", &[&id]);
        let signature = native::sign(&signing, &challenge)?;
        native::verify(&public, &challenge, &signature).map_err(|_| Error::Storage)?;
        Ok((
            Self {
                crypto,
                signing,
                public,
                id,
                pending: HashMap::new(),
                active: HashMap::new(),
                revoked: HashSet::new(),
            },
            created,
        ))
    }

    pub fn restore_session(&mut self, record: &[u8]) -> Result<SessionInfo, Error> {
        if record.len() != SESSION_LEN || &record[..5] != SESSION_FORMAT {
            return Err(Error::Storage);
        }
        let h = record[5..21].try_into().expect("checked width");
        let sid = record[21..37].try_into().expect("checked width");
        let identity = record[37..69].try_into().expect("checked width");
        let direction = stored_direction(record[69])?;
        let public_key = record[70..70 + SIG_PUBLIC]
            .try_into()
            .expect("checked width");
        if identity == self.id
            || identity != identity_id(self.crypto, &public_key)?
            || self
                .active
                .values()
                .any(|other| other.identity == identity || other.h == h)
        {
            return Err(Error::Storage);
        }
        self.check_sid(sid)?;
        let key_material = &record[70 + SIG_PUBLIC..];
        let keys = Keys {
            dm_ab: AeadKey::import(&key_material[..32])?,
            dm_ba: AeadKey::import(&key_material[32..64])?,
            _wrap_ab: AeadKey::import(&key_material[64..96])?,
            _wrap_ba: AeadKey::import(&key_material[96..128])?,
        };
        let session = Session {
            h,
            sid,
            identity,
            public_key,
            direction,
            keys,
            outbound: HashSet::new(),
        };
        let info = session.info();
        self.active.insert(sid, session);
        Ok(info)
    }

    pub fn restore_outbound(&mut self, record: OutboundRecord) -> Result<(), Error> {
        let session = self.active.get_mut(&record.sid).ok_or(Error::Storage)?;
        if record.direction != session.direction || !session.outbound.insert(record.digest) {
            return Err(Error::Storage);
        }
        Ok(())
    }

    pub fn restore_revocation(&mut self, sid: SessionId) -> Result<(), Error> {
        if self.active.contains_key(&sid) || !self.revoked.insert(sid) {
            return Err(Error::Storage);
        }
        Ok(())
    }
}

impl Activation<'_> {
    /// The pending session is serialized solely for its atomic transition to ACTIVE.
    pub fn session_for_storage(&self) -> Result<SecretBytes, Error> {
        let mut record = SecretBytes::zeroed(SESSION_LEN);
        let out = record.as_mut_bytes();
        out[..5].copy_from_slice(SESSION_FORMAT);
        out[5..21].copy_from_slice(&self.session.h);
        out[21..37].copy_from_slice(&self.session.sid);
        out[37..69].copy_from_slice(&self.session.identity);
        out[69] = self.session.direction.byte();
        out[70..70 + SIG_PUBLIC].copy_from_slice(&self.session.public_key);
        let keys = &self.session.keys;
        for (dest, key) in out[70 + SIG_PUBLIC..].chunks_mut(32).zip([
            &keys.dm_ab,
            &keys.dm_ba,
            &keys._wrap_ab,
            &keys._wrap_ba,
        ]) {
            key.write_to(dest)?;
        }
        Ok(record)
    }
}
