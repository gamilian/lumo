<script setup lang="ts">
import {
  computed,
  defineAsyncComponent,
  onBeforeUnmount,
  ref,
  shallowRef,
} from "vue";
import {
  RequestFailure,
  type Hello,
  type client,
  type GitChanges,
  type GitEntry,
  type GitLayer,
  type ProjectFile,
} from "@lumo/client-runtime";
const ReadOnlyText = defineAsyncComponent(() => import("./ReadOnlyText.vue"));
import DiffReference from "./DiffReference.vue";
import PushBranch from "./PushBranch.vue";
import StageFile from "./StageFile.vue";
const opened = ref(false),
  staging = ref(false),
  pushing = ref(false),
  committing = ref(false);
import LocalCommit from "./LocalCommit.vue";
const picker = ref<InstanceType<typeof DiffReference>>();
const props = defineProps<{
  files: ProjectFile[];
  disabled: boolean;
  api: ReturnType<typeof client>;
  host: Hello;
  threadId: string;
  repository: string;
  expected?: string;
  history?: { runId: string; before: string; after: string };
}>();
const emit = defineEmits<{ expired: []; reference: [ProjectFile] }>();
const layers: Record<GitLayer, string> = {
  committed: "已提交",
  conflict: "冲突",
  index: "已暂存",
  worktree: "未暂存",
  untracked: "未跟踪",
};
const labels: Record<string, string> = {
  A: "新增",
  D: "删除",
  R: "重命名",
  M: "修改",
  C: "复制",
  T: "类型变化",
  "?": "新增",
};
const page = shallowRef<GitChanges>(),
  selected = shallowRef<GitEntry>(),
  busy = ref(false),
  error = ref("");
const groups = computed(() =>
  Object.entries(layers)
    .map(([layer, label]) => ({
      layer,
      label,
      items: page.value?.entries.filter((v) => v.layer === layer) ?? [],
    }))
    .filter((g) => g.items.length),
);
let serial = 0;
onBeforeUnmount(() => {
  serial++;
});
function reset() {
  serial++;
  page.value = undefined;
  selected.value = undefined;
  error.value = "";
  busy.value = false;
}
function toggle(e: Event) {
  opened.value = (e.target as HTMLDetailsElement).open;
  if (opened.value) void load();
  else reset();
}
async function load(entry?: GitEntry, part?: number) {
  const previous = page.value;
  const paged = props.host.capabilities.includes("git.pages");
  const selection =
    entry && previous
      ? {
          key: entry.key,
          version: previous.version,
          ...(paged
            ? {
                window: {
                  page: String(part ?? 0),
                  digest: part === undefined ? null : previous.digest,
                },
              }
            : {}),
        }
      : null;
  if (!entry) reset();
  const id = ++serial;
  busy.value = true;
  error.value = "";
  selected.value = undefined;
  try {
    const result = await props.api.changes(props.host, {
      threadId: props.threadId,
      repository: props.repository,
      ...(props.history ? { runId: props.history.runId } : {}),
      selection,
    });
    if (serial !== id) return;
    if (
      (props.history && result.head !== props.history.after) ||
      result.entries.some((e) => (e.layer === "committed") !== !!props.history)
    )
      throw new Error("提交范围无法核实，请重新打开变更列表");
    page.value =
      selection?.window && previous
        ? { ...result, entries: previous.entries }
        : result;
    selected.value = entry;
  } catch (e) {
    if (serial !== id) return;
    if (e instanceof RequestFailure && e.code === "session") emit("expired");
    error.value = e instanceof Error ? e.message : "无法读取 Git 变更";
    page.value = undefined;
  } finally {
    if (serial === id) busy.value = false;
  }
}
</script>
<template>
  <details :class="$style.panel" @toggle="toggle">
    <summary>{{ history ? "查看本轮提交差异" : "当前未提交变更" }}</summary>
    <div :class="$style.header">
      <button type="button" :disabled="busy" @click="load()">刷新变更</button
      ><small v-if="history"
        >起止提交之间的合并差异，可能包含其他人的修改。</small
      ><small v-else>包含工作树中所有人的修改</small>
    </div>
    <p v-if="busy" role="status">
      {{ history ? "正在读取历史提交…" : "正在核对工作树…" }}
    </p>
    <p v-if="error" role="alert">{{ error }}</p>
    <template v-if="page">
      <p v-if="history">
        提交范围 · <code>{{ history.before }} → {{ history.after }}</code>
      </p>
      <p v-else>
        实际分支 · {{ page.branch ?? "detached HEAD" }}<br />HEAD ·
        <code>{{ page.head }}</code>
      </p>
      <p v-if="!history && page.branch !== expected" role="alert">
        当前检出与任务分支不符。请保留现场，恢复原任务分支后再发送任务。
      </p>
      <p v-if="!groups.length">
        {{ history ? "两个提交的文件树相同。" : "当前没有未提交变更。" }}
      </p>
      <div v-else :class="$style.list">
        <div
          v-for="group in groups"
          :key="group.layer"
          role="group"
          :aria-label="group.label"
        >
          <strong>{{ group.label }} · {{ group.items.length }}</strong>
          <button
            v-for="e in group.items"
            :key="e.key"
            type="button"
            :aria-pressed="selected?.key === e.key"
            @click="load(e)"
          >
            <small
              >{{ e.submodule ? "子模块 · " : ""
              }}{{ labels[e.status] ?? e.status }}</small
            >
            <bdi v-if="e.previous">{{ e.previous }} → </bdi
            ><bdi>{{ e.path }}</bdi>
          </button>
        </div>
      </div>
      <template v-if="selected">
        <p>
          {{ layers[selected.layer] }} · <bdi>{{ selected.path }}</bdi>
        </p>
        <nav
          v-if="page.window && page.window.pages !== '1'"
          :class="$style.header"
          aria-label="补丁分段"
        >
          <small role="status"
            >第 {{ Number(page.window.page) + 1 }} / {{ page.window.pages }} 段
            · 仅加载补丁第 {{ page.window.firstRow }}–{{
              page.window.lastRow
            }}
            行，共 {{ page.window.totalRows }} 行</small
          >
          <button
            type="button"
            :disabled="page.window.page === '0'"
            @click="load(selected, Number(page.window.page) - 1)"
          >
            上一段补丁
          </button>
          <button
            type="button"
            :disabled="
              Number(page.window.page) + 1 >= Number(page.window.pages)
            "
            @click="load(selected, Number(page.window.page) + 1)"
          >
            下一段补丁
          </button>
        </nav>
        <p v-if="page.limited">{{ page.limited }}</p>
        <ReadOnlyText
          v-if="page.patch"
          :key="selected.key + page.version + page.window?.page"
          :text="page.patch"
          :label="history ? '只读历史提交差异' : '只读 Git 差异'"
          :blocks="page.lines"
          :selectable="!history && host.capabilities.includes('git.reference')"
          @pick="picker?.pick($event)"
        />
        <DiffReference
          v-if="
            !history &&
            page.lines.length &&
            host.capabilities.includes('git.reference')
          "
          ref="picker"
          :key="selected.key + page.version + page.window?.page"
          :files="files"
          :disabled="disabled"
          :page="page"
          :entry="selected"
          :repository="repository"
          @reference="emit('reference', $event)"
        />
        <p v-else-if="page.patch && !history">
          本段没有可核实的普通新增或删除行，暂不能引用。
        </p>
      </template></template
    >
    <StageFile
      v-if="!history && host.capabilities.includes('git.stage')"
      :host="host"
      :api="api"
      :repository="repository"
      :thread-id="threadId"
      :page="page"
      :entry="selected"
      :opened="opened"
      :expected="expected"
      :disabled="disabled || busy || committing || pushing"
      @locked="staging = $event"
      @expired="emit('expired')"
      @refresh="load()"
    />
    <LocalCommit
      v-if="!history && host.capabilities.includes('git.commit')"
      :host="host"
      :api="api"
      :repository="repository"
      :thread-id="threadId"
      :page="page"
      :expected="expected"
      :disabled="disabled || busy || staging || pushing"
      @locked="committing = $event"
      @expired="emit('expired')"
      @refresh="load()"
    />
    <PushBranch
      v-if="!history && host.capabilities.includes('git.push')"
      :api="api"
      :host="host"
      :thread-id="threadId"
      :repository="repository"
      :expected="expected"
      :page="page"
      :opened="opened"
      :disabled="disabled || busy || staging || committing"
      @locked="pushing = $event"
      @expired="emit('expired')"
      @refresh="load()"
    />
  </details>
</template>
<style module>
.panel {
  margin: 12px 0;
  min-width: 0;
  overflow-wrap: anywhere;
}
.header {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
  margin: 10px 0;
}
.list {
  max-height: 35vh;
  overflow: auto;
  border: 1px solid var(--border);
  border-radius: 8px;
}
.list strong {
  display: block;
  padding: 8px 10px;
  background: #f5f7fa;
}
.panel .list button {
  display: block;
  width: 100%;
  white-space: pre-wrap;
  text-align: left;
  border: none;
  border-radius: 0;
  overflow-wrap: anywhere;
}
.list small {
  color: var(--dim);
  margin-right: 10px;
}
.list bdi {
  font-family: monospace;
}
.list button[aria-pressed="true"] {
  color: var(--accent);
  background: #eeedff;
}
</style>
