package com.afzgit.vaultlite;

import android.content.ContentResolver;
import android.content.Context;
import android.database.Cursor;
import android.net.Uri;
import android.provider.DocumentsContract;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.HashMap;
import java.util.Map;

/** Copies a SAF document tree to app-private storage and syncs edits back. */
public final class SafVault {
    private SafVault() {}

    private static final class RemoteEntry {
        final String documentId;
        final boolean directory;

        RemoteEntry(String documentId, boolean directory) {
            this.documentId = documentId;
            this.directory = directory;
        }
    }

    private static Map<String, RemoteEntry> listChildren(
            ContentResolver resolver, Uri treeUri, String parentId) throws IOException {
        Uri childrenUri = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, parentId);
        String[] projection = new String[] {
                DocumentsContract.Document.COLUMN_DOCUMENT_ID,
                DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                DocumentsContract.Document.COLUMN_MIME_TYPE
        };
        Map<String, RemoteEntry> children = new HashMap<>();
        Cursor cursor = resolver.query(childrenUri, projection, null, null, null);
        if (cursor == null) {
            throw new IOException("Storage provider returned no folder listing");
        }
        try {
            while (cursor.moveToNext()) {
                String id = cursor.getString(0);
                String name = cursor.getString(1);
                String type = cursor.getString(2);
                if (id == null || name == null) continue;
                boolean directory = DocumentsContract.Document.MIME_TYPE_DIR.equals(type);
                children.put(name, new RemoteEntry(id, directory));
            }
        } finally {
            cursor.close();
        }
        return children;
    }

    private static String safeChildName(String name) throws IOException {
        if (name == null || name.isEmpty() || name.equals(".") || name.equals("..")
                || name.indexOf('/') >= 0 || name.indexOf('\\') >= 0 || name.indexOf('\0') >= 0) {
            throw new IOException("Storage provider returned an invalid file name");
        }
        return name;
    }

    private static void deleteRecursively(File file) {
        if (file.isDirectory()) {
            File[] children = file.listFiles();
            if (children != null) {
                for (File child : children) deleteRecursively(child);
            }
        }
        file.delete();
    }

    private static void copyUriToFile(
            ContentResolver resolver, Uri uri, File destination) throws IOException {
        try (InputStream input = resolver.openInputStream(uri)) {
            if (input == null) throw new IOException("Unable to open " + destination.getName());
            try (OutputStream output = new FileOutputStream(destination)) {
                byte[] buffer = new byte[64 * 1024];
                int count;
                while ((count = input.read(buffer)) != -1) {
                    output.write(buffer, 0, count);
                }
            }
        }
    }

    private static int importDirectory(
            ContentResolver resolver,
            Uri treeUri,
            String documentId,
            File destination) throws IOException {
        destination.mkdirs();
        int files = 0;
        Map<String, RemoteEntry> children = listChildren(resolver, treeUri, documentId);
        for (Map.Entry<String, RemoteEntry> entry : children.entrySet()) {
            String name = safeChildName(entry.getKey());
            File child = new File(destination, name);
            RemoteEntry remote = entry.getValue();
            if (remote.directory) {
                files += importDirectory(resolver, treeUri, remote.documentId, child);
            } else {
                Uri uri = DocumentsContract.buildDocumentUriUsingTree(treeUri, remote.documentId);
                copyUriToFile(resolver, uri, child);
                files++;
            }
        }
        return files;
    }

    public static int importTree(Context context, Uri treeUri, File destination) throws IOException {
        ContentResolver resolver = context.getContentResolver();
        String rootId = DocumentsContract.getTreeDocumentId(treeUri);
        if (destination.exists()) deleteRecursively(destination);
        if (!destination.mkdirs() && !destination.isDirectory()) {
            throw new IOException("Unable to create the local SAF copy folder");
        }
        return importDirectory(resolver, treeUri, rootId, destination);
    }

    private static String documentIdOf(Uri documentUri) {
        try {
            return DocumentsContract.getDocumentId(documentUri);
        } catch (Exception ignored) {
            String last = documentUri.getLastPathSegment();
            return last == null ? "" : last;
        }
    }

    private static String mimeFor(File file) {
        String name = file.getName().toLowerCase();
        if (name.endsWith(".md") || name.endsWith(".markdown")) return "text/markdown";
        if (name.endsWith(".json") || name.endsWith(".canvas") || name.endsWith(".base")) {
            return "application/json";
        }
        if (name.endsWith(".txt") || name.endsWith(".css") || name.endsWith(".js")) {
            return "text/plain";
        }
        if (name.endsWith(".png")) return "image/png";
        if (name.endsWith(".jpg") || name.endsWith(".jpeg")) return "image/jpeg";
        if (name.endsWith(".pdf")) return "application/pdf";
        return "application/octet-stream";
    }

    private static void copyFileToUri(
            ContentResolver resolver, File source, Uri destination) throws IOException {
        try (InputStream input = new FileInputStream(source);
             OutputStream output = resolver.openOutputStream(destination, "wt")) {
            if (output == null) throw new IOException("Unable to write " + source.getName());
            byte[] buffer = new byte[64 * 1024];
            int count;
            while ((count = input.read(buffer)) != -1) {
                output.write(buffer, 0, count);
            }
        }
    }

    private static int exportDirectory(
            ContentResolver resolver,
            Uri treeUri,
            String parentId,
            File directory) throws IOException {
        Map<String, RemoteEntry> remote = listChildren(resolver, treeUri, parentId);
        int files = 0;
        File[] children = directory.listFiles();
        if (children == null) return 0;
        for (File child : children) {
            if (child.isHidden()) continue;
            RemoteEntry existing = remote.get(child.getName());
            if (child.isDirectory()) {
                String nextId;
                String currentParentUri;
                if (existing != null && existing.directory) {
                    nextId = existing.documentId;
                } else {
                    Uri parentUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, parentId);
                    Uri created = DocumentsContract.createDocument(
                            resolver,
                            parentUri,
                            DocumentsContract.Document.MIME_TYPE_DIR,
                            child.getName());
                    if (created == null) throw new IOException("Unable to create SAF folder");
                    nextId = documentIdOf(created);
                }
                files += exportDirectory(resolver, treeUri, nextId, child);
            } else if (child.isFile()) {
                Uri documentUri;
                if (existing != null && !existing.directory) {
                    documentUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, existing.documentId);
                } else {
                    Uri parentUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, parentId);
                    documentUri = DocumentsContract.createDocument(
                            resolver,
                            parentUri,
                            mimeFor(child),
                            child.getName());
                    if (documentUri == null) throw new IOException("Unable to create SAF file");
                }
                copyFileToUri(resolver, child, documentUri);
                files++;
            }
        }
        return files;
    }

    public static int exportTree(Context context, Uri treeUri, File source) throws IOException {
        if (!source.isDirectory()) throw new IOException("No local SAF copy exists");
        ContentResolver resolver = context.getContentResolver();
        String rootId = DocumentsContract.getTreeDocumentId(treeUri);
        // Ensure the tree permission is still usable before walking it.
        if (listChildren(resolver, treeUri, rootId) == null) {
            throw new IOException("Unable to access the SAF folder");
        }
        return exportDirectory(resolver, treeUri, rootId, source);
    }
}
