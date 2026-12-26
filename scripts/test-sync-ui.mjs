// Hosted Windows only. The fixture uses the real preferences components and synthetic IPC.
import assert from "node:assert/strict";
import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { build, preview } from "vite";

const {
  GITHUB_ACTIONS,
  RUNNER_ENVIRONMENT,
  RUNNER_OS,
  RUNNER_TEMP,
  PLAYWRIGHT_MODULE,
} = process.env;
if (
  GITHUB_ACTIONS !== "true" ||
  RUNNER_ENVIRONMENT !== "github-hosted" ||
  RUNNER_OS !== "Windows"
)
  throw new Error("Hosted Windows required");
const { chromium } = await import(pathToFileURL(PLAYWRIGHT_MODULE).href);
const out = join(RUNNER_TEMP, "paste3000-sync-ui");
await mkdir(out);
// Build first so the initial navigation includes UnoCSS for the lazy preferences chunk.
const outDir = join(RUNNER_TEMP, "paste3000-sync-build");
await build({
  build: {
    emptyOutDir: false,
    outDir,
    rollupOptions: { input: resolve("scripts/sync-fixture/index.html") },
    target: "esnext",
  },
  publicDir: false,
});
const server = await preview({
  build: { outDir },
  preview: { host: "127.0.0.1", port: 0, strictPort: false },
});
const base = `http://127.0.0.1:${server.httpServer.address().port}`;
const browser = await chromium.launch({ channel: "msedge", headless: true });
const proofs = [];
let stage = "setup";
try {
  for (const zh of [false, true]) {
    const lang = zh ? "zh" : "en";
    const width = zh ? 430 : 830;
    const t = (cn, en) => (zh ? cn : en);
    const page = await browser.newPage({ viewport: { height: 980, width } });
    page.setDefaultTimeout(12000);
    const button = (cn, en) =>
      page.getByRole("button", {
        exact: true,
        name:
          zh && cn.length === 2
            ? new RegExp(`^${cn[0]}\\s*${cn[1]}$`)
            : t(cn, en),
      });
    const field = (key) => page.locator(`#sync-${key}`);
    let errors = 0,
      external = 0;
    page.on("pageerror", () => {
      errors++;
    });
    await page.route("**/*", (route) => {
      const url = new URL(route.request().url());
      if (url.origin === base || ["data:", "blob:"].includes(url.protocol))
        return route.continue();
      external++;
      return route.abort();
    });
    stage = `${lang}-mount`;
    await page.goto(`${base}/scripts/sync-fixture/index.html?${lang}`);
    await page.getByText(t("设备同步", "Device sync"), { exact: true }).click();
    await field("endpoint").waitFor();
    const choose = async (name) => {
      await page.locator(".ant-select").first().click();
      await page
        .locator(".ant-select-item-option-content")
        .getByText(name, { exact: true })
        .or(
          page
            .locator(".ant-select-item-option-content")
            .filter({ hasText: new RegExp(`^${name}$`) }),
        )
        .first()
        .click();
    };
    stage = `${lang}-providers`;
    await field("password").fill("discard-on-change");
    await choose("S3");
    await field("bucket").waitFor();
    await field("secret").fill("discard-on-change");
    await choose("Google Drive");
    await field("clientId").fill("synthetic.apps.googleusercontent.com");
    await field("passphrase").fill("synthetic passphrase");
    await field("repeat").fill("synthetic passphrase");
    await button("在浏览器授权", "Authorize in browser").click();
    await button("取消并断开", "Cancel and disconnect").click();
    await choose("WebDAV");
    assert.equal(await field("password").inputValue(), "");
    assert.equal(await field("passphrase").inputValue(), "");
    stage = `${lang}-connect`;
    await field("endpoint").fill("https://example.invalid/folder/");
    await field("username").fill("synthetic");
    await field("password").fill("fixture only");
    await field("passphrase").fill("synthetic passphrase");
    await field("repeat").fill("different");
    const connect = button("打开本地加密队列", "Open encrypted queue");
    assert.equal(await connect.isEnabled(), false);
    await field("repeat").fill("synthetic passphrase");
    await connect.click();
    const timer = page.getByRole("switch");
    await timer.waitFor();
    assert.equal(await timer.getAttribute("aria-checked"), "false");
    const peer = page.getByPlaceholder(
      t("粘贴另一台设备的 ID", "Enter the other device ID"),
    );
    await peer.fill("392cb696-f32e-443f-b276-86166bf2eff5");
    await button("配对", "Pair").click();
    await timer.click();
    await page.locator("[role=switch][aria-checked=true]").waitFor();
    stage = `${lang}-selection`;
    await button("加载分组", "Load groups").click();
    await choose("Test notes");
    assert.equal(await page.getByText("Hidden group").count(), 0);
    await button("预览当前安全文本", "Review eligible text").click();
    await page.getByText("Selected synthetic text").click();
    assert.equal(await page.getByText("Excluded OCR").count(), 0);
    await button("确认加入待发队列", "Review and queue").click();
    await page
      .getByText(t("待发 1 · 待审 0", "Queued 1 · To review 0"), {
        exact: true,
      })
      .waitFor();
    stage = `${lang}-cancel-second-enqueue`;
    const sample = page.getByRole("checkbox", {
      name: "Selected synthetic text",
    });
    assert.equal(await sample.count(), 0);
    await button("加载分组", "Load groups").click();
    await choose("Test notes");
    await button("预览当前安全文本", "Review eligible text").click();
    await page.getByText("Selected synthetic text").click();
    assert.ok(await sample.isChecked());
    await button("确认加入待发队列", "Review and queue").click();
    await page
      .getByText(
        t(
          "已取消加入队列，勾选已保留。",
          "Queueing cancelled. Your selection is unchanged.",
        ),
        { exact: true },
      )
      .waitFor();
    assert.ok(await sample.isChecked());
    assert.equal(
      await page
        .getByText(t("待发 1 · 待审 0", "Queued 1 · To review 0"), {
          exact: true,
        })
        .count(),
      1,
    );
    await page.getByText("Selected synthetic text").click();
    stage = `${lang}-retry`;
    await button("立即同步", "Sync now").click();
    await page
      .getByText(zh ? /远端未确认/ : /No remote confirmation/)
      .waitFor();
    await button("立即同步", "Sync now").click();
    await page
      .getByText(t("待发 0 · 待审 1", "Queued 0 · To review 1"), {
        exact: true,
      })
      .waitFor();
    stage = `layout-${lang}`;
    const dialog = page.getByRole("dialog");
    const device = page.getByText("ec6d9196-8cf6-486c-ad23-70e243dcb090", {
      exact: true,
    });
    const spacing = await device.evaluate((el) => {
      const box = el.getBoundingClientRect();
      const before = el.previousElementSibling.getBoundingClientRect();
      const after = el.nextElementSibling.getBoundingClientRect();
      return Math.floor(
        Math.min(box.top - before.bottom, after.top - box.bottom),
      );
    });
    assert.ok(
      spacing >= 6,
      "The device ID must have its own line and separation",
    );
    const gap = await timer.evaluate((el) =>
      Number.parseFloat(getComputedStyle(el.parentElement).columnGap),
    );
    assert.ok(gap >= 4, "Timer and label must be separated");
    await dialog.screenshot({
      animations: "disabled",
      path: join(out, `${lang}.png`),
    });
    assert.ok(
      await dialog.evaluate((el) => el.scrollWidth <= el.clientWidth + 1),
    );
    await button("预览并导入一批", "Review one incoming batch").click();
    await button("移除", "Remove").click();
    await button("断开连接", "Disconnect").click();
    await field("endpoint").waitFor();
    assert.equal(await field("password").inputValue(), "");
    const ops = await page.evaluate(() => window.syncCalls);
    assert.deepEqual(ops, [
      "status",
      "connect",
      "disconnect",
      "connect",
      "pair",
      "automatic",
      "enqueue",
      "enqueue",
      "run",
      "run",
      "review",
      "revoke",
      "disconnect",
    ]);
    assert.equal(errors + external, 0);
    proofs.push({
      cancelledSelectionRetained: true,
      errors,
      external,
      gap,
      lang,
      ops,
      spacing,
      syntheticIPC: true,
      width,
    });
    await page.close();
  }
  await writeFile(join(out, "ui.json"), JSON.stringify(proofs));
  process.stdout.write(
    "PASS 2 languages, provider switching, cancel, pairing, queue, retry, review and disconnect\n",
  );
} catch {
  throw new Error(`Sync preferences fixture failed at ${stage}`);
} finally {
  await browser.close();
  await server.close();
}
