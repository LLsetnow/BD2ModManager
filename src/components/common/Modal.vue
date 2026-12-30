<script setup lang="ts">
import { TransitionRoot, TransitionChild, Dialog, DialogPanel, DialogTitle } from '@headlessui/vue'
import { XIcon } from '@lucide/vue';
import { computed, nextTick, watch } from 'vue';

defineOptions({ inheritAttrs: false });

const show = defineModel('show', {
  type: Boolean,
  required: true,
});

const props = withDefaults(
  defineProps<{
    title?: string,
    subtitle?: string,
    overlay?: boolean,
    closeOnEscape?: boolean,
    size?: 'sm' | 'md' | 'lg' | 'xl' | 'sm-xs' | 'lg-lg' | 'xl-lg',
  }>(),
  {
    overlay: true,
    closeOnEscape: true,
    size: 'md'
  }
);

const sizeClass = computed(() => ({
  sm: 'max-w-120',
  md: 'max-w-140',
  lg: 'max-w-240',
  xl: 'max-w-[1200px]',
  'sm-xs': 'max-w-120 h-80',
  'lg-lg': 'max-w-240 h-240',
  'xl-lg': 'max-w-[1200px] h-240'
}[props.size]));

let opener: HTMLElement | null = null
watch(show, visible => {
  if (visible) opener = document.activeElement instanceof HTMLElement ? document.activeElement : null
}, { flush: 'sync' })

async function restoreFocus() {
  await nextTick()
  if (!show.value && opener?.isConnected && !opener.closest('[inert]') &&
      (document.activeElement === document.body || document.activeElement === null)) {
    opener.focus({ preventScroll: true })
  }
  opener = null
}

defineEmits(["close"])
</script>

<template>
  <TransitionRoot :show="show" @after-leave="restoreFocus" as="template" enter="duration-300 ease-out" enter-from="opacity-0" enter-to="opacity-100"
    leave="duration-200 ease-in" leave-from="opacity-100" leave-to="opacity-0">
    <Dialog as="div" class="relative z-10" @close="props.closeOnEscape ? $emit('close') : null"
      :close-on-escape="closeOnEscape">
      <TransitionChild v-if="overlay" as="template" enter="ease-out duration-300" enter-from="opacity-0"
        enter-to="opacity-100" leave="ease-in duration-200" leave-from="opacity-100" leave-to="opacity-0">
        <div class="fixed inset-0 bg-black/30" />
      </TransitionChild>

      <div class="fixed inset-0 flex w-screen items-center justify-center">
        <TransitionChild as="template" enter="ease-out duration-300" enter-from="opacity-0 scale-95"
          enter-to="opacity-100 scale-100" leave="ease-in duration-200" leave-from="opacity-100 scale-100"
          leave-to="opacity-0 scale-95">
          <DialogPanel tabindex="0" :class="[
            'outline-none flex w-[85vw] min-w-0 flex-col rounded-xl overflow-hidden bg-surface-dialog border border-border-default max-h-[85vh]',
            sizeClass,
            $attrs.class
          ]">
            <div v-if="!$slots.header" class="flex flex-col p-4 gap-2 border-b border-border-default shrink-0">
              <div class="flex min-w-0 items-start justify-between gap-4" data-tauri-drag-region>
                <DialogTitle as="h2" v-if="title && !$slots.header" class="min-w-0 text-lg font-bold text-text-primary wrap-anywhere" data-tauri-drag-region>{{ title }}</DialogTitle>
                <button v-if="show" type="button" :aria-label="$t('common.actions.close')" @click="$emit('close')"
                  class="grid size-7 shrink-0 place-items-center rounded-control cursor-pointer text-text-secondary hover:bg-state-hover hover:text-text-primary">
                  <XIcon class="size-5" />
                </button>
              </div>
              <p v-if="subtitle && !$slots.header" class="min-w-0 text-sm text-text-secondary wrap-anywhere">{{ subtitle }}</p>
            </div>

            <div v-else class="shrink-0" data-tauri-drag-region>
              <slot name="header" />
            </div>

            <div class="bg-surface-dialog flex flex-col flex-1 min-h-0 overflow-y-auto">
              <slot />
            </div>

            <div v-if="$slots.footer" class="bg-surface-dialog border-t border-border-default shrink-0">
              <slot name="footer" />
            </div>
          </DialogPanel>
        </TransitionChild>
      </div>
    </Dialog>
  </TransitionRoot>
</template>
