<script setup lang="ts">
defineProps({
    title: String
})
</script>

<template>
    <div>
        <div class="py-2 px-3 flex gap-2 flex-col [@media(max-height:720px)]:py-0.5 [@media(max-height:720px)]:gap-1">
            <span class="px-2 font-semibold text-xs text-text-secondary">
                {{ title }}
            </span>
            <div class="flex flex-col gap-1 [@media(max-height:720px)]:gap-px">
                <slot></slot>
            </div>
        </div>
    </div>
</template>
<style></style>