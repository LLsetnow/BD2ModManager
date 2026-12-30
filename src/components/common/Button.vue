<script setup lang="ts">
import { computed, MaybeRef, unref } from 'vue'
import type { Component } from 'vue';
import type { Placement } from '@floating-ui/vue';
import Tooltip from './Tooltip.vue'

defineOptions({ inheritAttrs: false })

const props = defineProps<{
  tooltip?: string
  tooltipPlacement?: Placement
  label?: MaybeRef<string>
  icon?: Component
  labelClass?: string
  iconClass?: string | object | Array<string | object>
  disabled?: boolean
  variant?: 'primary' | 'default' | 'text' | 'danger'
  size?: 'sm' | 'md' | 'lg'
}>()

const emit = defineEmits<{
  click: [event: MouseEvent]
}>()

async function handleClick(event: MouseEvent) {
  if (props.disabled) return
  emit('click', event)
}

const SIZES = {
  sm: 'h-7 px-2.5 text-xs rounded-sm gap-1.5',
  md: 'h-control px-3 text-sm rounded-control gap-2',
  lg: 'h-12 px-4 text-sm rounded-lg gap-2',
}

const VARIANTS = {
  primary: 'bg-accent text-text-on-accent hover:bg-accent-hover active:bg-accent-hover border-transparent',
  default:'bg-surface-input text-text-primary border-border-default active:bg-state-active hover:border-border-strong justify-center',
  text: 'bg-transparent text-text-primary hover:bg-state-hover border-transparent active:bg-state-active',
  danger: 'bg-error text-text-on-accent hover:text-text-on-accent border-error hover:border-transparent',
}

const classList = computed(() => [
    'inline-flex min-w-0 justify-center items-center font-medium border cursor-pointer transition-colors disabled:pointer-events-none disabled:opacity-50 whitespace-nowrap focus:outline-none',
    SIZES[props.size ?? 'md'],
    VARIANTS[props.variant ?? 'default']
])
</script>

<template>
  <Tooltip v-if="tooltip" :text="tooltip" :placement="tooltipPlacement">
    <button type="button" :aria-label="unref(label) || tooltip" v-bind="$attrs" @click="handleClick" :disabled="disabled" :class="classList">
      <component v-if="icon" :is="icon" :class="[iconClass, 'size-[1.1em] shrink-0']" />
      <span v-if="label" :class="[labelClass, 'truncate']">{{ label }}</span>
      <slot />
    </button>
  </Tooltip>
  <button v-else type="button" :aria-label="unref(label) || tooltip" v-bind="$attrs" @click="handleClick" :disabled="disabled" :class="classList">
    <component v-if="icon" :is="icon" :class="[iconClass, 'size-[1.1em] shrink-0']" />
    <span v-if="label" :class="[labelClass, 'truncate']">{{ label }}</span>
    <slot />
  </button>
</template>

<style scoped></style>