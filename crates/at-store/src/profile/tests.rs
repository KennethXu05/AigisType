use super::*;
use crate::sqlite::Db;
use std::{fs, path::PathBuf, time::Duration};

const NEW: Pairing = Pairing::New { expected: None };

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let root = workspace.join("build/p2/unit");
        fs::create_dir_all(&root).unwrap();
        let path = root.join(hex(&aigis_native::random::<16>().unwrap()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn db(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn stage(
    a: &mut Profile,
    b: &mut Profile,
    a_intent: Pairing,
    b_intent: Pairing,
) -> (HandshakeId, SessionId, Vec<u8>) {
    let (h, invite) = a.create_invite(a_intent).unwrap();
    let preview = b.preview_invite(&invite).unwrap();
    let (b_view, response) = b
        .accept_invite(&invite, preview.file_hash, b_intent)
        .unwrap();
    let a_view = a.accept_response(&response).unwrap();
    assert_eq!(a_view.sid, b_view.sid);
    assert_eq!(a_view.safety_code(), b_view.safety_code());
    assert_eq!(a.confirm(h, true), Ok(State::ReadyA));
    assert_eq!(b.confirm(h, true), Ok(State::WaitFirstB));
    (h, a_view.sid, response)
}

fn send(profile: &mut Profile, sid: SessionId, body: &str) -> Vec<u8> {
    let target = profile.target(sid).unwrap();
    let prepared = profile.prepare_direct(target, body).unwrap();
    let mut raw = Vec::new();
    profile
        .export_direct(&prepared, |packet| {
            raw.extend_from_slice(packet);
            Ok(())
        })
        .unwrap();
    raw
}

fn activate_both(a: &mut Profile, b: &mut Profile, sid: SessionId) -> (Vec<u8>, Vec<u8>) {
    let outbound = send(a, sid, "私聊测试正文 🌷");
    assert_eq!(
        b.open_direct(&outbound, || true).unwrap().text(),
        "私聊测试正文 🌷"
    );
    let incoming = send(b, sid, "好的，Alice 👋");
    assert_eq!(
        a.open_direct(&incoming, || true).unwrap().text(),
        "好的，Alice 👋"
    );
    (outbound, incoming)
}

fn count(path: &Path, kind: i64) -> i64 {
    let database = Db::open(path).unwrap();
    let mut statement = database
        .prepare(c"SELECT count(*) FROM records WHERE kind=?1")
        .unwrap();
    statement.bind_int(1, kind).unwrap();
    assert!(statement.next().unwrap());
    statement.integer(0).unwrap()
}

#[test]
fn protected_sqlite_identity_metadata_outbound_and_old_messages_survive() {
    eprintln!(
        "ST-01 uses system SQLite {}",
        crate::sqlite_version().unwrap()
    );
    let scratch = Directory::new();
    let a_path = scratch.db("alice.sqlite");
    let b_path = scratch.db("bob.sqlite");
    let mut a = Profile::create(&a_path).unwrap();
    let mut b = Profile::create(&b_path).unwrap();
    let alice = a.identity().unwrap();
    let bob = b.identity().unwrap();
    let (h, sid, _) = stage(&mut a, &mut b, NEW, NEW);
    a.set_pending_contact(
        h,
        ContactSettings {
            alias: "室友小王 🐺".into(),
            pinned: true,
            groups: vec!["室友".into(), "Campus".into()],
        },
    )
    .unwrap();
    assert_eq!(count(&a_path, IDENTITY), 1);
    assert_eq!(count(&a_path, SESSION), 0);
    assert_eq!(count(&a_path, CONTACT), 0);
    assert_eq!(count(&a_path, OUTBOUND), 0);
    assert_eq!(a.target(sid).unwrap().revision, 0);
    let (outbound, incoming) = activate_both(&mut a, &mut b, sid);
    let target = a.target(sid).unwrap();
    assert!(target.revision > 0);
    assert_eq!(a.contacts("小王", Some("Campus")).unwrap()[0].id, bob.0);
    assert_eq!(
        a.contacts(&hex(&bob.0[26..]), None).unwrap()[0].display_name,
        "室友小王 🐺"
    );
    assert!(b.contacts("小王", None).unwrap().is_empty());
    assert_eq!(count(&a_path, OUTBOUND), 1);
    assert_eq!(count(&b_path, OUTBOUND), 1);

    let record = a
        .state()
        .unwrap()
        .peer
        .identity_for_storage(alice.1)
        .unwrap();
    let signing_prefix = &record.as_bytes()[45 + aigis_native::SIG_PUBLIC..][..32];
    let pkg_hash = aigis_native::Crypto::new()
        .unwrap()
        .sha256(&outbound)
        .unwrap();
    let data = [b"SQLite format 3\0".as_slice(), &a.identity().unwrap().0];
    for name in ["alice.sqlite", "alice.sqlite-wal", "alice.sqlite-shm"] {
        let contents = fs::read(scratch.db(name)).unwrap();
        assert!(!contents.is_empty());
        if name == "alice.sqlite" {
            assert_eq!(&contents[..16], data[0]);
        }
        for hidden in [
            data[1],
            "室友小王 🐺".as_bytes(),
            "室友".as_bytes(),
            b"Campus".as_slice(),
            "私聊测试正文 🌷".as_bytes(),
            "好的，Alice 👋".as_bytes(),
            &sid,
            &pkg_hash,
            signing_prefix,
        ] {
            assert!(!contents
                .windows(hidden.len())
                .any(|window| window == hidden));
        }
    }

    a.lock();
    assert_eq!(a.identity(), Err(Error::Locked));
    assert_eq!(a.open_direct(&incoming, || true).err(), Some(Error::Locked));
    a.unlock().unwrap();
    assert_eq!(a.identity(), Ok(alice));
    assert_eq!(a.target(sid), Ok(target));
    drop(a);
    let mut a = Profile::existing(&a_path).unwrap();
    a.unlock().unwrap();
    assert_eq!(a.identity(), Ok(alice));
    assert_eq!(a.target(sid), Ok(target));
    assert_eq!(a.session_state(sid), Ok(State::ActiveA));
    a.edit_contact(bob.0, ContactSettings::with_alias("Bob".into()))
        .unwrap();
    assert_eq!(a.contacts("bob", None).unwrap()[0].display_name, "Bob");
    assert_eq!(a.target(sid), Ok(target));
    assert!(a.open_direct(&outbound, || true).unwrap().own);
    for _ in 0..3 {
        assert_eq!(
            a.open_direct(&incoming, || true).unwrap().text(),
            "好的，Alice 👋"
        );
    }
    let mut corrupted = incoming;
    *corrupted.last_mut().unwrap() ^= 1;
    assert_eq!(
        a.open_direct(&corrupted, || true).err(),
        Some(Error::Protocol(at_protocol::Error::Verification))
    );
    assert_eq!(count(&a_path, OUTBOUND), 1);
    let deletion = a.plan_delete(bob.0).unwrap();
    a.delete_confirmed(deletion).unwrap();
    assert_eq!(count(&a_path, SESSION), 0);
    assert_eq!(count(&a_path, OUTBOUND), 0);
    assert_eq!(count(&a_path, REVOKED), 1);
    a.lock();
    a.unlock().unwrap();
    assert!(a.contacts("", None).unwrap().is_empty());
    assert_eq!(
        a.open_direct(&outbound, || true).err(),
        Some(Error::Protocol(at_protocol::Error::Unknown))
    );
}

#[test]
fn pending_state_and_first_message_commit_are_transactional() {
    let scratch = Directory::new();
    let a_path = scratch.db("alice.sqlite");
    let b_path = scratch.db("bob.sqlite");
    let mut a = Profile::create(&a_path).unwrap();
    let mut b = Profile::create(&b_path).unwrap();
    let (h, sid, resp) = stage(&mut a, &mut b, NEW, NEW);
    let first = send(&mut a, sid, "待确认临时包");
    assert_eq!(count(&a_path, OUTBOUND), 0);
    assert_eq!(
        b.open_direct(&first, || false).err(),
        Some(Error::Protocol(at_protocol::Error::Cancelled))
    );
    assert_eq!(count(&b_path, SESSION), 0);

    let fault = Db::open(&b_path).unwrap();
    fault.run(c"CREATE TRIGGER fail_contact BEFORE INSERT ON records WHEN NEW.kind=3 BEGIN SELECT RAISE(ABORT,'synthetic'); END").unwrap();
    assert!(matches!(b.open_direct(&first, || true), Err(Error::Sql(_))));
    assert_eq!(b.session_state(sid), Ok(State::WaitFirstB));
    assert_eq!(count(&b_path, SESSION), 0);
    assert_eq!(count(&b_path, CONTACT), 0);
    fault.run(c"DROP TRIGGER fail_contact").unwrap();
    b.open_direct(&first, || true).unwrap();
    assert_eq!(b.session_state(sid), Ok(State::ActiveB));
    assert_eq!(count(&b_path, SESSION), 1);

    let target = b.target(sid).unwrap();
    let prepared = b.prepare_direct(target, "不应在数据库失败时输出").unwrap();
    fault.run(c"CREATE TRIGGER fail_outbound BEFORE INSERT ON records WHEN NEW.kind=4 BEGIN SELECT RAISE(ABORT,'synthetic'); END").unwrap();
    assert!(matches!(
        b.export_direct(&prepared, |_| panic!("ciphertext exposed before commit")),
        Err(Error::Sql(_))
    ));
    assert_eq!(count(&b_path, OUTBOUND), 0);
    fault.run(c"DROP TRIGGER fail_outbound").unwrap();
    let mut reply = Vec::new();
    b.export_direct(&prepared, |packet| {
        reply.extend_from_slice(packet);
        Ok(())
    })
    .unwrap();
    assert_eq!(count(&b_path, OUTBOUND), 1);
    a.open_direct(&reply, || true).unwrap();
    assert_eq!(count(&a_path, OUTBOUND), 1);
    drop(fault);

    let other = scratch.db("other.sqlite");
    let mut c = Profile::create(&other).unwrap();
    let (_pending, _raw) = c.create_invite(NEW).unwrap();
    c.expire(Instant::now() + Duration::from_secs(24 * 60 * 60 + 1));
    assert!(c.next_expiry().is_none());
    c.lock();
    c.unlock().unwrap();
    assert_eq!(
        c.saved_invite(h).err(),
        Some(Error::Protocol(at_protocol::Error::Unknown))
    );
    assert_eq!(
        c.accept_response(&resp).err(),
        Some(Error::Protocol(at_protocol::Error::Unknown))
    );
    assert_eq!(count(&other, SESSION), 0);
}

#[test]
fn stale_writers_and_wrong_keys_or_corrupt_records_fail_closed() {
    let scratch = Directory::new();
    let a_path = scratch.db("alice.sqlite");
    let b_path = scratch.db("bob.sqlite");
    let mut a = Profile::create(&a_path).unwrap();
    let mut b = Profile::create(&b_path).unwrap();
    let (_h, sid, _) = stage(&mut a, &mut b, NEW, NEW);
    let (sent, _) = activate_both(&mut a, &mut b, sid);
    let id = b.identity().unwrap().0;
    let mut stale = Profile::existing(&a_path).unwrap();
    stale.unlock().unwrap();
    let prepared = {
        let target = stale.target(sid).unwrap();
        stale.prepare_direct(target, "stale").unwrap()
    };
    a.edit_contact(id, ContactSettings::with_alias("latest".into()))
        .unwrap();
    assert_eq!(
        stale.export_direct(&prepared, |_| panic!("stale output")),
        Err(Error::Conflict)
    );
    assert_eq!(
        stale.open_direct(&sent, || true).err(),
        Some(Error::Conflict)
    );
    stale.lock();
    stale.unlock().unwrap();
    assert_eq!(stale.contacts("", None).unwrap()[0].display_name, "latest");
    drop(stale);
    drop(a);
    drop(b);

    let bad_wrap = scratch.db("wrong-key.sqlite");
    fs::copy(&a_path, &bad_wrap).unwrap();
    let good_wrap = {
        let from_bob = Db::open(&b_path).unwrap();
        let mut row = from_bob.prepare(c"SELECT wrapped FROM header").unwrap();
        assert!(row.next().unwrap());
        row.blob(0, 16384).unwrap().to_vec()
    };
    {
        let wrong = Db::open(&bad_wrap).unwrap();
        let mut row = wrong.prepare(c"UPDATE header SET wrapped=?1").unwrap();
        row.bind_blob(1, &good_wrap).unwrap();
        row.done().unwrap();
    }
    let mut wrong = Profile::existing(&bad_wrap).unwrap();
    assert_eq!(wrong.unlock(), Err(Error::Format));
    assert_eq!(wrong.identity(), Err(Error::Locked));
    assert_eq!(Profile::create(&bad_wrap).err(), Some(Error::Exists));

    let damaged = scratch.db("damaged.sqlite");
    fs::copy(&a_path, &damaged).unwrap();
    {
        let db = Db::open(&damaged).unwrap();
        db.run(c"UPDATE records SET box=zeroblob(length(box)) WHERE kind=3")
            .unwrap();
    }
    let before = fs::read(&damaged).unwrap();
    let mut profile = Profile::existing(&damaged).unwrap();
    assert_eq!(profile.unlock(), Err(Error::Format));
    assert_eq!(profile.identity(), Err(Error::Locked));
    assert_eq!(fs::read(&damaged).unwrap(), before);

    let broken_wrap = scratch.db("damaged-wrap.sqlite");
    fs::copy(&a_path, &broken_wrap).unwrap();
    {
        let db = Db::open(&broken_wrap).unwrap();
        db.run(c"UPDATE header SET wrapped=zeroblob(length(wrapped))")
            .unwrap();
    }
    let mut profile = Profile::existing(&broken_wrap).unwrap();
    assert_eq!(profile.unlock(), Err(Error::Protection));
}

#[test]
fn replacement_only_retires_old_keys_after_commit() {
    let scratch = Directory::new();
    let a_path = scratch.db("alice.sqlite");
    let mut a = Profile::create(&a_path).unwrap();
    let mut b = Profile::create(&scratch.db("bob.sqlite")).unwrap();
    let mut c = Profile::create(&scratch.db("replacement.sqlite")).unwrap();
    let (_, old, _) = stage(&mut a, &mut b, NEW, NEW);
    let (outbound, _) = activate_both(&mut a, &mut b, old);
    let old_target = a.target(old).unwrap();
    let prior_draft = a.prepare_direct(old_target, "old draft").unwrap();
    let stale_deletion = a.plan_delete(b.identity().unwrap().0).unwrap();
    let replace = Pairing::Replace {
        previous: old,
        expected: Some(c.identity().unwrap().0),
    };
    let (h, new, _) = stage(&mut a, &mut c, replace, NEW);
    a.cancel(h).unwrap();
    assert!(a.open_direct(&outbound, || true).unwrap().own);
    assert_eq!(a.target(old), Ok(old_target));
    assert!(a.session_state(new).is_err());
    c.lock();
    c.unlock().unwrap();
    let (_, new, _) = stage(&mut a, &mut c, replace, NEW);
    let (sent, reply) = activate_both(&mut a, &mut c, new);
    assert_eq!(count(&a_path, SESSION), 1);
    assert_eq!(count(&a_path, REVOKED), 1);
    assert_eq!(count(&a_path, OUTBOUND), 1);
    assert!(a.delete_confirmed(stale_deletion).is_err());
    assert!(a
        .export_direct(&prior_draft, |_| panic!("obsolete draft"))
        .is_err());
    a.lock();
    a.unlock().unwrap();
    assert!(a.open_direct(&outbound, || true).is_err());
    assert!(a.open_direct(&sent, || true).unwrap().own);
    assert!(!a.open_direct(&reply, || true).unwrap().own);
}

#[test]
fn contact_lookup_distinguishes_duplicate_names_and_short_suffixes() {
    let a = hex(&[0xab; 32]);
    let b = format!("{}ffffffffabababab", "0".repeat(48));
    let c = hex(&[0xbc; 32]);
    let items = [a.as_str(), b.as_str(), c.as_str()];
    assert_eq!(fingerprint_suffix(&a, items.into_iter()), "abababababab");
    assert_eq!(fingerprint_suffix(&b, items.into_iter()), "ffffabababab");
    assert_eq!(fingerprint_suffix(&c, items.into_iter()), "bcbcbcbc");

    let scratch = Directory::new();
    let mut alice = Profile::create(&scratch.db("alice.sqlite")).unwrap();
    let mut bob = Profile::create(&scratch.db("bob.sqlite")).unwrap();
    let mut carol = Profile::create(&scratch.db("carol.sqlite")).unwrap();
    let (_, sid_b, _) = stage(&mut alice, &mut bob, NEW, NEW);
    let (_, sid_c, _) = stage(&mut alice, &mut carol, NEW, NEW);
    activate_both(&mut alice, &mut bob, sid_b);
    activate_both(&mut alice, &mut carol, sid_c);
    let bob_id = bob.identity().unwrap().0;
    let carol_id = carol.identity().unwrap().0;
    let alias = "同名 🐺";
    alice
        .edit_contact(bob_id, ContactSettings::with_alias(alias.into()))
        .unwrap();
    alice
        .edit_contact(
            carol_id,
            ContactSettings {
                alias: alias.into(),
                pinned: true,
                groups: vec!["同学".into()],
            },
        )
        .unwrap();
    let matches = alice.contacts("同名", None).unwrap();
    assert_eq!(matches.len(), 2);
    assert_eq!((matches[0].id, matches[0].sid), (carol_id, sid_c));
    assert_eq!((matches[1].id, matches[1].sid), (bob_id, sid_b));
    assert_ne!(matches[0].fingerprint_suffix, matches[1].fingerprint_suffix);
    assert_eq!(alice.contacts("同名", Some("同学")).unwrap().len(), 1);
    alice
        .edit_contact(carol_id, ContactSettings::default())
        .unwrap();
    assert_eq!(alice.contacts("同名", None).unwrap().len(), 1);
    let carol_record = alice
        .contacts("", None)
        .unwrap()
        .into_iter()
        .find(|item| item.id == carol_id)
        .unwrap();
    assert!(carol_record.display_name.starts_with("联系人 · "));
    assert!(!carol_record.settings.pinned);
}

#[test]
fn verified_snapshot_preserves_live_wal_contacts_and_history_without_overwrite() {
    let dir = Directory::new();
    let source = dir.db("source");
    let mut a = Profile::create(&source).unwrap();
    let mut b = Profile::create(&dir.db("peer")).unwrap();
    let (_, sid, _) = stage(&mut a, &mut b, NEW, NEW);
    let (sent, reply) = activate_both(&mut a, &mut b, sid);
    let theirs = b.identity().unwrap().0;
    a.edit_contact(
        theirs,
        ContactSettings {
            alias: "Bob".into(),
            pinned: true,
            groups: vec!["测试".into()],
        },
    )
    .unwrap();
    let destination = dir.db("checkpoint.sqlite");
    let stale = dir.db("checkpoint.sqlite-wal");
    fs::write(&stale, b"unrelated").unwrap();
    assert_eq!(a.backup_verified(&destination), Err(Error::Conflict));
    assert!(!destination.exists());
    assert_eq!(fs::read(&stale).unwrap(), b"unrelated");
    fs::remove_file(stale).unwrap();
    a.backup_verified(&destination).unwrap();
    assert!(!sidecars(&destination).any(|p| p.exists()));
    let bytes = fs::read(&destination).unwrap();
    assert_eq!(a.backup_verified(&destination), Err(Error::Exists));
    assert_eq!(fs::read(&destination).unwrap(), bytes);
    let mut copy = Profile::existing(&destination).unwrap();
    copy.unlock().unwrap();
    assert_eq!(a.identity(), copy.identity());
    assert_eq!(a.target(sid), copy.target(sid));
    let contact = copy.contacts("", None).unwrap().remove(0);
    assert!(contact.settings.pinned && contact.settings.alias == "Bob");
    assert_eq!(contact.settings.groups, ["测试"]);
    assert!(copy.open_direct(&sent, || true).unwrap().own);
    assert_eq!(
        copy.open_direct(&reply, || true).unwrap().text(),
        "好的，Alice 👋"
    );
    let broken = dir.db("broken");
    fs::write(&broken, &bytes[..80]).unwrap();
    assert!(Profile::existing(&broken).unwrap().unlock().is_err());
    assert!(a.identity().is_ok());
    a.lock();
    assert_eq!(a.backup_verified(&dir.db("locked")), Err(Error::Locked));
    assert!(!dir.db("locked").exists());
}
