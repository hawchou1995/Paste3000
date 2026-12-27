package app.paste3000.companion;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.Insets;
import android.graphics.Rect;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.text.InputType;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Iterator;
import java.util.List;
import java.util.Locale;
import java.util.UUID;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Ephemeral Paste3000 companion UI. Manual items and snapshot passphrases are not
 * persisted, and the clipboard is never read automatically. Device sync is configured
 * explicitly by the user and stored encrypted by DeviceSync; no logs are written.
 */
public final class MainActivity extends Activity {
    private static final int MAX_ITEMS = 8;
    private static final int MAX_ITEM_BYTES = 512;
    private static final int MAX_IMPORT_BYTES = 65536;
    private static final int REQUEST_CREATE_DOCUMENT = 1001;
    private static final int REQUEST_OPEN_DOCUMENT = 1002;

    private static final int COLOR_BG = 0xFF0E1116;
    private static final int COLOR_CARD = 0xFF1A2028;
    private static final int COLOR_INPUT = 0xFF141A21;
    private static final int COLOR_ACCENT = 0xFFFFD54F;
    private static final int COLOR_TEXT = 0xFFF5F7FA;
    private static final int COLOR_MUTED = 0xFFAAB4C0;
    private static final int COLOR_STROKE = 0xFF33404D;
    private static final int COLOR_ERROR = 0xFFFF8A80;

    private final List<Item> items = new ArrayList<>();
    private SyncPanel syncPanel;
    private ExecutorService background;
    private byte[] pendingExportBytes;
    private boolean busy;
    private boolean isChinese;

    private EditText input;
    private Button addButton;
    private TextView listHeader;
    private LinearLayout listContainer;
    private Button copyButton;
    private Button deleteSelectedButton;
    private Button selectAllButton;
    private Button clearButton;
    private EditText passphraseInput;
    private Button exportButton;
    private Button importButton;
    private TextView statusView;

    private static final class Item {
        final String text;
        boolean selected;

        Item(String text) {
            this.text = text;
        }
    }

    private static final class TooLargeException extends Exception {
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        requestWindowFeature(Window.FEATURE_NO_TITLE);
        isChinese = Locale.getDefault().getLanguage().startsWith("zh");
        background = Executors.newSingleThreadExecutor();
        configureWindow();
        buildUi();
        renderItems();
        // Android may restore a fresh copy of the original share after deletion.
        Intent launch = getIntent();
        setIntent(new Intent());
        if (savedInstanceState == null) {
            handleIncomingIntent(launch);
        }
    }

    @SuppressWarnings("deprecation")
    private void configureWindow() {
        Window window = getWindow();
        window.setFlags(WindowManager.LayoutParams.FLAG_SECURE,
                WindowManager.LayoutParams.FLAG_SECURE);
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        if (Build.VERSION.SDK_INT >= 30) {
            Api30.configure(window);
        } else {
            window.setStatusBarColor(COLOR_BG);
            window.setNavigationBarColor(COLOR_BG);
            View decor = window.getDecorView();
            int flags = decor.getSystemUiVisibility();
            flags &= ~View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR;
            flags &= ~View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
            decor.setSystemUiVisibility(flags);
        }
    }

    private void setupInsets(ScrollView scrollView) {
        scrollView.setOnApplyWindowInsetsListener((v, insets) -> {
            if (Build.VERSION.SDK_INT >= 30) {
                Api30.applyInsets(v, insets);
                v.post(() -> {
                    View focused = v.findFocus();
                    if (focused != null && focused != v) {
                        focused.requestRectangleOnScreen(new Rect(0, 0,
                                focused.getWidth(), focused.getHeight()), true);
                    }
                });
            }
            return insets;
        });
        scrollView.requestApplyInsets();
    }

    private static final class Api30 {
        @SuppressWarnings("deprecation")
        static void configure(Window window) {
            window.setDecorFitsSystemWindows(false);
            window.setStatusBarColor(Color.TRANSPARENT);
            window.setNavigationBarColor(Color.TRANSPARENT);
            View decor = window.getDecorView();
            WindowInsetsController controller = decor.getWindowInsetsController();
            if (controller != null) {
                applyLightIcons(controller);
            } else {
                decor.post(() -> {
                    WindowInsetsController posted = decor.getWindowInsetsController();
                    if (posted != null) {
                        applyLightIcons(posted);
                    }
                });
            }
        }

        private static void applyLightIcons(WindowInsetsController controller) {
            controller.setSystemBarsAppearance(0,
                    WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                            | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS);
        }

        static void applyInsets(View view, WindowInsets insets) {
            Insets bars = insets.getInsets(WindowInsets.Type.systemBars()
                    | WindowInsets.Type.displayCutout());
            Insets ime = insets.getInsets(WindowInsets.Type.ime());
            view.setPadding(bars.left, bars.top, bars.right, Math.max(bars.bottom, ime.bottom));
        }
    }

    private void buildUi() {
        ScrollView root = new ScrollView(this);
        root.setBackgroundColor(COLOR_BG);
        root.setFillViewport(true);
        root.setSaveEnabled(false);
        root.setSaveFromParentEnabled(false);
        root.setFocusableInTouchMode(true);

        LinearLayout content = new LinearLayout(this);
        content.setOrientation(LinearLayout.VERTICAL);
        content.setPadding(dp(16), dp(16), dp(16), dp(24));
        content.setSaveFromParentEnabled(false);
        root.addView(content, new ScrollView.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        TextView title = textView("Paste3000", 24, COLOR_ACCENT, true);
        if (Build.VERSION.SDK_INT >= 28) {
            title.setAccessibilityHeading(true);
        }
        add(content, title, 0);

        TextView subtitle = textView(tr(
                "临时收集与复制文本，通过加密文件或设备同步在设备间搬运。",
                "Collect and copy text, and move it between devices with encrypted files or device sync."),
                14, COLOR_MUTED, false);
        subtitle.setLineSpacing(0, 1.15f);
        add(content, subtitle, 6);
        Button syncEntryButton = primaryButton(tr("设备同步", "Device sync"));
        syncEntryButton.setOnClickListener(v -> openSyncPanel());
        add(content, syncEntryButton, 14);
        TextView syncEntryHint = textView(tr(
                "配置 WebDAV、S3 或 Google Drive，配对设备并审核收发批次。离开界面后已启用的同步仍可后台运行。",
                "Configure WebDAV, S3, or Google Drive, pair devices, and review batches. Enabled sync can keep running after you leave this screen."),
                12, COLOR_MUTED, false);
        syncEntryHint.setLineSpacing(0, 1.15f);
        add(content, syncEntryHint, 6);

        add(content, sectionTitle(tr("输入文本", "Add text")), 20);
        input = new EditText(this);
        input.setHint(tr("输入或粘贴文本（最多 512 字节/条，最多 8 条）",
                "Type or paste text (max 512 bytes each, up to 8 items)"));
        input.setTextColor(COLOR_TEXT);
        input.setHintTextColor(COLOR_MUTED);
        input.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16);
        input.setInputType(InputType.TYPE_CLASS_TEXT
                | InputType.TYPE_TEXT_FLAG_MULTI_LINE
                | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
        input.setGravity(Gravity.TOP | Gravity.START);
        input.setHorizontallyScrolling(false);
        input.setMinLines(3);
        input.setMaxLines(6);
        input.setMinHeight(dp(104));
        input.setPadding(dp(12), dp(12), dp(12), dp(12));
        input.setBackground(rounded(COLOR_INPUT, COLOR_STROKE, 12));
        input.setBackgroundTintList(null);
        input.setHighlightColor(0x66FFD54F);
        input.setSaveEnabled(false);
        input.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        add(content, input, 8);

        addButton = primaryButton(tr("添加文本", "Add text"));
        addButton.setOnClickListener(v -> addFromInput());
        add(content, addButton, 8);

        listHeader = textView("", 14, COLOR_ACCENT, true);
        add(content, listHeader, 20);

        listContainer = new LinearLayout(this);
        listContainer.setOrientation(LinearLayout.VERTICAL);
        listContainer.setSaveFromParentEnabled(false);
        add(content, listContainer, 4);

        LinearLayout row1 = buttonRow();
        copyButton = primaryButton(tr("复制所选", "Copy selected"));
        copyButton.setOnClickListener(v -> copySelected());
        addRowButton(row1, copyButton, true);
        deleteSelectedButton = secondaryButton(tr("删除所选", "Delete selected"));
        deleteSelectedButton.setOnClickListener(v -> deleteSelected());
        addRowButton(row1, deleteSelectedButton, false);
        add(content, row1, 8);

        LinearLayout row2 = buttonRow();
        selectAllButton = secondaryButton(tr("全选", "Select all"));
        selectAllButton.setOnClickListener(v -> toggleSelectAll());
        addRowButton(row2, selectAllButton, true);
        clearButton = secondaryButton(tr("清空全部", "Clear all"));
        clearButton.setOnClickListener(v -> confirmClearAll());
        addRowButton(row2, clearButton, false);
        add(content, row2, 8);

        add(content, sectionTitle(tr("加密文件导入/导出", "Encrypted file import/export")), 24);
        TextView syncNote = textView(tr(
                "通过系统文件选择器选择保存或打开位置。若设备已配置云端存储（如 Drive），可在系统选择器中选择；手动快照不会自动同步。设备同步需在“设备同步”中明确配置并启用。导入会替换当前条目。",
                "Choose a save or open location with the system file picker. If a cloud provider (such as Drive) is configured on the device, you can choose it in the system picker. Manual snapshots do not sync automatically. Device sync runs only after you configure and enable it under “Device sync”. Import replaces the current items."),
                13, COLOR_MUTED, false);
        syncNote.setLineSpacing(0, 1.15f);
        add(content, syncNote, 6);

        passphraseInput = new EditText(this);
        passphraseInput.setHint(tr("口令（12–128 个 UTF-8 字节，不保存）", "Passphrase (12–128 UTF-8 bytes, never saved)"));
        passphraseInput.setTextColor(COLOR_TEXT);
        passphraseInput.setHintTextColor(COLOR_MUTED);
        passphraseInput.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16);
        passphraseInput.setInputType(InputType.TYPE_CLASS_TEXT
                | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        passphraseInput.setMaxLines(1);
        passphraseInput.setHorizontallyScrolling(true);
        passphraseInput.setImeOptions(EditorInfo.IME_ACTION_DONE);
        passphraseInput.setMinHeight(dp(48));
        passphraseInput.setPadding(dp(12), dp(12), dp(12), dp(12));
        passphraseInput.setBackground(rounded(COLOR_INPUT, COLOR_STROKE, 12));
        passphraseInput.setBackgroundTintList(null);
        passphraseInput.setHighlightColor(0x66FFD54F);
        passphraseInput.setSaveEnabled(false);
        passphraseInput.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        passphraseInput.setOnEditorActionListener((v, actionId, event) -> {
            if (actionId == EditorInfo.IME_ACTION_DONE) {
                v.clearFocus();
                InputMethodManager imm = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
                if (imm != null) {
                    imm.hideSoftInputFromWindow(v.getWindowToken(), 0);
                }
                return true;
            }
            return false;
        });
        add(content, passphraseInput, 8);

        LinearLayout row3 = buttonRow();
        exportButton = primaryButton(tr("导出 .paste3000sync", "Export .paste3000sync"));
        exportButton.setOnClickListener(v -> startExport());
        addRowButton(row3, exportButton, true);
        importButton = secondaryButton(tr("导入 .paste3000sync", "Import .paste3000sync"));
        importButton.setOnClickListener(v -> startImport());
        addRowButton(row3, importButton, false);
        add(content, row3, 8);

        statusView = textView("", 13, COLOR_MUTED, false);
        statusView.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        statusView.setMinHeight(dp(24));
        add(content, statusView, 8);

        TextView privacy = textView(tr(
                "手动快照口令不会保存。只有你点击“复制所选”时才会写入剪贴板；应用不会自动读取剪贴板。设备同步仅在明确配置并启用后连接所选云服务，不写日志。旋转屏幕或系统重建界面可能清空当前条目。",
                "The manual snapshot passphrase is not saved. The clipboard is written only when you tap “Copy selected”; the app never reads the clipboard automatically. Device sync connects to the chosen cloud service only after you configure and enable it, and it writes no logs. Rotating the screen or recreating the activity may clear the current items."),
                12, COLOR_MUTED, false);
        privacy.setLineSpacing(0, 1.15f);
        add(content, privacy, 16);

        setContentView(root);
        setupInsets(root);
        root.requestFocus();
    }

    private void renderItems() {
        listContainer.removeAllViews();
        if (items.isEmpty()) {
            TextView empty = textView(tr(
                    "还没有条目。输入文本后点击“添加文本”，或通过系统分享将文本发送到 Paste3000。",
                    "No items yet. Type text and tap “Add text”, or share text to Paste3000 from the system share sheet."),
                    14, COLOR_MUTED, false);
            empty.setLineSpacing(0, 1.15f);
            empty.setPadding(dp(4), dp(8), dp(4), dp(8));
            listContainer.addView(empty);
        } else {
            for (int i = 0; i < items.size(); i++) {
                Item item = items.get(i);
                LinearLayout card = new LinearLayout(this);
                card.setOrientation(LinearLayout.HORIZONTAL);
                card.setGravity(Gravity.CENTER_VERTICAL);
                card.setBackground(rounded(COLOR_CARD, COLOR_STROKE, 12));
                card.setPadding(dp(8), dp(8), dp(8), dp(8));

                CheckBox check = new CheckBox(this);
                check.setText(item.text);
                check.setTextColor(COLOR_TEXT);
                check.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
                check.setButtonTintList(ColorStateList.valueOf(COLOR_ACCENT));
                check.setChecked(item.selected);
                check.setEnabled(!busy);
                check.setAlpha(busy ? 0.45f : 1f);
                check.setMinHeight(dp(48));
                check.setSaveEnabled(false);
                check.setPadding(dp(4), dp(4), dp(4), dp(4));
                check.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
                check.setOnCheckedChangeListener((buttonView, isChecked) -> {
                    item.selected = isChecked;
                    updateControls();
                });
                card.addView(check, new LinearLayout.LayoutParams(
                        0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

                Button delete = secondaryButton(tr("删除", "Delete"));
                delete.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
                delete.setPadding(dp(8), dp(4), dp(8), dp(4));
                delete.setMinWidth(dp(48));
                delete.setMinHeight(dp(48));
                delete.setEnabled(!busy);
                delete.setAlpha(busy ? 0.45f : 1f);
                delete.setContentDescription(tr("删除：", "Delete: ") + preview(item.text));
                delete.setOnClickListener(v -> {
                    if (busy) return;
                    items.remove(item);
                    renderItems();
                    setStatus(tr("已删除", "Deleted"), false);
                });
                LinearLayout.LayoutParams deleteLp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                deleteLp.setMarginStart(dp(8));
                card.addView(delete, deleteLp);

                LinearLayout.LayoutParams cardLp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                if (i > 0) {
                    cardLp.topMargin = dp(8);
                }
                listContainer.addView(card, cardLp);
            }
        }
        listHeader.setText(isChinese
                ? "当前条目（" + items.size() + "/8）"
                : "Items (" + items.size() + "/8)");
        updateControls();
    }

    private void updateControls() {
        boolean idle = !busy;
        boolean hasItems = !items.isEmpty();
        boolean hasSelected = hasSelection();
        boolean allChosen = allSelected();
        addButton.setEnabled(idle);
        importButton.setEnabled(idle);
        exportButton.setEnabled(idle && hasItems);
        copyButton.setEnabled(idle && hasSelected);
        deleteSelectedButton.setEnabled(idle && hasSelected);
        clearButton.setEnabled(idle && hasItems);
        selectAllButton.setEnabled(idle && hasItems);
        selectAllButton.setText(allChosen ? tr("取消全选", "Deselect all") : tr("全选", "Select all"));
        passphraseInput.setEnabled(idle);
        applyEnabledAlpha(addButton, idle);
        applyEnabledAlpha(importButton, idle);
        applyEnabledAlpha(exportButton, idle && hasItems);
        applyEnabledAlpha(copyButton, idle && hasSelected);
        applyEnabledAlpha(deleteSelectedButton, idle && hasSelected);
        applyEnabledAlpha(clearButton, idle && hasItems);
        applyEnabledAlpha(selectAllButton, idle && hasItems);
        passphraseInput.setAlpha(idle ? 1f : 0.5f);
    }

    private static void applyEnabledAlpha(View view, boolean enabled) {
        view.setAlpha(enabled ? 1f : 0.45f);
    }

    private boolean hasSelection() {
        for (Item item : items) {
            if (item.selected) return true;
        }
        return false;
    }

    private boolean allSelected() {
        if (items.isEmpty()) return false;
        for (Item item : items) {
            if (!item.selected) return false;
        }
        return true;
    }

    void setBusy(boolean value) {
        busy = value;
        renderItems();
    }

    private void setStatus(String message, boolean error) {
        statusView.setText(message);
        statusView.setTextColor(error ? COLOR_ERROR : COLOR_MUTED);
    }

    private void addFromInput() {
        if (busy) return;
        String text = input.getText() == null ? "" : input.getText().toString();
        if (text.isEmpty()) {
            setStatus(tr("条目不能为空", "Item cannot be empty"), true);
            return;
        }
        if (utf8Length(text) > MAX_ITEM_BYTES) {
            setStatus(tr("单条最多 512 字节（UTF-8）", "Each item is limited to 512 UTF-8 bytes"), true);
            return;
        }
        if (items.size() >= MAX_ITEMS) {
            setStatus(tr("列表已满（最多 8 条）", "List is full (maximum 8 items)"), true);
            return;
        }
        items.add(new Item(text));
        input.setText("");
        renderItems();
        setStatus(tr("已添加", "Added"), false);
    }

    private void copySelected() {
        if (busy) return;
        StringBuilder builder = new StringBuilder();
        int count = 0;
        for (Item item : items) {
            if (!item.selected) continue;
            if (count > 0) builder.append('\n');
            builder.append(item.text);
            count++;
        }
        if (count == 0) {
            setStatus(tr("请先选择要复制的条目", "Select items to copy first"), true);
            return;
        }
        try {
            ClipboardManager clipboard = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
            if (clipboard == null) throw new IllegalStateException();
            clipboard.setPrimaryClip(ClipData.newPlainText("Paste3000", builder.toString()));
            setStatus(tr("已复制 ", "Copied ") + count + tr(" 条", " item(s)"), false);
        } catch (Exception e) {
            setStatus(tr("复制失败", "Copy failed"), true);
        }
    }

    private void deleteSelected() {
        if (busy) return;
        int removed = 0;
        Iterator<Item> iterator = items.iterator();
        while (iterator.hasNext()) {
            if (iterator.next().selected) {
                iterator.remove();
                removed++;
            }
        }
        if (removed == 0) {
            setStatus(tr("请先选择要删除的条目", "Select items to delete first"), true);
            return;
        }
        renderItems();
        setStatus(tr("已删除 ", "Deleted ") + removed + tr(" 条", " item(s)"), false);
    }

    private void toggleSelectAll() {
        if (busy || items.isEmpty()) return;
        boolean select = !allSelected();
        for (Item item : items) {
            item.selected = select;
        }
        renderItems();
    }

    private void confirmClearAll() {
        if (busy || items.isEmpty()) return;
        new AlertDialog.Builder(this)
                .setTitle(tr("清空全部", "Clear all"))
                .setMessage(tr("确定清空所有条目？", "Remove all items?"))
                .setPositiveButton(tr("清空", "Clear"), (dialog, which) -> {
                    items.clear();
                    renderItems();
                    setStatus(tr("已清空", "Cleared"), false);
                })
                .setNegativeButton(tr("取消", "Cancel"), null)
                .show();
    }

    private void handleIncomingIntent(Intent intent) {
        if (intent == null || !Intent.ACTION_SEND.equals(intent.getAction())) return;
        String type = intent.getType();
        if (type == null || !type.startsWith("text/plain")) return;
        CharSequence extra = intent.getCharSequenceExtra(Intent.EXTRA_TEXT);
        if (extra == null) return;
        String text = extra.toString();
        if (text.isEmpty()) return;
        if (busy) {
            setStatus(tr("请等待当前操作完成", "Please wait for the current operation"), true);
            return;
        }
        if (utf8Length(text) > MAX_ITEM_BYTES) {
            setStatus(tr("收到的文本超过 512 字节限制", "Shared text exceeds the 512-byte limit"), true);
            return;
        }
        if (items.size() >= MAX_ITEMS) {
            input.setText(text);
            setStatus(tr("列表已满，已将文本放入输入框", "List is full; the text was placed in the input field"), true);
            return;
        }
        items.add(new Item(text));
        renderItems();
        setStatus(tr("已接收分享文本", "Shared text added"), false);
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        handleIncomingIntent(intent);
    }

    private void startExport() {
        if (busy) return;
        if (items.isEmpty()) {
            setStatus(tr("没有可导出的条目", "No items to export"), true);
            return;
        }
        final String passphrase = getPassphrase();
        if (utf8Length(passphrase) < 12 || utf8Length(passphrase) > 128) {
            setStatus(tr("口令长度须为 12–128 个 UTF-8 字节", "Use 12–128 UTF-8 bytes"), true);
            return;
        }
        final List<String> plain = new ArrayList<>(items.size());
        for (Item item : items) {
            if (!isValidItem(item.text)) {
                setStatus(tr("有条目不符合格式要求", "An item is invalid"), true);
                return;
            }
            plain.add(item.text);
        }
        setBusy(true);
        setStatus(tr("正在准备加密文件…", "Preparing encrypted file…"), false);
        try {
            background.execute(() -> {
                byte[] sealed;
                try {
                    sealed = Snapshot.seal(plain, passphrase);
                    if (sealed == null || sealed.length == 0) throw new Exception();
                } catch (Exception e) {
                    runOnUi(() -> {
                        passphraseInput.setText("");
                        setBusy(false);
                        setStatus(tr("加密失败，请重试", "Encryption failed; please try again"), true);
                    });
                    return;
                }
                final byte[] result = sealed;
                runOnUi(() -> {
                    if (!busy) {
                        Arrays.fill(result, (byte) 0);
                        return;
                    }
                    pendingExportBytes = result;
                    passphraseInput.setText("");
                    setStatus(tr("请选择保存位置…", "Choose a save location…"), false);
                    launchCreateDocument();
                });
            });
        } catch (RuntimeException e) {
            passphraseInput.setText("");
            setBusy(false);
            setStatus(tr("无法启动后台任务", "Could not start background task"), true);
        }
    }

    private void launchCreateDocument() {
        String fileName = "paste3000-" + UUID.randomUUID().toString().toLowerCase(Locale.ROOT)
                + ".paste3000sync";
        Intent intent = new Intent(Intent.ACTION_CREATE_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("application/octet-stream");
        intent.putExtra(Intent.EXTRA_TITLE, fileName);
        try {
            startActivityForResult(intent, REQUEST_CREATE_DOCUMENT);
        } catch (RuntimeException e) {
            clearPendingExport();
            passphraseInput.setText("");
            setBusy(false);
            setStatus(tr("无法打开系统文件选择器", "Could not open the system file picker"), true);
        }
    }

    private void startImport() {
        if (busy) return;
        int length = utf8Length(getPassphrase());
        if (length < 12 || length > 128) {
            setStatus(tr("口令长度须为 12–128 个 UTF-8 字节", "Use 12–128 UTF-8 bytes"), true);
            return;
        }
        setBusy(true);
        setStatus(tr("请选择要导入的文件…", "Choose a file to import…"), false);
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("*/*");
        try {
            startActivityForResult(intent, REQUEST_OPEN_DOCUMENT);
        } catch (RuntimeException e) {
            passphraseInput.setText("");
            setBusy(false);
            setStatus(tr("无法打开系统文件选择器", "Could not open the system file picker"), true);
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        if (requestCode == DriveLogin.REQUEST) {
            if (syncPanel != null && syncPanel.result(requestCode, resultCode, data)) return;
            // The original Activity held the passphrase only in memory. Never reuse an orphan grant.
            setStatus(tr("授权期间页面已重建。请打开设备同步，重新连接 Google Drive 并按提示输入独立口令。",
                    "The screen was recreated. Open Device sync, reconnect Google Drive and re-enter your passphrase if asked."), true);
            return;
        }
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == REQUEST_CREATE_DOCUMENT) {
            handleExportResult(resultCode, data);
        } else if (requestCode == REQUEST_OPEN_DOCUMENT) {
            handleImportResult(resultCode, data);
        }
    }

    private static boolean selectedDocument(int resultCode, Intent data) {
        Uri uri = data == null ? null : data.getData();
        return resultCode == RESULT_OK && uri != null && "content".equals(uri.getScheme())
                && uri.getAuthority() != null && !uri.getAuthority().isEmpty();
    }

    private void handleExportResult(int resultCode, Intent data) {
        if (!selectedDocument(resultCode, data)) {
            clearPendingExport();
            passphraseInput.setText("");
            setBusy(false);
            setStatus(tr("已取消导出", "Export cancelled"), false);
            return;
        }
        final Uri uri = data.getData();
        final byte[] bytes = pendingExportBytes;
        pendingExportBytes = null;
        if (bytes == null) {
            passphraseInput.setText("");
            setBusy(false);
            setStatus(tr("没有待写入的数据，请重新导出", "No data to write; please export again"), true);
            return;
        }
        setStatus(tr("正在写入文件…", "Writing file…"), false);
        try {
            background.execute(() -> {
                boolean ok = false;
                try (OutputStream out = getContentResolver().openOutputStream(uri, "wt")) {
                    if (out == null) throw new IOException();
                    out.write(bytes);
                    out.flush();
                    ok = true;
                } catch (Exception e) {
                    ok = false;
                } finally {
                    Arrays.fill(bytes, (byte) 0);
                }
                final boolean success = ok;
                runOnUi(() -> {
                    passphraseInput.setText("");
                    setBusy(false);
                    setStatus(success ? tr("已导出", "Exported")
                            : tr("导出失败，请重试", "Export failed; please try again"), !success);
                });
            });
        } catch (RuntimeException e) {
            Arrays.fill(bytes, (byte) 0);
            passphraseInput.setText("");
            setBusy(false);
            setStatus(tr("无法启动后台任务", "Could not start background task"), true);
        }
    }

    private void handleImportResult(int resultCode, Intent data) {
        if (!selectedDocument(resultCode, data)) {
            passphraseInput.setText("");
            setBusy(false);
            setStatus(tr("已取消导入", "Import cancelled"), false);
            return;
        }
        final String passphrase = getPassphrase();
        passphraseInput.setText("");
        if (passphrase.isEmpty()) {
            setBusy(false);
            setStatus(tr("密码不能为空，请重新导入", "Passphrase is empty; please import again"), true);
            return;
        }
        final Uri uri = data.getData();
        setStatus(tr("正在读取并解密…", "Reading and decrypting…"), false);
        try {
            background.execute(() -> {
                List<String> opened = null;
                String failure = null;
                byte[] dataBytes = null;
                try (InputStream in = getContentResolver().openInputStream(uri)) {
                    if (in == null) throw new IOException();
                    dataBytes = readLimited(in, MAX_IMPORT_BYTES);
                } catch (TooLargeException e) {
                    failure = tr("文件超过 65536 字节限制", "File exceeds the 65536-byte limit");
                } catch (Exception e) {
                    failure = tr("无法读取文件", "Could not read file");
                }
                if (failure == null) {
                    try {
                        opened = Snapshot.open(dataBytes, passphrase);
                    } catch (Exception e) {
                        failure = tr("导入失败，请检查密码或文件", "Import failed; check the passphrase or file");
                    } finally {
                        if (dataBytes != null) {
                            Arrays.fill(dataBytes, (byte) 0);
                        }
                    }
                }
                final List<String> result = opened;
                final String error = failure;
                runOnUi(() -> {
                    if (error != null) {
                        setBusy(false);
                        setStatus(error, true);
                        return;
                    }
                    if (result == null || result.size() > MAX_ITEMS) {
                        setBusy(false);
                        setStatus(tr("文件内容不符合要求", "File content is invalid"), true);
                        return;
                    }
                    List<Item> imported = new ArrayList<>(result.size());
                    for (String text : result) {
                        if (text == null || text.isEmpty() || utf8Length(text) > MAX_ITEM_BYTES) {
                            setBusy(false);
                            setStatus(tr("文件内容不符合要求", "File content is invalid"), true);
                            return;
                        }
                        imported.add(new Item(text));
                    }
                    items.clear();
                    items.addAll(imported);
                    setBusy(false);
                    setStatus(tr("已导入 ", "Imported ") + imported.size() + tr(" 条", " item(s)"), false);
                });
            });
        } catch (RuntimeException e) {
            setBusy(false);
            setStatus(tr("无法启动后台任务", "Could not start background task"), true);
        }
    }

    private static byte[] readLimited(InputStream in, int maxBytes)
            throws IOException, TooLargeException {
        ByteArrayOutputStream out = new ByteArrayOutputStream(8192);
        byte[] buffer = new byte[8192];
        int total = 0;
        int read;
        while ((read = in.read(buffer)) != -1) {
            total += read;
            if (total > maxBytes) {
                throw new TooLargeException();
            }
            out.write(buffer, 0, read);
        }
        return out.toByteArray();
    }

    private String getPassphrase() {
        return passphraseInput.getText() == null ? "" : passphraseInput.getText().toString();
    }

    private static boolean isValidItem(String text) {
        return text != null && !text.isEmpty() && utf8Length(text) <= MAX_ITEM_BYTES;
    }

    private static int utf8Length(String text) {
        return text.getBytes(StandardCharsets.UTF_8).length;
    }

    private static String preview(String text) {
        String flat = text.replace('\n', ' ').replace('\r', ' ');
        int count = flat.codePointCount(0, flat.length());
        if (count <= 32) return flat;
        int end = flat.offsetByCodePoints(0, 32);
        return flat.substring(0, end) + "…";
    }

    private void clearPendingExport() {
        if (pendingExportBytes != null) {
            Arrays.fill(pendingExportBytes, (byte) 0);
            pendingExportBytes = null;
        }
    }

    private void runOnUi(Runnable action) {
        runOnUiThread(() -> {
            if (isFinishing() || isDestroyed()) return;
            action.run();
        });
    }

    private void openSyncPanel() {
        if (isFinishing() || isDestroyed()) return;
        if (syncPanel == null) {
            syncPanel = new SyncPanel(this);
        }
        syncPanel.show();
    }

    List<String> selectedTextsForSync() {
        List<String> selected = new ArrayList<>();
        for (Item item : items) {
            if (item.selected) {
                selected.add(item.text);
            }
        }
        return selected;
    }

    boolean canReplaceItemsFromSync(List<String> texts) {
        if (busy || texts == null || texts.size() > MAX_ITEMS) return false;
        for (String text : texts) {
            if (!isValidItem(text)) return false;
        }
        return true;
    }

    boolean replaceItemsFromSync(List<String> texts) {
        if (!canReplaceItemsFromSync(texts)) return false;
        items.clear();
        for (String text : texts) {
            items.add(new Item(text));
        }
        renderItems();
        setStatus(tr("已替换为同步批次（" + texts.size() + " 条）",
                "Replaced items from sync batch (" + texts.size() + ")"), false);
        return true;
    }
    @Override
    protected void onDestroy() {
        if (syncPanel != null) {
            syncPanel.destroy();
            syncPanel = null;
        }
        if (background != null) {
            background.shutdownNow();
        }
        clearPendingExport();
        if (passphraseInput != null) {
            passphraseInput.setText("");
        }
        items.clear();
        super.onDestroy();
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
        Button button = new Button(this);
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

    private Drawable buttonBackground(int fill, int stroke, int rippleColor, float radiusDp) {
        GradientDrawable content = rounded(fill, stroke, radiusDp);
        GradientDrawable mask = rounded(Color.WHITE, 0, radiusDp);
        return new RippleDrawable(ColorStateList.valueOf(rippleColor), content, mask);
    }

    private GradientDrawable rounded(int fill, int stroke, float radiusDp) {
        GradientDrawable drawable = new GradientDrawable();
        drawable.setColor(fill);
        drawable.setCornerRadius(dp(radiusDp));
        if (stroke != 0) {
            drawable.setStroke(dp(1), stroke);
        }
        return drawable;
    }

    private TextView textView(String text, float sizeSp, int color, boolean bold) {
        TextView view = new TextView(this);
        view.setText(text);
        view.setTextSize(TypedValue.COMPLEX_UNIT_SP, sizeSp);
        view.setTextColor(color);
        if (bold) {
            view.setTypeface(Typeface.DEFAULT_BOLD);
        }
        view.setSaveEnabled(false);
        return view;
    }

    private TextView sectionTitle(String text) {
        return textView(text, 14, COLOR_ACCENT, true);
    }

    private void add(LinearLayout parent, View child, float topDp) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.topMargin = dp(topDp);
        parent.addView(child, lp);
    }

    private LinearLayout buttonRow() {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setBaselineAligned(false);
        return row;
    }

    private void addRowButton(LinearLayout row, Button button, boolean first) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        if (!first) {
            lp.setMarginStart(dp(8));
        }
        row.addView(button, lp);
    }

    private int dp(float value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }

    private String tr(String zh, String en) {
        return isChinese ? zh : en;
    }
}
