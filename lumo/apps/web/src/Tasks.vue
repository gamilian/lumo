<script setup lang="ts">
import { defineAsyncComponent } from "vue";
const TerminalPanel = defineAsyncComponent(() => import("./TerminalPanel.vue"));
import ThreadModel from "./ThreadModel.vue";
import GoalPanel from "./GoalPanel.vue";
import NativeTranscript from "./NativeTranscript.vue";
import NativeHistoryPanel from "./NativeHistoryPanel.vue";
import SkillPicker from "./SkillPicker.vue";
import AttachmentPicker from "./AttachmentPicker.vue";
import { previewKey } from "./AttachmentPreview.vue";
import { provide } from "vue";
import { useCodexDefaults } from "./useCodexDefaults";
const ReplayInbox = defineAsyncComponent(() => import("./ReplayInbox.vue"));
import ForkPanel from "./ForkPanel.vue";
import HandoffPanel from "./HandoffPanel.vue";
import ThreadLibrary from "./ThreadLibrary.vue";
import TaskInbox from "./TaskInbox.vue";
import Worktrees from "./Worktrees.vue";
import ProjectSetup from "./ProjectSetup.vue";
import WorkspaceFiles from "./WorkspaceFiles.vue";
import GitChanges from "./GitChanges.vue";
import FileReferences from "./FileReferences.vue";
import TaskQueue from "./TaskQueue.vue";
import RoundChanges from "./RoundChanges.vue";
import RunTools from "./RunTools.vue";
import DecisionPanel from "./DecisionPanel.vue";
import {
  computed,
  nextTick,
  watch,
  onMounted,
  onUnmounted,
  ref,
  shallowRef,
  reactive,
} from "vue";
import {
  watchBoard,
  reminders,
  type Reminder,
  isTaskCommand,
  isTaskReceipt,
  isProjectFile,
  RequestFailure,
  type Hello,
  type Settings,
  type Board,
  type TaskAction,
  type QueueOperation,
  type ProjectFile,
  type ItemRef,
  type TaskReceipt,
  type RecipientView,
  type AgentProfile,
  type RunPhase,
  type client,
} from "@lumo/client-runtime";
const props = defineProps<{
  host: Hello;
  api: ReturnType<typeof client>;
  settings: Settings;
}>();
const emit = defineEmits<{ expired: [] }>();
const online = ref(false),
  selected = ref(""),
  project = ref("");
const hasCodex = props.host.capabilities.includes("tasks.codex");
const multi = props.host.capabilities.includes("tasks.instances");
const codex = hasCodex || multi;
const registryError = ref(false);
const catalogs = reactive(
  new Map<string, import("@lumo/client-runtime").DiscoveredModel[]>(),
);
const probing = reactive(new Set<string>());
const probeErrors = reactive(new Map<string, string>());
const modelChoices = reactive(new Map<string, string>());
const instances = ref<AgentProfile[]>([]);
const selectedInstance = ref<string | null>(null);
const activeProfile = computed(() =>
  instances.value.find((v) => v.id === selectedInstance.value),
);
const discovered = computed(() => catalogs.get(selectedInstance.value ?? ""));
const checkingModels = computed(() =>
  probing.has(selectedInstance.value ?? ""),
);
async function queryModels() {
  const profile = activeProfile.value;
  if (!profile || checkingModels.value || !online.value) return;
  const { id, models } = profile;
  probing.add(id);
  probeErrors.delete(id);
  try {
    const found = await props.api.agentModels(props.host, id);
    catalogs.set(
      id,
      found.filter((m) => models.includes(m.id)),
    );
  } catch (e) {
    if (e instanceof RequestFailure && ["session", "origin"].includes(e.code))
      emit("expired");
    probeErrors.set(id, "模型查询失败，请核对实例配置后重试。已保留上次列表。");
  } finally {
    probing.delete(id);
  }
}
const {
  chosen,
  supervised,
  supported: defaultsSupported,
  loaded: defaultsLoaded,
  busy: defaultsBusy,
  notice: defaultsNotice,
  queueDefault,
  scope: defaultsScope,
  load: loadDefaults,
  save: saveDefaults,
  effective,
} = useCodexDefaults(props.api, props.host, project, () => emit("expired"));
const instance = computed(() =>
  selectedInstance.value
    ? {
        models:
          discovered.value?.map((m) => m.id) ??
          activeProfile.value?.models ??
          [],
        defaultModel: activeProfile.value?.models[0],
      }
    : props.settings.instance,
);
const model = computed(
  () =>
    (selectedInstance.value
      ? modelChoices.get(selectedInstance.value)
      : chosen.value) ||
    instance.value?.defaultModel ||
    instance.value?.models[0] ||
    "",
);
const localReady = computed(() => hasCodex && props.settings.codex === "ready");
const newReady = computed(
  () =>
    !codex ||
    (selectedInstance.value
      ? !!activeProfile.value && !checkingModels.value
      : localReady.value),
);
const ready = computed(
  () =>
    !codex ||
    (thread.value?.instance
      ? instances.value.some((p) => p.id === thread.value?.instance)
      : localReady.value),
);
function chooseModel(value: string) {
  if (selectedInstance.value) modelChoices.set(selectedInstance.value, value);
  else chosen.value = value;
}
async function loadProfiles() {
  registryError.value = false;
  try {
    const { items } = await props.api.agents();
    instances.value = items;
    if (!hasCodex && !selectedInstance.value)
      selectedInstance.value = items[0]?.id ?? null;
  } catch (error) {
    if (
      error instanceof RequestFailure &&
      ["session", "origin"].includes(error.code)
    )
      emit("expired");
    registryError.value = true;
  }
}
const board = shallowRef<Board>();
const threads = computed(
  () => board.value?.threads.filter((t) => (t.model !== null) === codex) ?? [],
);
const base = ref(""),
  share = ref(""),
  sharingConfirmed = ref(false);
const roots = ref<string[]>([]),
  included = ref<string[]>([]),
  scanning = ref(false),
  scanError = ref("");
const invalidScope = computed(
  () =>
    scanning.value ||
    !!scanError.value ||
    (roots.value.length > 1 && !included.value.length),
);
const candidates = computed(() =>
  threads.value.filter(
    (t) =>
      !t.workspaceRestricted &&
      t.project === project.value &&
      t.repositories.length &&
      t.repositories.length === included.value.length &&
      t.repositories.every((r) => r.ready && included.value.includes(r.source)),
  ),
);
const shared = computed(() =>
  candidates.value.find((t) => t.id === share.value),
);
function resetGit() {
  base.value = "";
  share.value = "";
  sharingConfirmed.value = false;
}
watch(included, () => {
  share.value = "";
  sharingConfirmed.value = false;
});
watch(project, async (path, _, onCleanup) => {
  resetGit();
  roots.value = [];
  included.value = [];
  scanError.value = "";
  scanning.value = !!path;
  if (!path) return;
  let stale = false;
  onCleanup(() => {
    stale = true;
  });
  try {
    const { paths } = await props.api.repositories(path);
    if (!stale) {
      roots.value = paths;
      included.value = paths.length === 1 ? paths : [];
    }
  } catch (e) {
    if (!stale)
      scanError.value = e instanceof Error ? e.message : "无法核实仓库范围";
  } finally {
    if (!stale) scanning.value = false;
  }
});
watch(share, () => {
  sharingConfirmed.value = false;
});
const invalidShare = computed(
  () => !!share.value && (!shared.value || !sharingConfirmed.value),
);
function create() {
  const path = project.value || null;
  if (
    invalidScope.value ||
    invalidShare.value ||
    !newReady.value ||
    (codex && !instance.value?.models.includes(model.value)) ||
    (!selectedInstance.value && !defaultsLoaded.value) ||
    defaultsBusy.value
  )
    return;
  if (path && included.value.length) {
    void issue({
      kind: "createGit",
      ...(selectedInstance.value ? { instance: selectedInstance.value } : {}),
      project: path,
      model: codex ? model.value : null,
      supervised: !selectedInstance.value && supervised.value,
      base: share.value ? null : base.value.trim() || null,
      repositories: [...included.value],
      share: share.value || null,
    });
    return;
  }
  void issue(
    codex
      ? {
          kind: "createCodex",
          ...(selectedInstance.value
            ? { instance: selectedInstance.value }
            : {}),
          model: model.value,
          supervised: !selectedInstance.value && supervised.value,
          project: path,
        }
      : { kind: "create", project: path },
  );
}
// Only loaded inside the authenticated, single-administrator workbench.
const key = JSON.stringify([
  "lumo.tasks",
  codex ? "codex" : "demo",
  props.host.serverId,
  props.host.epoch,
]);
type Attempt = {
  goalVersion?: string;
  id: string;
  action: TaskAction;
  revision: number;
};
type Local = {
  drafts: Record<string, string>;
  references: Record<string, ProjectFile[]>;
  problems: Record<string, { name: string; reason: string }[]>;
  revisions: Record<string, number>;
  targets: Record<string, string | undefined>;
  draftQueue?: Record<string, boolean>;
  draftScopes?: Record<string, string>;
  unresolved: Record<string, Attempt>;
  recovered: Record<string, TaskReceipt[]>;
  selected: string;
};
const threadScope = (action: TaskAction) =>
  "threadId" in action ? action.threadId : "create";
const stopScope = (thread: string, run: string, target: string) =>
  JSON.stringify(["stop", thread, run, target]);
const decisionScope = (
  thread: string,
  run: string,
  target: string,
  key: string,
) => JSON.stringify(["decision", thread, run, target, key]);
function scope(action: TaskAction) {
  switch (action.kind) {
    case "stop":
      return stopScope(action.threadId, action.runId, action.target);
    case "approve":
    case "answer":
      return decisionScope(
        action.threadId,
        action.runId,
        action.target,
        action.key,
      );
    default:
      return threadScope(action);
  }
}
function loadLocal(): Partial<Local> {
  try {
    const value = JSON.parse(
      sessionStorage.getItem(key) ?? "null",
    ) as Local | null;
    if (!value) return {};
    for (const [s, a] of Object.entries(value.unresolved)) {
      const { serverId, epoch, bootId } = props.host;
      if (
        !isTaskCommand({
          serverId,
          epoch,
          bootId,
          requestId: a.id,
          goalVersion: a.goalVersion,
          action: a.action,
        }) ||
        scope(a.action) !== s
      )
        return {};
    }
    if (
      !Object.entries(value.recovered).every(([id, rows]) =>
        rows.every((r) => isTaskReceipt(r) && r.threadId === id),
      )
    )
      return {};
    const problems: Local["problems"] = {};
    for (const [id, rows] of Object.entries(value.problems ?? {})) {
      if (
        Array.isArray(rows) &&
        rows.every(
          (row) =>
            typeof row?.name === "string" && typeof row.reason === "string",
        )
      )
        problems[id] = rows;
      else problems[id] = [{ name: "", reason: "附件状态异常，请核对草稿" }];
    }
    const refs: Local["references"] = {};
    for (const [id, rows] of Object.entries(value.references ?? {})) {
      const valid = Array.isArray(rows) ? rows.filter(isProjectFile) : [];
      refs[id] = valid;
      if (!Array.isArray(rows) || valid.length !== rows.length)
        (problems[id] ??= []).push({
          name: "",
          reason: "部分引用无法恢复，请重新选择",
        });
    }
    return { ...value, problems, references: refs };
  } catch {
    return {};
  }
}
const local = loadLocal();
selected.value = local.selected ?? "";
const drafts = reactive<Record<string, string>>(local.drafts ?? {});
const references = reactive<Record<string, ProjectFile[]>>(
  local.references ?? {},
);
const files = computed(() => references[selected.value] ?? []);
const terminalOpen = ref(false);
watch(selected, () => {
  terminalOpen.value = false;
});
const supportsUploads = props.host.capabilities.includes("attachments");
const problems = reactive<Local["problems"]>(local.problems ?? {});
const uploadBlocked = computed(() => !!problems[selected.value]?.length);
provide(previewKey, async (file) => {
  try {
    return await props.api.previewAttachment(props.host, selected.value, file);
  } catch (e) {
    if (e instanceof RequestFailure && ["session", "origin"].includes(e.code))
      emit("expired");
    throw e;
  }
});
const hasInput = computed(
  () =>
    !uploadBlocked.value &&
    (!!drafts[selected.value]?.trim() ||
      files.value.some((f) => f.attachment && !f.attachment.skill)),
);
const revisions = reactive<Record<string, number>>(local.revisions ?? {});
const draftScopes = reactive<Record<string, string>>(local.draftScopes ?? {});
function scopeKey(s: NonNullable<TaskReceipt["draftScope"]>) {
  return JSON.stringify([
    s.instance,
    s.model,
    s.history,
    ...(s.goal === "0" ? [] : [s.goal]),
  ]);
}
function draftScope(id: string) {
  const t = threads.value.find((t) => t.id === id);
  return scopeKey({
    instance: t?.instance ?? null,
    model: t?.model ?? null,
    history: t?.history?.version ?? "0",
    goal: t?.goal?.version ?? "0",
  });
}
const staleDraft = computed(
  () =>
    !!thread.value &&
    !!(drafts[selected.value] || files.value.length) &&
    !!draftScopes[selected.value] &&
    draftScopes[selected.value] !== draftScope(selected.value),
);
function changed(id: string) {
  if (!drafts[id] && !references[id]?.length) delete draftScopes[id];
  else draftScopes[id] ??= draftScope(id);
  revisions[id] = (revisions[id] ?? 0) + 1;
}
function setFiles(list: ProjectFile[]) {
  const id = selected.value;
  references[id] = list;
  changed(id);
}
function addFile(file: ProjectFile) {
  const next = files.value.filter(
    (f) =>
      !!f.attachment ||
      f.path !== file.path ||
      f.repository !== file.repository ||
      f.diff?.key !== file.diff?.key ||
      f.diff?.old !== file.diff?.old ||
      f.diff?.start !== file.diff?.start ||
      f.diff?.end !== file.diff?.end,
  );
  if (next.length < 8) setFiles([...next, file]);
}
function attached() {
  return files.value.length ? { files: [...files.value] } : {};
}
const thread = computed(() =>
  threads.value.find((t) => t.id === selected.value),
);
const currentProfile = computed(() =>
  instances.value.find((p) => p.id === thread.value?.instance),
);
const nextModels = computed(() =>
  thread.value?.instance
    ? (catalogs.get(thread.value.instance)?.map((m) => m.id) ??
      currentProfile.value?.models ??
      [])
    : (props.settings.instance?.models ?? []),
);
const last = computed(() => thread.value?.runs.at(-1));
async function locate(item: Reminder) {
  if (!online.value || !reminders(threads.value).some((n) => n.id === item.id))
    return;
  selected.value = item.threadId;
  await nextTick();
  if (
    selected.value !== item.threadId ||
    !thread.value?.runs.some(
      (r) => r.id === item.runId && r.target === item.target,
    )
  )
    return;
  const row = document.getElementById("run-" + item.runId);
  row?.focus({ preventScroll: true });
  row?.scrollIntoView({ block: "center" });
}
const guard = props.host.capabilities.includes("codex.recipient");
const recipient = shallowRef<RecipientView>();
const recipientError = ref("");
const examining = ref(false);
const reviewed = ref(false);
const matchesRecipient = computed(
  () =>
    !!recipient.value &&
    (!thread.value?.recipient ||
      thread.value.recipient === recipient.value.fingerprint ||
      thread.value.recipient === recipient.value.fingerprint.split(":")[1]),
);
const canDeliver = computed(
  () =>
    !thread.value?.history?.needsSession &&
    !staleDraft.value &&
    (!guard || (matchesRecipient.value && !!thread.value?.confirmed)),
);
let inspection = 0;
async function inspectRecipient() {
  const token = ++inspection;
  recipient.value = undefined;
  reviewed.value = false;
  examining.value = true;
  recipientError.value = "";
  try {
    const r = await props.api.recipient(thread.value?.instance ?? undefined);
    if (token === inspection) recipient.value = r;
  } catch (e) {
    if (token !== inspection) return;
    if (e instanceof RequestFailure && e.code === "session") emit("expired");
    recipientError.value = "无法核对接收方，请检查原实例、登录和主机配置。";
  } finally {
    if (token === inspection) examining.value = false;
  }
}
watch(
  () => [thread.value?.id, thread.value?.instance] as const,
  ([id, instance], prev) => {
    if (id && guard && (prev?.[0] !== id || prev?.[1] !== instance))
      void inspectRecipient();
  },
);
watch(
  () =>
    [
      thread.value?.id,
      thread.value?.version,
      thread.value?.queue.version,
      thread.value?.boundary,
    ] as const,
  (next, old) => {
    if (next.some((v, i) => v !== old[i])) reviewed.value = false;
  },
);
function settleThread() {
  const t = thread.value;
  if (!t?.settlement || t.settlement.blocked || t.settlement.settledAt) return;
  operate({
    kind: "settle",
    version: t.version,
    queueVersion: t.queue.version,
    revision: t.settlement.revision,
  });
}
function confirmRecipient() {
  const t = thread.value,
    r = recipient.value;
  if (!t || !r || !reviewed.value || !matchesRecipient.value || t.confirmed)
    return;
  reviewed.value = false;
  operate({
    kind: "confirmRecipient",
    version: t.version,
    queueVersion: t.queue.version,
    fingerprint: r.fingerprint,
    boot: r.boot,
  });
}
// A draft begun while idle is independent, even when another window starts a turn.
const draftTargets = reactive<Record<string, string | undefined>>(
  local.targets ?? {},
);
const draftQueue = reactive<Record<string, boolean>>(local.draftQueue ?? {});
const composer = computed({
  get: () => drafts[selected.value] ?? "",
  set: (value: string) => {
    const id = selected.value;
    if (!drafts[id]?.trim() && value.trim()) {
      draftTargets[id] = last.value?.steerable ? last.value.target : undefined;
      draftQueue[id] = preferQueue.value;
    }
    if (!value.trim()) delete draftQueue[id];
    drafts[id] = value;
    changed(id);
  },
});
const labels: Record<RunPhase, string> = {
  preparing: "准备中",
  prepared: "基准已固定，尚未发送",
  claimed: "已领取",
  marked: "派发中",
  running: "运行中",
  stopping: "正在停止",
  stopped: "已停止",
  completed: "已完成",
  failed: "执行失败",
  interrupted: "中断，未派发",
  unknown: "结果待核实，当前对话已暂停",
};
const stoppable = computed(
  () =>
    last.value &&
    !last.value.terminal &&
    ["preparing", "claimed", "marked", "running"].includes(last.value.phase),
);
const uncertainSteer = computed(() =>
  last.value?.steers.some((s) => s.status === "Unknown"),
);
const blocked = computed(
  () =>
    (!!last.value &&
      ["preparing", "claimed", "marked", "running"].includes(
        last.value.phase,
      )) ||
    last.value?.phase === "stopping" ||
    last.value?.phase === "unknown",
);
const setupBlocked = computed(
  () =>
    !canDeliver.value ||
    !!thread.value?.workspaceRestricted ||
    !!thread.value?.repositories.some(
      (r) => r.setup && !["Ready", "Skipped"].includes(r.setup.state),
    ),
);
const savedEdit = shallowRef<ItemRef>();
const unresolved = reactive<Record<string, Attempt>>(local.unresolved ?? {});
const recovered = reactive<Record<string, TaskReceipt[]>>(
  local.recovered ?? {},
);
const inflight = reactive<Record<string, boolean>>({});
const errors = reactive<Record<string, string>>({});
const errorThreads = reactive<Record<string, string>>({});
const storageWarning = ref(false);
const missing = reactive<Record<string, boolean>>({});
const closing = ref("");
const busy = computed(() => !!inflight[selected.value]);
const disabled = computed(
  () => busy.value || !online.value || !!unresolved[selected.value],
);
// A successful take removes the server-side draft. Keep an independent pointer
// per request until the result is accounted for, even across tab closure.
const takePrefix = key + ":take:";
const previousTakes = reactive<Record<string, Attempt>>({});
function rememberTake(attempt: Attempt) {
  const { action, id } = attempt;
  if (
    action.kind !== "control" ||
    !["take", "rewind"].includes(action.operation.kind)
  )
    return true;
  try {
    localStorage.setItem(takePrefix + id, JSON.stringify(action));
    return true;
  } catch {
    return false;
  }
}
function loadTakes() {
  for (const name of Object.keys(localStorage)) {
    if (!name.startsWith(takePrefix)) continue;
    const id = name.slice(takePrefix.length);
    try {
      const { serverId, epoch, bootId } = props.host;
      const command: unknown = {
        serverId,
        epoch,
        bootId,
        requestId: id,
        action: JSON.parse(localStorage.getItem(name) ?? "null"),
      };
      if (
        !isTaskCommand(command) ||
        command.action.kind !== "control" ||
        !["take", "rewind"].includes(command.action.operation.kind)
      )
        continue;
      const action = command.action;
      if (
        unresolved[scope(action)]?.id === id ||
        recovered[action.threadId]?.some((row) => row.requestId === id)
      )
        continue;
      previousTakes[id] = { id, action, revision: -1 };
    } catch {
      continue;
    }
  }
}
function forgetTake(id: string) {
  delete previousTakes[id];
  try {
    localStorage.removeItem(takePrefix + id);
  } catch {
    storageWarning.value = true;
  }
}
loadTakes();
const visiblePending = computed(() =>
  [...Object.values(unresolved), ...Object.values(previousTakes)].filter((a) =>
    ["create", selected.value].includes(threadScope(a.action)),
  ),
);
const visibleErrors = computed(() =>
  Object.entries(errors)
    .filter(
      ([s, message]) =>
        message &&
        (s === "create" ||
          s === selected.value ||
          errorThreads[s] === selected.value),
    )
    .map(([, message]) => message),
);
const stopDisabled = computed(
  () =>
    !online.value ||
    !!(
      last.value &&
      unresolved[stopScope(selected.value, last.value.id, last.value.target)]
    ),
);
function decisionDisabled(key: string) {
  const run = last.value;
  return (
    !online.value ||
    !!(
      run && unresolved[decisionScope(selected.value, run.id, run.target, key)]
    )
  );
}
function persistLocal() {
  try {
    sessionStorage.setItem(
      key,
      JSON.stringify({
        drafts,
        references,
        problems,
        revisions,
        draftScopes,
        targets: draftTargets,
        draftQueue,
        unresolved,
        recovered,
        selected: selected.value,
      } satisfies Local),
    );
  } catch {
    storageWarning.value = true;
    return false;
  }
  storageWarning.value = false;
  return true;
}
watch(
  [
    drafts,
    references,
    problems,
    revisions,
    draftTargets,
    draftScopes,
    draftQueue,
    unresolved,
    recovered,
    selected,
  ],
  () => {
    persistLocal();
  },
  { deep: true },
);
function restore(id: string, receipt: TaskReceipt) {
  if (drafts[id] || references[id]?.length || receipt.draft == null) return;
  drafts[id] = receipt.draft;
  references[id] = receipt.files ?? [];
  if (receipt.draftScope) draftScopes[id] = scopeKey(receipt.draftScope);
  delete draftTargets[id];
  changed(id);
  recovered[id] = (recovered[id] ?? []).filter(
    (r) => r.requestId !== receipt.requestId,
  );
  if (persistLocal()) forgetTake(receipt.requestId);
}
let close: (() => void) | undefined;
onMounted(() => {
  if (multi) void loadProfiles();
  close = watchBoard(
    props.host,
    props.api.connect,
    (s) => {
      board.value = s;
      online.value = true;
      if (!selected.value)
        selected.value =
          threads.value.find((t) => t.library?.pinned && !t.library.archived)
            ?.id ??
          threads.value.find((t) => !t.library?.archived)?.id ??
          "";
    },
    () => (online.value = false),
    () => emit("expired"),
    {
      baseUrl: location.href,
      socket: (url) => new WebSocket(url),
      onOffline: (handler) => {
        window.addEventListener("offline", handler);
        return () => window.removeEventListener("offline", handler);
      },
    },
  );
});
let alive = true;
onUnmounted(() => {
  alive = false;
  close?.();
});
function accepted(
  receipt: TaskReceipt,
  action: TaskAction,
  revision: number,
  direct: boolean,
) {
  if ("threadId" in action && action.threadId !== receipt.threadId)
    throw new RequestFailure("unknown", "回执与原对话不匹配，请核实原请求");
  if (scope(action) === "create" && direct) {
    selected.value = receipt.threadId;
    if (action.kind !== "fork" && action.kind !== "importHistory") resetGit();
  }
  const sameDraft = revision === (revisions[receipt.threadId] ?? 0);
  if (
    sameDraft &&
    (action.kind === "send" ||
      (action.kind === "control" &&
        ["enqueue", "steer", "stopAndSend", "handoff"].includes(
          action.operation.kind,
        )))
  ) {
    drafts[receipt.threadId] = "";
    delete draftQueue[receipt.threadId];
    if (action.kind !== "send" || action.prompt.trim() !== "/compact")
      references[receipt.threadId] = [];
    changed(receipt.threadId);
  }
  if (action.kind === "control") {
    const op = action.operation;
    if (op.kind === "edit" && selected.value === action.threadId)
      savedEdit.value = op.item;
    if (["take", "rewind"].includes(op.kind) && receipt.draft != null) {
      const id = action.threadId;
      if (
        !problems[id]?.length &&
        (revision === -1 || sameDraft) &&
        !drafts[id] &&
        !references[id]?.length
      )
        restore(id, receipt);
      else (recovered[id] ??= []).push(receipt);
    }
  }
}
async function issue(
  action?: TaskAction,
  original?: Attempt,
  closeOriginal = false,
) {
  if (!online.value) return;
  const initialSelection = selected.value;
  const attempt = action
    ? {
        id: crypto.randomUUID(),
        action,
        revision: revisions[threadScope(action)] ?? 0,
        goalVersion:
          action.kind === "send" ||
          (action.kind === "control" &&
            ["enqueue", "steer", "stopAndSend", "handoff"].includes(
              action.operation.kind,
            ))
            ? threads.value.find((t) => t.id === threadScope(action))?.goal
                ?.version
            : undefined,
      }
    : original;
  if (!attempt) return;
  const key = scope(attempt.action);
  if (inflight[key] || (action && unresolved[key])) return;
  errorThreads[key] = threadScope(attempt.action);
  errors[key] = "";
  missing[attempt.id] = false;
  closing.value = "";
  inflight[key] = true;
  if (action) unresolved[key] = attempt;
  if (
    action &&
    (!persistLocal() || !rememberTake(attempt)) &&
    action.kind !== "stop"
  ) {
    delete unresolved[key];
    delete inflight[key];
    errors[key] = "浏览器无法保存原请求，未发送。请检查标签页存储。";
    return;
  }
  function accountedFor() {
    if (unresolved[key]?.id === attempt?.id) delete unresolved[key];
    if (
      attempt &&
      attempt.action.kind === "control" &&
      ["take", "rewind"].includes(attempt.action.operation.kind)
    ) {
      delete previousTakes[attempt.id];
      if (
        persistLocal() &&
        !recovered[attempt.action.threadId]?.some(
          (row) => row.requestId === attempt.id,
        )
      )
        forgetTake(attempt.id);
    }
  }
  try {
    if (
      closeOriginal &&
      (await props.api.closeRequest(props.host, attempt.id))
    ) {
      if (!alive) return;
      accountedFor();
      errors[key] = "原请求未受理且已关闭。请核对当前目标后再操作。";
      return;
    }
    const result = action
      ? await props.api.task(
          props.host,
          action,
          attempt.id,
          attempt.goalVersion,
        )
      : await props.api.taskReceipt(props.host, attempt.id);
    if (!alive) return;
    accepted(
      result,
      attempt.action,
      attempt.revision,
      !!action && selected.value === initialSelection,
    );
    accountedFor();
    if (key === "create" && (!action || selected.value !== result.threadId))
      errors[key] = "原创建请求已受理，对话 " + result.threadId;
  } catch (e) {
    if (!alive) return;
    if (e instanceof RequestFailure) {
      if (
        e.code === "closed" ||
        (action && !["unknown", "session", "origin"].includes(e.code))
      )
        accountedFor();
      if (e.code === "missing" && !action) missing[attempt.id] = true;
      if (["origin", "session"].includes(e.code)) emit("expired");
    }
    errors[key] = e instanceof Error ? e.message : "无法连接主机";
  } finally {
    delete inflight[key];
    if (alive) persistLocal();
  }
}
const overrides = reactive<Record<string, boolean>>({});
const preferQueue = computed({
  get: () =>
    draftQueue[selected.value] ??
    overrides[selected.value] ??
    (!defaultsLoaded.value ||
      (effective(thread.value?.project ?? "")?.preferQueue ?? false)),
  set: (value: boolean) => {
    overrides[selected.value] = value;
    if (composer.value.trim()) draftQueue[selected.value] = value;
  },
});
const canSteer = computed(
  () =>
    !files.value.length &&
    !setupBlocked.value &&
    last.value?.steerable &&
    stoppable.value,
);
const steerFirst = computed(
  () =>
    canSteer.value &&
    !preferQueue.value &&
    (!composer.value.trim() ||
      draftTargets[selected.value] === last.value?.target),
);
const steerLabels: Record<string, string> = {
  Waiting: "等待追加",
  Claimed: "准备追加",
  Sending: "追加待确认",
  Accepted: "已追加",
  Queued: "已转入队列",
  Rejected: "未接收，可找回",
  Unknown: "追加结果待核实",
};
function operate(operation: QueueOperation) {
  const t = thread.value;
  if (t && !disabled.value)
    void issue({
      kind: "control",
      threadId: t.id,
      boundary: t.boundary,
      operation,
    });
}
function repair(local: string | null = null) {
  const t = thread.value,
    r = last.value;
  if (!t || !r?.retryable || blocked.value) return;
  operate({
    kind: "retryPreparation",
    runId: r.id,
    version: t.version,
    queueVersion: t.queue.version,
    local,
  });
}
function compose(kind: "steer" | "enqueue" | "stopAndSend") {
  const t = thread.value;
  const r = last.value;
  if (!t || !canDeliver.value) return;
  const prompt = drafts[t.id] ?? "";
  if (!hasInput.value) return;
  if (kind === "enqueue") operate({ kind, prompt, ...attached() });
  else if (r) {
    const run = { runId: r.id, target: r.target, version: t.version };
    if (kind === "steer" && canSteer.value)
      operate({ kind, prompt, runId: r.id, target: r.target });
    if (kind === "stopAndSend" && stoppable.value)
      operate({ kind, prompt, run, ...attached() });
  }
}
const branchPoint = ref("");
watch(selected, () => {
  branchPoint.value = "";
});
function bringBack(quote: string) {
  const origin = thread.value?.fork;
  const parent = threads.value.find((t) => t.id === origin?.source);
  if (
    !origin?.side ||
    !parent ||
    parent.history?.version !== origin.historyVersion ||
    !quote.trim() ||
    unresolved[parent.id] ||
    inflight[parent.id]
  )
    return;
  const existing = drafts[parent.id] ?? "";
  selected.value = parent.id;
  drafts[parent.id] = existing + (existing ? "\n\n" : "") + quote;
  delete draftTargets[parent.id];
  changed(parent.id);
  void nextTick(() => document.getElementById("prompt")?.focus());
}
const rewindRun = ref("");
watch(
  [selected, () => thread.value?.version, () => thread.value?.queue.version],
  () => {
    rewindRun.value = "";
  },
);
const handingOff = ref(false);
watch(selected, () => {
  handingOff.value = false;
});
const hasNonSkillFiles = computed(() =>
  files.value.some((f) => !f.attachment?.skill),
);
const compactCommand = computed(() => composer.value.trim() === "/compact");
const compactReady = computed(
  () =>
    thread.value?.canCompact &&
    !disabled.value &&
    ready.value &&
    !setupBlocked.value &&
    !last.value?.context?.scheduled &&
    (!blocked.value ||
      (last.value?.phase === "running" &&
        !last.value.context?.manual &&
        !last.value.terminal &&
        !uncertainSteer.value)),
);
const compactStates: Record<string, string> = {
  running: "压缩中",
  completed: "已完成",
  stopped: "已停止",
  failed: "失败，请核对原会话",
  unknown: "结果待核实",
};
function submitPrompt() {
  if (handingOff.value) return;
  if (compactCommand.value) {
    const t = thread.value;
    if (
      t &&
      compactReady.value &&
      !hasNonSkillFiles.value &&
      !uploadBlocked.value
    )
      void issue({
        kind: "send",
        threadId: t.id,
        version: t.version,
        boundary: t.boundary,
        prompt: "/compact",
      });
    return;
  }
  if (!blocked.value) {
    if (setupBlocked.value) return;
    const queue = thread.value?.queue;
    if (queue && !queue.paused && queue.items.length) compose("enqueue");
    else control("send");
  } else if (stoppable.value) compose(steerFirst.value ? "steer" : "enqueue");
}
function control(kind: "send" | "stop") {
  const t = thread.value;
  if (!t || (kind === "stop" ? stopDisabled.value : disabled.value)) return;
  const target = { threadId: t.id, version: t.version, boundary: t.boundary };
  const run = last.value;
  if (kind === "stop" && run && stoppable.value)
    void issue({ ...target, kind, runId: run.id, target: run.target });
  if (kind === "send" && !blocked.value && hasInput.value)
    void issue({ ...target, kind, prompt: drafts[t.id] ?? "", ...attached() });
}
</script>
<template>
  <section :class="$style.panel">
    <div :class="$style.row">
      <h1>{{ multi ? "多 Agent 对话" : codex ? "Codex 对话" : "模拟对话" }}</h1>
      <span>{{ online ? "已同步" : "正在连接…" }}</span>
    </div>
    <p v-if="board && !online" role="status">
      连接中断，当前显示上次同步的内容。请保留草稿，核对主机状态。
    </p>
    <ReplayInbox
      v-if="
        host.capabilities.includes('feishu.replay') ||
        host.capabilities.includes('feishu.review')
      "
      :host="host"
      :api="api"
      :online="online"
      :threads="threads"
      @locate="selected = $event"
      @expired="emit('expired')"
    />
    <NativeHistoryPanel
      v-if="host.capabilities.includes('tasks.imports') && codex"
      :host="host"
      :codex="hasCodex ? (settings.instance?.models ?? []) : undefined"
      :api="api"
      :threads="threads"
      @locate="selected = $event"
      :instances="instances"
      :projects="settings.projects"
      :busy="!online || !!inflight.create || !!unresolved.create"
      @import="issue"
    />
    <TaskInbox
      :threads="threads"
      :online="online"
      :scope="key"
      @locate="locate"
    />
    <template v-if="codex">
      <p v-if="registryError" role="alert">
        实例列表读取失败。<button @click="loadProfiles">重新读取实例</button>
      </p>
      <p v-if="hasCodex && !selectedInstance && !newReady" role="alert">
        {{
          settings.codex === "signedOut"
            ? "Codex 未登录，请在主机终端运行 codex login，完成后刷新主机设置。"
            : "当前无法连接 Codex，请检查主机配置后刷新。"
        }}
      </p>
      <p v-if="selectedInstance">
        新对话将交给
        {{
          selectedInstance
        }}，使用该实例的权限和账号。实例可以执行命令、修改文件。切换此处选择只影响新对话。
      </p>
      <p v-else-if="hasCodex">
        新对话使用主机上的
        Codex。普通目录由多条对话共享，完全访问允许直接执行命令和修改文件。
      </p>
      <div :class="[$style.row, multi && $style.models]">
        <select
          v-if="instances.length"
          aria-label="Agent 实例"
          v-model="selectedInstance"
          :disabled="defaultsBusy || !!unresolved.create"
        >
          <option v-if="hasCodex" :value="null">Codex</option>
          <option v-for="agent of instances" :key="agent.id" :value="agent.id">
            {{ agent.id }} · {{ agent.driver }}
          </option>
        </select>
        <select
          aria-label="新对话模型"
          :disabled="defaultsBusy || (!selectedInstance && !defaultsLoaded)"
          :value="model"
          @change="chooseModel(($event.target as HTMLSelectElement).value)"
        >
          <option
            v-if="discovered && !instance?.models.includes(model)"
            :value="model"
            disabled
          >
            {{ model }} · 当前不可用
          </option>
          <option v-for="m of instance?.models" :key="m" :value="m">
            {{ discovered?.find((x) => x.id === m)?.name ?? m
            }}{{
              discovered && discovered.find((x) => x.id === m)?.name !== m
                ? " · " + m
                : ""
            }}
          </option>
        </select>
        <select
          v-if="!selectedInstance"
          aria-label="新对话权限"
          v-model="supervised"
          :disabled="defaultsBusy || !defaultsLoaded"
        >
          <option :value="false">完全访问</option>
          <option :value="true">监督</option>
        </select>
      </div>
      <div
        v-if="
          host.capabilities.includes('tasks.models') &&
          activeProfile &&
          ['pi', 'dsh'].includes(activeProfile.driver)
        "
      >
        <button
          type="button"
          :disabled="!online || checkingModels"
          @click="queryModels"
        >
          {{ checkingModels ? "查询中…" : "查询可用模型" }}
        </button>
        <small
          >{{
            activeProfile.driver === "pi"
              ? "启动 Pi 离线查询，不保存会话。"
              : "启动 DSH，通过 ACP 使用隔离的临时会话。"
          }}仅列出实例配置允许的模型。</small
        >
        <p v-if="probeErrors.has(activeProfile.id)" role="alert">
          {{ probeErrors.get(activeProfile.id) }}
        </p>
        <p v-if="discovered && !instance?.models.includes(model)" role="status">
          {{
            discovered.length
              ? "原模型不可用，请明确改选。"
              : "未找到允许使用的模型，请核对账号和配置。"
          }}
        </p>
        <p v-if="discovered?.find((x) => x.id === model)?.thinking.length">
          实例报告的推理强度为
          {{
            discovered.find((x) => x.id === model)?.thinking.join("、")
          }}，当前沿用实例默认值。
        </p>
      </div></template
    >
    <p v-else>
      独立模拟进程会回显输入，不会调用模型或执行命令。普通目录由多条对话共享。
    </p>
    <div :class="$style.row">
      <select
        aria-label="新对话目录"
        v-model="project"
        :disabled="!!unresolved.create || defaultsBusy"
      >
        <option value="">Scratch · 无项目</option>
        <option v-for="p in settings.projects" :key="p" :value="p">
          {{ p }}
        </option></select
      ><button
        :disabled="
          !online ||
          !!unresolved.create ||
          defaultsBusy ||
          (!selectedInstance && !defaultsLoaded) ||
          invalidScope ||
          invalidShare ||
          !newReady ||
          (codex && !instance?.models.includes(model))
        "
        @click="create"
      >
        新建对话
      </button>
    </div>
    <template v-if="defaultsSupported && !selectedInstance">
      <p v-if="!defaultsLoaded" role="status">
        {{
          defaultsBusy
            ? "正在读取默认设置…"
            : "默认设置不可用，已暂停新建对话。"
        }}
      </p>
      <p v-else-if="newReady && !instance?.models.includes(model)" role="alert">
        默认模型 {{ model }} 不可用，请重新选择。
      </p>
      <details :class="$style.git" :open="!defaultsLoaded && !defaultsBusy">
        <summary>Codex 实例与项目默认设置</summary>
        <p>保存范围 · {{ defaultsScope }}</p>
        <p>
          上方模型和权限仅用于新对话。已有对话、排队项和待审批操作保持原目标。追问偏好用于新输入，其他窗口重新读取后生效。
        </p>
        <label :class="$style.pref"
          ><input
            type="checkbox"
            v-model="queueDefault"
            :disabled="defaultsBusy || !defaultsLoaded"
          />运行中追问默认排队</label
        >
        <div :class="$style.row">
          <button
            :disabled="
              !online ||
              defaultsBusy ||
              !defaultsLoaded ||
              !newReady ||
              !instance?.models.includes(model)
            "
            @click="saveDefaults(model)"
          >
            保存默认设置
          </button>
          <button :disabled="!online || defaultsBusy" @click="loadDefaults">
            重新读取默认设置
          </button>
        </div>
        <p v-if="defaultsNotice" role="status">{{ defaultsNotice }}</p>
      </details>
    </template>
    <p v-if="scanning">正在查找仓库…</p>
    <p v-if="scanError" role="alert">{{ scanError }}</p>
    <section v-if="roots.length > 1" :class="$style.git" aria-label="仓库范围">
      <strong>选择本次对话要使用的仓库</strong>
      <p>只检出勾选的仓库。项目父目录中的其他文件不会复制。</p>
      <label v-for="root in roots" :key="root" :class="$style.pref"
        ><input
          type="checkbox"
          v-model="included"
          :value="root"
          :disabled="!!unresolved.create"
        />{{ root }}</label
      >
    </section>
    <ProjectSetup
      v-if="included.length && host.capabilities.includes('git.setup')"
      :key="project"
      :sources="included"
      :project="project"
      :host="host"
      :api="api"
      @expired="emit('expired')"
    />
    <details v-if="roots.length" :class="$style.git">
      <summary>
        Git 工作树 ·
        {{ share ? "共享已有检出" : base.trim() || "默认分支，远端优先" }}
      </summary>
      <p>
        首次发送才创建工作树。默认不复制原目录的暂存、未提交或未跟踪文件。分支引用、Stash
        和仓库配置仍共享，完全访问允许离开工作目录。
      </p>
      <label v-if="candidates.length"
        >工作树来源<select v-model="share" :disabled="!!unresolved.create">
          <option value="">新建独立工作树</option>
          <option v-for="t in candidates" :key="t.id" :value="t.id">
            共享 {{ t.id.slice(0, 8) }} · {{ t.repositories.length }} 个仓库
          </option>
        </select></label
      >
      <template v-if="share">
        <p v-if="!shared" role="alert">所选检出已不可用，请重新选择。</p>
        <template v-else
          ><p>{{ shared.workspace }}</p>
          <label :class="$style.pref"
            ><input
              type="checkbox"
              v-model="sharingConfirmed"
              :disabled="!!unresolved.create"
            />确认共享文件、分支、暂存区和未提交改动。并行写入可能互相覆盖，对话历史独立。</label
          ></template
        >
        <button type="button" :disabled="!!unresolved.create" @click="resetGit">
          取消共享
        </button>
      </template>
      <label v-else
        >基准分支<input
          v-model="base"
          :disabled="!!unresolved.create"
          placeholder="留空使用各仓库默认分支"
      /></label>
    </details>
    <p v-if="storageWarning" role="alert">
      标签页无法保存最新草稿或请求编号，刷新可能丢失内容。请先复制需要保留的文字。仍可停止当前任务。
    </p>
    <p v-for="(message, i) in visibleErrors" :key="i" role="alert">
      {{ message }}
    </p>
    <section
      v-for="pending in visiblePending"
      :key="pending.id"
      :class="$style.git"
      aria-label="待核实请求"
    >
      <p>
        原请求 · <code>{{ pending.id }}</code>
      </p>
      <button
        :disabled="!online || !!inflight[scope(pending.action)]"
        @click="issue(undefined, pending)"
      >
        查询原请求
      </button>
      <button
        v-if="
          missing[pending.id] && host.capabilities.includes('requests.close')
        "
        :disabled="!online"
        @click="closing = pending.id"
      >
        核实并关闭原请求
      </button>
      <div v-if="closing === pending.id">
        <p>
          原目标 ·
          <bdi>{{
            "threadId" in pending.action
              ? pending.action.threadId
              : pending.action.kind === "fork"
                ? pending.action.source
                : (pending.action.project ?? "Scratch")
          }}</bdi>
        </p>
        <p>
          原操作 ·
          {{
            pending.action.kind === "control"
              ? pending.action.operation.kind
              : pending.action.kind
          }}。仅在主机尚未受理时关闭，不会停止已受理的操作，也不会重新发送。
        </p>
        <button :disabled="!online" @click="issue(undefined, pending, true)">
          确认关闭未受理请求
        </button>
        <button @click="closing = ''">返回</button>
      </div>
    </section>
    <Worktrees
      v-if="host.capabilities.includes('git.cleanup')"
      :host="host"
      :api="api"
      :online="online"
      @expired="emit('expired')"
    />
    <template v-if="threads.length">
      <ThreadLibrary
        v-if="host.capabilities.includes('thread.library')"
        :threads="threads"
        :current="thread"
        :disabled="disabled"
        @select="selected = $event"
        @operate="operate" />
      <template v-else
        ><label for="thread">当前对话</label
        ><select id="thread" v-model="selected">
          <option v-for="t in threads" :key="t.id" :value="t.id">
            {{
              t.liveScope
                ? "飞书长连接 · "
                : t.replayScope
                  ? "飞书回放 · "
                  : ""
            }}{{ t.project || "Scratch" }} · {{ t.id.slice(0, 8)
            }}{{ t.settlement?.settledAt ? " · 已结项" : "" }}
          </option>
        </select></template
      >
      <template v-if="thread"
        ><p v-if="thread.liveScope">
          飞书长连接 · 范围 {{ thread.liveScope.slice(0, 8) }} ·
          工作台直接发送的内容不会回信。飞书消息的回信范围以入队时的提示为准。
        </p>
        <p v-if="thread.replayScope">
          飞书离线回放 · 范围 {{ thread.replayScope.slice(0, 8) }} ·
          仅本机模拟，不向飞书发消息。
        </p>
        <details v-if="thread.imported" :key="thread.id">
          <summary>
            导入时的历史 · {{ thread.imported.instance }} ·
            {{ thread.imported.messages.length }} 条可见消息
          </summary>
          <NativeTranscript :source="thread.imported" />
        </details>
        <p v-if="thread.history && thread.history.version !== '0'">
          历史版本 {{ thread.history.version }} · 已回退，文件和 Git
          记录保持原状。
        </p>
        <p v-if="thread.history?.needsSession" role="status">
          旧原生会话已停用。请先预览保留的历史，确认新建会话后再发送。
        </p>
        <p v-if="thread.model">
          当前对话 · {{ thread.instance ? thread.instance + " · " : ""
          }}{{ thread.model }} ·
          {{
            thread.instance
              ? "按实例权限执行"
              : thread.supervised
                ? "监督"
                : "完全访问"
          }}
        </p>
        <ThreadModel
          v-if="thread.model && host.capabilities.includes('tasks.changeModel')"
          :key="thread.id"
          :thread="thread"
          :models="nextModels"
          :profile="currentProfile"
          :disabled="disabled || blocked || handingOff || !matchesRecipient"
          @operate="operate"
        />
        <section
          v-if="thread.settlement"
          :class="$style.git"
          aria-label="对话结项"
        >
          <template v-if="thread.settlement.settledAt">
            <strong v-if="thread.workspaceRestricted"
              >已结项，请核实工作区状态</strong
            >
            <strong v-else-if="thread.repositories.some((r) => r.removedHead)"
              >已结项，存在已清理的工作树</strong
            >
            <strong v-else>已结项，目录保留</strong>
            <small
              >{{
                new Date(Number(thread.settlement.settledAt)).toLocaleString()
              }}
              · 发送新任务后自动恢复。</small
            >
          </template>
          <template v-else>
            <small
              >最近活动
              {{
                new Date(
                  Number(thread.settlement.lastActivity),
                ).toLocaleString()
              }}
              · 空闲满 7 天且无占用时自动结项，保留目录和历史。</small
            >
            <button
              :disabled="disabled || thread.settlement.blocked"
              @click="settleThread"
            >
              结项并保留目录
            </button>
            <small v-if="thread.settlement.blocked"
              >请先处理运行、等待队列、终端或待核实的写入。</small
            >
          </template>
        </section>
        <section
          v-if="guard"
          :class="$style.git"
          :aria-label="(thread.instance || 'Codex') + ' 接收方'"
        >
          <strong>{{ thread.instance || "Codex" }} 接收方</strong>
          <p v-if="recipientError" role="alert">{{ recipientError }}</p>
          <template v-if="recipient">
            <p>
              <bdi>{{ recipient.label }}</bdi> ·
              {{ recipient.fingerprint.slice(0, 12) }}
            </p>
            <p v-if="recipient.boot">
              {{ thread.instance || "Codex" }}
              未提供稳定用户标识。请在主机上核实账号与模型服务。更换同类型凭据可能无法识别，重启主机后需要重新确认。
            </p>
            <p v-if="!matchesRecipient" role="alert">
              与原接收方
              {{ thread.recipient?.slice(0, 12) }}
              不符，请恢复原账号、工作区与模型服务配置。
            </p>
            <p v-else-if="thread.confirmed">当前对话已确认接收方。</p>
            <template v-else-if="!blocked">
              <p>
                对话 {{ thread.id }} ·
                {{
                  thread.workspace
                }}。后续发送将接续已有原生历史，使用本对话的模型和权限。等待队列有
                {{ thread.queue.items.length }}
                项，放行后也交给此接收方。请先核对原账号、历史和队列。
              </p>
              <label :class="$style.pref"
                ><input
                  v-model="reviewed"
                  type="checkbox"
                />已核对本对话接收方和后续发送范围</label
              >
              <button
                type="button"
                :disabled="disabled || !reviewed"
                @click="confirmRecipient"
              >
                确认接收方
              </button>
              <p>确认后仍需手动发送或放行。</p>
            </template>
          </template>
          <button type="button" :disabled="examining" @click="inspectRecipient">
            {{ examining ? "正在核对接收方…" : "重新核对接收方" }}
          </button>
        </section>
        <p v-if="thread.workspaceRestricted" role="alert">
          工作区有进行中或待核实的写入。相关对话已暂停派发，请保留现场。
        </p>
        <section
          v-if="thread.repositories.length"
          :class="$style.git"
          aria-label="任务工作区"
        >
          <strong
            >{{ thread.sharedFrom ? "共享工作树" : "独立工作树" }} ·
            {{ thread.repositories.filter((r) => r.ready).length }} /
            {{ thread.repositories.length }} 就绪</strong
          >
          <p v-if="thread.sharedFrom">
            与对话
            {{ thread.sharedFrom.slice(0, 8) }} 共用检出，并行写入可能互相覆盖。
          </p>
          <p v-else>
            只隔离检出文件和暂存区。分支引用、Stash
            和仓库配置仍共享。完全访问允许操作目录外的文件。
          </p>
          <p>任务目录 · {{ thread.workspace }}</p>
          <div v-for="r in thread.repositories" :key="r.source">
            <strong>{{ r.source }}</strong>
            <p v-if="r.failure" role="alert">{{ r.failure }}</p>
            <p v-else-if="r.removedHead">
              目录已清理，续聊将按原分支和提交 {{ r.removedHead }} 重建。
            </p>
            <p v-else-if="!r.ready && !r.setup">
              {{ r.base ? "已固定基准，待检出" : "待准备" }} ·
              {{ thread.requestedBase || "默认分支" }}
            </p>
            <div
              v-if="last?.retryable && r.failure && !r.base && !r.ready"
              :key="last.target"
            >
              <p>
                只更新基准。{{
                  last.queued
                    ? "原项留在暂停队列，等待放行。"
                    : "取回原输入后再发送，队列保持暂停。"
                }}
              </p>
              <button :disabled="disabled" @click="repair()">重试拉取</button>
              <details v-if="r.localCommit">
                <summary>改用本地提交</summary>
                <p>
                  {{ r.localOrigin }} · <code>{{ r.localCommit }}</code>
                </p>
                <p>
                  此提交可能缺少远端修改。后续从这个提交检出，即使本地分支继续前进。
                </p>
                <button :disabled="disabled" @click="repair(r.localCommit)">
                  确认使用此提交
                </button>
              </details>
            </div>
            <section v-if="r.setup" :key="r.setup.token">
              <strong
                >初始化 · 配置 v{{ r.setup.version }} · 已复制
                {{ r.setup.copied }} / {{ r.setup.total }}</strong
              >
              <p>{{ r.setup.message || "等待初始化" }}</p>
              <p v-if="r.setup.state === 'Unknown'" role="alert">
                结果待核实，保留工作树，已阻止重新执行和跳过。
              </p>
              <template
                v-if="!blocked && r.setup.actionable && thread.queue.paused"
              >
                <p>按本次检出时的设置处理。不会重发原任务或放行队列。</p>
                <button
                  :disabled="disabled"
                  @click="
                    operate({
                      kind: 'setup',
                      token: r.setup.token,
                      version: thread.version,
                      skip: false,
                    })
                  "
                >
                  重试初始化
                </button>
                <details>
                  <summary>跳过初始化</summary>
                  <p>保留已复制的文件。缺失的依赖需要手动处理。</p>
                  <button
                    :disabled="disabled"
                    @click="
                      operate({
                        kind: 'setup',
                        token: r.setup.token,
                        version: thread.version,
                        skip: true,
                      })
                    "
                  >
                    确认跳过
                  </button>
                </details>
              </template>
            </section>
            <p>任务分支 · {{ r.branch }}</p>
            <GitChanges
              v-if="r.checkedOut && host.capabilities.includes('git.changes')"
              :key="thread.id + r.path"
              :thread-id="thread.id"
              :repository="r.source"
              :expected="r.branch"
              :files="files"
              :disabled="!online"
              @reference="addFile"
              :api="api"
              :host="host"
              @expired="emit('expired')"
            />
            <p v-if="thread.repositories.length > 1">检出目录 · {{ r.path }}</p>
            <p v-if="r.base">
              起点 · {{ r.origin }} · <code>{{ r.base }}</code
              ><br />{{ r.comparison }}
            </p>
            <details v-if="r.omitted.length">
              <summary>未包含的本地提交（最多 20 条）</summary>
              <div v-for="oid in r.omitted" :key="oid">
                <code>{{ oid }}</code>
              </div>
            </details>
          </div>
        </section>
        <details
          v-if="host.capabilities.includes('terminal')"
          :key="'pty' + thread.id"
          @toggle="terminalOpen = ($event.target as HTMLDetailsElement).open"
        >
          <summary>交互式终端</summary>
          <TerminalPanel
            v-if="terminalOpen"
            :key="thread.id"
            :thread="thread"
            :api="api"
            :host="host"
            @expired="emit('expired')"
          />
        </details>
        <WorkspaceFiles
          v-if="host.capabilities.includes('files.read')"
          :key="thread.id"
          :thread="thread"
          :host="host"
          :api="api"
          :files="files"
          :disabled="!online"
          @reference="addFile"
          @expired="emit('expired')"
        />
        <ForkPanel
          v-if="host.capabilities.includes('thread.fork')"
          :key="thread.id"
          :thread="thread"
          :threads="threads"
          :anchor="branchPoint"
          :api="api"
          :disabled="disabled || !!unresolved.create || !!inflight.create"
          :can-send="canDeliver && ready"
          @cancel="branchPoint = ''"
          @fork="issue"
          @select="selected = $event"
          @expired="emit('expired')"
          @bring="bringBack"
        />
        <div :class="$style.history" aria-live="polite">
          <article
            v-for="run in [...thread.runs].reverse()"
            :key="run.id"
            :id="'run-' + run.id"
            tabindex="-1"
          >
            <span>{{
              run.setupAction && run.phase === "prepared"
                ? "初始化已处理，尚未发送"
                : run.setupBusy
                  ? run.phase === "stopping"
                    ? "正在取消初始化"
                    : "正在初始化"
                  : run.repairOnly &&
                      run.phase === "preparing" &&
                      !run.setupAction
                    ? "正在核实基准，未发送"
                    : labels[run.phase]
            }}</span>
            <strong v-if="run.context?.manual">手动压缩上下文</strong>
            <p v-if="run.context?.scheduled">已预约压缩，当前轮结束后执行</p>
            <p v-if="run.context?.used != null || run.context?.window != null">
              上下文占用 {{ run.context.used ?? "未知" }} /
              {{ run.context.window ?? "未知" }} Token
            </p>
            <p v-for="(event, i) in run.context?.events" :key="i">
              上下文压缩 · {{ compactStates[event.state] ?? "未知"
              }}<template v-if="event.before != null">
                · 压缩前 {{ event.before }} Token</template
              ><template v-if="event.estimatedAfter != null">
                · 压缩后约 {{ event.estimatedAfter }} Token</template
              >
            </p>
            <p v-if="run.handoff">
              {{ run.handoff.from }} → {{ run.handoff.to }} ·
              {{ run.handoff.delivered ? "已交接" : "尚未确认交付" }} ·
              {{ run.handoff.resume ? "恢复原会话" : "新会话" }} · 选入
              {{ run.handoff.included.length }} 轮，略过
              {{ run.handoff.omitted }} 轮
              <template v-if="run.handoff.imports">
                · 导入历史选入 {{ run.handoff.imports.included }} 条消息，略过
                {{ run.handoff.imports.omitted }} 条</template
              >
            </p>
            <details v-if="run.handoff?.included.length">
              <summary>交接轮次</summary>
              <div v-for="id in run.handoff.included" :key="id">{{ id }}</div>
            </details>
            <div>{{ run.prompt }}</div>
            <button
              v-if="
                host.capabilities.includes('thread.fork') &&
                run.rewindable &&
                ['completed', 'stopped'].includes(run.phase)
              "
              type="button"
              :disabled="disabled || !canDeliver || !ready"
              @click="branchPoint = run.id"
            >
              从这里分叉
            </button>
            <template v-if="run.rewindable">
              <button
                type="button"
                :disabled="disabled || !!thread.settlement?.blocked || blocked"
                @click="rewindRun = run.id"
              >
                回退到这条消息之前
              </button>
              <section v-if="rewindRun === run.id" aria-label="回退预览">
                <strong>将从当前对话移出以下轮次</strong>
                <ol>
                  <li
                    v-for="removed in thread.runs.slice(
                      thread.runs.indexOf(run),
                    )"
                    :key="removed.id"
                  >
                    {{ removed.prompt.slice(0, 120)
                    }}{{ removed.prompt.length > 120 ? "…" : "" }} ·
                    {{ labels[removed.phase] }}
                  </li>
                </ol>
                <p>
                  原输入将成为草稿。保留已有草稿、工作区、提交、推送和外部操作。旧原生会话和交接授权将停用，已收待处理的飞书消息将冻结。
                </p>
                <button
                  type="button"
                  :disabled="
                    disabled || !!thread.settlement?.blocked || blocked
                  "
                  @click="
                    operate({
                      kind: 'rewind',
                      runId: run.id,
                      version: thread.version,
                      queueVersion: thread.queue.version,
                    })
                  "
                >
                  确认回退并取回输入
                </button>
                <button type="button" @click="rewindRun = ''">取消回退</button>
              </section>
            </template>
            <p v-if="run.objective">本轮目标 · {{ run.objective }}</p>
            <FileReferences :files="run.files" />
            <p v-for="s in run.steers" :key="s.id">
              {{ steerLabels[s.status] }} · {{ s.prompt }}
            </p>
            <p
              v-if="
                run.terminal &&
                ['running', 'stopping', 'unknown'].includes(run.phase)
              "
            >
              原轮{{ labels[run.terminal] }}，正在核实收尾结果
            </p>
            <button
              v-if="run.resumable"
              :disabled="disabled || blocked || setupBlocked || !ready"
              @click="
                operate({
                  kind: 'resume',
                  runId: run.id,
                  version: thread.version,
                })
              "
            >
              继续任务
            </button>
            <button
              v-else-if="
                !run.context?.manual &&
                !run.setupAction &&
                !run.queued &&
                !run.preparationInput &&
                ['interrupted', 'failed', 'stopped'].includes(run.phase)
              "
              :disabled="
                disabled ||
                uploadBlocked ||
                !!drafts[thread.id] ||
                !!files.length
              "
              @click="
                delete draftTargets[thread.id];
                drafts[thread.id] = run.prompt;
                setFiles((run.files ?? []).filter((f) => !f.attachment?.skill));
              "
            >
              复制到空输入框{{
                run.files?.some((f) => f.attachment?.skill)
                  ? "（技能需重选）"
                  : ""
              }}
            </button>
            <details v-if="codex && !thread.instance">
              <summary>Codex 用量 · {{ thread.model }}</summary>
              <p>
                本轮最后一次上报 · 原生会话累计
                {{ run.usage?.total ?? "未知" }} Token
              </p>
              <p>
                最近请求 · 输入 {{ run.usage?.input ?? "未知" }} · 输出
                {{ run.usage?.output ?? "未知" }} · 合计
                {{ run.usage?.last ?? "未知" }} Token
              </p>
              <p>
                模型窗口 {{ run.usage?.window ?? "未知" }} Token ·
                当前上下文占用未知 · 账号额度未知
              </p>
            </details>
            <RunTools :run="run" />
            <RoundChanges
              v-if="run.rounds?.length"
              :run="run"
              :thread-id="thread.id"
              :host="host"
              :api="api"
              @expired="emit('expired')"
            />
            <p v-if="run.output">{{ run.output }}</p>
          </article>
        </div>
        <template v-if="last"
          ><DecisionPanel
            v-for="question in last.requests"
            :key="question.key"
            :request="question"
            :thread-id="thread.id"
            :run-id="last.id"
            :target="last.target"
            :disabled="decisionDisabled(question.key)"
            @decide="issue"
        /></template>
        <section
          v-for="copy in recovered[thread.id]"
          :key="copy.requestId"
          aria-label="已取回的原输入"
        >
          <p>已取回的原输入 · 不会修改当前草稿</p>
          <pre>{{ copy.draft }}</pre>
          <FileReferences :files="copy.files ?? []" />
          <button
            type="button"
            :disabled="uploadBlocked || !!drafts[thread.id] || !!files.length"
            @click="restore(thread.id, copy)"
          >
            放入空输入框
          </button>
        </section>
        <GoalPanel
          v-if="thread.goal"
          :key="thread.id"
          :goal="thread.goal"
          :disabled="disabled"
          @operate="operate"
        />
        <SkillPicker
          v-if="host.capabilities.includes('tasks.skills')"
          :key="draftScope(thread.id) + thread.id"
          :api="api"
          :host="host"
          :thread-id="thread.id"
          :files="files"
          :disabled="disabled || staleDraft || handingOff"
          :revision="revisions[thread.id] ?? 0"
          @expired="emit('expired')"
          @change="setFiles"
        />
        <AttachmentPicker
          v-if="supportsUploads"
          :key="thread.id"
          :thread-id="thread.id"
          :host="host"
          :api="api"
          :files="files"
          :disabled="disabled"
          @expired="emit('expired')"
          :problems="problems[thread.id] ?? []"
          @problems="
            (rows) => {
              problems[selected] = rows;
              persistLocal();
            }
          "
          @add="(file) => setFiles([...files, file])"
        />
        <form @submit.prevent="submitPrompt">
          <label for="prompt">任务内容</label
          ><textarea
            rows="3"
            id="prompt"
            :disabled="busy"
            v-model="composer"
            placeholder="输入一段文字试试"
          />
          <FileReferences
            :files="files"
            editable
            :disabled="busy || !online"
            @remove="(i) => setFiles(files.filter((_, n) => n !== i))"
          />
          <p v-if="files.length">
            已引用 {{ files.length }} / 8 项。发送前将核对内容。{{
              stoppable ? "带引用的追问将加入队列。" : ""
            }}
          </p>
          <p v-if="staleDraft" role="alert">
            这份草稿来自之前的实例、目标或历史版本。请核对当前目标和内容。<button
              type="button"
              @click="draftScopes[thread.id] = draftScope(thread.id)"
            >
              在当前对话版本使用草稿
            </button>
          </p>
          <HandoffPanel
            v-if="
              host.capabilities.includes('tasks.handoff') &&
              (multi || thread.history?.needsSession || thread.grants?.length)
            "
            :key="thread.id"
            :api="api"
            :host="host"
            :thread="thread"
            :profiles="instances"
            :codex="localReady ? settings.instance?.models : undefined"
            :prompt="composer"
            :disabled="disabled"
            :blocked="blocked"
            :files="files"
            :upload-blocked="uploadBlocked"
            :stale="staleDraft"
            @editing="handingOff = $event"
            @operate="operate"
            @expired="emit('expired')"
          />
          <template
            v-if="host.capabilities.includes('tasks.context') && !handingOff"
          >
            <p
              v-if="
                compactCommand &&
                (!thread.canCompact || hasNonSkillFiles || uploadBlocked)
              "
              role="alert"
            >
              {{
                thread.canCompact
                  ? "请先处理附件或引用，再单独输入压缩命令。"
                  : "当前会话未确认支持手动压缩，命令不会作为提问发送。"
              }}
            </p>
            <button
              type="button"
              v-if="thread.canCompact && !compactCommand"
              :disabled="!compactReady"
              @click="operate({ kind: 'compact', version: thread.version })"
            >
              {{
                last?.context?.scheduled
                  ? "已预约压缩"
                  : blocked
                    ? "预约压缩上下文"
                    : "压缩上下文"
              }}
            </button>
          </template>
          <label v-if="codex && canSteer" :class="$style.pref"
            ><input
              type="checkbox"
              v-model="preferQueue"
            />本窗口当前对话追问优先排队</label
          >
          <div
            v-if="(!handingOff && !thread.history?.needsSession) || blocked"
            :class="$style.controls"
          >
            <button
              v-if="compactCommand"
              :disabled="!compactReady || hasNonSkillFiles || uploadBlocked"
            >
              {{ blocked ? "预约压缩上下文" : "压缩上下文" }}
            </button>
            <button
              v-else-if="!blocked"
              :disabled="disabled || setupBlocked || !ready || !hasInput"
            >
              {{
                !thread.queue.paused && thread.queue.items.length
                  ? "加入队列"
                  : "发送任务"
              }}
            </button>
            <button
              v-else-if="stoppable"
              :disabled="disabled || !ready || !canDeliver || !hasInput"
            >
              {{ steerFirst ? "追加到当前轮" : "加入队列" }}
            </button>
            <button
              type="button"
              v-if="canSteer && !compactCommand"
              :disabled="disabled || !ready || !hasInput"
              @click="compose(steerFirst ? 'enqueue' : 'steer')"
            >
              {{ steerFirst ? "加入队列" : "追加到当前轮" }}
            </button>
            <button
              v-if="!compactCommand && !stoppable && thread.queue.paused"
              type="button"
              :disabled="disabled || !canDeliver || !hasInput"
              @click="compose('enqueue')"
            >
              加入暂停队列
            </button>
            <button
              type="button"
              v-if="
                stoppable &&
                !last?.context?.manual &&
                !compactCommand &&
                !setupBlocked &&
                !last?.setupBusy &&
                !last?.repairOnly &&
                !uncertainSteer &&
                hasInput
              "
              :disabled="disabled || !ready"
              @click="compose('stopAndSend')"
            >
              停止当前轮并发送
            </button>
            <button
              type="button"
              v-if="stoppable"
              :disabled="stopDisabled"
              @click="control('stop')"
            >
              {{
                last?.context?.manual
                  ? "停止压缩"
                  : last?.setupBusy
                    ? "取消初始化"
                    : "停止任务"
              }}
            </button>
          </div>
        </form>
        <TaskQueue
          :key="thread.id"
          :thread="thread"
          :saved-edit="savedEdit"
          :ready="ready && !setupBlocked"
          :disabled="disabled"
          :idle="!blocked"
          :stoppable="
            !!stoppable &&
            !last?.context?.manual &&
            !setupBlocked &&
            !last?.repairOnly &&
            !last?.setupBusy &&
            !uncertainSteer
          "
          :can-take="!uploadBlocked && !drafts[thread.id] && !files.length"
          :with-attachments="supportsUploads"
          :draft-files="files"
          :upload-blocked="uploadBlocked"
          :with-diff="host.capabilities.includes('git.reference')"
          @operate="operate"
        /> </template
    ></template>
  </section>
</template>
<style module>
.controls {
  display: flex;
  gap: 8px;
  flex-wrap: wrap;
}
.panel .pref input {
  width: auto;
  margin-right: 8px;
}
.panel pre {
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  max-height: 240px;
  overflow: auto;
}
.panel summary {
  cursor: pointer;
  font-size: 14px;
  color: var(--dim);
}
.models {
  flex-wrap: wrap;
}
.models select {
  flex: 1 1 150px;
}
.panel .row + .row {
  margin-top: 10px;
}
.panel {
  margin-bottom: 32px;
}
.git {
  overflow-wrap: anywhere;
  padding: 12px 0;
  font-size: 14px;
}
.git p {
  margin: 6px 0;
}
.git > div {
  border-top: 1px solid var(--border);
  padding: 8px 0;
}
.git input:not([type]),
.panel textarea,
.panel select {
  border: 1px solid var(--border);
  border-radius: 9px;
  padding: 10px;
  font: inherit;
  width: 100%;
  min-width: 0;
  background: white;
  color: inherit;
}
.row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}
.panel span {
  color: var(--accent);
  font-size: 14px;
}
.history {
  max-height: 45vh;
  overflow: auto;
  display: flex;
  flex-direction: column-reverse;
}
.history article:focus {
  outline: 2px solid var(--accent);
  outline-offset: -2px;
}
.history article {
  white-space: pre-wrap;
  border-bottom: 1px solid var(--border);
  padding: 16px 0;
}
.panel textarea {
  resize: vertical;
  margin-bottom: 8px;
}
</style>
