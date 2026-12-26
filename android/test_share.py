"""Run the companion's share callbacks on the host JVM, with synthetic Android state."""
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory


source = (Path(__file__).parent / 'src/app/paste3000/companion/MainActivity.java').read_text(encoding='utf-8')


def callback(signature):
    # Keep the production method including its declaration. Only the surrounding
    # framework and UI are doubles, so a change to either delivery path is tested.
    start = source.index('    ' + signature + '(')
    return source[start:source.index('\n    }', start) + 6]


fixture = """
import java.util.*;
import java.util.concurrent.*;
import java.nio.charset.StandardCharsets;

class ShareLifecycle {
    static class Intent {
        static final String ACTION_SEND = "send", EXTRA_TEXT = "text";
        final String text;
        Intent() { this(null); }
        Intent(String value) { text = value; }
        String getAction() { return text == null ? "main" : ACTION_SEND; }
        String getType() { return "text/plain"; }
        CharSequence getCharSequenceExtra(String key) { return EXTRA_TEXT.equals(key) ? text : null; }
    }
    static class Bundle {}
    static class Window { static final int FEATURE_NO_TITLE = 1; }
    static class Activity {
        Intent launch;
        Intent getIntent() { return launch; }
        void setIntent(Intent i) { launch = i; }
        void onCreate(Bundle state) {}
        void onNewIntent(Intent i) {}
        void requestWindowFeature(int feature) {}
    }
    static class Item { final String text; Item(String value) { text = value; } }
    static class Screen extends Activity {
        final List<Item> items = new ArrayList<>();
        ExecutorService background;
        boolean busy, isChinese;
        static final int MAX_ITEMS = 8, MAX_ITEM_BYTES = 512;
        static class Input { void setText(String value) {} }
        final Input input = new Input();
        void configureWindow() {}
        void buildUi() {}
        void renderItems() {}
        String tr(String zh, String en) { return en; }
        void setStatus(String value, boolean error) {}
        int utf8Length(String value) { return value.getBytes(StandardCharsets.UTF_8).length; }
        Screen(Intent launch, Bundle state) { setIntent(launch); onCreate(state); }
        void expect(String... values) {
            if (items.size() != values.length) throw new AssertionError("Unexpected share count: " + items.size());
            for (int i = 0; i < values.length; ++i)
                if (!values[i].equals(items.get(i).text)) throw new AssertionError("Wrong delivery order");
        }
        void expectConsumed() {
            if (getIntent() != null && getIntent().text != null) throw new AssertionError("Retained share");
        }
""" + '\n'.join(callback(s) for s in ('protected void onCreate', 'private void handleIncomingIntent',
                                      'protected void onNewIntent')) + """
    }
    public static void main(String[] args) {
        Screen first = new Screen(new Intent("one"), null);
        first.expect("one");
        first.items.clear();
        // A new framework copy of the original Intent can survive process death.
        Screen restored = new Screen(new Intent("one"), new Bundle());
        if (!restored.items.isEmpty()) throw new AssertionError("Deleted share replayed on recreation");
        first.expectConsumed();
        restored.expectConsumed();
        restored.onNewIntent(new Intent("two"));
        restored.expect("two");
        restored.expectConsumed();
        restored.items.clear();
        Screen rotated = new Screen(new Intent("two"), new Bundle());
        rotated.expect();
        rotated.onNewIntent(new Intent("two"));
        rotated.expect("two");
        rotated.onNewIntent(new Intent("three"));
        rotated.expect("two", "three");
        rotated.expectConsumed();
        new Screen(new Intent(), null).expect();
        System.out.println("PASS share lifecycle: launch, delete, recreate, new delivery, repeat share");
    }
}
"""
with TemporaryDirectory(dir=sys.argv[1]) as temp:
    java = Path(temp) / 'ShareLifecycle.java'
    java.write_text(fixture, encoding='utf-8')
    subprocess.run(['javac', '-encoding', 'UTF-8', '--release', '8', '-d', temp, java], check=True)
    subprocess.run(['java', '-cp', temp, 'ShareLifecycle'], check=True)
