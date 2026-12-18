<script setup lang="ts">
import { computed, ref, watch } from "vue";
import NativeTranscript from "./NativeTranscript.vue";
import type {
  AgentProfile,
  Hello,
  client,
  ThreadView,
  NativeEntry,
  TaskAction,
} from "@lumo/client-runtime";

const props = defineProps<{
  api: ReturnType<typeof client>;
  threads: ThreadView[];
  host: Hello;
  instances: AgentProfile[];
  codex?: string[] | undefined;
  projects: string[];
  busy: boolean;
}>();
const emit = defineEmits<{ import: [TaskAction]; locate: [string] }>();
const project = ref("");
const instance = ref("");
const rows = ref<NativeEntry[]>([]);
const warnings = ref<string[]>([]);
const query = ref("");
const error = ref("");
const loading = ref(false);
const selected = ref<NativeEntry>();
const scanned = ref(false);
const model = ref("");
const owner = computed(
  () =>
    selected.value?.threadId ??
    props.threads.find(
      (t) =>
        t.imported?.instance === instance.value &&
        t.imported.session === selected.value?.session,
    )?.id,
);
const canFill = computed(() => {
  const item = selected.value;
  if (!owner.value || !item?.messages.length) return false;
  const old = props.threads.find((t) => t.id === owner.value)?.imported;
  return (
    old?.instance === item.instance &&
    old.session === item.session &&
    old.directory === item.directory &&
    old.messages.length === 0
  );
});
const choices = computed(() => [
  ...props.instances,
  ...(props.codex
    ? [{ driver: "codex", id: "codex", models: props.codex }]
    : []),
]);
const driver = computed(
  () => choices.value.find((p) => p.id === instance.value)?.driver,
);
const catalog = computed(() =>
  ["dsh", "antigravity", "acp"].includes(driver.value ?? ""),
);
const models = computed(
  () => choices.value.find((v) => v.id === instance.value)?.models ?? [],
);
const shown = computed(() =>
  rows.value.filter((x) =>
    [x.title, x.directory, x.session, x.timestamp]
      .join(" ")
      .toLowerCase()
      .includes(query.value.trim().toLowerCase()),
  ),
);
function clear() {
  selected.value = undefined;
  scanned.value = false;
  rows.value = [];
  warnings.value = [];
  query.value = "";
  error.value = "";
}
watch([project, instance], clear);
watch(query, () => {
  selected.value = undefined;
});
watch(models, (choices) => {
  model.value = choices[0] ?? "";
});
async function scan() {
  if (!project.value || !instance.value || loading.value) return;
  loading.value = true;
  clear();
  try {
    const data = catalog.value
      ? await props.api.nativeCatalog(props.host, instance.value, project.value)
      : await props.api.nativeHistory(instance.value, project.value);
    scanned.value = true;
    rows.value = data.items;
    warnings.value = data.warnings;
  } catch (e) {
    error.value = e instanceof Error ? e.message : "无法读取原生历史";
  } finally {
    loading.value = false;
  }
}
function importIt(fill = false) {
  const item = selected.value;
  if (
    !item ||
    (fill ? !canFill.value : !!owner.value) ||
    !models.value.includes(model.value) ||
    props.busy
  )
    return;
  emit("import", {
    kind: "importHistory",
    ...(fill ? { fillThread: owner.value } : {}),
    instance: instance.value,
    project: project.value,
    session: item.session,
    preview: item.preview,
    model: model.value,
  });
}
</script>
<template>
  <details :class="$style.panel">
    <summary>导入原生历史</summary>
    <p v-if="catalog">
      查询和确认导入时，主机会启动所选实例的 ACP
      程序，并向它提供项目目录以列出会话。仅保存元数据，不打开原会话。续聊时请补充背景并确认新会话。
    </p>
    <p v-else>
      扫描和导入只读取本机记录。预览可见文字，不导入工具记录。续聊前请核对接收方和历史范围。
    </p>
    <p v-if="driver === 'pi'">
      恢复原会话后，Pi 会读取并更新完整记录，包括预览中省略的内容。
    </p>
    <p v-if="instance === 'codex'">
      导入后默认使用监督模式，首次续聊需要确认新会话。
    </p>
    <label
      >项目目录<select v-model="project" :disabled="busy || loading">
        <option value="">选择已登记项目</option>
        <option v-for="p in projects" :key="p">{{ p }}</option>
      </select></label
    >
    <label
      >来源实例<select v-model="instance" :disabled="busy || loading">
        <option value="">选择实例</option>
        <option v-for="p in choices" :key="p.id" :value="p.id">
          {{ p.id }} · {{ p.driver }}
        </option>
      </select></label
    >
    <button
      type="button"
      :disabled="!project || !instance || busy || loading"
      @click="scan"
    >
      {{ loading ? "查询中…" : catalog ? "启动实例并查询会话" : "扫描会话" }}
    </button>
    <label v-if="rows.length"
      >搜索历史<input v-model="query" type="search"
    /></label>
    <p v-if="scanned && !shown.length" role="status">
      {{ rows.length ? "没有匹配的会话" : "此目录没有可导入的会话" }}
    </p>
    <p v-if="instance && !models.length">
      暂无可选模型。可以预览，请在模型可用后导入。
    </p>
    <p v-if="error" role="alert">{{ error }}</p>
    <ul>
      <li v-for="row in shown" :key="row.preview">
        <button
          type="button"
          :aria-pressed="selected?.preview === row.preview"
          @click="selected = row"
        >
          {{ row.title }} · {{ row.timestamp || "时间未知" }} ·
          {{ row.session }} {{ row.threadId ? "· 已导入" : "" }}
        </button>
        <p v-if="catalog">仅元数据，未读取正文</p>
        <p v-else>
          {{
            row.resumable
              ? "原目录会话可核对恢复"
              : "仅导入可见内容；续聊需新建会话并重新确认"
          }}
        </p>
      </li>
    </ul>
    <section v-if="selected" aria-label="原生历史预览">
      <h4>预览 · {{ selected.messages.length }} 条可见消息</h4>
      <NativeTranscript :source="selected" />
      <label v-if="!owner"
        >续聊模型<select v-model="model" :disabled="busy">
          <option v-for="choice in models" :key="choice">{{ choice }}</option>
        </select></label
      >
    </section>
    <p v-for="(warning, i) in warnings" :key="i">{{ warning }}</p>
    <button
      type="button"
      v-if="!owner"
      :disabled="!selected || busy || !model"
      @click="importIt()"
    >
      导入所选会话
    </button>
    <button
      v-else
      type="button"
      :disabled="busy"
      @click="emit('locate', owner)"
    >
      打开已关联对话
    </button>
    <div v-if="canFill">
      <p>
        已关联的对话缺少原文。补录仅保存预览中的可见历史，保留后续轮次、当前模型和会话。
      </p>
      <button type="button" :disabled="busy || !model" @click="importIt(true)">
        补录缺失历史
      </button>
    </div>
  </details>
</template>
<style module>
.panel {
  margin: 10px 0;
  overflow-wrap: anywhere;
}
.panel label {
  display: block;
  margin: 8px 0;
}
.panel select,
.panel input[type="search"] {
  max-width: 100%;
}
.panel button {
  max-width: 100%;
  overflow-wrap: anywhere;
}
.panel li {
  margin: 8px 0;
}
</style>
