package ru.ovoli.bestkeyboard;

import android.Manifest;
import android.content.ContentResolver;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Environment;
import android.content.Context;
import android.content.SharedPreferences;
import android.content.res.AssetManager;
import android.database.Cursor;
import android.net.Uri;
import android.provider.DocumentsContract;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/** Где лежат настройки и как их создать при первом запуске. */
final class Storage {
    private Storage() {}

    static final String PREFS = "bk";

    // Состояние клавиатуры (настройки — в settings.toml, раздел [android]).
    /** Язык, на котором остановились. */
    static final String LANG = "lang";
    /** Какие плавающие панели показаны (id через перевод строки). */
    static final String FLOATS = "floats";
    /** Что спрятала кнопка `panels` — вернуть следующим касанием. */
    static final String HIDDEN = "hidden";

    static SharedPreferences prefs(Context c) {
        return c.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
    }

    /**
     * Папка настроек. С доступом к файлам — «Apps data/Best keyboard»: её видно и в файловом менеджере,
     * и с компьютера по USB, туда можно класть файлы панелей с Windows как есть. Без доступа — папка
     * приложения Android/data/…/files/config: на новых Android её не открыть без root.
     * Получили доступ — настройки из папки приложения один раз копируются в «Apps data».
     */
    static File configDir(Context c) {
        File app = appDir(c);
        if (!sharedAccess(c)) return app;
        File shared = sharedDir();
        if (!new File(shared, "settings.toml").exists() && new File(app, "settings.toml").exists()) {
            try {
                copyDir(app, shared);
            } catch (IOException e) {
                return app;
            }
        }
        return shared;
    }

    /** Папка приложения — там настройки, пока нет доступа к «Apps data». */
    static File appDir(Context c) {
        File ext = c.getExternalFilesDir(null);
        return new File(ext != null ? ext : c.getFilesDir(), "config");
    }

    /** «Apps data/Best keyboard» во внутренней памяти. */
    @SuppressWarnings("deprecation")
    static File sharedDir() {
        return new File(new File(Environment.getExternalStorageDirectory(), "Apps data"), "Best keyboard");
    }

    /** Есть ли доступ к общим папкам: Android 11+ — «Доступ ко всем файлам», раньше — разрешение на запись. */
    static boolean sharedAccess(Context c) {
        if (Build.VERSION.SDK_INT >= 30) return Environment.isExternalStorageManager();
        return c.checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) == PackageManager.PERMISSION_GRANTED;
    }

    private static void copyDir(File from, File to) throws IOException {
        File[] files = from.listFiles();
        if (files == null) return;
        if (!to.isDirectory() && !to.mkdirs()) throw new IOException("не создать папку " + to);
        for (File f : files) {
            if (f.getName().endsWith(".part")) continue;
            if (f.isDirectory()) {
                copyDir(f, new File(to, f.getName()));
            } else {
                try (InputStream in = new FileInputStream(f)) {
                    copy(in, new File(to, f.getName()));
                }
            }
        }
    }

    // Прежний экран настроек держал их здесь, а не в файле.
    private static final String[] OLD_KEYS = {"langs", "height", "floating", "vibrate", "numpad_auto", "start_panel"};

    /** Настройки прежнего экрана → settings.toml ([android]), один раз; в файле уже заданные не трогаются. */
    static void migrate(SharedPreferences p, File dir) {
        boolean any = false;
        for (String k : OLD_KEYS) any |= p.contains(k);
        if (!any) return;
        String err = Native.migrate(dir.getPath(), p.getString("langs", "EN, RU"), p.getInt("height", 100),
                p.getBoolean("floating", false), p.getBoolean("vibrate", true), p.getBoolean("numpad_auto", true),
                p.getString("start_panel", ""));
        if (!err.isEmpty()) return; // не вышло — попробуем в следующий раз
        SharedPreferences.Editor e = p.edit();
        for (String k : OLD_KEYS) e.remove(k);
        e.apply();
    }

    /** При первом запуске создаёт папку настроек с панелями по умолчанию. */
    static void ensureDefaults(Context c, File dir) {
        try {
            if (!dir.isDirectory() && !dir.mkdirs()) return;
            File settings = new File(dir, "settings.toml");
            if (!settings.exists()) copyAsset(c.getAssets(), "config/settings.toml", settings);
            File panels = new File(dir, "panels");
            if (!panels.exists() && panels.mkdirs()) {
                for (String name : list(c.getAssets(), "config/panels")) {
                    copyAsset(c.getAssets(), "config/panels/" + name, new File(panels, name));
                }
                copyIcons(c, dir, false);
            }
        } catch (IOException ignored) {
        }
    }

    /** Картинки значков из приложения в icons; `replace` — заменить и уже лежащие. */
    private static void copyIcons(Context c, File dir, boolean replace) throws IOException {
        String[] names = c.getAssets().list("config/icons");
        if (names == null) return;
        for (String name : names) {
            File to = new File(new File(dir, "icons"), name);
            if (replace || !to.exists()) copyAsset(c.getAssets(), "config/icons/" + name, to);
        }
    }

    /** Возвращает стандартные файлы (свои панели с другими именами остаются). */
    static void resetDefaults(Context c, File dir) throws IOException {
        File panels = new File(dir, "panels");
        if (!panels.isDirectory() && !panels.mkdirs()) throw new IOException("не создать папку " + panels);
        copyAsset(c.getAssets(), "config/settings.toml", new File(dir, "settings.toml"));
        for (String name : list(c.getAssets(), "config/panels")) {
            copyAsset(c.getAssets(), "config/panels/" + name, new File(panels, name));
        }
        copyIcons(c, dir, true);
    }

    /**
     * Панели по умолчанию прямо из приложения — если в папке настроек не осталось ни одной рабочей:
     * копия в служебной папке, движок читает её как обычную папку настроек. null — не вышло.
     */
    static File builtinDefaults(Context c) {
        File d = new File(c.getCacheDir(), "defaults");
        try {
            resetDefaults(c, d);
            return d;
        } catch (IOException e) {
            return null;
        }
    }

    /** Меняется, когда меняется любой файл настроек или панелей: пора перечитать. */
    static String fingerprint(File dir) {
        StringBuilder b = new StringBuilder();
        b.append(new File(dir, "settings.toml").lastModified()).append(';');
        File[] files = new File(dir, "panels").listFiles();
        if (files != null) {
            Arrays.sort(files);
            for (File f : files) {
                if (f.getName().toLowerCase().endsWith(".toml")) b.append(f.getName()).append('=').append(f.lastModified()).append(';');
            }
        }
        return b.toString();
    }

    static String read(File f) throws IOException {
        try (InputStream in = new FileInputStream(f)) {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buf = new byte[8192];
            int n;
            while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
            return new String(out.toByteArray(), StandardCharsets.UTF_8);
        }
    }

    /**
     * Копирует настройки из выбранной папки (Storage Access Framework): settings.toml, panels/*.toml,
     * icons/*, fonts/*, sounds/*. Если выбрали саму папку panels — её *.toml идут в panels.
     */
    static int copyTree(ContentResolver cr, Uri tree, String docId, File to, int depth) throws IOException {
        Uri children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, docId);
        String[] cols = {DocumentsContract.Document.COLUMN_DOCUMENT_ID, DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                DocumentsContract.Document.COLUMN_MIME_TYPE};
        int copied = 0;
        try (Cursor c = cr.query(children, cols, null, null, null)) {
            if (c == null) return 0;
            while (c.moveToNext()) {
                String id = c.getString(0), name = c.getString(1), mime = c.getString(2);
                if (name == null || name.contains("/") || name.startsWith(".")) continue;
                String lower = name.toLowerCase();
                File target = null;
                if (DocumentsContract.Document.MIME_TYPE_DIR.equals(mime)) {
                    boolean known = lower.equals("panels") || lower.equals("icons") || lower.equals("fonts") || lower.equals("sounds");
                    if ((depth == 0 && known) || (depth == 1 && to.getName().equals("icons"))) {
                        copied += copyTree(cr, tree, id, new File(to, lower.equals("panels") ? "panels" : name), depth + 1);
                    }
                    continue;
                }
                if (depth == 0) {
                    if (lower.equals("settings.toml")) target = new File(to, name);
                    else if (lower.endsWith(".toml") && !lower.equals("state.toml")) target = new File(new File(to, "panels"), name);
                } else if (to.getName().equals("panels")) {
                    if (lower.endsWith(".toml")) target = new File(to, name);
                } else {
                    target = new File(to, name);
                }
                if (target == null) continue;
                try (InputStream in = cr.openInputStream(DocumentsContract.buildDocumentUriUsingTree(tree, id))) {
                    if (in == null) continue;
                    copy(in, target);
                    copied++;
                }
            }
        }
        return copied;
    }

    private static List<String> list(AssetManager am, String path) {
        List<String> out = new ArrayList<>();
        try {
            String[] names = am.list(path);
            if (names != null) for (String n : names) if (n.endsWith(".toml")) out.add(n);
        } catch (IOException ignored) {
        }
        return out;
    }

    private static void copyAsset(AssetManager am, String from, File to) throws IOException {
        try (InputStream in = am.open(from)) {
            copy(in, to);
        }
    }

    static void copy(InputStream in, File to) throws IOException {
        File parent = to.getParentFile();
        if (parent != null && !parent.isDirectory() && !parent.mkdirs()) throw new IOException("не создать папку " + parent);
        File part = new File(to.getPath() + ".part");
        try (OutputStream out = new FileOutputStream(part)) {
            byte[] buf = new byte[16384];
            int n;
            while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
        }
        if (to.exists() && !to.delete()) throw new IOException("не заменить " + to);
        if (!part.renameTo(to)) throw new IOException("не записать " + to);
    }
}
