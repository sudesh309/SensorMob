package org.sensbridge.app

import java.io.File
import java.io.OutputStream
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

/** Writes [dir] with its name as the top folder. */
fun zipDirectory(dir: File, out: OutputStream) = ZipOutputStream(out.buffered()).use { z ->
    require(dir.isDirectory) { "no such recording" }
    dir.walkTopDown().filter { it.isFile }.forEach { f ->
        z.putNextEntry(ZipEntry("${dir.name}/${f.relativeTo(dir).invariantSeparatorsPath}"))
        f.inputStream().use { it.copyTo(z) }
        z.closeEntry()
    }
}
