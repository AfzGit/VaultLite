package com.afzgit.vaultlite;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;

import java.io.BufferedReader;
import java.io.File;
import java.io.InputStreamReader;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.TimeUnit;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

public class VaultLiteServerService extends Service {
    public static final String ACTION_START = "com.afzgit.vaultlite.action.START";
    public static final String ACTION_STOP = "com.afzgit.vaultlite.action.STOP";
    public static final String ACTION_STATUS = "com.afzgit.vaultlite.action.STATUS";
    public static final String EXTRA_VAULT = "vault";
    public static final String EXTRA_PORT = "port";
    public static final String EXTRA_LAN = "lan";
    public static final String EXTRA_READ_ONLY = "read_only";
    public static final String EXTRA_REMOTE_WRITE = "remote_write";
    public static final String EXTRA_STATUS = "status";
    public static final String EXTRA_LOCAL_URL = "local_url";
    public static final String EXTRA_LAN_URL = "lan_url";
    public static final String EXTRA_ACTIVE = "active";

    private static final String CHANNEL_ID = "vaultlite-server";
    private static final int NOTIFICATION_ID = 4101;
    private static final Pattern LOCAL_URL = Pattern.compile("http://127\\.0\\.0\\.1:\\d+/");
    private static final Pattern LAN_URL = Pattern.compile("http://\\d+\\.\\d+\\.\\d+\\.\\d+:\\d+/");

    private static final Object LOCK = new Object();
    private static volatile Process serverProcess;
    private static volatile String localUrl;
    private static volatile String lanUrl;
    private static volatile String statusText = "Stopped";
    private static volatile boolean active;
    private static volatile long generation;
    private static volatile String lastVaultPath;
    private static volatile int lastPort;
    private static volatile boolean lastAllowLan;
    private static volatile boolean lastReadOnly;
    private static volatile boolean lastAllowRemoteWrite;

    public static boolean isActive() {
        return active;
    }

    public static String getLocalUrl() {
        return localUrl;
    }

    public static String getLanUrl() {
        return lanUrl;
    }

    public static String getStatusText() {
        return statusText;
    }

    public static void start(
            Context context,
            String vaultPath,
            int port,
            boolean allowLan,
            boolean readOnly,
            boolean allowRemoteWrite) {
        Intent intent = new Intent(context, VaultLiteServerService.class);
        intent.setAction(ACTION_START);
        intent.putExtra(EXTRA_VAULT, vaultPath);
        intent.putExtra(EXTRA_PORT, port);
        intent.putExtra(EXTRA_LAN, allowLan);
        intent.putExtra(EXTRA_READ_ONLY, readOnly);
        intent.putExtra(EXTRA_REMOTE_WRITE, allowRemoteWrite);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            context.startForegroundService(intent);
        } else {
            context.startService(intent);
        }
    }

    public static void stop(Context context) {
        Intent intent = new Intent(context, VaultLiteServerService.class);
        intent.setAction(ACTION_STOP);
        try {
            context.startService(intent);
        } catch (Exception ignored) {
            // The process may already be gone.
        }
    }

    private static void stopExistingLocked() {
        Process running = serverProcess;
        serverProcess = null;
        if (running != null) {
            running.destroy();
            try {
                if (!running.waitFor(1, TimeUnit.SECONDS)) {
                    running.destroyForcibly();
                }
            } catch (InterruptedException error) {
                Thread.currentThread().interrupt();
                running.destroyForcibly();
            }
        }
    }

    private static boolean deleteRecursively(File file) {
        boolean ok = true;
        if (file.isDirectory()) {
            File[] children = file.listFiles();
            if (children != null) {
                for (File child : children) {
                    ok &= deleteRecursively(child);
                }
            }
        }
        return file.delete() && ok;
    }

    private void cleanupArchiveExtracts() {
        File[] children = getCacheDir().listFiles();
        if (children == null) return;
        for (File child : children) {
            if (child.getName().startsWith("vaultlite-archive-")) {
                deleteRecursively(child);
            }
        }
    }

    private void broadcastState(String status) {
        Intent intent = new Intent(ACTION_STATUS);
        intent.setPackage(getPackageName());
        intent.putExtra(EXTRA_STATUS, status);
        intent.putExtra(EXTRA_ACTIVE, active);
        if (localUrl != null) intent.putExtra(EXTRA_LOCAL_URL, localUrl);
        if (lanUrl != null) intent.putExtra(EXTRA_LAN_URL, lanUrl);
        sendBroadcast(intent);
    }

    private Notification buildNotification() {
        Intent openIntent = new Intent(this, MainActivity.class);
        openIntent.setFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        int flags = PendingIntent.FLAG_UPDATE_CURRENT;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) flags |= PendingIntent.FLAG_IMMUTABLE;
        PendingIntent contentIntent = PendingIntent.getActivity(this, 0, openIntent, flags);
        Intent startIntent = new Intent(this, VaultLiteServerService.class);
        startIntent.setAction(ACTION_START);
        if (lastVaultPath != null) {
            startIntent.putExtra(EXTRA_VAULT, lastVaultPath);
            startIntent.putExtra(EXTRA_PORT, lastPort);
            startIntent.putExtra(EXTRA_LAN, lastAllowLan);
            startIntent.putExtra(EXTRA_READ_ONLY, lastReadOnly);
            startIntent.putExtra(EXTRA_REMOTE_WRITE, lastAllowRemoteWrite);
        }
        PendingIntent startPending = PendingIntent.getService(this, 2, startIntent, flags);
        Intent stopIntent = new Intent(this, VaultLiteServerService.class);
        stopIntent.setAction(ACTION_STOP);
        PendingIntent stopPending = PendingIntent.getService(this, 1, stopIntent, flags);
        Notification.Builder builder;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            builder = new Notification.Builder(this, CHANNEL_ID);
        } else {
            builder = new Notification.Builder(this);
        }
        String detail = lanUrl != null ? "LAN: " + lanUrl : (localUrl != null ? localUrl : statusText);
        builder.setSmallIcon(R.drawable.ic_launcher)
                .setContentTitle("VaultLite server")
                .setContentText(detail)
                .setStyle(new Notification.BigTextStyle().bigText(detail))
                .setContentIntent(contentIntent)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setCategory(Notification.CATEGORY_SERVICE)
                .addAction(android.R.drawable.ic_media_play, "Start", startPending)
                .addAction(android.R.drawable.ic_menu_close_clear_cancel, "Stop", stopPending);
        return builder.build();
    }

    private void ensureChannel() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return;
        NotificationManager manager = (NotificationManager) getSystemService(Context.NOTIFICATION_SERVICE);
        if (manager == null) return;
        NotificationChannel channel = new NotificationChannel(
                CHANNEL_ID,
                "VaultLite server",
                NotificationManager.IMPORTANCE_LOW);
        channel.setDescription("Keeps the local VaultLite vault server running in the background.");
        manager.createNotificationChannel(channel);
    }

    private void updateNotification() {
        if (!active) return;
        NotificationManager manager = (NotificationManager) getSystemService(Context.NOTIFICATION_SERVICE);
        if (manager != null) {
            manager.notify(NOTIFICATION_ID, buildNotification());
        }
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        String action = intent == null ? null : intent.getAction();
        if (ACTION_STOP.equals(action)) {
            synchronized (LOCK) {
                generation += 1;
                stopExistingLocked();
                active = false;
                localUrl = null;
                lanUrl = null;
                statusText = "Stopped";
            }
            cleanupArchiveExtracts();
            broadcastState("stopped");
            stopForeground(STOP_FOREGROUND_REMOVE);
            stopSelf();
            return START_NOT_STICKY;
        }
        if (!ACTION_START.equals(action)) {
            return START_NOT_STICKY;
        }
        final String vaultPath = intent.getStringExtra(EXTRA_VAULT);
        final int port = intent.getIntExtra(EXTRA_PORT, 0);
        final boolean allowLan = intent.getBooleanExtra(EXTRA_LAN, false);
        final boolean readOnly = intent.getBooleanExtra(EXTRA_READ_ONLY, false);
        final boolean allowRemoteWrite = intent.getBooleanExtra(EXTRA_REMOTE_WRITE, false);
        lastVaultPath = vaultPath;
        lastPort = port;
        lastAllowLan = allowLan;
        lastReadOnly = readOnly;
        lastAllowRemoteWrite = allowRemoteWrite;
        final long startGeneration;
        synchronized (LOCK) {
            stopExistingLocked();
            generation += 1;
            startGeneration = generation;
            localUrl = null;
            lanUrl = null;
            active = true;
            statusText = "Starting VaultLite server…";
        }
        cleanupArchiveExtracts();
        ensureChannel();
        Notification notification = buildNotification();
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(
                    NOTIFICATION_ID,
                    notification,
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
        } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(
                    NOTIFICATION_ID,
                    notification,
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
        } else {
            startForeground(NOTIFICATION_ID, notification);
        }
        broadcastState("starting");
        new Thread(
                () -> runServer(
                        startGeneration,
                        vaultPath,
                        port,
                        allowLan,
                        readOnly,
                        allowRemoteWrite),
                "vaultlite-server").start();
        return START_NOT_STICKY;
    }

    private void runServer(
            long startGeneration,
            String vaultPath,
            int port,
            boolean allowLan,
            boolean readOnly,
            boolean allowRemoteWrite) {
        final Process process;
        try {
            if (vaultPath == null || vaultPath.trim().isEmpty()) {
                throw new IllegalStateException("No vault folder was selected");
            }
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
            if (allowLan) command.add("--lan");
            if (readOnly) command.add("--read-only");
            if (allowRemoteWrite) command.add("--allow-remote-write");
            command.add("--no-open");
            ProcessBuilder builder = new ProcessBuilder(command);
            builder.redirectErrorStream(true);
            File home = getFilesDir();
            builder.environment().put("HOME", home.getAbsolutePath());
            builder.environment().put(
                    "XDG_CONFIG_HOME", new File(home, "config").getAbsolutePath());
            builder.environment().put("TMPDIR", getCacheDir().getAbsolutePath());
            process = builder.start();
            synchronized (LOCK) {
                if (!active || startGeneration != generation) {
                    process.destroy();
                    return;
                }
                serverProcess = process;
            }
        } catch (Exception error) {
            String message = error.getMessage() == null
                    ? error.getClass().getSimpleName()
                    : error.getMessage();
            synchronized (LOCK) {
                if (!active || startGeneration != generation) {
                    return;
                }
                active = false;
                statusText = "Unable to start VaultLite: " + message;
            }
            broadcastState(statusText);
            stopForeground(STOP_FOREGROUND_REMOVE);
            stopSelf();
            return;
        }

        final StringBuilder tail = new StringBuilder();
        try (BufferedReader reader = new BufferedReader(
                new InputStreamReader(process.getInputStream()))) {
            String line;
            while ((line = reader.readLine()) != null) {
                if (startGeneration != generation) {
                    process.destroy();
                    return;
                }
                if (tail.length() < 4000) {
                    tail.append(line).append('\n');
                }
                if (line.startsWith("LAN link")) {
                    Matcher lanMatcher = LAN_URL.matcher(line);
                    if (lanMatcher.find()) {
                        lanUrl = lanMatcher.group();
                        statusText = "Serving " + vaultPath + "\nLAN link: " + lanUrl;
                        broadcastState("running");
                        updateNotification();
                    }
                }
                Matcher localMatcher = LOCAL_URL.matcher(line);
                if (localMatcher.find()) {
                    localUrl = localMatcher.group();
                    statusText = "Serving " + vaultPath;
                    broadcastState("running");
                    updateNotification();
                }
            }
            int exitCode = process.waitFor();
            synchronized (LOCK) {
                if (serverProcess == process && startGeneration == generation) {
                    serverProcess = null;
                    active = false;
                    localUrl = null;
                    lanUrl = null;
                    String detail = tail.length() == 0
                            ? "exit " + exitCode
                            : "exit " + exitCode + ": " + tail.toString().trim();
                    statusText = "VaultLite server stopped (" + detail + ")";
                    broadcastState("stopped");
                    stopForeground(STOP_FOREGROUND_REMOVE);
                    stopSelf();
                }
            }
        } catch (Exception error) {
            synchronized (LOCK) {
                if (serverProcess == process && startGeneration == generation) {
                    serverProcess = null;
                    active = false;
                    localUrl = null;
                    lanUrl = null;
                    String message = error.getMessage() == null
                            ? error.getClass().getSimpleName()
                            : error.getMessage();
                    statusText = "VaultLite server error: " + message;
                    broadcastState("error");
                    stopForeground(STOP_FOREGROUND_REMOVE);
                    stopSelf();
                }
            }
        }
    }

    @Override
    public void onDestroy() {
        synchronized (LOCK) {
            generation += 1;
            stopExistingLocked();
            if (active) {
                active = false;
                localUrl = null;
                lanUrl = null;
                statusText = "Stopped";
                broadcastState("stopped");
            }
        }
        cleanupArchiveExtracts();
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
