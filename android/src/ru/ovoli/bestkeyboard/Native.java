package ru.ovoli.bestkeyboard;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * Общий движок на Rust (тот же, что у Windows-версии): настройки, касания, жесты, действия,
 * модификаторы, раскладки и вид кнопок. Java только передаёт касания и выполняет команды.
 * Обмен строками: строка на команду, поля через табуляцию (см. src/android/ime.rs).
 */
final class Native {
    static {
        System.loadLibrary("best_keyboard");
    }

    private Native() {}

    /** Перечитать настройки из папки; `lang` — язык, на котором остановились. Возвращает ошибки (пусто — всё хорошо). */
    static native String load(String dir, String lang);

    /** Плавающие панели: записать в settings.toml ([android] floating). Возвращает ошибку или пусто. */
    static native String setFloating(String dir, boolean on);

    /** Перенести настройки прежнего экрана в settings.toml — только те, которых там ещё нет. */
    static native String migrate(String dir, String langs, int height, boolean floating, boolean vibrate,
                                 boolean numpad, String start);

    static native String panels();

    /** Заглавная сама: текст перед курсором (known — поле его дало). Возвращает команды. */
    static native String autoShift(String before, boolean known);

    static native String settings();

    /** Новое поле ввода: сбросить модификаторы на одно нажатие и касания. */
    static native void reset();

    static native String draw(String panel, String shown, float width, float height, float ux, float uy,
                              float pad, float halfGap, float unit, int floating);

    /** what: 0 — коснулись, 1 — повели, 2 — подняли, 3 — отменили, 4 — таймер. */
    static native String touch(String panel, int what, int id, int finger, float x, float y, float[] geo, int floating, long now);

    static native String lang(String code);

    /** Поля строки ответа: табуляции и переводы строк в тексте экранированы. */
    static String[] fields(String line) {
        String[] f = line.split("\t", -1);
        for (int i = 0; i < f.length; i++) f[i] = unesc(f[i]);
        return f;
    }

    static String unesc(String s) {
        if (s.indexOf('\\') < 0) return s;
        StringBuilder b = new StringBuilder(s.length());
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c == '\\' && i + 1 < s.length()) {
                char n = s.charAt(++i);
                b.append(n == 'n' ? '\n' : n == 't' ? '\t' : n);
            } else {
                b.append(c);
            }
        }
        return b.toString();
    }

    /** Панель — то, что нужно Java для размеров и показа (кнопки знает движок). */
    static final class Panel {
        String id, name, place, lang;
        float cols, rows, unit, gap, padding, opacity;
        boolean background, pinned, visible;
        final Map<String, String> langPanels = new LinkedHashMap<>();
        /** Показывать сама с этими приложениями (`apps`: имена пакетов, можно с *). */
        final List<String> apps = new ArrayList<>();

        String panelForLang(String l) {
            return langPanels.get(l.trim().toUpperCase());
        }

        /** Подходит ли приложение под `apps`: регистр не важен, `*` — любые символы (как на Windows). */
        boolean matchesApp(String pkg) {
            String s = pkg.toLowerCase();
            for (String a : apps) if (wildcard(a.toLowerCase(), s)) return true;
            return false;
        }
    }

    static List<Panel> parsePanels(String text) {
        List<Panel> out = new ArrayList<>();
        for (String line : text.split("\n")) {
            if (line.isEmpty()) continue;
            String[] f = fields(line);
            if (f.length < 14) continue;
            Panel p = new Panel();
            p.id = f[0];
            p.name = f[1];
            p.cols = Float.parseFloat(f[2]);
            p.rows = Float.parseFloat(f[3]);
            p.unit = Float.parseFloat(f[4]);
            p.gap = Float.parseFloat(f[5]);
            p.padding = Float.parseFloat(f[6]);
            p.opacity = Float.parseFloat(f[7]);
            p.background = f[8].equals("1");
            p.place = f[9];
            p.pinned = f[10].equals("1");
            p.visible = f[11].equals("1");
            p.lang = f[12].isEmpty() ? null : f[12];
            for (String pair : f[13].split(";")) {
                int eq = pair.indexOf('=');
                if (eq > 0) p.langPanels.put(pair.substring(0, eq), pair.substring(eq + 1));
            }
            if (f.length > 14) {
                for (String a : f[14].split(";")) if (!a.trim().isEmpty()) p.apps.add(a.trim());
            }
            out.add(p);
        }
        return out;
    }

    /** `*` — любые символы (тот же разбор, что config::wildcard в Rust). */
    static boolean wildcard(String pattern, String s) {
        String[] parts = pattern.split("\\*", -1);
        if (parts.length == 1) return pattern.equals(s);
        String first = parts[0], last = parts[parts.length - 1];
        if (s.length() < first.length() + last.length() || !s.startsWith(first) || !s.endsWith(last)) return false;
        String rest = s.substring(first.length(), s.length() - last.length());
        for (int i = 1; i < parts.length - 1; i++) {
            int at = rest.indexOf(parts[i]);
            if (at < 0) return false;
            rest = rest.substring(at + parts[i].length());
        }
        return true;
    }

    /** Общие настройки, нужные Java. */
    static final class Conf {
        String font = "Comfortaa", start = "keyboard", lang = "EN";
        boolean bold, sound;
        int background = 0xFF01202B, volume = 40;
        // Раздел [android] settings.toml.
        final List<String> langs = new ArrayList<>();
        int height = 100;
        boolean floating, vibrate = true, numpad = true, onFocus = true;
        String startPanel = "";
        // Значок у текстового курсора (как на Windows): показывать, прятать через (с, 0 — нет),
        // ставить панель под курсор, размер в точках.
        boolean caretIcon = true, caretNear;
        float caretTimeout = 4, caretSize = 34;
        final Map<String, List<String>> sets = new LinkedHashMap<>();
    }

    static Conf parseSettings(String text) {
        Conf c = new Conf();
        for (String line : text.split("\n")) {
            if (line.isEmpty()) continue;
            String[] f = fields(line);
            switch (f[0]) {
                case "font": c.font = f[1]; break;
                case "bold": c.bold = f[1].equals("1"); break;
                case "background": c.background = Integer.parseInt(f[1]); break;
                case "sound": c.sound = f[1].equals("1"); break;
                case "volume": c.volume = Integer.parseInt(f[1]); break;
                case "start": c.start = f[1]; break;
                case "lang": c.lang = f[1]; break;
                case "langs":
                    c.langs.clear();
                    for (int i = 1; i < f.length; i++) c.langs.add(f[i]);
                    break;
                case "height": c.height = Integer.parseInt(f[1]); break;
                case "floating": c.floating = f[1].equals("1"); break;
                case "vibrate": c.vibrate = f[1].equals("1"); break;
                case "numpad": c.numpad = f[1].equals("1"); break;
                case "startpanel": c.startPanel = f[1]; break;
                case "onfocus": c.onFocus = f[1].equals("1"); break;
                case "caret":
                    c.caretIcon = f[1].equals("1");
                    c.caretTimeout = Float.parseFloat(f[2]);
                    c.caretNear = f[3].equals("1");
                    c.caretSize = Float.parseFloat(f[4]);
                    break;
                case "set": {
                    List<String> ids = new ArrayList<>();
                    for (int i = 2; i < f.length; i++) ids.add(f[i]);
                    c.sets.put(f[1], ids);
                    break;
                }
                default: break;
            }
        }
        if (c.langs.isEmpty()) c.langs.add("EN");
        return c;
    }
}
