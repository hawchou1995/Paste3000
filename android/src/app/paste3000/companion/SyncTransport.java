package app.paste3000.companion;

import java.io.IOException;

/** Immutable cloud objects. Only a verified absence is returned as null. */
interface SyncTransport {
    final class Auth extends IOException { private static final long serialVersionUID = 1L; }
    final class Conflict extends IOException { private static final long serialVersionUID = 1L; }
    byte[] get(String name) throws IOException;
    String reserve() throws IOException;
    void create(String name, byte[] data, String id) throws IOException;
}
