// The Android app: the browser version (wasm, assets/web/ in the APK) in a
// WebView. The page is served from inside the APK on an https origin, so it is a
// secure context with its own storage (IndexedDB, localStorage), as on a web
// server. This activity adds what a browser tab would give it: the system file
// picker for "open", a "save as" dialog for downloads, full screen, haptic ticks
// for the on-screen keyboard, and a Japanese interface font (the system's Noto
// Sans CJK) on a Japanese-language device.
package jp.wildtree.android.apps.emu;

import android.app.Activity;
import android.content.Intent;
import android.content.res.Configuration;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.util.Base64;
import android.view.HapticFeedbackConstants;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.webkit.JavascriptInterface;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;

import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.HashMap;
import java.util.Locale;
import java.util.Map;

public class MainActivity extends Activity {
    /** The page's origin: a host Android reserves for an app's own content. */
    private static final String HOST = "appassets.androidplatform.net";
    private static final int PICK = 1;
    private static final int SAVE = 2;
    /** System fonts with Japanese glyphs, in order of preference. */
    private static final String[] CJK_FONTS = {
        "/system/fonts/NotoSansCJK-Regular.ttc",
        "/system/fonts/NotoSansJP-Regular.otf",
        "/system/fonts/DroidSansJapanese.ttf",
    };

    private WebView web;
    /** the page's file input, waiting for the picker */
    private ValueCallback<Uri[]> picking;
    /** bytes waiting for the "save as" dialog */
    private byte[] saving;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        web = new WebView(this);
        WebSettings s = web.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setMediaPlaybackRequiresUserGesture(false);
        s.setAllowFileAccess(false);
        s.setAllowContentAccess(true);
        s.setSupportZoom(false);
        s.setBuiltInZoomControls(false);
        s.setLoadWithOverviewMode(false);
        s.setUseWideViewPort(false);
        web.setWebViewClient(new WebViewClient() {
            @Override
            public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest req) {
                return serve(req.getUrl());
            }

            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest req) {
                Uri u = req.getUrl();
                if (HOST.equals(u.getHost())) return false;
                // links out of the app open in the browser
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW, u));
                } catch (Exception e) {
                    // no browser
                }
                return true;
            }
        });
        web.setWebChromeClient(new WebChromeClient() {
            @Override
            public boolean onShowFileChooser(WebView view, ValueCallback<Uri[]> cb, FileChooserParams params) {
                if (picking != null) picking.onReceiveValue(null);
                picking = cb;
                // any file: the page's filter is by extension (.d88, .mzt, ...),
                // which the system picker does not know as types
                Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
                i.addCategory(Intent.CATEGORY_OPENABLE);
                i.setType("*/*");
                if (params.getMode() == FileChooserParams.MODE_OPEN_MULTIPLE) {
                    i.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
                }
                try {
                    startActivityForResult(i, PICK);
                } catch (Exception e) {
                    picking = null;
                    return false;
                }
                return true;
            }
        });
        web.addJavascriptInterface(new Bridge(), "EmuAndroid");
        setContentView(web);
        fullScreen();
        if (state == null) web.loadUrl("https://" + HOST + "/index.html");
        else web.restoreState(state);
    }

    /** What the page calls (glue.js). */
    private class Bridge {
        /** Offer `data` (base64) to the user as a file named `name`. */
        @JavascriptInterface
        public void save(final String name, final String data) {
            final byte[] bytes = Base64.decode(data, Base64.DEFAULT);
            runOnUiThread(() -> {
                saving = bytes;
                Intent i = new Intent(Intent.ACTION_CREATE_DOCUMENT);
                i.addCategory(Intent.CATEGORY_OPENABLE);
                i.setType("application/octet-stream");
                i.putExtra(Intent.EXTRA_TITLE, name);
                try {
                    startActivityForResult(i, SAVE);
                } catch (Exception e) {
                    saving = null;
                }
            });
        }

        /** Whether a hardware keyboard (USB, Bluetooth) is attached: the page
         * shows its on-screen keyboard only while there is none. */
        @JavascriptInterface
        public boolean hasKeyboard() {
            Configuration c = getResources().getConfiguration();
            return c.keyboard == Configuration.KEYBOARD_QWERTY
                && c.hardKeyboardHidden != Configuration.HARDKEYBOARDHIDDEN_YES;
        }

        /** A tick for a touched on-screen key (when the system's touch
         * vibration is on). */
        @JavascriptInterface
        public void haptic() {
            web.post(() -> web.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP));
        }
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        if (request == PICK && picking != null) {
            Uri[] got = null;
            if (result == RESULT_OK && data != null) {
                if (data.getClipData() != null) {
                    int n = data.getClipData().getItemCount();
                    got = new Uri[n];
                    for (int k = 0; k < n; k++) got[k] = data.getClipData().getItemAt(k).getUri();
                } else if (data.getData() != null) {
                    got = new Uri[] { data.getData() };
                }
            }
            picking.onReceiveValue(got);
            picking = null;
        } else if (request == SAVE) {
            byte[] bytes = saving;
            saving = null;
            if (result == RESULT_OK && data != null && data.getData() != null && bytes != null) {
                try (OutputStream o = getContentResolver().openOutputStream(data.getData(), "wt")) {
                    o.write(bytes);
                } catch (IOException e) {
                    // the page shows no error for downloads either
                }
            }
        }
        super.onActivityResult(request, result, data);
    }

    // ------------------------------------------------------------ the page's files

    private static final Map<String, String> TYPES = new HashMap<>();
    static {
        TYPES.put("html", "text/html");
        TYPES.put("js", "text/javascript");
        TYPES.put("wasm", "application/wasm");
        TYPES.put("json", "application/json");
        TYPES.put("webmanifest", "application/manifest+json");
        TYPES.put("svg", "image/svg+xml");
        TYPES.put("png", "image/png");
        TYPES.put("ico", "image/x-icon");
        TYPES.put("ttf", "font/ttf");
        TYPES.put("otf", "font/otf");
        TYPES.put("ttc", "font/collection");
        TYPES.put("txt", "text/plain");
    }

    /** A file of the page (assets/web/...), or 404; null for other hosts. */
    private WebResourceResponse serve(Uri u) {
        if (!HOST.equals(u.getHost())) return null;
        String path = u.getPath();
        if (path == null || path.equals("/") || path.isEmpty()) path = "/index.html";
        InputStream in = null;
        try {
            in = getAssets().open("web" + path);
        } catch (IOException e) {
            if (path.equals("/fonts/ui.ttf")) in = systemFont();
        }
        String ext = path.substring(path.lastIndexOf('.') + 1).toLowerCase(Locale.ROOT);
        String type = TYPES.containsKey(ext) ? TYPES.get(ext) : "application/octet-stream";
        Map<String, String> headers = new HashMap<>();
        headers.put("Cache-Control", "no-cache");
        if (in == null) {
            return new WebResourceResponse("text/plain", "utf-8", 404, "Not Found", headers, new java.io.ByteArrayInputStream(new byte[0]));
        }
        return new WebResourceResponse(type, type.startsWith("text/") ? "utf-8" : null, 200, "OK", headers, in);
    }

    /** The interface font when the APK carries none: Japanese devices only (the
     * page shows a Japanese interface when it finds a font). */
    private InputStream systemFont() {
        if (!"ja".equals(Locale.getDefault().getLanguage())) return null;
        for (String f : CJK_FONTS) {
            File file = new File(f);
            if (file.canRead()) {
                try {
                    return new FileInputStream(file);
                } catch (IOException e) {
                    // try the next
                }
            }
        }
        return null;
    }

    // ------------------------------------------------------------ the window

    @SuppressWarnings("deprecation")
    private void fullScreen() {
        if (Build.VERSION.SDK_INT >= 30) {
            WindowInsetsController c = getWindow().getInsetsController();
            if (c != null) {
                c.hide(WindowInsets.Type.statusBars() | WindowInsets.Type.navigationBars());
                c.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            }
        } else {
            getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_FULLSCREEN
                | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                | View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN);
        }
    }

    @Override
    public void onWindowFocusChanged(boolean focus) {
        super.onWindowFocusChanged(focus);
        if (focus) fullScreen();
    }

    @Override
    protected void onPause() {
        web.onPause();
        super.onPause();
    }

    @Override
    protected void onResume() {
        super.onResume();
        web.onResume();
    }

    @Override
    protected void onSaveInstanceState(Bundle out) {
        super.onSaveInstanceState(out);
        web.saveState(out);
    }

    /** BACK leaves the app running (the machine keeps its state), as HOME does. */
    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        moveTaskToBack(true);
    }

    @Override
    protected void onDestroy() {
        web.destroy();
        super.onDestroy();
    }
}
