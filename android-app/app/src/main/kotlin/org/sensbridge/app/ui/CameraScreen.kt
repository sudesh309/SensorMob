package org.sensbridge.app.ui

import android.Manifest.permission
import android.os.Build
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.toRect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.addOutline
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.sensbridge.app.Bridge
import org.sensbridge.app.R
import org.sensbridge.app.device.pickSize
import org.sensbridge.core.streamOfCamera

/** Android does not clip a camera picture to a shape, so its corners are painted over with the colour around it. */
private fun Modifier.corners(around: Color) = drawWithCache {
    val outside = Path().apply {
        fillType = PathFillType.EvenOdd
        addRect(size.toRect())
        addOutline(groupShape.createOutline(size, layoutDirection, this@drawWithCache))
    }
    onDrawWithContent { drawContent(); drawPath(outside, around) }
}

@Composable
fun CameraScreen(b: Bridge) {
    val s by b.state.collectAsStateWithLifecycle()
    var chosen by rememberSaveable { mutableIntStateOf(0) }
    var height by remember { mutableIntStateOf(b.prefs.videoHeight) }
    var fps by remember { mutableIntStateOf(b.prefs.videoFps) }
    var kbps by remember { mutableIntStateOf(b.prefs.videoKbps) }
    var surface by remember { mutableStateOf<Surface?>(null) }
    val view = LocalView.current
    val camera = b.cameras.getOrNull(chosen) ?: return Page { item { Empty(R.drawable.sym_videocam_off, "No camera", "This phone has no camera that can record video.") } }
    val on = s.camera != null
    val size = pickSize(camera.sizes, height)
    LocalConfiguration.current // the display's rotation changes with it
    val turn = when (view.display?.rotation) {
        Surface.ROTATION_90 -> 90
        Surface.ROTATION_180 -> 180
        Surface.ROTATION_270 -> 270
        else -> 0
    }
    // Android turns the preview upright; sensors are mostly mounted lying down.
    val onEnd = (camera.sensorOrientation - turn) % 180 != 0
    val rates = listOf(15, 24, 30, 60).filter { r -> camera.fpsRanges.any { it.upper == r } }
    fun start() = b.startCamera(camera, turn, surface)
    val context = LocalContext.current
    var blocked by remember { mutableStateOf(false) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        if (context.blocked(listOf(permission.CAMERA))) blocked = true else start()
    }
    if (blocked) Blocked("camera") { blocked = false }

    Page {
        item {
            Box(Modifier.fillMaxWidth().corners(colors.page).background(Color.Black), Alignment.Center) {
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
                    modifier = Modifier.heightIn(max = 480.dp).aspectRatio(if (onEnd) size.height.toFloat() / size.width else size.width.toFloat() / size.height),
                )
                // Covers the last picture, which Android leaves standing: it would look as if the camera still ran.
                if (!on) Column(Modifier.matchParentSize().background(Color.Black), Arrangement.spacedBy(8.dp, Alignment.CenterVertically), Alignment.CenterHorizontally) {
                    Symbol(R.drawable.sym_videocam_off, Modifier.size(40.dp), color = Color.White)
                    Text("Camera is off", color = Color.White, style = MaterialTheme.typography.titleMedium)
                }
            }
        }
        item {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                s.cameraError?.let { Problem(it) }
                if (on) MainButton("Stop camera", Modifier.fillMaxWidth(), R.drawable.sym_stop, stops = true) { b.stopCamera() }
                else MainButton("Start camera", Modifier.fillMaxWidth(), R.drawable.sym_videocam) {
                    ask.launch(if (Build.VERSION.SDK_INT >= 33) arrayOf(permission.CAMERA, permission.POST_NOTIFICATIONS) else arrayOf(permission.CAMERA))
                }
            }
        }
        if (on) item {
            Group("Send to", "The camera also runs without sending, for a recording on this phone.") {
                val stream = streamOfCamera(s.camera!!.toUInt())
                val connected = s.peers.filter { s.connected(it.id) }
                if (connected.isEmpty()) Item("No device is connected", symbol = R.drawable.sym_link_off)
                connected.forEach { p ->
                    SwitchItem(p.name, p.transport?.label(), s.details[p.id]?.kind.symbol(), stream in p.outgoing) { b.act { sendCamera(p.id, s.camera!!.toUInt(), it) } }
                }
            }
        }
        item {
            Section("Picture") {
                if (on) Hint("Stop the camera to change these.")
                Choices("Camera", b.cameras.indices.toList(), chosen, { b.cameras[it].label }, { !on }) { chosen = it }
                Choices("Resolution", listOf(480, 720, 1080), height, { "${it}p" }, { !on }) { height = it; b.prefs.videoHeight = it }
                if (rates.isNotEmpty()) Choices("Pictures per second", rates, fps, { "$it" }, { !on }) { fps = it; b.prefs.videoFps = it }
                Choices("Data rate", listOf(1500, 4000, 8000), kbps, { "${fixed(it / 1000.0, if (it % 1000 == 0) 0 else 1)} Mbit/s" }, { !on }) { kbps = it; b.prefs.videoKbps = it }
                Hint("${size.width} x ${size.height}, H.264. On a weak connection the data rate is lowered automatically. The picture keeps the orientation that the phone has at the start.")
            }
        }
    }
}
