package app.paste3000.companion;

import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.*;

public final class Interop {
    interface Check { void run() throws Exception; }
    static void rejects(Check c) throws Exception {
        try { c.run(); } catch (IllegalArgumentException expected) { return; }
        throw new AssertionError("Invalid snapshot accepted");
    }
    public static void main(String[] args) throws Exception {
        byte[] old = Files.readAllBytes(Paths.get(args[0]));
        String key = "demo interop only";
        List<String> expected = Arrays.asList("来自电脑的便签 🌱", "Paste a line\nnext line");
        if (!Snapshot.open(old, key).equals(expected)) throw new AssertionError();
        byte[] data = Snapshot.seal(expected, key);
        if (!Snapshot.open(data,key).equals(expected) || Arrays.equals(data,old)) throw new AssertionError();
        Files.write(Paths.get(args[1]),data);
        rejects(() -> Snapshot.open(data, "another passphrase"));
        data[data.length-1] ^= 1;
        rejects(() -> Snapshot.open(data, key));
        rejects(() -> Snapshot.seal(Collections.singletonList("验证码"),key));
        rejects(() -> Snapshot.seal(Collections.nCopies(9,"text"),key));
        rejects(() -> Snapshot.seal(Collections.singletonList("\ud800"),key));
        rejects(() -> Snapshot.open(new byte[65537],key));
        System.out.println("PASS desktop import, mobile export, round trip, six refusal cases");
    }
}
