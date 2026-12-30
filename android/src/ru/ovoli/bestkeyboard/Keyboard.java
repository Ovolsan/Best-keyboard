package ru.ovoli.bestkeyboard;

import android.app.AlertDialog;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.PointF;
import android.graphics.Typeface;
import android.inputmethodservice.InputMethodService;
import android.media.AudioManager;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.text.InputType;
import android.view.ContextThemeWrapper;
import android.view.KeyCharacterMap;
import android.view.KeyEvent;
import android.view.View;
import android.view.Window;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;
import android.widget.Toast;
import java.io.File;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Deque;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import ru.ovoli.bestkeyboard.Native.Panel;

/**
 * Панели Best keyboard на Android — одни на всё приложение. Кнопки, жесты, модификаторы и раскладки —
 * общий движок на Rust (`Native`), он же решает, что делать; здесь — окна панелей и команды, которые
 * умеет только Android: напечатать в поле, нажать клавишу, показать панель, громкость, вибрация.
 *
 * Живут независимо от системной клавиатуры: Android запускает её только для поля ввода, а панели
 * поверх экрана (служба стрелки, `PointerService`) видны всегда. Клавиатура (`BestKeyboardService`),
 * пока она есть, даёт связь с полем ввода и своё окно — для панелей без службы.
 */
final class Keyboard implements KeyboardView.Host {
    private static Keyboard shared;

    /** Панели приложения (создаются при первом обращении — клавиатурой или службой стрелки). */
    static Keyboard get(Context c) {
        if (shared == null) shared = new Keyboard(c.getApplicationContext());
        return shared;
    }

    private final Context ctx;
    /** Системная клавиатура, пока Android её держит (поле ввода, окно внизу), или null. */
    private BestKeyboardService ime;

    private final Handler handler = new Handler(Looper.getMainLooper());
    /** Панели поверх экрана (плавающий режим со службой специальных возможностей). */
    private PanelWindows windows;
    /** Окно клавиатуры сейчас спрятано, потому что панели — поверх экрана. */
    private boolean overlayShown;
    private final Deque<String> history = new ArrayDeque<>();

    private SharedPreferences prefs;
    private File dir;
    private final Map<String, Panel> panels = new LinkedHashMap<>();
    private Native.Conf conf = new Native.Conf();
    private String fingerprint = "";
    private String shownErrors = "";
    private PanelLayer layer;
    /** Внизу во всю ширину: панель, которую выбрали (для раскладки может показываться своя — из lang_panels). */
    private String base = "";
    /** Плавающие панели по порядку (последняя — сверху). */
    private final List<String> floats = new ArrayList<>();
    private List<String> langs = new ArrayList<>();
    private String lang = "EN";
    private Looks looks;

    private Keyboard(Context c) {
        ctx = c;
        prefs = Storage.prefs(ctx);
        dir = Storage.configDir(ctx);
        Storage.ensureDefaults(ctx, dir);
        Storage.migrate(prefs, dir);
        for (String id : prefs.getString(Storage.FLOATS, "").split("\n")) if (!id.isEmpty()) floats.add(id);
        reload();
    }

    /** Системная клавиатура появилась. */
    void attach(BestKeyboardService s) {
        ime = s;
        handler.post(this::show);
    }

    /** Системную клавиатуру Android остановил: её окна больше нет. */
    void detach(BestKeyboardService s) {
        if (ime != s) return;
        if (layer != null) layer.setViews(new ArrayList<>());
        layer = null;
        ime = null;
    }

    /** Служба стрелки включилась или выключилась: панели — поверх экрана или в окне клавиатуры. */
    static void pointerChanged(Context c) {
        Keyboard k = get(c);
        if (k.windows != null) k.windows.clear();
        k.windows = null;
        k.show();
    }

    /** Показать панели, какие должны быть. */
    private void show() {
        if (floats.isEmpty()) firstFloats();
        ensurePinned();
        // Клавиатура появляется с полем ввода — без поля её нет.
        if (overlay() && conf.onFocus && !typing) dropKeyboards();
        sync();
    }

    /** Клавиатуры для поля ввода: первая панель и «Цифры». */
    private java.util.Set<String> keyboards() {
        java.util.Set<String> ids = new java.util.HashSet<>();
        ids.add(baseOf(startPanel()));
        if (panels.containsKey("numpad")) ids.add("numpad");
        return ids;
    }

    /** Убрать клавиатуры из показанных (поле ввода больше не ждёт текста). */
    private void dropKeyboards() {
        java.util.Set<String> ids = keyboards();
        ids.addAll(typingShown);
        typingShown.clear();
        if (floats.removeAll(ids)) saveFloats();
    }

    /**
     * Пора перечитать настройки: поменялись файлы или сама папка (дали доступ к «Apps data» —
     * настройки переехали туда).
     */
    private boolean stale() {
        File d = Storage.configDir(ctx);
        if (!d.equals(dir)) {
            dir = d;
            Storage.ensureDefaults(ctx, dir);
            return true;
        }
        return !Storage.fingerprint(dir).equals(fingerprint);
    }

    /** Перечитывает файлы настроек, шрифты и языки. */
    private void reload() {
        fingerprint = Storage.fingerprint(dir);
        String want = prefs.getString(Storage.LANG, "");
        String errors = Native.load(dir.getPath(), want);
        List<Panel> list = Native.parsePanels(Native.panels());
        if (list.isEmpty()) {
            // В папке настроек не осталось ни одной рабочей панели — встроенные.
            File d = Storage.builtinDefaults(ctx);
            if (d != null) {
                Native.load(d.getPath(), want);
                list = Native.parsePanels(Native.panels());
            }
        }
        panels.clear();
        for (Panel p : list) panels.put(p.id, p);
        conf = Native.parseSettings(Native.settings());
        langs = conf.langs;
        lang = conf.lang;
        looks = new Looks(ctx, dir, conf.font);
        if (!panels.containsKey(base)) base = startPanel();
        if (!errors.isEmpty() && !errors.equals(shownErrors)) {
            Toast.makeText(ctx, "Best keyboard — ошибка в настройках:\n" + errors.split("\n")[0], Toast.LENGTH_LONG).show();
        }
        shownErrors = errors;
    }

    private String startPanel() {
        for (String id : new String[] {conf.startPanel, conf.start, "keyboard"}) {
            if (id != null && panels.containsKey(id)) return id;
        }
        for (Panel p : panels.values()) if (p.lang == null) return p.id;
        return panels.isEmpty() ? "" : panels.keySet().iterator().next();
    }

    // --- Жизненный цикл клавиатуры ---------------------------------------------------------------

    /** Окно системной клавиатуры (панель внизу или плавающие без службы стрелки). */
    View createInputView(Context c) {
        if (layer != null) layer.setViews(new ArrayList<>());
        layer = new PanelLayer(c, this::place);
        sync();
        return layer;
    }

    /**
     * Плавающий режим: окно клавиатуры на весь экран, но приложение не сжимается, а касаться
     * можно только самих панелей — остальное уходит приложению под ними.
     */
    void computeInsets(InputMethodService.Insets out) {
        if (layer == null || !layer.floating() || !layer.isShown() || layer.getHeight() == 0) return;
        int[] at = new int[2];
        layer.getLocationInWindow(at);
        int bottom = at[1] + layer.getHeight();
        out.contentTopInsets = bottom;
        out.visibleTopInsets = bottom;
        out.touchableInsets = InputMethodService.Insets.TOUCHABLE_INSETS_REGION;
        layer.touchable(out.touchableRegion);
    }

    /** Новое поле ввода (и когда окно клавиатуры не показывается — панели поверх экрана). */
    void startInput(EditorInfo info, boolean restarting) {
        if (stale()) reload();
        if (!restarting) {
            Native.reset();
            history.clear();
            int cls = info.inputType & InputType.TYPE_MASK_CLASS;
            boolean numeric = cls == InputType.TYPE_CLASS_NUMBER || cls == InputType.TYPE_CLASS_PHONE
                    || cls == InputType.TYPE_CLASS_DATETIME;
            if (numeric && conf.numpad && panels.containsKey("numpad")) {
                base = "numpad";
            } else {
                base = startPanel();
            }
        }
        // Плавающие панели остаются, какие были; пропавших из настроек — убрать.
        floats.removeIf(id -> !panels.containsKey(id));
        if (floats.isEmpty()) firstFloats();
        ensurePinned();
        sync();
        autoShift();
    }

    /**
     * Заглавная сама (если включена в настройках): Shift на одно нажатие в начале поля, новой строки и
     * после «. », «? », «! ». Текст перед курсором берётся у поля; в адресах, почте и паролях — нет.
     */
    void autoShift() {
        InputConnection ic = ime != null ? ime.getCurrentInputConnection() : null;
        EditorInfo ei = ime != null ? ime.getCurrentInputEditorInfo() : null;
        if (ic == null || ei == null) return;
        int cls = ei.inputType & InputType.TYPE_MASK_CLASS;
        int var = ei.inputType & InputType.TYPE_MASK_VARIATION;
        boolean text = cls == InputType.TYPE_CLASS_TEXT
                && var != InputType.TYPE_TEXT_VARIATION_URI
                && var != InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS
                && var != InputType.TYPE_TEXT_VARIATION_WEB_EMAIL_ADDRESS
                && var != InputType.TYPE_TEXT_VARIATION_PASSWORD
                && var != InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
                && var != InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD;
        CharSequence before = text ? ic.getTextBeforeCursor(2, 0) : null;
        commands(null, Native.autoShift(before != null ? before.toString() : "", before != null));
    }

    /** Окно клавиатуры показано: поле ввода ждёт текста. */
    void startInputView(Window w) {
        // То же поле может снова попросить клавиатуру без нового начала ввода: настройки — свежие.
        if (stale()) reload();
        if (w != null && Build.VERSION.SDK_INT < 35) w.setNavigationBarColor(conf.background);
        typing = true;
        caretKnown = false;
        if (overlay() && conf.onFocus) showTyping();
        sync();
        autoShift();
        refresh();
        // Значок у курсора появится, когда придёт место курсора (если клавиатуры на экране нет).
        updateCaretIcon();
    }

    /** Окно клавиатуры спрятано: поле ввода больше не ждёт текста. */
    void finishInputView() {
        typing = false;
        hideCaretIcon();
        if (overlay()) {
            // Клавиатуры прячутся вместе с полем ввода; остальные панели остаются.
            if (conf.onFocus) {
                dropKeyboards();
            } else if (!typingShown.isEmpty()) {
                floats.removeAll(typingShown);
                typingShown.clear();
                saveFloats();
            }
            sync();
        } else {
            for (KeyboardView v : views()) v.cancelAll();
            // Клавиатура спрятана — и стрелка тачпада вместе с ней.
            if (PointerService.instance != null) PointerService.instance.hide();
        }
        // Удержанные клавиши и модификаторы на одно нажатие не должны «залипнуть» в следующем поле.
        Native.reset();
    }

    // --- Поле ввода при панелях поверх экрана -------------------------------------------------------

    /** Поле ввода ждёт текста (окно системной клавиатуры показано). */
    private boolean typing;
    /** Панели, показанные для поля ввода: прячутся, когда поле больше не ждёт текста. */
    private final java.util.Set<String> typingShown = new java.util.HashSet<>();
    /** Где текстовый курсор на экране (если приложение сообщает): x, верх, низ. */
    private float caretX, caretTop, caretBottom;
    private boolean caretKnown;
    private CaretIcon caretIcon;
    private final Runnable caretTimeout = this::hideCaretIcon;

    /** Какая клавиатура нужна этому полю: «Цифры» для чисел, иначе первая панель. */
    private String typingPanel() {
        return base.isEmpty() ? startPanel() : base;
    }

    /** Показать клавиатуру для поля ввода — на своём месте или под курсором (`caret_panel_near`). */
    private void showTyping() {
        String id = baseOf(typingPanel());
        if (!panels.containsKey(id)) return;
        hideCaretIcon();
        if (!floats.contains(id)) {
            floats.add(id);
            typingShown.add(id);
            saveFloats();
        }
        sync();
        if (conf.caretNear && caretKnown) nearCaret(id);
    }

    /** Поставить панель под курсор (не поместилась — над ним), не запоминая это место. */
    private void nearCaret(String id) {
        Panels host = panels();
        if (host == null) return;
        for (KeyboardView v : host.views()) {
            if (!v.baseId().equals(id)) continue;
            v.post(() -> {
                float gap = 8 * ctx.getResources().getDisplayMetrics().density;
                int screenH = ctx.getResources().getDisplayMetrics().heightPixels;
                float y = caretBottom + gap;
                if (y + v.getHeight() > screenH) y = caretTop - gap - v.getHeight();
                host.moveTo(v, caretX - v.getWidth() / 2f, y);
            });
        }
    }

    /** Приложение сообщило, где текстовый курсор (координаты экрана). */
    void caret(float x, float top, float bottom) {
        boolean moved = !caretKnown || Math.abs(x - caretX) > 1 || Math.abs(top - caretTop) > 1;
        caretX = x;
        caretTop = top;
        caretBottom = bottom;
        caretKnown = true;
        if (moved) updateCaretIcon();
    }

    /**
     * Значок клавиатуры у курсора — как на Windows: при панелях поверх экрана, пока поле ждёт
     * текста, а клавиатуры для него на экране нет. Касание — показать её.
     */
    private void updateCaretIcon() {
        PointerService ps = PointerService.instance;
        String id = baseOf(typingPanel());
        if (!overlay() || ps == null || !typing || !caretKnown || !conf.caretIcon || floats.contains(id)) {
            hideCaretIcon();
            return;
        }
        float k = ctx.getResources().getDisplayMetrics().density * 160f / 96f;
        int size = Math.max(24, Math.round(conf.caretSize * k));
        if (caretIcon == null) caretIcon = new CaretIcon(ctx, ps.windowManager(), looks.icons, () -> showTyping());
        caretIcon.show(Math.round(caretX + 4 * k), Math.round(caretBottom + 4 * k), size, conf.background);
        handler.removeCallbacks(caretTimeout);
        if (conf.caretTimeout > 0) handler.postDelayed(caretTimeout, (long) (conf.caretTimeout * 1000));
    }

    private void hideCaretIcon() {
        handler.removeCallbacks(caretTimeout);
        if (caretIcon != null) caretIcon.hide();
    }

    // --- Панели ----------------------------------------------------------------------------------

    /** Панель или её вариант для текущего языка. */
    private Panel variant(String id) {
        Panel b = panels.get(id);
        if (b == null) return null;
        String alt = b.panelForLang(lang);
        return alt != null && panels.containsKey(alt) ? panels.get(alt) : b;
    }

    /** Что показывать внизу: выбранная панель или её вариант для текущего языка. */
    private Panel displayed() {
        if (!panels.containsKey(base)) base = startPanel();
        return variant(base);
    }

    /** Клавиатура для раскладки → её основная панель (по ней место, масштаб и показ). */
    private String baseOf(String id) {
        for (Panel p : panels.values()) if (p.langPanels.containsValue(id)) return p.id;
        return id;
    }

    private boolean panelShown(String id) {
        if (floating()) return floats.contains(baseOf(id));
        Panel d = displayed();
        return id.equals(base) || (d != null && id.equals(d.id));
    }

    @Override
    public String shown() {
        List<String> ids = new ArrayList<>();
        if (floating()) {
            for (String id : floats) {
                ids.add(id);
                Panel v = variant(id);
                if (v != null && !v.id.equals(id)) ids.add(v.id);
            }
        } else {
            ids.add(base);
            Panel d = displayed();
            if (d != null && !d.id.equals(base)) ids.add(d.id);
        }
        return String.join("\n", ids);
    }

    private boolean missing(String id) {
        if (panels.containsKey(id)) return false;
        Toast.makeText(ctx, "Нет панели «" + id + "»", Toast.LENGTH_SHORT).show();
        return true;
    }

    private void showPanel(String id) {
        if (missing(id)) return;
        // Клавиатура для раскладки показывается через свою основную панель.
        id = baseOf(id);
        if (!id.equals(base)) {
            history.push(base);
            while (history.size() > 20) history.removeLast();
            base = id;
        }
        sync();
    }

    private void back() {
        base = history.isEmpty() ? startPanel() : history.pop();
        sync();
    }

    private boolean floating() {
        return conf.floating;
    }

    /** Плавающие панели и служба стрелки включены — панели поверх экрана, видны и без поля ввода. */
    boolean overlay() {
        return floating() && PointerService.instance != null;
    }

    /** Где живут панели сейчас (null — окно клавиатуры ещё не создано). */
    private Panels panels() {
        if (overlay()) {
            if (windows == null) windows = new PanelWindows(PointerService.instance.windowManager(), this::place);
            return windows;
        }
        return layer;
    }

    private List<KeyboardView> views() {
        Panels p = panels();
        return p == null ? new ArrayList<>() : p.views();
    }

    /** Окна панелей — по текущему режиму, списку панелей и языку. */
    private void sync() {
        boolean ov = overlay();
        if (ov && layer != null) layer.setViews(new ArrayList<>());
        if (!ov && windows != null) {
            windows.clear();
            windows = null;
        }
        if (ov != overlayShown) {
            overlayShown = ov;
            if (ime != null) ime.updateInputViewShown();
        }
        Panels host = panels();
        if (host == null) return;
        boolean fl = floating();
        if (layer != null) layer.setFloating(fl);
        List<String> ids = new ArrayList<>();
        if (fl) {
            // Закреплённые (плавающая кнопка ⌨) — поверх остальных, чтобы их не закрыла новая панель.
            for (String id : floats) if (panels.containsKey(id) && !ids.contains(id) && !pinned(id)) ids.add(id);
            for (String id : floats) if (panels.containsKey(id) && !ids.contains(id)) ids.add(id);
        } else if (displayed() != null) {
            ids.add(base);
        }
        Map<String, KeyboardView> old = new HashMap<>();
        for (KeyboardView v : host.views()) old.put(v.baseId(), v);
        List<KeyboardView> list = new ArrayList<>();
        for (String id : ids) {
            KeyboardView v = old.get(id);
            if (v == null) v = new KeyboardView(ctx, this);
            Panel d = fl ? variant(id) : displayed();
            if (v.panel() != d) v.setPanel(d);
            if (v.floating() != fl || !v.baseId().equals(id)) v.setFloating(fl, id);
            v.setAlpha(fl && d != null ? d.opacity : 1f);
            // Высота, масштаб, размер клетки могли поменяться в настройках: без своей просьбы
            // панель Android не перемерит (родитель отдаёт ей прежний замер).
            v.requestLayout();
            list.add(v);
        }
        host.setViews(list);
        host.relayout();
        refresh();
    }

    @Override
    public void touched() {
        // Панели поверх экрана живут и без поля ввода: свои файлы могли поменять в редакторе.
        if (stale()) {
            reload();
            sync();
        }
    }

    /** Подписи зависят от Shift, языка и показанных панелей — перерисовать все. */
    private void refresh() {
        for (KeyboardView v : views()) v.invalidate();
    }

    // --- Плавающие панели ------------------------------------------------------------------------

    private void saveFloats() {
        prefs.edit().putString(Storage.FLOATS, String.join("\n", floats)).apply();
    }

    /** Где стоит плавающая панель: запомненное место или `place` из её файла. */
    private PointF place(String id) {
        String saved = prefs.getString("pos." + id, null);
        if (saved != null) {
            String[] xy = saved.split(",");
            try {
                return new PointF(Float.parseFloat(xy[0]), Float.parseFloat(xy[1]));
            } catch (RuntimeException ignored) {
            }
        }
        Panel d = panels.get(id);
        String place = d == null ? "bottom" : d.place;
        float x = place.contains("left") ? 0 : place.contains("right") ? 1 : 0.5f;
        float y = place.contains("top") ? 0 : place.contains("bottom") ? 1 : 0.5f;
        return new PointF(x, y);
    }

    private void showFloat(String id) {
        if (missing(id)) return;
        id = baseOf(id);
        // Показали руками — панель уже ваша: со сменой приложения и полем ввода она не спрячется.
        autoShown.remove(id);
        typingShown.remove(id);
        floats.remove(id);
        floats.add(id); // показанная — поверх остальных
        saveFloats();
        sync();
    }

    private void hideFloat(String id) {
        autoShown.remove(baseOf(id));
        typingShown.remove(baseOf(id));
        floats.remove(baseOf(id));
        if (floats.isEmpty() && !overlay()) {
            // Спрятали последнюю — прячется клавиатура; в следующий раз появится первая панель.
            hideIme();
            firstFloats();
        }
        saveFloats();
        sync();
        updateCaretIcon();
    }

    /** Панели, которые показал автопоказ (а не вы): они и прячутся, когда уходите из приложения. */
    private final java.util.Set<String> autoShown = new java.util.HashSet<>();
    /** Приложение на экране в последний раз. */
    private String foreground = "";

    /**
     * На экране другое приложение (служба стрелки видит смену окон): панели с `apps` под него —
     * показать, показанные так для прежнего — спрятать. Как автопоказ по программам на Windows.
     */
    void foreground(String pkg, java.util.Set<String> ignore) {
        if (pkg == null || pkg.equals(foreground) || ignore.contains(pkg)) return;
        foreground = pkg;
        // Списки `apps` могли поменять в редакторе.
        boolean changed = false;
        if (stale()) {
            reload();
            changed = true;
        }
        if (!floating()) {
            if (changed) sync();
            return;
        }
        for (Panel p : panels.values()) {
            if (p.apps.isEmpty() || p.lang != null) continue;
            if (p.matchesApp(pkg)) {
                if (!floats.contains(p.id)) {
                    floats.add(p.id);
                    autoShown.add(p.id);
                    changed = true;
                }
            } else if (autoShown.remove(p.id) && floats.remove(p.id)) {
                changed = true;
            }
        }
        if (changed) {
            saveFloats();
            sync();
        }
    }

    private boolean pinned(String id) {
        Panel p = panels.get(id);
        return p != null && p.pinned;
    }

    /** Первый показ: панели с `visible = true` (как на Windows) и первая панель. */
    private void firstFloats() {
        for (Panel p : panels.values()) {
            if (p.visible && p.lang == null && !floats.contains(p.id)) floats.add(p.id);
        }
        String start = startPanel();
        // Поверх экрана с клавиатурой при касании поля — первая панель появится с полем ввода.
        boolean onFocus = overlay() && conf.onFocus;
        if (!start.isEmpty() && !floats.contains(start) && !onFocus) floats.add(start);
        saveFloats();
    }

    /** Закреплённые панели (плавающая кнопка ⌨) в плавающем режиме видны всегда. */
    private void ensurePinned() {
        for (Panel p : panels.values()) {
            if (p.pinned && p.lang == null && !floats.contains(p.id)) floats.add(p.id);
        }
        saveFloats();
    }

    /** `panels`: спрятать незакреплённые панели или вернуть те, что были. */
    private void togglePanels() {
        List<String> loose = new ArrayList<>();
        for (String id : floats) if (!pinned(id)) loose.add(id);
        if (!loose.isEmpty()) {
            prefs.edit().putString(Storage.HIDDEN, String.join("\n", loose)).apply();
            floats.removeAll(loose);
            if (floats.isEmpty()) {
                // Закреплённых нет — прятать нечего, кроме самой клавиатуры.
                floats.addAll(loose);
                hideIme();
            }
        } else {
            for (String id : prefs.getString(Storage.HIDDEN, "").split("\n")) {
                if (panels.containsKey(id) && !floats.contains(id)) floats.add(id);
            }
            int pinnedCount = 0;
            for (String id : floats) if (pinned(id)) pinnedCount++;
            if (floats.size() == pinnedCount) {
                String start = startPanel();
                if (!floats.contains(start)) floats.add(start);
            }
        }
        saveFloats();
        sync();
    }

    /** `switch:` — другая панель на месте этой. */
    private void switchFloat(KeyboardView from, String id) {
        if (missing(id)) return;
        id = baseOf(id);
        if (from == null || !floats.contains(from.baseId())) {
            showFloat(id);
            return;
        }
        Panels host = panels();
        if (host == null) return;
        PointF f = host.fraction(from);
        prefs.edit().putString("pos." + id, f.x + "," + f.y).apply();
        PointF o = host.origin(from);
        host.placeAt(id, o.x, o.y);
        floats.remove(id);
        floats.set(floats.indexOf(from.baseId()), id);
        saveFloats();
        sync();
    }

    /** Набор: показать его панели, остальные спрятать — как на Windows. */
    private void showSet(List<String> ids) {
        if (floating()) {
            floats.clear();
            for (String id : ids) if (panels.containsKey(id) && !floats.contains(baseOf(id))) floats.add(baseOf(id));
            if (floats.isEmpty()) floats.add(startPanel());
            ensurePinned();
            saveFloats();
            sync();
            return;
        }
        for (String id : ids) {
            if (panels.containsKey(id)) {
                showPanel(id);
                return;
            }
        }
    }

    /** Из меню клавиатуры: настройка в settings.toml, как если бы её поменяли в редакторе. */
    private void setFloating(boolean on) {
        String err = Native.setFloating(dir.getPath(), on);
        if (!err.isEmpty()) Toast.makeText(ctx, err, Toast.LENGTH_LONG).show();
        reload();
        if (on && floats.isEmpty()) firstFloats();
        if (on) ensurePinned();
        saveFloats();
        sync();
    }

    // --- Для панели ------------------------------------------------------------------------------

    @Override
    public float panelScale(String id) {
        return prefs.getFloat("scale." + id, 1f);
    }

    @Override
    public float heightFactor(String panelId) {
        return conf.height / 100f * prefs.getFloat("scale." + panelId, 1f);
    }

    @Override
    public Typeface typeface(boolean wantBold) {
        return looks.typeface(wantBold);
    }

    @Override
    public Typeface iconTypeface() {
        return looks.icons;
    }

    @Override
    public Bitmap image(String path) {
        return looks.image(path);
    }

    // --- Команды движка --------------------------------------------------------------------------

    @Override
    public void commands(KeyboardView from, String text) {
        if (text == null || text.isEmpty()) return;
        String[] lines = text.split("\n");
        for (int n = 0; n < lines.length; n++) {
            if (lines[n].isEmpty()) continue;
            String[] f = Native.fields(lines[n]);
            if (f[0].equals("wait")) {
                // `wait:` — остаток цепочки позже.
                String rest = String.join("\n", Arrays.copyOfRange(lines, n + 1, lines.length));
                handler.postDelayed(() -> commands(from, rest), Long.parseLong(f[1]));
                refresh();
                return;
            }
            try {
                command(from, f);
            } catch (RuntimeException e) {
                Toast.makeText(ctx, f[0] + ": " + e.getMessage(), Toast.LENGTH_SHORT).show();
            }
        }
    }

    private static String arg(String[] f, int i) {
        return i < f.length ? f[i] : "";
    }

    private void command(KeyboardView from, String[] f) {
        boolean fl = floating();
        switch (f[0]) {
            case "feedback": feedback(arg(f, 1)); break;
            case "text": commit(arg(f, 1)); break;
            case "key": key(Integer.parseInt(f[1]), Integer.parseInt(f[2]), f[3].equals("1")); break;
            case "enter":
                if (!editorAction()) {
                    key(KeyEvent.KEYCODE_ENTER, 0, true);
                    key(KeyEvent.KEYCODE_ENTER, 0, false);
                }
                break;
            case "volume": volume(arg(f, 1)); break;
            case "media": media(Integer.parseInt(f[1])); break;
            case "panel": {
                String id = arg(f, 2);
                switch (f[1]) {
                    case "toggle":
                        if (fl) {
                            if (panelShown(id)) hideFloat(id);
                            else showFloat(id);
                        } else if (panelShown(id)) {
                            back();
                        } else {
                            showPanel(id);
                        }
                        break;
                    case "show":
                        if (fl) showFloat(id);
                        else showPanel(id);
                        break;
                    case "switch":
                        if (fl) switchFloat(from, id);
                        else showPanel(id);
                        break;
                    default: // hide
                        if (fl) hideFloat(id);
                        else if (panelShown(id)) back();
                        break;
                }
                break;
            }
            case "hideself":
                if (fl && from != null) hideFloat(from.baseId());
                else hideIme();
                break;
            case "togglepanels":
                if (fl) togglePanels();
                else hideIme();
                break;
            case "floating": setFloating(!fl); break;
            case "hidekb": hideIme(); break;
            case "set": showSet(new ArrayList<>(Arrays.asList(f).subList(1, f.length))); break;
            case "toast": Toast.makeText(ctx, arg(f, 1), Toast.LENGTH_SHORT).show(); break;
            case "edit": openEditor(from); break;
            case "menu": menu(from); break;
            case "scale": scale(from, f[1], arg(f, 2)); break;
            case "run": runCommand(arg(f, 1)); break;
            case "lang":
                lang = f[1];
                prefs.edit().putString(Storage.LANG, lang).apply();
                sync();
                break;
            case "timer": if (from != null) from.schedule(Integer.parseInt(f[1]), Integer.parseInt(f[2])); break;
            case "cancel": if (from != null) from.unschedule(Integer.parseInt(f[1])); break;
            case "dragstart":
                if (from != null && panels() != null) {
                    PointF o = panels().origin(from);
                    from.dragLeft = o.x;
                    from.dragTop = o.y;
                    from.invalidate();
                }
                break;
            case "drag":
                if (from != null && panels() != null) {
                    panels().moveTo(from, from.dragLeft + Float.parseFloat(f[1]), from.dragTop + Float.parseFloat(f[2]));
                }
                break;
            case "dragend":
                if (from != null && panels() != null) {
                    PointF p = panels().fraction(from);
                    prefs.edit().putString("pos." + from.baseId(), p.x + "," + p.y).apply();
                    panels().settled();
                    from.invalidate();
                }
                break;
            case "pointer": pointer(f); break;
            case "redraw": if (from != null) from.invalidate(); break;
            case "refresh": refresh(); break;
            default: break;
        }
    }

    /** Подсказка, что стрелка тачпада выключена, — один раз, пока не включат. */
    private boolean pointerHinted;

    /** Тачпад: стрелка и нажатия — служба специальных возможностей (`PointerService`). */
    private void pointer(String[] f) {
        PointerService p = PointerService.instance;
        if (p == null) {
            if (f[1].equals("show") && !pointerHinted) {
                pointerHinted = true;
                Toast.makeText(ctx, "Стрелка тачпада выключена. Включите «Best keyboard: стрелка тачпада» в специальных "
                        + "возможностях Android (кнопка есть в настройках приложения).", Toast.LENGTH_LONG).show();
            }
            return;
        }
        pointerHinted = false;
        switch (f[1]) {
            case "show": p.show(); break;
            case "move": p.moveBy(Float.parseFloat(f[2]), Float.parseFloat(f[3])); break;
            case "press": p.press(); break;
            case "release": p.release(); break;
            case "click": p.click(); break;
            case "long": p.longPress(); break;
            case "scroll": p.scroll(Float.parseFloat(f[2]), Float.parseFloat(f[3])); break;
            default: break;
        }
    }

    /** Спрятать системную клавиатуру (если она есть). */
    private void hideIme() {
        if (ime != null) ime.requestHideSelf(0);
    }

    private void feedback(String kind) {
        if (conf.vibrate) {
            Vibrator v = (Vibrator) ctx.getSystemService(Context.VIBRATOR_SERVICE);
            if (v != null && v.hasVibrator()) {
                if (Build.VERSION.SDK_INT >= 29) v.vibrate(VibrationEffect.createPredefined(VibrationEffect.EFFECT_TICK));
                else v.vibrate(VibrationEffect.createOneShot(12, VibrationEffect.DEFAULT_AMPLITUDE));
            }
        }
        if (conf.sound) {
            AudioManager am = (AudioManager) ctx.getSystemService(Context.AUDIO_SERVICE);
            if (am == null) return;
            int fx = kind.equals("delete") ? AudioManager.FX_KEYPRESS_DELETE
                    : kind.equals("return") ? AudioManager.FX_KEYPRESS_RETURN
                    : kind.equals("space") ? AudioManager.FX_KEYPRESS_SPACEBAR : AudioManager.FX_KEYPRESS_STANDARD;
            am.playSoundEffect(fx, Math.max(0, Math.min(100, conf.volume)) / 100f);
        }
    }

    private void commit(String s) {
        InputConnection ic = ime != null ? ime.getCurrentInputConnection() : null;
        if (ic != null && !s.isEmpty()) ic.commitText(s, 1);
    }

    private void key(int code, int meta, boolean down) {
        InputConnection ic = ime != null ? ime.getCurrentInputConnection() : null;
        if (ic == null) return;
        long now = SystemClock.uptimeMillis();
        ic.sendKeyEvent(new KeyEvent(now, now, down ? KeyEvent.ACTION_DOWN : KeyEvent.ACTION_UP, code, 0, meta,
                KeyCharacterMap.VIRTUAL_KEYBOARD, 0, KeyEvent.FLAG_SOFT_KEYBOARD | KeyEvent.FLAG_KEEP_TOUCH_MODE));
    }

    /** Enter в однострочном поле — его действие («Найти», «Далее», «Готово»). */
    private boolean editorAction() {
        EditorInfo ei = ime != null ? ime.getCurrentInputEditorInfo() : null;
        InputConnection ic = ime != null ? ime.getCurrentInputConnection() : null;
        if (ei == null || ic == null) return false;
        if ((ei.imeOptions & EditorInfo.IME_FLAG_NO_ENTER_ACTION) != 0) return false;
        int action = ei.imeOptions & EditorInfo.IME_MASK_ACTION;
        if (action == EditorInfo.IME_ACTION_NONE || action == EditorInfo.IME_ACTION_UNSPECIFIED) return false;
        if ((ei.inputType & InputType.TYPE_TEXT_FLAG_MULTI_LINE) != 0) return false;
        return ic.performEditorAction(action);
    }

    /** Громкость — системе, а не программе с полем ввода. */
    private void volume(String how) {
        AudioManager am = (AudioManager) ctx.getSystemService(Context.AUDIO_SERVICE);
        if (am == null) return;
        int d = how.equals("up") ? AudioManager.ADJUST_RAISE
                : how.equals("down") ? AudioManager.ADJUST_LOWER : AudioManager.ADJUST_TOGGLE_MUTE;
        am.adjustSuggestedStreamVolume(d, AudioManager.USE_DEFAULT_STREAM_TYPE, AudioManager.FLAG_SHOW_UI);
    }

    /** Кнопки плеера — тому, что сейчас играет. */
    private void media(int code) {
        AudioManager am = (AudioManager) ctx.getSystemService(Context.AUDIO_SERVICE);
        if (am == null) return;
        am.dispatchMediaKeyEvent(new KeyEvent(KeyEvent.ACTION_DOWN, code));
        am.dispatchMediaKeyEvent(new KeyEvent(KeyEvent.ACTION_UP, code));
    }

    /**
     * `scale:` — плавающая панель меняет размер целиком (как окно на Windows); внизу во всю ширину —
     * только высоту рядов.
     */
    private void scale(KeyboardView from, String how, String value) {
        if (from == null || from.panel() == null) return;
        String key = "scale." + (from.floating() ? from.baseId() : from.panel().id);
        float cur = prefs.getFloat(key, 1f), next;
        if (how.equals("step")) {
            next = cur * Float.parseFloat(value);
        } else {
            String[] parts = value.split(",");
            float[] vals = new float[parts.length];
            for (int n = 0; n < parts.length; n++) vals[n] = Float.parseFloat(parts[n]);
            next = vals[0];
            for (int n = 0; n < vals.length && vals.length > 1; n++) {
                if (Math.abs(vals[n] - cur) < 0.01f) {
                    next = vals[(n + 1) % vals.length];
                    break;
                }
            }
        }
        next = Math.max(0.3f, Math.min(4f, next));
        prefs.edit().putFloat(key, next).apply();
        from.requestLayout();
    }

    /** `run:` на Android: ссылка (https://…, intent:…) или имя пакета программы. */
    private void runCommand(String cmd) {
        try {
            Intent intent;
            if (cmd.contains("://") || cmd.startsWith("intent:")) {
                intent = Intent.parseUri(cmd, Intent.URI_INTENT_SCHEME);
            } else {
                intent = ctx.getPackageManager().getLaunchIntentForPackage(cmd.trim());
            }
            if (intent == null) {
                Toast.makeText(ctx, "run: на Android — имя пакета (com.example.app) или ссылка", Toast.LENGTH_LONG).show();
                return;
            }
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            ctx.startActivity(intent);
        } catch (Exception e) {
            Toast.makeText(ctx, "run:" + cmd + " — " + e.getMessage(), Toast.LENGTH_LONG).show();
        }
    }

    /** Редактор панелей — сразу на этой панели (как «Изменить эту кнопку…» на Windows). */
    private void openEditor(KeyboardView from) {
        Intent i = new Intent(ctx, EditorNative.class);
        if (from != null && from.panel() != null) i.putExtra(EditorNative.EXTRA_PANEL, from.panel().id);
        i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        // Клавиатура поверх редактора забирает у него фокус окна — и он не может спрятать
        // строку состояния и кнопки навигации.
        hideIme();
        ctx.startActivity(i);
    }

    /** Настройки — вкладка «Настройки» того же редактора. */
    private void openSettings() {
        Intent i = new Intent(ctx, EditorNative.class);
        i.putExtra(EditorNative.EXTRA_SETTINGS, true);
        i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        hideIme();
        ctx.startActivity(i);
    }

    private void chooseLanguage(String code) {
        commands(null, Native.lang(code));
    }

    @Override
    public void menu(KeyboardView from) {
        View anchor = from != null ? from : layer;
        if (anchor == null || anchor.getWindowToken() == null) return;
        List<String> items = new ArrayList<>();
        List<Runnable> acts = new ArrayList<>();
        boolean fl = floating();
        items.add((fl ? "✓ " : "    ") + "Плавающие панели");
        acts.add(() -> setFloating(!fl));
        for (Panel p : panels.values()) {
            if (p.lang != null) continue; // клавиатуры раскладок — через свою основную панель
            String id = p.id;
            items.add((panelShown(id) ? "● " : "    ") + p.name);
            acts.add(() -> {
                if (!fl) showPanel(id);
                else if (panelShown(id)) hideFloat(id);
                else showFloat(id);
            });
        }
        for (String l : langs) {
            items.add((l.equals(lang) ? "● " : "    ") + "Язык: " + l);
            acts.add(() -> chooseLanguage(l));
        }
        items.add("Изменить эту панель…");
        acts.add(() -> openEditor(from));
        items.add("Настройки…");
        acts.add(this::openSettings);
        items.add("Другая клавиатура…");
        acts.add(() -> {
            InputMethodManager imm = (InputMethodManager) ctx.getSystemService(Context.INPUT_METHOD_SERVICE);
            if (imm != null) imm.showInputMethodPicker();
        });
        // Панели поверх экрана — меню тоже поверх экрана, от службы стрелки; иначе — над окном клавиатуры.
        PointerService ps = overlay() ? PointerService.instance : null;
        Context base = ps != null ? ps : ime;
        if (base == null) return;
        Context themed = new ContextThemeWrapper(base, android.R.style.Theme_DeviceDefault_Dialog_Alert);
        AlertDialog d = new AlertDialog.Builder(themed)
                .setTitle("Best keyboard")
                .setItems(items.toArray(new String[0]), (dlg, which) -> acts.get(which).run())
                .create();
        Window w = d.getWindow();
        if (w == null) return;
        WindowManager.LayoutParams lp = w.getAttributes();
        if (ps != null) {
            lp.type = WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY;
        } else {
            lp.token = anchor.getWindowToken();
            lp.type = WindowManager.LayoutParams.TYPE_APPLICATION_ATTACHED_DIALOG;
        }
        w.setAttributes(lp);
        w.addFlags(WindowManager.LayoutParams.FLAG_ALT_FOCUSABLE_IM);
        d.show();
    }
}
