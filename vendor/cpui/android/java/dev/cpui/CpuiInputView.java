package dev.cpui;

import android.content.Context;
import android.text.InputType;
import android.view.View;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;

/**
 * An invisible input view: it takes focus while a CPUI text input has it, and gives the input
 * method its connection.
 */
final class CpuiInputView extends View {
    final InputMethodManager imm;
    /** A CPUI text input has focus. */
    boolean active;
    private CpuiInputConnection connection;

    CpuiInputView(Context context) {
        super(context);
        imm = context.getSystemService(InputMethodManager.class);
        setFocusable(true);
        setFocusableInTouchMode(true);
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
        info.inputType = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS;
        info.imeOptions = EditorInfo.IME_ACTION_DONE
                | EditorInfo.IME_FLAG_NO_FULLSCREEN
                | EditorInfo.IME_FLAG_NO_EXTRACT_UI;
        info.initialSelStart = 0;
        info.initialSelEnd = 0;
        connection = new CpuiInputConnection(this);
        return connection;
    }

    /**
     * Another text input took focus while typing: clears the buffer so that the input method
     * starts over.
     */
    void restart() {
        if (!active) {
            return;
        }
        if (connection != null) {
            connection.reset();
        }
        imm.restartInput(this);
    }

    /** Starts text input and shows the keyboard, or ends it and hides the keyboard. */
    void setActive(boolean on) {
        if (on) {
            if (!active) {
                active = true;
                requestFocus();
                imm.restartInput(this);
            }
            imm.showSoftInput(this, 0);
        } else if (active) {
            active = false;
            if (connection != null) {
                connection.reset();
            }
            imm.hideSoftInputFromWindow(getWindowToken(), 0);
            imm.restartInput(this);
        }
    }
}
