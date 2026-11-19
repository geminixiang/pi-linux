package dev.geminixiang.pilinux.test;

import android.content.Context;
import android.os.SystemClock;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.file.FileVisitResult;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.SimpleFileVisitor;
import java.nio.file.StandardCopyOption;
import java.nio.file.attribute.BasicFileAttributes;
import java.security.DigestInputStream;
import java.security.MessageDigest;

final class Rootfs {
    private static final String ARCHIVE = "rootfs.tar.gz";
    private static final String SHA256 = "4b14c18f7e90a063b61462ea1462a5732c154bf6adad594974fe6487cd98a8de";
    record Result(String source, long elapsedNs) {}

    static Result install(Context context) throws Exception {
        long start = SystemClock.elapsedRealtimeNanos();
        Path files = context.getFilesDir().toPath();
        Path root = files.resolve("rootfs");
        if (Files.exists(root)) throw new IOException("rootfs already present; measure first install on clean data");
        Path staging = Files.createTempDirectory(files, "rootfs-");
        try {
            Path tree = Files.createDirectory(staging.resolve("tree"));
            // Copy the asset/pushed file into a fresh app-private directory. Verify the fixture
            // before allowing tar to interpret links, modes or entry paths.
            boolean pushed = Files.isRegularFile(files.resolve(ARCHIVE));
            Path archive = staging.resolve(ARCHIVE);
            MessageDigest digest = MessageDigest.getInstance("SHA-256");
            try (InputStream source = pushed ? Files.newInputStream(files.resolve(ARCHIVE))
                                             : context.getAssets().open(ARCHIVE);
                 InputStream checked = new DigestInputStream(source, digest)) {
                Files.copy(checked, archive);
            }
            StringBuilder sha = new StringBuilder();
            for (byte b : digest.digest()) sha.append(String.format(java.util.Locale.ROOT, "%02x", b & 255));
            if (!sha.toString().equals(SHA256)) throw new IOException("unexpected fixture checksum: " + sha);
            // Android's own tar is used only to import data. Guest commands never exec a host process.
            Process tar = new ProcessBuilder("/system/bin/tar", "-xzf", archive.toString(), "-C", tree.toString())
                    .redirectErrorStream(true).start();
            tar.getOutputStream().close();
            byte[] diagnostic;
            try (InputStream output = tar.getInputStream()) { diagnostic = output.readAllBytes(); }
            int status = tar.waitFor();
            if (status != 0) throw new IOException("tar exited " + status + ": " + new String(diagnostic,
                    java.nio.charset.StandardCharsets.UTF_8));
            Files.move(tree, root, StandardCopyOption.ATOMIC_MOVE);
            return new Result(pushed ? "pushed" : "asset", SystemClock.elapsedRealtimeNanos() - start);
        } finally {
            Files.walkFileTree(staging, new SimpleFileVisitor<>() {
                @Override public FileVisitResult visitFile(Path path, BasicFileAttributes attrs) throws IOException {
                    Files.delete(path);
                    return FileVisitResult.CONTINUE;
                }
                @Override public FileVisitResult postVisitDirectory(Path path, IOException error) throws IOException {
                    if (error != null) throw error;
                    Files.delete(path);
                    return FileVisitResult.CONTINUE;
                }
            });
        }
    }
}
