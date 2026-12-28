use crate::{
    platform,
    view::{self, Gate, Ticket},
};
use aigis_native::{erase_bytes, Crypto};
use at_protocol::{
    text_length,
    wire::{self, HandshakeId, Packet, SessionId},
    Pairing, PairingView, State, MAX_BODY, MAX_FRAME, MAX_TEXT,
};
use at_store::{ContactSettings, Prepared, Profile, Target};
use serde::Serialize;
use std::{
    collections::HashMap,
    fmt::Write as _,
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, EventTarget};

#[cfg(feature = "ci-smoke")]
#[path = "../../../tests/p43_desktop.rs"]
pub mod smoke;

pub type Result<T> = std::result::Result<T, String>;
type Task = Box<dyn FnOnce(&mut Engine) + Send>;
const IDLE_LIMIT: Duration = Duration::from_secs(300);

pub struct SecretText(String);
impl SecretText {
    pub fn new(value: String) -> Self {
        Self(value)
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl Drop for SecretText {
    fn drop(&mut self) {
        erase_bytes(&mut std::mem::take(&mut self.0).into_bytes());
    }
}

#[derive(Clone)]
pub struct Actor {
    tasks: mpsc::SyncSender<Task>,
    pub gate: Arc<Gate>,
    pub outbound: Arc<crate::outbound::Outbound>,
    want_lock: Arc<AtomicBool>,
}

impl Actor {
    pub fn spawn(
        root: PathBuf,
        app: AppHandle,
        shift: bool,
        conflicts: Vec<String>,
        no_hotkeys: bool,
    ) -> Result<Self> {
        let (tasks, work) = mpsc::sync_channel::<Task>(24);
        let gate = Arc::new(Gate::default());
        let want_lock = Arc::new(AtomicBool::new(false));
        let outbound = Arc::new(crate::outbound::Outbound::default());
        let actor = Self {
            outbound: outbound.clone(),
            tasks,
            gate: gate.clone(),
            want_lock: want_lock.clone(),
        };
        let (ready, startup) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("aigis-profile".into())
            .spawn(move || {
                let mut engine =
                    match Engine::new(root, gate, outbound, app, shift, conflicts, no_hotkeys) {
                        Ok(engine) => engine,
                        Err(error) => {
                            let _ = ready.send(Err(error));
                            return;
                        }
                    };
                let _ = ready.send(Ok(()));
                loop {
                    if want_lock.swap(false, Ordering::AcqRel) {
                        engine.lock();
                    }
                    engine.expire();
                    let wake = engine.next_deadline();
                    let task = match wake {
                        Some(deadline) => match work
                            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                        {
                            Ok(task) => task,
                            Err(mpsc::RecvTimeoutError::Timeout) => continue,
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        },
                        None => match work.recv() {
                            Ok(task) => task,
                            Err(_) => break,
                        },
                    };
                    if want_lock.swap(false, Ordering::AcqRel) {
                        engine.lock();
                    }
                    engine.expire();
                    task(&mut engine);
                }
                engine.lock();
            })
            .map_err(|_| "无法启动资料库线程。".to_owned())?;
        startup
            .recv()
            .map_err(|_| "资料库初始化失败。".to_owned())??;
        Ok(actor)
    }

    pub fn enqueue(&self, run: impl FnOnce(&mut Engine) + Send + 'static) -> bool {
        self.tasks.try_send(Box::new(run)).is_ok()
    }

    pub async fn request<T: Send + 'static>(
        &self,
        run: impl FnOnce(&mut Engine) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (send, answer) = mpsc::sync_channel(1);
        if !self.enqueue(move |engine| {
            let _ = send.send(run(engine));
        }) {
            return Err("正在处理其他操作，请重试。".into());
        }
        tauri::async_runtime::spawn_blocking(move || {
            answer.recv().map_err(|_| "资料库线程已关闭。".to_owned())?
        })
        .await
        .map_err(|_| "后台操作失败。".to_owned())?
    }

    pub fn force_lock(&self, app: &AppHandle) {
        self.outbound.reset(None);
        self.gate.lock_epoch.fetch_add(1, Ordering::AcqRel);
        self.gate.unlocked.store(false, Ordering::Release);
        view::clear_all(app, &self.gate);
        self.want_lock.store(true, Ordering::Release);
        self.enqueue(|_| {});
    }
}

pub struct Engine {
    profile: Profile,
    data: PathBuf,
    app: AppHandle,
    gate: Arc<Gate>,
    outbound: Arc<crate::outbound::Outbound>,
    shift: bool,
    conflicts: Vec<String>,
    no_hotkeys: bool,
    last_used: Option<Instant>,
    pairings: HashMap<HandshakeId, PairingView>,
    staged: Option<Import>,
    prepared: Option<Retry>,
}

struct Import {
    bytes: Vec<u8>,
    kind: u8,
    hash: Option<[u8; 32]>,
}
struct Retry {
    target: Target,
    digest: [u8; 32],
    message: Prepared,
}

#[derive(Serialize)]
pub struct Snapshot {
    pub unlocked: bool,
    pub exists: bool,
    pub profile: String,
    pub identity: Option<String>,
    pub contacts: Vec<Contact>,
    pub pending: Vec<Pending>,
    pub shift: bool,
    pub conflicts: Vec<String>,
    pub no_hotkeys: bool,
    pub macos: bool,
    pub accessibility: bool,
}

#[derive(Serialize)]
pub struct Contact {
    id: String,
    sid: String,
    revision: u64,
    label: String,
    alias: String,
    fingerprint: String,
    active: bool,
    pinned: bool,
    groups: Vec<String>,
}

#[derive(Serialize)]
pub struct Pending {
    pub h: String,
    pub code: String,
    pub sid: String,
    pub fingerprint: String,
    pub state: String,
}
#[derive(Clone, Serialize)]
pub struct Preview {
    pub kind: &'static str,
    pub fingerprint: Option<String>,
}

#[derive(Serialize)]
pub struct CreatedInvite {
    pub h: String,
}

pub fn changed(app: &AppHandle) {
    let _ = app.emit_to(EventTarget::webview_window("main"), "aigis-changed", ());
}

fn pp(error: at_store::Error) -> String {
    use at_store::Error;
    match error {
        Error::Locked => "请先解锁，再重新操作。",
        Error::Exists => "已有资料库，请解锁。",
        #[cfg(target_os = "macos")]
        Error::Protection => "钥匙串无法解锁。请核对当前用户及访问权限，保留原资料库后重试。",
        #[cfg(windows)]
        Error::Protection => "无法解锁资料库，请检查 Windows 用户和原文件。",
        Error::Format => "无法验证资料库，请保留原文件并检查资料目录。",
        Error::Conflict => "资料或会话已变化，请重新选择。若有同资料的其他实例，请锁定后重新解锁。",
        Error::InvalidContact => "联系人不存在，或备注、分组格式不正确。",
        Error::Protocol(at_protocol::Error::Unknown) => "未找到匹配会话，或配对已过期。",
        Error::Protocol(at_protocol::Error::WrongState) => "当前配对步骤还不允许此操作。",
        Error::Protocol(at_protocol::Error::Conflict) => {
            "配对与现有记录冲突。请检查待配对项，或明确选择替换现有会话。"
        }
        Error::Protocol(at_protocol::Error::Wire(_))
        | Error::Protocol(at_protocol::Error::Verification) => {
            "数据验证失败，请检查版本、内容和所选会话。"
        }
        Error::Protocol(at_protocol::Error::Output) => "密文尚未输出。请保留草稿后重试。",
        Error::Protocol(at_protocol::Error::InvalidBody) => "正文须为 1–32,768 字节的 UTF-8 文本。",
        _ => "操作失败，未输出新内容。请检查资料库或目标位置。",
    }
    .to_owned()
}

pub fn hex(data: &[u8]) -> String {
    let mut result = String::with_capacity(data.len() * 2);
    for byte in data {
        write!(result, "{byte:02X}").expect("write to String");
    }
    result
}
pub fn id<const N: usize>(input: &str) -> Result<[u8; N]> {
    if input.len() != 2 * N || !input.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("标识格式无效。".into());
    }
    let mut result = [0; N];
    for (i, byte) in result.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&input[i * 2..i * 2 + 2], 16)
            .map_err(|_| "标识格式无效。".to_owned())?;
    }
    Ok(result)
}

fn save(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path); // Only the file created by this call.
        return Err(error);
    }
    Ok(())
}
fn read_packet(path: &Path) -> Result<Vec<u8>> {
    let mut result = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take((MAX_FRAME + 1) as u64).read_to_end(&mut result))
        .map_err(|_| "无法读取所选文件。".to_owned())?;
    if result.len() > MAX_FRAME {
        return Err("文件超过 65,536 字节。".into());
    }
    Ok(result)
}

impl Engine {
    fn new(
        root: PathBuf,
        gate: Arc<Gate>,
        outbound: Arc<crate::outbound::Outbound>,
        app: AppHandle,
        shift: bool,
        conflicts: Vec<String>,
        no_hotkeys: bool,
    ) -> Result<Self> {
        fs::create_dir_all(&root).map_err(|_| "资料目录不可写。请先解压至可写目录。".to_owned())?;
        let profile = Profile::existing(&root.join("profile.sqlite")).map_err(pp)?;
        Ok(Self {
            profile,
            data: root,
            app,
            gate,
            outbound,
            shift,
            conflicts,
            no_hotkeys,
            last_used: None,
            pairings: HashMap::new(),
            staged: None,
            prepared: None,
        })
    }

    fn next_deadline(&self) -> Option<Instant> {
        [
            self.profile.next_expiry(),
            self.last_used.map(|instant| instant + IDLE_LIMIT),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn expire(&mut self) {
        let now = Instant::now();
        if self.last_used.is_some_and(|last| now >= last + IDLE_LIMIT) {
            self.lock();
        }
        if self
            .profile
            .next_expiry()
            .is_some_and(|deadline| deadline <= now)
        {
            self.profile.expire(now);
            self.pairings
                .retain(|_, view| self.profile.session_state(view.sid).is_ok());
            changed(&self.app);
        }
    }

    pub fn lock(&mut self) {
        // Invalidate open save dialogs even on automatic idle locks.
        if self.gate.unlocked.swap(false, Ordering::AcqRel) {
            self.gate.lock_epoch.fetch_add(1, Ordering::AcqRel);
        }
        self.outbound.reset(None);
        view::clear_all(&self.app, &self.gate);
        #[cfg(target_os = "macos")]
        let _ = self.app.run_on_main_thread(crate::popup::hide);
        self.profile.lock();
        self.last_used = None;
        self.prepared = None;
        self.pairings.clear();
        self.staged = None;
        let _ = self
            .app
            .emit_to(EventTarget::webview_window("main"), "aigis-locked", ());
        changed(&self.app);
    }

    pub fn restore(&mut self, path: PathBuf, epoch: u32) -> Result<()> {
        let destination = self.data.join("profile.sqlite");
        if self.gate.unlocked.load(Ordering::Acquire) || destination.exists() {
            return Err("仅可在空白资料库中恢复，不会覆盖现有身份。".into());
        }
        let mut source = Profile::existing(&path).map_err(pp)?;
        source.unlock().map_err(pp)?;
        if self.gate.lock_epoch.load(Ordering::Acquire) != epoch {
            return Err("已锁定，恢复取消。".into());
        }
        source.backup_verified(&destination).map_err(pp)
    }

    fn checkpoint_upgrade(&self, create: bool) -> Result<()> {
        // The original database remains in place. Keep a verified checkpoint before
        // allowing any writes from a new desktop version, once per profile.
        let version = env!("CARGO_PKG_VERSION");
        let marker = self.data.join(format!("opened-{version}"));
        if marker.is_file() {
            return Ok(());
        }
        let backup = self.data.join(format!("before-{version}.sqlite"));
        if !create {
            if backup.exists() {
                let mut saved = Profile::existing(&backup).map_err(pp)?;
                saved.unlock().map_err(pp)?;
                if saved.identity().map_err(pp)? != self.profile.identity().map_err(pp)? {
                    return Err("已有的升级备份与本机身份不匹配。".into());
                }
            } else {
                self.profile.backup_verified(&backup).map_err(pp)?;
            }
        }
        save(&marker, version.as_bytes()).map_err(|_| "无法保存资料库版本标记。".to_owned())
    }

    pub fn unlock(&mut self, create: bool, requested_epoch: u32) -> Result<()> {
        if crate::updates::installing() {
            return Err("正在更新，暂时无法解锁。".into());
        }
        if self.gate.lock_epoch.load(Ordering::Acquire) != requested_epoch {
            return Err("窗口已锁定，请重新解锁。".into());
        }
        if create {
            self.profile = Profile::create(&self.data.join("profile.sqlite")).map_err(pp)?;
        } else {
            self.profile.unlock().map_err(pp)?;
        }
        if let Err(error) = self.checkpoint_upgrade(create) {
            self.profile.lock();
            return Err(error);
        }
        self.gate.unlocked.store(true, Ordering::Release);
        if self.gate.lock_epoch.load(Ordering::Acquire) != requested_epoch {
            self.lock();
            return Err("窗口已锁定，请重新解锁。".into());
        }
        self.last_used = Some(Instant::now());
        Ok(())
    }

    pub fn touch(&mut self) -> Result<()> {
        if !self.gate.unlocked.load(Ordering::Acquire) {
            return Err("请先解锁。".into());
        }
        self.last_used = Some(Instant::now());
        Ok(())
    }

    pub fn snapshot(&mut self) -> Result<Snapshot> {
        let unlocked = self.gate.unlocked.load(Ordering::Acquire);
        let mut snapshot = Snapshot {
            unlocked,
            exists: self.data.join("profile.sqlite").exists(),
            profile: self
                .data
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into(),
            identity: None,
            contacts: Vec::new(),
            pending: Vec::new(),
            shift: self.shift,
            conflicts: self.conflicts.clone(),
            no_hotkeys: self.no_hotkeys,
            macos: cfg!(target_os = "macos"),
            #[cfg(windows)]
            accessibility: false,
            #[cfg(target_os = "macos")]
            accessibility: platform::accessibility(),
        };
        if !unlocked {
            return Ok(snapshot);
        }
        snapshot.identity = Some(hex(&self.profile.identity().map_err(pp)?.0));
        for row in self.profile.contacts("", None).map_err(pp)? {
            snapshot.contacts.push(Contact {
                id: hex(&row.id),
                sid: hex(&row.sid),
                revision: row.revision,
                label: row.display_name,
                alias: row.settings.alias.clone(),
                fingerprint: row.fingerprint_suffix,
                active: true,
                pinned: row.settings.pinned,
                groups: row.settings.groups.clone(),
            });
        }
        self.pairings.retain(|_, view| {
            self.profile
                .session_state(view.sid)
                .is_ok_and(|state| !matches!(state, State::ActiveA | State::ActiveB))
        });
        for view in self.pairings.values() {
            let state = self.profile.session_state(view.sid).map_err(pp)?;
            snapshot.pending.push(Pending {
                h: hex(&view.h),
                code: view.safety_code(),
                sid: hex(&view.sid),
                fingerprint: hex(&view.identity),
                state: state.name().to_owned(),
            });
            if matches!(state, State::ReadyA | State::WaitReplyA) {
                let short = hex(&view.identity[28..]);
                snapshot.contacts.push(Contact {
                    id: hex(&view.identity),
                    sid: hex(&view.sid),
                    revision: 0,
                    label: format!("待确认联系人 · {short}"),
                    alias: String::new(),
                    fingerprint: short,
                    active: false,
                    pinned: false,
                    groups: Vec::new(),
                });
            }
        }
        snapshot.pending.sort_by(|a, b| a.h.cmp(&b.h));
        Ok(snapshot)
    }

    fn intent(&mut self, previous: Option<String>) -> Result<Pairing> {
        previous
            .map(|previous| {
                let sid = id(&previous)?;
                if self.profile.target(sid).map_err(pp)?.revision == 0 {
                    return Err("只能替换已建立会话。".into());
                }
                Ok(Pairing::Replace {
                    previous: sid,
                    expected: None,
                })
            })
            .unwrap_or(Ok(Pairing::New { expected: None }))
    }

    pub fn new_invite(&mut self, file: PathBuf, previous: Option<String>) -> Result<CreatedInvite> {
        self.touch()?;
        let intent = self.intent(previous)?;
        let (h, bytes) = self.profile.create_invite(intent).map_err(pp)?;
        if !self.gate.unlocked.load(Ordering::Acquire) || save(&file, &bytes).is_err() {
            let _ = self.profile.cancel(h);
            return Err("邀请未保存。请选择一个新文件名后重试。".into());
        }
        Ok(CreatedInvite { h: hex(&h) })
    }

    pub fn resend(&mut self, h: HandshakeId, response: bool, path: PathBuf) -> Result<()> {
        self.touch()?;
        let bytes = if response {
            self.profile.saved_response(h)
        } else {
            self.profile.saved_invite(h)
        }
        .map_err(pp)?;
        save(&path, bytes).map_err(|_| "保存失败，请选择一个新文件名。".into())
    }

    pub fn stage_file(&mut self, path: PathBuf) -> Result<Preview> {
        self.touch()?;
        self.staged = None;
        let bytes = read_packet(&path)?;
        let packet =
            wire::parse(&bytes).map_err(|_| "文件格式不受支持或内容不完整。".to_owned())?;
        let (kind, name, peer, hash) = match packet {
            Packet::Init(_) => {
                let preview = self.profile.preview_invite(&bytes).map_err(pp)?;
                (
                    1,
                    "init",
                    Some(hex(&preview.identity)),
                    Some(preview.file_hash),
                )
            }
            Packet::Resp(_) => (2, "response", None, None),
            Packet::Direct(_) => (0x10, "direct", None, None),
        };
        self.staged = Some(Import { bytes, kind, hash });
        Ok(Preview {
            kind: name,
            fingerprint: peer,
        })
    }

    pub fn import_control(
        &mut self,
        response_file: Option<PathBuf>,
        previous: Option<String>,
    ) -> Result<()> {
        self.touch()?;
        let intent = self.intent(previous)?;
        let staged = self
            .staged
            .as_ref()
            .ok_or_else(|| "请先选取文件。".to_owned())?;
        match (staged.kind, response_file, staged.hash) {
            (1, Some(path), Some(hash)) => {
                let (view, response) = self
                    .profile
                    .accept_invite(&staged.bytes, hash, intent)
                    .map_err(pp)?;
                self.pairings.insert(view.h, view);
                if !self.gate.unlocked.load(Ordering::Acquire) || save(&path, &response).is_err() {
                    changed(&self.app);
                    return Err("应答尚未保存，可从待配对列表重新保存原文件。".into());
                }
            }
            (2, None, _) => {
                let view = self.profile.accept_response(&staged.bytes).map_err(pp)?;
                self.pairings.insert(view.h, view);
            }
            _ => return Err("请选择匹配的文件和操作。".into()),
        }
        self.staged = None;
        Ok(())
    }

    pub fn confirm(&mut self, h: HandshakeId, same: bool, alias: String) -> Result<()> {
        self.touch()?;
        if !same {
            self.profile.cancel(h).map_err(pp)?;
            self.pairings.remove(&h);
            return Ok(());
        }
        self.profile
            .set_pending_contact(h, ContactSettings::with_alias(alias))
            .map_err(pp)?;
        self.profile.confirm(h, true).map_err(pp)?;
        Ok(())
    }

    pub fn rename(
        &mut self,
        identity: [u8; 32],
        alias: String,
        pinned: bool,
        groups: Vec<String>,
    ) -> Result<()> {
        self.touch()?;
        self.profile
            .edit_contact(
                identity,
                ContactSettings {
                    alias,
                    pinned,
                    groups,
                },
            )
            .map_err(pp)
    }

    pub fn revoke(&mut self, identity: [u8; 32], sid: SessionId) -> Result<()> {
        self.touch()?;
        if !self
            .profile
            .contacts("", None)
            .map_err(pp)?
            .iter()
            .any(|item| item.id == identity && item.sid == sid)
        {
            return Err("联系人已变化，请重新确认。".into());
        }
        let deletion = self.profile.plan_delete(identity).map_err(pp)?;
        self.profile.delete_confirmed(deletion).map_err(pp)?;
        self.prepared = None;
        Ok(())
    }

    pub fn arm(&mut self, target: Target) -> Result<()> {
        self.touch()?;
        #[cfg(target_os = "macos")]
        if !platform::accessibility() {
            return Err("框选需要辅助功能权限，也可直接点「写消息」。".into());
        }
        if self.no_hotkeys || self.conflicts.iter().any(|k| k == "E") {
            return Err("加密快捷键不可用，请先解决冲突。".into());
        }
        let contact = self
            .snapshot()?
            .contacts
            .into_iter()
            .find(|c| c.sid == hex(&target.sid) && c.revision == target.revision)
            .ok_or("会话已变化，请重新选择。")?;
        self.outbound.arm(target, contact.label);
        Ok(())
    }

    pub fn compose(
        &mut self,
        target: Target,
        text: SecretText,
        output: Option<PathBuf>,
        owner: isize,
        version: u32,
        epoch: u32,
    ) -> Result<String> {
        let gate = self.gate.clone();
        let valid = || {
            gate.unlocked.load(Ordering::Acquire)
                && gate.lock_epoch.load(Ordering::Acquire) == epoch
        };
        if !valid() {
            return Err("资料库已锁定，请重新操作。".into());
        }
        self.outbound.reset(None);
        self.send(target, text, output, owner, version, valid)
    }

    pub fn send(
        &mut self,
        target: Target,
        text: SecretText,
        output: Option<PathBuf>,
        owner: isize,
        version: u32,
        valid: impl Fn() -> bool,
    ) -> Result<String> {
        self.touch()?;
        let body = text.as_str();
        let encoded = choose_file(body)?;
        if encoded != output.is_some() {
            return Err("输出方式和正文长度不匹配。".into());
        }
        let digest = Crypto::new()
            .and_then(|crypto| crypto.sha256(body.as_bytes()))
            .map_err(|_| "无法准备密文。".to_owned())?;
        if !self
            .prepared
            .as_ref()
            .is_some_and(|r| r.target == target && r.digest == digest)
        {
            self.prepared = Some(Retry {
                target,
                digest,
                message: self.profile.prepare_direct(target, body).map_err(pp)?,
            });
        }
        let ready = self
            .prepared
            .as_ref()
            .expect("outbound preparation available");
        self.profile
            .export_direct(&ready.message, |packet| {
                if !valid() || !self.gate.unlocked.load(Ordering::Acquire) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                match &output {
                    Some(file) => save(file, packet),
                    None => {
                        let value =
                            wire::encode_text(packet).map_err(|_| io::ErrorKind::InvalidData)?;
                        platform::clipboard_write(owner, &value, version)
                            .map_err(|_| io::ErrorKind::WouldBlock.into())
                    }
                }
            })
            .map_err(pp)?;
        self.prepared = None;
        Ok(if output.is_some() {
            "密文文件已保存，尚未发送"
        } else {
            "密文已复制，尚未发送"
        }
        .into())
    }

    pub fn show_packet(&mut self, ticket: Ticket, packet: Vec<u8>) {
        if !self.gate.valid(ticket) || self.touch().is_err() {
            return;
        }
        let started = Instant::now();
        let viewed = self
            .profile
            .open_direct(&packet, || self.gate.valid(ticket));
        if !self.gate.valid(ticket) {
            return;
        }
        match viewed {
            Ok(viewed) => {
                crate::metrics::record("direct_open_ok", started.elapsed());
                let label = if viewed.own {
                    "我发出的消息".into()
                } else {
                    self.profile
                        .contacts("", None)
                        .ok()
                        .and_then(|rows| rows.into_iter().find(|row| row.id == viewed.identity))
                        .map(|row| format!("{} · {}", row.display_name, row.fingerprint_suffix))
                        .unwrap_or_else(|| {
                            format!("已核对联系人 · {}", hex(&viewed.identity[28..]))
                        })
                };
                view::publish(&self.app, &self.gate, ticket, &label, viewed.text());
                changed(&self.app);
            }
            Err(error) => view::publish(&self.app, &self.gate, ticket, "无法查看", &pp(error)),
        }
    }

    pub fn show_staged(&mut self, ticket: Ticket) {
        let Some(file) = self.staged.as_ref().filter(|file| file.kind == 0x10) else {
            view::publish(
                &self.app,
                &self.gate,
                ticket,
                "无法查看",
                "请先导入正文密文文件。",
            );
            return;
        };
        self.show_packet(ticket, file.bytes.clone());
    }
}

pub fn choose_file(body: &str) -> Result<bool> {
    if !(1..=MAX_BODY).contains(&body.len()) || body.starts_with('\u{feff}') {
        return Err("正文须为 1–32,768 字节的 UTF-8 文本。".into());
    }
    Ok(text_length(62 + body.len()).is_some_and(|length| length > MAX_TEXT))
}
