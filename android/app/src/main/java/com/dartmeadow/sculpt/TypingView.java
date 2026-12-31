package com.dartmeadow.sculpt;

import android.content.Context;
import android.os.Build;
import android.text.Editable;
import android.text.InputType;
import android.text.Selection;
import android.view.KeyEvent;
import android.view.View;
import android.view.WindowInsets;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.ExtractedText;
import android.view.inputmethod.ExtractedTextRequest;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;
import java.util.concurrent.LinkedBlockingQueue;

/**
 * An invisible text field that stands in for the one the app draws. The on-screen keyboard offers its
 * microphone, suggestions and corrections only to a field it can read and edit, so it edits this one, and
 * the library repeats each edit in the app's field (crates/oxy-app/src/soft_keyboard.rs).
 */
final class TypingView extends View {
    private static final int LINE = 0;
    private static final int PASSWORD = 2;

    /**
     * "T", version, start, end and text, or "E" and version, or "C" and how many
     * pixels the keyboard covers, one per line, for the library.
     */
    static final LinkedBlockingQueue<String> typed = new LinkedBlockingQueue<>();

    private final Editable text = Editable.Factory.getInstance().newEditable("");
    private final InputMethodManager keyboard;
    private boolean active;
    private int version;
    private int kind;
    private String told = "";
    private int covered;

    TypingView(Context context) {
        super(context);
        keyboard = (InputMethodManager) context.getSystemService(Context.INPUT_METHOD_SERVICE);
        setFocusable(true);
        setFocusableInTouchMode(true);
        setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
    }

    void edit(int version, String now, int start, int end, int kind, boolean show) {
        boolean restart = !active || kind != this.kind || !now.contentEquals(text);
        this.version = version;
        this.kind = kind;
        active = true;
        if (restart) {
            BaseInputConnection.removeComposingSpans(text);
            text.replace(0, text.length(), now);
        }
        Selection.setSelection(text, Math.min(start, text.length()), Math.min(end, text.length()));
        told = state();
        if (!hasFocus()) {
            requestFocus();
        }
        if (restart) {
            keyboard.restartInput(this);
        } else {
            tellKeyboard();
        }
        if (show) {
            keyboard.showSoftInput(this, 0);
        }
    }

    void end() {
        active = false;
        keyboard.hideSoftInputFromWindow(getWindowToken(), 0);
        clearFocus();
    }

    /** The window no longer shrinks for the keyboard on newer Androids: the app makes the room itself. */
    @SuppressWarnings("deprecation")
    void insets(WindowInsets insets) {
        int bottom = Build.VERSION.SDK_INT >= 30
                ? insets.getInsets(WindowInsets.Type.ime()).bottom
                : insets.getSystemWindowInsetBottom() - insets.getStableInsetBottom();
        if (bottom != covered) {
            covered = bottom;
            typed.add("C\n" + Math.max(0, bottom));
        }
    }

    @Override
    public boolean onCheckIsTextEditor() {
        return active;
    }

    @Override
    public InputConnection onCreateInputConnection(EditorInfo info) {
        if (!active) {
            return null;
        }
        info.inputType = InputType.TYPE_CLASS_TEXT;
        if (kind == PASSWORD) {
            info.inputType |= InputType.TYPE_TEXT_VARIATION_PASSWORD;
        } else {
            info.inputType |= InputType.TYPE_TEXT_FLAG_CAP_SENTENCES | InputType.TYPE_TEXT_FLAG_AUTO_CORRECT;
            if (kind != LINE) {
                info.inputType |= InputType.TYPE_TEXT_FLAG_MULTI_LINE;
            }
        }
        info.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_FULLSCREEN
                | (kind == LINE || kind == PASSWORD ? EditorInfo.IME_ACTION_DONE : EditorInfo.IME_ACTION_SEND);
        info.initialSelStart = Selection.getSelectionStart(text);
        info.initialSelEnd = Selection.getSelectionEnd(text);
        if (Build.VERSION.SDK_INT >= 30) {
            info.setInitialSurroundingText(text);
        }
        return new Connection();
    }

    private String state() {
        return Selection.getSelectionStart(text) + "\n" + Selection.getSelectionEnd(text) + "\n" + text;
    }

    private void tellKeyboard() {
        keyboard.updateSelection(this, Selection.getSelectionStart(text), Selection.getSelectionEnd(text),
                BaseInputConnection.getComposingSpanStart(text), BaseInputConnection.getComposingSpanEnd(text));
    }

    /** The keyboard changed something: tell the keyboard where that left the cursor, and the library what changed. */
    private void changed() {
        tellKeyboard();
        String now = state();
        if (active && !now.equals(told)) {
            told = now;
            typed.add("T\n" + version + "\n" + now);
        }
    }

    private void enter() {
        if (active) {
            typed.add("E\n" + version);
        }
    }

    private final class Connection extends BaseInputConnection {
        private int batches;

        Connection() {
            super(TypingView.this, true);
        }

        @Override
        public Editable getEditable() {
            return text;
        }

        @Override
        public boolean beginBatchEdit() {
            batches++;
            return true;
        }

        @Override
        public boolean endBatchEdit() {
            if (batches > 0 && --batches == 0) {
                changed();
            }
            return batches > 0;
        }

        @Override
        public boolean commitText(CharSequence what, int cursor) {
            if ("\n".contentEquals(what)) {
                finishComposingText();
                enter();
                return true;
            }
            beginBatchEdit();
            boolean ok = super.commitText(what, cursor);
            endBatchEdit();
            return ok;
        }

        @Override
        public boolean setComposingText(CharSequence what, int cursor) {
            beginBatchEdit();
            boolean ok = super.setComposingText(what, cursor);
            endBatchEdit();
            return ok;
        }

        @Override
        public boolean setComposingRegion(int start, int end) {
            beginBatchEdit();
            boolean ok = super.setComposingRegion(start, end);
            endBatchEdit();
            return ok;
        }

        @Override
        public boolean finishComposingText() {
            beginBatchEdit();
            boolean ok = super.finishComposingText();
            endBatchEdit();
            return ok;
        }

        @Override
        public boolean deleteSurroundingText(int before, int after) {
            beginBatchEdit();
            boolean ok = super.deleteSurroundingText(before, after);
            endBatchEdit();
            return ok;
        }

        @Override
        public boolean deleteSurroundingTextInCodePoints(int before, int after) {
            beginBatchEdit();
            boolean ok = super.deleteSurroundingTextInCodePoints(before, after);
            endBatchEdit();
            return ok;
        }

        @Override
        public boolean setSelection(int start, int end) {
            beginBatchEdit();
            boolean ok = super.setSelection(start, end);
            endBatchEdit();
            return ok;
        }

        @Override
        public boolean performEditorAction(int action) {
            finishComposingText();
            enter();
            return true;
        }

        @Override
        public ExtractedText getExtractedText(ExtractedTextRequest request, int flags) {
            ExtractedText all = new ExtractedText();
            all.text = text.toString();
            all.partialStartOffset = -1;
            all.partialEndOffset = -1;
            all.selectionStart = Selection.getSelectionStart(text);
            all.selectionEnd = Selection.getSelectionEnd(text);
            all.flags = kind == LINE || kind == PASSWORD ? ExtractedText.FLAG_SINGLE_LINE : 0;
            return all;
        }

        /** Keyboards send some keys as key presses. The ones that edit text edit it here. */
        @Override
        public boolean sendKeyEvent(KeyEvent event) {
            int key = event.getKeyCode();
            int typedChar = event.getUnicodeChar();
            boolean ours = key == KeyEvent.KEYCODE_DEL || key == KeyEvent.KEYCODE_FORWARD_DEL
                    || key == KeyEvent.KEYCODE_ENTER || key == KeyEvent.KEYCODE_NUMPAD_ENTER || typedChar > 0;
            if (!ours) {
                return super.sendKeyEvent(event);
            }
            if (event.getAction() != KeyEvent.ACTION_DOWN) {
                return true;
            }
            int start = Math.min(Selection.getSelectionStart(text), Selection.getSelectionEnd(text));
            int end = Math.max(Selection.getSelectionStart(text), Selection.getSelectionEnd(text));
            if (key == KeyEvent.KEYCODE_ENTER || key == KeyEvent.KEYCODE_NUMPAD_ENTER) {
                finishComposingText();
                enter();
            } else if (key == KeyEvent.KEYCODE_DEL || key == KeyEvent.KEYCODE_FORWARD_DEL) {
                if (start != end) {
                    commitText("", 1);
                } else if (key == KeyEvent.KEYCODE_DEL) {
                    deleteSurroundingTextInCodePoints(1, 0);
                } else {
                    deleteSurroundingTextInCodePoints(0, 1);
                }
            } else {
                commitText(new String(Character.toChars(typedChar)), 1);
            }
            return true;
        }
    }
}
