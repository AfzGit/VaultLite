package com.afzgit.vaultlite;

import android.Manifest;
import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.provider.Settings;
import android.text.InputType;
import android.view.View;
import android.view.ViewGroup;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.io.BufferedReader;
import java.io.File;
import java.io.InputStreamReader;
import java.util.ArrayList;
import java.util.List;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

public class MainActivity extends Activity {
    private static final int STORAGE_REQUEST = 1001;
    private static final Pattern LOCAL_URL =
            Pattern.compile("http://127\\.0\\.0\\.1:\\d+/");
    private static final Pattern LAN_URL =
            Pattern.compile("http://\\d+\\.\\d+\\.\\d+\\.\\d+:\\d+/");

    private EditText vaultPathInput;
    private Button openButton;
    private CheckBox lanCheckBox;
    private TextView lanWarningView;
    private TextView statusView;
    private WebView webView;
    private SharedPreferences preferences;
    private volatile Process serverProcess;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        preferences = getSharedPreferences("vaultlite", MODE_PRIVATE);

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);

        LinearLayout toolbar = new LinearLayout(this);
        toolbar.setOrientation(LinearLayout.HORIZONTAL);
        int padding = dp(8);
        toolbar.setPadding(padding, padding, padding, padding);

        vaultPathInput = new EditText(this);
        vaultPathInput.setSingleLine(true);
        vaultPathInput.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        vaultPathInput.setHint(defaultVaultPath());
        String savedVault = preferences.getString("vault", defaultVaultPath());
        vaultPathInput.setText(savedVault);

        openButton = new Button(this);
        openButton.setText("Open vault");
        openButton.setOnClickListener(view -> openVault());

        toolbar.addView(vaultPathInput, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        toolbar.addView(openButton, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        lanCheckBox = new CheckBox(this);
        lanCheckBox.setText("Allow LAN access (0.0.0.0)");
        lanCheckBox.setChecked(preferences.getBoolean("lan", false));
        lanWarningView = new TextView(this);
        lanWarningView.setText(
                "Warning: anyone on your local network can read this vault while LAN access is active.");
        lanWarningView.setTextColor(0xFFC85032);
        lanWarningView.setPadding(padding, 0, padding, padding);
        lanWarningView.setVisibility(lanCheckBox.isChecked() ? View.VISIBLE : View.GONE);
        lanCheckBox.setOnCheckedChangeListener((button, checked) -> {
            preferences.edit().putBoolean("lan", checked).apply();
            lanWarningView.setVisibility(checked ? View.VISIBLE : View.GONE);
        });

        statusView = new TextView(this);
        statusView.setPadding(padding, 0, padding, padding);
        statusView.setTextIsSelectable(true);
        statusView.setText("Choose an Obsidian vault folder and tap Open vault.");

        webView = new WebView(this);
        WebSettings settings = webView.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setSupportZoom(false);
        settings.setBuiltInZoomControls(false);
        settings.setMediaPlaybackRequiresUserGesture(false);
        webView.setWebViewClient(new WebViewClient() {
            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                return handleNavigation(request.getUrl());
            }

            @Override
            public boolean shouldOverrideUrlLoading(WebView view, String url) {
                return handleNavigation(Uri.parse(url));
            }
        });

        root.addView(toolbar);
        root.addView(lanCheckBox);
        root.addView(lanWarningView);
        root.addView(statusView);
        root.addView(webView, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        setContentView(root);
    }

    private int dp(int value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }

    private String defaultVaultPath() {
        return new File(Environment.getExternalStorageDirectory(), "Documents/Obsidian")
                .getAbsolutePath();
    }

    private boolean handleNavigation(Uri uri) {
        String host = uri.getHost();
        if ("127.0.0.1".equals(host) || "localhost".equals(host)) {
            return false;
        }
        try {
            startActivity(new Intent(Intent.ACTION_VIEW, uri));
        } catch (ActivityNotFoundException ignored) {
            // No browser installed for external links.
        }
        return true;
    }

    private void openVault() {
        String path = vaultPathInput.getText().toString().trim();
        if (path.isEmpty()) {
            statusView.setText("Enter the path to an Obsidian vault folder.");
            return;
        }
        if (needsStoragePermission(path)) {
            requestStoragePermission();
            return;
        }
        File vault = new File(path);
        if (!vault.isDirectory()) {
            statusView.setText("Vault folder not found: " + path);
            return;
        }
        preferences.edit().putString("vault", path).apply();
        setControlsEnabled(false);
        statusView.setText("Starting VaultLite server…");
        new Thread(() -> startServer(path, lanCheckBox.isChecked()), "vaultlite-launcher")
                .start();
    }

    private void setControlsEnabled(boolean enabled) {
        openButton.setEnabled(enabled);
        lanCheckBox.setEnabled(enabled);
    }

    private boolean needsStoragePermission(String path) {
        String externalRoot = Environment.getExternalStorageDirectory().getAbsolutePath();
        if (!path.equals(externalRoot) && !path.startsWith(externalRoot + "/")) {
            return false;
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            return !Environment.isExternalStorageManager();
        }
        return checkSelfPermission(Manifest.permission.READ_EXTERNAL_STORAGE)
                != PackageManager.PERMISSION_GRANTED;
    }

    private void requestStoragePermission() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            statusView.setText("Grant all-files access, return here, then tap Open vault again.");
            Uri packageUri = Uri.parse("package:" + getPackageName());
            try {
                startActivity(new Intent(
                        Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, packageUri));
            } catch (ActivityNotFoundException ignored) {
                try {
                    startActivity(new Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION));
                } catch (ActivityNotFoundException alsoIgnored) {
                    statusView.setText("Storage permission screen is unavailable on this device.");
                }
            }
        } else {
            requestPermissions(
                    new String[] { Manifest.permission.READ_EXTERNAL_STORAGE },
                    STORAGE_REQUEST);
        }
    }

    @Override
    public void onRequestPermissionsResult(
            int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == STORAGE_REQUEST) {
            if (grantResults.length > 0
                    && grantResults[0] == PackageManager.PERMISSION_GRANTED) {
                openVault();
            } else {
                statusView.setText("Storage permission is required to read that vault.");
            }
        }
    }

    private void startServer(String vaultPath, boolean allowLan) {
        stopServer();
        final Process process;
        try {
            File binary = new File(getApplicationInfo().nativeLibraryDir, "libvaultlite.so");
            if (!binary.canExecute()) {
                throw new IllegalStateException("Bundled server binary is missing: " + binary);
            }
            List<String> command = new ArrayList<>();
            command.add(binary.getAbsolutePath());
            command.add("--vault");
            command.add(vaultPath);
            command.add("--port");
            command.add("0");
            if (allowLan) {
                command.add("--lan");
            }
            ProcessBuilder builder = new ProcessBuilder(command);
            builder.redirectErrorStream(true);
            File home = getFilesDir();
            builder.environment().put("HOME", home.getAbsolutePath());
            builder.environment().put(
                    "XDG_CONFIG_HOME", new File(home, "config").getAbsolutePath());
            builder.environment().put("TMPDIR", getCacheDir().getAbsolutePath());
            process = builder.start();
            serverProcess = process;
        } catch (Exception error) {
            final String message = error.getMessage() == null
                    ? error.getClass().getSimpleName()
                    : error.getMessage();
            runOnUiThread(() -> {
                statusView.setText("Unable to start VaultLite: " + message);
                setControlsEnabled(true);
            });
            return;
        }

        final StringBuilder tail = new StringBuilder();
        try (BufferedReader reader = new BufferedReader(
                new InputStreamReader(process.getInputStream()))) {
            String line;
            while ((line = reader.readLine()) != null) {
                if (tail.length() < 4000) {
                    tail.append(line).append('\n');
                }
                if (line.startsWith("LAN link")) {
                    Matcher lanMatcher = LAN_URL.matcher(line);
                    if (lanMatcher.find()) {
                        final String lanUrl = lanMatcher.group();
                        runOnUiThread(() -> {
                            if (serverProcess == process) {
                                statusView.setText("Serving " + vaultPath + "\nLAN link: " + lanUrl);
                            }
                        });
                    }
                }
                Matcher matcher = LOCAL_URL.matcher(line);
                if (matcher.find()) {
                    final String url = matcher.group();
                    runOnUiThread(() -> {
                        if (serverProcess == process) {
                            statusView.setText("Serving " + vaultPath);
                            webView.loadUrl(url);
                            setControlsEnabled(true);
                        }
                    });
                }
            }
            int exitCode = process.waitFor();
            if (serverProcess == process) {
                serverProcess = null;
                final String detail = tail.length() == 0
                        ? "exit " + exitCode
                        : "exit " + exitCode + ": " + tail.toString().trim();
                runOnUiThread(() -> {
                    statusView.setText("VaultLite server stopped (" + detail + ")");
                    setControlsEnabled(true);
                });
            }
        } catch (Exception error) {
            if (serverProcess == process) {
                serverProcess = null;
                final String message = error.getMessage() == null
                        ? error.getClass().getSimpleName()
                        : error.getMessage();
                runOnUiThread(() -> {
                    statusView.setText("VaultLite server error: " + message);
                    setControlsEnabled(true);
                });
            }
        }
    }

    private synchronized void stopServer() {
        Process running = serverProcess;
        if (running != null) {
            serverProcess = null;
            running.destroy();
        }
    }

    @Override
    public void onBackPressed() {
        if (webView != null && webView.canGoBack()) {
            webView.goBack();
        } else {
            super.onBackPressed();
        }
    }

    @Override
    protected void onDestroy() {
        stopServer();
        if (webView != null) {
            webView.destroy();
        }
        super.onDestroy();
    }
}
