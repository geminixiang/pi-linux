package dev.pilinux.example

import android.app.Activity
import android.os.Bundle
import android.os.ParcelFileDescriptor
import android.os.SystemClock.elapsedRealtime
import android.util.Log
import android.widget.TextView
import dev.geminixiang.pimobile.linux.Native
import java.io.File
import java.util.concurrent.Executors

class MainActivity : Activity() {
    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        val view = TextView(this).apply {
            fitsSystemWindows = true
            textSize = 18f
            text = "Opening Alpine…"
        }
        setContentView(view)
        val started = elapsedRealtime()
        // Serialize opens of this store, including across activity recreation.
        worker.execute {
            try {
                val result = runExample()
                runOnUiThread {
                    if (!isDestroyed) {
                        val summary = "$result\nActivity: ${elapsedRealtime() - started} ms"
                        view.text = summary
                        Log.i(TAG, summary.replace('\n', ';'))
                    }
                }
            } catch (e: Exception) {
                showFailure(view, e)
            } catch (e: LinkageError) {
                showFailure(view, e)
            }
        }
    }

    private fun showFailure(view: TextView, error: Throwable) {
        Log.e(TAG, "Example failed", error)
        runOnUiThread { if (!isDestroyed) view.text = error.toString() }
    }

    private fun runExample(): String {
        val start = elapsedRealtime()
        val (instance, installed) = Native.open(
            store = File(filesDir, "alpine").absolutePath,
            assets = assets,
            assetDir = "pi-linux",
            piEnvAsset = null,
            ramBytes = 0,
            dns = emptyArray(),
            logFd = -1,
        )
        val openMs = elapsedRealtime() - start
        val firstBoot = installed and 1L != 0L
        val result = try {
            val alpine = command(instance, "/bin/cat", "/etc/alpine-release")
            val fileResult = if (firstBoot) {
                val write = command(instance, "/bin/sh", "-c", "echo 'hello from Alpine' > /root/example.txt")
                "Wrote /root/example.txt (${write.ms} ms)"
            } else {
                val read = command(instance, "/bin/cat", "/root/example.txt")
                check(read.output == "hello from Alpine") { "Unexpected contents: ${read.output}" }
                "Read /root/example.txt: ${read.output} (${read.ms} ms)"
            }
            "Alpine ${alpine.output} (cat: ${alpine.ms} ms)\n$fileResult"
        } finally {
            check(Native.close(instance) == 0) { "Could not close Alpine" }
        }
        val open = if (firstBoot) "Installed and opened" else "Reopened"
        return "$open in $openMs ms\n$result"
    }

    private data class Command(val output: String, val ms: Long)

    private fun command(instance: Long, vararg argv: String): Command {
        val start = elapsedRealtime()
        // These fixed commands have small output. One file captures both streams
        // without a pipe that could fill while we wait.
        val output = File.createTempFile("guest-", ".log", cacheDir)
        try {
            val process = ParcelFileDescriptor.open(output, ParcelFileDescriptor.MODE_WRITE_ONLY).use { fd ->
                // spawn duplicates the descriptor before returning.
                Native.spawn(instance, arrayOf(*argv), null, null, -1, fd.fd, fd.fd)
            }
            val status = try {
                Native.waitFor(process, 30_000)
            } finally {
                Native.release(process)
            }
            check(status != -1) { "${argv.first()} timed out" }
            val text = output.readText().trimEnd('\n')
            check(status == 0) { "${argv.first()} failed (wait status $status): $text" }
            return Command(text, elapsedRealtime() - start)
        } finally {
            output.delete()
        }
    }

    companion object {
        private const val TAG = "PiLinuxExample"
        private val worker = Executors.newSingleThreadExecutor()
    }
}
