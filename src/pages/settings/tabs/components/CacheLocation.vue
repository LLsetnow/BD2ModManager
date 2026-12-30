<script setup lang="ts">
import { ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { confirm, open } from '@tauri-apps/plugin-dialog'
import { useI18n } from 'vue-i18n'
import Button from '../../../../components/common/Button.vue'

const props = defineProps<{ channel: string; disabled: boolean }>()
const emit = defineEmits<{ changed: []; busy: [value: boolean] }>()
const { t } = useI18n()
const key = 'settingsTab.updates.gameUpdater.resources.'
const current = ref('')
const recommended = ref('')
const configured = ref(false)
const busy = ref(false)
const error = ref('')
const backup = ref('')

async function refresh() {
  const channel = props.channel
  current.value = ''
  error.value = ''
  try {
    const [path, defaultPath, exists] = await invoke<[string, string, boolean]>('shared_cache_location', { channel })
    if (channel !== props.channel) return
    configured.value = exists
    current.value = path
    recommended.value = defaultPath
  } catch {
    if (channel === props.channel) error.value = t(key + 'invalid')
  }
}
watch(() => props.channel, () => { backup.value = ''; void refresh() }, { immediate: true })

async function change(reset: boolean) {
  if (busy.value || props.disabled) return
  busy.value = true
  emit('busy', true)
  error.value = ''
  try {
    const parent = reset ? null : await open({ directory: true, multiple: false, title: t(key + 'pick') })
    if (!reset && !parent) return
    const path = parent ? (parent.endsWith('\\Gamfs_BrownDust II') ? parent : parent.replace(/\\$/, '') + '\\Gamfs_BrownDust II') : recommended.value
    if (configured.value && path.toLowerCase() === current.value.toLowerCase()) return
    if (!await confirm(t(key + 'move', { path }), { title: t(key + 'pick'), kind: 'warning' })) return
    backup.value = await invoke<string | null>('set_shared_cache_location', { channel: props.channel, parent }) ?? ''
    await refresh()
    emit('changed')
  } catch (e) {
    const code = String(e)
    error.value = t(key + (['invalid', 'busy', 'occupied', 'rollback'].includes(code) ? code : 'io'))
  } finally {
    busy.value = false
    emit('busy', false)
  }
}
</script>

<template>
  <div class="flex flex-col gap-2 rounded-lg border border-border-subtle bg-surface-card p-4 text-xs">
    <p v-if="current && configured" class="break-all font-medium">{{ t(key + 'cacheDir', { path: current }) }}</p>
    <p v-if="current && (!configured || current !== recommended)" class="break-all text-text-secondary">
      {{ t(key + 'defaultPath', { path: recommended }) }}
    </p>
    <div class="flex flex-wrap gap-2">
      <Button :disabled="disabled || busy || !current" :label="t(key + 'pick')" @click="change(false)" />
      <Button :disabled="disabled || busy || !current || (configured && current === recommended)" :label="t(key + 'resetPath')" @click="change(true)" />
    </div>
    <p v-if="busy">{{ t(key + 'moving') }}</p>
    <p v-if="backup" class="break-all">{{ t(key + 'backup', { path: backup }) }}</p>
    <p v-if="error" role="alert" class="text-warning">{{ error }}</p>
  </div>
</template>
