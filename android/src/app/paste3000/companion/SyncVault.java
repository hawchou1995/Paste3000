package app.paste3000.companion;

import android.content.Context;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.AtomicFile;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.security.GeneralSecurityException;
import java.security.Key;
import java.security.KeyStore;
import java.security.SecureRandom;
import java.util.Arrays;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/**
 * Private, fail-closed vault: one AES-256-GCM key per install, versioned AAD,
 * atomic replacement, no plaintext, no fallback and no logging.
 */
final class SyncVault {
    private static final String STORE = "AndroidKeyStore";
    private static final String ALIAS = "paste3000.sync.vault.v1";
    private static final String FILE_NAME = "paste3000-sync-vault.bin";

    private final Context context;

    SyncVault(Context context) {
        if (context == null) throw new NullPointerException();
        this.context = context;
    }

    byte[] load() throws IOException {
        try {
            AtomicFile file = file();
            try (InputStream in = openOrNull(file)) {
                if (in == null) return null;
                SecretKey key = existingKey();
                if (key == null) throw new IOException();
                return Codec.open(key, readLimited(in, Codec.MAX_SEALED));
            }
        } catch (Exception e) {
            throw new IOException();
        }
    }

    void save(byte[] data) throws IOException {
        try {
            if (data == null || data.length > Codec.MAX_PLAINTEXT) throw new IOException();
            AtomicFile file = file();
            SecretKey key = existingKey();
            if (key == null) {
                if (hasState(file)) throw new IOException();
                key = createKey();
            }
            byte[] sealed = Codec.seal(key, data);
            FileOutputStream out = null;
            boolean done = false;
            try {
                out = file.startWrite();
                out.write(sealed);
                file.finishWrite(out);
                done = true;
            } finally {
                if (!done && out != null) file.failWrite(out);
            }
            if (!written(file, sealed)) throw new IOException();
        } catch (Exception e) {
            throw new IOException();
        }
    }

    void clear() throws IOException {
        boolean failed = false;
        try {
            AtomicFile file = file();
            file.delete();
            File base = file.getBaseFile();
            File pending = new File(base.getPath() + ".new");
            pending.delete();
            if (base.exists() || new File(base.getPath() + ".bak").exists() || pending.exists()) {
                failed = true;
            }
        } catch (Exception e) {
            failed = true;
        }
        try {
            KeyStore keys = KeyStore.getInstance(STORE);
            keys.load(null);
            if (keys.containsAlias(ALIAS)) {
                keys.deleteEntry(ALIAS);
                KeyStore check = KeyStore.getInstance(STORE);
                check.load(null);
                if (check.containsAlias(ALIAS)) failed = true;
            }
        } catch (Exception e) {
            failed = true;
        }
        if (failed) throw new IOException();
    }

    private AtomicFile file() throws IOException {
        File dir = context.getNoBackupFilesDir();
        if (dir == null) throw new IOException();
        if (!dir.isDirectory() && !dir.mkdirs() && !dir.isDirectory()) throw new IOException();
        return new AtomicFile(new File(dir, FILE_NAME));
    }

    private static InputStream openOrNull(AtomicFile file) throws IOException {
        try {
            return file.openRead();
        } catch (FileNotFoundException e) {
            File base = file.getBaseFile();
            File dir = base.getParentFile();
            if (!base.exists() && dir != null && dir.isDirectory() && dir.canRead()) {
                return null;
            }
            throw new IOException();
        }
    }

    private static boolean hasState(AtomicFile file) {
        File base = file.getBaseFile();
        return base.exists() || new File(base.getPath() + ".bak").exists();
    }

    private static boolean written(AtomicFile file, byte[] expected) {
        try (InputStream in = file.openRead()) {
            return Arrays.equals(readLimited(in, Codec.MAX_SEALED), expected);
        } catch (Exception e) {
            return false;
        }
    }

    private static byte[] readLimited(InputStream in, int max) throws IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream(65536);
        byte[] buffer = new byte[8192];
        int total = 0;
        int read;
        while ((read = in.read(buffer)) != -1) {
            total += read;
            if (total > max) throw new IOException();
            out.write(buffer, 0, read);
        }
        return out.toByteArray();
    }

    private static SecretKey existingKey() throws Exception {
        KeyStore keys = KeyStore.getInstance(STORE);
        keys.load(null);
        Key key = keys.getKey(ALIAS, null);
        if (key == null) return null;
        if (!(key instanceof SecretKey)) throw new GeneralSecurityException();
        return (SecretKey) key;
    }

    private static SecretKey createKey() throws Exception {
        KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE);
        generator.init(new KeyGenParameterSpec.Builder(ALIAS,
                KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .setRandomizedEncryptionRequired(true)
                .build());
        return generator.generateKey();
    }

    /** Pure JCA AES-256-GCM codec shared with the offline JVM test. */
    static final class Codec {
        static final int MAX_PLAINTEXT = 4 * 1024 * 1024;

        private static final byte[] MAGIC = {'P', '3', 'S', 'V'};
        private static final byte VERSION = 1;
        private static final int IV_LENGTH = 12;
        private static final int HEADER_LENGTH = MAGIC.length + 2;
        private static final int TAG_BITS = 128;
        private static final int TAG_BYTES = TAG_BITS / 8;
        static final int MAX_SEALED = HEADER_LENGTH + IV_LENGTH + MAX_PLAINTEXT + TAG_BYTES;
        private static final String TRANSFORMATION = "AES/GCM/NoPadding";
        private static final SecureRandom RANDOM = new SecureRandom();

        private Codec() {
        }

        static byte[] seal(SecretKey key, byte[] plain) throws GeneralSecurityException {
            if (key == null || plain == null || plain.length > MAX_PLAINTEXT) {
                throw new GeneralSecurityException();
            }
            Cipher cipher = Cipher.getInstance(TRANSFORMATION);
            cipher.init(Cipher.ENCRYPT_MODE, key, RANDOM);
            byte[] iv = cipher.getIV();
            if (iv == null || iv.length != IV_LENGTH) throw new GeneralSecurityException();
            byte[] header = header();
            cipher.updateAAD(header);
            byte[] ciphertext = cipher.doFinal(plain);
            byte[] sealed = new byte[HEADER_LENGTH + IV_LENGTH + ciphertext.length];
            System.arraycopy(header, 0, sealed, 0, HEADER_LENGTH);
            System.arraycopy(iv, 0, sealed, HEADER_LENGTH, IV_LENGTH);
            System.arraycopy(ciphertext, 0, sealed, HEADER_LENGTH + IV_LENGTH, ciphertext.length);
            return sealed;
        }

        static byte[] open(SecretKey key, byte[] sealed) throws GeneralSecurityException {
            if (key == null || sealed == null
                    || sealed.length < HEADER_LENGTH + IV_LENGTH + TAG_BYTES
                    || sealed.length > MAX_SEALED) {
                throw new GeneralSecurityException();
            }
            byte[] header = header();
            for (int i = 0; i < HEADER_LENGTH; i++) {
                if (sealed[i] != header[i]) throw new GeneralSecurityException();
            }
            Cipher cipher = Cipher.getInstance(TRANSFORMATION);
            cipher.init(Cipher.DECRYPT_MODE, key,
                    new GCMParameterSpec(TAG_BITS, sealed, HEADER_LENGTH, IV_LENGTH));
            cipher.updateAAD(header);
            byte[] plain = cipher.doFinal(sealed, HEADER_LENGTH + IV_LENGTH,
                    sealed.length - HEADER_LENGTH - IV_LENGTH);
            if (plain.length > MAX_PLAINTEXT) throw new GeneralSecurityException();
            return plain;
        }

        private static byte[] header() {
            byte[] header = new byte[HEADER_LENGTH];
            System.arraycopy(MAGIC, 0, header, 0, MAGIC.length);
            header[MAGIC.length] = VERSION;
            header[MAGIC.length + 1] = (byte) IV_LENGTH;
            return header;
        }
    }
}
