<script setup lang="ts">
import { computed, ref, shallowRef, watch, onBeforeUnmount } from "vue";
import {
  RequestFailure,
  type GitChanges,
  type Hello,
  type client,
  type PushPreview,
} from "@lumo/client-runtime";
import { useGitReceipt } from "./useGitReceipt";
const props = defineProps<{
  api: ReturnType<typeof client>;
  host: Hello;
  threadId: string;
  repository: string;
  expected: string | undefined;
  page: GitChanges | undefined;
  opened: boolean;
  disabled: boolean;
}>();
const emit = defineEmits<{ expired: []; refresh: []; locked: [boolean] }>();
const { pending, receipt, read, send, busy, error, missing, locked } =
  useGitReceipt("push", props, emit, props.api.readPush);
const remote = ref("origin"),
  plan = shallowRef<PushPreview>(),
  checking = ref(false);
const available = computed(
  () =>
    !!props.page?.branch &&
    props.page.branch === props.expected &&
    !locked.value,
);
let serial = 0;
watch(
  [
    remote,
    () => props.page?.head,
    () => props.page?.branch,
    () => props.host.bootId,
    () => props.opened,
  ],
  () => {
    serial++;
    plan.value = undefined;
    checking.value = false;
  },
);
onBeforeUnmount(() => {
  serial++;
});
async function preview() {
  const id = ++serial;
  checking.value = true;
  error.value = "";
  try {
    const p = await props.api.previewPush(
      props.host,
      props.threadId,
      props.repository,
      remote.value,
    );
    if (id !== serial) return;
    if (p.head !== props.page?.head || p.branch !== props.expected)
      throw new Error("任务分支或提交已变化，请刷新变更");
    plan.value = p;
  } catch (e) {
    if (id !== serial) return;
    if (e instanceof RequestFailure && e.code === "session") emit("expired");
    error.value = e instanceof Error ? e.message : "无法预览推送";
  } finally {
    if (id === serial) checking.value = false;
  }
}
async function confirm() {
  const p = plan.value;
  if (
    !p ||
    !available.value ||
    props.disabled ||
    busy.value ||
    p.remote !== remote.value ||
    p.head !== props.page?.head
  )
    return;
  plan.value = undefined;
  await send((id) => props.api.confirmPush(props.host, p, id));
}
</script>
<template>
  <section aria-label="推送任务分支" :class="$style.box">
    <strong>推送任务分支</strong>
    <p
      v-if="receipt"
      :role="
        ['unknown', 'rejected'].includes(receipt.state) ? 'alert' : 'status'
      "
    >
      最近一次推送 · <strong>{{ receipt.detail }}</strong
      ><br /><bdi>{{ receipt.plan.remote }} · {{ receipt.plan.endpoint }}</bdi
      ><br /><code
        >{{ receipt.plan.head }} → refs/heads/{{ receipt.plan.branch }}</code
      >
    </p>
    <p v-if="error" role="alert">{{ error }}</p>
    <template v-if="pending"
      ><p>
        正在核实原推送请求 <code>{{ pending }}</code
        >，请勿重复操作。
      </p>
      <button type="button" :disabled="busy" @click="read()">
        查询推送结果</button
      ><button
        v-if="missing"
        type="button"
        :disabled="busy"
        @click="read(true)"
      >
        仅在未受理时关闭原推送请求
      </button></template
    >
    <template v-else-if="available">
      <label
        >远端名称<input v-model="remote" :disabled="busy" maxlength="128"
      /></label>
      <button
        v-if="!plan"
        type="button"
        :disabled="disabled || busy || checking || !remote.trim()"
        @click="preview"
      >
        预览推送
      </button>
      <template v-else
        ><p>
          来源仓库 · <bdi>{{ plan.repository }}</bdi
          ><br />源提交 · <code>{{ plan.head }}</code
          ><br />推送地址 · <bdi>{{ plan.endpoint }}</bdi
          ><br />目标 · <code>refs/heads/{{ plan.branch }}</code>
        </p>
        <p>
          确认将运行推送钩子，并把该提交及其历史发送到远端。模拟模式也会真实推送。未提交的修改留在本地。
        </p>
        <button type="button" :disabled="disabled || busy" @click="confirm">
          确认推送</button
        ><button type="button" @click="plan = undefined">
          取消推送预览
        </button></template
      >
    </template>
  </section>
</template>
<style module>
.box {
  margin: 14px 0;
  padding-top: 12px;
  border-top: 1px solid var(--border);
  overflow-wrap: anywhere;
}
.box label {
  display: block;
  margin: 10px 0;
}
.box input {
  max-width: 100%;
  box-sizing: border-box;
}
.box button {
  margin: 4px 10px 4px 0;
}
</style>
