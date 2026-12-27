package app.paste3000.companion;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.*;
import java.util.concurrent.atomic.AtomicBoolean;

/** A single destination. Only the vault may persist encode() output. */
final class SyncQueue {
    interface Disk { void save(byte[] bytes) throws IOException; }
    static final int IDLE=0, OK=1, OFFLINE=2, AUTH=3, CONFLICT=4, BLOCKED=5;
    static final class Batch {
        final long seq;
        final byte[] wire;
        String id;
        Batch(long seq, byte[] wire) { this.seq=seq; this.wire=wire; }
    }
    static final class Peer {
        long next=1;
        boolean trusted=true;
        byte[] waiting;
        String claim;
    }
    final Deque<Batch> pending=new ArrayDeque<>();
    final Map<String,Peer> peers=new LinkedHashMap<>();
    String device=UUID.randomUUID().toString();
    String kind="", endpoint="", user="", password="", bucket="", region="", token="", pass="", scope="";
    long next=1, lastRun;
    int result;
    boolean enabled;

    private static void require(boolean ok) { if (!ok) throw new IllegalArgumentException(); }
    private static void uuid(String s) {
        UUID id=UUID.fromString(s);
        require(id.toString().equals(s) && id.version()==4 && id.variant()==2);
    }
    void configure(String type, String url, String name, String secret, String container,
                   String area, String session, String key, String destination) {
        require(type.equals("webDav") || type.equals("s3") || type.equals("drive"));
        require(!destination.isEmpty() && (scope.isEmpty() || scope.equals(destination)));
        require(pass.isEmpty() || pass.equals(key));
        int bytes=key.getBytes(StandardCharsets.UTF_8).length;
        require(bytes>=12 && bytes<=128 && StandardCharsets.UTF_8.newEncoder().canEncode(key));
        for (int i=0; i<key.length(); ++i) require(!Character.isISOControl(key.charAt(i)));
        for (String value:new String[]{url,name,secret,container,area,session,destination})
            require(value.length()<=8192);
        kind=type; endpoint=url; user=name; password=secret; bucket=container;
        region=area; token=session; pass=key; scope=destination; result=IDLE;
    }
    void pair(String id) {
        uuid(id);
        require(!device.equals(id) && (peers.containsKey(id) || peers.size()<16));
        peers.computeIfAbsent(id,ignored -> new Peer()).trusted=true;
    }
    void revoke(String id) {
        Peer p=peers.get(id); require(p!=null);
        p.trusted=false; p.waiting=null; p.claim=null;
    }
    void enqueue(List<String> items) {
        require(!scope.isEmpty() && pending.size()<64 && next>0 && next<Long.MAX_VALUE);
        pending.addLast(new Batch(next,DeltaCodec.seal(device,next,items,pass)));
        next++;
    }
    int incoming() {
        int n=0;
        for (Peer p:peers.values()) if (p.waiting!=null) ++n;
        return n;
    }
    private Peer checked(String sender,long seq) {
        Peer p=peers.get(sender);
        require(p!=null && p.trusted && p.next==seq && p.waiting!=null);
        return p;
    }
    /** The action belongs to the exact encrypted batch shown, even if the same sequence is reused. */
    static final class Review {
        final String device, sender;
        final long seq;
        final List<String> texts;
        private final byte[] wire;
        private final String claim;
        private Review(SyncQueue q, String sender, long seq) {
            device=q.device; this.sender=sender; this.seq=seq;
            Peer peer=q.checked(sender,seq);
            wire=peer.waiting.clone(); claim=peer.claim;
            texts=Collections.unmodifiableList(DeltaCodec.open(wire,sender,seq,q.pass));
        }
        private Review(Review original, String claim) {
            device=original.device; sender=original.sender; seq=original.seq;
            wire=original.wire; texts=original.texts; this.claim=claim;
        }
    }
    Review review(String sender,long seq) { return new Review(this,sender,seq); }
    private Peer matching(Review preview) {
        Peer p=checked(preview.sender,preview.seq);
        require(device.equals(preview.device) && Arrays.equals(p.waiting,preview.wire)
                && Objects.equals(p.claim,preview.claim) && p.next<Long.MAX_VALUE);
        return p;
    }
    /** Persist the reservation with the original pending ciphertext. Only a displayed claim can consume it. */
    Review claim(Review preview) {
        Peer p=matching(preview);
        p.claim=UUID.randomUUID().toString();
        return new Review(preview,p.claim);
    }
    void accept(Review preview) {
        Peer p=matching(preview);
        p.next++; p.waiting=null; p.claim=null;
    }
    private static void running(AtomicBoolean stopped) throws InterruptedIOException {
        if (stopped.get() || Thread.currentThread().isInterrupted()) throw new InterruptedIOException();
    }
    void commit(Disk disk) throws IOException {
        byte[] bytes=encode();
        try { disk.save(bytes); } finally { Arrays.fill(bytes,(byte)0); }
    }
    /** Only mutate a disposable working copy. After any save failure the caller reloads from disk. */
    void exchange(SyncTransport remote, Disk disk, AtomicBoolean stopped) throws IOException {
        if (!enabled) return;
        // Keep the worker bounded. Persist each acknowledgement and each received object separately.
        for (int n=0;n<8 && !pending.isEmpty();++n) {
            running(stopped);
            Batch head=pending.getFirst();
            String name=DeltaCodec.name(device,head.seq);
            byte[] found=remote.get(name);
            if (found==null) {
                running(stopped);
                if (head.id==null) {
                    head.id=remote.reserve();
                    if (head.id!=null) commit(disk);
                }
                running(stopped);
                boolean collided = false;
                try { remote.create(name,head.wire,head.id); }
                catch (SyncTransport.Conflict exists) { collided = true; }
                running(stopped);
                found=remote.get(name);
                if (found==null && collided) throw new SyncTransport.Conflict();
                if (found==null) throw new IOException();
            }
            running(stopped);
            if (!Arrays.equals(head.wire,found)) throw new SyncTransport.Conflict();
            pending.removeFirst(); commit(disk);
        }
        for (Map.Entry<String,Peer> entry:peers.entrySet()) {
            Peer peer=entry.getValue();
            if (!peer.trusted || peer.waiting!=null) continue;
            String sender=entry.getKey();
            running(stopped);
            byte[] bytes=remote.get(DeltaCodec.name(sender,peer.next));
            if (bytes==null) continue;
            running(stopped);
            try { DeltaCodec.open(bytes,sender,peer.next,pass); }
            catch (IllegalArgumentException invalid) { throw new SyncTransport.Conflict(); }
            running(stopped);
            peer.waiting=bytes; commit(disk);
        }
    }
    private static void put(DataOutputStream out,byte[] bytes) throws IOException {
        out.writeInt(bytes.length);out.write(bytes);
    }
    private static byte[] take(DataInputStream in) throws IOException {
        int len=in.readInt();
        if (len<=0 || len>65536 || len>in.available()) throw new IOException();
        byte[] b=new byte[len]; in.readFully(b); return b;
    }
    byte[] encode() throws IOException {
        ByteArrayOutputStream buffer=new ByteArrayOutputStream();
        try (DataOutputStream out=new DataOutputStream(buffer)) {
            // Keep the v1 layout unless a screen is applying a pending batch.
            boolean claimed=false;
            for (Peer p:peers.values()) if (p.claim!=null) { claimed=true; break; }
            out.writeInt(claimed ? 0x50334a02 : 0x50334a01);
            for(String s:new String[]{device,kind,endpoint,user,password,bucket,region,token,pass,scope}) out.writeUTF(s);
            out.writeBoolean(enabled);out.writeLong(lastRun);out.writeInt(result);out.writeLong(next);
            out.writeInt(pending.size());
            for (Batch b:pending) { out.writeLong(b.seq);put(out,b.wire);out.writeUTF(b.id==null?"":b.id); }
            out.writeInt(peers.size());
            for (Map.Entry<String,Peer> entry:peers.entrySet()) {
                Peer p=entry.getValue();out.writeUTF(entry.getKey());out.writeBoolean(p.trusted);
                out.writeLong(p.next);out.writeBoolean(p.waiting!=null);
                if (p.waiting!=null) put(out,p.waiting);
                if (claimed) out.writeUTF(p.claim==null ? "" : p.claim);
            }
        }
        return buffer.toByteArray();
    }
    static SyncQueue decode(byte[] bytes) throws IOException {
        if (bytes==null || bytes.length>4*1024*1024) throw new IOException();
        try (DataInputStream in=new DataInputStream(new ByteArrayInputStream(bytes))) {
            int version=in.readInt();
            require(version==0x50334a01 || version==0x50334a02);
            SyncQueue q=new SyncQueue(); q.device=in.readUTF(); uuid(q.device);
            q.configure(in.readUTF(),in.readUTF(),in.readUTF(),in.readUTF(),in.readUTF(),in.readUTF(),in.readUTF(),in.readUTF(),in.readUTF());
            q.enabled=in.readBoolean(); q.lastRun=in.readLong(); q.result=in.readInt(); q.next=in.readLong();
            int count=in.readInt(); require(count>=0 && count<=64 && q.next>count && q.result>=IDLE && q.result<=BLOCKED);
            for (int i=0;i<count;++i) {
                long seq=in.readLong(); require(seq==q.next-count+i);
                Batch b=new Batch(seq,take(in)); String id=in.readUTF();
                if (!id.isEmpty()) { require(i==0 && id.matches("[A-Za-z0-9_-]{1,256}")); b.id=id; }
                q.pending.addLast(b);
            }
            int size=in.readInt(); require(size>=0 && size<=16);
            for (int i=0;i<size;++i) {
                String sender=in.readUTF(); require(!q.peers.containsKey(sender)); q.pair(sender);
                Peer p=q.peers.get(sender); p.trusted=in.readBoolean(); p.next=in.readLong(); require(p.next>0);
                if (in.readBoolean()) { require(p.trusted); p.waiting=take(in); }
                if (version==0x50334a02) {
                    String claim=in.readUTF();
                    if (!claim.isEmpty()) { require(p.waiting!=null); uuid(claim); p.claim=claim; }
                }
            }
            require(in.read()==-1); return q;
        } catch (IllegalArgumentException invalid) { throw new IOException(); }
    }
}
