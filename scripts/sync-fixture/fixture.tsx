import {
  mockConvertFileSrc,
  mockIPC,
  mockWindows,
} from "@tauri-apps/api/mocks";
import { ConfigProvider, theme } from "antd";
import { createRoot } from "react-dom/client";
import type { SyncRequest, SyncStatus } from "../../src/commands";
import i18n from "../../src/i18n";
import { industrialToken } from "../../src/styles/industrialTheme";
import "virtual:uno.css";
import "../../src/styles/global.scss";

const zh = location.search === "?zh";
if (zh) document.documentElement.classList.add("dark");
const log: string[] = [];
const state: SyncStatus = {
  automatic: false,
  connected: false,
  device: "",
  enqueued: null,
  incoming: 0,
  last: "stopped",
  peers: [],
  pending: 0,
  provider: "",
};
const device = "ec6d9196-8cf6-486c-ad23-70e243dcb090";
const row = {
  contentHash: "fixture-hash",
  item: {
    groupId: "source",
    id: "fixture-one",
    kind: "text",
    text: "Selected synthetic text",
  },
  sourceId: "fixture-source",
};
Object.assign(window, {
  __TAURI_OS_PLUGIN_INTERNALS__: { platform: "windows" },
  syncCalls: log,
});
mockWindows("preference");
mockConvertFileSrc("windows");
let cancelLogin: (() => void) | undefined;
mockIPC(
  async (method, args) => {
    if (method === "get_settings") return {};
    if (method === "list_clipboard_groups")
      return [
        { id: "source", isHidden: false, name: "Test notes" },
        { id: "secret", isHidden: true, name: "Hidden group" },
      ];
    if (method === "mcp_preview_items")
      return [
        row,
        {
          ...row,
          item: {
            ...row.item,
            id: "fixture-ocr",
            kind: "imageOcr",
            text: "Excluded OCR",
          },
        },
      ];
    if (method !== "sync_session") throw new Error("Unexpected IPC method");
    const { action } = args as { action: SyncRequest };
    log.push(action.kind);
    let enqueued: boolean | null = null;
    switch (action.kind) {
      case "connect":
        if (action.remote.kind === "drive") {
          await new Promise<void>((resolve) => {
            cancelLogin = resolve;
          });
          break;
        }
        if (
          action.remote.kind === "webDav" &&
          action.remote.endpoint === "https://example.invalid/folder/" &&
          action.passphrase === "synthetic passphrase"
        )
          Object.assign(state, {
            connected: true,
            device,
            last: "connected",
            provider: "webDav",
          });
        break;
      case "pair":
        state.peers = [action.peer];
        break;
      case "revoke":
        state.peers = [];
        break;
      case "automatic":
        state.automatic = action.enabled;
        break;
      case "enqueue":
        enqueued = false;
        if (
          action.items.length === 1 &&
          action.items[0].contentHash === row.contentHash &&
          action.items[0].sourceId === row.sourceId
        ) {
          // Simulate approval on the first request. The second is cancelled with the same prior status.
          if (state.pending === 0) {
            state.pending = 1;
            state.last = "queued";
            enqueued = true;
          }
        }
        break;
      case "run":
        if (state.pending && state.last !== "offline") {
          state.last = "offline";
        } else {
          state.last = "review";
          state.pending = 0;
          state.incoming = 1;
        }
        break;
      case "review":
        state.incoming = 0;
        state.last = "received";
        break;
      case "discard":
        state.pending = 0;
        break;
      case "disconnect":
        Object.assign(state, {
          automatic: false,
          connected: false,
          device: "",
          last: "stopped",
          provider: "",
        });
        cancelLogin?.();
        break;
    }
    return { ...structuredClone(state), enqueued };
  },
  { shouldMockEvents: true },
);
await i18n.changeLanguage(zh ? "zh-CN" : "en-US");
const { default: CloudSyncModal } = await import(
  "../../src/pages/Preference/components/CloudSyncModal"
);
const root = document.getElementById("root");
if (!root) throw new Error("Fixture root missing");
createRoot(root).render(
  <ConfigProvider
    theme={{
      algorithm: zh ? theme.darkAlgorithm : theme.defaultAlgorithm,
      cssVar: true,
      hashed: false,
      token: industrialToken(zh ? "dark" : "light"),
    }}
  >
    <CloudSyncModal onClose={() => {}} />
  </ConfigProvider>,
);
