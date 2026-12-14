package dev.cpui;

import android.text.Editable;
import android.text.Selection;
import android.view.KeyCharacterMap;
import android.view.KeyEvent;
import android.view.inputmethod.BaseInputConnection;

/**
 * The connection of the input method: text being composed is CPUI's preedit text, and composed
 * text is committed to CPUI and cleared from the buffer. A request to delete before the caret of
 * an empty buffer becomes a backspace.
 */
final class CpuiInputConnection extends BaseInputConnection {
    private static final int COMMIT = 0;
    private static final int PREEDIT = 1;
    private static final int BACKSPACE = 2;
    private static final int ENTER = 3;
    /** The text is the name of a CPUI key, such as `left`. */
    private static final int KEY = 4;

    private final CpuiInputView view;
    private int batch;
    private String preedit = "";

    /** Hands a text input event to CPUI, which registers it when it loads. */
    private static native void textEvent(int kind, String text);

    CpuiInputConnection(CpuiInputView view) {
        super(view, true);
        this.view = view;
    }

    /** Clears the buffer and the composition without telling CPUI. */
    void reset() {
        getEditable().clear();
        preedit = "";
        batch = 0;
    }

    @Override
    public boolean beginBatchEdit() {
        batch++;
        return true;
    }

    @Override
    public boolean endBatchEdit() {
        if (batch > 0 && --batch == 0) {
            sync();
        }
        return batch > 0;
    }

    @Override
    public boolean setComposingText(CharSequence text, int newCursorPosition) {
        return changed(super.setComposingText(text, newCursorPosition));
    }

    @Override
    public boolean setComposingRegion(int start, int end) {
        return changed(super.setComposingRegion(start, end));
    }

    @Override
    public boolean commitText(CharSequence text, int newCursorPosition) {
        return changed(super.commitText(text, newCursorPosition));
    }

    @Override
    public boolean finishComposingText() {
        return changed(super.finishComposingText());
    }

    @Override
    public boolean setSelection(int start, int end) {
        return changed(super.setSelection(start, end));
    }

    @Override
    public boolean deleteSurroundingText(int beforeLength, int afterLength) {
        int missing = beforeLength - Math.max(Selection.getSelectionStart(getEditable()), 0);
        boolean done = changed(super.deleteSurroundingText(beforeLength, afterLength));
        backspace(missing);
        return done;
    }

    @Override
    public boolean deleteSurroundingTextInCodePoints(int beforeLength, int afterLength) {
        Editable text = getEditable();
        int end = Math.max(Selection.getSelectionStart(text), 0);
        int missing = beforeLength - Character.codePointCount(text, 0, end);
        boolean done = changed(super.deleteSurroundingTextInCodePoints(beforeLength, afterLength));
        backspace(missing);
        return done;
    }

    @Override
    public boolean performEditorAction(int action) {
        sync();
        send(ENTER, "");
        return true;
    }

    /**
     * A key the input method sends as a key event: Enter and Backspace as
     * {@link #performEditorAction} and {@link #deleteSurroundingText}; an editing key such as an
     * arrow, and a key with a character such as a digit, first end the composition and then go to
     * CPUI or are committed as text, as when pressed in a text field. A key that is handled is
     * consumed along with its release; the rest go on as before, among them those held with Ctrl
     * or Meta.
     */
    @Override
    public boolean sendKeyEvent(KeyEvent event) {
        int code = event.getKeyCode();
        String name = keyName(code);
        int c = event.getUnicodeChar(event.getMetaState());
        boolean command = event.isCtrlPressed() || event.isMetaPressed();
        boolean character = c != 0 && (c & KeyCharacterMap.COMBINING_ACCENT) == 0 && !command;
        boolean enter = code == KeyEvent.KEYCODE_ENTER || code == KeyEvent.KEYCODE_NUMPAD_ENTER;
        if (!enter && code != KeyEvent.KEYCODE_DEL && name == null && !character) {
            return super.sendKeyEvent(event);
        }
        if (event.getAction() != KeyEvent.ACTION_DOWN) {
            return true;
        }
        if (enter) {
            sync();
            send(ENTER, "");
        } else if (code == KeyEvent.KEYCODE_DEL) {
            deleteSurroundingText(1, 0);
        } else if (name != null) {
            finishComposingText();
            send(KEY, name);
        } else {
            finishComposingText();
            commitText(new String(Character.toChars(c)), 1);
        }
        return true;
    }

    /** The name of the CPUI key, or null for a key that does not edit. */
    private static String keyName(int code) {
        switch (code) {
            case KeyEvent.KEYCODE_DPAD_LEFT:
                return "left";
            case KeyEvent.KEYCODE_DPAD_RIGHT:
                return "right";
            case KeyEvent.KEYCODE_DPAD_UP:
                return "up";
            case KeyEvent.KEYCODE_DPAD_DOWN:
                return "down";
            case KeyEvent.KEYCODE_MOVE_HOME:
                return "home";
            case KeyEvent.KEYCODE_MOVE_END:
                return "end";
            case KeyEvent.KEYCODE_PAGE_UP:
                return "pageup";
            case KeyEvent.KEYCODE_PAGE_DOWN:
                return "pagedown";
            case KeyEvent.KEYCODE_FORWARD_DEL:
                return "delete";
            case KeyEvent.KEYCODE_TAB:
                return "tab";
            default:
                return null;
        }
    }

    @Override
    public void closeConnection() {
        super.closeConnection();
        sync();
    }

    /** Syncs the buffer unless in a batch edit, and returns `result` as it is. */
    private boolean changed(boolean result) {
        if (batch == 0) {
            sync();
        }
        return result;
    }

    /** The `count` characters missing before the caret of the buffer become backspaces. */
    private void backspace(int count) {
        for (int i = 0; i < count; i++) {
            send(BACKSPACE, "");
        }
    }

    /**
     * Commits the text outside the composing span and removes it from the buffer, gives the text
     * being composed as the preedit text, and tells the input method the new state.
     */
    private void sync() {
        Editable text = getEditable();
        int start = getComposingSpanStart(text);
        int end = getComposingSpanEnd(text);
        String composing = "";
        if (start >= 0 && end > start) {
            composing = text.subSequence(start, end).toString();
            if (start > 0) {
                send(COMMIT, text.subSequence(0, start).toString());
                text.delete(0, start);
            }
        } else if (text.length() > 0) {
            send(COMMIT, text.toString());
            text.clear();
            Selection.setSelection(text, 0);
        }
        if (!composing.equals(preedit)) {
            preedit = composing;
            send(PREEDIT, composing);
        }
        view.imm.updateSelection(
                view,
                Selection.getSelectionStart(text),
                Selection.getSelectionEnd(text),
                getComposingSpanStart(text),
                getComposingSpanEnd(text));
    }

    private void send(int kind, String text) {
        if (view.active) {
            textEvent(kind, text);
        }
    }
}
