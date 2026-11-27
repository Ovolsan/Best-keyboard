package ru.ovoli.bestkeyboard;

import android.graphics.PixelFormat;
import android.graphics.PointF;
import android.util.DisplayMetrics;
import android.view.Gravity;
import android.view.View;
import android.view.WindowManager;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * Панели поверх экрана — каждая в своём окне, как на Windows: их показывает служба специальных
 * возможностей (`PointerService`), поэтому они видны и без поля ввода. Касание мимо панелей уходит
 * приложению под ними; фокус ввода окна панелей не забирают.
 */
final class PanelWindows implements Panels {
    private final WindowManager wm;
    private final PanelLayer.Places places;
    private final List<KeyboardView> shown = new ArrayList<>();
    private final Map<KeyboardView, WindowManager.LayoutParams> params = new HashMap<>();
    /** Места панелей в пикселях экрана (по выбранной панели), пока не поменялся размер экрана. */
    private final Map<String, PointF> pixels = new HashMap<>();
    private int screenW, screenH;

    PanelWindows(WindowManager wm, PanelLayer.Places places) {
        this.wm = wm;
        this.places = places;
    }

    @Override
    public List<KeyboardView> views() {
        return new ArrayList<>(shown);
    }

    @Override
    public void setViews(List<KeyboardView> list) {
        if (shown.equals(list)) {
            relayout();
            return;
        }
        // Порядок окон — порядок добавления: если он другой, окна добавляются заново.
        boolean reorder = !list.containsAll(shown) || !isPrefix(shown, list);
        for (KeyboardView v : new ArrayList<>(shown)) {
            if (reorder || !list.contains(v)) remove(v);
        }
        for (KeyboardView v : list) {
            if (!shown.contains(v)) add(v);
        }
        relayout();
    }

    /** `a` — начало `b` (новые панели только добавились сверху). */
    private static boolean isPrefix(List<KeyboardView> a, List<KeyboardView> b) {
        if (a.size() > b.size()) return false;
        for (int i = 0; i < a.size(); i++) if (a.get(i) != b.get(i)) return false;
        return true;
    }

    private void add(KeyboardView v) {
        WindowManager.LayoutParams lp = new WindowManager.LayoutParams(
                WindowManager.LayoutParams.WRAP_CONTENT, WindowManager.LayoutParams.WRAP_CONTENT,
                WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE | WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL
                        | WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN | WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
                PixelFormat.TRANSLUCENT);
        lp.gravity = Gravity.TOP | Gravity.START;
        PointF p = place(v);
        lp.x = (int) p.x;
        lp.y = (int) p.y;
        if (v.getParent() instanceof android.view.ViewGroup) ((android.view.ViewGroup) v.getParent()).removeView(v);
        params.put(v, lp);
        shown.add(v);
        wm.addView(v, lp);
        // Панель поменяла размер (масштаб, другая панель для языка) — остаться на экране.
        v.addOnLayoutChangeListener(relayoutOnResize);
    }

    private final View.OnLayoutChangeListener relayoutOnResize = (v, l, t, r, b, ol, ot, or, ob) -> {
        if (r - l == or - ol && b - t == ob - ot) return;
        // Новый размер (поворот экрана, масштаб): место — заново из запомненной доли свободного места,
        // а не прежние пиксели, посчитанные для старого размера.
        if (v instanceof KeyboardView) pixels.remove(((KeyboardView) v).baseId());
        v.post(this::relayout);
    };

    private void remove(KeyboardView v) {
        v.removeOnLayoutChangeListener(relayoutOnResize);
        shown.remove(v);
        params.remove(v);
        try {
            wm.removeViewImmediate(v);
        } catch (IllegalArgumentException ignored) {
            // окна уже нет
        }
    }

    /** Убрать все окна (служба выключена или панели снова внутри клавиатуры). */
    void clear() {
        for (KeyboardView v : new ArrayList<>(shown)) remove(v);
    }

    /** Размер панели — как она сама себя меряет в окне размером с экран. */
    private int[] size(KeyboardView v) {
        int w = v.getWidth(), h = v.getHeight();
        if (w == 0 || h == 0) {
            v.measure(View.MeasureSpec.makeMeasureSpec(screenW, View.MeasureSpec.AT_MOST),
                    View.MeasureSpec.makeMeasureSpec(screenH, View.MeasureSpec.AT_MOST));
            w = v.getMeasuredWidth();
            h = v.getMeasuredHeight();
        }
        return new int[] {w, h};
    }

    /** Где стоит панель: запомненное место в пикселях или доля свободного места из настроек. */
    private PointF place(KeyboardView v) {
        screen();
        PointF p = pixels.get(v.baseId());
        int[] wh = size(v);
        if (p == null) {
            PointF f = places.place(v.baseId());
            p = new PointF(f.x * Math.max(0, screenW - wh[0]), f.y * Math.max(0, screenH - wh[1]));
            pixels.put(v.baseId(), p);
        }
        p.x = clamp(p.x, screenW - wh[0]);
        p.y = clamp(p.y, screenH - wh[1]);
        return p;
    }

    /** Размер экрана; поменялся (поворот) — места заново из долей. */
    private void screen() {
        DisplayMetrics dm = new DisplayMetrics();
        wm.getDefaultDisplay().getRealMetrics(dm);
        if (dm.widthPixels != screenW || dm.heightPixels != screenH) {
            screenW = dm.widthPixels;
            screenH = dm.heightPixels;
            pixels.clear();
        }
    }

    @Override
    public void relayout() {
        for (KeyboardView v : shown) {
            WindowManager.LayoutParams lp = params.get(v);
            if (lp == null) continue;
            PointF p = place(v);
            if (lp.x != (int) p.x || lp.y != (int) p.y) {
                lp.x = (int) p.x;
                lp.y = (int) p.y;
                wm.updateViewLayout(v, lp);
            }
        }
    }

    @Override
    public PointF origin(KeyboardView v) {
        WindowManager.LayoutParams lp = params.get(v);
        return lp == null ? new PointF() : new PointF(lp.x, lp.y);
    }

    @Override
    public void moveTo(KeyboardView v, float x, float y) {
        WindowManager.LayoutParams lp = params.get(v);
        if (lp == null) return;
        PointF p = pixels.get(v.baseId());
        if (p == null) return;
        p.x = clamp(x, screenW - v.getWidth());
        p.y = clamp(y, screenH - v.getHeight());
        lp.x = (int) p.x;
        lp.y = (int) p.y;
        wm.updateViewLayout(v, lp);
    }

    @Override
    public void settled() {}

    @Override
    public PointF fraction(KeyboardView v) {
        PointF p = pixels.get(v.baseId());
        if (p == null) return new PointF(0.5f, 1f);
        float fw = screenW - v.getWidth(), fh = screenH - v.getHeight();
        return new PointF(fw > 0 ? p.x / fw : 0.5f, fh > 0 ? p.y / fh : 1f);
    }

    @Override
    public void placeAt(String baseId, float x, float y) {
        pixels.put(baseId, new PointF(x, y));
    }

    private static float clamp(float v, float max) {
        return Math.max(0, Math.min(v, Math.max(0, max)));
    }
}
