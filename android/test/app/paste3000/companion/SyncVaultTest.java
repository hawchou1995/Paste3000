package app.paste3000.companion;

import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.util.Arrays;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;

/** JVM-only tests for the pure JCA codec; never touches Android classes or real keys. */
public final class SyncVaultTest {
    interface Check {
        void run() throws Exception;
    }

    private static void rejects(Check check) throws Exception {
        try {
            check.run();
        } catch (GeneralSecurityException expected) {
            return;
        }
        throw new AssertionError("Invalid vault data accepted");
    }

    private static SecretKey key() throws Exception {
        KeyGenerator generator = KeyGenerator.getInstance("AES");
        generator.init(256);
        return generator.generateKey();
    }

    public static void main(String[] args) throws Exception {
        SecretKey key = key();
        SecretKey other = key();
        byte[] plain = "vault payload \u72b6\u6001\n".getBytes(StandardCharsets.UTF_8);
        byte[] sealed = SyncVault.Codec.seal(key, plain);
        if (!Arrays.equals(plain, SyncVault.Codec.open(key, sealed))) {
            throw new AssertionError("Roundtrip mismatch");
        }

        byte[] empty = SyncVault.Codec.seal(key, new byte[0]);
        if (SyncVault.Codec.open(key, empty).length != 0) {
            throw new AssertionError("Empty roundtrip mismatch");
        }

        byte[] again = SyncVault.Codec.seal(key, plain);
        if (Arrays.equals(sealed, again)) {
            throw new AssertionError("Ciphertext reused");
        }
        if (Arrays.equals(Arrays.copyOfRange(sealed, 6, 18), Arrays.copyOfRange(again, 6, 18))) {
            throw new AssertionError("IV reused");
        }
        if (!Arrays.equals(plain, SyncVault.Codec.open(key, again))) {
            throw new AssertionError("Second roundtrip mismatch");
        }

        rejects(() -> SyncVault.Codec.open(other, sealed));
        rejects(() -> SyncVault.Codec.open(key, tampered(sealed, sealed.length - 1, 1)));
        rejects(() -> SyncVault.Codec.open(key, tampered(sealed, 6, 1)));
        rejects(() -> SyncVault.Codec.open(key, tampered(sealed, 4, 2)));
        rejects(() -> SyncVault.Codec.open(key, tampered(sealed, 0, 1)));
        rejects(() -> SyncVault.Codec.open(key, Arrays.copyOf(sealed, sealed.length - 1)));
        rejects(() -> SyncVault.Codec.open(key, Arrays.copyOf(sealed, 33)));
        rejects(() -> SyncVault.Codec.open(key, Arrays.copyOf(sealed, 17)));
        rejects(() -> SyncVault.Codec.open(key, new byte[0]));
        rejects(() -> SyncVault.Codec.open(key, Arrays.copyOf(sealed, sealed.length + 1)));
        rejects(() -> SyncVault.Codec.seal(key, new byte[SyncVault.Codec.MAX_PLAINTEXT + 1]));
        rejects(() -> SyncVault.Codec.seal(key, null));
        rejects(() -> SyncVault.Codec.open(key, null));

        byte[] max = SyncVault.Codec.seal(key, new byte[SyncVault.Codec.MAX_PLAINTEXT]);
        if (SyncVault.Codec.open(key, max).length != SyncVault.Codec.MAX_PLAINTEXT) {
            throw new AssertionError("Maximum size roundtrip mismatch");
        }
        System.out.println("PASS SyncVault codec: roundtrip, empty, randomization, tamper, "
                + "truncation, wrong key, size limit, null refusal");
    }

    private static byte[] tampered(byte[] data, int index, int mask) {
        byte[] copy = data.clone();
        copy[index] ^= (byte) mask;
        return copy;
    }
}
