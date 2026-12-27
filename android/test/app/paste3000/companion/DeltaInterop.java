package app.paste3000.companion;

import java.util.*;

public final class DeltaInterop {
    interface Check { void run() throws Exception; }

    static final String DEVICE = "ec6d9196-8cf6-486c-ad23-70e243dcb090";
    static final String OTHER = "392cb696-f32e-443f-b276-86166bf2eff5";
    static final long SEQ = 7L;
    static final String PASS = "synthetic only passphrase";
    static final List<String> ITEMS = Arrays.asList("来自电脑的便签 🌱", "Paste a line\nnext line");
    static void rejects(String label, Check c) throws Exception {
        try {
            c.run();
        } catch (IllegalArgumentException expected) {
            return;
        }
        throw new AssertionError("Accepted invalid delta: " + label);
    }

    static void check(boolean ok, String label) {
        if (!ok) throw new AssertionError(label);
    }

    static String repeat(String s, int count) {
        StringBuilder out = new StringBuilder();
        for (int i = 0; i < count; i++) out.append(s);
        return out.toString();
    }

    static String hex(byte[] bytes) {
        StringBuilder out = new StringBuilder(bytes.length * 2);
        for (byte b : bytes) out.append(String.format("%02x", b & 0xff));
        return out.toString();
    }

    static byte[] unhex(String value) {
        byte[] out = new byte[value.length() / 2];
        for (int i = 0; i < out.length; i++) {
            out[i] = (byte) Integer.parseInt(value.substring(i * 2, i * 2 + 2), 16);
        }
        return out;
    }

    public static void main(String[] args) throws Exception {
        check(args.length == 1, "desktop-produced test vector required");
        String desktopWire = args[0];

        // Desktop-compatible file naming and desktop-generated ciphertext import.
        check(DeltaCodec.name(DEVICE, SEQ).equals("p3-" + DEVICE + "-" + SEQ + ".p3delta"), "delta name");
        check(!desktopWire.isEmpty(), "desktop fixture present");
        byte[] desktop = unhex(desktopWire);
        check(DeltaCodec.open(desktop, DEVICE, SEQ, PASS).equals(ITEMS), "desktop wire import");
        check(desktop.length <= 65536, "desktop wire bound");

        // Mobile export round trip with CJK, emoji and newline, plus desktop wire check.
        byte[] mobile = DeltaCodec.seal(DEVICE, SEQ, ITEMS, PASS);
        check(!Arrays.equals(mobile, desktop), "fresh salt and nonce");
        check(DeltaCodec.open(mobile, DEVICE, SEQ, PASS).equals(ITEMS), "mobile round trip");
        check(mobile.length >= 71 && mobile.length <= 65536, "mobile wire bound");
        System.out.println("MOBILE_WIRE " + hex(mobile));

        // Boundary item sizes and batch size.
        List<String> maxItems = new ArrayList<String>();
        for (int i = 0; i < 8; i++) maxItems.add(repeat("x", 512));
        check(DeltaCodec.open(DeltaCodec.seal(DEVICE, SEQ, maxItems, PASS), DEVICE, SEQ, PASS).equals(maxItems),
                "8 x 512 bytes");
        List<String> multibyte = Collections.singletonList(repeat("é", 256));
        check(DeltaCodec.open(DeltaCodec.seal(DEVICE, SEQ, multibyte, PASS), DEVICE, SEQ, PASS).equals(multibyte),
                "512 UTF-8 bytes multibyte");

        // Wrong passphrase / sequence / device / tamper / wire size.
        rejects("wrong passphrase", () -> DeltaCodec.open(mobile, DEVICE, SEQ, "another passphrase"));
        rejects("wrong seq", () -> DeltaCodec.open(mobile, DEVICE, SEQ + 1, PASS));
        rejects("wrong device", () -> DeltaCodec.open(mobile, OTHER, SEQ, PASS));
        byte[] tampered = mobile.clone();
        tampered[tampered.length - 1] ^= 1;
        rejects("tampered wire", () -> DeltaCodec.open(tampered, DEVICE, SEQ, PASS));
        rejects("truncated wire", () -> DeltaCodec.open(Arrays.copyOf(mobile, 24), DEVICE, SEQ, PASS));
        rejects("empty wire", () -> DeltaCodec.open(new byte[0], DEVICE, SEQ, PASS));
        rejects("null wire", () -> DeltaCodec.open(null, DEVICE, SEQ, PASS));
        rejects("oversize wire", () -> DeltaCodec.open(new byte[65537], DEVICE, SEQ, PASS));

        // Sensitive text, unsafe control characters and item limits.
        for (String bad : new String[]{"", " ", "验证码", "123456", "password: synthetic",
                "https://example.invalid/path", "\u202eexample", "\ud800", repeat("a", 513)}) {
            rejects("item " + bad.length(), () -> DeltaCodec.seal(DEVICE, SEQ, Collections.singletonList(bad), PASS));
        }
        rejects("null item", () -> DeltaCodec.seal(DEVICE, SEQ, Collections.singletonList(null), PASS));
        rejects("empty batch", () -> DeltaCodec.seal(DEVICE, SEQ, Collections.<String>emptyList(), PASS));
        rejects("null batch", () -> DeltaCodec.seal(DEVICE, SEQ, null, PASS));
        rejects("9 items", () -> DeltaCodec.seal(DEVICE, SEQ, Collections.nCopies(9, "text"), PASS));
        List<String> oneBad = new ArrayList<String>(Arrays.asList("ok", "ok"));
        oneBad.add("");
        rejects("empty inside batch", () -> DeltaCodec.seal(DEVICE, SEQ, oneBad, PASS));

        // Device, sequence and passphrase validation.
        for (String bad : new String[]{"", null, DEVICE.toUpperCase(Locale.ROOT), "not-a-uuid",
                "ec6d9196-8cf6-186c-ad23-70e243dcb090",
                "ec6d9196-8cf6-486c-0023-70e243dcb090",
                "ec6d9196-8cf6-486c-ad23-70e243dcb0900", DEVICE + " "}) {
            rejects("device " + bad, () -> DeltaCodec.seal(bad, SEQ, ITEMS, PASS));
            rejects("open device " + bad, () -> DeltaCodec.open(mobile, bad, SEQ, PASS));
            rejects("name device " + bad, () -> DeltaCodec.name(bad, SEQ));
        }
        rejects("seq 0", () -> DeltaCodec.seal(DEVICE, 0, ITEMS, PASS));
        rejects("seq negative", () -> DeltaCodec.seal(DEVICE, -1, ITEMS, PASS));
        rejects("open seq 0", () -> DeltaCodec.open(mobile, DEVICE, 0, PASS));
        rejects("name seq 0", () -> DeltaCodec.name(DEVICE, 0));
        for (String bad : new String[]{"", null, "short", repeat("p", 129), "passphrase with\nnewline"}) {
            rejects("passphrase " + bad, () -> DeltaCodec.seal(DEVICE, SEQ, ITEMS, bad));
            rejects("open passphrase " + bad, () -> DeltaCodec.open(mobile, DEVICE, SEQ, bad));
        }
        byte[] minKeyWire = DeltaCodec.seal(DEVICE, SEQ, ITEMS, repeat("p", 12));
        check(DeltaCodec.open(minKeyWire, DEVICE, SEQ, repeat("p", 12)).equals(ITEMS), "12 byte passphrase");
        String maxKey = repeat("p", 128);
        byte[] maxKeyWire = DeltaCodec.seal(DEVICE, SEQ, ITEMS, maxKey);
        check(DeltaCodec.open(maxKeyWire, DEVICE, SEQ, maxKey).equals(ITEMS), "128 byte passphrase");
        System.out.println("PASS delta interop: desktop fixture, mobile export, round trip, strict refusals");
    }
}
