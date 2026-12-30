package ru.ovoli.bestkeyboard;

import android.graphics.Matrix;
import android.inputmethodservice.InputMethodService;
import android.view.View;
import android.view.inputmethod.CursorAnchorInfo;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;

/**
 * Системная клавиатура Android — связь панелей (`Keyboard`) с полем ввода и окно внизу экрана.
 * Android держит её, только пока нужна: панели поверх экрана живут и без неё.
 *
 * При панелях поверх экрана её окно тоже показывается, но пустое и прозрачное для касаний: так
 * Android сообщает, когда поле ввода ждёт текста (клавиатура появляется сама) и когда перестаёт.
 */
public final class BestKeyboardService extends InputMethodService {
    private Keyboard kb;

    @Override
    public void onCreate() {
        super.onCreate();
        kb = Keyboard.get(this);
        kb.attach(this);
    }

    @Override
    public void onDestroy() {
        kb.detach(this);
        super.onDestroy();
    }

    @Override
    public View onCreateInputView() {
        return kb.createInputView(this);
    }

    /**
     * Плавающий режим: окно клавиатуры на весь экран, но приложение не сжимается, а касаться
     * можно только самих панелей — остальное уходит приложению под ними.
     */
    @Override
    public void onComputeInsets(Insets out) {
        super.onComputeInsets(out);
        kb.computeInsets(out);
    }

    @Override
    public boolean onEvaluateFullscreenMode() {
        // В альбомной ориентации поле ввода остаётся своим, без полноэкранного окна Android.
        return false;
    }

    @Override
    public void onStartInput(EditorInfo info, boolean restarting) {
        super.onStartInput(info, restarting);
        kb.startInput(info, restarting);
    }

    @Override
    public void onStartInputView(EditorInfo info, boolean restarting) {
        super.onStartInputView(info, restarting);
        kb.startInputView(getWindow().getWindow());
        // Где текстовый курсор — для значка у курсора и панели под курсором (если приложение сообщает).
        InputConnection ic = getCurrentInputConnection();
        if (ic != null) ic.requestCursorUpdates(InputConnection.CURSOR_UPDATE_IMMEDIATE | InputConnection.CURSOR_UPDATE_MONITOR);
    }

    @Override
    public void onFinishInputView(boolean finishing) {
        super.onFinishInputView(finishing);
        kb.finishInputView();
    }

    /** Курсор сдвинулся или текст изменился — заглавная сама (Shift в начале предложения). */
    @Override
    public void onUpdateSelection(int oldSelStart, int oldSelEnd, int newSelStart, int newSelEnd, int candStart, int candEnd) {
        super.onUpdateSelection(oldSelStart, oldSelEnd, newSelStart, newSelEnd, candStart, candEnd);
        kb.autoShift();
    }

    @Override
    public void onUpdateCursorAnchorInfo(CursorAnchorInfo info) {
        float x = info.getInsertionMarkerHorizontal();
        if (Float.isNaN(x)) return;
        float[] pts = {x, info.getInsertionMarkerTop(), x, info.getInsertionMarkerBottom()};
        Matrix m = info.getMatrix();
        if (m != null) m.mapPoints(pts);
        kb.caret(pts[0], pts[1], pts[3]);
    }
}
