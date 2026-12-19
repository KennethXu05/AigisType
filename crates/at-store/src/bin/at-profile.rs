use at_protocol::{wire, Pairing, PairingView, MAX_BODY, MAX_FRAME};
use at_store::{ContactSettings, Deletion, Error, Profile};
use std::{
    fmt::Write as _,
    fs::{File, OpenOptions},
    io::{self, BufRead, Read, Write},
    path::{Component, Path},
    sync::mpsc,
    thread,
    time::Instant,
};

const DB: &str = "profile.sqlite";
const NEW: Pairing = Pairing::New { expected: None };
const MAX_COMMAND: u64 = 4096;

fn hex(bytes: &[u8]) -> String {
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(result, "{byte:02x}").expect("write to String");
    }
    result
}

fn unhex(input: &str) -> Result<Vec<u8>, Error> {
    if input == "-" {
        return Ok(Vec::new());
    }
    if !input.len().is_multiple_of(2) || !input.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(Error::Format);
    }
    (0..input.len() / 2)
        .map(|i| u8::from_str_radix(&input[2 * i..2 * i + 2], 16).map_err(|_| Error::Format))
        .collect()
}

fn array<const N: usize>(input: &str) -> Result<[u8; N], Error> {
    unhex(input)?.try_into().map_err(|_| Error::Format)
}

fn utf8(input: &str) -> Result<String, Error> {
    String::from_utf8(unhex(input)?).map_err(|_| Error::Format)
}

fn local(name: &str) -> io::Result<&Path> {
    let path = Path::new(name);
    let mut parts = path.components();
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].into_iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|suffix| suffix.len() == 1 && suffix.as_bytes()[0].is_ascii_digit())
        });
    if !matches!(parts.next(), Some(Component::Normal(_)))
        || parts.next().is_some()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-_".contains(&byte))
        || name.ends_with('.')
        || name.to_ascii_lowercase().starts_with(DB)
        || device
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(path)
}

fn read(name: &str, max: usize) -> Result<Vec<u8>, Error> {
    let mut raw = Vec::new();
    let file = File::open(local(name).map_err(|_| Error::Path)?).map_err(|_| Error::Path)?;
    file.take((max + 1) as u64)
        .read_to_end(&mut raw)
        .map_err(|_| Error::Path)?;
    if raw.len() > max {
        return Err(Error::Format);
    }
    Ok(raw)
}

fn save(name: &str, bytes: &[u8]) -> io::Result<()> {
    let path = local(name)?;
    let mut file = OpenOptions::new().create_new(true).write(true).open(path)?;
    file.write_all(bytes)?;
    file.flush()
}

fn describe(view: PairingView) -> String {
    format!(
        "{} {} {} {} {}",
        view.state.name(),
        hex(&view.h),
        hex(&view.sid),
        hex(&view.identity),
        view.safety_code()
    )
}

fn execute(
    profile: &mut Profile,
    deletion: &mut Option<Deletion>,
    command: &str,
) -> Result<String, Error> {
    let args: Vec<_> = command.split_ascii_whitespace().collect();
    match args.as_slice() {
        ["create"] => {
            *profile = Profile::create(Path::new(DB))?;
            *deletion = None;
            Ok("unlocked".into())
        }
        ["unlock"] => {
            profile.unlock()?;
            Ok("unlocked".into())
        }
        ["lock"] => {
            profile.lock();
            *deletion = None;
            Ok("locked".into())
        }
        ["id"] => {
            let (id, created) = profile.identity()?;
            Ok(format!("id {} {created}", hex(&id)))
        }
        ["invite", file] => {
            let (h, bytes) = profile.create_invite(NEW)?;
            if save(file, &bytes).is_err() {
                profile.cancel(h)?;
                return Err(Error::Path);
            }
            Ok(format!("WAIT_RESP {}", hex(&h)))
        }
        ["preview", file] => {
            let found = profile.preview_invite(&read(file, MAX_FRAME)?)?;
            Ok(format!(
                "preview {} {} {}",
                hex(&found.h),
                hex(&found.identity),
                hex(&found.file_hash)
            ))
        }
        ["accept", file, hash, reply] => {
            let (view, bytes) =
                profile.accept_invite(&read(file, MAX_FRAME)?, array(hash)?, NEW)?;
            save(reply, &bytes).map_err(|_| Error::Path)?;
            Ok(describe(view))
        }
        ["response", file] => Ok(describe(profile.accept_response(&read(file, MAX_FRAME)?)?)),
        ["confirm", h, "match"] => Ok(profile.confirm(array(h)?, true)?.name().into()),
        ["confirm", h, "mismatch"] => Ok(profile.confirm(array(h)?, false)?.name().into()),
        ["status", sid] => {
            let sid = array(sid)?;
            Ok(format!(
                "{} {}",
                profile.session_state(sid)?.name(),
                profile.target(sid)?.revision
            ))
        }
        ["send", sid, body, output] => {
            struct Draft(Vec<u8>);
            impl Drop for Draft {
                fn drop(&mut self) {
                    aigis_native::erase_bytes(&mut self.0);
                }
            }
            let draft = Draft(read(body, MAX_BODY)?);
            let text = std::str::from_utf8(&draft.0).map_err(|_| Error::Format)?;
            let target = profile.target(array(sid)?)?;
            let packet = profile.prepare_direct(target, text)?;
            if *output == "-" {
                let mut text = String::new();
                profile.export_direct(&packet, |bytes| {
                    text = wire::encode_text(bytes).map_err(|_| io::ErrorKind::InvalidData)?;
                    Ok(())
                })?;
                return Ok(text);
            }
            profile.export_direct(&packet, |packet| save(output, packet))?;
            Ok("sent".into())
        }
        [mode @ ("view" | "view-text"), source] => {
            let raw = if *mode == "view-text" {
                wire::decode_text(source).map_err(|_| Error::Format)?
            } else {
                read(source, MAX_FRAME)?
            };
            let view = profile.open_direct(&raw, || true)?;
            let digest = aigis_native::Crypto::new()?.sha256(view.text().as_bytes())?;
            let alias = profile
                .contacts("", None)?
                .into_iter()
                .find(|contact| contact.id == view.identity)
                .map(|contact| hex(contact.display_name.as_bytes()))
                .unwrap_or_else(|| "-".into());
            Ok(format!(
                "view {} {} {} {alias}",
                if view.own { "own" } else { "peer" },
                hex(&view.identity),
                hex(&digest)
            ))
        }
        ["edit", id, alias, pinned, groups @ ..] => {
            let pinned = match *pinned {
                "0" => false,
                "1" => true,
                _ => return Err(Error::Format),
            };
            let settings = ContactSettings {
                alias: utf8(alias)?,
                pinned,
                groups: groups
                    .iter()
                    .map(|group| utf8(group))
                    .collect::<Result<_, _>>()?,
            };
            profile.edit_contact(array(id)?, settings)?;
            Ok("saved".into())
        }
        ["contacts", query] => {
            let contacts = profile.contacts(&utf8(query)?, None)?;
            let mut fields = vec!["contacts".to_owned()];
            for contact in contacts {
                fields.push(format!(
                    "{},{},{},{},{}",
                    hex(&contact.id),
                    hex(&contact.sid),
                    contact.revision,
                    u8::from(contact.settings.pinned),
                    hex(contact.display_name.as_bytes())
                ));
            }
            Ok(fields.join(" "))
        }
        ["delete-plan", id] => {
            *deletion = Some(profile.plan_delete(array(id)?)?);
            Ok("confirmation required".into())
        }
        ["delete-confirm"] => {
            profile.delete_confirmed(deletion.take().ok_or(Error::InvalidContact)?)?;
            Ok("revoked".into())
        }
        _ => Err(Error::Format),
    }
}

fn emit(line: &str) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{line}")?;
    stdout.flush()
}

fn main() -> io::Result<()> {
    let mut profile =
        Profile::existing(Path::new(DB)).map_err(|error| io::Error::other(format!("{error:?}")))?;
    let mut deletion = None;
    emit("ready")?;
    let (tx, rx) = mpsc::sync_channel(0);
    thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        loop {
            let mut line = String::new();
            let Ok(size) = (&mut stdin).take(MAX_COMMAND + 1).read_line(&mut line) else {
                break;
            };
            if size == 0 || size as u64 > MAX_COMMAND || !line.ends_with('\n') {
                break;
            }
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    loop {
        let command = match profile.next_expiry() {
            Some(deadline) => {
                match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(line) => line,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        profile.expire(Instant::now());
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            None => match rx.recv() {
                Ok(line) => line,
                Err(_) => break,
            },
        };
        if command.trim_end() == "quit" {
            profile.lock();
            return emit("closed");
        }
        match execute(&mut profile, &mut deletion, &command) {
            Ok(line) => emit(&line)?,
            Err(error) => emit(&format!("error {error:?}"))?,
        }
    }
    Ok(())
}
