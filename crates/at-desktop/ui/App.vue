<script setup lang="ts">
import { computed, nextTick, onMounted, ref } from 'vue'
import Hotkeys from './Hotkeys.vue'
import { parts, actions, type Chord, type KeySettings } from './hotkeys'
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'

type Contact = { id: string; sid: string; revision: number; label: string; alias: string; fingerprint: string; active: boolean; pinned: boolean; groups: string[] }
type ContactRow = Contact & { waiting?: boolean; hint?: string }
type Pair = { h: string; code: string; sid: string; fingerprint: string; state: string }
type Preview = { kind: 'init' | 'response' | 'direct'; fingerprint: string | null }
type Snapshot = KeySettings & { unlocked: boolean; exists: boolean; profile: string; identity: string | null; contacts: Contact[]; pending: Pair[]; accessibility: boolean }

const desktop = getCurrentWebviewWindow()
const initial: Snapshot = { unlocked: false, exists: true, profile: '', identity: null, contacts: [], pending: [], keys: [], defaults: [], invalid_keys: false, conflicts: [], no_hotkeys: false, macos: false, accessibility: false }
const state = ref<Snapshot>(initial)
const status = ref('')
const error = ref(false)
const busy = ref(false)
const ready = ref(false)
const preview = ref<Preview | null>(null)
const invite = ref<string | null>(null)
const aliases = ref<Record<string, string>>({})
const replace = ref('')
const edit = ref<Contact | null>(null)
const aliasEdit = ref('')
const pinnedEdit = ref(false)
const groupsEdit = ref('')
const search = ref('')
const recipient = ref<ContactRow | null>(null)
const editor = ref<HTMLTextAreaElement | null>(null)
const bytes = ref(0)
const composing = ref(false)
const fileMode = computed(() => bytes.value > 1060)
const canWrite = computed(() => !busy.value && !composing.value && bytes.value > 0 && bytes.value <= 32768)
let touched = -Infinity
let refreshId = 0
let viewId: number | null = null
let holdSerial = 0

const modal = ref<HTMLDialogElement | null>(null)
const confirmText = ref('')
let confirmResolver: ((accepted: boolean) => void) | null = null

const shortcuts = ref<InstanceType<typeof Hotkeys> | null>(null)
const configuring = ref(false)
let switching = false
function hotkey(action: string) {
  const value = state.value
  return parts(value.keys[actions.indexOf(action)], value.macos).join(value.macos ? '' : '+')
}
async function openKeys() {
  if (switching || configuring.value || modal.value?.open || busy.value) return
  switching = true
  try {
    endHold()
    if (!ready.value) await refresh()
    await invoke('edit_hotkeys', { open: true })
    configuring.value = true
  } catch (e) { report(e) }
  finally { switching = false }
}
async function closeKeys(saved: boolean) {
  if (switching) return
  switching = true
  try {
    await invoke('edit_hotkeys', { open: false })
    configuring.value = false
    if (saved) {
      await refresh()
      note(state.value.no_hotkeys ? '快捷键已保存，正常启动时生效。' : '快捷键已保存并生效。')
    }
  } catch (e) { report(e) }
  finally { switching = false }
}
const established = computed(() => state.value.contacts.filter(contact => contact.active))
const externalAvailable = computed(() => !state.value.no_hotkeys && !state.value.conflicts.includes('E')
  && (!state.value.macos || state.value.accessibility))
// Waiting rows are display-only. The backend only accepts actual send targets.
const rows = computed<ContactRow[]>(() => {
  const { contacts, pending } = state.value
  const result: ContactRow[] = contacts.filter(c => c.active)
  for (const pair of pending) {
    const waiting = pair.state === 'WAIT_FIRST_B'
    const target = contacts.find(c => !c.active && c.sid === pair.sid)
    if (!waiting && !target) continue
    const fingerprint = pair.fingerprint.slice(-8).toUpperCase()
    const alias = aliases.value[pair.h]?.trim() || ''
    const label = alias || '待确认联系人 · ' + fingerprint
    const hint = waiting ? '查看对方的第一条密文后可回复'
      : pair.state === 'WAIT_REPLY_A' ? '已生成首条密文 · 等待对方回复' : '可发送首条消息'
    result.push({
      id: pair.fingerprint, sid: pair.sid, revision: 0, active: false, pinned: false,
      groups: [], fingerprint, ...target, alias, label, waiting, hint,
    })
  }
  return result
})
const waitingOnly = computed(() => rows.value.length > 0 && rows.value.every(row => row.waiting))
const filtered = computed(() => {
  const query = search.value.trim().toLowerCase()
  return rows.value.filter(contact => !query || contact.label.toLowerCase().includes(query) || contact.id.toLowerCase().includes(query) || contact.groups.some(group => group.toLowerCase().includes(query)))
})
const stateNames: Record<string, string> = { CHECK_A: '待核对', CHECK_B: '待核对', READY_A: '可发首条消息', WAIT_FIRST_B: '等待查看首条密文', WAIT_REPLY_A: '等待对方回复' }

function note(text: string, failed = false) {
  status.value = text
  error.value = failed
  if (text) void nextTick(() => document.querySelector('main')?.scrollTo(0, 0))
}
function report(problem: unknown) { note(typeof problem === 'string' ? problem : '操作失败，请重试。', true) }

async function refresh() {
  const request = ++refreshId
  const value = await invoke<Snapshot>('snapshot')
  if (request !== refreshId) return
  state.value = value
  ready.value = true
  if (!value.unlocked) clearPrivate()
  else if (recipient.value && !value.contacts.some(c =>
    c.sid === recipient.value?.sid && c.revision === recipient.value.revision)) {
    discard()
    note('会话已变化，草稿已清除。请重新选择收件人。', true)
  }
}

function clearPrivate() {
  discard()
  preview.value = null
  invite.value = null
  aliases.value = {}
  replace.value = ''
  edit.value = null
  aliasEdit.value = ''
  groupsEdit.value = ''
  pinnedEdit.value = false
  search.value = ''
  endHold()
  resolveConfirm(false)
}

// Keep the draft only in the textarea, never in snapshots or global events.
function discard() {
  if (editor.value) editor.value.value = ''
  bytes.value = 0
  composing.value = false
  recipient.value = null
}
function writeTo(contact: ContactRow) {
  if (busy.value || contact.waiting) return
  edit.value = null
  note('')
  recipient.value = contact
  void nextTick(() => editor.value?.focus())
}
function countDraft() {
  bytes.value = new TextEncoder().encode(editor.value?.value ?? '').length
  note('')
  touch()
}
function back() {
  if (busy.value) return
  discard()
  note('')
}
async function encryptDraft() {
  const target = recipient.value
  if (!target || !editor.value || !canWrite.value) return
  busy.value = true
  note('')
  try {
    const result = await invoke<string>('compose_message', {
      sid: target.sid, revision: target.revision, body: editor.value.value,
    })
    if (target !== recipient.value) return
    // Recreate the control so undo cannot restore the previous message.
    discard()
    search.value = ''
    note(result + '。请核对收件人「' + target.label + '」后手动发送。')
    softRefresh()
  } catch (problem) {
    if (target === recipient.value) { report(problem); softRefresh() }
  } finally { busy.value = false }
}

function softRefresh() { void refresh().catch(report) }

async function execute<T>(name: string, args?: Record<string, unknown>, finish?: (value: T) => void) {
  if (busy.value) return
  busy.value = true
  try {
    const result = await invoke<T>(name, args)
    finish?.(result)
    await refresh()
  } catch (problem) {
    report(problem)
    softRefresh()
  } finally { busy.value = false }
}

function touch() {
  if (!state.value.unlocked || performance.now() - touched < 1500) return
  touched = performance.now()
  void invoke('activity').catch(() => {})
}

function ask(message: string): Promise<boolean> {
  resolveConfirm(false)
  confirmText.value = message
  modal.value?.showModal()
  return new Promise(resolve => { confirmResolver = resolve })
}
function resolveConfirm(accepted: boolean) {
  const resolve = confirmResolver
  confirmResolver = null
  if (modal.value?.open) modal.value.close()
  resolve?.(accepted)
}

async function closeContacts() {
  if (configuring.value) { shortcuts.value?.cancel(); return }
  if (switching) return
  if (busy.value) return
  if (recipient.value) back()
  search.value = ''
  edit.value = null
  await invoke('hide_contacts').catch(report)
}

async function choose(contact: ContactRow) {
  if (busy.value || contact.waiting) return
  await execute('select_recipient', { sid: contact.sid, revision: contact.revision }, () => {
    search.value = ''
    edit.value = null
    note('')
  })
}

async function createInvite() {
  if (replace.value && !await ask('新配对完成后将撤销旧会话，旧密文可能无法再读。继续吗？')) return
  await execute<{ h: string } | null>('new_invite', { replace: replace.value || null }, value => {
    if (value) { invite.value = value.h; note('邀请文件已保存。请手动发送给对方。') }
  })
}
function stageFile() {
  void execute<Preview | null>('import_file', undefined, value => {
    if (value) { preview.value = value; note('请确认这份文件。') }
  })
}
async function applyImport(invitation: boolean) {
  if (invitation && replace.value && !await ask('新配对完成后将撤销旧会话。继续吗？')) return
  await execute<boolean>('accept_import', { invitation, replace: invitation ? replace.value || null : null }, value => {
    if (value) {
      preview.value = null
      note(invitation ? '应答文件已保存。请发回给对方，并核对完整安全码。' : '已验证应答。请经可信渠道核对完整安全码。')
    }
  })
}
function confirmPair(pair: Pair, same: boolean) {
  void execute('confirm', { hid: pair.h, same, alias: aliases.value[pair.h] ?? '' }, () => {
    note(same ? '已记录本机核对。首条有效正文会完成密钥确认。' : '已取消配对。')
  })
}
async function restoreBackup() {
  if (!await ask((state.value.macos ? '仅选择当前 Mac 用户的备份，需保留原钥匙串项目。' : '请先退出旧程序。仅选择本机当前 Windows 用户的 profile.sqlite 或升级备份。') + '原文件将保留。旧备份可能恢复已撤销的会话，请重新核对联系人。')) return
  await execute('restore_backup', undefined, () => note('本机备份已验证并恢复，请解锁。'))
}
function prepareEdit(contact: Contact) {
  edit.value = contact
  void nextTick(() => document.getElementById('contact-alias')?.focus())
  aliasEdit.value = contact.alias
  pinnedEdit.value = contact.pinned
  groupsEdit.value = contact.groups.join('，')
}
function saveEdit() {
  if (!edit.value) return
  void execute('rename', {
    identity: edit.value.id, alias: aliasEdit.value, pinned: pinnedEdit.value,
    groups: [...new Set(groupsEdit.value.split(/[，,]/).map(group => group.trim()).filter(Boolean))],
  }, () => { edit.value = null; note('已保存本机备注与分组。') })
}
async function revokeContact(contact: Contact) {
  if (!await ask('撤销与“' + contact.label + '”的会话？撤销后本机将无法查看该会话的历史密文。')) return
  await execute('revoke', { identity: contact.id, sid: contact.sid }, () => {
    edit.value = null
    note('已撤销会话。')
  })
}

async function startHold(keyboard = false, clipboard = false) {
  const serial = ++holdSerial
  try {
    const id = await invoke<number | null>('begin_file_view', { keyboard, clipboard })
    if (id === null) return
    if (serial !== holdSerial) await invoke('end_file_view', { id })
    else viewId = id
  } catch (problem) { report(problem) }
}
function endHold() {
  holdSerial++
  if (viewId !== null) {
    const id = viewId
    viewId = null
    void invoke('end_file_view', { id }).catch(() => {})
  }
}

onMounted(async () => {
  // Each event targets this webview label only.
  void desktop.listen('aigis-open', () => {
    touch()
    softRefresh()
  })
  void desktop.listen('aigis-shortcuts', () => { void openKeys() })
  void desktop.listen<Chord>('aigis-key-preview', e => {
    if (document.hasFocus()) shortcuts.value?.record(e.payload)
  })
  void desktop.listen('aigis-changed', softRefresh)
  void desktop.listen('aigis-locked', () => { shortcuts.value?.cancel(); clearPrivate(); note('已锁定。'); softRefresh() })
  void desktop.listen('aigis-close-request', () => { void closeContacts() })
  void desktop.listen<Preview>('aigis-import', event => { preview.value = event.payload })
  void desktop.listen<string>('aigis-error', event => report(event.payload))
  window.addEventListener('blur', endHold)
  window.addEventListener('focus', () => { if (state.value.macos) softRefresh() })
  window.addEventListener('pointercancel', endHold)
  window.addEventListener('pointerup', endHold)
  window.addEventListener('keyup', event => { if (event.key === ' ') endHold() })
  await refresh().catch(report)
  await invoke('window_ready').catch(() => {})
})

</script>

<template>
  <div class="shell" @pointerdown="touch" @keydown="touch" @keydown.esc="!$event.isComposing && !modal?.open && (recipient ? back() : closeContacts())">
    <Hotkeys v-if="configuring" ref="shortcuts" :settings="state" @close="closeKeys" />
    <header>
      <svg width="32" height="38" viewBox="0 0 32 38" aria-hidden="true">
        <path d="M16 1 31 7v11q0 11-15 19Q1 29 1 18V7Z" fill="#c4efda"/>
        <path d="m9 25 7-16 7 16m-11-5h8" fill="none" stroke="#164338" stroke-width="2.5"/>
      </svg>
      <strong>AigisType</strong>
      <span class="profile-name" :title="state.profile">{{ state.profile }}</span>
      <button class="lock keys-open" :disabled="busy || !ready" @click="openKeys">
        <svg width="20" height="16" viewBox="0 0 20 16" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true">
          <rect x="1" y="1.5" width="18" height="13" rx="2.5"/><path d="M4 5h2m1.5 0h2m1.5 0h2m1.5 0H16M4 8h2m1.5 0h2m1.5 0h2m1.5 0H16M6 11h8"/>
        </svg>快捷键
      </button>
      <button v-if="state.unlocked" class="lock lock-now" @click="discard(); invoke('lock').catch(report)">
        <svg width="17" height="19" viewBox="0 0 18 20" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true">
          <rect x="2" y="8" width="14" height="11" rx="2"/><path d="M5 8V5a4 4 0 0 1 8 0v3"/>
        </svg>锁定
      </button>
    </header>
    <main>
      <div v-if="state.invalid_keys" class="warning">快捷键配置无效，已使用默认值。请打开「快捷键」重新保存。</div>
      <div v-if="!recipient && state.conflicts.length" role="status" class="warning">被占用的快捷键：{{ state.conflicts.map(hotkey).join('、') }}。请点上方「快捷键」修改。</div>
      <div v-if="!recipient && state.no_hotkeys" class="warning">未注册全局快捷键，仍可写消息和导入文件。</div>
      <div v-if="status" class="status" :class="{ failed: error }" role="status">{{ status }}</div>

      <section v-if="!state.unlocked" class="unlock-card">
        <p>{{ state.exists ? '解锁后恢复本机联系人，并继续查看已建立会话的历史密文。' : state.macos ? '创建本机身份和加密资料库。主密钥保存在当前用户的钥匙串中。' : '为当前 Windows 用户创建本机身份和加密资料库。' }}</p>
        <button class="primary" :disabled="busy || !ready" @click="execute('unlock', { create: !state.exists }, () => note('资料库已解锁。'))">{{ state.exists ? '解锁' : '创建资料库' }}</button>
        <button v-if="!state.exists" class="link" :disabled="busy"
          @click="restoreBackup">{{ state.macos ? '从本机加密备份恢复' : '导入便携版资料库或恢复备份' }}</button>
        <p v-if="!state.exists && !state.macos" class="migration">已有身份？创建前，先从旧目录的 data / 资料库名 中选择 profile.sqlite。请只使用一份活动副本。</p>
      </section>

      <section v-else-if="recipient" class="composer">
        <div class="section-head">
          <h1>写消息</h1>
          <button class="link" :disabled="busy" @click="back">{{ bytes ? '清空并返回' : '返回联系人' }}</button>
        </div>
        <div class="address">
          <span class="avatar">{{ Array.from(recipient.label)[0] }}</span>
          <span class="details"><strong>{{ recipient.label }}</strong>
            <small>指纹末尾 {{ recipient.fingerprint }}</small>
          </span>
        </div>
        <label for="message" class="field-label">消息正文</label>
        <textarea id="message" ref="editor" :readonly="busy" rows="7" spellcheck="false" autocomplete="off"
          autocapitalize="off" autocorrect="off" placeholder="在这里输入消息，按回车换行"
          @input="countDraft" @compositionstart="composing = true" @compositionend="composing = false; countDraft()"></textarea>
        <div class="counter" :class="{ over: bytes > 32768 }">
          <span>{{ bytes > 32768 ? '消息过长，请分段' : fileMode ? '长消息将保存为 .aigis 文件' : '仅复制加密后的内容' }}</span>
          <span>{{ bytes.toLocaleString() }} / 32,768 字节</span>
        </div>
        <button class="primary" :disabled="!canWrite" @click="encryptDraft">{{ busy ? '处理中…' : fileMode ? '加密并保存文件' : '加密并复制' }}</button>
        <p>请自行{{ fileMode ? '将密文文件发给对方' : '到聊天窗口粘贴密文，确认以 AT2. 开头后发送' }}。加密成功、返回、关闭或锁定会清空草稿。</p>
      </section>
      <section v-else class="contacts">
        <div class="section-head">
          <h1>联系人</h1>
          <button class="link" :disabled="busy" @click="createInvite">＋ 新建配对</button>
          <button class="link" :disabled="busy" @click="stageFile">导入文件</button>
          <button v-if="invite" class="quiet" :disabled="busy" @click="execute('resend', { hid: invite, response: false }, () => note('原邀请已保存。'))">重存邀请</button>
        </div>
        <section v-if="state.macos" class="mac-tools" aria-label="Mac 快捷操作">
          <div v-if="!state.no_hotkeys && !state.accessibility" class="warning">
            「写消息」和复制后按住查看无需授权。框选操作需要辅助功能权限。
            <button class="link" :disabled="busy" @click="execute('request_accessibility')">请求授权</button>
          </div>
          <div class="row">
            <button class="quiet" @pointerdown.left.prevent="startHold(false, true)" @pointerleave="endHold"
              @keydown.space.prevent="!$event.repeat && startHold(true, true)" @keyup.space.prevent="endHold">按住查看剪贴板密文</button>
            <small v-if="!state.no_hotkeys">在聊天窗口复制后按住 {{ hotkey('V') }}</small>
          </div>
          <small v-if="!state.no_hotkeys">选人 {{ hotkey('K') }} · 框选加密 {{ hotkey('E') }} · 框选查看 {{ hotkey('D') }}</small>
        </section>
        <details v-if="established.length" class="replacement">
          <summary>重新配对</summary>
          <label for="replacement">待替换会话</label>
          <select id="replacement" v-model="replace"><option value="">新联系人</option><option v-for="contact in established" :key="contact.sid" :value="contact.sid">{{ contact.label }} · {{ contact.fingerprint }}</option></select>
        </details>

        <article v-if="preview" class="card">
          <strong>{{ preview.kind === 'init' ? '配对邀请' : preview.kind === 'response' ? '配对应答' : '正文密文文件' }}</strong>
          <p v-if="preview.fingerprint" class="fingerprint">{{ preview.fingerprint }}</p>
          <p v-else-if="preview.kind === 'response'">确认处理这份应答，再与对方核对完整安全码。</p>
          <p v-else>按住下方按钮临时查看，可用鼠标或空格键。</p>
          <div class="row">
            <button v-if="preview.kind !== 'direct'" class="primary" :disabled="busy" @click="applyImport(preview.kind === 'init')">{{ preview.kind === 'init' ? '接受并保存应答' : '处理应答' }}</button>
            <button v-else class="primary" @pointerdown.left.prevent="startHold(false)" @pointerleave="endHold"
              @keydown.space.prevent="!$event.repeat && startHold(true)" @keyup.space.prevent="endHold">按住查看</button>
            <button class="quiet" @click="preview = null; endHold()">关闭预览</button>
          </div>
        </article>

        <article v-for="pair in state.pending" :key="pair.h" class="card pairing">
          <div class="card-title"><strong>核对安全码</strong><span class="badge">{{ stateNames[pair.state] ?? pair.state }}</span></div>
          <div class="safety-code" aria-label="完整安全码">{{ pair.code }}</div>
          <template v-if="pair.state.startsWith('CHECK_')">
            <p>请通过当面或已确认身份的独立渠道核对全部 8 组字符。</p>
            <label class="field-label" :for="'alias-' + pair.h">本机备注（可选）</label>
            <input :id="'alias-' + pair.h" v-model="aliases[pair.h]" placeholder="例如 室友小王 🐺" spellcheck="false" maxlength="100">
            <div class="row">
              <button class="primary" :disabled="busy" @click="confirmPair(pair, true)">完整安全码一致</button>
              <button class="quiet" :disabled="busy" @click="confirmPair(pair, false)">不一致，取消</button>
              <button v-if="pair.state === 'CHECK_B'" class="quiet" :disabled="busy" @click="execute('resend', { hid: pair.h, response: true }, () => note('原应答已保存。'))">重存应答</button>
            </div>
          </template>
          <template v-else>
            <p v-if="pair.state === 'READY_A'">点下方联系人的「写消息」，加密第一条测试消息。</p>
            <p v-else-if="pair.state === 'WAIT_FIRST_B'">复制对方发来的完整 AT2. 密文，按住 <kbd>{{ state.macos && (state.no_hotkeys || state.conflicts.includes('V')) ? '查看剪贴板密文' : hotkey('V') }}</kbd> 查看。读到原文后可点「写消息」回复。</p>
            <p v-else>复制对方回复的完整 AT2. 密文，按住 <kbd>{{ hotkey('V') }}</kbd> 查看并完成配对。</p>
            <button class="quiet" :disabled="busy" @click="confirmPair(pair, false)">取消配对</button>
          </template>
        </article>

        <input class="search" type="search" v-model="search" aria-label="搜索联系人" placeholder="搜索备注、指纹或分组">
        <p v-if="!filtered.length" class="empty">{{ rows.length ? '没有匹配的联系人。' : '新建配对或导入邀请后，在这里选择收件人。' }}</p>
        <ul class="contact-list">
          <li v-for="contact in filtered" :key="contact.sid">
            <button class="contact" :disabled="busy || contact.waiting" @click="externalAvailable ? choose(contact) : writeTo(contact)" :title="contact.waiting ? contact.hint : (externalAvailable ? '框选加密给 ' : '写消息给 ') + contact.label">
              <span class="avatar">{{ Array.from(contact.alias || contact.label)[0] }}</span>
              <span class="details"><strong>{{ contact.label }}</strong>
                <small>{{ contact.active ? '指纹末尾 ' + contact.fingerprint : contact.hint }}{{ contact.pinned ? ' · 置顶' : '' }}</small>
                <small v-if="contact.groups.length">{{ contact.groups.join(' · ') }}</small>
              </span>
              <span v-if="!contact.waiting" class="arrow" aria-hidden="true">›</span>
            </button>
            <button v-if="!contact.waiting" class="quiet write" :disabled="busy" :aria-label="'写消息给 ' + contact.label" @click="writeTo(contact)">写消息</button>
            <button v-if="contact.active" class="more" :aria-label="'编辑 ' + contact.label" title="编辑联系人" @click="prepareEdit(contact)">···</button>
          </li>
        </ul>
        <article v-if="edit" class="card">
          <div class="card-title"><strong>编辑联系人</strong><span class="badge">{{ edit.fingerprint }}</span></div>
          <p class="fingerprint">{{ edit.id }}</p>
          <label class="field-label" for="contact-alias">本机备注</label><input id="contact-alias" v-model="aliasEdit" spellcheck="false">
          <label class="field-label" for="contact-groups">本地分组（用逗号分隔）</label><input id="contact-groups" v-model="groupsEdit" spellcheck="false">
          <label class="check"><input v-model="pinnedEdit" type="checkbox">置顶</label>
          <div class="row"><button class="primary" :disabled="busy" @click="saveEdit">保存</button><button class="quiet" @click="edit = null">取消</button><button class="danger" :disabled="busy" @click="revokeContact(edit)">撤销会话</button></div>
        </article>
      </section>

      <details v-if="!recipient" class="guide" :open="ready && !state.exists">
        <summary>第一次使用 · 和朋友互发测试消息</summary>
        <ol>
          <li>各自在自己的电脑上创建身份。一人点「新建配对」发出邀请文件，另一人用「导入文件」保存应答并发回。邀请方再导入应答。</li>
          <li>通过可信通话核对全部八组安全码。一致才确认，保持双方解锁。由邀请方先发一条测试消息。</li>
          <li>点联系人旁的「写消息」，输入后点「加密并复制」。到聊天窗口粘贴，确认只剩 AT2. 密文再发送。长消息请发送保存的密文文件。</li>
          <li v-if="externalAvailable">也可在聊天窗口按 <b>{{ hotkey('K') }}</b> 选人，选中草稿按 <b>{{ hotkey('E') }}</b>。看到成功提示后手动粘贴覆盖。聊天软件可读取草稿。</li>
          <li>收到后{{ state.no_hotkeys ? '用「导入文件」查看密文文件' : '复制完整密文，按住 ' + hotkey('V') + ' 查看，松开隐藏' }}。双方都看过对方的消息后，配对完成。</li>
        </ol>
      </details>
    </main>
    <footer v-if="state.unlocked && !recipient && externalAvailable" class="hint">
      <template v-if="waitingOnly">
        <strong>等待查看对方的第一条密文</strong>
        <span>框选密文按住 <kbd>{{ hotkey('D') }}</kbd>，或复制后按住 <kbd>{{ hotkey('V') }}</kbd></span>
      </template>
      <template v-else>
      <strong>点「写消息」在 AigisType 内输入</strong>
      <span>点联系人姓名可收起窗口，回到聊天框选中文字</span>
      <small>按 <kbd>{{ hotkey('E') }}</kbd> 加密并复制，手动粘贴覆盖</small>
      </template>
    </footer>

    <dialog ref="modal" @cancel.prevent="resolveConfirm(false)">
      <h2>确认操作</h2><p>{{ confirmText }}</p>
      <div class="row"><button class="quiet" autofocus @click="resolveConfirm(false)">取消</button><button class="primary" @click="resolveConfirm(true)">确认</button></div>
    </dialog>
  </div>
</template>
