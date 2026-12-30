<script setup lang=ts>
defineProps<{
    title: string;
}>();
</script>
<template>
    <div class="flex flex-col gap-2">
        <span class="text-sm font-semibold text-text-primary">
            {{ title }}
        </span>
        <div class="flex flex-col gap-2 ml-1">
            <slot></slot>
        </div>
    </div>
</template>
<style scoped></style>