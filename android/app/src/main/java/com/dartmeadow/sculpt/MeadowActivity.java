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
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.ImageDecoder;
import android.media.MediaMetadataRetriever;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.provider.OpenableColumns;
import android.view.ViewGroup;
import android.webkit.MimeTypeMap;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.LinkedBlockingQueue;

/**
 * The app's window, plus the few things only Java can ask Android for: the system file picker, files
 * another app opens or shares with Meadow Sculpt, pictures and clips for Claude, the clipboard and the
 * on-screen keyboard. The app itself is the Rust library.
 *
 * <p>Whatever a file came through, it is copied into the app's own storage first, so the app can always
 * read it (it can't read other apps' files directly). The library calls the public methods from its own
 * threads (crates/meadow-android). A reply is the copied files' paths, one per line; empty when the
 * person cancelled; or "!" and what went wrong.
 */
public final class MeadowActivity extends NativeActivity {
    private static final int PICK = 1;
    private static final int PICK_MEDIA = 2;
    private static final int SAVE = 3;

    /** The longest side of a picture for Claude, and of each still of a clip (which come by the dozen). */
    private static final int PICTURE_EDGE = 1568;
    private static final int STILL_EDGE = 1024;
    private static final int MOST_STILLS = 16;

    // Static: Android can rebuild the activity while the file picker is in front.
    private static final LinkedBlockingQueue<String> opened = new LinkedBlockingQueue<>();
    private static volatile LinkedBlockingQueue<String> picking;
    private static volatile LinkedBlockingQueue<String> pickingMedia;
    private static volatile LinkedBlockingQueue<Uri> saving;

    private TypingView typing;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        typing = new TypingView(this);
        addContentView(typing, new ViewGroup.LayoutParams(1, 1));
        getWindow().getDecorView().setOnApplyWindowInsetsListener((view, insets) -> {
            typing.insets(insets);
            return view.onApplyWindowInsets(insets);
        });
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
        if (request == PICK_MEDIA) {
            LinkedBlockingQueue<String> reply = pickingMedia;
            List<Uri> media = picked(result, data);
            if (reply != null) {
                new Thread(() -> reply.add(prepare(media))).start();
            }
            return;
        }
        if (request == SAVE) {
            LinkedBlockingQueue<Uri> reply = saving;
            List<Uri> place = picked(result, data);
            if (reply != null) {
                reply.add(place.isEmpty() ? Uri.EMPTY : place.get(0));
            }
            return;
        }
        if (request != PICK) {
            return;
        }
        List<Uri> uris = picked(result, data);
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

    /**
     * Asks with Android's save window where to put a copy of this file, and waits until it is there. Not for
     * the main thread. The reply is "saved", nothing when cancelled, or "!" and what went wrong.
     */
    public String saveCopy(String path) throws InterruptedException {
        File file = new File(path);
        LinkedBlockingQueue<Uri> reply = new LinkedBlockingQueue<>();
        saving = reply;
        runOnUiThread(() -> {
            // A type Android has a name of its own for would get a second ending on the file's name.
            Intent intent = new Intent(Intent.ACTION_CREATE_DOCUMENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    .setType("application/octet-stream")
                    .putExtra(Intent.EXTRA_TITLE, file.getName());
            try {
                startActivityForResult(intent, SAVE);
            } catch (ActivityNotFoundException e) {
                reply.add(Uri.parse("none:"));
            }
        });
        Uri place;
        try {
            place = reply.take();
        } finally {
            if (saving == reply) {
                saving = null;
            }
        }
        if (Uri.EMPTY.equals(place)) {
            return "";
        }
        if (!ContentResolver.SCHEME_CONTENT.equals(place.getScheme())) {
            return "!This device has no save window";
        }
        try (InputStream in = new FileInputStream(file);
                OutputStream out = getContentResolver().openOutputStream(place, "w")) {
            if (out == null) {
                return "!That place didn't take the file";
            }
            byte[] buffer = new byte[1 << 16];
            for (int n; (n = in.read(buffer)) > 0; ) {
                out.write(buffer, 0, n);
            }
        } catch (IOException | RuntimeException e) {
            return "!" + (e.getMessage() == null ? "That place didn't take the file" : e.getMessage());
        }
        return "saved";
    }

    private static List<Uri> picked(int result, Intent data) {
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
        return uris;
    }

    /**
     * Shows Android's picker for pictures and clips and waits. Not for the main thread. The reply has a
     * line per item, "item", its name, its length in milliseconds (-1 for a picture), its address and
     * what went wrong, tab-separated, each followed by a line per picture: "still", its time, its path.
     */
    public String pickMedia() throws InterruptedException {
        LinkedBlockingQueue<String> reply = new LinkedBlockingQueue<>();
        pickingMedia = reply;
        runOnUiThread(() -> {
            Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    .setType("*/*")
                    .putExtra(Intent.EXTRA_MIME_TYPES, new String[] {"image/*", "video/*"})
                    .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
            try {
                startActivityForResult(intent, PICK_MEDIA);
            } catch (ActivityNotFoundException e) {
                reply.add("!This device has no file picker");
            }
        });
        try {
            return reply.take();
        } finally {
            if (pickingMedia == reply) {
                pickingMedia = null;
            }
        }
    }

    /** Claude reads JPEG pictures of a modest size, whatever the camera made. */
    private String prepare(List<Uri> uris) {
        File dir = new File(getCacheDir(), "ForClaude/" + System.currentTimeMillis());
        if (!dir.mkdirs() && !dir.isDirectory()) {
            return "!There is no room to prepare the pictures";
        }
        StringBuilder out = new StringBuilder();
        int n = 0;
        for (Uri uri : uris) {
            String type = getContentResolver().getType(uri);
            boolean clip = type != null && type.startsWith("video/");
            long length = -1;
            String problem = "";
            StringBuilder stills = new StringBuilder();
            try {
                if (clip) {
                    MediaMetadataRetriever video = new MediaMetadataRetriever();
                    try {
                        video.setDataSource(this, uri);
                        String ms = video.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION);
                        length = ms == null ? 0 : Long.parseLong(ms);
                        // About one a second, from a few for a short clip to a fixed most for a long one.
                        int count = (int) Math.min(MOST_STILLS, Math.max(4, length / 1000));
                        for (int i = 0; i < count; i++) {
                            long at = length * (2 * i + 1) / (2 * count);
                            Bitmap still = video.getFrameAtTime(at * 1000, MediaMetadataRetriever.OPTION_CLOSEST);
                            if (still != null) {
                                File file = new File(dir, n++ + ".jpg");
                                write(still, STILL_EDGE, 82, file);
                                stills.append("still\t").append(at).append('\t').append(file.getPath()).append('\n');
                            }
                        }
                    } finally {
                        video.release();
                    }
                } else {
                    File file = new File(dir, n++ + ".jpg");
                    write(picture(uri), PICTURE_EDGE, 90, file);
                    stills.append("still\t0\t").append(file.getPath()).append('\n');
                }
            } catch (IOException | RuntimeException e) {
                String why = e.getMessage();
                problem = clip ? "its pictures could not be read" : "it could not be read as a picture";
                problem += why == null ? "" : " (" + why.replaceAll("\\p{Cntrl}", " ") + ")";
            }
            out.append("item\t").append(nameOf(uri)).append('\t').append(length).append('\t').append(uri)
                    .append('\t').append(problem).append('\n').append(stills);
        }
        return out.toString();
    }

    private Bitmap picture(Uri uri) throws IOException {
        if (Build.VERSION.SDK_INT >= 28) {
            // Also reads HEIC, and turns a photo the way it was taken.
            ImageDecoder.Source source = ImageDecoder.createSource(getContentResolver(), uri);
            return ImageDecoder.decodeBitmap(source, (decoder, info, s) -> {
                decoder.setAllocator(ImageDecoder.ALLOCATOR_SOFTWARE);
                int most = Math.max(info.getSize().getWidth(), info.getSize().getHeight());
                decoder.setTargetSampleSize(Math.max(1, most / PICTURE_EDGE));
            });
        }
        try (InputStream in = getContentResolver().openInputStream(uri)) {
            Bitmap picture = in == null ? null : BitmapFactory.decodeStream(in);
            if (picture == null) {
                throw new IOException("unknown kind of picture");
            }
            return picture;
        }
    }

    private static void write(Bitmap picture, int edge, int quality, File file) throws IOException {
        int w = picture.getWidth();
        int h = picture.getHeight();
        float scale = Math.min(1f, (float) edge / Math.max(w, h));
        Bitmap small = Bitmap.createBitmap(
                Math.max(1, Math.round(w * scale)), Math.max(1, Math.round(h * scale)), Bitmap.Config.ARGB_8888);
        // JPEG has no transparency: see-through parts turn white, not black.
        android.graphics.Canvas canvas = new android.graphics.Canvas(small);
        canvas.drawColor(android.graphics.Color.WHITE);
        canvas.drawBitmap(picture, null, new android.graphics.Rect(0, 0, small.getWidth(), small.getHeight()),
                new android.graphics.Paint(android.graphics.Paint.FILTER_BITMAP_FLAG));
        picture.recycle();
        try (OutputStream out = new FileOutputStream(file)) {
            small.compress(Bitmap.CompressFormat.JPEG, quality, out);
        }
        small.recycle();
    }

    /** Opens the Claude app (or a list of apps, without it) with the picture or clip at this address. */
    public void sendToClaudeApp(String address) {
        Uri uri = Uri.parse(address);
        String type = getContentResolver().getType(uri);
        Intent send = new Intent(Intent.ACTION_SEND)
                .setType(type == null ? "image/*" : type)
                .putExtra(Intent.EXTRA_STREAM, uri)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        send.setClipData(ClipData.newRawUri("", uri));
        runOnUiThread(() -> {
            try {
                startActivity(new Intent(send).setPackage("com.anthropic.claude"));
            } catch (ActivityNotFoundException | SecurityException e) {
                startActivity(Intent.createChooser(send, null));
            }
        });
    }

    /** The text field being typed in: see TypingView. */
    public void editText(int version, String text, int start, int end, int kind, boolean show) {
        runOnUiThread(() -> typing.edit(version, text, start, end, kind, show));
    }

    /** No text field is being typed in. */
    public void endText() {
        runOnUiThread(() -> typing.end());
    }

    /** Waits for what the keyboard does next. */
    public String nextTyped() throws InterruptedException {
        return TypingView.typed.take();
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
