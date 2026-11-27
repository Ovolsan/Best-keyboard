package ru.ovoli.bestkeyboard;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Typeface;
import java.io.File;
import java.io.IOException;
import java.util.HashMap;
import java.util.Map;

/** Шрифты и картинки значков из папки настроек — общие для клавиатуры и редактора. */
final class Looks {
    private final Context c;
    private final File dir;
    private final Map<String, Bitmap> images = new HashMap<>();
    final Typeface regular, bold, icons;

    Looks(Context c, File dir, String font) {
        this.c = c;
        this.dir = dir;
        regular = font(font, false);
        bold = font(font, true);
        icons = iconFont();
    }

    Typeface typeface(boolean wantBold) {
        return wantBold ? bold : regular;
    }

    private Typeface font(String name, boolean wantBold) {
        int weight = wantBold ? 700 : 400;
        Typeface t = null;
        File f = findFile(new File(dir, "fonts"), name, ".ttf", ".otf");
        try {
            Typeface.Builder b = null;
            if (f != null) {
                b = new Typeface.Builder(f);
            } else if (assetExists("fonts/" + name + ".ttf")) {
                b = new Typeface.Builder(c.getAssets(), "fonts/" + name + ".ttf");
            }
            if (b != null) {
                // Переменный шрифт (как Comfortaa) получает нужную жирность, обычный — просто вес.
                t = b.setFontVariationSettings("'wght' " + weight).setWeight(weight).build();
            }
        } catch (RuntimeException ignored) {
            t = null;
        }
        if (t == null) {
            String family = name.toLowerCase().startsWith("segoe") ? "sans-serif" : name;
            t = Typeface.create(family, wantBold ? Typeface.BOLD : Typeface.NORMAL);
        }
        if (wantBold && !t.isBold()) t = Typeface.create(t, Typeface.BOLD);
        return t;
    }

    /** Шрифт значков: свой из config/fonts/icons.ttf, иначе встроенный при сборке (Segoe Fluent Icons). */
    private Typeface iconFont() {
        File f = findFile(new File(dir, "fonts"), "icons", ".ttf", ".otf");
        try {
            if (f != null) return Typeface.createFromFile(f);
            if (assetExists("fonts/icons.ttf")) return Typeface.createFromAsset(c.getAssets(), "fonts/icons.ttf");
        } catch (RuntimeException ignored) {
        }
        return null;
    }

    /** Картинка значка (PNG, JPG, простой SVG) или null. */
    Bitmap image(String path) {
        if (images.containsKey(path)) return images.get(path);
        Bitmap b = null;
        try {
            File f = new File(path);
            if (!f.isAbsolute()) f = new File(dir, path);
            if (f.isFile() && path.toLowerCase().endsWith(".svg")) b = Svg.render(Storage.read(f), 256);
            else if (f.isFile()) b = BitmapFactory.decodeFile(f.getPath());
        } catch (RuntimeException | IOException ignored) {
        }
        images.put(path, b);
        return b;
    }

    static File findFile(File folder, String name, String... exts) {
        File[] files = folder.listFiles();
        if (files == null) return null;
        for (File f : files) {
            for (String e : exts) if (f.getName().equalsIgnoreCase(name + e)) return f;
        }
        return null;
    }

    private boolean assetExists(String path) {
        try {
            c.getAssets().open(path).close();
            return true;
        } catch (IOException e) {
            return false;
        }
    }
}
