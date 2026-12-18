<script setup lang="ts">
import { ref, onBeforeUnmount, nextTick } from "vue";
import {
  RequestFailure,
  type client,
  type Hello,
  type ProjectFile,
} from "@lumo/client-runtime";
const props = defineProps<{
  api: ReturnType<typeof client>;
  host: Hello;
  threadId: string;
  files: ProjectFile[];
  problems: { name: string; reason: string }[];
  disabled: boolean;
}>();
const emit = defineEmits<{
  add: [ProjectFile];
  expired: [];
  problems: [{ name: string; reason: string }[]];
}>();
const busy = ref(false);
let attached = true;
onBeforeUnmount(() => {
  attached = false;
});
function dismiss() {
  emit("problems", []);
}
async function choose(event: Event) {
  const input = event.target as HTMLInputElement;
  const selected = Array.from(input.files ?? []);
  input.value = "";
  if (busy.value || props.disabled || !selected.length) return;
  busy.value = true;
  const remaining = [...props.problems];
  // Save the unresolved selections before any asynchronous work. Never store bytes.
  const batch = selected.map((f) => ({
    name: f.name,
    reason: "上传中断，请重新选择",
  }));
  for (const row of batch) {
    const i = remaining.findIndex((p) => p.name === row.name);
    if (i >= 0) remaining.splice(i, 1);
  }
  const pending = [...remaining, ...batch];
  emit("problems", [...pending]);
  for (const [i, file] of selected.entries()) {
    if (!attached) return;
    const row = batch[i]!;
    function checkCapacity() {
      const total = props.files.reduce(
        (n, f) => n + Number(f.attachment?.size ?? 0),
        0,
      );
      if (props.files.length >= 8 || total + file.size > 2097152)
        throw Error("超过数量或总大小限制");
    }
    try {
      checkCapacity();
      const result = await props.api.upload(props.host, props.threadId, file);
      if (!attached) return;
      checkCapacity();
      if (props.files.some((f) => f.version === result.version))
        throw Error("已在草稿中");
      emit("add", result);
      pending.splice(pending.indexOf(row), 1);
    } catch (e) {
      if (!attached) return;
      if (
        e instanceof RequestFailure &&
        ["session", "origin"].includes(e.code)
      ) {
        emit("expired");
        return;
      }
      row.reason =
        e instanceof RequestFailure && e.code === "invalid"
          ? "请检查格式、编码、尺寸或文件大小"
          : e instanceof Error
            ? e.message
            : "请重新选择";
    }
    emit("problems", [...pending]);
    await nextTick();
  }
  busy.value = false;
}
</script>
<template>
  <section :class="$style.picker">
    <label
      >添加附件<input
        type="file"
        multiple
        accept=".txt,.md,.log,.csv,.json,.png,.jpg,.jpeg"
        :disabled="disabled || busy || files.length >= 8"
        @change="choose"
    /></label>
    <small
      >PNG、JPEG 每边最多 4096 像素。UTF-8
      文本（txt、md、log、csv、json）每份最多 32 KiB。附件合计最多 2
      MiB。</small
    >
    <small
      >选择后副本保存在主机，移除引用不会删除副本。发送时会提供完整内容，请先核对。</small
    >
    <span v-if="busy" role="status">正在上传到当前对话…</span>
    <p v-if="!busy && problems.length" role="alert">
      未添加
      <span v-for="(item, i) in problems" :key="i"
        ><bdi>{{ item.name }}</bdi> {{ item.reason }}。 </span
      >请重新选择，或<button type="button" @click="dismiss">忽略失败项</button>
    </p>
  </section>
</template>
<style module>
.picker {
  margin: 8px 0;
  overflow-wrap: anywhere;
}
.picker input {
  display: block;
  width: 100%;
  min-width: 0;
  box-sizing: border-box;
  margin: 6px 0;
}
.picker small {
  display: block;
  line-height: 1.5;
  color: var(--dim);
}
</style>
