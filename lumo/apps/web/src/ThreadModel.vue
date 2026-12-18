<script setup lang="ts">
import { computed, ref, watch } from "vue";
import type {
  AgentProfile,
  ThreadView,
  QueueOperation,
} from "@lumo/client-runtime";
const props = defineProps<{
  thread: ThreadView;
  profile: AgentProfile | undefined;
  models: string[];
  disabled: boolean;
}>();
const emit = defineEmits<{ operate: [QueueOperation] }>();
const choice = ref("");
function provider(model: string) {
  if (!props.thread.instance) return "codex";
  if (props.profile?.driver === "pi" && model.includes("/"))
    return model.split("/")[0];
  if (props.profile?.driver === "dsh") {
    try {
      const pair: unknown = JSON.parse(model);
      if (
        Array.isArray(pair) &&
        pair.length === 2 &&
        pair.every((x) => typeof x === "string" && x)
      )
        return pair[0] as string;
    } catch {
      return undefined;
    }
  }
  return undefined;
}
const choices = computed(() => {
  const current = props.thread.model;
  const source = current && provider(current);
  return source
    ? props.models.filter((m) => m !== current && provider(m) === source)
    : [];
});
watch(
  () =>
    [
      props.thread.id,
      props.thread.version,
      props.thread.queue.version,
      props.thread.boundary,
    ].join(":"),
  () => {
    choice.value = "";
  },
);
const busy = computed(
  () =>
    props.disabled ||
    !props.thread.confirmed ||
    props.thread.queue.items.length > 0 ||
    !!props.thread.queue.pending ||
    !!props.thread.history?.needsSession,
);
function change() {
  if (busy.value || !choices.value.includes(choice.value)) return;
  emit("operate", {
    kind: "changeModel",
    model: choice.value,
    version: props.thread.version,
    queueVersion: props.thread.queue.version,
  });
}
</script>
<template>
  <details v-if="choices.length">
    <summary>更换本对话模型</summary>
    <p>
      保留当前实例、权限和原生会话。下一轮发送时核对模型。已有草稿和技能保留，使用前请重新核对。
    </p>
    <label
      >下一轮模型<select v-model="choice" :disabled="busy">
        <option disabled value="">选择模型</option>
        <option v-for="m in choices" :key="m" :value="m">{{ m }}</option>
      </select></label
    >
    <button
      type="button"
      :disabled="busy || !choices.includes(choice)"
      @click="change"
    >
      确认更换模型
    </button>
    <p v-if="busy">请先核对接收方，并处理当前运行和队列。</p>
  </details>
</template>
<style scoped>
select {
  max-width: 100%;
}
details {
  overflow-wrap: anywhere;
}
</style>
