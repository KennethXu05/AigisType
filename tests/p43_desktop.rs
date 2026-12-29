//! Compiled only into the separate ci-smoke executable. No UI data or real clipboard input.
use super::*;

fn exchange(a: &mut Engine, b: &mut Engine, sid: SessionId, file: &str) -> Result<()> {
    let target = a.profile.target(sid).map_err(pp)?;
    let body = format!(" {file} 👋\r\n{}\n ", "明天".repeat(220));
    let path = a.data.join(file);
    let epoch = a.gate.lock_epoch.load(Ordering::Acquire);
    for (recipient, generation) in [
        (target, epoch.wrapping_sub(1)),
        (
            Target {
                revision: target.revision + 1,
                ..target
            },
            epoch,
        ),
    ] {
        assert!(a
            .compose(
                recipient,
                SecretText::new(body.clone()),
                Some(path.clone()),
                0,
                0,
                generation
            )
            .is_err());
        assert!(!path.exists());
    }
    a.compose(
        target,
        SecretText::new(body.clone()),
        Some(path.clone()),
        0,
        0,
        epoch,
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

pub async fn measure_open(app: &AppHandle) {
    use tauri::Manager;
    let mut values = Vec::new();
    for _ in 0..30 {
        let (tx, rx) = mpsc::channel();
        let handle = app.clone();
        app.run_on_main_thread(move || {
            let main = handle.get_webview_window("main").unwrap();
            main.hide().unwrap();
            let start = Instant::now();
            crate::show_main(&handle, true);
            assert!(main.is_visible().unwrap());
            tx.send(start.elapsed().as_micros()).unwrap();
        })
        .unwrap();
        values.push(
            tauri::async_runtime::spawn_blocking(move || {
                rx.recv_timeout(Duration::from_secs(8)).unwrap()
            })
            .await
            .unwrap(),
        );
    }
    println!("OPEN_US {values:?}");
}

fn measure_decrypt(a: &mut Engine, b: &mut Engine, sid: SessionId) -> Result<()> {
    let target = a.profile.target(sid).map_err(pp)?;
    let body = "测试".repeat(5);
    assert_eq!(body.len(), 30);
    let prepared = a.profile.prepare_direct(target, &body).map_err(pp)?;
    let mut bytes = Vec::new();
    a.profile
        .export_direct(&prepared, |packet| {
            bytes.extend_from_slice(packet);
            Ok(())
        })
        .map_err(pp)?;
    let mut samples = Vec::new();
    for _ in 0..30 {
        let start = Instant::now();
        let opened = b.profile.open_direct(&bytes, || true).map_err(pp)?;
        samples.push(start.elapsed().as_micros());
        assert_eq!(opened.text(), body);
    }
    println!("DECRYPT_US {samples:?}");
    Ok(())
}

pub fn run(a: &mut Engine) -> Result<()> {
    assert!(choose_file("").is_err());
    assert!(!choose_file(&"a".repeat(1060))?);
    assert!(choose_file(&"a".repeat(1061))?);
    assert!(choose_file(&"👋".repeat(8192))?);
    assert!(choose_file(&"👋".repeat(8193)).is_err());
    let initial = a.snapshot()?;
    assert!(!initial.exists && !initial.unlocked);
    assert_eq!(initial.macos, cfg!(target_os = "macos"));
    if !initial.hotkeys.no_hotkeys {
        assert!(
            initial.hotkeys.conflicts.is_empty(),
            "shortcut conflict in isolated runner"
        );
    }
    let handle = a.app.clone();
    let shortcuts = handle.state::<crate::hotkeys::Hotkeys>();
    let mut edited = initial.hotkeys.keys;
    edited.swap(0, 1);
    edited[3] = crate::hotkeys::Chord {
        key: b'J',
        mods: 15,
    };
    shortcuts.save(&a.app, edited)?;
    assert_eq!(a.snapshot()?.hotkeys.keys, edited);
    shortcuts.save(&a.app, initial.hotkeys.keys)?;
    assert_eq!(a.snapshot()?.hotkeys.keys, initial.hotkeys.keys);
    println!("PASS shortcut swap, rebind and restore");
    let mut b = Engine::new(
        a.data.join("peer"),
        Arc::default(),
        Arc::default(),
        a.app.clone(),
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
    measure_decrypt(a, &mut b, sid)?;
    for peer in [&mut *a, &mut b] {
        fs::remove_file(
            peer.data
                .join(format!("opened-{}", env!("CARGO_PKG_VERSION"))),
        )
        .unwrap();
        let previous = peer.snapshot()?;
        assert!(previous.contacts[0].active);
        peer.lock();
        assert!(peer.snapshot()?.contacts.is_empty() && peer.staged.is_none());
        assert!(peer
            .new_invite(peer.data.join("locked.aigis"), None)
            .is_err());
        assert_eq!(peer.gate.lock_epoch.load(Ordering::Acquire), 1);
        peer.unlock(false, 1)?;
        {
            let backup = peer
                .data
                .join(format!("before-{}.sqlite", env!("CARGO_PKG_VERSION")));
            let saved = fs::read(&backup).unwrap();
            let mut restored = Engine::new(
                peer.data.join("restore"),
                Arc::default(),
                Arc::default(),
                peer.app.clone(),
            )?;
            assert!(restored.restore(backup.clone(), 1).is_err());
            assert!(!restored.data.join("profile.sqlite").exists());
            restored.restore(backup.clone(), 0)?;
            assert!(restored.restore(backup.clone(), 0).is_err());
            restored.unlock(false, 0)?;
            assert!(restored.snapshot()?.identity == previous.identity);
            assert!(restored.snapshot()?.contacts[0].sid == first.sid);
            restored.lock();
            assert!(restored.restore(backup.clone(), 0).is_err());
            peer.lock();
            peer.unlock(false, 2)?;
            assert!(fs::read(&backup).unwrap() == saved);
        }
        let fresh = peer.snapshot()?;
        assert!(fresh.identity == previous.identity && fresh.contacts[0].sid == first.sid);
    }
    exchange(a, &mut b, sid, "resumed.aigis")?;
    b.lock();
    a.lock();
    Ok(())
}
