package ru.ovoli.bestkeyboard;

import android.content.Context;
import android.graphics.PointF;
import android.graphics.Rect;
import android.graphics.Region;
import android.view.View;
import android.view.ViewGroup;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * Окно клавиатуры. Внизу во всю ширину — одна панель. Плавающий режим — окно на весь экран,
 * прозрачное, панели стоят каждая на своём месте; касаться можно только их, остальное — приложению.
 */
final class PanelLayer extends ViewGroup implements Panels {
    /** Где стоят плавающие панели: доля свободного места по x и y (переживает поворот экрана). */
    interface Places {
        PointF place(String baseId);
    }

    private final Places places;
    private boolean floating;
    /** Место панели в пикселях, пока её тащат или после того, как поставили. */
    private final Map<String, PointF> pixels = new HashMap<>();

    PanelLayer(Context c, Places places) {
        super(c);
        this.places = places;
    }

    void setFloating(boolean f) {
        if (floating == f) return;
        floating = f;
        pixels.clear();
        requestLayout();
    }

    boolean floating() {
        return floating;
    }

    @Override
    public List<KeyboardView> views() {
        List<KeyboardView> out = new ArrayList<>();
        for (int i = 0; i < getChildCount(); i++) out.add((KeyboardView) getChildAt(i));
        return out;
    }

    @Override
    public void setViews(List<KeyboardView> list) {
        if (views().equals(list)) return;
        removeAllViews();
        for (KeyboardView v : list) {
            if (v.getParent() instanceof ViewGroup) ((ViewGroup) v.getParent()).removeView(v);
            addView(v);
        }
    }

    @Override
    public PointF origin(KeyboardView v) {
        return new PointF(v.getLeft(), v.getTop());
    }

    @Override
    public void relayout() {
        requestLayout();
    }

    /** Поставить панель левым верхним углом в точку (пока её тащат). */
    @Override
    public void moveTo(KeyboardView child, float x, float y) {
        PointF p = pixels.get(id(child));
        if (p == null) return;
        p.x = clamp(x, getWidth() - child.getWidth());
        p.y = clamp(y, getHeight() - child.getHeight());
        // Только эта панель: перекладывать всё окно на каждый шаг пальца — рывки.
        // Касаемую область система спросит заново, когда панель отпустят (settled).
        child.layout((int) p.x, (int) p.y, (int) p.x + child.getWidth(), (int) p.y + child.getHeight());
    }

    /** Панель поставили — обновить касаемую область окна. */
    @Override
    public void settled() {
        requestLayout();
    }

    /** Место панели долями свободного места — его и запоминаем. */
    @Override
    public PointF fraction(KeyboardView child) {
        PointF p = pixels.get(id(child));
        if (p == null) return new PointF(0.5f, 1f);
        float fw = getWidth() - child.getWidth(), fh = getHeight() - child.getHeight();
        return new PointF(fw > 0 ? p.x / fw : 0.5f, fh > 0 ? p.y / fh : 1f);
    }

    /** Поставить панель левым верхним углом в точку (для `switch:` — на место прежней). */
    @Override
    public void placeAt(String baseId, float x, float y) {
        pixels.put(baseId, new PointF(x, y));
        requestLayout();
    }

    private static String id(View v) {
        return v instanceof KeyboardView ? ((KeyboardView) v).baseId() : "";
    }

    private static float clamp(float v, float max) {
        return Math.max(0, Math.min(v, Math.max(0, max)));
    }

    @Override
    protected void onMeasure(int widthSpec, int heightSpec) {
        int w = MeasureSpec.getSize(widthSpec);
        if (!floating) {
            int h = 0;
            for (int i = 0; i < getChildCount(); i++) {
                View c = getChildAt(i);
                c.measure(MeasureSpec.makeMeasureSpec(w, MeasureSpec.EXACTLY), MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED));
                h = Math.max(h, c.getMeasuredHeight());
            }
            setMeasuredDimension(w, h);
            return;
        }
        // Плавающий режим — во всю высоту, какую даёт система.
        int h = MeasureSpec.getMode(heightSpec) == MeasureSpec.UNSPECIFIED
                ? getResources().getDisplayMetrics().heightPixels : MeasureSpec.getSize(heightSpec);
        for (int i = 0; i < getChildCount(); i++) {
            getChildAt(i).measure(MeasureSpec.makeMeasureSpec(w, MeasureSpec.AT_MOST), MeasureSpec.makeMeasureSpec(h, MeasureSpec.AT_MOST));
        }
        setMeasuredDimension(w, h);
    }

    @Override
    protected void onLayout(boolean changed, int l, int t, int r, int b) {
        int w = r - l, h = b - t;
        for (int i = 0; i < getChildCount(); i++) {
            View c = getChildAt(i);
            int cw = c.getMeasuredWidth(), ch = c.getMeasuredHeight();
            if (!floating) {
                c.layout(0, 0, cw, ch);
                continue;
            }
            String id = id(c);
            PointF p = pixels.get(id);
            if (p == null) {
                PointF f = places.place(id);
                p = new PointF(f.x * Math.max(0, w - cw), f.y * Math.max(0, h - ch));
                pixels.put(id, p);
            }
            p.x = clamp(p.x, w - cw);
            p.y = clamp(p.y, h - ch);
            c.layout((int) p.x, (int) p.y, (int) p.x + cw, (int) p.y + ch);
        }
    }

    /** Где можно касаться: прямоугольники панелей в координатах окна. */
    void touchable(Region out) {
        out.setEmpty();
        int[] at = new int[2];
        getLocationInWindow(at);
        for (int i = 0; i < getChildCount(); i++) {
            View c = getChildAt(i);
            if (c.getVisibility() != VISIBLE) continue;
            out.op(new Rect(at[0] + c.getLeft(), at[1] + c.getTop(), at[0] + c.getRight(), at[1] + c.getBottom()), Region.Op.UNION);
        }
    }
}
