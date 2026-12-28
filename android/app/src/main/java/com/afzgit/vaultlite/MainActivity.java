package com.afzgit.vaultlite;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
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

import java.io.File;

public class MainActivity extends Activity {
    private static final int STORAGE_REQUEST = 1001;
    private static final int FOLDER_PICK_REQUEST = 1002;
    private static final int NOTIFICATION_REQUEST = 1003;

    private EditText vaultPathInput;
    private EditText portInput;
    private Button openButton;
    private Button pickFolderButton;
    private Button browserButton;
    private Button shareButton;
    private Button safSyncButton;
    private CheckBox lanCheckBox;
    private CheckBox readOnlyCheckBox;
    private CheckBox remoteWriteCheckBox;
    private TextView lanWarningView;
    private TextView statusView;
    private LinearLayout launcherPanel;
    private WebView webView;
    private SharedPreferences preferences;
    private volatile String lastLocalUrl;
    private volatile String lastLanUrl;
    private String loadedLocalUrl;
    private boolean qrShownForSession;
    private BroadcastReceiver statusReceiver;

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
        safSyncButton = new Button(this);
        safSyncButton.setText("Sync SAF");
        safSyncButton.setVisibility(View.GONE);
        safSyncButton.setOnClickListener(view -> syncSafToFolder());
        actionsRow.addView(browserButton);
        actionsRow.addView(shareButton);
        actionsRow.addView(safSyncButton);

        lanCheckBox = new CheckBox(this);
        lanCheckBox.setText("Allow LAN access (0.0.0.0)");
        lanCheckBox.setChecked(preferences.getBoolean("lan", false));
        lanWarningView = new TextView(this);
        lanWarningView.setTextColor(0xFFC85032);
        lanWarningView.setPadding(padding, 0, padding, padding);
        lanCheckBox.setOnCheckedChangeListener((button, checked) -> {
            preferences.edit().putBoolean("lan", checked).apply();
            updateLanWarning();
        });
        readOnlyCheckBox = new CheckBox(this);
        readOnlyCheckBox.setText("Read-only mode (disable editing and file changes)");
        readOnlyCheckBox.setChecked(preferences.getBoolean("read_only", false));
        readOnlyCheckBox.setOnCheckedChangeListener((button, checked) -> {
            preferences.edit().putBoolean("read_only", checked).apply();
            if (remoteWriteCheckBox != null) {
                remoteWriteCheckBox.setEnabled(!checked);
            }
            if (safSyncButton.getVisibility() == View.VISIBLE) {
                safSyncButton.setEnabled(!checked);
            }
        });
        remoteWriteCheckBox = new CheckBox(this);
        remoteWriteCheckBox.setText("Allow remote writing (LAN devices can edit notes)");
        remoteWriteCheckBox.setChecked(preferences.getBoolean("allow_remote_write", false));
        remoteWriteCheckBox.setOnCheckedChangeListener((button, checked) -> {
            preferences.edit().putBoolean("allow_remote_write", checked).apply();
            updateLanWarning();
        });
        updateLanWarning();
        if (!preferences.getString("saf_uri", "").isEmpty()) {
            safSyncButton.setVisibility(View.VISIBLE);
        }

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
        launcherPanel.addView(readOnlyCheckBox);
        launcherPanel.addView(remoteWriteCheckBox);
        launcherPanel.addView(statusView);

        webView.setVisibility(View.GONE);
        root.addView(launcherPanel);
        root.addView(webView, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        setContentView(root);
        registerStatusReceiver();
        if (VaultLiteServerService.isActive()) {
            applyServerState(
                    "running",
                    VaultLiteServerService.getLocalUrl(),
                    VaultLiteServerService.getLanUrl(),
                    true);
        }
    }

    private void registerStatusReceiver() {
        statusReceiver = new BroadcastReceiver() {
            @Override
            public void onReceive(Context context, Intent intent) {
                String status = intent.getStringExtra(VaultLiteServerService.EXTRA_STATUS);
                String local = intent.getStringExtra(VaultLiteServerService.EXTRA_LOCAL_URL);
                String lan = intent.getStringExtra(VaultLiteServerService.EXTRA_LAN_URL);
                boolean active = intent.getBooleanExtra(VaultLiteServerService.EXTRA_ACTIVE, false);
                runOnUiThread(() -> applyServerState(status, local, lan, active));
            }
        };
        IntentFilter filter = new IntentFilter(VaultLiteServerService.ACTION_STATUS);
        if (Build.VERSION.SDK_INT >= 33) {
            registerReceiver(statusReceiver, filter, Context.RECEIVER_NOT_EXPORTED);
        } else {
            registerReceiver(statusReceiver, filter);
        }
    }

    private void applyServerState(String status, String local, String lan, boolean active) {
        if ("stopped".equals(status) || "error".equals(status) || (!active && local == null)) {
            lastLocalUrl = null;
            lastLanUrl = null;
            loadedLocalUrl = null;
            browserButton.setEnabled(false);
            shareButton.setVisibility(View.GONE);
            if (webView != null) webView.setVisibility(View.GONE);
            statusView.setText(VaultLiteServerService.getStatusText());
            setControlsEnabled(true);
            setLauncherVisible(true);
            return;
        }
        if (local != null) lastLocalUrl = local;
        if (lan != null) lastLanUrl = lan;
        if (lastLanUrl != null) shareButton.setVisibility(View.VISIBLE);
        if (lastLocalUrl != null) {
            browserButton.setEnabled(true);
            String text = status != null && !"running".equals(status)
                    ? VaultLiteServerService.getStatusText()
                    : (lastLanUrl != null
                            ? "Serving " + vaultPathInput.getText() + "\nLAN link: " + lastLanUrl
                            : VaultLiteServerService.getStatusText());
            statusView.setText(text);
            setLauncherVisible(false);
            webView.setVisibility(View.VISIBLE);
            if (!lastLocalUrl.equals(loadedLocalUrl)) {
                loadedLocalUrl = lastLocalUrl;
                webView.loadUrl(lastLocalUrl);
            }
            if (lastLanUrl != null && !qrShownForSession) {
                qrShownForSession = true;
                showServerQrDialog(lastLocalUrl);
            }
            setControlsEnabled(true);
        } else if (active) {
            statusView.setText(VaultLiteServerService.getStatusText());
        }
    }

    private void setLauncherVisible(boolean visible) {
        if (launcherPanel != null) {
            launcherPanel.setVisibility(visible ? View.VISIBLE : View.GONE);
        }
    }

    private void updateLanWarning() {
        if (lanWarningView == null || lanCheckBox == null) return;
        boolean lan = lanCheckBox.isChecked();
        boolean remoteWrite = remoteWriteCheckBox != null && remoteWriteCheckBox.isChecked();
        if (!lan) {
            lanWarningView.setVisibility(View.GONE);
            return;
        }
        lanWarningView.setText(remoteWrite
                ? "Warning: anyone on your local network can read and edit this vault while LAN access and remote writing are active."
                : "Warning: anyone on your local network can read this vault while LAN access is active.");
        lanWarningView.setVisibility(View.VISIBLE);
    }

    private void showServerQrDialog(String localUrl) {
        if (isFinishing() || localUrl == null || !localUrl.startsWith("http://")) return;
        WebView qrView = new WebView(this);
        qrView.getSettings().setJavaScriptEnabled(false);
        qrView.setLayoutParams(new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, dp(420)));
        qrView.loadUrl(localUrl + "qr");
        new AlertDialog.Builder(this)
                .setTitle("VaultLite server running")
                .setView(qrView)
                .setPositiveButton("Open in browser", (dialog, which) -> openInBrowser())
                .setNegativeButton("Close", null)
                .show();
    }

    private int dp(int value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }

    private String defaultVaultPath() {
        return new File(Environment.getExternalStorageDirectory(), "Documents/Obsidian")
                .getAbsolutePath();
    }

    private File safMirrorDir() {
        return new File(getFilesDir(), "saf-vault");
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
        String scheme = uri == null || uri.getScheme() == null
                ? ""
                : uri.getScheme().toLowerCase();
        if (!scheme.equals("http")
                && !scheme.equals("https")
                && !scheme.equals("mailto")
                && !scheme.equals("obsidian")) {
            return true;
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
        intent.addFlags(
                Intent.FLAG_GRANT_READ_URI_PERMISSION
                        | Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                        | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION);
        try {
            startActivityForResult(intent, FOLDER_PICK_REQUEST);
        } catch (ActivityNotFoundException ignored) {
            statusView.setText(
                    "Folder picker is unavailable on this device; enter the path manually.");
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
            if (!folder.isDirectory()) return null;
            String basePath = base.getCanonicalPath();
            String folderPath = folder.getCanonicalPath();
            if (!folderPath.equals(basePath)
                    && !folderPath.startsWith(basePath + File.separator)) {
                return null;
            }
            return folder.getAbsolutePath();
        } catch (Exception ignored) {
            return null;
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != FOLDER_PICK_REQUEST || resultCode != RESULT_OK || data == null) return;
        Uri uri = data.getData();
        if (uri == null) return;
        int takeFlags = data.getFlags()
                & (Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
        try {
            getContentResolver().takePersistableUriPermission(uri, takeFlags);
        } catch (SecurityException ignored) {
            // Some providers do not support persistable grants; keep the transient grant.
        }
        String path = treeUriToPath(uri);
        if (path != null) {
            preferences.edit().putString("saf_uri", "").apply();
            safSyncButton.setVisibility(View.GONE);
            vaultPathInput.setText(path);
            openVault();
            return;
        }
        importSafVault(uri);
    }

    private void importSafVault(Uri uri) {
        statusView.setText("Copying vault from the selected folder…");
        setControlsEnabled(false);
        final File mirror = safMirrorDir();
        new Thread(() -> {
            try {
                SafVault.importTree(this, uri, mirror);
                preferences.edit().putString("saf_uri", uri.toString()).apply();
                runOnUiThread(() -> {
                    safSyncButton.setVisibility(View.VISIBLE);
                    vaultPathInput.setText(mirror.getAbsolutePath());
                    setControlsEnabled(true);
                    statusView.setText(
                            "SAF vault copied locally. Use Sync SAF to write edits back to the selected folder.");
                    openVault();
                });
            } catch (Exception error) {
                final String message = error.getMessage() == null
                        ? error.getClass().getSimpleName()
                        : error.getMessage();
                runOnUiThread(() -> {
                    statusView.setText("Unable to copy SAF folder: " + message);
                    setControlsEnabled(true);
                });
            }
        }, "vaultlite-saf-import").start();
    }

    private void syncSafToFolder() {
        String saved = preferences.getString("saf_uri", "");
        if (saved.isEmpty()) {
            statusView.setText("No SAF folder has been selected on this device.");
            return;
        }
        Uri uri = Uri.parse(saved);
        File mirror = safMirrorDir();
        if (!mirror.isDirectory()) {
            statusView.setText("The local SAF copy is missing; pick the vault folder again.");
            return;
        }
        statusView.setText("Writing local changes back to the SAF folder…");
        setControlsEnabled(false);
        new Thread(() -> {
            try {
                int count = SafVault.exportTree(this, uri, mirror);
                runOnUiThread(() -> {
                    statusView.setText("Synced " + count + (count == 1 ? " file" : " files")
                            + " back to the SAF folder.");
                    setControlsEnabled(true);
                });
            } catch (Exception error) {
                final String message = error.getMessage() == null
                        ? error.getClass().getSimpleName()
                        : error.getMessage();
                runOnUiThread(() -> {
                    statusView.setText("Unable to sync SAF folder: " + message);
                    setControlsEnabled(true);
                });
            }
        }, "vaultlite-saf-export").start();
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

    private void requestNotificationPermissionIfNeeded() {
        if (Build.VERSION.SDK_INT >= 33
                && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                        != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(
                    new String[] { Manifest.permission.POST_NOTIFICATIONS },
                    NOTIFICATION_REQUEST);
        }
    }

    private void startVault(String path, int port) {
        preferences.edit()
                .putString("vault", path)
                .putString("port", String.valueOf(port))
                .putBoolean("read_only", readOnlyCheckBox.isChecked())
                .putBoolean("allow_remote_write", remoteWriteCheckBox.isChecked())
                .apply();
        requestNotificationPermissionIfNeeded();
        setControlsEnabled(false);
        lastLocalUrl = null;
        lastLanUrl = null;
        qrShownForSession = false;
        browserButton.setEnabled(false);
        shareButton.setVisibility(View.GONE);
        statusView.setText("Starting VaultLite server…");
        VaultLiteServerService.start(
                this,
                path,
                port,
                lanCheckBox.isChecked(),
                readOnlyCheckBox.isChecked(),
                remoteWriteCheckBox.isChecked());
    }

    private void setControlsEnabled(boolean enabled) {
        openButton.setEnabled(enabled);
        pickFolderButton.setEnabled(enabled);
        vaultPathInput.setEnabled(enabled);
        portInput.setEnabled(enabled);
        lanCheckBox.setEnabled(enabled);
        readOnlyCheckBox.setEnabled(enabled);
        remoteWriteCheckBox.setEnabled(enabled && !readOnlyCheckBox.isChecked());
        if (safSyncButton.getVisibility() == View.VISIBLE) {
            safSyncButton.setEnabled(enabled && !readOnlyCheckBox.isChecked());
        }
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
        if (statusReceiver != null) {
            try {
                unregisterReceiver(statusReceiver);
            } catch (IllegalArgumentException ignored) {
                // Already unregistered.
            }
            statusReceiver = null;
        }
        if (webView != null) {
            webView.destroy();
        }
        super.onDestroy();
    }
}
