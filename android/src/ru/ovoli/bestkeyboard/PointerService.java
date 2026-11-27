package ru.ovoli.bestkeyboard;

import android.accessibilityservice.AccessibilityService;
import android.accessibilityservice.GestureDescription;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PixelFormat;
import android.os.SystemClock;
import android.util.DisplayMetrics;
import android.view.Gravity;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.WindowManager;
import android.view.accessibility.AccessibilityEvent;
import java.util.ArrayList;
import java.util.List;

/**
 * Стрелка тачпада: служба специальных возможностей рисует указатель поверх всех окон и нажимает
 * за пользователя там, куда его довели тачпадом на панели. Сами жесты тачпада разбирает общий
 * движок (`ime.rs`) и присылает команды `pointer` через клавиатуру.
 *
 * Нажатие от службы Android отменяет любым настоящим касанием экрана, а палец в это время лежит
 * на тачпаде. Поэтому стрелка едет сразу, а нажатие, прокрутка и перетаскивание выполняются, когда
 * пальцы подняты: перетаскивание — повтором пройденного пути.
 */
public final class PointerService extends AccessibilityService {
    /** Работающая служба (она в том же процессе, что и клавиатура) или null — выключена. */
    static PointerService instance;

    private WindowManager wm;
    private PointerView view;
    private float x = -1, y = -1;
    private boolean pressed;
    /** Путь стрелки с «зажатой кнопкой»: x, y, время. */
    private final List<float[]> drag = new ArrayList<>();

    @Override
    protected void onServiceConnected() {
        super.onServiceConnected();
        instance = this;
        wm = (WindowManager) getSystemService(Context.WINDOW_SERVICE);
        view = new PointerView(this);
        view.setVisibility(View.GONE);
        WindowManager.LayoutParams lp = new WindowManager.LayoutParams(
                WindowManager.LayoutParams.MATCH_PARENT, WindowManager.LayoutParams.MATCH_PARENT,
                WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
                WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE | WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE
                        | WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN | WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
                PixelFormat.TRANSLUCENT);
        lp.gravity = Gravity.TOP | Gravity.START;
        wm.addView(view, lp);
        // Плавающие панели переезжают поверх экрана — видны и без поля ввода.
        Keyboard.pointerChanged(this);
    }

    /** Окна поверх экрана создаются через окно-менеджер службы (у него её разрешение). */
    WindowManager windowManager() {
        return wm;
    }

    /** Чьи окна сменой приложения не считаются: свои, системные, клавиатуры. */
    private final java.util.Set<String> ignore = new java.util.HashSet<>();

    /** Сменилось окно — может быть, и приложение на экране (для автопоказа панелей). */
    @Override
    public void onAccessibilityEvent(AccessibilityEvent event) {
        if (event.getEventType() != AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED || event.getPackageName() == null) return;
        if (ignore.isEmpty()) {
            ignore.add(getPackageName());
            ignore.add("android");
            ignore.add("com.android.systemui");
            android.view.inputmethod.InputMethodManager imm =
                    (android.view.inputmethod.InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
            if (imm != null) {
                for (android.view.inputmethod.InputMethodInfo i : imm.getInputMethodList()) ignore.add(i.getPackageName());
            }
        }
        Keyboard.get(this).foreground(event.getPackageName().toString(), ignore);
    }

    @Override
    public void onInterrupt() {}

    @Override
    public void onDestroy() {
        handler.removeCallbacks(idle);
        instance = null;
        // Панели — обратно в окно клавиатуры (их окна убираются, пока окно-менеджер ещё живой).
        Keyboard.pointerChanged(this);
        if (view != null && wm != null) wm.removeView(view);
        view = null;
        super.onDestroy();
    }

    private final android.os.Handler handler = new android.os.Handler(android.os.Looper.getMainLooper());
    /** Стрелку не трогали несколько секунд — спрятать (как курсор мыши при наборе). */
    private final Runnable idle = () -> {
        if (!pressed && view != null) view.setVisibility(View.GONE);
    };

    private void touch() {
        handler.removeCallbacks(idle);
        handler.postDelayed(idle, 8000);
    }

    // --- Команды от клавиатуры ---------------------------------------------------------------------

    void show() {
        if (view == null) return;
        DisplayMetrics dm = screen();
        if (x < 0) {
            x = dm.widthPixels / 2f;
            y = dm.heightPixels / 2f;
        }
        clamp(dm);
        view.setVisibility(View.VISIBLE);
        view.invalidate();
        touch();
    }

    void hide() {
        pressed = false;
        drag.clear();
        if (view != null) view.setVisibility(View.GONE);
    }

    void moveBy(float dx, float dy) {
        if (view == null) return;
        x += dx;
        y += dy;
        clamp(screen());
        if (pressed) drag.add(new float[] {x, y, SystemClock.uptimeMillis()});
        view.setVisibility(View.VISIBLE);
        view.invalidate();
        touch();
    }

    /** Подержали палец — «кнопка зажата»: дальше запоминаем путь. */
    void press() {
        pressed = true;
        drag.clear();
        drag.add(new float[] {x, y, SystemClock.uptimeMillis()});
        if (view != null) view.invalidate();
    }

    /** Кнопку отпустили: долгое нажатие там, где зажали, и проход по запомненному пути. */
    void release() {
        pressed = false;
        if (view != null) view.invalidate();
        if (drag.isEmpty()) return;
        float[] first = drag.get(0);
        long hold = ViewConfiguration.getLongPressTimeout() + 150;
        List<GestureDescription.StrokeDescription> strokes = new ArrayList<>();
        boolean moved = drag.size() > 1;
        GestureDescription.StrokeDescription s = new GestureDescription.StrokeDescription(point(first[0], first[1]), 0, hold, moved);
        strokes.add(s);
        if (moved) {
            Path p = new Path();
            p.moveTo(first[0], first[1]);
            for (int i = 1; i < drag.size(); i++) p.lineTo(drag.get(i)[0], drag.get(i)[1]);
            float[] last = drag.get(drag.size() - 1);
            long d = Math.max(100, Math.min(10000, (long) (last[2] - first[2])));
            s = s.continueStroke(p, 0, d, true);
            strokes.add(s);
            // Постоять в конце: иначе отпускание на ходу — бросок (fling).
            strokes.add(s.continueStroke(point(last[0], last[1]), 0, 150, false));
        }
        drag.clear();
        run(strokes, 0);
    }

    void click() {
        tap(60);
    }

    /** Касание двумя пальцами — долгое нажатие (как правый щелчок мыши). */
    void longPress() {
        tap(ViewConfiguration.getLongPressTimeout() + 300);
    }

    /** Прокрутка двумя пальцами: провести от стрелки так же, как провели пальцы, и постоять. */
    void scroll(float dx, float dy) {
        DisplayMetrics dm = screen();
        float tx = Math.max(1, Math.min(dm.widthPixels - 2, x + dx));
        float ty = Math.max(1, Math.min(dm.heightPixels - 2, y + dy));
        Path p = new Path();
        p.moveTo(x, y);
        p.lineTo(tx, ty);
        long d = Math.max(150, (long) (Math.hypot(tx - x, ty - y) / 1.5));
        GestureDescription.StrokeDescription s = new GestureDescription.StrokeDescription(p, 0, d, true);
        List<GestureDescription.StrokeDescription> strokes = new ArrayList<>();
        strokes.add(s);
        strokes.add(s.continueStroke(point(tx, ty), 0, 150, false));
        run(strokes, 0);
    }

    // --- Нажатия -----------------------------------------------------------------------------------

    private void tap(long ms) {
        touch();
        List<GestureDescription.StrokeDescription> one = new ArrayList<>();
        one.add(new GestureDescription.StrokeDescription(point(x, y), 0, ms, false));
        run(one, 0);
    }

    /** Части одного касания по очереди: продолжение отправляется, когда закончилась предыдущая. */
    private void run(List<GestureDescription.StrokeDescription> strokes, int i) {
        if (i >= strokes.size()) return;
        GestureDescription g = new GestureDescription.Builder().addStroke(strokes.get(i)).build();
        dispatchGesture(g, new GestureResultCallback() {
            @Override
            public void onCompleted(GestureDescription gesture) {
                run(strokes, i + 1);
            }
        }, null);
    }

    private static Path point(float x, float y) {
        Path p = new Path();
        p.moveTo(x, y);
        return p;
    }

    private DisplayMetrics screen() {
        DisplayMetrics dm = new DisplayMetrics();
        wm.getDefaultDisplay().getRealMetrics(dm);
        return dm;
    }

    private void clamp(DisplayMetrics dm) {
        x = Math.max(0, Math.min(dm.widthPixels - 1, x));
        y = Math.max(0, Math.min(dm.heightPixels - 1, y));
    }

    /** Стрелка, как у мыши: белая с тёмной обводкой; с «зажатой кнопкой» — голубая. */
    private final class PointerView extends View {
        private final Paint fill = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint edge = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path arrow = new Path();
        private final int[] at = new int[2];

        PointerView(Context c) {
            super(c);
            float k = c.getResources().getDisplayMetrics().density * 1.3f;
            float[] pts = {0, 0, 0, 17, 4.2f, 13.2f, 7, 19.5f, 9.6f, 18.4f, 6.9f, 12.2f, 12.5f, 12.2f};
            arrow.moveTo(pts[0] * k, pts[1] * k);
            for (int i = 2; i < pts.length; i += 2) arrow.lineTo(pts[i] * k, pts[i + 1] * k);
            arrow.close();
            edge.setStyle(Paint.Style.STROKE);
            edge.setStrokeWidth(k * 1.2f);
            edge.setStrokeJoin(Paint.Join.ROUND);
            edge.setColor(0xFF111111);
        }

        @Override
        protected void onDraw(Canvas c) {
            // Окно может начинаться не с угла экрана: стрелка — в координатах экрана, как и нажатия.
            getLocationOnScreen(at);
            c.save();
            c.translate(x - at[0], y - at[1]);
            fill.setColor(pressed ? 0xFF4FC3F7 : 0xFFFFFFFF);
            c.drawPath(arrow, fill);
            c.drawPath(arrow, edge);
            c.restore();
        }
    }
}
