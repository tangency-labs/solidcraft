package com.solidcraft.app;

import android.app.NativeActivity;
import android.content.ClipData;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.text.InputType;
import android.view.DisplayCutout;
import android.view.KeyEvent;
import android.view.SurfaceHolder;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsAnimation;
import android.view.WindowInsetsController;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;
import android.widget.FrameLayout;
import android.provider.DocumentsContract;
import android.provider.OpenableColumns;
import android.webkit.MimeTypeMap;
import org.json.JSONArray;
import org.json.JSONObject;
import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.file.Files;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.UUID;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;

/** Android OS bridge only. The native Rust app owns modelling, commands and all app UI. */
public final class SolidCraftActivity extends NativeActivity {
    private static final int OPEN_DOCUMENT = 501;
    private static final int CREATE_DOCUMENT = 502;
    private static final long MAX_BYTES = 512L * 1024 * 1024;
    private static final int MAX_FILES = 512;
    private final ExecutorService copies = Executors.newSingleThreadExecutor();
    private final ArrayDeque<String> responses = new ArrayDeque<>();
    private Request pending;
    private final ArrayDeque<String> textEvents = new ArrayDeque<>();
    private TextInputView textInput;
    private boolean textEnabled;
    private boolean passwordInput;
    // Written only by UI-thread callbacks; the native thread reads an immutable snapshot.
    private volatile String systemInsets;
    private SurfaceHolder nativeSurface;

    private static final class Request {
        final long id;
        final JSONObject data;
        File prepared;
        Request(long id, JSONObject data) { this.id = id; this.data = data; }
    }

    @Override public void onCreate(Bundle state) {
        // Configure native scratch storage before NativeActivity starts the Rust thread.
        // Android's process default /data/local/tmp is not writable by ordinary apps.
        try { android.system.Os.setenv("TMPDIR", getCacheDir().getAbsolutePath(), true); }
        catch (android.system.ErrnoException error) { android.util.Log.e("SolidCraft", "Cannot configure private temporary storage", error); }
        super.onCreate(state);
        // NativeActivity already requests adjustResize. A transparent editor supplies the
        // InputConnection NativeContentView lacks; no Android widget draws application UI.
        textInput = new TextInputView(this);
        addContentView(textInput, new FrameLayout.LayoutParams(1, 1));
        View decor = getWindow().getDecorView();
        decor.setOnApplyWindowInsetsListener((view, insets) -> {
            publishInsets(insets);
            // Retain DecorView's normal fitting on older Android versions.
            return view.onApplyWindowInsets(insets);
        });
        decor.getViewTreeObserver().addOnGlobalLayoutListener(() -> publishInsets(decor.getRootWindowInsets()));
        if (Build.VERSION.SDK_INT >= 30) {
            decor.setWindowInsetsAnimationCallback(new WindowInsetsAnimation.Callback(WindowInsetsAnimation.Callback.DISPATCH_MODE_CONTINUE_ON_SUBTREE) {
                @Override public WindowInsets onProgress(WindowInsets insets, List<WindowInsetsAnimation> running) {
                    publishInsets(insets);
                    return insets;
                }
            });
        }
        decor.requestApplyInsets();
        decor.post(this::hideStatusBar);
    }

    public boolean solidCraftReady() { return true; }

    @Override public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused) hideStatusBar();
    }

    @SuppressWarnings("deprecation") // Android 9/10 predate WindowInsetsController.
    private void hideStatusBar() {
        if (Build.VERSION.SDK_INT >= 30) {
            WindowInsetsController controller = getWindow().getInsetsController();
            if (controller != null) {
                controller.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                controller.hide(WindowInsets.Type.statusBars());
            }
        } else {
            View decor = getWindow().getDecorView();
            decor.setSystemUiVisibility(decor.getSystemUiVisibility()
                | View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                | View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY);
        }
    }

    @Override public void surfaceCreated(SurfaceHolder holder) {
        super.surfaceCreated(holder);
        nativeSurface = holder;
    }

    @Override public void surfaceDestroyed(SurfaceHolder holder) {
        nativeSurface = null;
        super.surfaceDestroyed(holder);
    }

    /** Window-relative physical pixels, never display-wide keyboard or status-bar heights. */
    public String solidCraftSystemInsets() { return systemInsets; }

    @SuppressWarnings("deprecation") // API 28/29 use the legacy window-insets accessors.
    private void publishInsets(WindowInsets insets) {
        if (insets == null) return;
        int left, top, right, bottom;
        if (Build.VERSION.SDK_INT >= 30) {
            android.graphics.Insets edges = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
            left = edges.left;
            top = edges.top;
            right = edges.right;
            bottom = edges.bottom;
        } else {
            // Legacy system-window insets also include the docked IME with adjustResize.
            left = insets.getSystemWindowInsetLeft();
            top = insets.getSystemWindowInsetTop();
            right = insets.getSystemWindowInsetRight();
            bottom = insets.getSystemWindowInsetBottom();
            DisplayCutout cutout = insets.getDisplayCutout();
            if (cutout != null) {
                left = Math.max(left, cutout.getSafeInsetLeft());
                top = Math.max(top, cutout.getSafeInsetTop());
                right = Math.max(right, cutout.getSafeInsetRight());
                bottom = Math.max(bottom, cutout.getSafeInsetBottom());
            }
        }
        // NativeActivity takes this root window's surface. Android already calculates
        // overlap relative to that window frame, including an adjustResize reduction;
        // deriving IME height from display metrics would subtract the keyboard twice.
        String snapshot = "[" + Math.max(0, left) + "," + Math.max(0, top) + "," + Math.max(0, right) + "," + Math.max(0, bottom) + "]";
        if (!snapshot.equals(systemInsets)) {
            systemInsets = snapshot;
            // Changing edge-to-edge insets need not resize the native surface. Notify
            // its existing redraw callback once per change, with no idle polling.
            if (nativeSurface != null && nativeSurface.getSurface().isValid()) {
                super.surfaceRedrawNeeded(nativeSurface);
            }
        }
    }

    public void solidCraftKeyboard(boolean enabled, boolean password, boolean interrupt) {
        runOnUiThread(() -> {
            if (textInput == null || isDestroyed()) return;
            boolean changed = enabled != textEnabled || password != passwordInput;
            textEnabled = enabled;
            passwordInput = password;
            InputMethodManager manager = getSystemService(InputMethodManager.class);
            if (!enabled) {
                textInput.composition = "";
                synchronized (this) { textEvents.clear(); }
                manager.hideSoftInputFromWindow(textInput.getWindowToken(), 0);
                textInput.clearFocus();
            } else {
                textInput.requestFocus();
                if (changed || interrupt) {
                    textInput.composition = "";
                    synchronized (this) { textEvents.clear(); }
                    manager.restartInput(textInput);
                }
                manager.showSoftInput(textInput, InputMethodManager.SHOW_IMPLICIT);
            }
        });
    }

    public synchronized String solidCraftPollText() { return textEvents.pollFirst(); }

    private synchronized void textEvent(JSONObject event) {
        if (!textEnabled || textEvents.size() >= 128) return;
        textEvents.addLast(event.toString());
    }

    private void text(String kind, CharSequence content) {
        if (content == null || content.length() > 16384) return;
        try { textEvent(new JSONObject().put("kind", kind).put("text", content.toString())); }
        catch (org.json.JSONException error) { android.util.Log.e("SolidCraft", "Invalid keyboard text", error); }
    }

    private void key(String name, boolean pressed, KeyEvent event) {
        try {
            JSONObject value = new JSONObject().put("kind", "key").put("key", name).put("pressed", pressed);
            if (event != null) value.put("shift", event.isShiftPressed()).put("ctrl", event.isCtrlPressed()).put("alt", event.isAltPressed());
            textEvent(value);
        } catch (org.json.JSONException error) { android.util.Log.e("SolidCraft", "Invalid keyboard key", error); }
    }

    private final class TextInputView extends View {
        String composition = "";
        TextInputView(Context context) {
            super(context);
            setFocusable(true);
            setFocusableInTouchMode(true);
            setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        }
        @Override public boolean onCheckIsTextEditor() { return textEnabled; }
        @Override public InputConnection onCreateInputConnection(EditorInfo info) {
            info.inputType = InputType.TYPE_CLASS_TEXT | (passwordInput ? InputType.TYPE_TEXT_VARIATION_PASSWORD : InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
            info.imeOptions = EditorInfo.IME_ACTION_DONE | EditorInfo.IME_FLAG_NO_EXTRACT_UI;
            info.initialSelStart = 0;
            info.initialSelEnd = 0;
            return new BaseInputConnection(this, false) {
                @Override public boolean commitText(CharSequence content, int cursor) {
                    composition = "";
                    text("commit", content);
                    return true;
                }
                @Override public boolean setComposingText(CharSequence content, int cursor) {
                    composition = content == null ? "" : content.toString();
                    text("preedit", composition);
                    return true;
                }
                @Override public boolean finishComposingText() {
                    if (!composition.isEmpty()) text("commit", composition);
                    composition = "";
                    return true;
                }
                @Override public boolean deleteSurroundingText(int before, int after) {
                    // Preserve UTF-16 units until Rust's TextEdit can inspect the real text.
                    // This view knows preedit text only, not the full document or selection.
                    return deleteAroundSelection("delete_utf16", before, after);
                }
                @Override public boolean deleteSurroundingTextInCodePoints(int before, int after) {
                    return deleteAroundSelection("delete", before, after);
                }
                private boolean deleteAroundSelection(String kind, int before, int after) {
                    if (before < 0 || after < 0 || before > 1024 || after > 1024) return false;
                    try {
                        textEvent(new JSONObject().put("kind", kind).put("before", before).put("after", after));
                    } catch (org.json.JSONException error) {
                        android.util.Log.e("SolidCraft", "Invalid keyboard deletion", error);
                        return false;
                    }
                    return true;
                }
                @Override public boolean performEditorAction(int action) {
                    finishComposingText();
                    key("Enter", true, null);
                    key("Enter", false, null);
                    return true;
                }
                @Override public boolean sendKeyEvent(KeyEvent event) {
                    String name;
                    switch (event.getKeyCode()) {
                        case KeyEvent.KEYCODE_DEL: name = "Backspace"; break;
                        case KeyEvent.KEYCODE_FORWARD_DEL: name = "Delete"; break;
                        case KeyEvent.KEYCODE_ENTER: name = "Enter"; break;
                        case KeyEvent.KEYCODE_DPAD_LEFT: name = "ArrowLeft"; break;
                        case KeyEvent.KEYCODE_DPAD_RIGHT: name = "ArrowRight"; break;
                        case KeyEvent.KEYCODE_DPAD_UP: name = "ArrowUp"; break;
                        case KeyEvent.KEYCODE_DPAD_DOWN: name = "ArrowDown"; break;
                        case KeyEvent.KEYCODE_TAB: name = "Tab"; break;
                        case KeyEvent.KEYCODE_ESCAPE: name = "Escape"; break;
                        default:
                            int character = event.getUnicodeChar();
                            if (event.getAction() == KeyEvent.ACTION_DOWN && Character.isValidCodePoint(character) && character > 0) {
                                text("commit", new String(Character.toChars(character)));
                            }
                            return true;
                    }
                    if (event.getAction() == KeyEvent.ACTION_DOWN || event.getAction() == KeyEvent.ACTION_UP) {
                        key(name, event.getAction() == KeyEvent.ACTION_DOWN, event);
                    }
                    return true;
                }
            };
        }
    }

    /** Called on the native rendering thread; picker UI is always posted to Android's UI thread. */
    public void solidCraftRequest(long id, String json) {
        try {
            if (json == null || json.length() > 32768) throw new IOException("Invalid document request");
            Request request = new Request(id, new JSONObject(json));
            synchronized (this) {
                if (pending != null) {
                    respond(request, null, false, "Finish or cancel the open document picker first");
                    return;
                }
                pending = request;
            }
            String operation = request.data.optString("operation");
            if ("open".equals(operation)) {
                runOnUiThread(() -> open(request));
            } else if ("export".equals(operation) || "share".equals(operation)) {
                copies.execute(() -> prepare(request, "share".equals(operation)));
            } else {
                respond(request, null, false, "Unsupported Android document operation");
            }
        } catch (Exception error) {
            respond(new Request(id, new JSONObject()), null, false, message(error));
        }
    }

    public synchronized String solidCraftPoll() { return responses.pollFirst(); }

    private void open(Request request) {
        try {
            requireWorkingDirectory(new File(request.data.getString("directory")));
            Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            intent.addCategory(Intent.CATEGORY_OPENABLE);
            // CAD formats often have no registered MIME type; post-selection extension
            // checks keep the picker usable with providers that label STEP as octet-stream.
            intent.setType("*/*");
            intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            startActivityForResult(intent, OPEN_DOCUMENT);
        } catch (Exception error) { respond(request, null, false, message(error)); }
    }

    private void prepare(Request request, boolean share) {
        try {
            File source = share ? requireShareFile(new File(request.data.getString("path"))) : requireWorkingFile(new File(request.data.getString("path")));
            request.prepared = prepareTransfer(source, !share);
            runOnUiThread(() -> {
                try {
                    if (isFinishing() || isDestroyed()) throw new IOException("The document window closed");
                    if (share) {
                        Uri uri = SolidCraftFileProvider.publish(this, request.prepared);
                        Intent intent = new Intent(Intent.ACTION_SEND).setType(mime(request.prepared.getName()));
                        intent.putExtra(Intent.EXTRA_STREAM, uri);
                        intent.setClipData(ClipData.newRawUri("", uri));
                        intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                        startActivity(Intent.createChooser(intent, null));
                        // Android acknowledges presenting the share sheet, not delivery by
                        // another app. Sharing never clears SolidCraft's unsaved state.
                        respond(request, source.getAbsolutePath(), false, null);
                    } else {
                        Intent intent = new Intent(Intent.ACTION_CREATE_DOCUMENT);
                        intent.addCategory(Intent.CATEGORY_OPENABLE);
                        intent.setType(mime(request.prepared.getName()));
                        intent.putExtra(Intent.EXTRA_TITLE, request.prepared.getName());
                        intent.addFlags(Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
                        startActivityForResult(intent, CREATE_DOCUMENT);
                    }
                } catch (Exception error) { respond(request, null, false, message(error)); }
            });
        } catch (Exception error) { respond(request, null, false, message(error)); }
    }

    @Override protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != OPEN_DOCUMENT && requestCode != CREATE_DOCUMENT) return;
        final Request request;
        synchronized (this) { request = pending; }
        if (request == null) return;
        if (resultCode != RESULT_OK || data == null || data.getData() == null) {
            respond(request, null, true, null);
            return;
        }
        Uri uri = data.getData();
        if (!"content".equals(uri.getScheme())) {
            respond(request, null, false, "The document provider did not return a content URI");
            return;
        }
        copies.execute(() -> {
            if (requestCode == OPEN_DOCUMENT) importDocument(request, uri);
            else exportDocument(request, uri);
        });
    }

    private void importDocument(Request request, Uri uri) {
        File directory = null;
        try {
            File root = requireWorkingDirectory(new File(request.data.getString("directory")));
            String name = displayName(uri);
            JSONArray extensions = request.data.optJSONArray("extensions");
            if (extensions != null && extensions.length() > 0) {
                if (extensions.length() > 512) throw new IOException("Too many requested file types");
                String lower = name.toLowerCase(Locale.ROOT);
                boolean allowed = false;
                for (int i = 0; i < extensions.length(); i++) {
                    String extension = extensions.optString(i).toLowerCase(Locale.ROOT);
                    if ("*".equals(extension) || (!extension.isEmpty() && lower.endsWith("." + extension))) allowed = true;
                }
                if (!allowed) throw new IOException("The selected file is not one of the requested file types");
            }
            directory = new File(root, "Imported-" + UUID.randomUUID());
            if (!directory.mkdir()) throw new IOException("Cannot create a private import directory");
            File staging = new File(directory, ".partial");
            File target = new File(directory, name);
            try (InputStream input = getContentResolver().openInputStream(uri);
                 FileOutputStream output = new FileOutputStream(staging)) {
                if (input == null) throw new IOException("The document provider returned no file data");
                copy(input, output, MAX_BYTES);
                output.getFD().sync();
            }
            if (!staging.renameTo(target)) throw new IOException("Cannot finish importing the document");
            respond(request, target.getAbsolutePath(), false, null);
        } catch (Exception error) {
            if (directory != null) discardPrivateDirectory(directory);
            respond(request, null, false, message(error));
        }
    }

    private void exportDocument(Request request, Uri destination) {
        try {
            if (request.prepared == null) throw new IOException("The export snapshot is unavailable");
            try (InputStream input = new BufferedInputStream(new FileInputStream(request.prepared));
                 OutputStream output = getContentResolver().openOutputStream(destination, "w")) {
                if (output == null) throw new IOException("The document provider cannot write this destination");
                copy(input, output, MAX_BYTES);
                output.flush();
            }
            respond(request, request.data.getString("path"), false, null);
        } catch (Exception error) {
            // ACTION_CREATE_DOCUMENT creates a new document. Remove our incomplete output,
            // never an imported original; preserve the private snapshot for failure reporting.
            try { DocumentsContract.deleteDocument(getContentResolver(), destination); }
            catch (Exception ignored) { /* The provider may be offline or may not support deletion. */ }
            respond(request, null, false, message(error));
        }
    }

    private File prepareTransfer(File source, boolean includeCompanions) throws IOException {
        File cache = new File(getCacheDir(), "SolidCraftTransfers");
        if (!cache.isDirectory() && !cache.mkdirs()) throw new IOException("Cannot create the transfer cache");
        // Old share URIs remain readable across an Android process restart. Expire
        // only snapshots older than a day, before making a new transfer reservation.
        File[] previous = cache.listFiles();
        if (previous != null) {
            long cutoff = System.currentTimeMillis() - 24L * 60 * 60 * 1000;
            int retained = 0;
            for (File folder : previous) {
                if (folder.isDirectory() && !Files.isSymbolicLink(folder.toPath()) && folder.lastModified() < cutoff) discardPrivateDirectory(folder);
                if (folder.exists()) retained++;
            }
            if (retained >= 128) throw new IOException("The transfer cache is full; remove cached app data before exporting more files");
        }
        File destination = new File(cache, UUID.randomUUID().toString());
        if (!destination.mkdir()) throw new IOException("Cannot reserve a transfer snapshot");
        try {
            File parent = source.getParentFile();
            File[] siblings = parent == null ? null : parent.listFiles();
            // Only a freshly reserved export folder can contain companion files. Imported
            // documents and existing designs are shared as one file, never with neighbours.
            boolean bundle = includeCompanions && parent != null && parent.getName().startsWith("Saved-") && siblings != null && siblings.length > 1;
            if (bundle) {
                List<File> files = new ArrayList<>();
                collect(parent, files, 0, new int[]{0});
                File zip = new File(destination, source.getName() + ".zip");
                long remaining = MAX_BYTES;
                try (ZipOutputStream output = new ZipOutputStream(new BufferedOutputStream(new FileOutputStream(zip)))) {
                    for (File file : files) {
                        String relative = parent.toPath().relativize(file.toPath()).toString().replace(File.separatorChar, '/');
                        output.putNextEntry(new ZipEntry(relative));
                        try (InputStream input = new BufferedInputStream(new FileInputStream(file))) {
                            remaining -= copy(input, output, remaining);
                        }
                        output.closeEntry();
                    }
                }
                return zip;
            }
            File result = new File(destination, source.getName());
            try (InputStream input = new FileInputStream(source); FileOutputStream output = new FileOutputStream(result)) {
                copy(input, output, MAX_BYTES);
                output.getFD().sync();
            }
            return result;
        } catch (IOException error) {
            discardPrivateDirectory(destination);
            throw error;
        }
    }

    private void collect(File directory, List<File> files, int depth, int[] visited) throws IOException {
        if (depth > 16) throw new IOException("The export has too many nested folders");
        File[] entries = directory.listFiles();
        if (entries == null) throw new IOException("Cannot read the export folder");
        for (File file : entries) {
            if (++visited[0] > MAX_FILES) throw new IOException("The export has too many companion files or folders");
            requireWorkingFileOrDirectory(file);
            if (file.isDirectory()) collect(file, files, depth + 1, visited);
            else if (file.isFile()) {
                if (files.size() >= MAX_FILES) throw new IOException("The export has too many companion files");
                files.add(file);
            } else throw new IOException("The export contains a non-file entry");
        }
    }

    private File workingRoot() throws IOException {
        File root = new File(getFilesDir(), "SolidCraft/Documents");
        if (!root.isDirectory() && !root.mkdirs()) throw new IOException("The private document store is unavailable");
        return root.getCanonicalFile();
    }

    private File requireWorkingDirectory(File directory) throws IOException {
        if (!directory.getCanonicalFile().equals(workingRoot())) throw new IOException("Invalid private import directory");
        return directory.getCanonicalFile();
    }

    private File requireWorkingFileOrDirectory(File file) throws IOException {
        File canonical = file.getCanonicalFile();
        if (Files.isSymbolicLink(file.toPath()) || !canonical.toPath().startsWith(workingRoot().toPath())) {
            throw new IOException("Only private working copies can be transferred");
        }
        return canonical;
    }

    private File requireShareFile(File file) throws IOException {
        File canonical = file.getCanonicalFile();
        File directory = canonical.getParentFile();
        File cache = getCacheDir().getCanonicalFile();
        if (directory != null && directory.getName().startsWith("solidcraft-share-") && cache.equals(directory.getParentFile())
                && !Files.isSymbolicLink(file.toPath()) && canonical.isFile()) return canonical;
        return requireWorkingFile(file);
    }

    private File requireWorkingFile(File file) throws IOException {
        File canonical = requireWorkingFileOrDirectory(file);
        if (!canonical.isFile()) throw new IOException("The private working file is unavailable");
        return canonical;
    }

    private String displayName(Uri uri) throws IOException {
        try (Cursor cursor = getContentResolver().query(uri, new String[]{OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE}, null, null, null)) {
            if (cursor != null && cursor.moveToFirst()) {
                int sizeColumn = cursor.getColumnIndex(OpenableColumns.SIZE);
                if (sizeColumn >= 0 && !cursor.isNull(sizeColumn) && cursor.getLong(sizeColumn) > MAX_BYTES) {
                    throw new IOException("The selected file exceeds the 512 MiB import limit");
                }
                int nameColumn = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                String name = nameColumn < 0 ? null : cursor.getString(nameColumn);
                if (name != null && !name.isEmpty() && name.length() <= 240 && !name.startsWith(".")
                    && name.indexOf('/') < 0 && name.indexOf('\\') < 0 && name.indexOf(':') < 0 && name.indexOf('\0') < 0) return name;
            }
        }
        throw new IOException("The document provider returned an invalid file name");
    }

    private static long copy(InputStream input, OutputStream output, long limit) throws IOException {
        byte[] buffer = new byte[65536];
        long total = 0;
        int count;
        while ((count = input.read(buffer)) != -1) {
            if (count > limit - total) throw new IOException("The transfer exceeds the 512 MiB limit");
            output.write(buffer, 0, count);
            total += count;
        }
        return total;
    }

    static String mime(String name) {
        int dot = name.lastIndexOf('.');
        String extension = dot < 0 ? "" : name.substring(dot + 1).toLowerCase(Locale.ROOT);
        String type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension);
        return type == null ? "application/octet-stream" : type;
    }

    private synchronized void respond(Request request, String path, boolean cancelled, String error) {
        try {
            JSONObject response = new JSONObject().put("id", request.id);
            if (path != null) response.put("path", path);
            if (cancelled) response.put("cancelled", true);
            if (error != null) response.put("error", error);
            if (responses.size() >= 32) responses.removeFirst();
            responses.addLast(response.toString());
            if (pending == request) pending = null;
        } catch (org.json.JSONException impossible) {
            android.util.Log.e("SolidCraft", "Cannot report document transfer completion", impossible);
        }
    }

    private static String message(Exception error) {
        String text = error.getMessage();
        return text == null ? error.getClass().getSimpleName() : text;
    }

    private static void discardPrivateDirectory(File directory) {
        File[] children = directory.listFiles();
        if (children != null) for (File child : children) {
            if (child.isDirectory() && !Files.isSymbolicLink(child.toPath())) discardPrivateDirectory(child);
            else if (!child.delete()) android.util.Log.w("SolidCraft", "Could not remove a partial transfer file");
        }
        if (!directory.delete()) android.util.Log.w("SolidCraft", "Could not remove a partial transfer folder");
    }

    @Override protected void onDestroy() {
        copies.shutdown();
        super.onDestroy();
    }
}
