<script setup lang="ts">
import FileReferences from "./FileReferences.vue";
import { computed, ref, shallowRef, watch, onUnmounted } from "vue";
import {
  RequestFailure,
  type client,
  type AgentProfile,
  type ProjectFile,
  type Hello,
  type HandoffPreview,
  type ThreadView,
  type QueueOperation,
} from "@lumo/client-runtime";
const props = defineProps<{
  api: ReturnType<typeof client>;
  host: Hello;
  thread: ThreadView;
  profiles: AgentProfile[];
  codex?: string[] | undefined;
  prompt: string;
  disabled: boolean;
  blocked: boolean;
  files: ProjectFile[];
  uploadBlocked: boolean;
  stale: boolean;
}>();
const emit = defineEmits<{
  operate: [op: QueueOperation];
  editing: [on: boolean];
  expired: [];
}>();
const open = ref(false),
  busy = ref(false),
  consent = ref(false),
  fresh = ref(false),
  error = ref("");
const target = ref(""),
  model = ref(""),
  supervised = ref(true);
const preview = shallowRef<HandoffPreview>();
const choices = computed(() => [
  ...props.profiles,
  ...(props.codex?.length
    ? [{ id: "codex", driver: "Codex", models: props.codex }]
    : []),
]);
const models = computed(
  () => choices.value.find((p) => p.id === target.value)?.models ?? [],
);
const current = computed(() => props.thread.instance || "codex");
const queued = computed(
  () => !!props.thread.queue.items.length || !!props.thread.queue.pending,
);
const wrongSkill = computed(() =>
  props.files.some(
    (f) => f.attachment?.skill && f.attachment.skill.instance !== target.value,
  ),
);
const confirmFiles = ref(false);
const incomplete = computed(
  () =>
    (!!props.files.length && !confirmFiles.value) ||
    (!props.prompt.trim() &&
      !props.files.some((f) => f.attachment && !f.attachment.skill)),
);
const unavailable = computed(
  () =>
    props.blocked ||
    props.disabled ||
    queued.value ||
    props.thread.workspaceRestricted ||
    props.stale ||
    props.uploadBlocked ||
    wrongSkill.value,
);
let revision = 0;
function reset() {
  revision++;
  preview.value = undefined;
  consent.value = false;
  confirmFiles.value = false;
  busy.value = false;
  error.value = "";
}
function toggle(value: boolean) {
  reset();
  open.value = value;
  emit("editing", value);
  if (value) {
    target.value = props.thread.history?.needsSession ? current.value : "";
    fresh.value = !!props.thread.history?.needsSession;
  }
}
watch(target, () => {
  const same = target.value === current.value;
  model.value =
    same && props.thread.model && models.value.includes(props.thread.model)
      ? props.thread.model
      : (models.value[0] ?? "");
  supervised.value = same ? props.thread.supervised : true;
  fresh.value = same || !!props.thread.history?.needsSession;
});
watch(
  [
    target,
    model,
    supervised,
    fresh,
    () => props.prompt,
    () => props.thread.version,
    () => props.thread.boundary,
    () => props.thread.queue.version,
    () => props.uploadBlocked,
    () => JSON.stringify(props.files),
  ],
  reset,
  { flush: "sync" },
);
watch(
  () =>
    JSON.stringify([props.thread.instance, props.thread.history?.needsSession]),
  () => toggle(false),
);
onUnmounted(() => {
  revision++;
});
function selection() {
  return {
    ...(target.value === "codex" ? {} : { instance: target.value }),
    model: model.value,
    supervised: target.value === "codex" && supervised.value,
    fresh: fresh.value,
  };
}
async function inspect() {
  reset();
  const ticket = revision;
  busy.value = true;
  try {
    const p = await props.api.handoff({
      threadId: props.thread.id,
      ...selection(),
    });
    if (ticket === revision && p.threadId === props.thread.id)
      preview.value = p;
  } catch (e) {
    if (ticket !== revision) return;
    if (e instanceof RequestFailure && ["session", "origin"].includes(e.code))
      emit("expired");
    error.value = e instanceof Error ? e.message : "无法核对交接范围";
  } finally {
    if (ticket === revision) busy.value = false;
  }
}
function send() {
  const p = preview.value;
  if (
    !p ||
    unavailable.value ||
    incomplete.value ||
    (!p.authorized && !consent.value)
  )
    return;
  emit("operate", {
    kind: "handoff",
    ...selection(),
    fingerprint: p.recipient.fingerprint,
    boot: p.recipient.boot,
    preview: p.preview,
    authorize: consent.value,
    prompt: props.prompt,
    ...(props.files.length
      ? { files: props.files, confirmFiles: confirmFiles.value }
      : {}),
  });
  reset();
}
</script>
<template>
  <section aria-label="上下文交接" :class="$style.panel">
    <details v-if="thread.grants?.length">
      <summary>交接授权（{{ thread.grants.length }}）</summary>
      <p>撤销后，下次交接需要重新确认。已经送达的内容仍保留在目标会话中。</p>
      <div v-for="g in thread.grants" :key="g.instance">
        {{ g.instance }} · {{ g.model }} · {{ g.fingerprint.slice(0, 12) }}
        {{ g.current ? "" : "需重新核对" }}
        <button
          type="button"
          :disabled="disabled"
          @click="
            emit('operate', {
              kind: 'revokeHandoff',
              instance: g.instance,
              version: thread.version,
            })
          "
        >
          撤销 {{ g.instance }} 授权
        </button>
      </div>
    </details>
    <button
      v-if="!open"
      type="button"
      :disabled="disabled || blocked"
      @click="toggle(true)"
    >
      {{ thread.history?.needsSession ? "核对新会话" : "换 Agent 继续" }}
    </button>
    <template v-else>
      <strong>交接当前对话</strong>
      <p>
        保留对话和工作区。当前实例为 {{ current }}。主机 {{ host.serverId }}
      </p>
      <label
        >交接目标<select v-model="target" aria-label="交接目标">
          <option disabled value="">选择目标实例</option>
          <option v-for="p in choices" :key="p.id" :value="p.id">
            {{ p.id }} · {{ p.driver }}
          </option>
        </select></label
      >
      <label v-if="target"
        >目标模型<select v-model="model" aria-label="目标模型">
          <option v-for="m in models" :key="m">{{ m }}</option>
        </select></label
      >
      <label v-if="target === 'codex'"
        >目标权限<select v-model="supervised">
          <option :value="true">监督</option>
          <option :value="false">完全访问</option>
        </select></label
      >
      <p v-else-if="target">目标将按实例配置执行，可能运行命令和修改文件。</p>
      <label v-if="target"
        ><input
          type="checkbox"
          v-model="fresh"
          :disabled="target === current || thread.history?.needsSession"
        />另建原生会话，重新选取历史</label
      >
      <p v-if="queued || blocked">请先处理运行和等待队列。</p>
      <p v-if="uploadBlocked">请先处理未上传的附件。</p>
      <p v-if="target && wrongSkill">技能属于其他实例，请移除或选择原实例。</p>
      <button
        type="button"
        :disabled="busy || unavailable || !models.includes(model)"
        @click="inspect"
      >
        预览交接
      </button>
      <p v-if="error" role="alert">
        {{ error }} 请核对目标设置。无法复用时可选择另建原生会话。
      </p>
      <template v-if="preview">
        <p>
          {{ preview.recipient.label }} ·
          {{ preview.recipient.fingerprint.slice(0, 12) }} ·
          {{ preview.resume ? "恢复原生会话，补充遗漏进展" : "将新建原生会话" }}
        </p>
        <p v-if="preview.recipient.boot">
          未提供稳定账号标识，请在主机核实账号及服务商。重启后需重新确认。
        </p>
        <p>
          <template v-if="preview.imports"
            >导入历史选入 {{ preview.imports.included }} 条消息，略过
            {{ preview.imports.omitted }} 条。工作台</template
          >选入 {{ preview.included.length }} 轮，略过
          {{ preview.omitted }}
          轮。仅传递可见文字，排除含附件或文件引用、疑似凭据、未交付和超出容量的轮次。请检查是否仍含敏感信息。
        </p>
        <pre aria-label="将交接的历史">{{
          preview.history || "无新增历史"
        }}</pre>
        <template v-if="preview.objective"
          ><p>本次还会发送对话目标，请核对是否适合交给该实例。</p>
          <pre>{{ preview.objective }}</pre>
        </template>
        <p>本次请求</p>
        <pre>{{ prompt || "（无文字）" }}</pre>
        <template v-if="files.length"
          ><FileReferences :files="files" /><label
            ><input
              type="checkbox"
              v-model="confirmFiles"
            />确认将以上引用、附件和技能用于本次请求</label
          ></template
        >
        <p v-if="preview.authorized">
          已获授权，切换时自动补充本对话的可见文字。
        </p>
        <label v-else
          ><input
            type="checkbox"
            v-model="consent"
          />同意本次交接，以后切回该接收方时自动交接本对话的可见文字</label
        >
        <button
          type="button"
          :disabled="
            unavailable || incomplete || (!preview.authorized && !consent)
          "
          @click="send"
        >
          交接并发送
        </button>
      </template>
      <button type="button" @click="toggle(false)">取消交接</button>
    </template>
  </section>
</template>
<style module>
.panel {
  display: grid;
  gap: 0.6rem;
  min-width: 0;
  grid-template-columns: minmax(0, 1fr);
  overflow-wrap: anywhere;
  margin: 0.7rem 0;
}
.panel select {
  width: 100%;
  max-width: 100%;
}
.panel pre {
  white-space: pre-wrap;
  overflow: auto;
  max-height: 18rem;
  background: #8881;
  padding: 0.6rem;
  overflow-wrap: anywhere;
}
.panel input[type="checkbox"] {
  width: auto;
  margin-right: 0.4rem;
}
</style>
