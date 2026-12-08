package com.solidcraft.app;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.util.List;

/** Read-only, one-file grants for immutable snapshots handed to Android's share sheet. */
public final class SolidCraftFileProvider extends ContentProvider {
    static Uri publish(Context context, File file) throws IOException {
        File root = new File(context.getCacheDir(), "SolidCraftTransfers").getCanonicalFile();
        File canonical = file.getCanonicalFile();
        File parent = canonical.getParentFile();
        if (!canonical.isFile() || parent == null || !root.equals(parent.getParentFile()) || !validToken(parent.getName())) {
            throw new IOException("Invalid share snapshot");
        }
        return new Uri.Builder().scheme("content").authority(context.getPackageName() + ".files")
            .appendPath(parent.getName()).appendPath(canonical.getName()).build();
    }

    private static boolean validToken(String token) {
        return token.matches("[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}");
    }

    private File lookup(Uri uri) throws FileNotFoundException {
        List<String> parts = uri.getPathSegments();
        Context context = getContext();
        if (context == null || parts.size() != 2 || !validToken(parts.get(0))) throw new FileNotFoundException("Invalid share grant");
        String name = parts.get(1);
        if (name.isEmpty() || name.startsWith(".") || name.indexOf('/') >= 0 || name.indexOf('\\') >= 0) {
            throw new FileNotFoundException("Invalid share file name");
        }
        try {
            File root = new File(context.getCacheDir(), "SolidCraftTransfers").getCanonicalFile();
            File directory = new File(root, parts.get(0)).getCanonicalFile();
            if (!root.equals(directory.getParentFile())) throw new FileNotFoundException("Invalid share directory");
            File file = new File(directory, name).getCanonicalFile();
            if (!directory.equals(file.getParentFile()) || !file.isFile()) throw new FileNotFoundException("The share snapshot is unavailable");
            return file;
        } catch (IOException error) { throw new FileNotFoundException(error.getMessage()); }
    }

    @Override public boolean onCreate() { return true; }

    @Override public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        if (!"r".equals(mode)) throw new FileNotFoundException("Shared snapshots are read-only");
        return ParcelFileDescriptor.open(lookup(uri), ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override public String getType(Uri uri) {
        try { return SolidCraftActivity.mime(lookup(uri).getName()); }
        catch (FileNotFoundException error) { return "application/octet-stream"; }
    }

    @Override public Cursor query(Uri uri, String[] projection, String selection, String[] arguments, String order) {
        String[] columns = projection == null || projection.length > 64 ? new String[]{OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE} : projection;
        MatrixCursor cursor = new MatrixCursor(columns);
        try {
            File file = lookup(uri);
            Object[] values = new Object[columns.length];
            for (int i = 0; i < columns.length; i++) {
                if (OpenableColumns.DISPLAY_NAME.equals(columns[i])) values[i] = file.getName();
                else if (OpenableColumns.SIZE.equals(columns[i])) values[i] = file.length();
            }
            cursor.addRow(values);
        } catch (FileNotFoundException error) { /* Expired grant: return an empty result. */ }
        return cursor;
    }

    @Override public Uri insert(Uri uri, ContentValues values) { throw new UnsupportedOperationException("Read-only provider"); }
    @Override public int update(Uri uri, ContentValues values, String selection, String[] arguments) { throw new UnsupportedOperationException("Read-only provider"); }
    @Override public int delete(Uri uri, String selection, String[] arguments) { throw new UnsupportedOperationException("Read-only provider"); }
}
