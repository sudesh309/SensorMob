package org.sensbridge.app

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import org.sensbridge.app.ui.SensBridgeApp

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent { SensBridgeApp((application as App).bridge) }
    }

    override fun onStart() {
        super.onStart()
        (application as App).bridge.reconnectWanted()
    }
}
