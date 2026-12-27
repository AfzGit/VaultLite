package com.afzgit.vaultlite;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.provider.DocumentsContract;
import android.provider.Settings;
import android.text.InputType;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.webkit.JavascriptInterface;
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
    private static final int FOLDER_PICK_REQUEST = 1002;
    private static final Pattern LOCAL_URL =
            Pattern.compile("http://127\\.0\\.0\\.1:\\d+/");
    private static final Pattern LAN_URL =
            Pattern.compile("http://\\d+\\.\\d+\\.\\d+\\.\\d+:\\d+/");

    private EditText vaultPathInput;
    private EditText portInput;
    private Button openButton;
    private Button pickFolderButton;
    private Button browserButton;
    private Button shareButton;
    private CheckBox lanCheckBox;
    private TextView lanWarningView;
    private TextView statusView;
    private LinearLayout launcherPanel;
    private WebView webView;
    private SharedPreferences preferences;
    private volatile Process serverProcess;
    private volatile String lastLocalUrl;
    private volatile String lastLanUrl;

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

        pickFolderButton = new Button(this);
        pickFolderButton.setText("Pick…");
        pickFolderButton.setContentDescription("Pick vault folder");
        pickFolderButton.setOnClickListener(view -> pickFolder());

        toolbar.addView(vaultPathInput, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        toolbar.addView(pickFolderButton, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        toolbar.addView(openButton, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        LinearLayout portRow = new LinearLayout(this);
        portRow.setOrientation(LinearLayout.HORIZONTAL);
        portRow.setGravity(Gravity.CENTER_VERTICAL);
        portRow.setPadding(padding, 0, padding, padding);
        TextView portLabel = new TextView(this);
        portLabel.setText("Port (0 = automatic)");
        portLabel.setPadding(0, 0, padding, 0);
        portInput = new EditText(this);
        portInput.setSingleLine(true);
        portInput.setInputType(InputType.TYPE_CLASS_NUMBER);
        portInput.setHint("0");
        portInput.setText(preferences.getString("port", "0"));
        portRow.addView(portLabel);
        portRow.addView(portInput, new LinearLayout.LayoutParams(
                dp(96), ViewGroup.LayoutParams.WRAP_CONTENT));

        LinearLayout actionsRow = new LinearLayout(this);
        actionsRow.setOrientation(LinearLayout.HORIZONTAL);
        actionsRow.setPadding(padding, 0, padding, padding);
        browserButton = new Button(this);
        browserButton.setText("Open in browser");
        browserButton.setEnabled(false);
        browserButton.setOnClickListener(view -> openInBrowser());
        shareButton = new Button(this);
        shareButton.setText("Share LAN link");
        shareButton.setVisibility(View.GONE);
        shareButton.setOnClickListener(view -> shareLanLink());
        actionsRow.addView(browserButton);
        actionsRow.addView(shareButton);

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
        webView.setDownloadListener((url, userAgent, contentDisposition, mimetype, contentLength) -> {
            if (url != null && (url.startsWith("http://127.0.0.1:") || url.startsWith("http://localhost:"))) {
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
                } catch (ActivityNotFoundException ignored) {
                    runOnUiThread(() -> statusView.setText("Unable to open download URL."));
                }
            }
        });

        webView.addJavascriptInterface(new Object() {
            @JavascriptInterface
            public void toggleLauncher() {
                runOnUiThread(() -> setLauncherVisible(launcherPanel.getVisibility() != View.VISIBLE));
            }

            @JavascriptInterface
            public void openArchiveDownload(String url) {
                Uri uri = Uri.parse(url);
                if (!isVaultLiteUrl(uri)) return;
                runOnUiThread(() -> {
                    try {
                        startActivity(new Intent(Intent.ACTION_VIEW, uri));
                    } catch (ActivityNotFoundException ignored) {
                        statusView.setText("No browser is available to download the archive.");
                    }
                });
            }
        }, "vaultliteAndroid");

        launcherPanel = new LinearLayout(this);
        launcherPanel.setOrientation(LinearLayout.VERTICAL);
        launcherPanel.addView(toolbar);
        launcherPanel.addView(portRow);
        launcherPanel.addView(actionsRow);
        launcherPanel.addView(lanCheckBox);
        launcherPanel.addView(lanWarningView);
        launcherPanel.addView(statusView);

        webView.setVisibility(View.GONE);
        root.addView(launcherPanel);
        root.addView(webView, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        setContentView(root);
    }

    private void setLauncherVisible(boolean visible) {
        if (launcherPanel != null) {
            launcherPanel.setVisibility(visible ? View.VISIBLE : View.GONE);
        }
    }

    private int dp(int value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }

    private String defaultVaultPath() {
        return new File(Environment.getExternalStorageDirectory(), "Documents/Obsidian")
                .getAbsolutePath();
    }

    private boolean isVaultLiteUrl(Uri uri) {
        if (lastLocalUrl == null) return false;
        Uri local = Uri.parse(lastLocalUrl);
        return uri != null
                && uri.getScheme() != null
                && "http".equalsIgnoreCase(uri.getScheme())
                && "127.0.0.1".equals(uri.getHost())
                && local.getPort() == uri.getPort();
    }

    private boolean handleNavigation(Uri uri) {
        if (isVaultLiteUrl(uri)) {
            return false;
        }
        try {
            startActivity(new Intent(Intent.ACTION_VIEW, uri));
        } catch (ActivityNotFoundException ignored) {
            // No browser installed for external links.
        }
        return true;
    }

    private void pickFolder() {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
        intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION);
        try {
            startActivityForResult(intent, FOLDER_PICK_REQUEST);
        } catch (ActivityNotFoundException ignored) {
            statusView.setText("Folder picker is unavailable on this device; enter the path manually.");
        }
    }

    private String treeUriToPath(Uri uri) {
        try {
            if (!"com.android.externalstorage.documents".equals(uri.getAuthority())) return null;
            String documentId = DocumentsContract.getTreeDocumentId(uri);
            String[] parts = documentId.split(":", 2);
            if (parts.length != 2) return null;
            File base;
            if ("primary".equalsIgnoreCase(parts[0])) {
                base = Environment.getExternalStorageDirectory();
            } else {
                base = new File("/storage", parts[0]);
            }
            if (!base.isDirectory()) return null;
            File folder = parts[1].isEmpty() ? base : new File(base, parts[1]);
            return folder.isDirectory() ? folder.getAbsolutePath() : null;
        } catch (Exception ignored) {
            return null;
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != FOLDER_PICK_REQUEST || resultCode != RESULT_OK || data == null) return;
        Uri uri = data.getData();
        String path = uri == null ? null : treeUriToPath(uri);
        if (path == null) {
            statusView.setText("That folder is not on local storage; enter the path manually.");
            return;
        }
        vaultPathInput.setText(path);
        openVault();
    }

    private void openInBrowser() {
        if (lastLocalUrl == null) return;
        try {
            startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(lastLocalUrl)));
        } catch (ActivityNotFoundException ignored) {
            statusView.setText("No browser is installed.");
        }
    }

    private void shareLanLink() {
        if (lastLanUrl == null) return;
        Intent share = new Intent(Intent.ACTION_SEND);
        share.setType("text/plain");
        share.putExtra(Intent.EXTRA_TEXT, "VaultLite: " + lastLanUrl);
        startActivity(Intent.createChooser(share, "Share LAN link"));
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
        final int port;
        String portText = portInput.getText().toString().trim();
        try {
            port = portText.isEmpty() ? 0 : Integer.parseInt(portText);
            if (port < 0 || port > 65535) {
                throw new NumberFormatException("port out of range");
            }
        } catch (NumberFormatException error) {
            statusView.setText("Port must be between 0 and 65535 (0 picks a free port).");
            return;
        }
        if (!new File(vault, ".obsidian").isDirectory()) {
            new AlertDialog.Builder(this)
                    .setTitle("Folder is not an Obsidian vault")
                    .setMessage("This folder does not contain an .obsidian folder. VaultLite can "
                            + "still browse its files, but it may not be an Obsidian vault. "
                            + "Are you sure you want to use it?")
                    .setNegativeButton("Cancel", null)
                    .setPositiveButton("Use folder", (dialog, which) -> startVault(path, port))
                    .show();
            return;
        }
        startVault(path, port);
    }

    private void startVault(String path, int port) {
        preferences.edit()
                .putString("vault", path)
                .putString("port", String.valueOf(port))
                .apply();
        setControlsEnabled(false);
        lastLocalUrl = null;
        lastLanUrl = null;
        browserButton.setEnabled(false);
        shareButton.setVisibility(View.GONE);
        statusView.setText("Starting VaultLite server…");
        final boolean allowLan = lanCheckBox.isChecked();
        new Thread(() -> startServer(path, allowLan, port), "vaultlite-launcher").start();
    }

    private void setControlsEnabled(boolean enabled) {
        openButton.setEnabled(enabled);
        pickFolderButton.setEnabled(enabled);
        vaultPathInput.setEnabled(enabled);
        portInput.setEnabled(enabled);
        lanCheckBox.setEnabled(enabled);
        if (!enabled) browserButton.setEnabled(false);
    }

    private boolean needsStoragePermission(String path) {
        String externalRoot = Environment.getExternalStorageDirectory().getAbsolutePath();
        if (!path.equals(externalRoot) && !path.startsWith(externalRoot + "/")) {
            return false;
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            return !Environment.isExternalStorageManager();
        }
        boolean readGranted = checkSelfPermission(Manifest.permission.READ_EXTERNAL_STORAGE)
                == PackageManager.PERMISSION_GRANTED;
        boolean writeGranted = checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE)
                == PackageManager.PERMISSION_GRANTED;
        return !readGranted || !writeGranted;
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
                    new String[] {
                            Manifest.permission.READ_EXTERNAL_STORAGE,
                            Manifest.permission.WRITE_EXTERNAL_STORAGE
                    },
                    STORAGE_REQUEST);
        }
    }

    @Override
    public void onRequestPermissionsResult(
            int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == STORAGE_REQUEST) {
            boolean allGranted = grantResults.length > 0;
            for (int result : grantResults) {
                if (result != PackageManager.PERMISSION_GRANTED) {
                    allGranted = false;
                    break;
                }
            }
            if (allGranted) {
                openVault();
            } else {
                statusView.setText("Storage read/write permission is required to use that vault.");
            }
        }
    }

    private void startServer(String vaultPath, boolean allowLan, int port) {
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
            command.add(String.valueOf(port));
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
                setLauncherVisible(true);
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
                                lastLanUrl = lanUrl;
                                shareButton.setVisibility(View.VISIBLE);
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
                            lastLocalUrl = url;
                            browserButton.setEnabled(true);
                            statusView.setText("Serving " + vaultPath);
                            setLauncherVisible(false);
                            webView.setVisibility(View.VISIBLE);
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
                    lastLocalUrl = null;
                    lastLanUrl = null;
                    browserButton.setEnabled(false);
                    shareButton.setVisibility(View.GONE);
                    statusView.setText("VaultLite server stopped (" + detail + ")");
                    setControlsEnabled(true);
                    setLauncherVisible(true);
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
                    setLauncherVisible(true);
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
