use at_protocol::{wire, Error, Pairing, PairingView, Peer, Viewed, MAX_BODY, MAX_FRAME};
use std::{
    fmt::Write as _,
    fs::{File, OpenOptions},
    io::{self, BufRead, Read, Write},
    path::{Component, Path},
    sync::mpsc,
    thread,
    time::Instant,
};

type CommandResult = Result<String, Error>;
const MAX_COMMAND: u64 = 4096;
const NEW: Pairing = Pairing::New { expected: None };

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(text, "{byte:02x}").expect("write to String");
    }
    text
}

fn parse_hex<const N: usize>(text: &str) -> Result<[u8; N], Error> {
    if text.len() != 2 * N || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::WrongState);
    }
    let mut out = [0; N];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).map_err(|_| Error::WrongState)?;
    }
    Ok(out)
}

fn local(name: &str) -> io::Result<&Path> {
    let path = Path::new(name);
    let mut parts = path.components();
    if matches!(parts.next(), Some(Component::Normal(_)))
        && parts.next().is_none()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
    {
        return Ok(path);
    }
    Err(io::Error::from(io::ErrorKind::InvalidInput))
}

fn read(name: &str, limit: usize) -> Result<Vec<u8>, Error> {
    let mut contents = Vec::new();
    File::open(local(name).map_err(|_| Error::Output)?)
        .and_then(|file| file.take((limit + 1) as u64).read_to_end(&mut contents))
        .map_err(|_| Error::Output)?;
    if contents.len() > limit {
        return Err(Error::Wire(wire::Error::Length));
    }
    Ok(contents)
}

fn save(name: &str, bytes: &[u8]) -> io::Result<()> {
    let path = local(name)?;
    let mut file = OpenOptions::new().create_new(true).write(true).open(path)?;
    file.write_all(bytes)?;
    file.flush()
}

fn pairing(view: PairingView) -> String {
    format!(
        "{} {} {} {} {}",
        view.state.name(),
        hex(&view.h),
        hex(&view.sid),
        hex(&view.identity),
        view.safety_code()
    )
}

fn viewed(view: Viewed) -> CommandResult {
    let digest = aigis_native::Crypto::new()?.sha256(view.text().as_bytes())?;
    Ok(format!(
        "view {} {} {}",
        if view.own { "own" } else { "peer" },
        hex(&view.identity),
        hex(&digest)
    ))
}

fn run(peer: &mut Peer, command: &str) -> CommandResult {
    let fields: Vec<_> = command.split_ascii_whitespace().collect();
    match fields.as_slice() {
        ["id"] => Ok(format!("id {}", hex(&peer.identity()))),
        ["invite", file] => {
            let (h, bytes) = peer.create_invite(NEW)?;
            if save(file, &bytes).is_err() {
                peer.cancel(h)?;
                return Err(Error::Output);
            }
            Ok(format!("{} {}", peer.pending_status(h)?.name(), hex(&h)))
        }
        ["invite-again", h, file] => {
            save(file, peer.saved_invite(parse_hex(h)?)?).map_err(|_| Error::Output)?;
            Ok("saved".into())
        }
        ["preview", file] => {
            let preview = peer.preview_invite(&read(file, MAX_FRAME)?)?;
            Ok(format!(
                "preview {} {} {}",
                hex(&preview.h),
                hex(&preview.identity),
                hex(&preview.file_hash)
            ))
        }
        ["accept", file, hash, output] => {
            let (view, bytes) =
                peer.accept_invite(&read(file, MAX_FRAME)?, parse_hex(hash)?, NEW)?;
            save(output, &bytes).map_err(|_| Error::Output)?;
            Ok(pairing(view))
        }
        ["response-again", h, file] => {
            save(file, peer.saved_response(parse_hex(h)?)?).map_err(|_| Error::Output)?;
            Ok("saved".into())
        }
        ["response", file] => Ok(pairing(peer.accept_response(&read(file, MAX_FRAME)?)?)),
        ["confirm", h, "match"] => Ok(peer.confirm_identity(parse_hex(h)?, true)?.name().into()),
        ["confirm", h, "mismatch"] => {
            Ok(peer.confirm_identity(parse_hex(h)?, false)?.name().into())
        }
        ["cancel", h] => {
            peer.cancel(parse_hex(h)?)?;
            Ok("cancelled".into())
        }
        ["pending", h] => Ok(peer.pending_status(parse_hex(h)?)?.name().into()),
        ["status", sid] => Ok(peer.state(parse_hex(sid)?)?.name().into()),
        ["send", sid, plaintext, output] => {
            let bytes = read(plaintext, MAX_BODY)?;
            let text = std::str::from_utf8(&bytes).map_err(|_| Error::InvalidBody)?;
            let message = peer.prepare_direct(parse_hex(sid)?, text)?;
            peer.export_direct(&message, |packet| {
                if *output == "-" {
                    let encoded = wire::encode_text(packet)
                        .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
                    emit(&encoded)
                } else {
                    save(output, packet)
                }
            })?;
            Ok("sent".into())
        }
        ["view", file] => viewed(peer.open_direct(&read(file, MAX_FRAME)?, || true)?),
        // Strip only the command and its delimiter so the wire decoder sees the actual text.
        _ if command.starts_with("view-text ") => {
            let bytes = wire::decode_text(&command["view-text ".len()..])?;
            viewed(peer.open_direct(&bytes, || true)?)
        }
        _ => Err(Error::WrongState),
    }
}

fn emit(line: &str) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{line}")?;
    stdout.flush()
}

fn serve() -> io::Result<()> {
    let mut peer = Peer::new().map_err(|error| io::Error::other(format!("{error:?}")))?;
    emit("ready")?;
    let (tx, rx) = mpsc::sync_channel(0);
    thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        loop {
            let mut command = String::new();
            let size = (&mut stdin).take(MAX_COMMAND + 1).read_line(&mut command);
            match size {
                Ok(n) if n > 0 && (n as u64) <= MAX_COMMAND && command.ends_with('\n') => {
                    command.pop();
                    if command.ends_with('\r') {
                        command.pop();
                    }
                    if tx.send(command).is_err() {
                        break;
                    }
                }
                _ => break,
            }
        }
    });
    loop {
        let command = match peer.next_expiry() {
            Some(deadline) => {
                match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(command) => command,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        peer.expire(Instant::now());
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            None => match rx.recv() {
                Ok(command) => command,
                Err(_) => break,
            },
        };
        if command == "quit" || command == "lock" {
            peer.cancel_all_pairings();
            drop(peer);
            return emit("closed");
        }
        match run(&mut peer, &command) {
            Ok(result) => emit(&result)?,
            Err(error) => emit(&format!("error {error:?}"))?,
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    serve()
}
