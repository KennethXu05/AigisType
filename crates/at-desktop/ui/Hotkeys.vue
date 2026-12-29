<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { actions, fromEvent, keyName, parts, type Chord, type KeySettings } from './hotkeys'

const props = defineProps<{ settings: KeySettings }>()
const emit = defineEmits<{ close: [saved: boolean] }>()
const dialog = ref<HTMLDialogElement>()
const names = ['选择联系人', '框选加密', '框选查看', '剪贴板查看']
const hints = ['打开联系人窗口', '加密选中的草稿', '按住查看选中密文', '复制密文后按住查看']
const choices = [...'ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789'].map(c => c.charCodeAt(0))
  .concat(Array.from({ length: 12 }, (_, i) => i + 112))
const mac = props.settings.macos
const modifiers = mac ? ['⌃ Control', '⌥ Option', '⇧ Shift', '⌘ Cmd'] : ['Ctrl', 'Alt', 'Shift', 'Win']
const clone = (keys: Chord[]) => keys.map(c => ({ ...c }))
const draft = ref(clone(props.settings.keys))
const active = ref(-1)
const saving = ref(false)
const error = ref('')
const invalid = (c: Chord) => c.key < 112 && !(c.mods & 11)
const requirement = '字母和数字需搭配 ' + (mac ? 'Control、Option 或 Command。' : 'Ctrl、Alt 或 Win。')
function duplicate(i: number) {
  const chord = draft.value[i]
  return draft.value.findIndex((c, j) => j !== i && chord.key === c.key && chord.mods === c.mods)
}
const problem = computed(() => {
  if (draft.value.some(invalid)) return requirement
  for (let i = 0; i < draft.value.length; i++) {
    const other = duplicate(i)
    if (other >= 0) return '「' + names[i] + '」和「' + names[other] + '」不能使用同一快捷键。'
  }
  return ''
})
function select(i: number) {
  active.value = active.value === i ? -1 : i
  error.value = ''
}
function stopRecording() {
  active.value = -1
}
function record(value: Chord) {
  if (saving.value || active.value < 0) return
  if (invalid(value)) { error.value = requirement; return }
  draft.value[active.value] = { ...value }
  error.value = ''
  stopRecording()
}
function capture(e: KeyboardEvent) {
  if (e.key === 'Escape') {
    e.preventDefault()
    if (active.value >= 0) stopRecording()
    else cancel()
    return
  }
  if (active.value < 0 || saving.value || e.key === 'Tab') return
  if (e.target instanceof HTMLSelectElement || [' ', 'Enter'].includes(e.key)) return
  e.preventDefault()
  if (e.repeat || /^(Control|Alt|Shift|Meta|OS|Fn|AltGraph)$/.test(e.key)) return
  const chord = fromEvent(e)
  if (chord) record(chord)
  else error.value = '请选择字母、数字或 F1–F12。'
}
function reset() {
  draft.value = clone(props.settings.defaults)
  error.value = ''
  stopRecording()
}
function cancel() {
  if (!saving.value) emit('close', false)
}
async function save() {
  if (saving.value || problem.value) return
  saving.value = true
  stopRecording()
  try {
    await invoke('save_hotkeys', { keys: clone(draft.value) })
    emit('close', true)
  } catch (e) {
    error.value = typeof e === 'string' ? e : '未能保存，请重试。'
  } finally { saving.value = false }
}
onMounted(() => {
  dialog.value?.showModal()
  window.addEventListener('blur', stopRecording)
})
onBeforeUnmount(() => {
  window.removeEventListener('blur', stopRecording)
  dialog.value?.close()
})
defineExpose({ record, cancel })
</script>

<template>
  <dialog ref="dialog" aria-labelledby="keys-heading" @cancel.prevent="cancel" @keydown.stop="capture">
    <h2 id="keys-heading">快捷键设置</h2>
    <p>点击要修改的组合键，再按下新按键或手动选择。保存后对当前资料库生效。</p>
    <div v-if="settings.no_hotkeys" class="warning">本次启动已禁用全局快捷键，设置将在正常启动时生效。</div>
    <div v-for="(name, i) in names" :key="name" class="binding">
      <div class="line">
        <div>
          <strong>{{ name }}</strong>
          <small v-if="settings.conflicts.includes(actions[i]) && draft[i].key === settings.keys[i].key && draft[i].mods === settings.keys[i].mods" class="occupied">快捷键已被占用</small>
          <small v-else>{{ hints[i] }}</small>
        </div>
        <button class="combo" :class="{ bad: duplicate(i) >= 0 || invalid(draft[i]) }" :aria-pressed="active === i"
          :aria-label="name + ' ' + parts(draft[i], mac).join(' ')" :disabled="saving" @click="select(i)">
          <kbd v-for="part in parts(draft[i], mac)" :key="part">{{ part }}</kbd>
        </button>
      </div>
      <div v-if="active === i" class="picker">
        <small>按下新组合键，或在下方选择。Esc 结束录入。</small>
        <div class="options">
          <button v-for="(label, bit) in modifiers" :key="label" :aria-pressed="!!(draft[i].mods & (1 << bit))"
            @click="draft[i].mods ^= 1 << bit; error = ''">{{ label }}</button>
          <select v-model.number="draft[i].key" aria-label="主键" @change="error = ''">
            <option v-for="key in choices" :key="key" :value="key">{{ keyName(key) }}</option>
          </select>
        </div>
      </div>
    </div>
    <div class="message" role="status" :class="{ occupied: error || problem }">
      {{ error || problem || '设置期间暂停全局快捷键。请避开系统和常用应用的组合键。' }}
    </div>
    <div class="buttons">
      <button class="link" :disabled="saving" @click="reset">恢复默认</button>
      <button class="quiet" :disabled="saving" @click="cancel">取消</button>
      <button class="primary" :disabled="saving || !!problem" @click="save">{{ saving ? '保存中…' : '保存' }}</button>
    </div>
  </dialog>
</template>

<style scoped>
dialog { width: calc(100% - 32px); max-width: 462px; max-height: calc(100% - 32px); padding: 22px; border: 0; border-radius: 14px; box-shadow: 0 14px 48px #06231d38; }
h2 { font-size: 20px; }
p, small, .message { color: var(--muted); font-size: 12px; }
p { margin: 6px 0 14px; }
.binding { border-top: 1px solid var(--line); padding: 10px 0; }
.line, .buttons, .options, .combo { display: flex; align-items: center; }
.line { justify-content: space-between; gap: 5px; flex-wrap: wrap; }
small { display: block; margin-top: 2px; }
.combo { padding: 6px; gap: 4px; border: 1px solid transparent; background: transparent; border-radius: 7px; }
kbd { font-family: inherit; font-weight: 600; font-size: 12px; line-height: 23px; min-width: 26px; padding: 0 6px; border-radius: 5px; background: #f4f8f6; border: 1px solid #c9d8d2; box-shadow: 0 1px #c9d8d2; color: #21483c; }
.combo:hover, .combo[aria-pressed=true] { background: #e5f3ec; border-color: #79b09c; }
.picker { padding: 9px; border-radius: 8px; background: #f1f7f4; margin-top: 8px; }
.options { margin-top: 7px; gap: 5px; flex-wrap: wrap; }
.options button, select { border-radius: 6px; font-size: 12px; padding: 5px 7px; border: 1px solid #c3d7ce; background: white; min-height: 30px; }
.options button[aria-pressed=true] { background: var(--green); color: white; border-color: var(--green); }
select { width: auto; flex: 1; }
.message { border-top: 1px solid var(--line); padding: 12px 0 16px; }
.occupied, .bad kbd { color: #953d22; }
.bad kbd { background: #fff0e8; border-color: #efbaa6; }
.buttons { gap: 8px; }
.buttons .link { margin-right: auto; padding-left: 0; font-size: 13px; }
.buttons .primary { min-width: 78px; }
@media(max-width: 440px) { dialog { padding: 16px; } kbd { padding: 0 4px; min-width: 20px; } }
</style>
