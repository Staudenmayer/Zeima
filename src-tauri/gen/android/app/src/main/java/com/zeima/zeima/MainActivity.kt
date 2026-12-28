package com.zeima.zeima

import android.os.Bundle
import android.view.View
import android.webkit.JavascriptInterface
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge
import androidx.annotation.Keep
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import java.util.Locale

class MainActivity : TauriActivity() {
  /** `top,right,bottom,left` of the system bars and cutouts, in CSS px. */
  @Volatile private var safeArea = "0,0,0,0"

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
  }

  // The app draws edge to edge. A WebView does not reliably report `env(safe-area-inset-*)` or make
  // room for the keyboard, so the page is told the insets and is resized above the keyboard here.
  override fun onWebViewCreate(webView: WebView) {
    webView.addJavascriptInterface(Bridge(), "ZeimaAndroid")
    val content = findViewById<View>(android.R.id.content)
    ViewCompat.setOnApplyWindowInsetsListener(content) { view, insets ->
      val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
      val keyboard = insets.getInsets(WindowInsetsCompat.Type.ime()).bottom
      view.setPadding(0, 0, 0, keyboard)
      val density = resources.displayMetrics.density
      safeArea = listOf(bars.top, bars.right, if (keyboard > 0) 0 else bars.bottom, bars.left)
        .joinToString(",") { String.format(Locale.ROOT, "%.2f", it / density) }
      webView.evaluateJavascript("window.dispatchEvent(new Event('zeima-insets'))", null)
      // Consumed, so that newer WebViews do not apply the same insets a second time.
      WindowInsetsCompat.CONSUMED
    }
    ViewCompat.requestApplyInsets(content)
  }

  /** What the page may ask of the activity (see `src/mobile/androidBridge.ts`). */
  @Keep
  inner class Bridge {
    @Keep
    @JavascriptInterface
    fun safeArea(): String = safeArea

    /** The app's theme, which may differ from the system's: the bar icons must stay readable on it. */
    @Keep
    @JavascriptInterface
    fun setDarkTheme(dark: Boolean) = runOnUiThread {
      val controller = WindowCompat.getInsetsController(window, window.decorView)
      controller.isAppearanceLightStatusBars = !dark
      controller.isAppearanceLightNavigationBars = !dark
      // Seen behind the keyboard while it moves.
      window.decorView.setBackgroundColor(if (dark) 0xFF0B1220.toInt() else 0xFFFFFFFF.toInt())
    }
  }
}
