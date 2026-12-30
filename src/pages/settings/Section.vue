<script setup lang="ts">

defineProps<{
    title: string;
    description?: string;
}>();

</script>

<template>
    <section class="manager-panel flex flex-col gap-3 pb-4">
        <div class="flex flex-col gap-1">
            <h2 class="text-base font-semibold text-text-primary">
                {{ title }}
            </h2>
            <span v-if="description" class="text-xs text-text-secondary">
                {{ description }}
            </span>
        </div>
        <div class="flex flex-col gap-2">
            <slot></slot>
        </div>
    </section>
</template>

<style scoped></style>