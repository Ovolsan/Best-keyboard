package ru.ovoli.bestkeyboard;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.PorterDuff;
import android.graphics.PorterDuffColorFilter;
import android.graphics.Rect;
import android.graphics.RectF;
import android.graphics.Typeface;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.util.DisplayMetrics;
import android.view.MotionEvent;
import android.view.View;
import android.view.WindowInsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * Окно одной панели. Касания и вид кнопок — общий движок на Rust (`Native`): сюда приходит список
 * рисования, а касания уходят туда. Здесь — размеры панели, таймеры и рисование списка на Canvas.
 */
public final class KeyboardView extends View {
    /** Что нужно от сервиса клавиатуры. */
    public interface Host {
        Typeface typeface(boolean bold);

        /** Шрифт значков или null. */
        Typeface iconTypeface();

        Bitmap image(String path);

        /** Какие панели показаны — через перевод строки (кнопки `panel:` этих панелей подсвечены). */
        String shown();

        /** Во сколько раз растянуть ряды панели внизу экрана. */
        float heightFactor(String panelId);

        /** Масштаб плавающей панели. */
        float panelScale(String baseId);

        /** Касание или таймер ушли в движок — выполнить команды, которые он вернул. */
        void commands(KeyboardView from, String commands);

        void menu(KeyboardView from);

        /** Первое касание панели: пора проверить, не поменялись ли файлы настроек. */
        void touched();
    }

    private final Host host;
    private final Handler handler = new Handler(Looper.getMainLooper());
    private final Map<Integer, Runnable> timers = new HashMap<>();
    private final Set<Integer> pointers = new HashSet<>();
    private final Paint fill = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint stroke = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint text = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.SUBPIXEL_TEXT_FLAG);
    private final Paint image = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.FILTER_BITMAP_FLAG);
    private final float dp;

    private Native.Panel def;
    /** Пикселей в ячейке по горизонтали и вертикали, отступ панели и половина зазора. */
    private float unitX = 1, unitY = 1, pad, halfGap;
    private int bottomInset;
    /** Плавающая панель: свой размер, своё место, перетаскивание. Иначе — внизу во всю ширину. */
    private boolean floating;
    /** Выбранная панель (её вариант для языка может называться иначе): по ней место и масштаб. */
    private String baseId = "";
    /** Где стояла панель, когда её начали тащить. */
    float dragLeft, dragTop;
    /** Угол панели на экране в последнем событии касания (для таймеров движка). */
    private float originX, originY;

    public KeyboardView(Context context, Host host) {
        super(context);
        this.host = host;
        this.dp = context.getResources().getDisplayMetrics().density;
        stroke.setStyle(Paint.Style.STROKE);
    }

    public void setPanel(Native.Panel def) {
        cancelAll();
        this.def = def;
        requestLayout();
        invalidate();
    }

    public Native.Panel panel() {
        return def;
    }

    public void setFloating(boolean floating, String baseId) {
        this.floating = floating;
        this.baseId = baseId;
        requestLayout();
        invalidate();
    }

    public boolean floating() {
        return floating;
    }

    public String baseId() {
        return baseId;
    }

    // --- Размеры ---------------------------------------------------------------------------------

    @Override
    protected void onMeasure(int widthSpec, int heightSpec) {
        int w = MeasureSpec.getSize(widthSpec);
        if (def == null || w <= 0) {
            setMeasuredDimension(w, 0);
            return;
        }
        if (floating) {
            measureFloating(w, heightSpec);
            return;
        }
        computeLayout(w);
        // Отступы окна — самые свежие: при первом показе окна клавиатуры они приходят позже мерки.
        WindowInsets in = getRootWindowInsets();
        if (in != null) bottomInset = ownNavInset(in);
        int h = (int) Math.ceil(Math.max(def.rows, 1) * unitY + 2 * pad) + bottomInset;
        setMeasuredDimension(w, h);
    }

    private void computeLayout(int w) {
        float cols = Math.max(def.cols, 1), rows = Math.max(def.rows, 1);
        float k = w / (cols * def.unit + 2 * def.padding);
        unitX = def.unit * k;
        pad = def.padding * k;
        halfGap = def.gap * k / 2;
        DisplayMetrics dm = getResources().getDisplayMetrics();
        // Ширина ячейки задана экраном; высоту ряда держим удобной для пальца, но не больше 60% экрана.
        float row = Math.max(40 * dp, Math.min(unitX, 52 * dp)) * host.heightFactor(def.id);
        float maxRow = (dm.heightPixels * 0.6f - 2 * pad) / rows;
        unitY = Math.max(16 * dp, Math.min(row, maxRow));
    }

    /**
     * Плавающая панель — как окно на Windows: ячейка `unit` точек (1/96 дюйма) при масштабе 100%,
     * квадратные клавиши. Панель шире экрана сначала вписывается в него, и `scale:` считается уже
     * от этого размера. Больше экрана не бывает.
     */
    private void measureFloating(int availW, int heightSpec) {
        float cols = Math.max(def.cols, 1), rows = Math.max(def.rows, 1);
        int availH = MeasureSpec.getMode(heightSpec) == MeasureSpec.UNSPECIFIED ? Integer.MAX_VALUE : MeasureSpec.getSize(heightSpec);
        if (!(getParent() instanceof android.view.ViewGroup)) {
            // Своё окно поверх экрана: «по содержимому» оно разрешает не больше своего нынешнего
            // размера — панель не смогла бы вырасти (scale:1.5, 2). Мерка — весь экран.
            DisplayMetrics dm = new DisplayMetrics();
            ((android.view.WindowManager) getContext().getSystemService(Context.WINDOW_SERVICE)).getDefaultDisplay().getRealMetrics(dm);
            availW = dm.widthPixels;
            availH = dm.heightPixels;
        }
        float k = dp * 160f / 96f;
        float w0 = (cols * def.unit + 2 * def.padding) * k, h0 = (rows * def.unit + 2 * def.padding) * k;
        k *= Math.min(1f, Math.min(availW / w0, availH / h0)) * host.panelScale(baseId);
        float w = (cols * def.unit + 2 * def.padding) * k, h = (rows * def.unit + 2 * def.padding) * k;
        float fit = Math.min(1f, Math.min(availW / w, availH / h));
        k *= fit;
        unitX = unitY = def.unit * k;
        pad = def.padding * k;
        halfGap = def.gap * k / 2;
        setMeasuredDimension((int) Math.ceil(w * fit), (int) Math.ceil(h * fit));
    }

    @Override
    public WindowInsets onApplyWindowInsets(WindowInsets in) {
        WindowInsets root = getRootWindowInsets();
        int b = ownNavInset(root != null ? root : in);
        if (b != bottomInset) {
            bottomInset = b;
            requestLayout();
            // Отступы приходят и посреди раскладки окна, когда его размер системе уже отдан (так бывает
            // после горизонтального экрана: сначала старые отступы без панели навигации снизу). Тогда
            // эта раскладка окно не растит, и клавиатура оставалась под кнопками навигации — нужна ещё одна.
            post(this::requestLayout);
        }
        return in;
    }

    /**
     * Сколько снизу закрывает панель навигации — за вычетом того, что уже отступили родители: на
     * Android 9 окно клавиатуры само отодвигает содержимое от неё (поле у корня окна), и полный
     * отступ окна дал бы пустую полосу её высоты под клавиатурой.
     */
    private int ownNavInset(WindowInsets in) {
        int taken = 0;
        for (View v = this; v != null; v = v.getParent() instanceof View ? (View) v.getParent() : null) {
            if (v != this) taken += v.getPaddingBottom();
            if (v.getLayoutParams() instanceof android.view.ViewGroup.MarginLayoutParams) {
                taken += ((android.view.ViewGroup.MarginLayoutParams) v.getLayoutParams()).bottomMargin;
            }
        }
        return Math.max(0, navInset(in) - taken);
    }

    /**
     * Панель, добавленная в уже показанное окно (numpad для числового поля, смена панели), отступов
     * сама не получает до следующей раскладки окна — и ложилась под кнопки навигации. Взять их сразу.
     */
    @Override
    protected void onAttachedToWindow() {
        super.onAttachedToWindow();
        WindowInsets in = getRootWindowInsets();
        if (in != null) onApplyWindowInsets(in);
        requestApplyInsets();
    }

    private static int navInset(WindowInsets in) {
        return Build.VERSION.SDK_INT >= 30 ? in.getInsets(WindowInsets.Type.navigationBars()).bottom : in.getSystemWindowInsetBottom();
    }

    /** Размер «ячейки» для шрифтов и порогов жестов. */
    private float unit() {
        return (float) Math.sqrt(unitX * unitY);
    }

    // --- Касания: всё решает движок --------------------------------------------------------------

    @Override
    public boolean onTouchEvent(MotionEvent e) {
        if (def == null) return false;
        int action = e.getActionMasked();
        // Координаты экрана: панель под пальцем может ехать (перетаскивание, своё окно поверх
        // экрана), поэтому к точкам события прибавляется, где панель была для этого события.
        float ox = e.getRawX() - e.getX(), oy = e.getRawY() - e.getY();
        originX = ox;
        originY = oy;
        switch (action) {
            case MotionEvent.ACTION_DOWN:
            case MotionEvent.ACTION_POINTER_DOWN: {
                if (action == MotionEvent.ACTION_DOWN) host.touched();
                int idx = e.getActionIndex();
                if ((e.getButtonState() & (MotionEvent.BUTTON_SECONDARY | MotionEvent.BUTTON_STYLUS_PRIMARY)) != 0) {
                    // Правая кнопка мыши или кнопка на пере — меню.
                    host.menu(this);
                    return true;
                }
                int tool = e.getToolType(idx);
                boolean finger = tool == MotionEvent.TOOL_TYPE_FINGER || tool == MotionEvent.TOOL_TYPE_UNKNOWN;
                int id = e.getPointerId(idx);
                pointers.add(id);
                send(0, id, finger, e.getX(idx) + ox, e.getY(idx) + oy, ox, oy);
                return true;
            }
            case MotionEvent.ACTION_MOVE: {
                int n = e.getPointerCount();
                for (int h = 0; h < e.getHistorySize(); h++) {
                    for (int p = 0; p < n; p++) send(1, e.getPointerId(p), false, e.getHistoricalX(p, h) + ox, e.getHistoricalY(p, h) + oy, ox, oy);
                }
                for (int p = 0; p < n; p++) send(1, e.getPointerId(p), false, e.getX(p) + ox, e.getY(p) + oy, ox, oy);
                return true;
            }
            case MotionEvent.ACTION_UP:
            case MotionEvent.ACTION_POINTER_UP: {
                int idx = e.getActionIndex();
                int id = e.getPointerId(idx);
                pointers.remove(id);
                send(2, id, false, e.getX(idx) + ox, e.getY(idx) + oy, ox, oy);
                return true;
            }
            case MotionEvent.ACTION_CANCEL:
                cancelAll();
                return true;
            default:
                return true;
        }
    }

    /** Касание (или таймер) — в движок; что он вернул — сервису. */
    private void send(int what, int id, boolean finger, float x, float y, float ox, float oy) {
        if (def == null) return;
        float[] geo = {unitX, unitY, pad, halfGap, unit(), ox, oy, 6 * dp, 2 * dp};
        String out = Native.touch(def.id, what, id, finger ? 1 : 0, x, y, geo, floating ? 1 : 0, android.os.SystemClock.uptimeMillis());
        host.commands(this, out);
    }

    /** Из команд движка: позвать его через `ms` с таймером касания `id`. */
    void schedule(int id, int ms) {
        unschedule(id);
        Runnable r = () -> {
            timers.remove(id);
            send(4, id, false, 0, 0, originX, originY);
        };
        timers.put(id, r);
        handler.postDelayed(r, ms);
    }

    void unschedule(int id) {
        Runnable r = timers.remove(id);
        if (r != null) handler.removeCallbacks(r);
    }

    public void cancelAll() {
        for (Runnable r : timers.values()) handler.removeCallbacks(r);
        timers.clear();
        // Сначала забыть касания: команды отмены могут сменить панель и снова позвать cancelAll.
        List<Integer> ids = new ArrayList<>(pointers);
        pointers.clear();
        if (def != null) {
            for (int id : ids) send(3, id, false, 0, 0, originX, originY);
        }
        invalidate();
    }

    @Override
    protected void onDetachedFromWindow() {
        super.onDetachedFromWindow();
        cancelAll();
    }

    // --- Рисование списка от движка --------------------------------------------------------------

    private enum Align { START, CENTER, END }

    private static final Align[] ALIGN = {Align.START, Align.CENTER, Align.END};

    @Override
    protected void onDraw(Canvas c) {
        if (def == null) return;
        String prims = Native.draw(def.id, host.shown(), getWidth(), getHeight(), unitX, unitY, pad, halfGap, unit(), floating ? 1 : 0);
        for (String line : prims.split("\n")) {
            if (line.isEmpty()) continue;
            String[] f = Native.fields(line);
            RectF r = new RectF(Float.parseFloat(f[1]), Float.parseFloat(f[2]), Float.parseFloat(f[3]), Float.parseFloat(f[4]));
            switch (f[0]) {
                case "R": {
                    float radius = Float.parseFloat(f[5]);
                    fill.setColor(Integer.parseInt(f[6]));
                    c.drawRoundRect(r, radius, radius, fill);
                    break;
                }
                case "S": {
                    float radius = Float.parseFloat(f[5]);
                    stroke.setColor(Integer.parseInt(f[6]));
                    stroke.setStrokeWidth(Float.parseFloat(f[7]));
                    c.drawRoundRect(r, radius, radius, stroke);
                    break;
                }
                case "E":
                    fill.setColor(Integer.parseInt(f[5]));
                    c.drawOval(r, fill);
                    break;
                case "T": {
                    boolean icon = f[12].equals("1");
                    String s = f[13];
                    Typeface face = null;
                    if (icon) {
                        int cp = s.codePointAt(0);
                        boolean privateUse = cp >= 0xE000 && cp <= 0xF8FF;
                        face = privateUse ? host.iconTypeface() : null;
                        if (privateUse && face == null) break; // шрифта значков нет — значок не рисуется
                    }
                    drawText(c, s, r, Float.parseFloat(f[5]), f[6].equals("1"), ALIGN[Integer.parseInt(f[7])], ALIGN[Integer.parseInt(f[8])],
                            Integer.parseInt(f[9]), Float.parseFloat(f[10]), Float.parseFloat(f[11]), face);
                    break;
                }
                case "I": {
                    Bitmap b = host.image(f[6]);
                    if (b == null) break;
                    float size = Math.min(r.width(), r.height());
                    float k = Math.min(size / b.getWidth(), size / b.getHeight());
                    float bw = b.getWidth() * k, bh = b.getHeight() * k;
                    RectF dst = new RectF(r.centerX() - bw / 2, r.centerY() - bh / 2, r.centerX() + bw / 2, r.centerY() + bh / 2);
                    // Одноцветный SVG окрашивается цветом подписи, как на Windows.
                    image.setColorFilter(f[6].toLowerCase().endsWith(".svg") ? new PorterDuffColorFilter(Integer.parseInt(f[5]), PorterDuff.Mode.SRC_IN) : null);
                    c.drawBitmap(b, new Rect(0, 0, b.getWidth(), b.getHeight()), dst, image);
                    break;
                }
                default:
                    break;
            }
        }
    }

    /** Надпись в прямоугольнике с выравниванием; если не влезает в maxW×maxH, шрифт уменьшается. */
    private void drawText(Canvas c, String s, RectF r, float size, boolean bold, Align h, Align v, int color,
                          float maxW, float maxH, Typeface face) {
        if (s == null || s.isEmpty() || size < 1) return;
        text.setTypeface(face != null ? face : host.typeface(bold));
        text.setTextSize(size);
        text.setColor(color);
        List<String> lines = new ArrayList<>();
        Collections.addAll(lines, s.split("\n", -1));
        // Длинная подпись с пробелами переносится по словам, как в Windows-версии.
        if (lines.size() == 1 && s.indexOf(' ') > 0 && text.measureText(s) > maxW) lines = wrap(s, maxW);
        float w = 0;
        for (String l : lines) w = Math.max(w, text.measureText(l));
        float lineH = text.getFontSpacing();
        float hh = lineH * lines.size();
        float k = Math.min(maxW / Math.max(w, 1), maxH / Math.max(hh, 1));
        if (k < 1) {
            text.setTextSize(size * k * 0.97f);
            lineH = text.getFontSpacing();
        }
        Paint.FontMetrics fm = text.getFontMetrics();
        // Высота строки без межстрочного зазора — чтобы одна строка стояла по центру кнопки.
        float block = (fm.descent - fm.ascent) + lineH * (lines.size() - 1);
        float top = v == Align.START ? r.top : v == Align.CENTER ? r.centerY() - block / 2 : r.bottom - block;
        for (int n = 0; n < lines.size(); n++) {
            String l = lines.get(n);
            float lw = text.measureText(l);
            float x = h == Align.START ? r.left : h == Align.CENTER ? r.centerX() - lw / 2 : r.right - lw;
            c.drawText(l, x, top + n * lineH - fm.ascent, text);
        }
    }

    private List<String> wrap(String s, float maxW) {
        List<String> out = new ArrayList<>();
        StringBuilder line = new StringBuilder();
        for (String word : s.split(" ")) {
            String next = line.length() == 0 ? word : line + " " + word;
            if (line.length() > 0 && text.measureText(next) > maxW) {
                out.add(line.toString());
                line = new StringBuilder(word);
            } else {
                line = new StringBuilder(next);
            }
        }
        if (line.length() > 0) out.add(line.toString());
        return out;
    }
}
