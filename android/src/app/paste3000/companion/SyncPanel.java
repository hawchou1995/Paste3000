package app.paste3000.companion;

import android.app.AlertDialog;
import android.app.Dialog;
import android.content.Intent;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.text.InputType;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import java.nio.charset.StandardCharsets;
import java.text.DateFormat;
import java.util.ArrayList;
import java.util.Date;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Device sync UI. Every queue and network call runs on the background executor;
 * no credentials, passphrases, or plaintext are logged or persisted here.
 */
final class SyncPanel {
    private static final int MAX_ITEMS = 8;
    private static final int MAX_ITEM_BYTES = 512;
    private static final int MATCH = ViewGroup.LayoutParams.MATCH_PARENT;
    private static final int WRAP = ViewGroup.LayoutParams.WRAP_CONTENT;

    private static final int COLOR_BG = 0xFF0E1116;
    private static final int COLOR_CARD = 0xFF1A2028;
    private static final int COLOR_INPUT = 0xFF141A21;
    private static final int COLOR_ACCENT = 0xFFFFD54F;
    private static final int COLOR_TEXT = 0xFFF5F7FA;
    private static final int COLOR_MUTED = 0xFFAAB4C0;
    private static final int COLOR_STROKE = 0xFF33404D;
    private static final int COLOR_ERROR = 0xFFFF8A80;

    private interface IoTask {
        void run() throws Exception;
    }

    private interface FormAction {
        void run(AlertDialog dialog, TextView error);
    }

    private static final class PeerInfo {
        final String id;
        final boolean trusted;
        final long next;
        final boolean waiting;

        PeerInfo(String id, boolean trusted, long next, boolean waiting) {
            this.id = id;
            this.trusted = trusted;
            this.next = next;
            this.waiting = waiting;
        }
    }

    private static final class Snapshot {
        final String device;
        final String kind;
        final String endpoint;
        final String bucket;
        final String region;
        final boolean enabled;
        final long lastRun;
        final int result;
        final int pendingCount;
        final int incomingCount;
        final List<PeerInfo> peers;

        Snapshot(String device, String kind, String endpoint, String bucket, String region,
                 boolean enabled, long lastRun, int result, int pendingCount, int incomingCount,
                 List<PeerInfo> peers) {
            this.device = device;
            this.kind = kind;
            this.endpoint = endpoint;
            this.bucket = bucket;
            this.region = region;
            this.enabled = enabled;
            this.lastRun = lastRun;
            this.result = result;
            this.pendingCount = pendingCount;
            this.incomingCount = incomingCount;
            this.peers = peers;
        }

        boolean hasConfig() {
            return kind != null && !kind.isEmpty();
        }
    }

    private final MainActivity activity;
    private final boolean zh;
    private final ExecutorService io = Executors.newSingleThreadExecutor();
    private final Dialog dialog;
    private final LinearLayout statusContainer;
    private final LinearLayout peersContainer;
    private final EditText peerInput;
    private final Button configButton;
    private final Button refreshButton;
    private final Button syncButton;
    private final Button toggleButton;
    private final Button reconnectButton;
    private final Button sendButton;
    private final Button pairButton;
    private final Button resetButton;
    private final TextView statusView;

    private Snapshot snapshot;
    private boolean loaded;
    private volatile boolean destroyed;
    private DriveLogin driveLogin;
    private String pendingDriveKey;
    private AlertDialog formDialog;

    SyncPanel(MainActivity activity) {
        this.activity = activity;
        this.zh = Locale.getDefault().getLanguage().startsWith("zh");

        ScrollView root = new ScrollView(activity);
        root.setBackgroundColor(COLOR_BG);
        root.setFillViewport(true);
        root.setSaveEnabled(false);
        root.setSaveFromParentEnabled(false);
        root.setFocusableInTouchMode(true);

        LinearLayout content = new LinearLayout(activity);
        content.setOrientation(LinearLayout.VERTICAL);
        content.setPadding(dp(16), dp(16), dp(16), dp(24));
        content.setSaveFromParentEnabled(false);
        root.addView(content, new ScrollView.LayoutParams(MATCH, WRAP));

        TextView title = textView(tr("设备同步", "Device sync"), 24, COLOR_ACCENT, true);
        add(content, title, 0);

        TextView note = textView(tr(
                "离开此界面后，已启用的设备同步仍可在后台运行。系统大约每 15 分钟检查一次，也可能因省电或调度策略延后；在系统设置中强行停止应用会停止同步。应用不会在后台读取剪贴板，只发送你在主界面明确勾选并确认的条目。",
                "After you leave this screen, enabled device sync can keep running in the background. Android checks about every 15 minutes and may delay checks for power or scheduling reasons; force-stopping the app stops sync. The app never reads the clipboard in the background and only sends items you select and confirm in the main list."),
                13, COLOR_MUTED, false);
        note.setLineSpacing(0, 1.15f);
        add(content, note, 6);

        LinearLayout topRow = buttonRow();
        configButton = primaryButton(tr("配置设备同步", "Configure device sync"));
        configButton.setOnClickListener(v -> showConfigChooser());
        addRowButton(topRow, configButton, true);
        refreshButton = secondaryButton(tr("刷新状态", "Refresh status"));
        refreshButton.setOnClickListener(v -> refresh());
        addRowButton(topRow, refreshButton, false);
        add(content, topRow, 14);

        statusContainer = new LinearLayout(activity);
        statusContainer.setOrientation(LinearLayout.VERTICAL);
        statusContainer.setBackground(rounded(COLOR_CARD, COLOR_STROKE, 12));
        statusContainer.setPadding(dp(12), dp(12), dp(12), dp(12));
        statusContainer.setSaveFromParentEnabled(false);
        add(content, statusContainer, 12);

        LinearLayout actionRow = buttonRow();
        syncButton = primaryButton(tr("立即同步", "Sync now"));
        syncButton.setOnClickListener(v -> syncNow());
        addRowButton(actionRow, syncButton, true);
        toggleButton = secondaryButton(tr("暂停", "Pause"));
        toggleButton.setOnClickListener(v -> toggleEnabled());
        addRowButton(actionRow, toggleButton, false);
        reconnectButton = secondaryButton(tr("重连", "Reconnect"));
        reconnectButton.setOnClickListener(v -> reconnect());
        addRowButton(actionRow, reconnectButton, false);
        add(content, actionRow, 12);

        sendButton = primaryButton(tr("发送当前选中条目", "Send selected items"));
        sendButton.setOnClickListener(v -> confirmSendSelected());
        add(content, sendButton, 10);

        add(content, sectionTitle(tr("配对设备", "Pair device")), 20);
        peerInput = new EditText(activity);
        styleInput(peerInput, tr("对端设备 ID（UUID v4）", "Peer device ID (UUID v4)"),
                InputType.TYPE_CLASS_TEXT);
        add(content, peerInput, 6);
        pairButton = secondaryButton(tr("配对", "Pair"));
        pairButton.setOnClickListener(v -> pair());
        add(content, pairButton, 8);

        add(content, sectionTitle(tr("已配对设备与待审批次", "Paired devices and incoming batches")), 20);
        peersContainer = new LinearLayout(activity);
        peersContainer.setOrientation(LinearLayout.VERTICAL);
        peersContainer.setSaveFromParentEnabled(false);
        add(content, peersContainer, 4);

        resetButton = secondaryButton(tr("重置设备同步", "Reset device sync"));
        resetButton.setTextColor(COLOR_ERROR);
        resetButton.setOnClickListener(v -> confirmReset());
        add(content, resetButton, 24);

        statusView = textView("", 13, COLOR_MUTED, false);
        statusView.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        statusView.setMinHeight(dp(24));
        add(content, statusView, 8);

        dialog = new Dialog(activity);
        dialog.requestWindowFeature(Window.FEATURE_NO_TITLE);
        dialog.setContentView(root);
        dialog.setCanceledOnTouchOutside(false);
        secureWindow(dialog);
        Window window = dialog.getWindow();
        if (window != null) {
            window.setBackgroundDrawable(new ColorDrawable(COLOR_BG));
        }
        render();
    }

    void show() {
        if (!alive() || dialog.isShowing()) return;
        dialog.show();
        Window window = dialog.getWindow();
        if (window != null) {
            window.setLayout(WindowManager.LayoutParams.MATCH_PARENT,
                    WindowManager.LayoutParams.MATCH_PARENT);
        }
        refresh();
    }

    void destroy() {
        destroyed = true;
        pendingDriveKey = null;
        driveLogin = null;
        if (formDialog != null) {
            formDialog.dismiss();
            formDialog = null;
        }
        if (dialog.isShowing()) dialog.dismiss();
        io.shutdownNow();
    }

    boolean result(int requestCode, int resultCode, Intent data) {
        if (driveLogin == null) return false;
        boolean handled = driveLogin.result(requestCode, resultCode, data);
        if (handled) driveLogin = null;
        return handled;
    }

    private void startDriveLogin(String key) {
        if (!alive()) {
            pendingDriveKey = null;
            return;
        }
        if (driveLogin != null) return;
        pendingDriveKey = key == null ? "" : key;
        setStatus(tr("正在打开 Google 授权…", "Opening Google authorization…"), false);
        try {
            driveLogin = new DriveLogin(activity);
            driveLogin.start(token -> {
                if (!alive()) {
                    pendingDriveKey = null;
                    driveLogin = null;
                    return;
                }
                if (token == null || token.isEmpty()) {
                    pendingDriveKey = null;
                    driveLogin = null;
                    setStatus(tr(
                            "Google 授权失败。请确认同一 Google Cloud 项目中已登记本应用的包名和签名证书（SHA-1），然后重试。",
                            "Google authorization failed. Make sure this app's package name and signing certificate are registered in the same Google Cloud project, then try again."),
                            true);
                    return;
                }
                String keyToUse = pendingDriveKey == null ? "" : pendingDriveKey;
                pendingDriveKey = null;
                driveLogin = null;
                setStatus(tr("正在连接 Google Drive…", "Connecting to Google Drive…"), false);
                connect("drive", "", "", "", "", "", "", keyToUse, token);
            });
        } catch (RuntimeException e) {
            pendingDriveKey = null;
            driveLogin = null;
            setStatus(tr("无法启动 Google 授权", "Could not start Google authorization"), true);
        }
    }

    private void connect(String kind, String endpoint, String user, String password, String bucket,
                         String region, String sessionToken, String key, String accessToken) {
        setStatus(tr("正在连接…", "Connecting…"), false);
        onIo(() -> {
            DeviceSync.connect(activity, kind, endpoint, user, password, bucket, region,
                    sessionToken, key, accessToken);
            Snapshot s = loadSnapshot();
            postUi(() -> {
                applySnapshot(s);
                setStatus(tr("已连接", "Connected"), false);
            });
        });
    }

    private void showConfigChooser() {
        if (!alive()) return;
        showSecure(new AlertDialog.Builder(activity)
                .setTitle(tr("选择同步服务", "Choose sync service"))
                .setItems(new String[]{"WebDAV", "Amazon S3", "Google Drive"}, (d, which) -> {
                    if (which == 0) showWebDavForm();
                    else if (which == 1) showS3Form();
                    else showDriveForm();
                })
                .setNegativeButton(tr("取消", "Cancel"), null));
    }

    private void showWebDavForm() {
        LinearLayout form = formLayout();
        List<EditText> fields = new ArrayList<>();
        EditText url = field(form, tr("WebDAV 文件夹 HTTPS URL", "WebDAV folder HTTPS URL"),
                InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI, fields);
        EditText user = field(form, tr("用户名", "Username"), InputType.TYPE_CLASS_TEXT, fields);
        EditText password = field(form, tr("密码 / 应用密码", "Password / app password"),
                passwordType(), fields);
        EditText pass = field(form, passHint(), passwordType(), fields);
        EditText confirm = field(form, confirmHint(), passwordType(), fields);
        showForm(tr("配置 WebDAV", "Configure WebDAV"), form, fields, tr("连接", "Connect"),
                (dialog, error) -> {
                    String u = text(url).trim();
                    String n = text(user);
                    String pw = text(password);
                    if (u.isEmpty() || n.isEmpty() || pw.isEmpty()) {
                        error.setText(tr("请填写 URL、用户名和密码",
                                "Enter URL, username, and password"));
                        return;
                    }
                    if (!u.toLowerCase(Locale.ROOT).startsWith("https://")) {
                        error.setText(tr("URL 必须以 https:// 开头", "URL must start with https://"));
                        return;
                    }
                    String key = validatePass(pass, confirm, error);
                    if (key == null) return;
                    dialog.dismiss();
                    connect("webDav", u, n, pw, "", "", "", key, "");
                });
    }

    private void showS3Form() {
        LinearLayout form = formLayout();
        List<EditText> fields = new ArrayList<>();
        EditText endpoint = field(form, tr("S3 Endpoint（https://…）", "S3 endpoint (https://…)"),
                InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI, fields);
        EditText keyId = field(form, "Access Key ID", InputType.TYPE_CLASS_TEXT, fields);
        EditText secret = field(form, "Secret Access Key", passwordType(), fields);
        EditText bucket = field(form, "Bucket", InputType.TYPE_CLASS_TEXT, fields);
        EditText region = field(form, "Region", InputType.TYPE_CLASS_TEXT, fields);
        EditText session = field(form, tr("可选：临时会话令牌", "Optional: session token"),
                passwordType(), fields);
        EditText pass = field(form, passHint(), passwordType(), fields);
        EditText confirm = field(form, confirmHint(), passwordType(), fields);
        showForm(tr("配置 Amazon S3", "Configure Amazon S3"), form, fields, tr("连接", "Connect"),
                (dialog, error) -> {
                    String ep = text(endpoint).trim();
                    String id = text(keyId).trim();
                    String sec = text(secret);
                    String b = text(bucket).trim();
                    String r = text(region).trim();
                    String st = text(session);
                    if (ep.isEmpty() || id.isEmpty() || sec.isEmpty() || b.isEmpty() || r.isEmpty()) {
                        error.setText(tr("请填写 Endpoint、Key ID、Secret、Bucket 和 Region",
                                "Enter endpoint, key ID, secret, bucket, and region"));
                        return;
                    }
                    if (!ep.toLowerCase(Locale.ROOT).startsWith("https://")) {
                        error.setText(tr("Endpoint 必须以 https:// 开头",
                                "Endpoint must start with https://"));
                        return;
                    }
                    String key = validatePass(pass, confirm, error);
                    if (key == null) return;
                    dialog.dismiss();
                    connect("s3", ep, id, sec, b, r, st, key, "");
                });
    }

    private void showDriveForm() {
        LinearLayout form = formLayout();
        List<EditText> fields = new ArrayList<>();
        TextView hint = textView(tr(
                "授权后连接 Google Drive。首次配置需设置独立口令。",
                "Authorize Google to connect Google Drive. First-time setup needs a separate passphrase."),
                13, COLOR_MUTED, false);
        hint.setLineSpacing(0, 1.15f);
        add(form, hint, 4);
        EditText pass = field(form, passHint(), passwordType(), fields);
        EditText confirm = field(form, confirmHint(), passwordType(), fields);
        showForm(tr("配置 Google Drive", "Configure Google Drive"), form, fields,
                tr("Google 授权", "Authorize Google"), (dialog, error) -> {
                    String key = validatePass(pass, confirm, error);
                    if (key == null) return;
                    dialog.dismiss();
                    startDriveLogin(key);
                });
    }

    private void showForm(String title, LinearLayout form, List<EditText> fields,
                          String positiveLabel, FormAction action) {
        if (!alive()) return;
        if (formDialog != null) {
            formDialog.dismiss();
            formDialog = null;
        }
        form.setSaveEnabled(false);
        form.setSaveFromParentEnabled(false);
        TextView error = textView("", 13, COLOR_ERROR, false);
        error.setMinHeight(dp(20));
        add(form, error, 8);
        ScrollView scroll = new ScrollView(activity);
        scroll.setSaveEnabled(false);
        scroll.setSaveFromParentEnabled(false);
        scroll.addView(form, new ScrollView.LayoutParams(MATCH, WRAP));
        AlertDialog dialog = new AlertDialog.Builder(activity)
                .setTitle(title)
                .setView(scroll)
                .setNegativeButton(tr("取消", "Cancel"), null)
                .setPositiveButton(positiveLabel, null)
                .create();
        formDialog = dialog;
        secureWindow(dialog);
        dialog.setOnShowListener(ignored -> {
            Button positive = dialog.getButton(AlertDialog.BUTTON_POSITIVE);
            if (positive != null) positive.setOnClickListener(v -> action.run(dialog, error));
        });
        dialog.setOnDismissListener(d -> {
            for (EditText field : fields) field.setText("");
            if (formDialog == dialog) formDialog = null;
        });
        dialog.show();
    }

    private LinearLayout formLayout() {
        LinearLayout form = new LinearLayout(activity);
        form.setOrientation(LinearLayout.VERTICAL);
        form.setPadding(dp(20), dp(12), dp(20), dp(4));
        form.setSaveEnabled(false);
        form.setSaveFromParentEnabled(false);
        return form;
    }

    private EditText field(LinearLayout parent, String hint, int inputType, List<EditText> fields) {
        EditText edit = new EditText(activity);
        styleInput(edit, hint, inputType);
        fields.add(edit);
        add(parent, edit, 6);
        return edit;
    }

    private void styleInput(EditText edit, String hint, int inputType) {
        edit.setHint(hint);
        edit.setTextColor(COLOR_TEXT);
        edit.setHintTextColor(COLOR_MUTED);
        edit.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
        edit.setInputType(inputType);
        edit.setMaxLines(1);
        edit.setHorizontallyScrolling(true);
        edit.setMinHeight(dp(48));
        edit.setPadding(dp(12), dp(10), dp(12), dp(10));
        edit.setBackground(rounded(COLOR_INPUT, COLOR_STROKE, 10));
        edit.setBackgroundTintList(null);
        edit.setHighlightColor(0x66FFD54F);
        edit.setSaveEnabled(false);
        edit.setSaveFromParentEnabled(false);
        edit.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
    }

    private static int passwordType() {
        return InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD;
    }

    private String validatePass(EditText pass, EditText confirm, TextView error) {
        String key = text(pass);
        String again = text(confirm);
        if (key.isEmpty() && again.isEmpty() && hasConfig()) return "";
        if (!key.equals(again)) {
            error.setText(tr("两次输入的口令不一致", "Passphrases do not match"));
            return null;
        }
        int bytes = key.getBytes(StandardCharsets.UTF_8).length;
        if (bytes < 12 || bytes > 128) {
            error.setText(tr("口令须为 12–128 个 UTF-8 字节", "Use 12–128 UTF-8 bytes"));
            return null;
        }
        for (int i = 0; i < key.length(); i++) {
            if (Character.isISOControl(key.charAt(i))) {
                error.setText(tr("口令不能包含控制字符",
                        "Passphrase must not contain control characters"));
                return null;
            }
        }
        if (!StandardCharsets.UTF_8.newEncoder().canEncode(key)) {
            error.setText(tr("口令包含无效字符", "Passphrase contains invalid characters"));
            return null;
        }
        return key;
    }

    private boolean hasConfig() {
        return snapshot != null && snapshot.hasConfig();
    }

    private String passHint() {
        return hasConfig()
                ? tr("独立口令（留空沿用已有口令）", "Separate passphrase (blank keeps existing)")
                : tr("独立口令（12–128 个 UTF-8 字节）", "Separate passphrase (12–128 UTF-8 bytes)");
    }

    private String confirmHint() {
        return hasConfig()
                ? tr("确认口令（留空沿用已有口令）", "Confirm passphrase (blank keeps existing)")
                : tr("确认口令", "Confirm passphrase");
    }

    private void refresh() {
        if (!alive()) return;
        setStatus(tr("正在刷新…", "Refreshing…"), false);
        onIo(() -> {
            Snapshot s = loadSnapshot();
            postUi(() -> {
                applySnapshot(s);
                setStatus(tr("已刷新", "Refreshed"), false);
            });
        });
    }

    private void pair() {
        if (!alive()) return;
        if (!hasConfig()) {
            setStatus(tr("请先配置设备同步", "Configure device sync first"), true);
            return;
        }
        String id = text(peerInput).trim().toLowerCase(Locale.ROOT);
        if (!validDeviceId(id)) {
            setStatus(tr("请输入有效的对端设备 ID（UUID v4）",
                    "Enter a valid peer device ID (UUID v4)"), true);
            return;
        }
        if (snapshot != null && id.equals(snapshot.device)) {
            setStatus(tr("不能配对当前设备", "Cannot pair this device with itself"), true);
            return;
        }
        peerInput.setText("");
        onIo(() -> {
            DeviceSync.pair(activity, id);
            Snapshot s = loadSnapshot();
            postUi(() -> {
                applySnapshot(s);
                setStatus(tr("已配对设备", "Device paired"), false);
            });
        });
    }

    private void confirmRevoke(final String id) {
        if (!alive()) return;
        showSecure(new AlertDialog.Builder(activity)
                .setTitle(tr("撤销对端", "Revoke peer"))
                .setMessage(tr("撤销后将清空该对端的本地待审收件箱并保留位置。不会更改云服务访问权限。\n\n",
                        "This clears the local inbox for this peer and keeps its position. It does not change cloud service access.\n\n") + id)
                .setPositiveButton(tr("撤销", "Revoke"), (d, w) -> onIo(() -> {
                    DeviceSync.revoke(activity, id);
                    Snapshot s = loadSnapshot();
                    postUi(() -> {
                        applySnapshot(s);
                        setStatus(tr("已撤销对端", "Peer revoked"), false);
                    });
                }))
                .setNegativeButton(tr("取消", "Cancel"), null));
    }

    private void previewIncoming(final String sender, final long seq) {
        setStatus(tr("正在读取待审批次…", "Loading incoming batch…"), false);
        onIo(() -> {
            SyncQueue.Review preview = DeviceSync.review(activity, sender, seq);
            postUi(() -> showReviewDialog(preview));
        });
    }

    private void showReviewDialog(final SyncQueue.Review preview) {
        if (!alive() || !dialog.isShowing()) return;
        List<String> texts = preview.texts;
        String sender = preview.sender;
        long seq = preview.seq;
        if (!validBatch(texts)) {
            setStatus(tr("待审批次内容无效或超出限制",
                    "Incoming batch is invalid or exceeds limits"), true);
            return;
        }
        StringBuilder body = new StringBuilder();
        body.append(tr("确认后会用以下条目替换主界面当前列表；跳过只推进批次。\n\n",
                "Confirming replaces the main list with these items; skipping only advances the batch.\n\n"));
        body.append(tr("对端：", "Peer: ")).append(sender).append("\n");
        body.append(tr("序号：", "Sequence: ")).append(seq).append("\n\n");
        if (texts.isEmpty()) {
            body.append(tr("（空批次）", "(empty batch)"));
        } else {
            for (int i = 0; i < texts.size(); i++) {
                body.append(i + 1).append(". ").append(texts.get(i));
                if (i + 1 < texts.size()) body.append("\n\n");
            }
        }
        TextView view = textView(body.toString(), 14, COLOR_TEXT, false);
        view.setTextIsSelectable(true);
        view.setLineSpacing(0, 1.15f);
        ScrollView scroll = new ScrollView(activity);
        scroll.setPadding(dp(20), dp(8), dp(20), dp(8));
        scroll.setSaveEnabled(false);
        scroll.setSaveFromParentEnabled(false);
        scroll.addView(view, new ScrollView.LayoutParams(MATCH, WRAP));
        showSecure(new AlertDialog.Builder(activity)
                .setTitle(tr("预览待收批次", "Preview incoming batch"))
                .setView(scroll)
                .setPositiveButton(tr("确认并替换列表", "Confirm and replace items"),
                        (d, w) -> confirmIncoming(preview, true))
                .setNeutralButton(tr("跳过批次", "Skip batch"), (d, w) -> confirmIncoming(preview, false))
                .setNegativeButton(tr("取消", "Cancel"), null));
    }

    private void confirmIncoming(SyncQueue.Review preview, boolean replace) {
        if (!alive()) return;
        if (replace && !activity.canReplaceItemsFromSync(preview.texts)) {
            setStatus(tr("当前列表忙，请稍后重试。待收批次已保留。",
                    "The list is busy. This batch is still pending."), true);
            return;
        }
        if (replace) activity.setBusy(true);
        setStatus(replace ? tr("正在确认批次…", "Confirming batch…")
                : tr("正在跳过批次…", "Skipping batch…"), false);
        Runnable unchanged = () -> {
            if (replace) activity.setBusy(false);
            setStatus(tr("批次已变化或无法保存。当前列表未更改，请刷新后重试。",
                    "The batch changed or could not be saved. Your list is unchanged. Refresh and retry."), true);
        };
        if (!replace) {
            finishIncoming(preview, false, unchanged);
            return;
        }
        // Losing the Activity at either async boundary must leave a reviewable encrypted batch.
        onIo(() -> {
            SyncQueue.Review claimed = DeviceSync.claim(activity, preview, this::alive);
            postUi(() -> {
                activity.setBusy(false);
                if (!activity.replaceItemsFromSync(claimed.texts)) {
                    unchanged.run();
                    return;
                }
                finishIncoming(claimed, true, () -> setStatus(tr(
                        "列表已替换，接收进度未能确认。请刷新并检查待审批次。",
                        "List replaced. Could not confirm receipt. Refresh and check pending batches."), true));
            });
        }, unchanged);
    }

    private void finishIncoming(SyncQueue.Review preview, boolean replaced, Runnable failure) {
        onIo(() -> {
            SyncQueue committed = DeviceSync.finish(activity, preview, this::alive);
            Snapshot next = snapshotOf(committed);
            postUi(() -> {
                applySnapshot(next);
                setStatus(replaced ? tr("已确认批次并替换列表", "Batch confirmed and items replaced")
                        : tr("已跳过批次", "Batch skipped"), false);
            });
        }, failure);
    }

    private void confirmSendSelected() {
        if (!alive()) return;
        if (!hasConfig()) {
            setStatus(tr("请先配置设备同步", "Configure device sync first"), true);
            return;
        }
        final List<String> selected = activity.selectedTextsForSync();
        if (selected.isEmpty()) {
            setStatus(tr("请先在主界面勾选要发送的条目",
                    "Select items in the main list first"), true);
            return;
        }
        StringBuilder body = new StringBuilder();
        body.append(tr("将发送以下 ", "Send these ")).append(selected.size())
                .append(tr(" 条文本到：", " item(s) to: ")).append(locationLabel(snapshot)).append("\n\n");
        for (int i = 0; i < selected.size(); i++) {
            body.append(i + 1).append(". ").append(selected.get(i));
            if (i + 1 < selected.size()) body.append("\n\n");
        }
        showSecure(new AlertDialog.Builder(activity)
                .setTitle(tr("确认发送所选条目", "Confirm sending selected items"))
                .setMessage(body.toString())
                .setPositiveButton(tr("发送", "Send"), (d, w) -> sendSelected(selected))
                .setNegativeButton(tr("取消", "Cancel"), null));
    }

    private void sendSelected(final List<String> selected) {
        setStatus(tr("正在加入待发队列…", "Queuing items…"), false);
        onIo(() -> {
            DeviceSync.send(activity, selected);
            Snapshot s = loadSnapshot();
            postUi(() -> {
                applySnapshot(s);
                setStatus(tr("已加入待发队列", "Queued for sending"), false);
            });
        });
    }

    private void toggleEnabled() {
        if (snapshot == null) return;
        final boolean enable = !snapshot.enabled;
        setStatus(tr("正在更新同步状态…", "Updating sync state…"), false);
        onIo(() -> {
            DeviceSync.setEnabled(activity, enable);
            Snapshot s = loadSnapshot();
            postUi(() -> {
                applySnapshot(s);
                setStatus(s != null && s.enabled
                        ? tr("已恢复同步", "Sync resumed")
                        : tr("已暂停同步", "Sync paused"), false);
            });
        });
    }

    private void syncNow() {
        setStatus(tr("正在同步…", "Syncing…"), false);
        onIo(() -> {
            DeviceSync.syncNow(activity);
            Snapshot s = loadSnapshot();
            postUi(() -> {
                applySnapshot(s);
                setStatus(tr("同步请求已完成", "Sync request finished"), false);
            });
        });
    }

    private void reconnect() {
        setStatus(tr("正在准备重连…", "Preparing to reconnect…"), false);
        onIo(() -> {
            SyncQueue q = DeviceSync.load(activity);
            if (q == null || q.kind == null || q.kind.isEmpty()) throw new Exception();
            if ("drive".equals(q.kind)) {
                postUi(() -> startDriveLogin(""));
                return;
            }
            DeviceSync.connect(activity, q.kind, q.endpoint, q.user, q.password,
                    q.bucket, q.region, q.token, "", "");
            Snapshot s = loadSnapshot();
            postUi(() -> {
                applySnapshot(s);
                setStatus(tr("已重连", "Reconnected"), false);
            });
        });
    }

    private void confirmReset() {
        if (!alive()) return;
        showSecure(new AlertDialog.Builder(activity)
                .setTitle(tr("重置设备同步", "Reset device sync"))
                .setMessage(tr("警告：这会清除设备同步配置、待发队列、待审批次和配对记录，且无法恢复。确定重置？",
                        "Warning: this clears device sync configuration, pending sends, incoming batches, and paired peers. This cannot be undone. Reset?"))
                .setPositiveButton(tr("重置", "Reset"), (d, w) -> {
                    setStatus(tr("正在重置…", "Resetting…"), false);
                    onIo(() -> {
                        DeviceSync.reset(activity);
                        Snapshot s = loadSnapshot();
                        postUi(() -> {
                            applySnapshot(s);
                            setStatus(tr("已重置设备同步", "Device sync reset"), false);
                        });
                    });
                })
                .setNegativeButton(tr("取消", "Cancel"), null));
    }

    private Snapshot loadSnapshot() throws Exception {
        return snapshotOf(DeviceSync.load(activity));
    }

    private Snapshot snapshotOf(SyncQueue q) {
        if (q == null) return null;
        List<PeerInfo> peers = new ArrayList<>();
        for (Map.Entry<String, SyncQueue.Peer> entry : q.peers.entrySet()) {
            SyncQueue.Peer p = entry.getValue();
            peers.add(new PeerInfo(entry.getKey(), p.trusted, p.next, p.waiting != null));
        }
        return new Snapshot(q.device, q.kind, q.endpoint, q.bucket, q.region, q.enabled,
                q.lastRun, q.result, q.pending.size(), q.incoming(), peers);
    }

    private void applySnapshot(Snapshot s) {
        snapshot = s;
        loaded = true;
        render();
    }

    private void render() {
        statusContainer.removeAllViews();
        peersContainer.removeAllViews();
        boolean configured = loaded && snapshot != null && snapshot.hasConfig();

        if (!loaded) {
            addInfo(statusContainer, tr("正在读取设备同步状态…", "Loading device sync status…"));
            addInfo(peersContainer, tr("正在读取…", "Loading…"));
        } else if (!configured) {
            TextView empty = textView(tr(
                    "尚未配置设备同步。点击“配置设备同步”选择 WebDAV、S3 或 Google Drive。",
                    "Device sync is not configured. Tap “Configure device sync” to choose WebDAV, S3, or Google Drive."),
                    14, COLOR_MUTED, false);
            empty.setLineSpacing(0, 1.15f);
            add(statusContainer, empty, 4);
            add(peersContainer, textView(tr("配置后可在此配对设备。",
                    "Configure device sync to pair devices here."), 13, COLOR_MUTED, false), 4);
        } else {
            addInfo(statusContainer, tr("服务：", "Service: ") + kindLabel(snapshot.kind));
            String location = locationLabel(snapshot);
            if (!location.isEmpty()) {
                addInfo(statusContainer, tr("位置：", "Location: ") + location);
            }
            addInfo(statusContainer, tr("状态：", "Status: ")
                    + (snapshot.enabled ? tr("已启用", "Enabled") : tr("已暂停", "Paused")));
            addInfo(statusContainer, tr("待发：", "Pending sends: ") + snapshot.pendingCount);
            addInfo(statusContainer, tr("待审：", "Awaiting review: ") + snapshot.incomingCount);
            addInfo(statusContainer, tr("最近结果：", "Last result: ") + resultLabel(snapshot.result));
            addInfo(statusContainer, tr("最近运行：", "Last run: ") + timeLabel(snapshot.lastRun));
            add(statusContainer, textView(tr("本机设备 ID（可选中）", "This device ID (selectable)"),
                    13, COLOR_ACCENT, true), 8);
            TextView idView = textView(snapshot.device, 14, COLOR_TEXT, false);
            idView.setTextIsSelectable(true);
            idView.setTypeface(Typeface.MONOSPACE);
            idView.setBackground(rounded(COLOR_INPUT, COLOR_STROKE, 10));
            idView.setPadding(dp(10), dp(10), dp(10), dp(10));
            add(statusContainer, idView, 4);

            if (snapshot.peers.isEmpty()) {
                add(peersContainer, textView(tr(
                        "还没有配对设备。输入对端设备 ID 后配对。",
                        "No paired devices yet. Enter a peer device ID to pair."),
                        13, COLOR_MUTED, false), 4);
            } else {
                for (final PeerInfo p : snapshot.peers) {
                    LinearLayout card = new LinearLayout(activity);
                    card.setOrientation(LinearLayout.VERTICAL);
                    card.setBackground(rounded(COLOR_CARD, COLOR_STROKE, 12));
                    card.setPadding(dp(10), dp(10), dp(10), dp(10));
                    TextView peerId = textView(p.id, 14, COLOR_TEXT, false);
                    peerId.setTextIsSelectable(true);
                    peerId.setTypeface(Typeface.MONOSPACE);
                    card.addView(peerId);
                    String meta = (p.trusted ? tr("已信任", "Trusted") : tr("已撤销", "Revoked"))
                            + " · " + tr("下一序号 ", "Next seq ") + p.next
                            + (p.trusted && p.waiting
                                    ? " · " + tr("有 1 个待审批次", "1 batch awaiting review") : "");
                    add(card, textView(meta, 13, COLOR_MUTED, false), 4);
                    if (p.trusted) {
                        LinearLayout row = buttonRow();
                        if (p.waiting) {
                            Button preview = primaryButton(tr("预览待收批次", "Preview batch"));
                            preview.setOnClickListener(v -> previewIncoming(p.id, p.next));
                            addRowButton(row, preview, true);
                        }
                        Button revoke = secondaryButton(tr("撤销", "Revoke"));
                        revoke.setTextColor(COLOR_ERROR);
                        revoke.setOnClickListener(v -> confirmRevoke(p.id));
                        addRowButton(row, revoke, !p.waiting);
                        add(card, row, 8);
                    } else {
                        add(card, textView(tr(
                                "可输入此 ID 重新配对以恢复信任。",
                                "Pair this ID again above to restore trust."),
                                12, COLOR_MUTED, false), 6);
                    }
                    add(peersContainer, card, 8);
                }
            }
        }

        configButton.setText(configured
                ? tr("重新配置", "Reconfigure") : tr("配置设备同步", "Configure device sync"));
        enable(configButton, true);
        enable(refreshButton, true);
        enable(syncButton, configured);
        enable(toggleButton, configured);
        enable(reconnectButton, configured);
        enable(sendButton, configured);
        enable(pairButton, configured);
        enable(resetButton, configured);
        peerInput.setEnabled(configured);
        peerInput.setAlpha(configured ? 1f : 0.45f);
        toggleButton.setText(configured && snapshot.enabled
                ? tr("暂停", "Pause") : configured ? tr("恢复", "Resume") : tr("暂停", "Pause"));
    }

    private void addInfo(LinearLayout parent, String text) {
        TextView view = textView(text, 14, COLOR_TEXT, false);
        view.setLineSpacing(0, 1.15f);
        add(parent, view, 4);
    }

    private void enable(Button button, boolean on) {
        button.setEnabled(on);
        button.setAlpha(on ? 1f : 0.45f);
    }

    private String kindLabel(String kind) {
        if ("webDav".equals(kind)) return "WebDAV";
        if ("s3".equals(kind)) return "Amazon S3";
        if ("drive".equals(kind)) return "Google Drive";
        return kind == null ? "" : kind;
    }

    private String locationLabel(Snapshot s) {
        if (s == null || s.kind == null) return "";
        if ("s3".equals(s.kind)) {
            StringBuilder builder = new StringBuilder(s.endpoint == null ? "" : s.endpoint);
            if (s.bucket != null && !s.bucket.isEmpty()) builder.append(" / ").append(s.bucket);
            if (s.region != null && !s.region.isEmpty()) builder.append(" / ").append(s.region);
            return builder.toString();
        }
        if ("drive".equals(s.kind)) return "Google Drive";
        return s.endpoint == null ? "" : s.endpoint;
    }

    private String resultLabel(int result) {
        switch (result) {
            case SyncQueue.IDLE: return tr("空闲", "Idle");
            case SyncQueue.OK: return tr("成功", "OK");
            case SyncQueue.OFFLINE: return tr("离线", "Offline");
            case SyncQueue.AUTH: return tr("认证失败", "Authentication failed");
            case SyncQueue.CONFLICT: return tr("冲突", "Conflict");
            case SyncQueue.BLOCKED: return tr("已阻止", "Blocked");
            default: return String.valueOf(result);
        }
    }

    private String timeLabel(long lastRun) {
        if (lastRun <= 0) return tr("从未", "Never");
        return DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.MEDIUM)
                .format(new Date(lastRun));
    }

    private void onIo(IoTask task) {
        onIo(task, () -> setStatus(tr("操作失败，请检查配置后重试",
                "Operation failed. Check your configuration and try again."), true));
    }

    private void onIo(IoTask task, Runnable failure) {
        if (destroyed) return;
        try {
            io.execute(() -> {
                try {
                    task.run();
                } catch (Exception e) {
                    postUi(failure);
                }
            });
        } catch (RuntimeException e) {
            if (!destroyed) failure.run();
        }
    }

    private void postUi(Runnable action) {
        activity.runOnUiThread(() -> {
            if (destroyed || activity.isFinishing() || activity.isDestroyed()) return;
            action.run();
        });
    }

    private boolean alive() {
        return !destroyed && !activity.isFinishing() && !activity.isDestroyed();
    }

    private void setStatus(String message, boolean error) {
        if (!alive()) return;
        statusView.setText(message);
        statusView.setTextColor(error ? COLOR_ERROR : COLOR_MUTED);
    }

    private static boolean validDeviceId(String id) {
        try {
            UUID uuid = UUID.fromString(id);
            return uuid.toString().equals(id) && uuid.version() == 4 && uuid.variant() == 2;
        } catch (Exception e) {
            return false;
        }
    }

    private static boolean validBatch(List<String> texts) {
        if (texts == null || texts.size() > MAX_ITEMS) return false;
        for (String text : texts) {
            if (text == null || text.isEmpty()) return false;
            if (text.getBytes(StandardCharsets.UTF_8).length > MAX_ITEM_BYTES) return false;
        }
        return true;
    }

    private static String text(EditText edit) {
        return edit.getText() == null ? "" : edit.getText().toString();
    }

    private AlertDialog showSecure(AlertDialog.Builder builder) {
        AlertDialog dialog = builder.create();
        secureWindow(dialog);
        dialog.show();
        return dialog;
    }

    private static void secureWindow(Dialog dialog) {
        Window window = dialog.getWindow();
        if (window != null) {
            window.setFlags(WindowManager.LayoutParams.FLAG_SECURE,
                    WindowManager.LayoutParams.FLAG_SECURE);
        }
    }

    private Button primaryButton(String label) {
        Button button = baseButton(label, COLOR_BG, COLOR_ACCENT, 0, 0x33000000);
        button.setTypeface(Typeface.DEFAULT_BOLD);
        return button;
    }

    private Button secondaryButton(String label) {
        return baseButton(label, COLOR_TEXT, COLOR_CARD, COLOR_STROKE, 0x33FFD54F);
    }

    private Button baseButton(String label, int textColor, int fill, int stroke, int rippleColor) {
        Button button = new Button(activity);
        button.setText(label);
        button.setAllCaps(false);
        button.setTextColor(textColor);
        button.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
        button.setGravity(Gravity.CENTER);
        button.setMinHeight(dp(48));
        button.setMinWidth(dp(48));
        button.setPadding(dp(12), dp(8), dp(12), dp(8));
        button.setSingleLine(false);
        button.setMaxLines(2);
        button.setBackground(buttonBackground(fill, stroke, rippleColor, 12));
        button.setBackgroundTintList(null);
        button.setStateListAnimator(null);
        button.setElevation(0);
        button.setSaveEnabled(false);
        return button;
    }

    private android.graphics.drawable.Drawable buttonBackground(int fill, int stroke, int rippleColor, float radiusDp) {
        GradientDrawable content = rounded(fill, stroke, radiusDp);
        GradientDrawable mask = rounded(Color.WHITE, 0, radiusDp);
        return new RippleDrawable(ColorStateList.valueOf(rippleColor), content, mask);
    }

    private GradientDrawable rounded(int fill, int stroke, float radiusDp) {
        GradientDrawable drawable = new GradientDrawable();
        drawable.setColor(fill);
        drawable.setCornerRadius(dp(radiusDp));
        if (stroke != 0) drawable.setStroke(dp(1), stroke);
        return drawable;
    }

    private TextView textView(String text, float sizeSp, int color, boolean bold) {
        TextView view = new TextView(activity);
        view.setText(text);
        view.setTextSize(TypedValue.COMPLEX_UNIT_SP, sizeSp);
        view.setTextColor(color);
        if (bold) view.setTypeface(Typeface.DEFAULT_BOLD);
        view.setSaveEnabled(false);
        return view;
    }

    private TextView sectionTitle(String text) {
        return textView(text, 14, COLOR_ACCENT, true);
    }

    private void add(LinearLayout parent, View child, float topDp) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(MATCH, WRAP);
        lp.topMargin = dp(topDp);
        parent.addView(child, lp);
    }

    private LinearLayout buttonRow() {
        LinearLayout row = new LinearLayout(activity);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setBaselineAligned(false);
        return row;
    }

    private void addRowButton(LinearLayout row, Button button, boolean first) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, WRAP, 1f);
        if (!first) lp.setMarginStart(dp(8));
        row.addView(button, lp);
    }

    private int dp(float value) {
        return Math.round(value * activity.getResources().getDisplayMetrics().density);
    }

    private String tr(String zhText, String enText) {
        return zh ? zhText : enText;
    }
}
