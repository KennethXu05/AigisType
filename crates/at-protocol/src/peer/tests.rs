use super::*;

const NEW: Pairing = Pairing::New { expected: None };

struct Linked {
    alice: Peer,
    bob: Peer,
    m1: Vec<u8>,
    m2: Vec<u8>,
    h: HandshakeId,
    sid: SessionId,
}

fn negotiate() -> Linked {
    let (mut alice, mut bob) = (Peer::new().unwrap(), Peer::new().unwrap());
    let (h, m1) = alice.create_invite(NEW).unwrap();
    let preview = bob.preview_invite(&m1).unwrap();
    let (b, m2) = bob.accept_invite(&m1, preview.file_hash, NEW).unwrap();
    let a = alice.accept_response(&m2).unwrap();
    assert_eq!(a.check, b.check);
    assert_eq!(a.sid, b.sid);
    Linked {
        alice,
        bob,
        m1,
        m2,
        h,
        sid: a.sid,
    }
}

fn send(peer: &mut Peer, sid: SessionId, body: &str) -> Vec<u8> {
    let message = peer.prepare_direct(sid, body).unwrap();
    let mut raw = Vec::new();
    peer.export_direct(&message, |packet| {
        raw.extend_from_slice(packet);
        Ok(())
    })
    .unwrap();
    raw
}

fn establish(link: &mut Linked) -> (Vec<u8>, Vec<u8>) {
    let Linked {
        alice, bob, h, sid, ..
    } = link;
    alice.confirm_identity(*h, true).unwrap();
    bob.confirm_identity(*h, true).unwrap();
    let sent = send(alice, *sid, "hello");
    assert_eq!(bob.open_direct(&sent, || true).unwrap().text(), "hello");
    let reply = send(bob, *sid, "good evening");
    assert_eq!(
        alice.open_direct(&reply, || true).unwrap().text(),
        "good evening"
    );
    (sent, reply)
}

#[test]
fn repeated_steps_are_idempotent_and_do_not_extend_the_deadline() {
    let mut p = negotiate();
    let first_deadline = p.alice.next_expiry().unwrap();
    let second_deadline = p.bob.next_expiry().unwrap();
    let preview = p.bob.preview_invite(&p.m1).unwrap();
    let (b, same_response) = p.bob.accept_invite(&p.m1, preview.file_hash, NEW).unwrap();
    assert_eq!(b.sid, p.sid);
    assert_eq!(same_response, p.m2);
    assert_eq!(p.alice.accept_response(&p.m2).unwrap().sid, p.sid);
    assert_eq!(p.alice.saved_invite(p.h).unwrap(), p.m1);
    assert_eq!(p.bob.saved_response(p.h).unwrap(), p.m2);
    assert_eq!(p.alice.next_expiry(), Some(first_deadline));
    assert_eq!(p.bob.next_expiry(), Some(second_deadline));
    p.alice.expire(first_deadline);
    p.bob.expire(second_deadline);
    assert_eq!(p.alice.accept_response(&p.m2).err(), Some(Error::Unknown));
    assert_eq!(p.bob.saved_response(p.h).err(), Some(Error::Unknown));
    let (new_h, _) = p.alice.create_invite(NEW).unwrap();
    assert_ne!(new_h, p.h);
    eprintln!(
        "PK-02/03 original bytes before expiry, no deadline extension, old response unusable"
    );
}

#[test]
fn expired_invitation_cannot_continue_at_each_pending_step() {
    for completed in 0..5 {
        let (mut alice, mut bob) = (Peer::new().unwrap(), Peer::new().unwrap());
        let (h, m1) = alice.create_invite(NEW).unwrap();
        let preview = bob.preview_invite(&m1).unwrap();
        let (view, m2) = bob.accept_invite(&m1, preview.file_hash, NEW).unwrap();
        if completed >= 1 {
            alice.accept_response(&m2).unwrap();
        }
        if completed >= 2 {
            bob.confirm_identity(h, true).unwrap();
        }
        if completed >= 3 {
            alice.confirm_identity(h, true).unwrap();
        }
        if completed >= 4 {
            send(&mut alice, view.sid, "first");
        }
        let deadline = alice.next_expiry().unwrap();
        alice.expire(deadline);
        let deadline = bob.next_expiry().unwrap();
        bob.expire(deadline);
        assert_eq!(alice.accept_response(&m2).err(), Some(Error::Unknown));
        assert_eq!(alice.state(view.sid), Err(Error::Unknown));
        assert_eq!(bob.state(view.sid), Err(Error::Unknown));
    }
    eprintln!("PK-03 expiry clears every pending permission state");
}

#[test]
fn damaged_well_signed_kem_ciphertext_cannot_confirm_shared_secret() {
    let (mut alice, mut bob) = (Peer::new().unwrap(), Peer::new().unwrap());
    let (h, m1) = alice.create_invite(NEW).unwrap();
    let preview = bob.preview_invite(&m1).unwrap();
    let Packet::Init(init) = wire::parse(&m1).unwrap() else {
        panic!("INIT")
    };
    let (mut ct, bob_secret) = native::encapsulate(init.ephemeral).unwrap();
    ct[0] ^= 1;
    let mut changed_response = wire::prefix(2).to_vec();
    changed_response.extend(h);
    changed_response.extend(preview.file_hash);
    changed_response.extend(native::random::<16>().unwrap());
    wire::push_field(&mut changed_response, &bob.public);
    wire::push_field(&mut changed_response, &ct);
    let m2 = sign_packet(&bob.signing, "resp", changed_response).unwrap();

    // B's genuine encapsulated secret is used with the same changed, re-signed M2
    // as A. Thus the PIN and transcript agree while implicit rejection can change SS.
    let (sid, check, keys) = derive(bob.crypto, &alice.id, &bob.id, &m1, &m2, bob_secret).unwrap();
    bob.pending.insert(
        h,
        Pending {
            deadline: Instant::now() + PAIRING_WINDOW,
            intent: NEW,
            invite: m1,
            phase: Phase::Negotiated(Box::new(Negotiated {
                session: Session {
                    h,
                    sid,
                    identity: alice.id,
                    public_key: alice.public,
                    direction: Direction::BToA,
                    keys,
                    outbound: HashSet::new(),
                },
                response: m2.clone(),
                check,
                state: State::CheckB,
            })),
        },
    );
    let a = alice
        .accept_response(&m2)
        .expect("pinned PQMagic implicitly rejects equal-length corrupt ct");
    assert_eq!(a.check, check);
    assert_eq!(a.sid, sid);
    alice.confirm_identity(h, true).unwrap();
    bob.confirm_identity(h, true).unwrap();
    let packet = send(&mut alice, sid, "invalid shared secret");
    assert_eq!(
        bob.open_direct(&packet, || true).err(),
        Some(Error::Verification)
    );
    assert_eq!(bob.state(sid), Ok(State::WaitFirstB));
    assert_eq!(alice.state(sid), Ok(State::WaitReplyA));
    eprintln!("CR-03 matched transcript and safety code; damaged ct still fails first DIRECT");
}

#[test]
fn output_failure_own_packets_and_cancelled_or_invalid_plaintext_cannot_activate() {
    let Linked {
        mut alice,
        mut bob,
        h,
        sid,
        ..
    } = negotiate();
    let mut packet = Vec::new();
    assert_eq!(
        alice.prepare_direct(sid, "early").err(),
        Some(Error::WrongState)
    );
    alice.confirm_identity(h, true).unwrap();
    let prepared = alice.prepare_direct(sid, " \r\n你好 👋\n ").unwrap();
    assert_eq!(
        alice.export_direct(&prepared, |bytes| {
            packet.extend_from_slice(bytes);
            Err(std::io::Error::other("synthetic output failure"))
        }),
        Err(Error::Output)
    );
    assert_eq!(alice.state(sid), Ok(State::ReadyA));
    assert_eq!(
        alice.open_direct(&packet, || true).err(),
        Some(Error::Verification)
    );
    alice
        .export_direct(&prepared, |bytes| {
            assert_eq!(bytes, packet);
            Ok(())
        })
        .unwrap();
    assert_eq!(
        alice.open_direct(&packet, || true).unwrap().text(),
        " \r\n你好 👋\n "
    );
    assert_eq!(alice.state(sid), Ok(State::WaitReplyA));
    assert_eq!(
        bob.open_direct(&packet, || true).err(),
        Some(Error::WrongState)
    );
    bob.confirm_identity(h, true).unwrap();
    assert_eq!(
        bob.open_direct(&packet, || false).err(),
        Some(Error::Cancelled)
    );
    let (a_session, _) = alice.session(sid).unwrap();
    let nonce = native::random::<24>().unwrap();
    let mut invalid = wire::prefix(0x10).to_vec();
    invalid.extend(sid);
    invalid.push(0);
    invalid.extend(nonce);
    invalid.extend(
        alice
            .crypto
            .seal(&a_session.keys.dm_ab, &nonce, b"\xff", &invalid)
            .unwrap(),
    );
    assert_eq!(
        bob.open_direct(&invalid, || true).err(),
        Some(Error::Verification)
    );
    assert_eq!(bob.state(sid), Ok(State::WaitFirstB));
    assert_eq!(
        bob.open_direct(&packet, || true).unwrap().text(),
        " \r\n你好 👋\n "
    );
    assert_eq!(bob.state(sid), Ok(State::ActiveB));
    eprintln!("PK-05 / DM-05 failed export, own message, invalid UTF-8 and cancelled reveal");
}

#[test]
fn simultaneous_invites_and_explicit_replacement_leave_old_session_intact_until_active() {
    let (mut alice, mut bob) = (Peer::new().unwrap(), Peer::new().unwrap());
    let (h, m1) = alice.create_invite(NEW).unwrap();
    let (discard_h, competing) = bob.create_invite(NEW).unwrap();
    let (b, m2) = bob
        .accept_invite(&m1, bob.preview_invite(&m1).unwrap().file_hash, NEW)
        .unwrap();
    alice
        .accept_invite(
            &competing,
            alice.preview_invite(&competing).unwrap().file_hash,
            NEW,
        )
        .unwrap();
    assert_eq!(alice.accept_response(&m2).err(), Some(Error::Conflict));
    alice.cancel(discard_h).unwrap();
    bob.cancel(discard_h).unwrap();
    alice.accept_response(&m2).unwrap();
    let mut linked = Linked {
        alice,
        bob,
        h,
        sid: b.sid,
        m1,
        m2,
    };
    let (old_packet, _) = establish(&mut linked);
    let Linked {
        alice,
        bob,
        sid: old,
        ..
    } = &mut linked;

    let a_intent = Pairing::Replace {
        previous: *old,
        expected: Some(bob.id),
    };
    let b_intent = Pairing::Replace {
        previous: *old,
        expected: Some(alice.id),
    };
    let (h, new_init) = alice.create_invite(a_intent).unwrap();
    let preview = bob.preview_invite(&new_init).unwrap();
    assert_eq!(
        bob.accept_invite(&new_init, preview.file_hash, NEW).err(),
        Some(Error::Conflict)
    );
    let (b, new_resp) = bob
        .accept_invite(&new_init, preview.file_hash, b_intent)
        .unwrap();
    let a = alice.accept_response(&new_resp).unwrap();
    assert_ne!(a.sid, *old);
    assert_eq!(a.sid, b.sid);
    assert_eq!(
        bob.open_direct(&old_packet, || true).unwrap().text(),
        "hello"
    );
    assert_eq!(alice.state(*old), Ok(State::ActiveA));
    alice.confirm_identity(h, true).unwrap();
    bob.confirm_identity(h, true).unwrap();
    let sent = send(alice, a.sid, "replacement");
    bob.open_direct(&sent, || true).unwrap();
    assert_eq!(bob.state(*old), Err(Error::Unknown));
    assert_eq!(
        bob.open_direct(&old_packet, || true).err(),
        Some(Error::Unknown)
    );
    assert_eq!(alice.state(*old), Ok(State::ActiveA));
    let response = send(bob, a.sid, "accepted");
    alice.open_direct(&response, || true).unwrap();
    assert_eq!(alice.state(*old), Err(Error::Unknown));
    assert_eq!(alice.state(a.sid), Ok(State::ActiveA));
    eprintln!("PK-02 simultaneous invites and atomic local replacement");
}
