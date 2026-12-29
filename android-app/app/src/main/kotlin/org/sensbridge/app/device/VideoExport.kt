package org.sensbridge.app.device

import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.MediaMuxer
import java.io.File
import java.io.IOException
import java.nio.ByteBuffer

/**
 * Copy a recorded (fragmented) MP4 into an ordinary one, which more programs
 * accept. The pictures are not encoded again. Returns the number of frames.
 */
fun exportStandardMp4(from: File, to: File): Int {
    val x = MediaExtractor()
    try {
        x.setDataSource(from.path)
        val track = (0 until x.trackCount).firstOrNull {
            x.getTrackFormat(it).getString(MediaFormat.KEY_MIME)?.startsWith("video/") == true
        } ?: throw IOException("no video in ${from.name}")
        val format = x.getTrackFormat(track)
        x.selectTrack(track)
        val muxer = MediaMuxer(to.path, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
        var frames = 0
        try {
            if (format.containsKey(MediaFormat.KEY_ROTATION)) muxer.setOrientationHint(format.getInteger(MediaFormat.KEY_ROTATION))
            val out = muxer.addTrack(format)
            muxer.start()
            var buffer = ByteBuffer.allocateDirect(1 shl 20)
            val info = MediaCodec.BufferInfo()
            while (true) {
                val size = x.sampleSize
                if (size > buffer.capacity()) buffer = ByteBuffer.allocateDirect(size.toInt())
                val n = x.readSampleData(buffer, 0)
                if (n < 0) break
                val key = if (x.sampleFlags and MediaExtractor.SAMPLE_FLAG_SYNC != 0) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
                info.set(0, n, x.sampleTime, key)
                muxer.writeSampleData(out, buffer, info)
                frames++
                x.advance()
            }
            muxer.stop()
        } catch (e: Exception) {
            to.delete()
            throw e
        } finally {
            muxer.release()
        }
        return frames
    } finally {
        x.release()
    }
}
