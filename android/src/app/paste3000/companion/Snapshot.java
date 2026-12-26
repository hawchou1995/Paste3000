package app.paste3000.companion;

import java.nio.ByteBuffer;
import java.nio.CharBuffer;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/** The JNI call takes standard UTF-8, with a two-byte length prefix per item. */
final class Snapshot {
    static { System.loadLibrary("paste3000_mobile"); }
    private Snapshot() {}
    private static native byte[] transform(boolean seal, byte[] data, byte[] key);

    private static byte[] utf8(String text) {
        if (text == null || text.isEmpty() || text.length() > 512) throw new IllegalArgumentException();
        try {
            ByteBuffer buffer = StandardCharsets.UTF_8.newEncoder().encode(CharBuffer.wrap(text));
            byte[] bytes = new byte[buffer.remaining()];
            buffer.get(bytes);
            if (buffer.hasArray()) Arrays.fill(buffer.array(), (byte) 0);
            return bytes;
        } catch (CharacterCodingException error) { throw new IllegalArgumentException(); }
    }

    private static byte[] run(boolean seal, byte[] data, String passphrase) {
        byte[] key = utf8(passphrase);
        try {
            if (key.length < 12 || key.length > 128) throw new IllegalArgumentException();
            byte[] result = transform(seal, data, key);
            if (result == null) throw new IllegalArgumentException();
            return result;
        } finally { Arrays.fill(key, (byte) 0); }
    }

    static byte[] seal(List<String> items, String passphrase) {
        if (items == null || items.isEmpty() || items.size() > 8) throw new IllegalArgumentException();
        ByteBuffer buffer = ByteBuffer.allocate(8 * 514);
        try {
            for (String item : items) {
                byte[] bytes = utf8(item);
                try {
                    if (bytes.length > 512) throw new IllegalArgumentException();
                    buffer.putShort((short) bytes.length).put(bytes);
                } finally { Arrays.fill(bytes, (byte) 0); }
            }
            byte[] data = Arrays.copyOf(buffer.array(), buffer.position());
            try { return run(true, data, passphrase); }
            finally { Arrays.fill(data, (byte) 0); }
        } finally { Arrays.fill(buffer.array(), (byte) 0); }
    }

    static List<String> open(byte[] data, String passphrase) {
        if (data == null || data.length > 65536) throw new IllegalArgumentException();
        byte[] result = run(false, data, passphrase);
        try {
            ByteBuffer buffer = ByteBuffer.wrap(result);
            List<String> items = new ArrayList<>();
            while (buffer.hasRemaining()) {
                if (items.size() >= 8 || buffer.remaining() < 2) throw new IllegalArgumentException();
                int length = buffer.getShort();
                if (length <= 0 || length > 512 || length > buffer.remaining()) throw new IllegalArgumentException();
                items.add(new String(result, buffer.position(), length, StandardCharsets.UTF_8));
                buffer.position(buffer.position() + length);
            }
            if (items.isEmpty()) throw new IllegalArgumentException();
            return items;
        } finally { Arrays.fill(result, (byte) 0); }
    }
}
