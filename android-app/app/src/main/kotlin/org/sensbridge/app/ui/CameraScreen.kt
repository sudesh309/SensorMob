package org.sensbridge.app.ui

import android.Manifest.permission
import android.os.Build
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.sensbridge.app.Bridge
import org.sensbridge.app.device.pickSize
import org.sensbridge.core.streamOfCamera

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun CameraScreen(b: Bridge) {
    val s by b.state.collectAsStateWithLifecycle()
    var chosen by rememberSaveable { mutableIntStateOf(0) }
    var height by remember { mutableIntStateOf(b.prefs.videoHeight) }
    var kbps by remember { mutableIntStateOf(b.prefs.videoKbps) }
    var surface by remember { mutableStateOf<Surface?>(null) }
    val view = LocalView.current
    val camera = b.cameras.getOrNull(chosen) ?: return Hint("This phone has no camera that can record video.")
    val on = s.camera != null
    val size = pickSize(camera.sizes, height)
    fun start() {
        val turn = when (view.display?.rotation) {
            Surface.ROTATION_90 -> 90
            Surface.ROTATION_180 -> 180
            Surface.ROTATION_270 -> 270
            else -> 0
        }
        b.startCamera(camera, turn, surface)
    }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { start() }

    Page {
        item {
            AndroidView(
                factory = { c ->
                    SurfaceView(c).apply {
                        holder.addCallback(object : SurfaceHolder.Callback {
                            override fun surfaceCreated(h: SurfaceHolder) = Unit
                            override fun surfaceChanged(h: SurfaceHolder, f: Int, w: Int, hgt: Int) {
                                surface = h.surface
                                b.setPreview(h.surface)
                            }
                            override fun surfaceDestroyed(h: SurfaceHolder) {
                                surface = null
                                b.setPreview(null)
                            }
                        })
                    }
                },
                update = { it.holder.setFixedSize(size.width, size.height) },
                // The camera delivers upright pictures for the screen; a phone held upright shows them on end.
                modifier = Modifier.fillMaxWidth().aspectRatio(size.height.toFloat() / size.width),
            )
        }
        s.cameraError?.let { item { Problem(it) } }
        item {
            Section("Camera") {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    b.cameras.forEachIndexed { i, c -> FilterChip(chosen == i, { chosen = i }, { Text(c.label) }, enabled = !on) }
                }
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf(480, 720, 1080).forEach { h -> FilterChip(height == h, { height = h; b.prefs.videoHeight = h }, { Text("${h}p") }, enabled = !on) }
                }
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf(1500, 4000, 8000).forEach { k -> FilterChip(kbps == k, { kbps = k; b.prefs.videoKbps = k }, { Text("${number(k / 1000.0)} Mbit/s") }, enabled = !on) }
                }
                Hint("${size.width} x ${size.height}, H.264. On a weak connection the bitrate is lowered automatically.")
                if (on) Button({ b.stopCamera() }) { Text("Stop camera") } else Button({
                    ask.launch(if (Build.VERSION.SDK_INT >= 33) arrayOf(permission.CAMERA, permission.POST_NOTIFICATIONS) else arrayOf(permission.CAMERA))
                }) { Text("Start camera") }
            }
        }
        if (on) item {
            Section("Send to") {
                val stream = streamOfCamera(s.camera!!.toUInt())
                if (s.peers.none { s.connected(it.id) }) Hint("No device is connected.")
                s.peers.filter { s.connected(it.id) }.forEach { p ->
                    Toggle(p.name, p.transport?.label(), stream in p.outgoing) { b.act { sendCamera(p.id, s.camera!!.toUInt(), it) } }
                }
                Hint("The camera also runs without sending, for a recording on this phone.")
            }
        }
    }
}
