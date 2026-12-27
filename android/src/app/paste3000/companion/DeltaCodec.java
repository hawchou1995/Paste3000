package app.paste3000.companion;

import java.nio.ByteBuffer;
import java.nio.CharBuffer;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/** Standard UTF-8 JNI framing: device(36) + seq(8) + 2-byte length-prefixed items or wire. */
final class DeltaCodec {
    static { System.loadLibrary("paste3000_mobile"); }
    private DeltaCodec() {}
    private static native byte[] transform(boolean seal, byte[] data, byte[] key);
    private static native String deltaName(String device, long seq);

    private static void checkDevice(String device) {
        if (device == null || device.length() != 36) throw new IllegalArgumentException();
        for (int i = 0; i < 36; i++) {
            char c = device.charAt(i);
            if (i == 8 || i == 13 || i == 18 || i == 23) {
                if (c != '-') throw new IllegalArgumentException();
            } else if (i == 14) {
                if (c != '4') throw new IllegalArgumentException();
            } else if (i == 19) {
                if (c != '8' && c != '9' && c != 'a' && c != 'b') throw new IllegalArgumentException();
            } else if (!((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f'))) {
                throw new IllegalArgumentException();
            }
        }
    }

    private static void checkSeq(long seq) {
        if (seq <= 0) throw new IllegalArgumentException();
    }

    private static byte[] utf8(String text, int maxBytes, boolean allowEmpty) {
        if (text == null || (!allowEmpty && text.isEmpty())) throw new IllegalArgumentException();
        try {
            ByteBuffer buffer = StandardCharsets.UTF_8.newEncoder().encode(CharBuffer.wrap(text));
            byte[] bytes = new byte[buffer.remaining()];
            buffer.get(bytes);
            if (buffer.hasArray()) Arrays.fill(buffer.array(), (byte) 0);
            if (bytes.length > maxBytes) {
                Arrays.fill(bytes, (byte) 0);
                throw new IllegalArgumentException();
            }
            return bytes;
        } catch (CharacterCodingException error) { throw new IllegalArgumentException(); }
    }

    private static byte[] utf8Key(String passphrase) {
        if (passphrase == null) throw new IllegalArgumentException();
        for (int i = 0; i < passphrase.length(); i++) {
            if (Character.isISOControl(passphrase.charAt(i))) throw new IllegalArgumentException();
        }
        byte[] key = utf8(passphrase, 128, false);
        if (key.length < 12) {
            Arrays.fill(key, (byte) 0);
            throw new IllegalArgumentException();
        }
        return key;
    }

    private static byte[] run(boolean seal, byte[] data, String passphrase) {
        byte[] key = utf8Key(passphrase);
        try {
            byte[] result = transform(seal, data, key);
            if (result == null) throw new IllegalArgumentException();
            return result;
        } finally { Arrays.fill(key, (byte) 0); }
    }

    static String name(String device, long seq) {
        checkDevice(device);
        checkSeq(seq);
        String result = deltaName(device, seq);
        if (result == null) throw new IllegalArgumentException();
        return result;
    }

    static byte[] seal(String device, long seq, List<String> items, String passphrase) {
        checkDevice(device);
        checkSeq(seq);
        if (items == null || items.isEmpty() || items.size() > 8) throw new IllegalArgumentException();
        byte[] id = device.getBytes(StandardCharsets.US_ASCII);
        ByteBuffer buffer = ByteBuffer.allocate(36 + 8 + 8 * 514);
        try {
            buffer.put(id).putLong(seq);
            for (String item : items) {
                byte[] bytes = utf8(item, 512, false);
                try { buffer.putShort((short) bytes.length).put(bytes); }
                finally { Arrays.fill(bytes, (byte) 0); }
            }
            byte[] data = Arrays.copyOf(buffer.array(), buffer.position());
            try { return run(true, data, passphrase); }
            finally { Arrays.fill(data, (byte) 0); }
        } finally { Arrays.fill(buffer.array(), (byte) 0); }
    }

    static List<String> open(byte[] wire, String device, long seq, String passphrase) {
        if (wire == null || wire.length > 65536) throw new IllegalArgumentException();
        checkDevice(device);
        checkSeq(seq);
        byte[] id = device.getBytes(StandardCharsets.US_ASCII);
        ByteBuffer frame = ByteBuffer.allocate(36 + 8 + wire.length);
        try {
            frame.put(id).putLong(seq).put(wire);
            byte[] data = frame.array();
            byte[] result = run(false, data, passphrase);
            try {
                ByteBuffer buffer = ByteBuffer.wrap(result);
                List<String> items = new ArrayList<String>();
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
        } finally { Arrays.fill(frame.array(), (byte) 0); }
    }
}
