import {
  Alert,
  Button,
  Divider,
  Input,
  Select,
  Switch,
  Typography,
} from "antd";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  type McpReviewedItem,
  type SyncDestination,
  type SyncRequest,
  type SyncStatus,
  syncSession,
} from "@/commands";

interface Props {
  busy: boolean;
  setBusy: (value: boolean) => void;
  items: McpReviewedItem[];
  clearSelection: () => void;
  group?: string;
  children: ReactNode;
}
const providers = { drive: "Google Drive", s3: "S3", webDav: "WebDAV" };
const uuid =
  /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

/** Credentials are cleared on every attempt. The desktop process owns the timer and queue. */
export default function SyncSessionPanel({
  busy,
  setBusy,
  items,
  clearSelection,
  group,
  children,
}: Props) {
  const { i18n } = useTranslation();
  const t = (cn: string, en: string) =>
    i18n.language.startsWith("zh") ? cn : en;
  const [state, setState] = useState<SyncStatus>();
  const [kind, setKind] = useState<SyncDestination["kind"]>("webDav");
  const [form, setForm] = useState<Record<string, string>>({});
  const [peer, setPeer] = useState("");
  const [failed, setFailed] = useState(false);
  const [operation, setOperation] = useState<SyncRequest["kind"]>();
  const ticket = useRef(0);
  const labels: Record<SyncStatus["last"], string> = {
    blocked: t(
      "同步已暂停。请检查来源、隐私设置和资料目录。",
      "Sync paused. Check the source, privacy settings and data folder.",
    ),
    conflict: t(
      "远端内容与本地不符，定时同步已暂停。请检查口令和文件。",
      "Unexpected remote content. Timer paused. Check the passphrase and remote object.",
    ),
    connected: t("会话已准备，尚未传输。", "Session ready. No transfer yet."),
    idle: t("已检查，暂无新记录。", "Checked. No new items."),
    offline: t(
      "远端未确认。检查连接与授权，待发批次已保留。",
      "No remote confirmation. Check access and connectivity. Your queue is saved.",
    ),
    queued: t(
      "已加入加密队列。可立即同步或开启定时同步。",
      "Queued locally. Sync now or enable the timer.",
    ),
    received: t(
      "已完成导入，重复记录已跳过。",
      "Import finished. Duplicates were skipped.",
    ),
    review: t(
      "有新批次等待预览。确认前不会写入历史。",
      "Review incoming text before adding it to history.",
    ),
    stopped: t(
      "已断开。重新连接同一账户和位置可继续处理队列。",
      "Disconnected. Reconnect to the same account and destination to resume.",
    ),
    synced: t(
      "已核对远端密文，发送成功。",
      "Sent and verified against the remote copy.",
    ),
  };
  useEffect(() => {
    const current = ++ticket.current;
    void (async () => {
      try {
        const next = await syncSession({ kind: "status" });
        if (ticket.current === current) setState(next);
      } catch {
        if (ticket.current === current) setFailed(true);
      }
    })();
    return () => {
      ticket.current++;
    };
  }, []);
  async function act(action: SyncRequest) {
    if (busy && action.kind !== "disconnect") return;
    const current = ++ticket.current;
    setFailed(false);
    setBusy(true);
    setOperation(action.kind);
    if (action.kind === "connect" || action.kind === "disconnect") setForm({});
    try {
      const next = await syncSession(action);
      if (current !== ticket.current) return;
      setState(next);
      if (
        !next.connected ||
        (action.kind === "enqueue" && next.enqueued === true)
      )
        clearSelection();
      if (!next.connected || action.kind === "pair") setPeer("");
    } catch {
      if (current === ticket.current) setFailed(true);
    } finally {
      if (current === ticket.current) {
        setBusy(false);
        setOperation(undefined);
      }
    }
  }
  const value = (key: string) => form[key] ?? "";
  function field(
    key: string,
    label: string,
    secret = false,
    placeholder?: string,
  ) {
    const Widget = secret ? Input.Password : Input;
    return (
      <label className="flex flex-col gap-1" htmlFor={`sync-${key}`} key={key}>
        <span>{label}</span>
        <Widget
          aria-label={label}
          autoComplete={secret ? "new-password" : "off"}
          disabled={busy}
          id={`sync-${key}`}
          maxLength={key === "repeat" || key === "passphrase" ? 128 : 2048}
          onChange={(event) => setForm({ ...form, [key]: event.target.value })}
          placeholder={placeholder}
          spellCheck={false}
          value={value(key)}
        />
      </label>
    );
  }
  const destination = (): SyncDestination => {
    if (kind === "drive")
      return {
        clientId: value("clientId").trim(),
        clientSecret: value("clientSecret"),
        kind,
      };
    const endpoint = value("endpoint").trim();
    if (kind === "s3")
      return {
        bucket: value("bucket").trim(),
        endpoint,
        keyId: value("keyId").trim(),
        kind,
        region: value("region").trim(),
        secret: value("secret"),
        sessionToken: value("sessionToken") || undefined,
      };
    return {
      endpoint,
      kind,
      password: value("password"),
      username: value("username"),
    };
  };
  const passphrase = value("passphrase");
  const size = new TextEncoder().encode(passphrase).length;
  const mismatch = value("repeat") !== passphrase;
  const valid =
    size >= 12 &&
    size <= 128 &&
    !mismatch &&
    (kind === "drive"
      ? value("clientId").trim().endsWith(".apps.googleusercontent.com")
      : value("endpoint").trim().startsWith("https://") &&
        (kind === "webDav"
          ? ["username", "password"]
          : ["region", "bucket", "keyId", "secret"]
        ).every((k) => value(k).trim()));
  const stop = (
    <Button
      disabled={operation === "disconnect"}
      onClick={() => act({ kind: "disconnect" })}
    >
      {busy
        ? t("取消并断开", "Cancel and disconnect")
        : t("断开连接", "Disconnect")}
    </Button>
  );
  const refresh = (
    <Button disabled={busy} onClick={() => act({ kind: "status" })}>
      {t("刷新状态", "Refresh status")}
    </Button>
  );
  const error = failed && (
    <Alert
      showIcon
      title={t(
        "操作未完成。请检查配置、口令和连接。",
        "Action failed. Check the settings, passphrase and connection.",
      )}
      type="error"
    />
  );
  if (!state)
    return (
      <>
        {error}
        {failed ? refresh : t("正在读取设备状态…", "Loading session…")}
      </>
    );
  if (!state.connected)
    return (
      <>
        {error}
        <Typography.Text type="secondary">
          {t(
            "两台设备使用相同的云端位置和独立加密口令。只同步经你确认的文本。凭据仅在本次运行中使用。",
            "Use the same destination and separate passphrase on both devices. Only approved text is sent. Credentials stay in this session.",
          )}
        </Typography.Text>
        <Select
          aria-label={t("存储服务", "Storage service")}
          disabled={busy}
          onChange={(v) => {
            setForm({});
            setKind(v);
            setFailed(false);
          }}
          options={Object.entries(providers).map(([value, label]) => ({
            label,
            value,
          }))}
          value={kind}
        />
        {kind === "drive" ? (
          <>
            <Typography.Text>
              {t(
                "使用 Google 桌面应用凭据。浏览器将请求应用数据目录权限，不读取个人文件。",
                "Use a Google Desktop client. Consent is limited to the application data folder.",
              )}
            </Typography.Text>
            {field(
              "clientId",
              t("桌面客户端 ID", "Desktop client ID"),
              false,
              "….apps.googleusercontent.com",
            )}
            {field(
              "clientSecret",
              t("客户端密钥（如有）", "Client secret (if supplied)"),
              true,
            )}
          </>
        ) : (
          <>
            {field(
              "endpoint",
              kind === "webDav"
                ? t("已有 WebDAV 文件夹", "Existing WebDAV folder")
                : t("S3 服务地址（路径式）", "S3 endpoint (path style)"),
              false,
              kind === "webDav"
                ? "https://example.org/dav/notes/"
                : "https://s3.example.org",
            )}
            {kind === "webDav" ? (
              <>
                {field("username", t("用户名", "User name"))}
                {field("password", t("应用密码", "App password"), true)}
              </>
            ) : (
              <>
                <div className="grid grid-cols-2 gap-3">
                  {field("bucket", t("存储桶", "Bucket"))}
                  {field("region", t("区域", "Region"))}
                </div>
                {field("keyId", "Access key ID")}
                {field("secret", "Secret access key", true)}
                {field(
                  "sessionToken",
                  t("会话令牌（可选）", "Session token (optional)"),
                  true,
                )}
              </>
            )}
          </>
        )}
        {field(
          "passphrase",
          t(
            "独立加密口令（12–128 字节）",
            "Encryption passphrase (12–128 bytes)",
          ),
          true,
        )}
        {field("repeat", t("再次输入口令", "Repeat passphrase"), true)}
        {value("repeat") && mismatch && (
          <Typography.Text type="danger">
            {t("两次口令不一致", "Passphrases do not match")}
          </Typography.Text>
        )}
        <div className="flex flex-wrap gap-2">
          <Button
            disabled={!valid || busy}
            loading={busy}
            onClick={() =>
              act({ kind: "connect", passphrase, remote: destination() })
            }
            type="primary"
          >
            {kind === "drive"
              ? t("在浏览器授权", "Authorize in browser")
              : t("打开本地加密队列", "Open encrypted queue")}
          </Button>
          {busy && stop}
        </div>
        {busy && (
          <Typography.Text role="status">
            {kind === "drive"
              ? t(
                  "请在系统浏览器中完成授权。",
                  "Complete sign-in in your browser.",
                )
              : t("请确认同步位置。", "Confirm your sync destination.")}
          </Typography.Text>
        )}
      </>
    );
  return (
    <>
      {error}
      <div className="flex flex-wrap items-center gap-2">
        <Typography.Text strong>
          {state.provider && providers[state.provider]}
        </Typography.Text>
        <span>
          {t("待发", "Queued")} {state.pending} · {t("待审", "To review")}{" "}
          {state.incoming}
        </span>
        <span className="flex-1" />
        {refresh}
        {stop}
      </div>
      <Typography.Text role="status">
        {state.enqueued === false
          ? t(
              "已取消加入队列，勾选已保留。",
              "Queueing cancelled. Your selection is unchanged.",
            )
          : labels[state.last]}
      </Typography.Text>
      <div className="flex flex-wrap items-center gap-2">
        <Switch
          aria-label={t("定时同步", "Scheduled sync")}
          checked={state.automatic}
          disabled={busy}
          onChange={(enabled) => act({ enabled, kind: "automatic" })}
        />
        <span>
          {t(
            "本次运行每分钟同步已审核批次",
            "Sync reviewed batches every minute this session",
          )}
        </span>
        <Button
          disabled={busy}
          loading={operation === "run"}
          onClick={() => act({ kind: "run" })}
          type="primary"
        >
          {t("立即同步", "Sync now")}
        </Button>
      </div>
      <Typography.Text type="secondary">
        {t(
          "关闭设置后定时同步仍会继续。断开或退出应用会停止同步。",
          "The timer continues when you close settings. Disconnect or quit to stop it.",
        )}
      </Typography.Text>
      <Divider className="my-1!" />
      <Typography.Text strong>
        {t("本机设备 ID", "This device ID")}
      </Typography.Text>
      <Typography.Text className="select-text break-all font-mono">
        {state.device}
      </Typography.Text>
      <Typography.Text type="secondary">
        {t(
          "两端互填设备 ID 才能双向接收。移除只停止本机收件，不会删除云端文件或更改共享口令。",
          "Enter each device ID on the other device to receive both ways. Removing a peer stops local receipt only. Cloud files and the shared passphrase are unchanged.",
        )}
      </Typography.Text>
      <div className="flex items-center gap-2">
        <Input
          aria-label={t("对端设备 ID", "Peer device ID")}
          disabled={busy}
          onChange={(e) => setPeer(e.target.value.trim())}
          placeholder={t("粘贴另一台设备的 ID", "Enter the other device ID")}
          value={peer}
        />
        <Button
          disabled={
            busy ||
            !uuid.test(peer) ||
            peer === state.device ||
            state.peers.includes(peer)
          }
          onClick={() => act({ kind: "pair", peer })}
        >
          {t("配对", "Pair")}
        </Button>
      </div>
      {state.peers.map((id) => (
        <div className="flex items-center gap-2" key={id}>
          <span className="min-w-0 flex-1 break-all font-mono">{id}</span>
          <Button
            disabled={busy}
            onClick={() => act({ kind: "revoke", peer: id })}
          >
            {t("移除", "Remove")}
          </Button>
        </div>
      ))}
      {children}
      <div className="flex flex-wrap gap-2">
        <Button
          disabled={busy || !items.length}
          onClick={() => act({ items, kind: "enqueue" })}
        >
          {t("确认加入待发队列", "Review and queue")}
        </Button>
        <Button
          disabled={busy || !state.incoming}
          onClick={() => act({ kind: "review", targetGroupId: group ?? null })}
        >
          {t("预览并导入一批", "Review one incoming batch")}
        </Button>
        <Button
          disabled={busy || !state.pending}
          onClick={() => act({ kind: "discard" })}
        >
          {t("放弃未发队首", "Discard unsent head")}
        </Button>
      </div>
      <Typography.Text type="secondary">
        {t(
          "每批最多 8 条，每条最多 512 字节。未选分组时导入未分组。",
          "Up to eight items per batch, 512 bytes each. Without a selected group, imports are ungrouped.",
        )}
      </Typography.Text>
    </>
  );
}
