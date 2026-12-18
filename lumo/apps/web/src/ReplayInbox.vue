<script setup lang="ts">
import ReplayLinks from "./ReplayLinks.vue";
import { computed, ref, shallowRef, watch, onUnmounted } from "vue";
import {
  RequestFailure,
  type Hello,
  type ReplayItem,
  type ReplayInbox,
  type LiveInbox,
  type ReplayReceipt,
  type ThreadView,
  type client,
} from "@lumo/client-runtime";
const props = defineProps<{
  host: Hello;
  api: ReturnType<typeof client>;
  online: boolean;
  threads: ThreadView[];
}>();
const emit = defineEmits<{ expired: []; locate: [string] }>();
const live = props.host.capabilities.includes("feishu.review");
const page = shallowRef<ReplayInbox | LiveInbox>();
const replay = computed(() =>
  page.value && "state" in page.value ? page.value : undefined,
);
const connection = computed(() =>
  page.value && "connectionVersion" in page.value ? page.value : undefined,
);
const result = shallowRef<ReplayReceipt>();
const busy = ref(false),
  error = ref(""),
  warning = ref(false),
  pending = ref("");
const key =
  (live ? "lumo.live.inbox." : "lumo.replay.") +
  props.host.serverId +
  "." +
  props.host.epoch;
try {
  pending.value = sessionStorage.getItem(key) ?? "";
} catch {
  warning.value = true;
}
const selection = shallowRef<{
  item: ReplayItem;
  decision: "enqueue" | "cancel";
}>();
const canLocate = computed(() =>
  props.threads.some((t) => t.id === result.value?.threadId),
);
function remember(id: string) {
  pending.value = id;
  try {
    if (id) sessionStorage.setItem(key, id);
    else sessionStorage.removeItem(key);
  } catch {
    warning.value = true;
  }
}
function report(e: unknown) {
  if (e instanceof RequestFailure && ["session", "origin"].includes(e.code))
    emit("expired");
  error.value =
    e instanceof RequestFailure ? e.message : "未能连接主机，请核实原请求。";
}
let timer: ReturnType<typeof setTimeout> | undefined;
let disposed = false;
onUnmounted(() => {
  disposed = true;
  clearTimeout(timer);
});
const links = ref<{ refresh: () => Promise<void> }>();
const reread = ref(false);
async function restart() {
  if (!props.online || busy.value || !replay.value?.batch) return;
  busy.value = true;
  selection.value = undefined;
  reread.value = false;
  try {
    await props.api.restartReplay(props.host, replay.value.batch);
  } catch (e) {
    page.value = undefined;
    report(e);
    return;
  } finally {
    busy.value = false;
  }
  await refresh();
}
async function refresh() {
  if (!props.online || busy.value) return;
  busy.value = true;
  selection.value = undefined;
  error.value = "";
  try {
    const old = replay.value;
    page.value = await props.api.feishuInbox(props.host);
    if (live || disposed) return;
    reread.value = false;
    clearTimeout(timer);
    if (replay.value?.batch && replay.value.state === "reading")
      timer = setTimeout(refresh, 500);
    else if (old?.batch !== replay.value?.batch || old?.state === "reading")
      void links.value?.refresh();
  } catch (e) {
    page.value = undefined;
    report(e);
  } finally {
    busy.value = false;
  }
}
watch(
  () => props.online,
  (online) => {
    if (online) void refresh();
    else selection.value = undefined;
  },
  { immediate: true },
);
async function poll() {
  const previous = page.value;
  const idle = () =>
    !disposed &&
    props.online &&
    !busy.value &&
    !error.value &&
    !selection.value &&
    !pending.value &&
    previous === page.value;
  try {
    if (!idle()) return;
    const next = await props.api.feishuInbox(props.host);
    if (idle()) page.value = next;
  } catch (e) {
    if (idle()) report(e);
  } finally {
    if (!disposed) timer = setTimeout(poll, 3000);
  }
}
if (live) timer = setTimeout(poll, 3000);
async function review(query = false) {
  if (!props.online || busy.value) return;
  const selected = selection.value;
  if (query ? !pending.value : !selected || !!pending.value) return;
  busy.value = true;
  error.value = "";
  result.value = undefined;
  try {
    if (!query) remember(crypto.randomUUID());
    if (query)
      result.value = await props.api.inboxReceipt(props.host, pending.value);
    else if (selected)
      result.value = await props.api.reviewMessage(
        props.host,
        selected.item,
        selected.decision,
        pending.value,
        connection.value?.connectionVersion,
      );
    remember("");
  } catch (e) {
    if (
      e instanceof RequestFailure &&
      (e.code === "closed" ||
        (!query &&
          [
            "invalid",
            "target",
            "conflict",
            "reused",
            "workspace",
            "instance",
            "session",
            "origin",
          ].includes(e.code)))
    )
      remember("");
    report(e);
    return;
  } finally {
    busy.value = false;
    selection.value = undefined;
  }
  await refresh();
}
async function close() {
  if (!props.online || busy.value || !pending.value) return;
  busy.value = true;
  try {
    const closed = await props.api.closeRequest(props.host, pending.value);
    if (closed) remember("");
    else error.value = "已有回执，请查询原请求。";
  } catch (e) {
    report(e);
    return;
  } finally {
    busy.value = false;
  }
  if (!pending.value) await refresh();
}
</script>
<template>
  <details :class="$style.inbox">
    <summary>
      {{ live ? "飞书长连接收件" : "飞书离线回放" }} · 待核对
      {{ page?.pending ?? "…" }}
    </summary>
    <p>
      原消息的发送时序未经平台验证，请逐条核对来源、正文与当前目标。<template
        v-if="host.capabilities.includes('feishu.reply')"
        >带回信的消息确认入队后，模拟回复将发到飞书原聊天。可在主机设置查看回信记录。</template
      ><template v-else>确认后按模拟队列状态执行，飞书不会收到回复。</template>
    </p>
    <p v-if="connection">
      连接版本 {{ connection.connectionVersion }} ·
      {{
        connection.active ? "可确认入队" : "连接未就绪，暂时只能取消"
      }}。显示当前应用、租户和机器人的收件。
    </p>
    <p v-if="replay">
      {{
        replay.state === "finished"
          ? "回放结束"
          : replay.state === "failed"
            ? "回放中断，请检查组件和事件文件"
            : "正在读取，请稍后刷新"
      }}
      · 新收 {{ replay.stored }} · 重投 {{ replay.duplicates }} · 忽略
      {{ replay.ignored }} · 冲突 {{ replay.conflicts }}
    </p>
    <button :disabled="busy || !online" @click="refresh">刷新收件箱</button>
    <template v-if="replay?.batch && replay.state !== 'reading'">
      <button v-if="!reread" :disabled="busy || !online" @click="reread = true">
        重新读取回放文件
      </button>
      <span v-else
        >将再次启动本机适配器读取原路径。新消息仍需确认。<button
          :disabled="busy || !online"
          @click="restart"
        >
          确认重读</button
        ><button @click="reread = false">返回</button></span
      >
    </template>
    <ReplayLinks
      ref="links"
      v-if="host.capabilities.includes('feishu.links')"
      :host="host"
      :api="api"
      :online="online"
      :threads="threads"
      @expired="emit('expired')"
      @changed="refresh"
    />
    <p v-if="warning" role="alert">
      当前窗口无法保存待查编号，请在刷新前另存。
    </p>
    <p v-if="error" role="alert">{{ error }}</p>
    <div v-if="pending">
      待查编号 {{ pending }}
      <button :disabled="busy || !online" @click="review(true)">
        查询收件回执
      </button>
      <button :disabled="busy || !online" @click="close">关闭未受理编号</button>
    </div>
    <p v-if="result" role="status">
      {{ result.enqueued ? "已确认入队" : "已取消收件" }} ·
      {{ result.id.slice(0, 8) }}
      <button
        v-if="result.enqueued && result.threadId"
        :disabled="!online || !canLocate"
        @click="emit('locate', result.threadId)"
      >
        定位接收对话
      </button>
    </p>
    <p v-if="page && page.pending > page.items.length">
      先显示最早的 {{ page.items.length }} 条，处理后继续加载。
    </p>
    <div :class="$style.list">
      <section
        v-for="item in page?.items"
        :key="item.id"
        :aria-label="'收件 ' + item.messageId"
      >
        <strong
          >{{
            item.topic
              ? "群内共享话题 " + item.topic
              : item.group
                ? "群内个人"
                : "单聊"
          }}
          · {{ item.chat }} · {{ item.actor }}</strong
        >
        <p>
          {{ item.appId }} / {{ item.tenant }} · 消息 {{ item.messageId }} ·
          范围 {{ item.scope.slice(0, 8)
          }}<template v-if="live">
            · 消息时间
            {{ new Date(Number(item.created)).toLocaleString() }}</template
          >
        </p>
        <p :class="$style.body">{{ item.text }}</p>
        <p>
          目标 {{ item.threadId ?? "首次确认时创建独立 Scratch" }} ·
          {{ item.paused ? "保留暂停状态" : "轮到时自动执行" }}
        </p>
        <p v-if="item.card">
          <strong>发送状态卡</strong> ·
          {{
            item.topic ? "共享话题参与者" : "原发送者"
          }}可停止本次任务、查看队列状态并取消该对话的等待项。群卡不显示正文。
        </p>
        <p v-if="item.reply">
          <strong>会向飞书原消息回信</strong> ·
          {{ item.group ? "群内可见" : "单聊可见" }}
        </p>
        <p v-else-if="host.capabilities.includes('feishu.reply')">
          仅本机执行，不回信
        </p>
        <p v-if="item.revoked">
          原单聊关联已失效或对话已回退，保留原文，仅可取消。
        </p>
        <p v-else-if="item.blocked">请先处理同一范围的前序消息。</p>
        <template v-if="selection?.item.id === item.id">
          <button :disabled="busy || !online || !!pending" @click="review()">
            {{
              selection.decision === "cancel"
                ? "确认取消本条"
                : item.card
                  ? "确认入队并发送任务卡和回信"
                  : item.reply
                    ? "确认入队并回信"
                    : "确认原文入队"
            }}
          </button>
          <button :disabled="busy" @click="selection = undefined">返回</button>
        </template>
        <template v-else>
          <button
            :disabled="
              busy ||
              !online ||
              !!pending ||
              item.blocked ||
              (live && !connection?.active)
            "
            @click="selection = { item, decision: 'enqueue' }"
          >
            核对入队
          </button>
          <button
            :disabled="busy || !online || !!pending"
            @click="selection = { item, decision: 'cancel' }"
          >
            取消收件
          </button>
        </template>
      </section>
    </div>
  </details>
</template>
<style module>
.inbox {
  font-size: 14px;
  overflow-wrap: anywhere;
  margin-block: 12px;
}
.list {
  max-height: 26rem;
  overflow: auto;
}
.list section {
  border-top: 1px solid #8885;
  padding: 12px 0;
}
.body {
  white-space: pre-wrap;
  unicode-bidi: plaintext;
}
.inbox button {
  margin: 4px 5px 4px 0;
}
</style>
