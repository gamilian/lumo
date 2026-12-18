<script setup lang="ts">
import { computed, ref, shallowRef, watch, onBeforeUnmount } from "vue";
import {
  RequestFailure,
  type client,
  type Hello,
  type CommitPreview,
  type CommitReceipt,
  type GitChanges,
} from "@lumo/client-runtime";
const props = defineProps<{
  host: Hello;
  api: ReturnType<typeof client>;
  threadId: string;
  repository: string;
  page: GitChanges | undefined;
  expected: string | undefined;
  disabled: boolean;
}>();
const emit = defineEmits<{ expired: []; refresh: []; locked: [boolean] }>();
const message = ref(""),
  error = ref(""),
  busy = ref(false),
  checking = ref(false),
  missing = ref(false),
  closing = ref(false);
const plan = shallowRef<CommitPreview>();
const receipt = shallowRef<CommitReceipt>();
const staged = computed(
  () => props.page?.entries.filter((e) => e.layer === "index") ?? [],
);
const available = computed(
  () =>
    props.page?.branch === props.expected &&
    staged.value.length > 0 &&
    !props.page?.entries.some((e) => e.layer === "conflict"),
);
const storageKey = JSON.stringify([
  "lumo.commit",
  props.host.serverId,
  props.host.epoch,
  props.threadId,
  props.repository,
]);
const pending = ref(sessionStorage.getItem(storageKey) ?? "");
const locked = computed(
  () => busy.value || !!pending.value || receipt.value?.state === "unknown",
);
watch(locked, (value) => emit("locked", value), { immediate: true });
let serial = 0,
  inspection = 0,
  timer: ReturnType<typeof setTimeout> | undefined;
watch([() => props.page?.version, message], () => {
  plan.value = undefined;
  inspection++;
});
onBeforeUnmount(() => {
  serial++;
  inspection++;
  clearTimeout(timer);
});
function problem(e: unknown) {
  if (e instanceof RequestFailure && e.code === "session") emit("expired");
  error.value = e instanceof Error ? e.message : "无法查询提交结果";
}
function apply(r: CommitReceipt) {
  missing.value = false;
  closing.value = false;
  receipt.value = r;
  plan.value = undefined;
  if (r.state === "pending") {
    pending.value = r.requestId;
    timer = setTimeout(() => void read(), 650);
    return;
  }
  const own = pending.value === r.requestId;
  if (own) {
    pending.value = "";
    sessionStorage.removeItem(storageKey);
  }
  if (own && r.state === "committed") {
    if (message.value === r.plan.message) message.value = "";
    emit("refresh");
  }
}
function closed() {
  pending.value = "";
  sessionStorage.removeItem(storageKey);
  missing.value = false;
  closing.value = false;
  plan.value = undefined;
  error.value = "原请求未受理且已关闭，请重新预览并核对暂存区。";
  emit("refresh");
}
async function closeOriginal() {
  const original = pending.value;
  if (!original || !missing.value || busy.value || checking.value) return;
  const id = ++serial;
  checking.value = true;
  closing.value = false;
  missing.value = false;
  error.value = "";
  try {
    const result = await props.api.closeRequest(props.host, original);
    if (id !== serial) return;
    if (result) closed();
    else await read();
  } catch (e) {
    if (id === serial) problem(e);
  } finally {
    if (id === serial) checking.value = false;
  }
}
async function read() {
  const id = ++serial;
  clearTimeout(timer);
  checking.value = true;
  missing.value = false;
  closing.value = false;
  error.value = "";
  try {
    const r = await props.api.readCommit(
      props.host,
      props.threadId,
      props.repository,
      pending.value || undefined,
    );
    if (id === serial && r) apply(r);
  } catch (e) {
    if (id === serial) {
      if (e instanceof RequestFailure && e.code === "closed" && pending.value)
        closed();
      else {
        missing.value =
          e instanceof RequestFailure &&
          e.code === "missing" &&
          !!pending.value &&
          receipt.value?.state !== "pending";
        problem(e);
      }
    }
  } finally {
    if (id === serial) checking.value = false;
  }
}
watch(
  () => !!props.page,
  (visible) => {
    if (visible && !busy.value && !pending.value) void read();
  },
  { immediate: true },
);
if (pending.value) void read();
async function preview() {
  const page = props.page;
  if (!page || locked.value || !available.value) return;
  const id = ++inspection;
  busy.value = true;
  error.value = "";
  try {
    const p = await props.api.previewCommit(
      props.host,
      props.threadId,
      props.repository,
      page.version,
      message.value,
    );
    if (id !== inspection) return;
    if (p.parent !== page.head || p.branch !== props.expected)
      throw new Error("分支或父提交与列表不符，请刷新变更");
    plan.value = p;
  } catch (e) {
    if (id === inspection) problem(e);
  } finally {
    busy.value = false;
  }
}
async function submit() {
  const current = plan.value;
  if (
    !current ||
    locked.value ||
    current.version !== props.page?.version ||
    current.message !== message.value
  )
    return;
  const id = ++serial,
    requestId = crypto.randomUUID();
  clearTimeout(timer);
  busy.value = true;
  checking.value = false;
  error.value = "";
  receipt.value = undefined;
  plan.value = undefined;
  try {
    sessionStorage.setItem(storageKey, requestId);
    pending.value = requestId;
    const r = await props.api.confirmCommit(props.host, current, requestId);
    if (serial === id) apply(r);
  } catch (e) {
    if (id !== serial) return;
    if (
      !pending.value ||
      (e instanceof RequestFailure &&
        [
          "commit",
          "target",
          "workspace",
          "invalid",
          "instance",
          "conflict",
          "session",
          "origin",
          "reused",
          "closed",
        ].includes(e.code))
    ) {
      pending.value = "";
      sessionStorage.removeItem(storageKey);
      problem(e);
    } else await read();
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <div role="region" aria-label="本地提交" :class="$style.box">
    <p
      v-if="receipt"
      :role="
        receipt.state === 'unknown' || receipt.state === 'rejected'
          ? 'alert'
          : 'status'
      "
    >
      最近一次提交 ·
      <strong>{{
        receipt.state === "committed"
          ? "本地提交成功"
          : receipt.state === "rejected"
            ? "提交已停止"
            : receipt.state === "unknown"
              ? "提交待核实"
              : "提交处理中"
      }}</strong>
      · {{ receipt.detail }}<br /><code v-if="receipt.oid || receipt.candidate"
        >{{ receipt.oid ? "提交" : "候选提交" }}
        {{ receipt.oid || receipt.candidate }}</code
      >
    </p>
    <p v-if="error" role="alert">{{ error }}</p>
    <p v-if="pending">
      原请求 · <code>{{ pending }}</code
      >。确认结果前请勿重复提交。
    </p>
    <button
      v-if="pending || receipt?.state === 'unknown' || error"
      type="button"
      :disabled="checking || busy"
      @click="read"
    >
      查询提交回执
    </button>
    <template
      v-if="pending && missing && host.capabilities.includes('requests.close')"
    >
      <button
        type="button"
        :disabled="busy || checking"
        @click="closing = true"
      >
        核实并关闭原请求
      </button>
      <div v-if="closing" :class="$style.review">
        <p>
          原操作 · 本地提交<br />对话 · <bdi>{{ threadId }}</bdi
          ><br />仓库 · <bdi>{{ repository }}</bdi>
        </p>
        <p>
          仅在主机尚未受理时关闭。不会取消已开始的提交，也不会自动重新提交。
        </p>
        <button
          type="button"
          :disabled="busy || checking"
          @click="closeOriginal"
        >
          确认关闭未受理请求
        </button>
        <button type="button" @click="closing = false">返回</button>
      </div>
    </template>
    <template v-if="(available && !locked) || (busy && !pending)">
      <label
        >提交信息<textarea
          v-model="message"
          rows="2"
          placeholder="概括这次修改"
          :disabled="busy"
        />
      </label>
      <button
        v-if="!plan"
        type="button"
        :disabled="disabled || busy || checking || !message.trim()"
        @click="preview"
      >
        预览本地提交
      </button>
      <div v-else :class="$style.review">
        <strong>提交全部 {{ staged.length }} 项已暂存变更</strong>
        <p>
          仓库 · <bdi>{{ repository }}</bdi
          ><br />任务分支 · <bdi>{{ plan.branch }}</bdi
          ><br />父提交 · <code>{{ plan.parent }}</code
          ><br />提交树 · <code>{{ plan.tree }}</code
          ><br />签名 · {{ plan.sign ? "按仓库配置签名" : "未要求签名" }}
        </p>
        <ul>
          <li v-for="e in staged" :key="e.key">
            <code>{{ e.status }}</code>
            <div>
              <bdi v-if="e.previous">{{ e.previous }} → </bdi
              ><bdi>{{ e.path }}</bdi>
            </div>
          </li>
        </ul>
        <p>
          范围包括其他人已暂存的修改，不含未暂存和未跟踪的内容。确认后将运行仓库钩子并更新本地分支，模拟和监督模式也会真实执行。不会推送。
        </p>
        <div :class="$style.actions">
          <button
            type="button"
            :class="$style.confirm"
            :disabled="disabled || busy || checking"
            @click="submit"
          >
            确认本地提交
          </button>
          <button type="button" @click="plan = undefined">取消预览</button>
        </div>
      </div>
    </template>
    <p
      v-else-if="page && page.branch === expected && !staged.length && !locked"
    >
      暂存区为空。
    </p>
  </div>
</template>
<style module>
.box {
  overflow-wrap: anywhere;
  margin-top: 12px;
  min-width: 0;
}
.box textarea {
  display: block;
  width: 100%;
  box-sizing: border-box;
  margin: 6px 0;
}
.box .review li {
  grid-template-columns: 2ch minmax(0, 1fr);
  gap: 10px;
  padding: 8px 0;
  margin: 0;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  font-family: monospace;
}
.box .review ul {
  max-height: 25vh;
  overflow: auto;
  margin: 10px 0;
  border-bottom: 1px solid var(--border);
}
.actions {
  margin-top: 12px;
  display: flex;
  flex-wrap: wrap;
  gap: 12px;
}
.box .actions button.confirm {
  background: var(--accent);
  border-color: var(--accent);
  color: white;
}
.box .actions button.confirm:hover {
  background: #4230b5;
}
</style>
