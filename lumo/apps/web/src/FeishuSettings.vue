<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, shallowRef } from "vue";
import {
  RequestFailure,
  type client,
  type Hello,
  type FeishuConnection,
  type ReplyReport,
} from "@lumo/client-runtime";
const props = defineProps<{ api: ReturnType<typeof client>; host: Hello }>();
const emit = defineEmits<{ expired: [] }>();
const cards = props.host.capabilities.includes("feishu.cards");
const replies = props.host.capabilities.includes("feishu.reply");
const reports = shallowRef<ReplyReport[]>();
const delivery: Record<string, string> = {
  pending: "待核对原消息",
  sending: "发送中",
  sent: "平台已确认",
  unknown: "发送结果待核实，请检查原聊天，不会自动重发",
  rejected: "平台拒绝了回复",
  blocked: "未能核实原消息或权限，未发送",
  changed: "输入已变化，未发送",
};
const page = shallowRef<FeishuConnection>(),
  busy = ref(false),
  offline = ref(false),
  editing = ref(false),
  checked = ref(false),
  notice = ref(""),
  problem = ref("");
const appId = ref(""),
  tenant = ref(""),
  bot = ref(""),
  draftVersion = ref("");
const status: Record<string, string> = {
  stopped: "已停用",
  connecting: "正在连接",
  connected: "长连接已建立",
  reconnecting: "正在重连",
  failed: "连接失败",
};
const issue: Record<string, string> = {
  credential: "请在主机检查凭据文件的 App ID、格式、所有者和权限。",
  occupied: "本机已有程序占用该应用，请先停用原连接。",
  lock: "无法取得本机应用锁，请核对临时目录和文件权限。",
  component: "请检查组件目录、Node 和适配器能否运行。",
  protocol: "组件协议不匹配，请安装与 Server 配套的组件。",
  timeout: "连接或心跳超时，请检查网络和组件。",
  identity: "机器人标识与应用不符，请核对机器人 Open ID。",
  auth: "飞书未通过应用验证，请核对应用和凭据。",
  unstable:
    "60 秒内连续掉线 4 次，已暂停重连。请检查网络和其他消费者，再手动启动。",
  network: "请检查网络、应用发布状态及长连接配置。",
  storage: "收件保存失败，请检查主机存储和数据库。",
  exit: "无法确认适配器退出，请核查主机进程。",
};
const stale = computed(
  () => editing.value && page.value?.version !== draftVersion.value,
);
const idle = computed(() =>
  ["failed", "stopped"].includes(page.value?.state ?? ""),
);
const valid = computed(
  () =>
    /^cli_[0-9a-fA-F]{16}$/.test(appId.value) &&
    /^[a-zA-Z0-9_-]{1,160}$/.test(tenant.value) &&
    /^ou_[a-zA-Z0-9_-]{1,157}$/.test(bot.value),
);
let timer: ReturnType<typeof setTimeout> | undefined,
  disposed = false,
  loading = false,
  revision = 0;
function report(e: unknown) {
  if (e instanceof RequestFailure && ["session", "origin"].includes(e.code))
    emit("expired");
  problem.value =
    e instanceof RequestFailure ? e.message : "连接状态未知，请刷新核对。";
}
function edit() {
  const p = page.value;
  if (!p) return;
  checked.value = false;
  editing.value = true;
  draftVersion.value = p.version;
  appId.value = p.appId;
  bot.value = p.bot;
  tenant.value = p.tenant;
  notice.value = "";
  problem.value = "";
}
function schedule() {
  clearTimeout(timer);
  if (!disposed) timer = setTimeout(() => void refresh(), 2500);
}
async function refresh(manual = false) {
  if (disposed || busy.value || loading) return;
  const current = revision;
  loading = true;
  if (manual) problem.value = "";
  try {
    const v = await props.api.connection(props.host);
    if (current !== revision || disposed) return;
    if (page.value?.version !== v.version) {
      checked.value = false;
      notice.value = "";
      reports.value = undefined;
    }
    page.value = v;
    offline.value = false;
    if (replies) {
      const rows = await props.api
        .replyReports(props.host, v.version)
        .catch(() => undefined);
      if (!disposed && current === revision) reports.value = rows;
    }
  } catch (e) {
    if (current !== revision || disposed) return;
    checked.value = false;
    offline.value = true;
    report(e);
  } finally {
    loading = false;
    if (current === revision) schedule();
  }
}
async function change(op: "save" | "start" | "stop") {
  const v = page.value;
  if (
    !v ||
    busy.value ||
    offline.value ||
    stale.value ||
    (op === "start" && !checked.value)
  )
    return;
  revision++;
  loading = false;
  busy.value = true;
  clearTimeout(timer);
  problem.value = "";
  notice.value = "";
  try {
    const result = await props.api.changeConnection(
      props.host,
      v,
      op,
      op === "save"
        ? { appId: appId.value, tenant: tenant.value, bot: bot.value }
        : v,
      op === "start" && checked.value,
    );
    editing.value = false;
    notice.value =
      { save: "配置已保存", start: "启动请求已受理", stop: "停用请求已受理" }[
        op
      ] +
      " · 版本 " +
      result.version;
  } catch (e) {
    report(e);
  } finally {
    checked.value = false;
    busy.value = false;
  }
  const msg = notice.value;
  await refresh();
  if (msg) notice.value = msg;
}
onMounted(() => void refresh());
onUnmounted(() => {
  disposed = true;
  revision++;
  clearTimeout(timer);
});
</script>
<template>
  <section :class="$style.panel" aria-label="飞书长连接">
    <div :class="$style.row">
      <h2>飞书长连接</h2>
      <button :disabled="busy" @click="refresh(true)">刷新连接</button>
    </div>
    <p>
      主机 {{ host.serverId }} ·
      普通单聊文本和群内提及机器人的文本保存在主机，所有配对管理员都可查看。<template
        v-if="replies"
        >已开启回信模式。确认带回信的消息后，模拟任务会将回复发送到飞书原聊天，群成员可能看到全文。</template
      ><template v-else-if="host.capabilities.includes('feishu.review')"
        >新消息可在「飞书长连接收件」逐条确认加入模拟队列。不会自动执行或回复。</template
      ><template v-else>仅验证收件。不会回复或启动任务。</template>
    </p>
    <p v-if="problem" role="alert">{{ problem }}</p>
    <p v-if="notice" role="status">{{ notice }}</p>
    <template v-if="page">
      <strong
        >{{ offline ? "主机离线，以下为上次同步结果" : status[page.state] }} ·
        版本 {{ page.version }}</strong
      >
      <p v-if="page.issue" role="alert">
        {{ issue[page.issue] ?? "请检查主机组件。" }}
      </p>
      <p v-if="page.appId">
        应用 {{ page.appId }} · 租户 {{ page.tenant }} · 机器人 {{ page.bot }}
      </p>
      <p v-else>尚未设置应用。凭据由主机私有文件提供。</p>
      <form v-if="editing" @submit.prevent="change('save')">
        <label
          >App ID<input
            v-model.trim="appId"
            placeholder="cli_…"
            :disabled="busy"
            autocomplete="off"
        /></label>
        <label
          >租户标识<input
            v-model.trim="tenant"
            placeholder="tenant_key"
            :disabled="busy"
            autocomplete="off"
        /></label>
        <label
          >机器人 Open ID<input
            v-model.trim="bot"
            placeholder="ou_…"
            :disabled="busy"
            autocomplete="off"
        /></label>
        <p v-if="stale" role="alert">
          另一窗口已修改连接。请保留输入，退出编辑后核对。
        </p>
        <p>只填写标识。保存后保持停用，重新连接时读取主机凭据。</p>
        <div :class="$style.row">
          <button :disabled="busy || offline || !valid || stale || !idle">
            保存飞书配置</button
          ><button type="button" :disabled="busy" @click="editing = false">
            退出编辑
          </button>
        </div>
      </form>
      <template v-else-if="idle">
        <button :disabled="busy || offline" @click="edit">编辑飞书配置</button>
        <template v-if="page.appId">
          <p>
            请使用独立测试应用。多个消费者会分走消息。开启后将访问飞书并在本机保存收到的文本，重启后需重新确认。
          </p>
          <label
            ><input
              type="checkbox"
              v-model="checked"
              :disabled="busy || offline"
            />我已核对应用开放范围，确认没有其他消费者<template v-if="replies"
              >，同意发送真实回信，包括恢复此应用尚未发出的回复</template
            ><template v-if="cards"
              >，并允许原单聊用户、群内原发送者或共享话题参与者通过状态卡停止任务和取消指定等待项</template
            ></label
          >
          <button
            :disabled="busy || offline || !checked"
            @click="change('start')"
          >
            {{
              cards
                ? "启动长连接并启用回信和任务卡"
                : replies
                  ? "启动长连接并启用回信"
                  : "启动长连接"
            }}
          </button>
        </template></template
      >
      <button v-else :disabled="busy || offline" @click="change('stop')">
        停用长连接
      </button>
      <p>
        当前应用和租户累计 {{ page.total }} 条 · 本次连接重连
        {{ page.retries }} 次，重复 {{ page.duplicates }} 条，冲突
        {{ page.conflicts }} 条，忽略 {{ page.ignored }} 条
      </p>
      <details v-if="replies" aria-label="飞书回信记录">
        <summary>回信记录（最近 64 条）</summary>
        <p v-if="!reports">暂时无法确认回信状态，请刷新核对。</p>
        <p v-else-if="!reports.length">暂无回信记录</p>
        <div v-else :class="$style.list">
          <article v-for="r in reports" :key="r.id">
            <strong>{{ delivery[r.state] ?? "请核实回信状态" }}</strong>
            <p>原消息 {{ r.messageId }} · {{ r.chat }} {{ r.topic ?? "" }}</p>
            <p>运行 {{ r.runId }} · 回信编号 {{ r.id }}</p>
            <p v-if="r.remote">平台消息 {{ r.remote }}</p>
          </article>
        </div>
      </details>
      <details v-if="page.recent.length">
        <summary>最近收件（最多 20 条）</summary>
        <div :class="$style.list">
          <article v-for="item in page.recent" :key="item.messageId">
            <p>
              {{ new Date(Number(item.received)).toLocaleString() }} ·
              {{ item.group ? "群聊" : "单聊" }} {{ item.chat }}
              {{ item.topic ?? "" }} · {{ item.actor }} · {{ item.messageId }}
            </p>
            <div :class="$style.body">{{ item.text }}</div>
          </article>
        </div>
      </details></template
    >
  </section>
</template>
<style module>
.panel {
  margin-top: 20px;
  overflow-wrap: anywhere;
}
.row {
  display: flex;
  align-items: center;
  gap: 12px;
  justify-content: space-between;
  flex-wrap: wrap;
}
.panel label input[type="checkbox"] {
  width: auto;
  margin-right: 8px;
}
.panel label input:not([type="checkbox"]) {
  margin-top: 6px;
}
.list {
  max-height: 21rem;
  overflow: auto;
}
.list article {
  padding-block: 8px;
  border-bottom: 1px solid var(--border);
}
.body {
  white-space: pre-wrap;
  unicode-bidi: plaintext;
}
</style>
