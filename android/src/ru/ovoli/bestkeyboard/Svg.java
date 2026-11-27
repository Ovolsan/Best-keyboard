package ru.ovoli.bestkeyboard;

import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.RectF;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * Простые SVG-значки: все `<path d="…">` из файла, залитые одним цветом. Как и на Windows,
 * такой значок потом окрашивается цветом подписи. Сложные SVG (градиенты, текст) не поддерживаются.
 */
final class Svg {
    private Svg() {}

    private static final Pattern VIEW_BOX = Pattern.compile("viewBox\\s*=\\s*[\"']([^\"']+)[\"']");
    private static final Pattern PATH = Pattern.compile("<path[^>]*?\\sd\\s*=\\s*[\"']([^\"']+)[\"']", Pattern.DOTALL);
    private static final Pattern SIZE = Pattern.compile("\\s(width|height)\\s*=\\s*[\"']([\\d.]+)");

    /** Белый значок на прозрачном фоне размером `px`×`px`; null — путей нет. */
    static Bitmap render(String text, int px) {
        RectF box = null;
        Matcher vb = VIEW_BOX.matcher(text);
        if (vb.find()) {
            String[] p = vb.group(1).trim().split("[\\s,]+");
            if (p.length == 4) {
                float x = Float.parseFloat(p[0]), y = Float.parseFloat(p[1]);
                box = new RectF(x, y, x + Float.parseFloat(p[2]), y + Float.parseFloat(p[3]));
            }
        }
        Path all = new Path();
        Matcher m = PATH.matcher(text);
        while (m.find()) all.addPath(parse(m.group(1)));
        if (all.isEmpty()) return null;
        if (box == null) {
            float w = 0, h = 0;
            Matcher s = SIZE.matcher(text);
            while (s.find()) {
                if (s.group(1).equals("width")) w = Float.parseFloat(s.group(2));
                else h = Float.parseFloat(s.group(2));
            }
            box = new RectF(0, 0, w > 0 ? w : 24, h > 0 ? h : 24);
        }
        Matrix fit = new Matrix();
        fit.setRectToRect(box, new RectF(0, 0, px, px), Matrix.ScaleToFit.CENTER);
        all.transform(fit);
        Bitmap b = Bitmap.createBitmap(px, px, Bitmap.Config.ARGB_8888);
        Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        paint.setColor(Color.WHITE);
        new Canvas(b).drawPath(all, paint);
        return b;
    }

    /** Данные пути: M L H V C S Q T Z (и строчные — относительные); дуги A — отрезком до конца дуги. */
    static Path parse(String d) {
        Path path = new Path();
        Tokens t = new Tokens(d);
        float x = 0, y = 0, sx = 0, sy = 0, cx = 0, cy = 0;
        char cmd = 'M', prev = ' ';
        while (t.more()) {
            if (t.isCommand()) cmd = t.command();
            boolean rel = Character.isLowerCase(cmd);
            float ox = rel ? x : 0, oy = rel ? y : 0;
            switch (Character.toUpperCase(cmd)) {
                case 'M':
                    x = ox + t.num();
                    y = oy + t.num();
                    path.moveTo(x, y);
                    sx = x;
                    sy = y;
                    cmd = rel ? 'l' : 'L'; // следующие пары — линии
                    break;
                case 'L':
                    x = ox + t.num();
                    y = oy + t.num();
                    path.lineTo(x, y);
                    break;
                case 'H':
                    x = ox + t.num();
                    path.lineTo(x, y);
                    break;
                case 'V':
                    y = oy + t.num();
                    path.lineTo(x, y);
                    break;
                case 'C': {
                    float x1 = ox + t.num(), y1 = oy + t.num();
                    cx = ox + t.num();
                    cy = oy + t.num();
                    x = ox + t.num();
                    y = oy + t.num();
                    path.cubicTo(x1, y1, cx, cy, x, y);
                    break;
                }
                case 'S': {
                    boolean smooth = "CcSs".indexOf(prev) >= 0;
                    float x1 = smooth ? 2 * x - cx : x, y1 = smooth ? 2 * y - cy : y;
                    cx = ox + t.num();
                    cy = oy + t.num();
                    x = ox + t.num();
                    y = oy + t.num();
                    path.cubicTo(x1, y1, cx, cy, x, y);
                    break;
                }
                case 'Q':
                    cx = ox + t.num();
                    cy = oy + t.num();
                    x = ox + t.num();
                    y = oy + t.num();
                    path.quadTo(cx, cy, x, y);
                    break;
                case 'T': {
                    boolean smooth = "QqTt".indexOf(prev) >= 0;
                    cx = smooth ? 2 * x - cx : x;
                    cy = smooth ? 2 * y - cy : y;
                    x = ox + t.num();
                    y = oy + t.num();
                    path.quadTo(cx, cy, x, y);
                    break;
                }
                case 'A':
                    for (int k = 0; k < 5; k++) t.num(); // радиусы, поворот и флаги
                    x = ox + t.num();
                    y = oy + t.num();
                    path.lineTo(x, y);
                    break;
                case 'Z':
                    path.close();
                    x = sx;
                    y = sy;
                    break;
                default:
                    return path; // непонятная команда — дальше не читаем
            }
            prev = cmd;
            if (Character.toUpperCase(cmd) == 'Z' && t.more() && !t.isCommand()) return path;
        }
        return path;
    }

    private static final class Tokens {
        private final String s;
        private int i;

        Tokens(String s) {
            this.s = s;
        }

        private void skip() {
            while (i < s.length() && (Character.isWhitespace(s.charAt(i)) || s.charAt(i) == ',')) i++;
        }

        boolean more() {
            skip();
            return i < s.length();
        }

        boolean isCommand() {
            skip();
            return i < s.length() && Character.isLetter(s.charAt(i)) && s.charAt(i) != 'e' && s.charAt(i) != 'E';
        }

        char command() {
            skip();
            return s.charAt(i++);
        }

        float num() {
            skip();
            int start = i;
            if (i < s.length() && (s.charAt(i) == '-' || s.charAt(i) == '+')) i++;
            boolean dot = false;
            while (i < s.length()) {
                char c = s.charAt(i);
                if (Character.isDigit(c)) {
                    i++;
                } else if (c == '.' && !dot) {
                    dot = true;
                    i++;
                } else if ((c == 'e' || c == 'E') && i + 1 < s.length()) {
                    i++;
                    if (s.charAt(i) == '-' || s.charAt(i) == '+') i++;
                } else {
                    break;
                }
            }
            if (start == i) throw new IllegalArgumentException("число в пути SVG");
            return Float.parseFloat(s.substring(start, i));
        }
    }
}
