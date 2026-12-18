<script setup lang="ts">
import type { ThreadView } from "@lumo/client-runtime";
defineProps<{ source: NonNullable<ThreadView["imported"]> }>();
</script>
<template>
  <div :class="$style.transcript">
    <p>
      {{ source.title }} · {{ source.instance }} · {{ source.session }} ·
      {{ source.timestamp || "时间未知" }}
    </p>
    <p>原目录 {{ source.directory }}</p>
    <p v-for="(warning, i) in source.missing" :key="i">{{ warning }}</p>
    <div v-for="(item, i) in source.messages" :key="i">
      <b>{{ item.role === "user" ? "用户" : "助手" }}</b>
      <pre>{{ item.text }}</pre>
    </div>
  </div>
</template>
<style module>
.transcript {
  overflow-wrap: anywhere;
  max-height: 28rem;
  overflow: auto;
}
.transcript pre {
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
</style>
