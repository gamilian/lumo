import {
  isDirectories,
  isTreeList,
  isCleanupReceipt,
  type TreeEntry,
  type ConfirmCleanup,
  type TreeQuery,
  isLastTerminal,
  isTerminalView,
  type TerminalCommand,
  isFilePage,
  isProjectFile,
  type ProjectFile,
  type SkillQuery,
  type NativeList,
  type NativeQuery,
  isSkillCatalog,
  isNativeList,
  type UploadAttachment,
  type AttachmentPreview,
  isGitChanges,
  isPushPreview,
  isPushReceipt,
  isLastPush,
  type PushPreview,
  type PushReceipt,
  type ConfirmPush,
  type PreviewPush,
  isStageReceipt,
  isLastStage,
  type StageReceipt,
  type StageChange,
  isCommitPreview,
  isCommitReceipt,
  isLastCommit,
  type CommitPreview,
  type CommitReceipt,
  type ConfirmCommit,
  type PreviewCommit,
  type ReadChanges,
  type ReadFiles,
  isRepositoryList,
  isSetupConfigView,
  isDefaultsList,
  type CodexDefaults,
  type SaveDefaults,
  isSetupReceipt,
  type SaveSetup,
  type SetupConfigView,
  isTaskReceipt,
  isRequestStatus,
  isRecipientView,
  isHandoffPreview,
  isForkPreview,
  type CloseRequest,
  type TaskAction,
  type TaskCommand,
  isHello,
  isProblem,
  isReceipt,
  isSettings,
  isFeishuConnection,
  type FeishuConnection,
  type ConnectionControl,
  isReplayStarted,
  type RestartReplay,
  isReplayLinks,
  isReplayLinkReceipt,
  type UpdateReplayLink,
  type ReplayDirect,
  type ReplayLinks,
  isLiveInbox,
  isReplyReports,
  isReplayInbox,
  isReplayReceipt,
  type ReplayItem,
  type ReviewReplay,
  type AddProject,
  type Hello,
  isAgentList,
  isModelList,
  type ModelQuery,
  type Pair,
} from "@lumo/contracts";
export { isTaskCommand, isTaskReceipt, isProjectFile } from "@lumo/contracts";
export { terminalStream } from "./terminal";
export type { TreeEntry, CleanupReceipt, TerminalView } from "@lumo/contracts";
export { reminders, type Reminder } from "./reminders";
export { watchBoard } from "./watch";
export type {
  AgentProfile,
  DiscoveredModel,
  NativeEntry,
  Board,
  FeishuConnection,
  ReplayItem,
  ReplayDirect,
  ReplayLinks,
  ReplayLinkReceipt,
  LiveInbox,
  ReplyReport,
  ReplayInbox,
  ReplayReceipt,
  CodexDefaults,
  ThreadView,
  QueueOperation,
  QueueItem,
  ItemRef,
  RequestView,
  DecisionEvidence,
  RecipientView,
  HandoffPreview,
  ForkPreview,
  TaskAction,
  RunPhase,
  TaskReceipt,
  Settings,
  Directories,
  FilePage,
  FileEntry,
  GitChanges,
  CommitPreview,
  CommitReceipt,
  StageReceipt,
  PushReceipt,
  PushPreview,
  GitEntry,
  GitLayer,
  ProjectFile,
  Hello,
  AgentStatus,
  Receipt,
} from "@lumo/contracts";

export class RequestFailure extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message);
  }
}
export function client(
  send: typeof fetch = globalThis.fetch.bind(globalThis),
  baseUrl?: string,
  expected?: Pick<Hello, "serverId" | "epoch" | "bootId"> & {
    mode: string;
    terminal: boolean;
  },
) {
  async function exchange(path: string, body?: unknown, csrf?: string) {
    const binary = body instanceof Uint8Array;
    const route = "/api/v1/" + path;
    const response = await send(
      baseUrl ? new URL(route, baseUrl).href : route,
      {
        method: body === undefined ? "GET" : "POST",
        credentials: "same-origin",
        redirect: "error",
        cache: "no-store",
        signal: AbortSignal.timeout(path === "worktrees" ? 90000 : 10000),
        headers: {
          "content-type": binary
            ? "application/octet-stream"
            : "application/json",
          ...(csrf ? { "x-lumo-csrf": csrf } : {}),
        },
        body: binary ? new Blob([new Uint8Array(body)]) : JSON.stringify(body),
      },
    );
    if (!response.ok) {
      const issue: unknown = await response.json().catch(() => null);
      if (isProblem(issue)) throw new RequestFailure(issue.code, issue.message);
      throw new RequestFailure("http", "主机返回错误 " + response.status);
    }
    return response;
  }
  async function request<T>(
    path: string,
    check: (value: unknown) => value is T,
    body?: unknown,
    csrf?: string,
  ) {
    const response = await exchange(path, body, csrf);
    const data: unknown = await response
      .text()
      .then((s) => (s ? JSON.parse(s) : null));
    if (!check(data))
      throw new RequestFailure("protocol", "服务响应格式不兼容");
    return data;
  }
  async function sha256(bytes: Uint8Array<ArrayBuffer>) {
    return Array.from(
      new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)),
      (b) => b.toString(16).padStart(2, "0"),
    ).join("");
  }
  function attachmentTarget(host: Hello, threadId: string) {
    if (!host.capabilities.includes("attachments"))
      throw new RequestFailure("protocol", "主机不支持附件");
    const { serverId, epoch, bootId } = host;
    return { serverId, epoch, bootId, threadId };
  }
  const empty = (v: unknown): v is null => v === null;
  async function connect() {
    const host = await request("hello", isHello);
    if (host.protocol !== 1 || !host.capabilities.includes("projects.add"))
      throw new RequestFailure("protocol", "请使用此主机提供的新版工作台");
    if (expected) {
      const mode = host.capabilities.includes("tasks.instances")
        ? "instances"
        : host.capabilities.includes("tasks.codex")
          ? "codex"
          : host.capabilities.includes("tasks.demo")
            ? "demo"
            : "settings";
      if (
        host.serverId !== expected.serverId ||
        host.epoch !== expected.epoch ||
        host.bootId !== expected.bootId ||
        mode !== expected.mode ||
        host.capabilities.includes("terminal") !== expected.terminal
      )
        throw new RequestFailure(
          "protocol",
          "主机身份或执行权限已变化，请重新打开工作台",
        );
    }
    return host;
  }
  async function receipt(cmd: AddProject) {
    const { requestId, serverId, epoch } = cmd;
    const result = await request(
      "receipts/" +
        encodeURIComponent(requestId) +
        "?" +
        new URLSearchParams({ serverId, epoch }),
      isReceipt,
    );
    if (result.requestId !== requestId)
      throw new RequestFailure("protocol", "保存回执与请求不匹配");
    return result;
  }
  async function taskReceipt(host: Hello, requestId: string) {
    const { serverId, epoch } = host;
    const result = await request(
      "tasks/" +
        encodeURIComponent(requestId) +
        "?" +
        new URLSearchParams({ serverId, epoch }),
      isTaskReceipt,
    );
    if (result.requestId !== requestId)
      throw new RequestFailure("protocol", "任务回执与请求不匹配");
    return result;
  }
  function validPlan(plan: CommitPreview) {
    return (
      !!plan.branch &&
      /^[a-f0-9]{64}$/.test(plan.confirmation) &&
      /^[a-f0-9]{64}$/.test(plan.version) &&
      /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/.test(plan.parent) &&
      plan.tree.length === plan.parent.length &&
      /^[a-f0-9]+$/.test(plan.tree)
    );
  }
  function verifyCommit(
    r: CommitReceipt,
    threadId: string,
    repository: string,
    requestId?: string,
  ) {
    if (
      !validPlan(r.plan) ||
      r.plan.threadId !== threadId ||
      r.plan.repository !== repository ||
      (requestId && requestId !== r.requestId) ||
      (r.candidate !== null &&
        (r.candidate.length !== r.plan.parent.length ||
          !/^[a-f0-9]+$/.test(r.candidate))) ||
      !["pending", "committed", "rejected", "unknown"].includes(r.state) ||
      (r.state === "committed"
        ? !r.oid || r.oid !== r.candidate
        : r.oid !== null)
    )
      throw new RequestFailure("protocol", "提交回执与目标不匹配");
    return r;
  }
  function verifyStage(
    r: StageReceipt,
    threadId: string,
    repository: string,
    id?: string,
  ) {
    if (
      !r.requestId ||
      !r.branch ||
      !r.path ||
      r.threadId !== threadId ||
      r.repository !== repository ||
      (id && id !== r.requestId) ||
      !["applied", "pending", "unknown", "rejected"].includes(r.state) ||
      !/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/.test(r.head) ||
      ![r.key, r.version].every((v) => /^[a-f0-9]{64}$/.test(v))
    )
      throw new RequestFailure("protocol", "暂存回执与目标不符");
    return r;
  }
  function verifyPushPlan(
    p: PushPreview,
    threadId: string,
    repository: string,
  ) {
    if (
      !p.remote ||
      !p.endpoint ||
      !p.branch ||
      p.threadId !== threadId ||
      p.repository !== repository ||
      !/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/.test(p.head) ||
      ![p.confirmation, p.identity].every((v) => /^[a-f0-9]{64}$/.test(v))
    )
      throw new RequestFailure("protocol", "无法核对推送预览");
  }
  function verifyPush(
    r: PushReceipt,
    thread: string,
    repository: string,
    id?: string,
  ) {
    verifyPushPlan(r.plan, thread, repository);
    if (
      !r.requestId ||
      (id && r.requestId !== id) ||
      !["pending", "pushed", "rejected", "unknown"].includes(r.state) ||
      (r.state === "pushed") !== (r.code === "ok")
    )
      throw new RequestFailure("protocol", "推送回执与目标不符");
    return r;
  }
  async function saveSettings(
    path: "setup" | "defaults" | "feishu-connection",
    cmd: SaveSetup | SaveDefaults | ConnectionControl,
    csrf: string,
  ) {
    const { requestId, serverId, epoch } = cmd;
    let receipt;
    try {
      receipt = await request(path, isSetupReceipt, cmd, csrf);
    } catch (e) {
      if (
        e instanceof RequestFailure &&
        [
          "session",
          "origin",
          "target",
          "version",
          "workspace",
          "instance",
          "invalid",
          "conflict",
          "reused",
          "closed",
        ].includes(e.code)
      )
        throw e;
      try {
        receipt = await request(
          path +
            "/" +
            requestId +
            "?" +
            new URLSearchParams({ serverId, epoch }),
          isSetupReceipt,
        );
      } catch (cause) {
        if (cause instanceof RequestFailure && cause.code === "closed")
          throw cause;
        throw new RequestFailure(
          "unknown",
          "未能确认保存结果，请重新读取设置。请求编号 " + requestId,
        );
      }
    }
    if (receipt.requestId !== requestId)
      throw new RequestFailure("protocol", "设置回执不匹配");
    return receipt;
  }
  return {
    async previewPush(
      host: Hello,
      threadId: string,
      repository: string,
      remote: string,
    ) {
      const { serverId, epoch, bootId } = host;
      const p = await request(
        "pushes/preview",
        isPushPreview,
        {
          serverId,
          epoch,
          bootId,
          threadId,
          repository,
          remote,
        } satisfies PreviewPush,
        host.csrf,
      );
      verifyPushPlan(p, threadId, repository);
      if (p.remote !== remote)
        throw new RequestFailure("protocol", "推送远端与预览不符");
      return p;
    },
    async confirmPush(host: Hello, plan: PushPreview, requestId: string) {
      const { serverId, epoch, bootId } = host;
      const r = await request(
        "pushes",
        isPushReceipt,
        { serverId, epoch, bootId, requestId, plan } satisfies ConfirmPush,
        host.csrf,
      );
      if (
        (Object.keys(plan) as (keyof PushPreview)[]).some(
          (k) => plan[k] !== r.plan[k],
        )
      )
        throw new RequestFailure("protocol", "推送结果与预览不符");
      return verifyPush(r, plan.threadId, plan.repository, requestId);
    },
    async readPush(
      host: Hello,
      threadId: string,
      repository: string,
      id?: string,
    ) {
      const { serverId, epoch } = host;
      const r = id
        ? await request(
            "pushes/" +
              encodeURIComponent(id) +
              "?" +
              new URLSearchParams({ serverId, epoch }),
            isPushReceipt,
          )
        : (
            await request(
              "pushes?" +
                new URLSearchParams({ serverId, epoch, threadId, repository }),
              isLastPush,
            )
          ).record;
      return r ? verifyPush(r, threadId, repository, id) : null;
    },
    async stage(
      host: Hello,
      selection: Omit<StageChange, "serverId" | "epoch" | "bootId">,
    ) {
      const { serverId, epoch, bootId } = host;
      const result = await request(
        "stages",
        isStageReceipt,
        { serverId, epoch, bootId, ...selection } satisfies StageChange,
        host.csrf,
      );
      if (
        (Object.keys(selection) as (keyof typeof selection)[]).some(
          (k) => result[k] !== selection[k],
        )
      )
        throw new RequestFailure("protocol", "暂存回执与选择不符");
      return verifyStage(
        result,
        selection.threadId,
        selection.repository,
        selection.requestId,
      );
    },
    async readStage(
      host: Hello,
      threadId: string,
      repository: string,
      id?: string,
    ) {
      const { serverId, epoch } = host;
      const r = id
        ? await request(
            "stages/" +
              encodeURIComponent(id) +
              "?" +
              new URLSearchParams({ serverId, epoch }),
            isStageReceipt,
          )
        : (
            await request(
              "stages?" +
                new URLSearchParams({ serverId, epoch, threadId, repository }),
              isLastStage,
            )
          ).record;
      return r ? verifyStage(r, threadId, repository, id) : null;
    },
    async previewCommit(
      host: Hello,
      threadId: string,
      repository: string,
      version: string,
      message: string,
    ) {
      const { serverId, epoch, bootId } = host;
      const p = await request(
        "commits/preview",
        isCommitPreview,
        {
          serverId,
          epoch,
          bootId,
          threadId,
          repository,
          version,
          message,
        } satisfies PreviewCommit,
        host.csrf,
      );
      if (
        !validPlan(p) ||
        p.threadId !== threadId ||
        p.repository !== repository ||
        p.version !== version ||
        p.message !== message
      )
        throw new RequestFailure("protocol", "提交预览与当前内容不匹配");
      return p;
    },
    async confirmCommit(host: Hello, plan: CommitPreview, requestId: string) {
      const { serverId, epoch, bootId } = host;
      const result = await request(
        "commits",
        isCommitReceipt,
        { serverId, epoch, bootId, requestId, plan } satisfies ConfirmCommit,
        host.csrf,
      );
      if (
        (Object.keys(plan) as (keyof CommitPreview)[]).some(
          (key) => plan[key] !== result.plan[key],
        )
      )
        throw new RequestFailure("protocol", "提交回执与预览不匹配");
      return verifyCommit(result, plan.threadId, plan.repository, requestId);
    },
    async readCommit(
      host: Hello,
      threadId: string,
      repository: string,
      id?: string,
    ) {
      const { serverId, epoch } = host;
      const r = id
        ? await request(
            "commits/" +
              encodeURIComponent(id) +
              "?" +
              new URLSearchParams({ serverId, epoch }),
            isCommitReceipt,
          )
        : (
            await request(
              "commits?" +
                new URLSearchParams({ serverId, epoch, threadId, repository }),
              isLastCommit,
            )
          ).record;
      return r ? verifyCommit(r, threadId, repository, id) : null;
    },
    connect,
    taskReceipt,
    async connection(host: Hello) {
      const p = await request("feishu-connection", isFeishuConnection);
      if (
        p.serverId !== host.serverId ||
        p.epoch !== host.epoch ||
        p.bootId !== host.bootId
      )
        throw new RequestFailure("target", "主机已更换，请重新连接");
      return p;
    },
    async replyReports(host: Hello, version: string) {
      const p = await request("feishu-replies", isReplyReports);
      if (
        p.serverId !== host.serverId ||
        p.epoch !== host.epoch ||
        p.bootId !== host.bootId ||
        p.version !== version
      )
        throw new RequestFailure("target", "连接已更换，请刷新");
      return p.items;
    },
    async changeConnection(
      host: Hello,
      page: FeishuConnection,
      operation: "save" | "start" | "stop",
      config: Pick<FeishuConnection, "appId" | "tenant" | "bot">,
      confirmed: boolean,
    ) {
      const { serverId, epoch, bootId, version } = page;
      if (
        serverId !== host.serverId ||
        epoch !== host.epoch ||
        bootId !== host.bootId
      )
        throw new RequestFailure("target", "主机已更换，请重新连接");
      const { appId, tenant, bot } = config;
      return saveSettings(
        "feishu-connection",
        {
          serverId,
          epoch,
          bootId,
          version,
          requestId: crypto.randomUUID(),
          operation:
            operation === "start" && host.capabilities.includes("feishu.reply")
              ? host.capabilities.includes("feishu.cards")
                ? "startCards"
                : "startReply"
              : operation,
          appId,
          tenant,
          bot,
          confirmed,
        },
        host.csrf,
      );
    },
    async restartReplay(host: Hello, batch: string) {
      const { serverId, epoch, bootId } = host,
        requestId = crypto.randomUUID();
      const result = await request(
        "feishu-restart",
        isReplayStarted,
        { serverId, epoch, bootId, requestId, batch } satisfies RestartReplay,
        host.csrf,
      );
      if (result.requestId !== requestId || result.batch === batch)
        throw new RequestFailure("protocol", "请刷新收件箱核对本次回放");
      return result.batch;
    },
    async replayLinks(host: Hello) {
      const page = await request("feishu-links", isReplayLinks);
      if (
        page.serverId !== host.serverId ||
        page.epoch !== host.epoch ||
        page.bootId !== host.bootId
      )
        throw new RequestFailure("target", "主机已更换，请重新连接");
      return page;
    },
    async updateLink(
      host: Hello,
      page: ReplayLinks,
      chat: ReplayDirect,
      requestId: string,
      change:
        | { operation: "confirm"; code: string }
        | { operation: "cancel" | "revoke" }
        | { operation: "select"; threadId: string | null },
    ) {
      const { serverId, epoch, bootId, version, active: previous } = page;
      if (
        serverId !== host.serverId ||
        epoch !== host.epoch ||
        bootId !== host.bootId
      )
        throw new RequestFailure("target", "主机已更换，请重新连接");
      const { operation } = change;
      const { scope, binding } = chat;
      const result = await request(
        "feishu-links",
        isReplayLinkReceipt,
        {
          serverId,
          epoch,
          bootId,
          version,
          previous,
          requestId,
          scope,
          binding,
          operation,
          ticket:
            operation === "cancel" || operation === "confirm"
              ? chat.ticket
              : null,
          code: operation === "confirm" ? change.code : null,
          threadId: operation === "select" ? change.threadId : null,
        } satisfies UpdateReplayLink,
        host.csrf,
      );
      if (
        result.requestId !== requestId ||
        result.scope !== scope ||
        result.operation !== operation
      )
        throw new RequestFailure("protocol", "单聊关联回执与请求不符");
      return result;
    },
    async linkReceipt(host: Hello, requestId: string) {
      const { serverId, epoch } = host;
      const result = await request(
        "feishu-links/" +
          encodeURIComponent(requestId) +
          "?" +
          new URLSearchParams({ serverId, epoch }),
        isReplayLinkReceipt,
      );
      if (result.requestId !== requestId)
        throw new RequestFailure("protocol", "单聊关联回执编号不符");
      return result;
    },
    async feishuInbox(host: Hello) {
      const page = host.capabilities.includes("feishu.review")
        ? await request("feishu-inbox", isLiveInbox)
        : await request(
            host.capabilities.includes("feishu.links")
              ? "feishu?links=true"
              : "feishu",
            isReplayInbox,
          );
      if (
        page.serverId !== host.serverId ||
        page.epoch !== host.epoch ||
        page.bootId !== host.bootId
      )
        throw new RequestFailure("target", "主机已更换，请重新连接");
      return page;
    },
    async reviewMessage(
      host: Hello,
      item: ReplayItem,
      decision: "enqueue" | "cancel",
      requestId: string,
      connectionVersion?: string,
    ) {
      const live = host.capabilities.includes("feishu.review");
      if (live !== (connectionVersion !== undefined))
        throw new RequestFailure("target", "收件入口已变化，请刷新");
      const { serverId, epoch, bootId } = host;
      const { id, threadId, boundary, queueVersion, version } = item;
      const result = await request(
        live ? "feishu-inbox" : "feishu",
        isReplayReceipt,
        {
          ...(connectionVersion !== undefined ? { connectionVersion } : {}),
          serverId,
          epoch,
          bootId,
          requestId,
          id,
          threadId,
          boundary,
          queueVersion,
          version,
          decision:
            decision === "enqueue" && item.card
              ? "enqueueCard"
              : decision === "enqueue" && item.reply
                ? "enqueueReply"
                : decision,
        } satisfies ReviewReplay,
        host.csrf,
      );
      if (
        result.requestId !== requestId ||
        result.id !== id ||
        result.enqueued !== (decision === "enqueue") ||
        (threadId !== null && result.threadId !== threadId) ||
        (result.enqueued && !result.threadId)
      )
        throw new RequestFailure("protocol", "飞书收件回执与请求不符");
      return result;
    },
    async inboxReceipt(host: Hello, requestId: string) {
      const { serverId, epoch } = host;
      const result = await request(
        (host.capabilities.includes("feishu.review")
          ? "feishu-inbox/"
          : "feishu/") +
          encodeURIComponent(requestId) +
          "?" +
          new URLSearchParams({ serverId, epoch }),
        isReplayReceipt,
      );
      if (result.requestId !== requestId)
        throw new RequestFailure("protocol", "收件回执编号不符");
      return result;
    },
    async closeRequest(host: Hello, requestId: string) {
      const { serverId, epoch, bootId } = host;
      if (!host.capabilities.includes("requests.close"))
        throw new RequestFailure("protocol", "此主机不支持关闭请求");
      const status = await request(
        "requests/close",
        isRequestStatus,
        { serverId, epoch, bootId, requestId } satisfies CloseRequest,
        host.csrf,
      );
      if (status.requestId !== requestId)
        throw new RequestFailure(
          "protocol",
          "关闭结果与请求编号不匹配，请查询原请求",
        );
      return status.closed;
    },
    async changes(
      host: Hello,
      selection: Omit<ReadChanges, "serverId" | "epoch" | "bootId">,
    ) {
      const { serverId, epoch, bootId } = host;
      const body: ReadChanges = { ...selection, serverId, epoch, bootId };
      const result = await request("changes", isGitChanges, body, host.csrf);
      const pick = selection.selection;
      if (
        pick &&
        (result.version !== pick.version ||
          (pick.window?.digest && pick.window.digest !== result.digest))
      )
        throw new RequestFailure(
          "workspace",
          "检出或补丁已变化，请刷新变更列表",
        );
      if (pick?.window) {
        const part = result.window;
        const valid = part
          ? part.page === pick.window.page &&
            Number(part.pages) > Number(part.page) &&
            Number(part.firstRow) > 0 &&
            Number(part.firstRow) <= Number(part.lastRow) &&
            Number(part.lastRow) <= Number(part.totalRows) &&
            !!result.digest &&
            !!(result.patch || result.limited)
          : pick.window.page === "0" && !result.patch && !!result.limited;
        if (!valid)
          throw new RequestFailure(
            "protocol",
            "补丁分段与请求不匹配，请刷新变更列表",
          );
      }
      return result;
    },
    async worktrees(host: Hello) {
      const { serverId, epoch, bootId } = host;
      const result = await request(
        "worktrees",
        isTreeList,
        { serverId, epoch, bootId } satisfies TreeQuery,
        host.csrf,
      );
      if (
        result.serverId !== serverId ||
        result.epoch !== epoch ||
        result.bootId !== bootId
      )
        throw new RequestFailure("protocol", "工作树列表与主机不匹配");
      return result.entries;
    },
    async cleanup(host: Hello, tree: TreeEntry, requestId: string) {
      const { serverId, epoch, bootId } = host;
      const { threadId, repository, path, head, branch, confirmation } = tree;
      if (!confirmation || !host.capabilities.includes("git.cleanup"))
        throw new RequestFailure("invalid", "请重新预览清理范围");
      const body = {
        serverId,
        epoch,
        bootId,
        requestId,
        threadId,
        repository,
        path,
        head,
        branch,
        confirmation,
      } satisfies ConfirmCleanup;
      const r = await request("cleanups", isCleanupReceipt, body, host.csrf);
      if (
        r.requestId !== requestId ||
        r.threadId !== threadId ||
        r.repository !== repository ||
        r.head !== head ||
        r.branch !== branch ||
        r.path !== path
      )
        throw new RequestFailure("protocol", "清理回执不匹配");
      return r;
    },
    async readCleanup(
      host: Hello,
      threadId: string,
      repository: string,
      id?: string,
    ) {
      if (!id) return null;
      const { serverId, epoch } = host;
      const r = await request(
        "cleanups/" +
          encodeURIComponent(id) +
          "?" +
          new URLSearchParams({ serverId, epoch }),
        isCleanupReceipt,
      );
      if (
        r.requestId !== id ||
        r.threadId !== threadId ||
        r.repository !== repository
      )
        throw new RequestFailure("protocol", "清理回执不匹配");
      return r;
    },
    async terminal(host: Hello, threadId: string, id?: string) {
      const { serverId, epoch } = host;
      const { record } = await request(
        "terminals?" +
          new URLSearchParams({
            serverId,
            epoch,
            threadId,
            ...(id ? { id } : {}),
          }),
        isLastTerminal,
      );
      if (record && (record.threadId !== threadId || (id && record.id !== id)))
        throw new RequestFailure("protocol", "终端目标不一致");
      return record;
    },
    async changeTerminal(
      host: Hello,
      target: Omit<TerminalCommand, "serverId" | "bootId" | "epoch">,
      end = false,
    ) {
      const { serverId, bootId, epoch } = host;
      const body = { ...target, serverId, bootId, epoch };
      const result = await request(
        end ? "terminals/end" : "terminals",
        isTerminalView,
        body,
        host.csrf,
      );
      if (
        result.id !== body.requestId ||
        result.bootId !== bootId ||
        result.threadId !== body.threadId ||
        result.path !== body.path ||
        result.repository !== (body.repository ?? null)
      )
        throw new RequestFailure("protocol", "终端回执不匹配");
      return result;
    },
    async skills(host: Hello, threadId: string, key?: string) {
      const body = {
        ...attachmentTarget(host, threadId),
        key,
      } satisfies SkillQuery;
      const result = await request("skills", isSkillCatalog, body, host.csrf);
      if (
        key ? result.file?.attachment?.skill?.key !== key : result.file !== null
      )
        throw new RequestFailure("protocol", "技能版本不匹配");
      return result;
    },
    async upload(host: Hello, threadId: string, file: File) {
      if (!file.size || file.size > 2097152)
        throw new RequestFailure("limit", "文件为空或超过 2 MiB");
      const bytes = new Uint8Array(await file.arrayBuffer());
      const digest = await sha256(bytes);
      const target = attachmentTarget(host, threadId);
      const query = {
        ...target,
        name: file.name,
        size: String(bytes.length),
        digest,
      } satisfies UploadAttachment;
      const result = await request(
        "attachments?" + new URLSearchParams(query),
        isProjectFile,
        bytes,
        host.csrf,
      );
      const expected = await sha256(
        new TextEncoder().encode([threadId, file.name, digest, ""].join("\0")),
      );
      if (
        result.version !== expected ||
        result.digest !== digest ||
        result.path !== file.name ||
        result.attachment?.size !== query.size ||
        result.diff ||
        result.repository ||
        result.original ||
        !["text/plain", "image/jpeg", "image/png"].includes(
          result.attachment.mime,
        )
      )
        throw new RequestFailure("protocol", "上传回执与附件不符");
      return result;
    },
    async previewAttachment(host: Hello, threadId: string, file: ProjectFile) {
      const body = {
        ...attachmentTarget(host, threadId),
        file,
      } satisfies AttachmentPreview;
      const res = await exchange("attachments/preview", body, host.csrf);
      const meta = file.attachment;
      if (
        !meta ||
        !["text/plain", "image/jpeg", "image/png"].includes(meta.mime) ||
        res.headers.get("content-type") !== meta.mime ||
        res.headers.get("content-length") !== meta.size ||
        Number(meta.size) > 2097152
      )
        throw new RequestFailure("protocol", "预览类型或大小与附件不符");
      const bytes = new Uint8Array(await res.arrayBuffer());
      if (
        String(bytes.length) !== meta.size ||
        (await sha256(bytes)) !== file.digest
      )
        throw new RequestFailure("protocol", "预览与附件内容不符");
      return new Blob([bytes], { type: meta.mime });
    },
    async files(
      host: Hello,
      selection: Omit<ReadFiles, "serverId" | "epoch" | "bootId">,
    ) {
      const { serverId, epoch, bootId } = host;
      const body: ReadFiles = { ...selection, serverId, epoch, bootId };
      const page = await request("files", isFilePage, body, host.csrf);
      if (selection.version && page.version !== selection.version)
        throw new RequestFailure("workspace", "文件已变化，请刷新后重新选择");
      return page;
    },
    async nativeCatalog(
      host: Hello,
      instance: string,
      project: string,
    ): Promise<NativeList> {
      const { serverId, epoch, bootId } = host;
      return request(
        "native-history",
        isNativeList,
        { serverId, epoch, bootId, instance, project } satisfies NativeQuery,
        host.csrf,
      );
    },
    async nativeHistory(
      instance: string,
      project: string,
    ): Promise<NativeList> {
      return request(
        "native-history?" + new URLSearchParams({ instance, project }),
        isNativeList,
      );
    },
    async task(
      host: Hello,
      action: TaskAction,
      requestId: string = crypto.randomUUID(),
      goalVersion?: string,
    ) {
      const { serverId, epoch, bootId } = host;
      const input = action.kind === "control" ? action.operation : action;
      if (
        "prompt" in input &&
        input.prompt != null &&
        new TextEncoder().encode(input.prompt).length > 8192
      )
        throw new RequestFailure(
          "invalid",
          "任务内容最多 8192 字节，请缩短后发送",
        );
      const cmd: TaskCommand = {
        serverId,
        epoch,
        bootId,
        requestId,
        action,
        ...(goalVersion ? { goalVersion } : {}),
      };
      if (new TextEncoder().encode(JSON.stringify(cmd)).length > 65536)
        throw new RequestFailure("invalid", "请求过长，请缩短后提交");
      try {
        const result = await request("tasks", isTaskReceipt, cmd, host.csrf);
        if (result.requestId !== requestId)
          throw new RequestFailure("protocol", "任务回执与请求不匹配");
        return result;
      } catch (e) {
        if (
          e instanceof RequestFailure &&
          [
            "conflict",
            "attachment",
            "instance",
            "workspace",
            "target",
            "session",
            "origin",
            "invalid",
            "reused",
            "closed",
          ].includes(e.code)
        )
          throw e;
        try {
          return await taskReceipt(host, requestId);
        } catch (lookupError) {
          if (
            lookupError instanceof RequestFailure &&
            lookupError.code === "closed"
          )
            throw lookupError;
          throw new RequestFailure(
            "unknown",
            "尚未确认结果，请查询原请求。请求编号 " + requestId,
          );
        }
      }
    },
    async pair(code: string) {
      await request("pair", empty, { code } satisfies Pair);
      return connect();
    },
    logout: (host: Hello) => request("logout", empty, {}, host.csrf),
    async fork(source: string, anchor: string, side: boolean) {
      const p = await request(
        "fork?" + new URLSearchParams({ source, anchor, side: String(side) }),
        isForkPreview,
      );
      if (p.source !== source || p.anchor !== anchor || p.side !== side)
        throw new RequestFailure("protocol", "分叉点已变化，请重新预览");
      return p;
    },
    handoff: (options: {
      threadId: string;
      instance?: string;
      model: string;
      supervised: boolean;
      fresh?: boolean;
    }) =>
      request(
        "handoff?" +
          new URLSearchParams({
            threadId: options.threadId,
            ...(options.instance ? { instance: options.instance } : {}),
            model: options.model,
            supervised: String(options.supervised),
            fresh: String(options.fresh ?? false),
          }),
        isHandoffPreview,
      ),
    recipient: (instance?: string) =>
      request(
        "recipient" + (instance ? "?" + new URLSearchParams({ instance }) : ""),
        isRecipientView,
      ),
    settings: () => request("settings", isSettings),
    agents: () => request("agents", isAgentList),
    async agentModels(host: Hello, instance: string) {
      const { serverId, epoch, bootId } = host;
      const data = await request(
        "agent-models",
        isModelList,
        { serverId, epoch, bootId, instance } satisfies ModelQuery,
        host.csrf,
      );
      if (data.instance !== instance)
        throw new RequestFailure("protocol", "模型列表与所选实例不符");
      return data.models;
    },
    defaults: () => request("defaults", isDefaultsList),
    saveDefaults(host: Hello, config: CodexDefaults) {
      const { serverId, epoch, bootId } = host;
      return saveSettings(
        "defaults",
        { serverId, epoch, bootId, requestId: crypto.randomUUID(), config },
        host.csrf,
      );
    },
    setup: (project: string, source: string) =>
      request(
        "setup?" + new URLSearchParams({ project, source }),
        isSetupConfigView,
      ),
    async saveSetup(
      host: Hello,
      project: string,
      source: string,
      config: SetupConfigView,
    ) {
      const { serverId, epoch, bootId } = host,
        requestId = crypto.randomUUID();
      const cmd: SaveSetup = {
        serverId,
        epoch,
        bootId,
        requestId,
        project,
        source,
        config,
      };
      if (new TextEncoder().encode(JSON.stringify(cmd)).length > 65536)
        throw new RequestFailure("invalid", "初始化设置过长");
      return saveSettings("setup", cmd, host.csrf);
    },
    repositories: (path: string) =>
      request(
        "repositories?" + new URLSearchParams({ path }),
        isRepositoryList,
      ),
    directories: (path: string) =>
      request("directories?" + new URLSearchParams({ path }), isDirectories),
    async add(host: Hello, expectedVersion: string, path: string) {
      const cmd: AddProject = {
        requestId: crypto.randomUUID(),
        serverId: host.serverId,
        epoch: host.epoch,
        expectedVersion,
        path,
      };
      try {
        const result = await request("commands", isReceipt, cmd, host.csrf);
        if (result.requestId !== cmd.requestId)
          throw new RequestFailure("protocol", "保存回执与请求不匹配");
        return result;
      } catch (e) {
        if (
          e instanceof RequestFailure &&
          [
            "version",
            "path",
            "target",
            "session",
            "origin",
            "duplicate",
            "closed",
            "reused",
            "invalid",
          ].includes(e.code)
        )
          throw e;
        // The server may have committed before the response was lost. Never resend a write here.
        try {
          return await receipt(cmd);
        } catch (cause) {
          if (
            cause instanceof RequestFailure &&
            ["session", "closed"].includes(cause.code)
          )
            throw cause;
          throw new RequestFailure(
            "unknown",
            "保存结果尚未确认，请刷新项目列表核对。请求编号 " + cmd.requestId,
          );
        }
      }
    },
  };
}
