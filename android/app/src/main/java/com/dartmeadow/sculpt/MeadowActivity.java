package com.dartmeadow.sculpt;

import android.app.Activity;
import android.app.NativeActivity;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.provider.OpenableColumns;
import android.webkit.MimeTypeMap;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.LinkedBlockingQueue;

/**
 * The app's window, plus the few things only Java can ask Android for: the system file picker, files
 * another app opens or shares with Meadow Sculpt, and the clipboard. The app itself is the Rust library.
 *
 * <p>Whatever a file came through, it is copied into the app's own storage first, so the app can always
 * read it (it can't read other apps' files directly). The library calls the public methods from its own
 * threads (crates/meadow-android). A reply is the copied files' paths, one per line; empty when the
 * person cancelled; or "!" and what went wrong.
 */
public final class MeadowActivity extends NativeActivity {
    private static final int PICK = 1;

    // Static: Android can rebuild the activity while the file picker is in front.
    private static final LinkedBlockingQueue<String> opened = new LinkedBlockingQueue<>();
    private static volatile LinkedBlockingQueue<String> picking;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        if (state == null) {
            receive(getIntent());
        }
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        receive(intent);
    }

    /** Files another app opened with, or shared to, Meadow Sculpt. */
    private void receive(Intent intent) {
        if (intent == null || (intent.getFlags() & Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0) {
            return;
        }
        List<Uri> uris = new ArrayList<>();
        String action = intent.getAction();
        if (Intent.ACTION_VIEW.equals(action)) {
            uris.add(intent.getData());
        } else if (Intent.ACTION_SEND.equals(action)) {
            Uri uri = intent.getParcelableExtra(Intent.EXTRA_STREAM);
            uris.add(uri);
        } else if (Intent.ACTION_SEND_MULTIPLE.equals(action)) {
            List<Uri> many = intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
            if (many != null) {
                uris.addAll(many);
            }
        }
        // Only files another app hands over through Android, never a bare path.
        uris.removeIf(uri -> uri == null || !ContentResolver.SCHEME_CONTENT.equals(uri.getScheme()));
        if (!uris.isEmpty()) {
            new Thread(() -> opened.add(copyIn(uris))).start();
        }
    }

    /** Waits for the next files another app opens with, or shares to, this one. */
    public String nextOpened() throws InterruptedException {
        return opened.take();
    }

    /** Shows Android's file picker and waits for the answer. Not for the main thread. */
    public String pickFiles(boolean many) throws InterruptedException {
        LinkedBlockingQueue<String> reply = new LinkedBlockingQueue<>();
        picking = reply;
        runOnUiThread(() -> {
            // Sculpting files have no agreed type names, so every file is offered and the app checks the pick.
            Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    .setType("*/*")
                    .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, many);
            try {
                startActivityForResult(intent, PICK);
            } catch (ActivityNotFoundException e) {
                reply.add("!This device has no file picker");
            }
        });
        try {
            return reply.take();
        } finally {
            if (picking == reply) {
                picking = null;
            }
        }
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != PICK) {
            return;
        }
        List<Uri> uris = new ArrayList<>();
        if (result == Activity.RESULT_OK && data != null) {
            ClipData clip = data.getClipData();
            for (int i = 0; clip != null && i < clip.getItemCount(); i++) {
                uris.add(clip.getItemAt(i).getUri());
            }
            if (uris.isEmpty() && data.getData() != null) {
                uris.add(data.getData());
            }
        }
        LinkedBlockingQueue<String> reply = picking;
        if (uris.isEmpty()) {
            if (reply != null) {
                reply.add("");
            }
            return;
        }
        // Nobody is waiting when Android restarted the app behind the picker: open the files then.
        LinkedBlockingQueue<String> to = reply != null ? reply : opened;
        new Thread(() -> to.add(copyIn(uris))).start();
    }

    public String clipboardText() {
        ClipData clip = clipboard().getPrimaryClip();
        if (clip == null || clip.getItemCount() == 0) {
            return "";
        }
        CharSequence text = clip.getItemAt(0).coerceToText(this);
        return text == null ? "" : text.toString();
    }

    public void setClipboardText(String text) {
        clipboard().setPrimaryClip(ClipData.newPlainText("Meadow Sculpt", text));
    }

    private ClipboardManager clipboard() {
        return (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
    }

    /** Copies the files into one new folder in the app's own storage. */
    private String copyIn(List<Uri> uris) {
        File dir = new File(getFilesDir(), "Opened/" + System.currentTimeMillis());
        if (!dir.mkdirs() && !dir.isDirectory()) {
            return "!There is no room to copy the file in";
        }
        StringBuilder paths = new StringBuilder();
        for (Uri uri : uris) {
            String name = nameOf(uri);
            File file = new File(dir, name);
            for (int n = 2; file.exists(); n++) {
                file = new File(dir, n + " " + name);
            }
            try (InputStream in = getContentResolver().openInputStream(uri);
                    OutputStream out = new FileOutputStream(file)) {
                if (in == null) {
                    throw new IOException("the app it is in did not hand it over");
                }
                byte[] buffer = new byte[1 << 16];
                for (int n; (n = in.read(buffer)) > 0; ) {
                    out.write(buffer, 0, n);
                }
            } catch (SecurityException e) {
                file.delete();
                return "!The app that has this file didn't let Meadow Sculpt read it. In Meadow Sculpt, use Open or"
                        + " Import, then Browse this device.";
            } catch (IOException | RuntimeException e) {
                file.delete();
                return "!Couldn't read " + name + ": " + e.getMessage();
            }
            paths.append(paths.length() == 0 ? "" : "\n").append(file.getPath());
        }
        return paths.toString();
    }

    /** The file's name as the person sees it, safe to use as a file name here. */
    private String nameOf(Uri uri) {
        String name = null;
        String[] column = {OpenableColumns.DISPLAY_NAME};
        try (Cursor c = getContentResolver().query(uri, column, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                name = c.getString(0);
            }
        } catch (RuntimeException e) {
            // The provider doesn't say. The address's last part will do.
        }
        if (name == null || name.isEmpty()) {
            name = uri.getLastPathSegment();
        }
        name = name == null ? "file" : name.replaceAll("[/\\\\:*?\"<>|\\p{Cntrl}]", "_");
        if (name.startsWith(".")) {
            name = "_" + name;
        }
        if (name.length() > 120) {
            name = name.substring(name.length() - 120);
        }
        if (name.indexOf('.') < 0) {
            String ext = MimeTypeMap.getSingleton().getExtensionFromMimeType(getContentResolver().getType(uri));
            name = ext == null ? name : name + "." + ext;
        }
        return name;
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        // The library's event loop can start only once in a process, so a later start needs a new one.
        System.exit(0);
    }
}
