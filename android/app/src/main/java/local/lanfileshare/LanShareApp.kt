package local.lanfileshare

import android.app.Activity
import android.app.Application
import android.os.Bundle
import local.lanfileshare.service.EngineLifecycle
import local.lanfileshare.service.ReceiveService
import local.lanfileshare.ui.BackgroundReceive

class LanShareApp : Application() {

    override fun onCreate() {
        super.onCreate()
        ReceiveService.ensureChannel(this)
        registerActivityLifecycleCallbacks(object : ActivityLifecycleCallbacks {
            override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) = Unit
            override fun onActivityStarted(activity: Activity) {
                EngineLifecycle.onUiStarted(activity)
            }

            override fun onActivityResumed(activity: Activity) {
                if (BackgroundReceive.enabled(activity) && !ReceiveService.running) {
                    ReceiveService.start(activity)
                }
            }
            override fun onActivityPaused(activity: Activity) = Unit
            override fun onActivityStopped(activity: Activity) {
                EngineLifecycle.onUiStopped(activity)
            }

            override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) = Unit
            override fun onActivityDestroyed(activity: Activity) = Unit
        })
    }
}
