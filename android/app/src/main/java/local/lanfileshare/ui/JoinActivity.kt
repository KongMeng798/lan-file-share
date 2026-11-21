package local.lanfileshare.ui

import android.content.Intent
import android.os.Bundle
import android.widget.LinearLayout
import org.json.JSONObject

class JoinActivity : BaseActivity(), AppState.Listener {

    companion object {
        const val EXTRA_CODE = "local.lanfileshare.extra.join_code"
        private const val REQ_SCAN = 2001
    }

    private lateinit var panel: JoinPanel

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val root = canvasRoot()
        root.addView(toolbar("加入设备组") { finish() })

        panel = JoinPanel(
            activity = this,
            onScan = {
                startActivityForResult(
                    Intent(this, ScannerActivity::class.java),
                    REQ_SCAN,
                )
            },
            onJoined = {
                setResult(RESULT_OK)
                finish()
            },
        )
        root.addView(
            panel.view,
            LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                0,
                1f,
            ),
        )
        applyBottomInset(panel.view, extraDp = 12, includeIme = true)
        setContentView(root)

        if (savedInstanceState == null) {
            intent.getStringExtra(EXTRA_CODE)?.let { panel.submitScannedCode(it) }
        } else {
            savedInstanceState.getString(EXTRA_CODE)?.let { panel.setCode(it) }
        }
    }

    override fun onStart() {
        super.onStart()
        AppState.get(this).addListener(this)
    }

    override fun onStop() {
        AppState.get(this).removeListener(this)
        super.onStop()
    }

    override fun onSnapshot(snapshot: JSONObject) {
        if (snapshot.flag("group")) {
            setResult(RESULT_OK)
            finish()
        }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putString(EXTRA_CODE, panel.code())
        super.onSaveInstanceState(outState)
    }

    @Deprecated("Platform activity result API is used to keep the first version free of AndroidX.")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == REQ_SCAN && resultCode == RESULT_OK) {
            data?.getStringExtra(ScannerActivity.EXTRA_RESULT)?.let { panel.submitScannedCode(it) }
        }
    }
}
