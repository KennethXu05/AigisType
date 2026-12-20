//! Compiled only into the separate ci-smoke executable. No UI data or real clipboard input.
use super::*;

fn exchange(a: &mut Engine, b: &mut Engine, sid: SessionId, file: &str) -> Result<()> {
    let target = a.profile.target(sid).map_err(pp)?;
    let body = format!(" {file} 👋\r\n{}\n ", "明天".repeat(220));
    let path = a.data.join(file);
    a.send(
        target,
        SecretText::new(body.clone()),
        Some(path.clone()),
        0,
        0,
        || true,
    )?;
    assert_eq!(b.stage_file(path)?.kind, "direct");
    let packet = &b.staged.as_ref().unwrap().bytes;
    assert_eq!(
        b.profile.open_direct(packet, || true).map_err(pp)?.text(),
        body
    );
    let mut bad = packet.clone();
    *bad.last_mut().unwrap() ^= 1;
    assert!(b.profile.open_direct(&bad, || true).is_err());
    Ok(())
}

pub fn run(a: &mut Engine) -> Result<()> {
    let initial = a.snapshot()?;
    assert!(!initial.exists && !initial.unlocked);
    assert_eq!(initial.macos, cfg!(target_os = "macos"));
    if !initial.no_hotkeys {
        assert!(
            initial.conflicts.is_empty(),
            "shortcut conflict in isolated runner"
        );
    }
    let mut b = Engine::new(
        a.data.join("peer"),
        Arc::default(),
        Arc::default(),
        a.app.clone(),
        false,
        vec![],
        true,
    )?;
    a.unlock(true, 0)?;
    b.unlock(true, 0)?;
    let init = a.data.join("invite.aigis");
    let resp = b.data.join("response.aigis");
    let invite = a.new_invite(init.clone(), None)?;
    assert_eq!(b.stage_file(init)?.kind, "init");
    b.import_control(Some(resp.clone()), None)?;
    assert_eq!(a.stage_file(resp)?.kind, "response");
    a.import_control(None, None)?;
    let first = a.snapshot()?.pending.pop().unwrap();
    let second = b.snapshot()?.pending.pop().unwrap();
    assert!(first.code == second.code && first.sid == second.sid && first.h == invite.h);
    let sid = id(&first.sid)?;
    a.confirm(id(&first.h)?, true, "Bob".into())?;
    b.confirm(id(&second.h)?, true, "Alice".into())?;
    exchange(a, &mut b, sid, "first.aigis")?;
    exchange(&mut b, a, sid, "reply.aigis")?;
    for peer in [&mut *a, &mut b] {
        let previous = peer.snapshot()?;
        assert!(previous.contacts[0].active);
        peer.lock();
        assert!(peer.snapshot()?.contacts.is_empty() && peer.staged.is_none());
        assert!(peer
            .new_invite(peer.data.join("locked.aigis"), None)
            .is_err());
        peer.unlock(false, 0)?;
        let fresh = peer.snapshot()?;
        assert!(fresh.identity == previous.identity && fresh.contacts[0].sid == first.sid);
    }
    exchange(a, &mut b, sid, "resumed.aigis")?;
    b.lock();
    a.lock();
    Ok(())
}
