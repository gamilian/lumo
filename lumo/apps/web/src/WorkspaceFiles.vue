<script setup lang="ts">
import {
  computed,
  defineAsyncComponent,
  onBeforeUnmount,
  ref,
  shallowRef,
  watch,
} from "vue";
import {
  RequestFailure,
  type FilePage,
  type ProjectFile,
  type FileEntry,
  type ThreadView,
  type Hello,
  type client,
} from "@lumo/client-runtime";
const ReadOnlyText = defineAsyncComponent(() => import("./ReadOnlyText.vue"));
const props = defineProps<{
  thread: ThreadView;
  files: ProjectFile[];
  disabled: boolean;
  host: Hello;
  api: ReturnType<typeof client>;
}>();
const emit = defineEmits<{ expired: []; reference: [ProjectFile] }>();
const open = ref(false),
  index = ref(0),
  loading = ref(false),
  error = ref("");
const repo = computed(() => props.thread.repositories[index.value]);
const original = computed(() => !!repo.value && !repo.value.checkedOut);
const root = computed(() =>
  repo.value
    ? original.value
      ? repo.value.source
      : repo.value.path
    : props.thread.workspace,
);
type Position = { path: string; version: string | null; offset: string };
const start = (): Position => ({ path: "", version: null, offset: "0" });
const current = shallowRef<Position>(start());
const history = ref<Position[]>([]);
const page = shallowRef<FilePage>();
const chosen = computed(() =>
  props.files.find(
    (f) =>
      !f.attachment &&
      !f.diff &&
      f.path === current.value.path &&
      f.repository === repo.value?.source,
  ),
);
const comparison = shallowRef<FilePage["difference"]>();
const comparisonError = ref("");
const comparing = ref(false);
watch(
  [chosen, page],
  () => {
    comparison.value = undefined;
    comparisonError.value = "";
    comparing.value = false;
  },
  { flush: "sync" },
);
async function compare() {
  const file = page.value,
    old = chosen.value;
  if (!file || !old?.original || original.value || comparing.value) return;
  comparing.value = true;
  try {
    const result = await props.api.files(props.host, {
      threadId: props.thread.id,
      repository: old.repository,
      original: false,
      ...current.value,
      compare: old,
    });
    if (file === page.value && old === chosen.value)
      comparison.value = result.difference;
  } catch (e) {
    if (file !== page.value || old !== chosen.value) return;
    if (e instanceof RequestFailure && e.code === "session") emit("expired");
    comparisonError.value =
      "无法核实原预览或当前版本，已保留引用。请刷新后重新选择。";
  } finally {
    if (file === page.value && old === chosen.value) comparing.value = false;
  }
}
function reference() {
  const file = page.value;
  if (!file?.digest || props.disabled) return;
  emit("reference", {
    path: current.value.path,
    ...(repo.value ? { repository: repo.value.source } : {}),
    version: file.version,
    digest: file.digest,
    original: original.value,
  });
}
let generation = 0;
onBeforeUnmount(() => {
  generation++;
});
async function read(target: Position) {
  const n = ++generation;
  page.value = undefined;
  error.value = "";
  loading.value = true;
  try {
    const value = await props.api.files(props.host, {
      threadId: props.thread.id,
      repository: repo.value?.source ?? null,
      original: original.value,
      ...target,
    });
    if (generation !== n) return;
    current.value = { ...target, version: value.version };
    page.value = value;
  } catch (e) {
    if (n !== generation) return;
    if (e instanceof RequestFailure && e.code === "session") emit("expired");
    error.value =
      e instanceof RequestFailure && e.code === "workspace"
        ? "文件或工作区已变化，或无法读取。请刷新后重新选择。"
        : e instanceof Error
          ? e.message
          : "文件读取失败";
  } finally {
    if (n === generation) loading.value = false;
  }
}
function reset() {
  generation++;
  page.value = undefined;
  current.value = start();
  history.value = [];
  error.value = "";
  loading.value = false;
  if (open.value) void read(start());
}
watch([open, index, root, original], reset, { flush: "sync" });
function enter(entry: FileEntry) {
  history.value.push(current.value);
  void read({
    path: [current.value.path, entry.name].filter(Boolean).join("/"),
    version: entry.version,
    offset: "0",
  });
}
function forward() {
  if (!page.value?.next) return;
  history.value.push(current.value);
  void read({ ...current.value, offset: page.value.next });
}
function back() {
  const prev = history.value.pop();
  if (prev) void read(prev);
}
function toggle(e: Event) {
  open.value = (e.target as HTMLDetailsElement).open;
}
</script>
<template>
  <details :class="$style.files" @toggle="toggle">
    <summary>工作区文件 · 只读</summary>
    <template v-if="open">
      <label v-if="thread.repositories.length > 1"
        >查看仓库<select v-model="index">
          <option
            v-for="(r, i) in thread.repositories"
            :key="r.source"
            :value="i"
          >
            {{ r.source }}
          </option>
        </select></label
      >
      <p>
        <strong>{{
          original
            ? "原目录 · 尚未检出"
            : repo
              ? "任务工作树"
              : thread.project
                ? "项目目录"
                : "Scratch"
        }}</strong>
        · {{ root }}
      </p>
      <div :class="$style.actions">
        <button
          type="button"
          :disabled="loading || !history.length"
          @click="back"
        >
          返回上一步
        </button>
        <button type="button" @click="reset">刷新根目录</button>
      </div>
      <p v-if="loading" role="status">正在读取…</p>
      <p v-if="error" role="alert">{{ error }}</p>
      <template v-if="page">
        <p>
          <bdi>{{ current.path || "/" }}</bdi>
        </p>
        <template v-if="page.directory">
          <ul
            v-if="page.entries.length"
            :class="$style.entries"
            aria-label="目录内容"
          >
            <li v-for="entry in page.entries" :key="entry.name">
              <button
                type="button"
                :disabled="!entry.available"
                @click="enter(entry)"
              >
                <bdi>{{ entry.name }}</bdi
                >{{
                  entry.directory
                    ? "/"
                    : entry.available
                      ? ""
                      : " · 链接或特殊文件，无法预览"
                }}
              </button>
            </li>
          </ul>
          <p v-else>没有可显示的文件</p>
          <p v-if="page.omitted">
            目录过大或存在不支持的名称，仅列出部分条目。
          </p>
        </template>
        <template v-else>
          <p>
            共 {{ page.bytes }} 字节{{
              current.offset !== "0" || page.next
                ? " · 分段预览，起始偏移 " + current.offset + " 字节"
                : ""
            }}
          </p>
          <template v-if="host.capabilities.includes('files.reference')">
            <div
              v-if="chosen && chosen.version !== page.version && page.digest"
              :class="$style.compare"
            >
              <p>
                草稿引用来自{{ chosen.original ? "原目录" : "先前预览" }}，{{
                  chosen.digest === page.digest
                    ? "文件版本已变，内容相同。"
                    : "与当前内容不同。"
                }}
              </p>
              <template
                v-if="
                  chosen.original && !original && chosen.digest !== page.digest
                "
              >
                <button type="button" :disabled="comparing" @click="compare">
                  {{ comparing ? "正在核对…" : "对比原预览" }}
                </button>
                <p v-if="comparisonError" role="alert">{{ comparisonError }}</p>
                <template v-if="comparison"
                  ><p>首处差异在第 {{ comparison.line }} 行，以下为片段</p>
                  <pre>原目录  {{ comparison.original }}</pre>
                  <pre>工作树  {{ comparison.current }}</pre>
                </template>
              </template>
            </div>
            <button
              v-if="page.digest"
              type="button"
              :disabled="
                disabled ||
                chosen?.version === page.version ||
                (!chosen && files.length >= 8)
              "
              @click="reference"
            >
              {{
                chosen?.version === page.version
                  ? "已添加到草稿"
                  : chosen
                    ? "更新草稿引用"
                    : "引用到草稿"
              }}
            </button>
            <p v-else-if="page.text !== null">
              仅支持引用不超过 4 MiB 的 UTF-8 文本文件。
            </p>
          </template>
          <p v-if="page.longLine">含超长行，可横向滚动查看。</p>
          <p v-if="page.text === null">二进制或非 UTF-8 内容，无法预览此段。</p>
          <p v-else-if="!page.text">空文件</p>
          <ReadOnlyText
            v-else
            :key="page.version + current.offset"
            :text="page.text"
          />
        </template>
        <button v-if="page.next" type="button" @click="forward">
          {{ page.directory ? "下一页" : "下一段" }}
        </button>
      </template></template
    >
  </details>
</template>
<style module>
.files {
  margin: 12px 0;
  overflow-wrap: anywhere;
  min-width: 0;
}
.actions {
  display: flex;
  gap: 6px;
  flex-wrap: wrap;
}
.entries {
  list-style: none;
  margin: 10px 0;
  padding: 0;
  max-height: 34vh;
  overflow: auto;
  border: 1px solid var(--border);
  border-radius: 8px;
}
.compare {
  padding: 10px;
  background: #fff8e9;
  border-radius: 8px;
  margin-bottom: 8px;
}
.compare pre {
  font-size: 13px;
  margin: 4px 0;
  white-space: pre-wrap;
}
.files .entries button {
  width: 100%;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  border: none;
  border-radius: 0;
  text-align: left;
  font-family: monospace;
}
.files .entries li + li {
  border-top: 1px solid var(--border);
}
.files > button {
  margin-top: 8px;
}
</style>
