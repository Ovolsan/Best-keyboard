package ru.ovoli.bestkeyboard;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.RectF;
import android.graphics.Typeface;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.WindowManager;

/**
 * Значок клавиатуры у текстового курсора — как на Windows: маленькое окно поверх экрана (через
 * службу стрелки), касание открывает клавиатуру. Фокус ввода не забирает.
 */
final class CaretIcon {
    private final WindowManager wm;
    private final IconView view;
    private final WindowManager.LayoutParams lp;
    private boolean shown;

    CaretIcon(Context c, WindowManager wm, Typeface icons, Runnable onTap) {
        this.wm = wm;
        view = new IconView(c, icons, onTap);
        lp = new WindowManager.LayoutParams(1, 1, WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE | WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL
                        | WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN | WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
                PixelFormat.TRANSLUCENT);
        lp.gravity = Gravity.TOP | Gravity.START;
    }

    /** Показать квадратом `size` пикселей с левым верхним углом в (x, y) — не дальше края экрана. */
    void show(int x, int y, int size, int background) {
        int w = view.getResources().getDisplayMetrics().widthPixels;
        int h = view.getResources().getDisplayMetrics().heightPixels;
        lp.width = size;
        lp.height = size;
        lp.x = Math.max(0, Math.min(x, w - size));
        lp.y = Math.max(0, Math.min(y, h - size));
        view.background = background;
        try {
            if (shown) {
                wm.updateViewLayout(view, lp);
            } else {
                wm.addView(view, lp);
                shown = true;
            }
        } catch (RuntimeException e) {
            shown = false; // служба стрелки выключилась — окна поверх экрана больше нельзя
        }
        view.invalidate();
    }

    void hide() {
        if (!shown) return;
        shown = false;
        try {
            wm.removeViewImmediate(view);
        } catch (RuntimeException ignored) {
            // окна уже нет
        }
    }

    private static final class IconView extends View {
        private final Typeface icons;
        private final Runnable onTap;
        private final Paint fill = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint text = new Paint(Paint.ANTI_ALIAS_FLAG);
        int background = 0xFF01202B;

        IconView(Context c, Typeface icons, Runnable onTap) {
            super(c);
            this.icons = icons;
            this.onTap = onTap;
            text.setTextAlign(Paint.Align.CENTER);
        }

        @Override
        protected void onDraw(Canvas c) {
            float s = getWidth();
            fill.setColor((background & 0x00FFFFFF) | 0xE6000000);
            c.drawRoundRect(new RectF(0, 0, s, s), s * 0.22f, s * 0.22f, fill);
            // Значок клавиатуры из шрифта значков Windows; без него — символ ⌨.
            String glyph = icons != null ? "" : "⌨";
            text.setTypeface(icons);
            text.setColor(0xFFF2F2F2);
            text.setTextSize(s * 0.6f);
            Paint.FontMetrics fm = text.getFontMetrics();
            c.drawText(glyph, s / 2, s / 2 - (fm.ascent + fm.descent) / 2, text);
        }

        @Override
        public boolean onTouchEvent(MotionEvent e) {
            if (e.getActionMasked() == MotionEvent.ACTION_UP) onTap.run();
            return true;
        }
    }
}
