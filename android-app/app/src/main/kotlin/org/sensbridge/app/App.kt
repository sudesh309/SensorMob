package org.sensbridge.app

import android.app.Application

class App : Application() {
    lateinit var bridge: Bridge
        private set

    override fun onCreate() {
        super.onCreate()
        bridge = Bridge(this)
    }
}
