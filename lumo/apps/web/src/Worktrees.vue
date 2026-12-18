<script setup lang="ts">
import { ref, shallowRef, onBeforeUnmount } from "vue";
import {
  RequestFailure,
  type Hello,
  type client,
  type TreeEntry,
} from "@lumo/client-runtime";
import CleanupTree from "./CleanupTree.vue";
const props = defineProps<{
  api: ReturnType<typeof client>;
  host: Hello;
  online: boolean;
}>();
const emit = defineEmits<{ expired: [] }>();
const entries = shallowRef<TreeEntry[]>(),
  error = ref(""),
  busy = ref(false),
  opened = ref(false);
let serial = 0;
onBeforeUnmount(() => serial++);
async function refresh() {
  const id = ++serial;
  busy.value = true;
  error.value = "";
  try {
    const rows = await props.api.worktrees(props.host);
    if (serial === id) entries.value = rows;
  } catch (e) {
    if (id !== serial) return;
    if (e instanceof RequestFailure && e.code === "session") emit("expired");
    error.value = e instanceof Error ? e.message : "无法获取工作树";
  } finally {
    if (id === serial) busy.value = false;
  }
}
function toggle(event: Event) {
  opened.value = (event.target as HTMLDetailsElement).open;
  if (opened.value) void refresh();
}
</script>
<template>
  <details @toggle="toggle" :class="$style.panel">
    <summary>工作树管理</summary>
    <p>
      本机全部托管工作树，按估算磁盘占用从大到小排列。共享检出只计一次。结项保留目录。
    </p>
    <button @click="refresh" :disabled="busy || !online">
      {{ busy ? "正在核对工作树…" : "刷新工作树" }}
    </button>
    <p v-if="error" role="alert">{{ error }}</p>
    <p v-else-if="!busy && entries?.length === 0">还没有托管的工作树。</p>
    <CleanupTree
      v-for="row in entries"
      :key="row.path"
      :tree="row"
      :thread-id="row.threadId"
      :repository="row.repository"
      :opened="opened"
      :api="api"
      :host="host"
      :disabled="!!error || busy || !online"
      @expired="emit('expired')"
      @refresh="refresh"
    />
  </details>
</template>
<style module>
.panel {
  font-size: 14px;
  overflow-wrap: anywhere;
  margin: 12px 0;
}
.panel summary {
  cursor: pointer;
  font-weight: 600;
}
</style>
