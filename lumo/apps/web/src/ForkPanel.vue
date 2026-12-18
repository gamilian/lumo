<script setup lang="ts">
import { computed, ref, shallowRef, watch, onUnmounted } from "vue";
import {
  RequestFailure,
  type client,
  type ForkPreview,
  type ThreadView,
  type TaskAction,
} from "@lumo/client-runtime";
const props = defineProps<{
  thread: ThreadView;
  threads: ThreadView[];
  anchor: string;
  api: ReturnType<typeof client>;
  disabled: boolean;
  canSend: boolean;
}>();
const emit = defineEmits<{
  cancel: [];
  fork: [action: TaskAction];
  select: [id: string];
  bring: [text: string];
  expired: [];
}>();
const parent = computed(() =>
  props.threads.find((t) => t.id === props.thread.fork?.source),
);
const children = computed(() =>
  props.threads.filter((t) => t.fork?.source === props.thread.id),
);
const last = computed(() => props.thread.runs.at(-1));
const ready = computed(() => props.canSend && !props.disabled);
const question = ref(""),
  quote = ref(""),
  error = ref(""),
  loading = ref(false),
  selected = ref("");
const answers = computed(() =>
  props.thread.runs.filter((r) => r.phase === "completed" && r.output),
);
const plan = shallowRef<ForkPreview>();
let revision = 0;
function clear() {
  revision++;
  plan.value = undefined;
  error.value = "";
  loading.value = false;
}
function cancel() {
  clear();
  emit("cancel");
}
async function preview(anchor: string, side: boolean) {
  clear();
  if (side) emit("cancel");
  const token = revision;
  loading.value = true;
  try {
    const res = await props.api.fork(props.thread.id, anchor, side);
    if (token === revision) plan.value = res;
  } catch (e) {
    if (token !== revision) return;
    if (e instanceof RequestFailure && ["session", "origin"].includes(e.code))
      emit("expired");
    error.value = e instanceof Error ? e.message : "无法读取分叉点";
  } finally {
    if (token === revision) loading.value = false;
  }
}
watch(
  () => props.anchor,
  (id) => {
    if (id) void preview(id, false);
  },
);
watch(() => props.thread.history?.version, cancel);
onUnmounted(clear);
function create() {
  const p = plan.value;
  if (!p || !ready.value || (p.side && !question.value.trim())) return;
  emit("fork", {
    kind: "fork",
    source: p.source,
    anchor: p.anchor,
    preview: p.preview,
    side: p.side,
    prompt: p.side ? question.value : null,
  });
  cancel();
}
watch(selected, (id) => {
  quote.value = answers.value.find((r) => r.id === id)?.output ?? "";
});
</script>
<template>
  <section aria-label="旁路与分叉" :class="$style.panel">
    <template v-if="thread.fork">
      <strong
        >{{ thread.fork.side ? "旁路" : "独立分支" }} · 来源
        {{ thread.fork.source.slice(0, 8) }} · 历史版本
        {{ thread.fork.historyVersion }}</strong
      >
      <small
        >分叉点 {{ thread.fork.anchor }} ·
        {{ new Date(Number(thread.fork.captured)).toLocaleString() }} · 选入
        {{ thread.fork.included.length }} 轮，略过
        {{ thread.fork.omitted }} 轮{{
          thread.fork.partial ? "，含未完成进度" : ""
        }}<template v-if="thread.fork.imports">
          · 导入历史选入 {{ thread.fork.imports.included }} 条消息，略过
          {{ thread.fork.imports.omitted }} 条</template
        ></small
      >
      <button type="button" v-if="parent" @click="emit('select', parent.id)">
        查看来源对话
      </button>
      <p v-if="parent?.history?.version !== thread.fork.historyVersion">
        来源历史已变化或不可用，保留原分叉点，暂停带回。
      </p>
      <details v-else-if="thread.fork.side && answers.length">
        <summary>带回主对话</summary>
        <label
          >选择旁路回答<select v-model="selected" aria-label="选择旁路回答">
            <option value="" disabled>请选择</option>
            <option v-for="r in answers" :key="r.id" :value="r.id">
              {{ r.prompt.slice(0, 60) }}
            </option>
          </select></label
        >
        <template v-if="selected">
          <textarea v-model="quote" aria-label="带回的文字" rows="4" />
          <p>
            追加到当前窗口的主对话草稿。请核对内容和接收方，再决定是否发送。
          </p>
          <button
            type="button"
            :disabled="disabled || !quote.trim()"
            @click="
              emit(
                'bring',
                '[旁路引用 ' +
                  thread.id.slice(0, 8) +
                  ' · ' +
                  selected.slice(0, 8) +
                  ']\n' +
                  quote,
              )
            "
          >
            加入主对话草稿
          </button></template
        >
      </details></template
    >
    <details v-if="children.length">
      <summary>旁路和独立分支（{{ children.length }}）</summary>
      <button
        v-for="c in children"
        type="button"
        :key="c.id"
        @click="emit('select', c.id)"
      >
        {{ c.library?.title }} · {{ c.id.slice(0, 8) }}
      </button>
    </details>
    <template
      v-if="
        last &&
        ['running', 'completed', 'stopped'].includes(last.phase) &&
        !last.context?.manual &&
        !last.repairOnly
      "
    >
      <button
        type="button"
        :disabled="!ready || loading"
        @click="preview(last.id, true)"
      >
        旁路提问
      </button>
    </template>
    <p v-if="error" role="alert">{{ error }}</p>
    <template v-if="plan">
      <strong
        >{{ plan.side ? "旁路提问" : "新建独立分支" }} ·
        {{ plan.anchor.slice(0, 8) }}</strong
      >
      <p>
        使用 {{ thread.instance || (thread.model ? "Codex" : "模拟 Agent") }}
        {{ thread.model }}。{{
          thread.instance
            ? "按实例权限执行，可能修改文件。"
            : thread.model
              ? thread.supervised
                ? "监督执行。"
                : "完全访问，可执行命令和修改文件。"
              : "仅回显输入。"
        }}
      </p>
      <p>
        {{
          thread.repositories.length
            ? "首次运行将准备独立工作树并执行项目初始化。主线未提交文件不会复制。"
            : thread.project
              ? "普通目录与来源对话共用文件。"
              : "使用新的 Scratch 目录。"
        }}
      </p>
      <p>
        <template v-if="plan.imports"
          >导入历史选入 {{ plan.imports.included }} 条消息，略过
          {{ plan.imports.omitted }} 条。</template
        >截至 {{ new Date(Number(plan.captured)).toLocaleString() }}，选入
        {{ plan.included.length }} 轮，略过 {{ plan.omitted }} 轮。{{
          plan.partial ? "当前轮仍在运行，进度不完整。" : ""
        }}仅带入以下可见文字，未发送内容、附件和工具状态不随分支复制。请检查敏感信息。
      </p>
      <pre aria-label="分叉历史">{{ plan.history || "没有可带入的历史" }}</pre>
      <textarea
        v-if="plan.side"
        v-model="question"
        rows="3"
        aria-label="旁路问题"
      />
      <button
        type="button"
        :disabled="!ready || (plan.side && !question.trim())"
        @click="create"
      >
        {{ plan.side ? "创建旁路并提问" : "确认创建独立分支" }}
      </button>
      <button type="button" @click="cancel">取消分叉</button>
    </template>
  </section>
</template>
<style module>
.panel {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 8px;
  overflow-wrap: anywhere;
  margin: 10px 0;
}
.panel select,
.panel textarea {
  max-width: 100%;
  width: 100%;
}
.panel pre {
  white-space: pre-wrap;
  max-height: 14rem;
  overflow: auto;
}
</style>
