//! Native desktop panel layout and keyboard focus contract.
//!
//! Preferred client 492 x 556 logical pixels, minimum 460 x 400. Top to bottom:
//! header buttons (language, capture), capture status, the real search
//! LineEdit, result ListView, pagination buttons, status line, and action
//! buttons (Copy, Paste back, Hide, Quit). Wake/reopen and every OS focus gain
//! call `focus-search()`, so the real search LineEdit is ready for typing.
//! Keyboard-only fallback follows declaration order: language, capture, search,
//! Previous, Next, Copy, Paste back, Hide, Quit.

slint::slint! {
    #[edition = "1.19"]
    import { Button, LineEdit, ListView, HorizontalBox, VerticalBox } from "std-widgets.slint";
    export struct Entry { key: string, summary: string }
    export component DesktopPanel inherits Window {
        title: "Paste3000";
        preferred-width: 492px; preferred-height: 556px;
        min-width: 460px; min-height: 400px;
        background: #11181c;
        in property <bool> zh: true;
        in property <bool> listening;
        in property <bool> pasteable;
        in property <bool> previous;
        in property <bool> more;
        in property <string> selection;
        in property <string> status;
        in property <string> range;
        in property <[Entry]> entries;
        in-out property <string> query;
        out property <bool> search-focused: search.has-focus;
        callback dispatch();
        callback capture();
        callback language();
        callback browse(int);
        callback choose(string);
        callback copy();
        callback paste();
        callback dismiss();
        callback exit-app();
        public function focus-search() {
            search.focus();
        }
        VerticalBox {
            padding: 16px; spacing: 9px;
            HorizontalBox {
                padding: 0; spacing: 8px;
                Text { text: "Paste3000"; color: #f5d06a; font-size: 23px; font-weight: 700; }
                Rectangle { horizontal-stretch: 1; }
                Button { text: root.zh ? "EN" : "中文"; clicked => { root.language(); } }
                Button { text: root.listening ? (root.zh ? "暂停记录" : "Pause capture") : (root.zh ? "开启记录" : "Start capture"); clicked => { root.capture(); } }
            }
            Text {
                text: root.listening ? (root.zh ? "正在保存新复制的纯文本 · 仅存于本机" : "Saving new plain text on this device") : (root.zh ? "记录已关闭 · 开启后只保存新复制的纯文本" : "Capture is off. Only new plain text will be saved.");
                color: root.listening ? #82dfbf : #bbcacf; font-size: 13px; overflow: elide;
            }
            search := LineEdit {
                placeholder-text: root.zh ? "搜索本机历史" : "Search local history";
                text <=> root.query;
                edited(value) => { root.browse(0); }
            }
            Rectangle {
                border-radius: 8px; background: #1a242a; clip: true; vertical-stretch: 1;
                if root.entries.length == 0 : Text {
                    text: root.query == "" ? (root.zh ? "暂无记录" : "No items yet") : (root.zh ? "没有匹配的文本" : "No matching text");
                    color: #acbdc5; horizontal-alignment: center; vertical-alignment: center;
                }
                ListView {
                    for entry in root.entries : Rectangle {
                        height: 43px; background: entry.key == root.selection ? #364b4d : area.has-hover ? #27353b : #1a242a;
                        Rectangle { width: 3px; background: entry.key == root.selection ? #f5d06a : transparent; }
                        Text { x: 13px; width: parent.width - 26px; text: entry.summary; color: #edf1f4; overflow: elide; font-size: 15px; }
                        area := TouchArea { clicked => { root.choose(entry.key); } }
                    }
                }
            }
            HorizontalBox {
                padding: 0; spacing: 6px;
                Text { text: root.range; color: #acbdc5; horizontal-stretch: 1; }
                Button { text: root.zh ? "上一页" : "Previous"; enabled: root.previous; clicked => { root.browse(-1); } }
                Button { text: root.zh ? "下一页" : "Next"; enabled: root.more; clicked => { root.browse(1); } }
            }
            Text { text: root.status; color: #f5d06a; font-size: 13px; overflow: elide; }
            HorizontalBox {
                padding: 0; spacing: 6px;
                Button { text: root.zh ? "复制" : "Copy"; enabled: root.selection != ""; clicked => { root.copy(); } }
                Button { text: root.zh ? "粘贴到原窗口" : "Paste back"; enabled: root.selection != "" && root.pasteable; clicked => { root.paste(); } }
                Button { text: root.zh ? "隐藏" : "Hide"; clicked => { root.dismiss(); } }
                Button { text: root.zh ? "退出" : "Quit"; clicked => { root.exit-app(); } }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn panel_exposes_real_search_focus_entry() {
        let source = include_str!("panel.rs");
        let production = source.split("#[cfg(test)]").next().unwrap();
        assert!(production.contains("search := LineEdit"));
        assert!(production.contains("public function focus-search()"));
        assert!(production.contains("search.focus();"));
        assert!(production.contains("out property <bool> search-focused: search.has-focus;"));
    }
}
